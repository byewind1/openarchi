//! `oa_inspect_design_context`: read-only architect-grade context briefing.
//! Reuses `design_brief`, `branch_store` summary metadata, `program_graph`,
//! `design_locks`, zones, stories and grid axes.

use crate::design_brief::{DesignBriefOptions, build_design_brief};
use crate::governance::{LockKind, LockOwner, LockTarget};
use crate::model::{Project, Shape};
use crate::model_audit::AuditProfile;
use crate::oadp::SteeringError;
use crate::program::StoryScope;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const DEFAULT_CONCISE_MAX_BYTES: usize = 4096;
pub const DEFAULT_DETAILED_MAX_BYTES: usize = 16384;
pub const MIN_MAX_BYTES: usize = 512;
pub const MAX_MAX_BYTES: usize = 32768;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseFormat {
    #[default]
    Concise,
    Detailed,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectContextParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub scope: Option<Vec<String>>,
    #[serde(default)]
    pub story_filter: Option<u32>,
    #[serde(default)]
    pub zone_key: Option<String>,
    #[serde(default)]
    pub response_format: ResponseFormat,
    #[serde(default)]
    pub max_bytes: Option<usize>,
}

const ALL_SCOPES: &[&str] = &[
    "site",
    "program",
    "skeleton",
    "zones",
    "locks",
    "kpis",
    "audit_digest",
    "branches",
];

fn round2(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let r = (v * 100.0).round() / 100.0;
    if r == 0.0 { 0.0 } else { r }
}

pub fn inspect_context(
    project: &Project,
    revision: u64,
    params: &InspectContextParams,
    active_branch: Option<&str>,
    branch_count: usize,
) -> Result<Value, SteeringError> {
    let default_budget = match params.response_format {
        ResponseFormat::Concise => DEFAULT_CONCISE_MAX_BYTES,
        ResponseFormat::Detailed => DEFAULT_DETAILED_MAX_BYTES,
    };
    let max_bytes = params.max_bytes.unwrap_or(default_budget);
    if !(MIN_MAX_BYTES..=MAX_MAX_BYTES).contains(&max_bytes) {
        return Err(SteeringError::new(
            "INVALID_MAX_BYTES",
            format!("max_bytes={max_bytes} must be within {MIN_MAX_BYTES}..={MAX_MAX_BYTES}"),
            "Omit max_bytes (defaults to 4096 for concise, 16384 for detailed) or stay in range",
        ));
    }
    let wanted: BTreeSet<String> = match &params.scope {
        Some(list) if !list.is_empty() => {
            let mut set = BTreeSet::new();
            for item in list {
                let s = item.trim().to_ascii_lowercase();
                if !ALL_SCOPES.contains(&s.as_str()) {
                    return Err(SteeringError::new(
                        "INVALID_CONTEXT_SCOPE",
                        format!("Unknown context scope {item:?}"),
                        format!("Use any subset of {ALL_SCOPES:?}"),
                    ));
                }
                set.insert(s);
            }
            set
        }
        _ => ALL_SCOPES.iter().map(|s| (*s).to_owned()).collect(),
    };
    let detailed = params.response_format == ResponseFormat::Detailed;

    let brief = build_design_brief(
        project,
        revision,
        &DesignBriefOptions {
            audit_profile: Some(AuditProfile::Standard),
            active_branch: active_branch.map(str::to_owned),
            branch_count,
            max_bytes,
        },
    );

    let mut out = serde_json::Map::new();
    out.insert(
        "project".into(),
        json!({
            "name": brief.project.name,
            "schema_version": brief.project.schema_version,
            "revision": revision,
        }),
    );

    if wanted.contains("site") {
        let has_boundary = project.site.boundary.is_some();
        let effective_site_area = brief.metrics.site_area_m2.or_else(|| {
            project
                .site_constraints
                .as_ref()
                .map(|c| round2(c.plot_area_m2()))
                .filter(|a| *a > 0.0)
        });
        let mut site_obj = serde_json::Map::new();
        site_obj.insert("area_m2".into(), json!(effective_site_area));
        site_obj.insert("has_boundary".into(), json!(has_boundary));
        if let Some(sc) = &project.site_constraints {
            site_obj.insert("has_site_constraints".into(), json!(true));
            site_obj.insert("north_angle_deg".into(), json!(sc.north_angle_deg));
            site_obj.insert("zoning_limits".into(), json!(sc.zoning_limits));
            site_obj.insert(
                "credibility_summary".into(),
                json!(sc.credibility_summary()),
            );
            if let Ok(env) = sc.derive_buildable_envelope() {
                site_obj.insert(
                    "buildable_area_m2".into(),
                    json!(round2(env.buildable_area_m2)),
                );
                if detailed {
                    site_obj.insert("plot_polygon".into(), json!(sc.plot_polygon));
                    site_obj.insert("buildable_footprint".into(), json!(env.buildable_footprint));
                    site_obj.insert("setbacks".into(), json!(sc.setbacks));
                }
            }
        } else {
            site_obj.insert("has_site_constraints".into(), json!(false));
        }
        out.insert("site".into(), Value::Object(site_obj));
    }

    if wanted.contains("skeleton") {
        let stories: Vec<Value> = brief
            .stories
            .iter()
            .filter(|s| params.story_filter.is_none_or(|f| s.id == f))
            .map(|s| {
                json!({
                    "id": s.id,
                    "name": s.name,
                    "elevation_m": s.elevation_m,
                    "height_m": s.height_m,
                    "elements": s.element_count,
                    "zone_area_m2": s.zone_area_m2,
                })
            })
            .collect();
        let grid_count = project
            .elements
            .iter()
            .filter(|e| {
                params.story_filter.is_none_or(|f| e.story == f)
                    && matches!(
                        &e.shape,
                        Shape::Drafting { spec }
                            if matches!(
                                spec.geometry,
                                crate::drafting::DraftingGeometry::GridElement { .. }
                            )
                    )
            })
            .count();
        let zone_vs_program_gap: Vec<Value> = brief
            .stories
            .iter()
            .filter(|s| params.story_filter.is_none_or(|f| s.id == f))
            .map(|s| {
                let target_m2: f64 = project
                    .program_graph
                    .spaces
                    .iter()
                    .filter(|sp| match sp.story {
                        StoryScope::Story(sid) => sid == s.id,
                        StoryScope::All => true,
                    })
                    .map(|sp| sp.area_target_m2)
                    .sum();
                json!({
                    "story": s.id,
                    "zone_area_m2": round2(s.zone_area_m2),
                    "program_target_m2": round2(target_m2),
                    "gap_m2": round2(s.zone_area_m2 - target_m2),
                })
            })
            .collect();
        out.insert(
            "skeleton".into(),
            json!({
                "stories": stories,
                "grid_elements": grid_count,
                "structural_intent": project.program_graph.structural_intent,
                "zone_vs_program_gap": zone_vs_program_gap,
            }),
        );
    }

    if wanted.contains("program") {
        let spaces: Vec<Value> = project
            .program_graph
            .spaces
            .iter()
            .filter(|sp| match (params.story_filter, sp.story) {
                (Some(f), StoryScope::Story(s)) => s == f,
                _ => true,
            })
            .map(|sp| {
                if detailed {
                    serde_json::to_value(sp).unwrap_or(Value::Null)
                } else {
                    json!({
                        "key": sp.key,
                        "label": sp.label,
                        "story": sp.story,
                        "target_m2": round2(sp.area_target_m2),
                        "daylight": sp.daylight,
                    })
                }
            })
            .collect();
        let relations = if detailed {
            json!(project.program_graph.relations)
        } else {
            json!(project.program_graph.relations.len())
        };
        out.insert(
            "program".into(),
            json!({
                "spaces_count": project.program_graph.spaces.len(),
                "spaces": spaces,
                "relations": relations,
                "zoning_limits": project.program_graph.zoning_limits,
            }),
        );
    }

    if wanted.contains("zones") {
        let mut zone_rows: Vec<Value> = Vec::new();
        for el in &project.elements {
            let Shape::Zone { spec } = &el.shape else {
                continue;
            };
            if params.story_filter.is_some_and(|f| el.story != f) {
                continue;
            }
            let key = el
                .semantic_key
                .clone()
                .unwrap_or_else(|| format!("zone:{}", el.id));
            if let Some(zk) = &params.zone_key {
                let norm = zk.trim();
                if key != norm && el.semantic_key.as_deref() != Some(norm) && el.name != norm {
                    continue;
                }
            }
            let area = round2(spec.area());
            let target = project
                .program_graph
                .spaces
                .iter()
                .find(|s| {
                    el.semantic_key.as_deref() == Some(s.key.as_str())
                        || s.key == el.name
                        || s.label == el.name
                })
                .map(|s| s.area_target_m2);
            let mut row = serde_json::Map::new();
            row.insert("id".into(), json!(el.id));
            row.insert("key".into(), json!(key));
            row.insert("name".into(), json!(el.name));
            row.insert("story".into(), json!(el.story));
            row.insert("area_m2".into(), json!(area));
            if let Some(t) = target {
                row.insert("target_m2".into(), json!(round2(t)));
                row.insert("delta_m2".into(), json!(round2(area - t)));
            }
            if detailed || params.zone_key.is_some() {
                row.insert(
                    "outline".into(),
                    json!(
                        spec.outline
                            .iter()
                            .map(|p| [round2(p.x), round2(p.y)])
                            .collect::<Vec<_>>()
                    ),
                );
                row.insert("purpose".into(), json!(spec.purpose));
                row.insert("height_m".into(), json!(round2(spec.height)));
            }
            zone_rows.push(Value::Object(row));
        }
        out.insert("zones".into(), Value::Array(zone_rows));
    }

    if wanted.contains("locks") {
        let design_locks: Vec<Value> = project
            .design_locks
            .locks
            .iter()
            .filter(|l| match (params.story_filter, &l.target) {
                (Some(f), LockTarget::Region { story: Some(s), .. }) => *s == f,
                _ => true,
            })
            .map(|l| {
                json!({
                    "lock_id": l.lock_id,
                    "kind": match l.kind {
                        LockKind::HardLock => "hard_lock",
                        LockKind::GeometryLock => "geometry_lock",
                        LockKind::ProgramLock => "program_lock",
                    },
                    "owner": match l.owner {
                        LockOwner::Human => "human",
                        LockOwner::Agent => "agent",
                    },
                    "target": l.target,
                    "reason": l.reason,
                })
            })
            .collect();
        out.insert(
            "locks".into(),
            json!({
                "design_locks": design_locks,
                "manual_lock_count": brief.governance.manual_lock_count,
                "locked_keys_sample": brief.governance.locked_keys_sample,
            }),
        );
    }

    if wanted.contains("kpis") {
        let fallback_area = project
            .site_constraints
            .as_ref()
            .map(|c| c.plot_area_m2())
            .filter(|a| a.is_finite() && *a > 0.0);
        let coverage = brief.metrics.building_coverage.or_else(|| {
            fallback_area
                .map(|a| ((brief.metrics.footprint_area_m2 / a) * 10_000.0).round() / 10_000.0)
        });
        let far = brief.metrics.floor_area_ratio.or_else(|| {
            fallback_area
                .map(|a| ((brief.metrics.gross_floor_area_m2 / a) * 10_000.0).round() / 10_000.0)
        });
        out.insert(
            "kpis".into(),
            json!({
                "footprint_m2": brief.metrics.footprint_area_m2,
                "gfa_m2": brief.metrics.gross_floor_area_m2,
                "net_zone_m2": brief.metrics.net_zone_area_m2,
                "coverage": coverage,
                "far": far,
                "program_target_m2": brief.metrics.program_target_m2,
                "program_delta_m2": brief.metrics.program_delta_m2,
                "total_elements": brief.governance.total_elements,
            }),
        );
    }

    if wanted.contains("audit_digest") {
        out.insert(
            "audit_digest".into(),
            json!({
                "profile": brief.audit.profile,
                "errors": brief.audit.error_count,
                "warnings": brief.audit.warning_count,
                "by_code": brief.audit.by_code,
            }),
        );
    }

    if wanted.contains("branches") {
        out.insert(
            "branches".into(),
            json!({
                "active": active_branch.unwrap_or("base"),
                "count": branch_count,
            }),
        );
    }

    // Deterministic structural folding to stay inside max_bytes.
    let mut folded = false;
    let mut serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    if serialized.len() > max_bytes {
        folded = true;
        if let Some(zones) = out.get_mut("zones").and_then(Value::as_array_mut) {
            if zones.len() > 16 {
                let total = zones.len();
                zones.truncate(16);
                out.insert("zones_truncated_from".into(), json!(total));
            }
        }
        serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    }
    if serialized.len() > max_bytes {
        if let Some(prog) = out.get_mut("program").and_then(Value::as_object_mut)
            && let Some(spaces) = prog.get_mut("spaces").and_then(Value::as_array_mut)
        {
            if spaces.len() > 12 {
                spaces.truncate(12);
                prog.insert("spaces_truncated".into(), json!(true));
            }
        }
        serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    }
    if serialized.len() > max_bytes {
        if let Some(locks) = out.get_mut("locks").and_then(Value::as_object_mut) {
            locks.insert("locked_keys_sample".into(), json!([]));
            if let Some(dl) = locks.get_mut("design_locks").and_then(Value::as_array_mut)
                && dl.len() > 8
            {
                dl.truncate(8);
            }
        }
        if let Some(audit) = out.get_mut("audit_digest").and_then(Value::as_object_mut) {
            audit.insert("by_code".into(), json!({}));
        }
        serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    }
    if serialized.len() > max_bytes {
        out.remove("zones");
        if let Some(prog) = out.get_mut("program").and_then(Value::as_object_mut) {
            prog.insert("spaces".into(), json!([]));
        }
        serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    }
    if serialized.len() > max_bytes {
        if let Some(skel) = out.get_mut("skeleton").and_then(Value::as_object_mut) {
            skel.remove("zone_vs_program_gap");
        }
        serialized = serde_json::to_string(&Value::Object(out.clone())).unwrap_or_default();
    }
    if serialized.len() > max_bytes {
        out.remove("skeleton");
        out.remove("locks");
    }
    out.insert("truncated".into(), json!(folded));
    let final_context = Value::Object(out);
    let final_bytes = serde_json::to_vec(&final_context).unwrap_or_default().len();
    Ok(json!({
        "context": final_context,
        "bytes": final_bytes,
        "max_bytes": max_bytes,
        "response_format": params.response_format,
        "truncated": folded,
    }))
}
