//! `oa_explore_branches`: multi-branch exploration, read-only KPI comparison
//! matrix (`compare_kpis`), and lock-guarded atomic branch promotion (`promote`).

use crate::application_host::{ApplicationHost, BranchHostError, BranchTarget, PromoteBranchError};
use crate::design_brief::{DesignBriefOptions, build_design_brief};
use crate::model::{Point, Project, Shape};
use crate::oadp::audit::{AuditArchitectureParams, audit_architecture, is_site_violation_code};
use crate::oadp::{SteeringError, validate_idempotency_key};
use crate::site::{SITE_CONSTRAINTS_NON_APPROVAL_NOTICE, SiteCredibilitySummary};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const SHAPE_FACTOR_BASIS: &str =
    "exterior_facing_wall_and_curtain_wall_length_m_divided_by_gross_floor_area_m2";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExploreBranchAction {
    Fork,
    Switch,
    List,
    CompareKpis,
    Promote,
    Discard,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExploreBranchesParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub action: ExploreBranchAction,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub from_branch: Option<String>,
    #[serde(default)]
    pub to_base: bool,
    #[serde(default)]
    pub branches: Option<Vec<String>>,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BranchKpiRow {
    pub branch: String,
    pub gross_floor_area_m2: f64,
    pub net_zone_area_m2: f64,
    pub efficiency_ratio: Option<f64>,
    pub exterior_wall_perimeter_m: f64,
    pub exterior_wall_perimeter_to_area_ratio: Option<f64>,
    pub shape_factor_basis: &'static str,
    pub overall_score: u32,
    pub error_count: usize,
    pub warning_count: usize,
    pub by_dimension: BTreeMap<String, usize>,
    pub daylight_issue_count: usize,
    pub structure_issue_count: usize,
    pub circulation_issue_count: usize,
    pub site_violation_count: usize,
    pub site_violation_codes: Vec<String>,
    pub site_credibility_summary: Option<SiteCredibilitySummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BranchKpiDelta {
    pub gross_floor_area_m2: f64,
    pub net_zone_area_m2: f64,
    pub efficiency_ratio: Option<f64>,
    pub exterior_wall_perimeter_to_area_ratio: Option<f64>,
    pub overall_score: i64,
    pub error_count: i64,
    pub warning_count: i64,
    pub structure_issue_count: i64,
    pub circulation_issue_count: i64,
    pub site_violation_count: i64,
}

fn round3(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn round4(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let r = (v * 10_000.0).round() / 10_000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn point_inside_slab(pt: [f64; 2], slab_el: &crate::model::Element) -> bool {
    let poly: Vec<[f64; 2]> = match (&slab_el.shape, &slab_el.slab_contour) {
        (Shape::Slab { .. }, Some(contour)) => contour.points.iter().map(|p| [p.x, p.y]).collect(),
        (Shape::Slab { min, max, .. }, None) => vec![
            [min.x, min.y],
            [max.x, min.y],
            [max.x, max.y],
            [min.x, max.y],
        ],
        _ => return false,
    };
    crate::site::point_inside_or_on_polygon(pt, &poly, 1e-6)
}

fn exterior_wall_perimeter(project: &Project) -> f64 {
    let slabs: Vec<&crate::model::Element> = project
        .elements
        .iter()
        .filter(|el| {
            matches!(el.shape, Shape::Slab { .. })
                && el.worksheet.is_none()
                && el.scope.as_deref() != Some("site")
        })
        .collect();
    let has_slabs = !slabs.is_empty();
    let mut total = 0.0_f64;
    for el in &project.elements {
        if el.worksheet.is_some()
            || el.scope.as_deref() == Some("site")
            || project.elevation(el.story) < -1e-9
        {
            continue;
        }
        let (start, end): (Point, Point) = match &el.shape {
            Shape::Wall { start, end, .. } => (*start, *end),
            Shape::CurtainWall { spec } => (spec.start, spec.end),
            _ => continue,
        };
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= 1e-6 {
            continue;
        }
        if !has_slabs {
            total += len;
            continue;
        }
        let mx = 0.5 * (start.x + end.x);
        let my = 0.5 * (start.y + end.y);
        let nx = -dy / len;
        let ny = dx / len;
        let probe_a = [mx + nx * 0.4, my + ny * 0.4];
        let probe_b = [mx - nx * 0.4, my - ny * 0.4];
        let a_in_slab = slabs
            .iter()
            .any(|s| s.story == el.story && point_inside_slab(probe_a, s));
        let b_in_slab = slabs
            .iter()
            .any(|s| s.story == el.story && point_inside_slab(probe_b, s));
        if !(a_in_slab && b_in_slab) {
            total += len;
        }
    }
    round3(total)
}

/// Evaluate one project snapshot into deterministic architectural KPIs without
/// mutating any host state, revision, branch, or Undo stack.
pub fn evaluate_project_kpis(name: &str, project: &Project) -> BranchKpiRow {
    let brief = build_design_brief(project, 0, &DesignBriefOptions::default());
    let gfa = brief.metrics.gross_floor_area_m2;
    let net_zone = brief.metrics.net_zone_area_m2;
    let efficiency_ratio = (gfa > 1e-6).then(|| round4(net_zone / gfa));
    let perimeter = exterior_wall_perimeter(project);
    let shape_ratio = (gfa > 1e-6).then(|| round4(perimeter / gfa));

    let audit_params = AuditArchitectureParams {
        target: crate::automation::Target {
            instance_id: "oadp_compare".into(),
            project_id: "oadp_compare".into(),
            document_session_id: 0,
        },
        expected_revision: 0,
        story: None,
        dimensions: None,
        rule_pack: None,
        max_issues: Some(200),
    };
    let audit = audit_architecture(project, 0, &audit_params).unwrap_or_else(|_| json!({}));
    let overall_score = audit["overall_score"].as_u64().unwrap_or(0) as u32;
    let error_count = audit
        .pointer("/summary/error_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let warning_count = audit
        .pointer("/summary/warning_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let by_dimension: BTreeMap<String, usize> = audit
        .pointer("/summary/by_dimension")
        .and_then(Value::as_object)
        .map(|obj| {
            obj.iter()
                .map(|(k, v)| (k.clone(), v.as_u64().unwrap_or(0) as usize))
                .collect()
        })
        .unwrap_or_default();
    let daylight_issue_count = by_dimension
        .get("daylight_proportion")
        .copied()
        .unwrap_or(0);
    let structure_issue_count = by_dimension.get("structure").copied().unwrap_or(0);
    let circulation_issue_count = by_dimension.get("circulation").copied().unwrap_or(0);

    let mut site_violation_count = 0usize;
    let mut site_codes = BTreeSet::new();
    if let Some(issues) = audit["issues"].as_array() {
        for issue in issues {
            if let Some(code) = issue["code"].as_str()
                && is_site_violation_code(code)
            {
                site_violation_count += 1;
                site_codes.insert(code.to_owned());
            }
        }
    }

    let site_credibility_summary = project
        .site_constraints
        .as_ref()
        .map(|sc| sc.credibility_summary());

    BranchKpiRow {
        branch: name.to_owned(),
        gross_floor_area_m2: round3(gfa),
        net_zone_area_m2: round3(net_zone),
        efficiency_ratio,
        exterior_wall_perimeter_m: perimeter,
        exterior_wall_perimeter_to_area_ratio: shape_ratio,
        shape_factor_basis: SHAPE_FACTOR_BASIS,
        overall_score,
        error_count,
        warning_count,
        by_dimension,
        daylight_issue_count,
        structure_issue_count,
        circulation_issue_count,
        site_violation_count,
        site_violation_codes: site_codes.into_iter().collect(),
        site_credibility_summary,
    }
}

/// Compare two or more project snapshots side by side using identical KPI rules.
/// Reused by both `oa_explore_branches(action="compare_kpis")` and the offline
/// headless CLI `oadp-compare` command.
pub fn compare_projects(
    entries: &[(String, Project)],
    baseline_name: Option<&str>,
) -> Result<Value, SteeringError> {
    if entries.is_empty() {
        return Err(SteeringError::new(
            "COMPARE_EMPTY",
            "No branches or projects supplied for KPI comparison",
            "Provide at least one project or fork branches before calling compare_kpis",
        ));
    }
    let rows: Vec<BranchKpiRow> = entries
        .iter()
        .map(|(name, project)| evaluate_project_kpis(name, project))
        .collect();
    let baseline_idx = match baseline_name {
        Some(target) => rows
            .iter()
            .position(|r| r.branch == target)
            .ok_or_else(|| {
                SteeringError::new(
                    "BASELINE_NOT_FOUND",
                    format!("Baseline {target:?} not found in comparison set"),
                    format!(
                        "Use one of {:?}",
                        rows.iter().map(|r| &r.branch).collect::<Vec<_>>()
                    ),
                )
            })?,
        None => rows.iter().position(|r| r.branch == "base").unwrap_or(0),
    };
    let baseline = &rows[baseline_idx];

    let mut assumption_count = 0usize;
    let mut unknown_count = 0usize;
    let mut contains_unverified = false;
    let mut matrix = Vec::with_capacity(rows.len());
    for row in &rows {
        if let Some(cred) = &row.site_credibility_summary {
            assumption_count += cred.assumption_count;
            unknown_count += cred.unknown_count;
            contains_unverified |= cred.contains_unverified_assumptions;
        }
        let delta = BranchKpiDelta {
            gross_floor_area_m2: round3(row.gross_floor_area_m2 - baseline.gross_floor_area_m2),
            net_zone_area_m2: round3(row.net_zone_area_m2 - baseline.net_zone_area_m2),
            efficiency_ratio: match (row.efficiency_ratio, baseline.efficiency_ratio) {
                (Some(a), Some(b)) => Some(round4(a - b)),
                _ => None,
            },
            exterior_wall_perimeter_to_area_ratio: match (
                row.exterior_wall_perimeter_to_area_ratio,
                baseline.exterior_wall_perimeter_to_area_ratio,
            ) {
                (Some(a), Some(b)) => Some(round4(a - b)),
                _ => None,
            },
            overall_score: row.overall_score as i64 - baseline.overall_score as i64,
            error_count: row.error_count as i64 - baseline.error_count as i64,
            warning_count: row.warning_count as i64 - baseline.warning_count as i64,
            structure_issue_count: row.structure_issue_count as i64
                - baseline.structure_issue_count as i64,
            circulation_issue_count: row.circulation_issue_count as i64
                - baseline.circulation_issue_count as i64,
            site_violation_count: row.site_violation_count as i64
                - baseline.site_violation_count as i64,
        };
        let mut obj = serde_json::to_value(row).unwrap_or(Value::Null);
        if let Some(map) = obj.as_object_mut() {
            map.insert("delta_vs_baseline".into(), json!(delta));
        }
        matrix.push(obj);
    }

    let recommended = rows
        .iter()
        .max_by(|a, b| {
            a.overall_score
                .cmp(&b.overall_score)
                .then_with(|| b.site_violation_count.cmp(&a.site_violation_count))
                .then_with(|| b.error_count.cmp(&a.error_count))
        })
        .map(|r| r.branch.clone());

    Ok(json!({
        "action": "compare_kpis",
        "read_only": true,
        "baseline": baseline.branch,
        "shape_factor_basis": SHAPE_FACTOR_BASIS,
        "recommended_branch": recommended,
        "branches": matrix,
        "site_credibility_summary": {
            "assumption_count": assumption_count,
            "unknown_count": unknown_count,
            "contains_unverified_assumptions": contains_unverified,
            "non_approval_notice": SITE_CONSTRAINTS_NON_APPROVAL_NOTICE,
        },
    }))
}

fn map_branch_host_err(err: BranchHostError) -> SteeringError {
    match err {
        BranchHostError::NoSandbox => SteeringError::new(
            "BRANCH_NO_SANDBOX",
            "No branch sandbox exists; fork a branch first",
            "Call oa_explore_branches(action='fork', name='option_a') first",
        ),
        BranchHostError::InvalidName(name) => SteeringError::new(
            "BRANCH_INVALID_NAME",
            format!("Branch name {name:?} is empty or invalid"),
            "Provide a non-empty branch name",
        ),
        BranchHostError::UnknownBranch(name) => SteeringError::new(
            "BRANCH_UNKNOWN",
            format!("Unknown branch {name:?}"),
            "Call oa_explore_branches(action='list') to inspect active branches",
        ),
        BranchHostError::Conflict(report) => SteeringError::new(
            "BRANCH_COMMIT_CONFLICT",
            format!(
                "Branch {:?} conflicts with live base revision {} (fork revision {})",
                report.branch, report.base_revision, report.fork_revision
            ),
            report.fix_hint,
        )
        .with_entities(
            report
                .elements
                .iter()
                .map(|id| format!("element:{id}"))
                .collect(),
        ),
        BranchHostError::Store(e) => SteeringError::new(
            "BRANCH_ERROR",
            e.to_string(),
            "Inspect active branches with oa_explore_branches(action='list')",
        ),
    }
}

fn summary_json(s: &crate::branch_store::BranchSummary) -> Value {
    json!({
        "id": s.id.raw(),
        "name": s.name,
        "base_revision": s.base_revision,
        "is_active": s.is_active,
        "changed_element_count": s.changed_element_count,
    })
}

fn header_domain_name(d: crate::branch_store::HeaderDomain) -> &'static str {
    match d {
        crate::branch_store::HeaderDomain::CoreMeta => "core_meta",
        crate::branch_store::HeaderDomain::SpatialContext => "spatial_context",
        crate::branch_store::HeaderDomain::ViewsAndOutput => "views_and_output",
        crate::branch_store::HeaderDomain::GovernanceAndProcess => "governance_and_process",
    }
}

pub fn explore_branches(
    host: &mut ApplicationHost,
    params: &ExploreBranchesParams,
) -> Result<Value, SteeringError> {
    match params.action {
        ExploreBranchAction::Fork => {
            let raw_name = params.name.clone().unwrap_or_default();
            let trimmed = raw_name.trim();
            if !trimmed.is_empty() && host.list_branches().iter().any(|b| b.name == trimmed) {
                return Err(SteeringError::new(
                    "BRANCH_ALREADY_EXISTS",
                    format!("Branch {trimmed:?} already exists"),
                    "Choose a unique branch name or discard the existing branch",
                ));
            }
            let (summary, source_branch) = host
                .fork_branch_from(&raw_name, params.from_branch.as_deref())
                .map_err(map_branch_host_err)?;
            Ok(json!({
                "action": "fork",
                "branch": summary_json(&summary),
                "source_branch": source_branch,
                "active_branch": host.active_branch_name(),
                "is_on_base": host.is_on_base_branch(),
                "revision": host.document.editor.revision,
                "document_session": host.document.editor.document_session(),
            }))
        }
        ExploreBranchAction::Switch => {
            let target = if params.to_base {
                BranchTarget::Base
            } else if let Some(name) = params.name.as_deref() {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return Err(map_branch_host_err(BranchHostError::InvalidName(
                        name.to_owned(),
                    )));
                }
                BranchTarget::Named(trimmed.to_owned())
            } else {
                return Err(map_branch_host_err(BranchHostError::InvalidName(
                    String::new(),
                )));
            };
            host.switch_branch(target).map_err(map_branch_host_err)?;
            Ok(json!({
                "action": "switch",
                "active_branch": host.active_branch_name(),
                "is_on_base": host.is_on_base_branch(),
                "revision": host.document.editor.revision,
                "document_session": host.document.editor.document_session(),
            }))
        }
        ExploreBranchAction::List => {
            let branches: Vec<Value> = host.list_branches().iter().map(summary_json).collect();
            let base = host.base_branch_summary().map(|s| summary_json(&s));
            Ok(json!({
                "action": "list",
                "active_branch": host.active_branch_name(),
                "is_on_base": host.is_on_base_branch(),
                "base": base,
                "branches": branches,
            }))
        }
        ExploreBranchAction::CompareKpis => {
            // Sync active branch into sandbox without switching or altering Undo/revision.
            host.sync_active_branch().map_err(map_branch_host_err)?;
            let Some(sandbox) = host.branch_sandbox.as_ref() else {
                let entries = vec![("base".to_owned(), host.document.editor.project.clone())];
                return compare_projects(&entries, params.baseline.as_deref());
            };
            let base_project = sandbox
                .materialize_base()
                .map_err(|e| map_branch_host_err(BranchHostError::Store(e)))?;
            let ids = sandbox
                .branch_ids()
                .map_err(|e| map_branch_host_err(BranchHostError::Store(e)))?;

            let mut entries: Vec<(String, Project)> = Vec::new();
            match &params.branches {
                Some(filter) if !filter.is_empty() => {
                    for name in filter {
                        let trimmed = name.trim();
                        if trimmed == "base" {
                            entries.push(("base".to_owned(), base_project.clone()));
                        } else {
                            let id = ids.iter().find(|b| b.name() == trimmed).ok_or_else(|| {
                                map_branch_host_err(BranchHostError::UnknownBranch(
                                    trimmed.to_owned(),
                                ))
                            })?;
                            let proj = sandbox
                                .materialize_branch(id)
                                .map_err(|e| map_branch_host_err(BranchHostError::Store(e)))?;
                            entries.push((id.name().to_owned(), proj));
                        }
                    }
                    // Ensure baseline is included if explicitly requested and missing.
                    if let Some(bl) = params.baseline.as_deref()
                        && !entries.iter().any(|(n, _)| n == bl)
                    {
                        if bl == "base" {
                            entries.insert(0, ("base".to_owned(), base_project));
                        } else if let Some(id) = ids.iter().find(|b| b.name() == bl) {
                            let proj = sandbox
                                .materialize_branch(id)
                                .map_err(|e| map_branch_host_err(BranchHostError::Store(e)))?;
                            entries.insert(0, (id.name().to_owned(), proj));
                        }
                    }
                }
                _ => {
                    entries.push(("base".to_owned(), base_project));
                    for id in &ids {
                        let proj = sandbox
                            .materialize_branch(id)
                            .map_err(|e| map_branch_host_err(BranchHostError::Store(e)))?;
                        entries.push((id.name().to_owned(), proj));
                    }
                }
            }
            compare_projects(&entries, params.baseline.as_deref())
        }
        ExploreBranchAction::Promote => {
            if !params.dry_run {
                validate_idempotency_key(params.idempotency_key.as_deref())?;
            }
            let name = params
                .name
                .clone()
                .or_else(|| host.active_branch_name())
                .unwrap_or_default();
            if params.dry_run {
                let diff = host.promote_branch_preview(&name).map_err(|e| match e {
                    PromoteBranchError::Host(h) => map_branch_host_err(h),
                    PromoteBranchError::Governance(g) => SteeringError::from_governance(g),
                })?;
                return Ok(json!({
                    "action": "promote",
                    "status": "dry_run",
                    "applied": false,
                    "branch": diff.branch.name(),
                    "base_revision": diff.base_revision,
                    "fork_revision": diff.fork_revision,
                    "created": diff.created,
                    "updated": diff.updated,
                    "removed": diff.removed,
                    "header_domains": diff.header_domains.iter().copied().map(header_domain_name).collect::<Vec<_>>(),
                    "revision": host.document.editor.revision,
                }));
            }
            let committed = host.promote_branch_with_undo(&name).map_err(|e| match e {
                PromoteBranchError::Host(h) => map_branch_host_err(h),
                PromoteBranchError::Governance(g) => SteeringError::from_governance(g),
            })?;
            Ok(json!({
                "action": "promote",
                "status": "promoted",
                "applied": true,
                "idempotency_key": params.idempotency_key,
                "branch": committed.branch.name(),
                "base_revision": committed.base_revision,
                "revision": committed.editor_revision,
                "document_session": committed.document_session,
                "active_branch": host.active_branch_name(),
                "is_on_base": host.is_on_base_branch(),
                "created": committed.created,
                "updated": committed.updated,
                "removed": committed.removed,
                "header_domains": committed.header_domains.iter().copied().map(header_domain_name).collect::<Vec<_>>(),
            }))
        }
        ExploreBranchAction::Discard => {
            let name = params
                .name
                .clone()
                .or_else(|| host.active_branch_name())
                .unwrap_or_default();
            host.discard_branch(&name).map_err(map_branch_host_err)?;
            Ok(json!({
                "action": "discard",
                "discarded": name.trim(),
                "active_branch": host.active_branch_name(),
                "is_on_base": host.is_on_base_branch(),
                "revision": host.document.editor.revision,
                "document_session": host.document.editor.document_session(),
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::{
        DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget, MutationPolicy,
    };
    use crate::model::{Material, Point, Shape};

    fn dummy_target() -> crate::automation::Target {
        crate::automation::Target {
            instance_id: "test".into(),
            project_id: "a".repeat(64),
            document_session_id: 1,
        }
    }

    #[test]
    fn compare_kpis_is_read_only_and_handles_zero_gfa_without_nan() {
        let mut host = ApplicationHost::new(Project::default());
        host.fork_branch("opt_a").unwrap();
        host.switch_branch(BranchTarget::named("opt_a")).unwrap();
        let rev_before = host.document.editor.revision;
        let undo_before = host.document.editor.undo.len();
        let active_before = host.active_branch_name();

        let result = explore_branches(
            &mut host,
            &ExploreBranchesParams {
                target: dummy_target(),
                expected_revision: rev_before,
                action: ExploreBranchAction::CompareKpis,
                name: None,
                from_branch: None,
                to_base: false,
                branches: None,
                baseline: None,
                dry_run: false,
                idempotency_key: None,
            },
        )
        .unwrap();

        assert_eq!(result["read_only"], true);
        assert_eq!(host.document.editor.revision, rev_before);
        assert_eq!(host.document.editor.undo.len(), undo_before);
        assert_eq!(host.active_branch_name(), active_before);
        let row = &result["branches"][0];
        assert!(row["efficiency_ratio"].is_null());
        assert!(row["exterior_wall_perimeter_to_area_ratio"].is_null());
        assert_eq!(row["structure_issue_count"], 0);
        assert_eq!(row["circulation_issue_count"], 0);
    }

    fn make_slab(id: u64, min: [f64; 2], max: [f64; 2]) -> crate::model::Element {
        let mut tmp = Project::default();
        tmp.next_id = id;
        tmp.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(min[0], min[1]),
                max: Point::new(max[0], max[1]),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        tmp.elements.pop().unwrap()
    }

    #[test]
    fn promote_rejects_human_region_lock_and_allows_clean_undoable_promote() {
        let lock = DesignLock {
            lock_id: "lock.core".into(),
            kind: LockKind::HardLock,
            owner: LockOwner::Human,
            target: LockTarget::Region {
                story: Some(0),
                polygon: vec![[5.0, 5.0], [9.0, 5.0], [9.0, 9.0], [5.0, 9.0]],
            },
            reason: Some("Keep core clear".into()),
        };
        let mut base = Project::default();
        base.design_locks = DesignLockSet { locks: vec![lock] };
        let mut host = ApplicationHost::new(base);
        host.fork_branch("bad").unwrap();
        host.fork_branch("good").unwrap();

        // bad branch contains a slab inside the human-locked region (bypassing editor policy
        // directly in the sandbox to simulate a stale/externally authored branch edit).
        let bad_id = host
            .branch_sandbox
            .as_ref()
            .unwrap()
            .find_branch("bad")
            .unwrap()
            .unwrap();
        host.branch_sandbox
            .as_ref()
            .unwrap()
            .insert_element(&bad_id, make_slab(1, [6.0, 6.0], [8.0, 8.0]))
            .unwrap();

        let bad_rev = host.document.editor.revision;
        let err = explore_branches(
            &mut host,
            &ExploreBranchesParams {
                target: dummy_target(),
                expected_revision: bad_rev,
                action: ExploreBranchAction::Promote,
                name: Some("bad".into()),
                from_branch: None,
                to_base: false,
                branches: None,
                baseline: None,
                dry_run: false,
                idempotency_key: Some("prom-bad".into()),
            },
        )
        .unwrap_err();
        assert_eq!(err.code, "DESIGN_LOCK_VIOLATION");
        assert_eq!(err.lock_id.as_deref(), Some("lock.core"));
        assert_eq!(
            err.avoidance_boundary.unwrap(),
            vec![[5.0, 5.0], [9.0, 5.0], [9.0, 9.0], [5.0, 9.0]]
        );
        assert!(host.document.editor.project.elements.is_empty());

        // good branch places a slab well outside the locked region.
        host.switch_branch(BranchTarget::named("good")).unwrap();
        host.document
            .editor
            .apply(crate::command::ModelCommand::AddElement {
                element: make_slab(1, [0.0, 0.0], [4.0, 4.0]),
            })
            .unwrap();

        let good_rev = host.document.editor.revision;
        let promoted = explore_branches(
            &mut host,
            &ExploreBranchesParams {
                target: dummy_target(),
                expected_revision: good_rev,
                action: ExploreBranchAction::Promote,
                name: Some("good".into()),
                from_branch: None,
                to_base: false,
                branches: None,
                baseline: None,
                dry_run: false,
                idempotency_key: Some("prom-good".into()),
            },
        )
        .unwrap();
        assert_eq!(promoted["status"], "promoted");
        assert_eq!(host.document.editor.project.elements.len(), 1);
        assert!(host.is_on_base_branch());

        // Single-step Undo reverts the promoted base change cleanly.
        host.document
            .editor
            .undo_with_policy(&MutationPolicy::agent_default())
            .unwrap();
        assert!(host.document.editor.project.elements.is_empty());
    }
}
