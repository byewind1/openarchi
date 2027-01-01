//! Loss-aware adapter from frozen CAD entities to native, editable 2D elements.
//! Preparation may validate/reparse frozen assets. Confirmation only rechecks the
//! application baseline and returns one atomic command batch; no source is edited.
use crate::{
    cad_reference::{self as cad, Source, Underlay},
    command::ModelCommand,
    drafting::DraftingSpec,
    layers::{ARCHICAD_LAYER, ElementLayer, LayerDocument},
    model::{Element, Material, ModelAdapter, Point, Project, Shape},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod clipping;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerMode {
    DrawingLayer { layer: u32 },
    ImportEmbeddedLayers,
}
impl Default for LayerMode {
    fn default() -> Self {
        Self::DrawingLayer {
            layer: ARCHICAD_LAYER,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExplodeOptions {
    pub keep_original: bool,
    pub layers: LayerMode,
    pub accept_partial: bool,
    pub story: u32,
}
impl Default for ExplodeOptions {
    fn default() -> Self {
        Self {
            keep_original: true,
            layers: LayerMode::default(),
            accept_partial: false,
            story: 0,
        }
    }
}
/// Saved reference-import/display diagnostics are retained verbatim for context.
/// They do not describe whether the current native explode converted an entity.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceDisplayDiagnostics {
    pub omitted: BTreeMap<String, usize>,
    pub warnings: BTreeSet<String>,
}
#[derive(Clone, Debug)]
pub struct PreparedExplode {
    pub created_ids: Vec<u64>,
    pub source_count: usize,
    pub created_count: usize,
    /// Exact source primitives wholly outside the active frame; not conversion failures.
    pub clipped_out_count: usize,
    /// Source primitives whose editable output was geometrically cut by the frame.
    pub clipped_source_count: usize,
    pub omitted: BTreeMap<String, usize>,
    pub warnings: BTreeSet<String>,
    pub source_display_diagnostics: SourceDisplayDiagnostics,
    /// DWG conversion cannot establish completeness of the frozen original.
    /// This is uncertainty, not a count of native conversion failures.
    pub source_coverage_unknown: bool,
    pub requires_review: bool,
    pub keep_original: bool,
    commands: Vec<ModelCommand>,
    expected: Underlay,
    source: Source,
    worksheet: Option<u64>,
    next_id: u64,
    layers: LayerDocument,
    accepted: bool,
}
impl PreparedExplode {
    pub fn commands(&self) -> &[ModelCommand] {
        &self.commands
    }
    /// The explicit review is part of confirmation, not a bypass of source checks.
    pub fn accept_partial_review(&mut self, accepted: bool) {
        self.accepted = accepted;
    }
    pub fn confirm_commands(&self, project: &Project) -> Result<Vec<ModelCommand>, String> {
        target(project, self.expected.id, &self.expected)?;
        if project.next_id != self.next_id
            || project.layers != self.layers
            || project.plan_options.active_worksheet != self.worksheet
            || project
                .drawings
                .cad_sources
                .iter()
                .find(|s| s.id == self.source.id)
                != Some(&self.source)
        {
            return Err("CAD explode preview is stale; prepare it again".into());
        }
        if self.created_count == 0 {
            return Err("No visible CAD entities can be exploded into native elements".into());
        }
        if self.requires_review && !self.accepted {
            return Err("Review CAD explode omissions and substitutions before confirming".into());
        }
        if self.source_coverage_unknown && !self.keep_original {
            return Err(
                "Keep the original CAD drawing when source conversion coverage is unverified"
                    .into(),
            );
        }
        if !self.omitted.is_empty() && !self.keep_original {
            return Err(
                "Keep the original CAD drawing when not all entities can be exploded".into(),
            );
        }
        Ok(self.commands.clone())
    }
}
fn target<'a>(project: &'a Project, id: u64, expected: &Underlay) -> Result<&'a Underlay, String> {
    let underlay = project
        .drawings
        .cad_underlays
        .iter()
        .find(|u| u.id == id)
        .ok_or("CAD drawing no longer exists")?;
    if underlay != expected || expected.id != id {
        return Err("CAD explode preview is stale; prepare it again".into());
    }
    if underlay.locked {
        return Err("Unlock the CAD drawing before exploding it".into());
    }
    if !underlay.visible || project.plan_options.active_worksheet != Some(underlay.worksheet) {
        return Err("Activate the visible CAD drawing worksheet before exploding it".into());
    }
    underlay.transform.validate()?;
    Ok(underlay)
}
fn world_spec(spec: &DraftingSpec, underlay: &Underlay) -> Result<DraftingSpec, String> {
    let t = &underlay.transform;
    let origin = Point::new(t.anchor[0], t.anchor[1]);
    let mut result = spec.clone();
    // Work locally before scaling, so remote survey coordinates do not get
    // reintroduced and subtracted in project metres after rotation.
    result.translate_unchecked(Point::new(-origin.x, -origin.y));
    result.transform(Point::new(0., 0.), t.angle, t.metres_per_unit, false, t.xy)?;
    Ok(result)
}
fn source_data(source: &Source) -> Result<cad::Data, String> {
    if let Some(data) = &source.data {
        if data.version == cad::PARSER_VERSION
            && data.exact_complete
            && data.source_sha256 == source.dxf.sha256
        {
            // The retained original/DXF identities are still checked on preparation.
            source.original.bytes()?;
            source.dxf.bytes()?;
            cad::validate_data(data)?;
            return Ok((**data).clone());
        }
    }
    let mut loaded = source.clone();
    loaded.load()?;
    loaded
        .data
        .as_ref()
        .filter(|d| d.exact_complete)
        .map(|d| (**d).clone())
        .ok_or_else(|| "Exact CAD source geometry is unavailable; relink the frozen source".into())
}
pub fn prepare_explode(
    project: &Project,
    id: u64,
    expected: &Underlay,
    options: &ExplodeOptions,
) -> Result<PreparedExplode, String> {
    let underlay = target(project, id, expected)?;
    if !project.stories.iter().any(|s| s.id == options.story) {
        return Err("CAD explode target story does not exist".into());
    }
    let source = project
        .drawings
        .cad_sources
        .iter()
        .find(|s| s.id == underlay.source)
        .ok_or("CAD source no longer exists")?;
    let data = source_data(source)?;
    let mut omitted = data.exact_losses.clone();
    let mut warnings = data.exact_warnings.clone();
    // A saved v3 reference report says, for example, that POINT was not
    // displayed and SOLID was an outline. Both now have native geometry. Never
    // merge that historic display report into current native explode losses.
    let source_display_diagnostics = SourceDisplayDiagnostics {
        omitted: source.report.omitted.clone(),
        warnings: source.report.warnings.clone(),
    };
    let source_coverage_unknown = source.report.converter.is_some()
        || source
            .linked_path
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case("dwg"))
        || source
            .report
            .warnings
            .iter()
            .any(|v| v.starts_with("DWG provider may omit"));
    if source_coverage_unknown {
        warnings.insert("DWG conversion coverage is unverified; keep the original drawing".into());
    }
    if data
        .report
        .warnings
        .iter()
        .any(|v| v.starts_with("Native Z values projected"))
    {
        warnings.insert("CAD Z values are projected into the 2D worksheet".into());
    }
    if data
        .report
        .warnings
        .contains("Polyline widths/thickness shown as vector paths")
    {
        warnings
            .insert("CAD polyline widths and thickness become editable centerline paths".into());
    }
    if data
        .report
        .warnings
        .contains("Legacy text encoding: replacement characters present")
    {
        warnings.insert(
            "CAD text decoding contains replacement characters; verify text against the original"
                .into(),
        );
    }
    let mut layers = project.layers.clone();
    let mut embedded = BTreeMap::<String, u32>::new();
    if let LayerMode::DrawingLayer { layer } = options.layers {
        if !layers.layers.iter().any(|l| l.id == layer)
            || layers.is_locked(layer)
            || !layers.is_visible(layer)
        {
            return Err("Choose an unlocked visible layer for exploded CAD elements".into());
        }
    }
    if matches!(options.layers, LayerMode::ImportEmbeddedLayers) {
        let count = data
            .exact_primitives
            .iter()
            .filter(|p| !underlay.hidden_layers.contains(&p.layer))
            .map(|p| p.layer.to_lowercase())
            .collect::<BTreeSet<_>>()
            .len();
        if layers.next_id.checked_add(count as u32).is_none() {
            return Err("CAD layer IDs exhausted".into());
        }
    }
    let frame_geometry = underlay
        .frame
        .as_ref()
        .map(|frame| frame.geometry())
        .transpose()?;
    let mut clipped_out_count = 0usize;
    let mut clipped_source_count = 0usize;
    let mut elements = Vec::new();
    let mut next_id = project.next_id;
    let source_count = data
        .exact_primitives
        .iter()
        .filter(|p| !underlay.hidden_layers.contains(&p.layer))
        .count();
    for primitive in &data.exact_primitives {
        if underlay.hidden_layers.contains(&primitive.layer) {
            continue;
        }
        let source_specs =
            if let (Some(frame), Some(frame_geometry)) = (&underlay.frame, &frame_geometry) {
                match clipping::clip(&primitive.spec, frame, frame_geometry) {
                    Ok(result) => {
                        if result.specs.is_empty() {
                            clipped_out_count += 1;
                        } else if result.changed {
                            clipped_source_count += 1;
                        }
                        result.specs
                    }
                    Err(reason) => {
                        *omitted.entry(reason).or_default() += 1;
                        continue;
                    }
                }
            } else {
                vec![primitive.spec.clone()]
            };
        for source_spec in source_specs {
            let spec = match world_spec(&source_spec, underlay) {
                Ok(spec) => spec,
                Err(reason) => {
                    *omitted
                        .entry(format!("Native validation: {reason}"))
                        .or_default() += 1;
                    continue;
                }
            };
            let layer = match options.layers {
                LayerMode::DrawingLayer { layer } => layer,
                LayerMode::ImportEmbeddedLayers => {
                    *embedded
                        .entry(primitive.layer.to_lowercase())
                        .or_insert_with(|| {
                            // Import an independent unlocked layer; do not modify an existing
                            // same-named project layer or inherit its hidden/locked state.
                            let base = format!("CAD · {} · {}", source.name, primitive.layer);
                            let mut name = base.clone();
                            let mut suffix = 1;
                            while layers
                                .layers
                                .iter()
                                .any(|l| l.name.to_lowercase() == name.to_lowercase())
                            {
                                name = format!("{base} {suffix}");
                                suffix += 1;
                            }
                            layers.new_layer(&name, None)
                        })
                }
            };
            if elements.len().saturating_add(project.elements.len()) >= 100_000 {
                return Err(
                "CAD explode exceeds the native project element limit; keep the original drawing"
                    .into(),
            );
            }
            let id = next_id;
            next_id = next_id
                .checked_add(1)
                .ok_or("CAD explode element IDs exhausted")?;
            elements.push(Element {
                worksheet: Some(underlay.worksheet),
                id,
                name: format!("CAD {}", primitive.identity),
                story: options.story,
                material: Material::Concrete,
                layer: ElementLayer(layer),
                renovation: Default::default(),
                design_option: None,
                wall_settings: None,
                wall_contour: None,
                slab_contour: None,
                opening_joinery: None,
                semantic_key: None,
                manual_lock: false,
                scope: None,
                compiled_from: None,
                manual_override: false,
                shape: Shape::Drafting { spec },
            });
        }
    }
    if elements.len().saturating_add(project.elements.len()) > 100_000 {
        return Err(
            "CAD explode exceeds the native project element limit; keep the original drawing"
                .into(),
        );
    }
    // Source expansion is a bounded preparation action, never a mouse-frame task.
    // Preflight the same native serializer used by Save so a successful explode
    // cannot create a project that immediately exceeds the existing file limit.
    let created_ids = elements.iter().map(|e| e.id).collect::<Vec<_>>();
    let mut candidate = project.clone();
    candidate.next_id = next_id;
    candidate.elements.extend(elements.iter().cloned());
    if created_ids.len() > 1 {
        candidate.edit_state.groups.insert(0, created_ids.clone());
    }
    candidate.layers = layers.clone();
    if !created_ids.is_empty() && !options.keep_original {
        candidate.drawings.cad_underlays.retain(|u| u.id != id);
    }
    crate::storage::JsonAdapter.export(&candidate)?;
    let mut commands = Vec::new();
    if layers != project.layers {
        validate_layers_update(&project.layers, &layers)?;
        commands.push(ModelCommand::SetLayers { document: layers });
    }
    if !elements.is_empty() {
        commands.push(ModelCommand::AddElements {
            elements,
            group: true,
        });
    }
    if !created_ids.is_empty() && !options.keep_original {
        let mut document = project.drawings.clone();
        document.cad_underlays.retain(|u| u.id != id);
        commands.push(ModelCommand::SetDrawings { document });
    }
    let requires_review = !omitted.is_empty() || !warnings.is_empty();
    Ok(PreparedExplode {
        created_count: created_ids.len(),
        clipped_out_count,
        clipped_source_count,
        created_ids,
        source_count,
        omitted,
        warnings,
        source_display_diagnostics,
        source_coverage_unknown,
        requires_review,
        keep_original: options.keep_original,
        commands,
        expected: expected.clone(),
        source: source.clone(),
        worksheet: project.plan_options.active_worksheet,
        next_id: project.next_id,
        layers: project.layers.clone(),
        accepted: options.accept_partial,
    })
}
/// This command is intentionally additive: existing attributes and combinations
/// cannot be replaced or silently remapped while importing drawing layers.
pub fn validate_layers_update(before: &LayerDocument, after: &LayerDocument) -> Result<(), String> {
    if before.categories != after.categories
        || before.combinations != after.combinations
        || before.active_combination != after.active_combination
        || after.next_id < before.next_id
        || before.layers.iter().any(|old| !after.layers.contains(old))
    {
        return Err("CAD layer import must preserve existing project layers".into());
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for layer in &after.layers {
        if !ids.insert(layer.id)
            || !names.insert(layer.name.to_lowercase())
            || layer.name.trim().is_empty()
            || layer.name.len() > 4096
            || layer.id >= after.next_id
            || layer
                .category
                .is_some_and(|id| !after.categories.iter().any(|c| c.id == id))
        {
            return Err("Invalid imported CAD layer document".into());
        }
        if !before.layers.iter().any(|l| l.id == layer.id)
            && (layer.protected
                || layer.id < before.next_id
                || layer.status.locked
                || !layer.status.visible)
        {
            return Err("Invalid imported CAD layer status or identity".into());
        }
    }
    Ok(())
}
