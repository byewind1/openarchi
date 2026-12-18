//! Interactive schedules: persisted definitions over one authoritative model.
//! Rows are recomputed derived queries — never a stored second model. Only the
//! definition (filters) is project state; every quantity is read live from the
//! shared geometry sources at query time, exactly like `query_model`.
use crate::model::{Element, Project};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One saved schedule: element filters shown as a grouped element table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleDefinition {
    /// Unique, non-empty display name (Chinese or English), max 256 chars.
    pub name: String,
    /// Element kinds to include, matching `Element::kind()` names
    /// ("Wall", "Slab", …). Empty means every kind.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Story ids to include. Empty means every story.
    #[serde(default)]
    pub stories: Vec<u32>,
}

/// Live per-element quantities attached by the caller's geometry source.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScheduleQuantities {
    /// Nominal length for linear kinds (walls, beams, polylines…).
    pub length_m: Option<f64>,
    /// Nominal area for areal kinds (footprint minus holes).
    pub area_m2: Option<f64>,
    /// Envelope/material volume for volumetric kinds.
    pub volume_m3: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScheduleRow {
    pub id: u64,
    pub kind: &'static str,
    pub story: u32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_m2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_m3: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct ScheduleTotals {
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_m: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub area_m2: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_m3: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScheduleTable {
    pub name: String,
    pub rows: Vec<ScheduleRow>,
    pub totals: ScheduleTotals,
}

impl ScheduleDefinition {
    /// Shared validation for stored definitions and CLI input: name rules,
    /// kind whitelist and story existence. Project-level uniqueness is checked
    /// by [`validate_definition_list`].
    pub fn validate(&self, project: &Project) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty() || self.name.len() > 256 {
            return Err("Schedule name must be 1..=256 characters".into());
        }
        for kind in &self.kinds {
            if !crate::automation::ELEMENT_KINDS.contains(&kind.as_str()) {
                return Err(format!("Unknown schedule kind: {kind}"));
            }
        }
        for story in &self.stories {
            if !project.stories.iter().any(|s| s.id == *story) {
                return Err(format!("Unknown schedule story: {story}"));
            }
        }
        Ok(())
    }
}

/// Validate a complete replacement list (unique trimmed names).
pub fn validate_definition_list(
    project: &Project,
    schedules: &[ScheduleDefinition],
) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for definition in schedules {
        definition.validate(project)?;
        if !names.insert(definition.name.trim().to_owned()) {
            return Err(format!(
                "Duplicate schedule name: {}",
                definition.name.trim()
            ));
        }
    }
    Ok(())
}

/// Refuse removing or renaming a schedule still referenced by a publication
/// layout. The error names the referencing layout so the caller can fix it
/// instead of leaving a dangling layout source.
pub fn validate_schedule_references(
    project: &Project,
    schedules: &[ScheduleDefinition],
) -> Result<(), String> {
    let names: std::collections::BTreeSet<&str> = schedules.iter().map(|d| d.name.trim()).collect();
    for layout in &project.drawings.publication.layouts {
        if let Some(crate::publication::LayoutSource::Schedule { schedule_name, .. }) =
            &layout.source
            && !names.contains(schedule_name.trim())
        {
            return Err(format!(
                "Schedule '{}' is still referenced by A3 layout '{}'; update or remove that layout before deleting or renaming the schedule",
                schedule_name.trim(),
                layout.name
            ));
        }
    }
    Ok(())
}

/// Elements matching the definition, ordered by story, kind, then id so the
/// table is stable across identical models.
pub fn matching_elements<'a>(
    project: &'a Project,
    definition: &ScheduleDefinition,
) -> Vec<&'a Element> {
    let mut elements: Vec<&Element> = project
        .elements
        .iter()
        .filter(|e| {
            (definition.kinds.is_empty() || definition.kinds.iter().any(|k| k == e.kind()))
                && (definition.stories.is_empty() || definition.stories.contains(&e.story))
        })
        .collect();
    elements.sort_by(|a, b| (a.story, a.kind(), a.id).cmp(&(b.story, b.kind(), b.id)));
    elements
}

/// Build the read-only table. Quantities come from the caller's live geometry
/// source; the model itself is never touched.
pub fn table(
    project: &Project,
    definition: &ScheduleDefinition,
    mut quantities: impl FnMut(&Element) -> ScheduleQuantities,
) -> ScheduleTable {
    let mut totals = ScheduleTotals::default();
    let rows: Vec<ScheduleRow> = matching_elements(project, definition)
        .into_iter()
        .map(|e| {
            let q = quantities(e);
            if q.length_m.is_some() || q.area_m2.is_some() || q.volume_m3.is_some() {
                totals.length_m = add(totals.length_m, q.length_m);
                totals.area_m2 = add(totals.area_m2, q.area_m2);
                totals.volume_m3 = add(totals.volume_m3, q.volume_m3);
            }
            totals.count += 1;
            ScheduleRow {
                id: e.id,
                kind: e.kind(),
                story: e.story,
                name: e.name.clone(),
                length_m: q.length_m,
                area_m2: q.area_m2,
                volume_m3: q.volume_m3,
            }
        })
        .collect();
    ScheduleTable {
        name: definition.name.trim().to_owned(),
        rows,
        totals,
    }
}

/// Live quantities from one derived geometry source; mirrors the projection
/// used by `query_model` quantities so both callers never disagree.
pub fn quantities_from_source(
    source: &crate::derivation_cache::GeometrySource,
) -> ScheduleQuantities {
    use crate::derivation_cache::NominalMeasure as M;
    let (length_m, area_m2) = match source.nominal_measure() {
        M::LengthM(value) => (Some(value), None),
        M::AreaM2(value) => (None, Some(value)),
    };
    let volume_m3 = source
        .material_volume_m3()
        .or_else(|| source.concept_volume_m3())
        .or_else(|| match source {
            crate::derivation_cache::GeometrySource::Zone(g) => Some(g.volume_m3),
            _ => source.void_volume_m3(),
        });
    ScheduleQuantities {
        length_m,
        area_m2,
        volume_m3,
    }
}

fn add(base: Option<f64>, value: Option<f64>) -> Option<f64> {
    match (base, value) {
        (Some(a), Some(b)) => Some(a + b),
        (None, Some(b)) => Some(b),
        (a, None) => a,
    }
}
