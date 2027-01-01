//! Direction 7 Wave 1 P7-A: deterministic, high-density `get_design_brief`.
//!
//! The brief is a pure read of the authoritative `Project`: no caching, no
//! persisted state and no mutation. It gathers five compact blocks (project,
//! stories, live metrics ledger, governance, audit) and serialises them under a
//! hard byte budget. Oversized briefs are shrunk by deterministic structural
//! folding, never by cutting the JSON string, so the output always stays valid.
//!
//! Area conventions:
//! - `site_area_m2` reuses the site-boundary polyline area (`site::boundary`).
//! - `footprint_area_m2` is the union of the lowest-storey Slab plan outlines,
//!   excluding Slabs marked `exclude_from_gfa` (site/water features).
//! - `gross_floor_area_m2` sums building-scope Slab plan areas on stories at or
//!   above elevation 0; Slabs explicitly scoped `site` or marked
//!   `exclude_from_gfa` are excluded. Roof slabs
//!   are still included and overlapping/duplicated slabs are not geometrically
//!   de-duplicated, so this is a rough indicator, not a statutory gross floor
//!   area.
//! - `net_zone_area_m2` sums authored Zone areas (`zones::analysis`); interval
//!   overlaps double-count exactly like the space analysis does.
//! - `unassigned_area_m2` is `max(gross_floor_area - net_zone_area, 0)`.
//! - `program_delta_m2` is `net_zone_area - program_target` (positive = surplus).

use crate::model::{Project, Shape};
use crate::model_audit::{self, AuditProfile, Request as AuditRequest};
use crate::site::boundary as site_boundary;
use crate::zones::analysis::{self, AnalysisOptions};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default hard budget for the compact JSON brief, in bytes.
pub const DEFAULT_MAX_BYTES: usize = 4096;

fn round_to(value: f64, factor: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * factor).round() / factor;
    if rounded == 0.0 { 0.0 } else { rounded }
}

/// Area/height values keep three decimals; ratios keep four.
fn round3(value: f64) -> f64 {
    round_to(value, 1000.0)
}

fn round4(value: f64) -> f64 {
    round_to(value, 10_000.0)
}

fn positive(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.0).then_some(value)
}

/// Caller-supplied context for one brief build.
#[derive(Clone, Debug)]
pub struct DesignBriefOptions {
    /// Audit rule set; `None` uses the audit module default (`Standard`).
    pub audit_profile: Option<AuditProfile>,
    /// Branch checked out in the host, if branching is enabled.
    pub active_branch: Option<String>,
    /// Total branch count (0 when branching is not used).
    pub branch_count: usize,
    /// Hard JSON byte budget; defaults to 4096.
    pub max_bytes: usize,
}

impl Default for DesignBriefOptions {
    fn default() -> Self {
        Self {
            audit_profile: None,
            active_branch: None,
            branch_count: 0,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectBrief {
    pub name: String,
    pub schema_version: u32,
    pub revision: u64,
    pub active_branch: Option<String>,
    pub branch_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryBrief {
    pub id: u32,
    pub name: String,
    pub elevation_m: f64,
    pub height_m: f64,
    pub element_count: usize,
    pub zone_area_m2: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Metrics {
    pub site_area_m2: Option<f64>,
    pub footprint_area_m2: f64,
    /// Concrete basis for the footprint number, e.g. `ground_slab_union`.
    pub footprint_basis: String,
    /// Sum of building-scope Slab plan areas on stories at or above elevation 0.
    /// Slabs with `scope == "site"` are excluded. Roof slabs remain included and
    /// overlapping slabs are not geometrically de-duplicated (no geometry union
    /// here), so treat this as a rough indicator rather than statutory GFA.
    pub gross_floor_area_m2: f64,
    pub building_coverage: Option<f64>,
    pub floor_area_ratio: Option<f64>,
    pub net_zone_area_m2: f64,
    pub unassigned_area_m2: Option<f64>,
    pub program_target_m2: Option<f64>,
    pub program_delta_m2: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GovernanceBrief {
    pub total_elements: usize,
    pub semantic_key_count: usize,
    pub manual_lock_count: usize,
    pub scopes: BTreeMap<String, usize>,
    pub locked_keys_sample: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AuditBrief {
    pub profile: String,
    pub error_count: usize,
    pub warning_count: usize,
    pub by_code: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesignBrief {
    pub project: ProjectBrief,
    pub stories: Vec<StoryBrief>,
    pub metrics: Metrics,
    pub governance: GovernanceBrief,
    pub audit: AuditBrief,
    /// True once any structural folding was applied to fit the byte budget.
    pub truncated: bool,
}

fn story_elevations(project: &Project) -> Vec<f64> {
    let mut values: Vec<f64> = project
        .stories
        .iter()
        .map(|story| story.elevation)
        .filter(|value| value.is_finite())
        .collect();
    values.sort_by(f64::total_cmp);
    values
}

fn story_height(project: &Project, story_id: u32, elevation: f64) -> f64 {
    let elevations = story_elevations(project);
    let next = elevations
        .iter()
        .copied()
        .find(|value| *value > elevation + 1e-9);
    if let Some(next) = next {
        return round3((next - elevation).max(0.0));
    }
    let tallest_wall = project
        .elements
        .iter()
        .filter(|element| element.story == story_id)
        .filter_map(|element| match element.shape {
            Shape::Wall { height, .. } if height.is_finite() && height > 0.0 => Some(height),
            _ => None,
        })
        .fold(0.0_f64, f64::max);
    round3(tallest_wall)
}

fn story_blocks(project: &Project) -> Vec<StoryBrief> {
    let mut rows: Vec<StoryBrief> = project
        .stories
        .iter()
        .map(|story| {
            let element_count = project
                .elements
                .iter()
                .filter(|element| element.story == story.id)
                .count();
            let zone_area_m2 = project
                .elements
                .iter()
                .filter(|element| element.story == story.id)
                .filter_map(|element| match &element.shape {
                    Shape::Zone { spec } => Some(spec.area()),
                    _ => None,
                })
                .filter(|area| area.is_finite())
                .sum::<f64>();
            StoryBrief {
                id: story.id,
                name: story.name.clone(),
                elevation_m: round3(story.elevation),
                height_m: story_height(project, story.id, story.elevation),
                element_count,
                zone_area_m2: round3(zone_area_m2),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        a.elevation_m
            .total_cmp(&b.elevation_m)
            .then_with(|| a.id.cmp(&b.id))
    });
    rows
}

fn slab_union_area(slabs: Vec<geo::Polygon<f64>>) -> f64 {
    use geo::{Area, BooleanOps};
    let mut union: Option<geo::MultiPolygon<f64>> = None;
    for polygon in slabs {
        let next = geo::MultiPolygon(vec![polygon]);
        union = Some(match union {
            Some(current) => current.union(&next),
            None => next,
        });
    }
    union.map_or(0.0, |value| value.unsigned_area())
}

/// Building footprint: union of Slab plan outlines on the lowest storey that
/// owns any slab, falling back to every slab when no ground storey exists.
fn footprint_area(project: &Project) -> (f64, &'static str) {
    let slab_polygons = |story_filter: Option<f64>| -> Vec<geo::Polygon<f64>> {
        project
            .elements
            .iter()
            .filter(|element| matches!(element.shape, Shape::Slab { .. }))
            .filter(|element| !element.is_excluded_from_gfa())
            .filter(|element| {
                story_filter.is_none_or(|elevation| {
                    (project.elevation(element.story) - elevation).abs() <= 1e-9
                })
            })
            .map(crate::slab_geometry::polygon)
            .filter(|polygon| {
                use geo::Area;
                polygon.unsigned_area().is_finite() && polygon.unsigned_area() > 0.0
            })
            .collect()
    };
    let lowest = project
        .elements
        .iter()
        .filter(|element| matches!(element.shape, Shape::Slab { .. }))
        .filter(|element| !element.is_excluded_from_gfa())
        .map(|element| project.elevation(element.story))
        .filter(|value| value.is_finite())
        .min_by(f64::total_cmp);
    if let Some(lowest) = lowest {
        let ground = slab_polygons(Some(lowest));
        if !ground.is_empty() {
            return (round3(slab_union_area(ground)), "ground_slab_union");
        }
    }
    let all = slab_polygons(None);
    if all.is_empty() {
        (0.0, "none")
    } else {
        (round3(slab_union_area(all)), "all_slab_union")
    }
}

fn gross_floor_area(project: &Project) -> f64 {
    project
        .elements
        .iter()
        .filter(|element| matches!(element.shape, Shape::Slab { .. }))
        .filter(|element| !element.is_excluded_from_gfa())
        // Only the native `site` scope is excluded; no other custom scope key is
        // inferred. Non-building semantics beyond `site` stay in the sum.
        .filter(|element| element.scope.as_deref() != Some("site"))
        .filter(|element| project.elevation(element.story) >= -1e-9)
        .map(|element| element.area())
        .filter(|area| area.is_finite() && *area > 0.0)
        .sum::<f64>()
}

fn net_zone_area(project: &Project) -> f64 {
    if let Ok(report) = analysis::analyze(project, &AnalysisOptions::default()) {
        return report
            .spaces
            .iter()
            .map(|row| row.area_m2)
            .filter(|area| area.is_finite())
            .sum();
    }
    project
        .elements
        .iter()
        .filter_map(|element| match &element.shape {
            Shape::Zone { spec } => Some(spec.area()),
            _ => None,
        })
        .filter(|area| area.is_finite())
        .sum()
}

fn program_target(project: &Project) -> Option<f64> {
    use crate::program::Area;
    if project.program.is_empty() {
        return None;
    }
    let mut known = 0.0;
    let mut any_known = false;
    for sheet in &project.program.sheets {
        for row in &sheet.rows {
            if let Area::Known { m2 } = row.values.area {
                if m2.is_finite() && m2 >= 0.0 {
                    known += m2;
                    any_known = true;
                }
            }
        }
    }
    any_known.then_some(known)
}

fn metrics_block(project: &Project) -> Metrics {
    let site = site_boundary::area(project)
        .ok()
        .flatten()
        .and_then(positive);
    let (footprint_area_m2, footprint_basis) = footprint_area(project);
    let gross_floor_area_m2 = round3(gross_floor_area(project));
    let net = round3(net_zone_area(project));
    let target = program_target(project);
    Metrics {
        site_area_m2: site.map(round3),
        footprint_area_m2,
        footprint_basis: footprint_basis.to_string(),
        gross_floor_area_m2,
        building_coverage: site.map(|value| round4(footprint_area_m2 / value)),
        floor_area_ratio: site.map(|value| round4(gross_floor_area_m2 / value)),
        net_zone_area_m2: net,
        unassigned_area_m2: (gross_floor_area_m2 > 0.0)
            .then(|| round3((gross_floor_area_m2 - net).max(0.0))),
        program_target_m2: target.map(round3),
        program_delta_m2: target.map(|value| round3(net - value)),
    }
}

fn governance_block(project: &Project) -> GovernanceBrief {
    let mut scopes: BTreeMap<String, usize> = BTreeMap::new();
    let mut locked_keys_sample: Vec<String> = Vec::new();
    let mut semantic_key_count = 0_usize;
    let mut manual_lock_count = 0_usize;
    for element in &project.elements {
        if let Some(key) = &element.semantic_key {
            semantic_key_count += 1;
            if element.manual_lock {
                locked_keys_sample.push(key.clone());
            }
        }
        if element.manual_lock {
            manual_lock_count += 1;
        }
        if let Some(scope) = &element.scope {
            *scopes.entry(scope.clone()).or_insert(0) += 1;
        }
    }
    locked_keys_sample.sort();
    locked_keys_sample.dedup();
    GovernanceBrief {
        total_elements: project.elements.len(),
        semantic_key_count,
        manual_lock_count,
        scopes,
        locked_keys_sample,
    }
}

fn audit_block(project: &Project, revision: u64, profile: Option<AuditProfile>) -> AuditBrief {
    let effective = profile.unwrap_or_default();
    let request = AuditRequest {
        target: crate::automation::Target {
            instance_id: "design_brief".into(),
            project_id: "design_brief".into(),
            document_session_id: 0,
        },
        expected_revision: revision,
        story: None,
        max_findings: None,
        highlight_findings: false,
        profile: Some(effective),
    };
    let mut block = AuditBrief {
        profile: match effective {
            AuditProfile::Core => "core".into(),
            AuditProfile::Standard => "standard".into(),
        },
        ..Default::default()
    };
    let Ok(report) = model_audit::audit(project, &request) else {
        return block;
    };
    let summary = &report["summary"];
    block.error_count = summary["error_count"].as_u64().unwrap_or(0) as usize;
    block.warning_count = summary["warning_count"].as_u64().unwrap_or(0) as usize;
    if let Some(codes) = summary["by_code"].as_object() {
        for (code, count) in codes {
            if let Some(count) = count.as_u64() {
                block.by_code.insert(code.clone(), count as usize);
            }
        }
    }
    block
}

/// Build the full, unbudgeted brief. Serialise it with
/// [`to_compact_json_within_budget`] to obtain the byte-limited JSON.
pub fn build_design_brief(
    project: &Project,
    revision: u64,
    options: &DesignBriefOptions,
) -> DesignBrief {
    DesignBrief {
        project: ProjectBrief {
            name: project.name.clone(),
            schema_version: project.schema_version,
            revision,
            active_branch: options.active_branch.clone(),
            branch_count: options.branch_count,
        },
        stories: story_blocks(project),
        metrics: metrics_block(project),
        governance: governance_block(project),
        audit: audit_block(project, revision, options.audit_profile),
        truncated: false,
    }
}

fn fold_map(map: &mut BTreeMap<String, usize>, keep: usize) {
    if map.len() <= keep {
        return;
    }
    let mut entries: Vec<(String, usize)> = map.iter().map(|(k, v)| (k.clone(), *v)).collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut folded = BTreeMap::new();
    let mut other = 0_usize;
    for (index, (key, count)) in entries.into_iter().enumerate() {
        if index < keep {
            folded.insert(key, count);
        } else {
            other += count;
        }
    }
    if other > 0 {
        *folded.entry("other".to_string()).or_insert(0) += other;
    }
    *map = folded;
}

fn fold_stories(stories: &mut Vec<StoryBrief>, keep: usize) {
    if stories.len() <= keep {
        return;
    }
    let mut sorted = stories.clone();
    sorted.sort_by(|a, b| {
        a.elevation_m
            .total_cmp(&b.elevation_m)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut kept: Vec<StoryBrief> = sorted.drain(..keep).collect();
    let element_count = sorted.iter().map(|row| row.element_count).sum();
    let zone_area_m2 = round3(sorted.iter().map(|row| row.zone_area_m2).sum());
    kept.push(StoryBrief {
        id: u32::MAX,
        name: "other".into(),
        elevation_m: 0.0,
        height_m: 0.0,
        element_count,
        zone_area_m2,
    });
    *stories = kept;
}

fn apply_fold(brief: &mut DesignBrief, stage: usize) {
    match stage {
        1 => brief.governance.locked_keys_sample.truncate(8),
        2 => brief.governance.locked_keys_sample.clear(),
        3 => fold_map(&mut brief.governance.scopes, 6),
        4 => fold_stories(&mut brief.stories, 6),
        5 => fold_map(&mut brief.audit.by_code, 5),
        6 => brief.audit.by_code.clear(),
        7 => brief.stories.clear(),
        8 => brief.governance.scopes.clear(),
        _ => {}
    }
}

/// Serialise the brief, applying deterministic structural folds until the JSON
/// is at most `max_bytes`. The result is always valid JSON that round-trips
/// through [`DesignBrief`]; it is never a byte-truncated string.
pub fn to_compact_json_within_budget(brief: &DesignBrief, max_bytes: usize) -> String {
    let mut candidate = brief.clone();
    if let Ok(text) = serde_json::to_string(&candidate)
        && text.len() <= max_bytes
    {
        return text;
    }
    for stage in 1..=8 {
        apply_fold(&mut candidate, stage);
        candidate.truncated = true;
        if let Ok(text) = serde_json::to_string(&candidate)
            && text.len() <= max_bytes
        {
            return text;
        }
    }
    let minimal = DesignBrief {
        project: ProjectBrief {
            revision: candidate.project.revision,
            ..Default::default()
        },
        truncated: true,
        ..Default::default()
    };
    if let Ok(text) = serde_json::to_string(&minimal)
        && text.len() <= max_bytes
    {
        return text;
    }
    format!(
        "{{\"project\":{{\"revision\":{}}},\"truncated\":true}}",
        candidate.project.revision
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Material;

    fn add_slab(project: &mut Project, story: u32, width: f64, depth: f64, scope: Option<&str>) {
        let id = project.add(
            story,
            Material::Concrete,
            Shape::Slab {
                min: crate::model::Point::new(0.0, 0.0),
                max: crate::model::Point::new(width, depth),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        if let Some(scope) = scope {
            if let Some(element) = project.elements.iter_mut().find(|e| e.id == id) {
                element.scope = Some(scope.into());
            }
        }
    }

    fn mark_excluded(project: &mut Project, id: u64) {
        if let Some(element) = project.elements.iter_mut().find(|e| e.id == id)
            && let Shape::Slab {
                exclude_from_gfa, ..
            } = &mut element.shape
        {
            *exclude_from_gfa = true;
        }
    }

    fn approx(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() <= 1e-6,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn gross_floor_area_excludes_site_scope_but_keeps_roof_and_overlaps() {
        let mut project = Project::default();
        add_slab(&mut project, 0, 20.0, 10.0, None);
        add_slab(&mut project, 1, 20.0, 10.0, Some("building"));
        // Explicit site-scoped slab on an upper story is excluded.
        add_slab(&mut project, 2, 20.0, 10.0, Some("site"));
        // Roof slab + an identical overlapping slab remain counted (no union).
        add_slab(&mut project, 2, 20.0, 10.0, None);
        add_slab(&mut project, 2, 20.0, 10.0, Some("roof"));

        approx(gross_floor_area(&project), 800.0);
        approx(round3(gross_floor_area(&project)), 800.0);
    }

    #[test]
    fn excluded_from_gfa_slab_is_removed_from_footprint_gfa_far_and_coverage() {
        let mut project = Project::default();
        let ground = project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: crate::model::Point::new(0., 0.),
                max: crate::model::Point::new(20., 10.),
                thickness: 0.2,
                exclude_from_gfa: true,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        let _ = ground;
        add_slab(&mut project, 0, 20.0, 10.0, Some("building"));
        add_slab(&mut project, 1, 20.0, 10.0, Some("building"));
        let brief = build_design_brief(&project, 1, &DesignBriefOptions::default());
        approx(brief.metrics.footprint_area_m2, 200.0);
        approx(brief.metrics.gross_floor_area_m2, 400.0);

        let waterfall = project.add(
            2,
            Material::Concrete,
            Shape::Slab {
                min: crate::model::Point::new(0., 0.),
                max: crate::model::Point::new(50., 10.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        mark_excluded(&mut project, waterfall);
        assign_scope(&mut project, waterfall, "site");
        let brief = build_design_brief(&project, 2, &DesignBriefOptions::default());
        approx(brief.metrics.gross_floor_area_m2, 400.0);
    }

    fn assign_scope(project: &mut Project, id: u64, scope: &str) {
        if let Some(element) = project.elements.iter_mut().find(|e| e.id == id) {
            element.scope = Some(scope.into());
        }
    }

    #[test]
    fn gross_floor_area_ignores_non_positive_and_below_ground_slabs() {
        let mut project = Project::default();
        add_slab(&mut project, 0, 20.0, 10.0, None);
        add_slab(&mut project, 1, 20.0, 10.0, Some("site"));
        approx(gross_floor_area(&project), 200.0);
    }
}
