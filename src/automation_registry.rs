//! Versioned wire commands; schemas and execution share these Rust types.
//! Converts to the existing BatchChange, never owns a live Project.
use crate::{
    editor::Editor,
    model::{Element, Material, OpeningKind, Point, Shape, SlabContour},
    model_service::{
        BatchChange, ElementReference, ElementTemplate, NamedElement, ReferencedCommand,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
mod discovered;
pub mod drafting;
pub use discovered::{DiscoveredBatch, discovered_schema};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct XY {
    pub x: f64,
    pub y: f64,
}
impl From<XY> for Point {
    fn from(p: XY) -> Self {
        Self::new(p.x, p.y)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Reference {
    Existing(u64),
    Temporary(String),
}
impl From<&Reference> for ElementReference {
    fn from(r: &Reference) -> Self {
        match r {
            Reference::Existing(id) => Self::Existing(*id),
            Reference::Temporary(name) => Self::Temporary(name.clone()),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "section", rename_all = "snake_case", deny_unknown_fields)]
pub enum Section {
    Rectangular { width: f64, depth: f64 },
    Circular { diameter: f64 },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inclination {
    /// Degrees above horizontal; 90 is vertical.
    pub slant_degrees: f64,
    /// Degrees from +Y; -90 points to +X.
    pub direction_degrees: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Geometry {
    Morph {
        spec: crate::morph::MorphSpec,
    },
    GridElement {
        spec: crate::grid_element::GridElementSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Spline {
        spec: crate::spline::SplineSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Dimension {
        #[schemars(schema_with = "drafting::dimension_schema")]
        spec: crate::annotation::AnnotationSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    LevelDimension {
        #[schemars(schema_with = "drafting::level_schema")]
        spec: crate::annotation::AnnotationSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    RadialDimension {
        #[schemars(schema_with = "drafting::radial_schema")]
        spec: crate::annotation::AnnotationSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    AngleDimension {
        #[schemars(schema_with = "drafting::angular_schema")]
        spec: crate::annotation::AnnotationSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Label {
        #[schemars(schema_with = "drafting::label_schema")]
        spec: crate::annotation::AnnotationSpec,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Railing {
        spec: crate::railing::RailingSpec,
    },
    Text {
        position: XY,
        text: String,
        /// Text em height in model metres, not paper millimetres.
        height: f64,
        #[serde(default)]
        angle_degrees: f64,
        #[serde(default = "drafting::unit_width")]
        width_factor: f64,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Line {
        start: XY,
        end: XY,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Arc {
        center: XY,
        radius: f64,
        start_angle_degrees: f64,
        /// Signed sweep: positive counterclockwise; nonzero and strictly less than 360 degrees.
        sweep_degrees: f64,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Circle {
        center: XY,
        radius: f64,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Fill {
        outline: Vec<XY>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    Hotspot {
        position: XY,
        #[serde(default)]
        style: Option<drafting::Style>,
    },
    GsmObject {
        instance: crate::gsm::instance::Input,
    },
    ConceptMass {
        outline: Vec<XY>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        height: f64,
        #[serde(default)]
        bottom_offset: f64,
    },
    Zone {
        /// Unicode room name; creates.name remains the ASCII transaction reference.
        space_name: String,
        purpose: String,
        outline: Vec<XY>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        #[serde(default = "crate::zones::default_height")]
        height: f64,
        #[serde(default)]
        bottom_offset: f64,
        #[serde(default)]
        label_position: Option<XY>,
        #[serde(default)]
        surface: Option<crate::zones::surfaces::ZoneSurface>,
    },
    Wall {
        start: XY,
        end: XY,
        thickness: f64,
        height: f64,
    },
    Slab {
        outline: Vec<XY>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        thickness: f64,
        #[serde(default)]
        elevation: f64,
    },
    Column {
        center: XY,
        section: Section,
        /// Vertical rise in metres, not inclined axis length. Section dimensions are normal to the axis.
        height: f64,
        #[serde(default)]
        bottom_offset: f64,
        #[serde(default)]
        axis_rotation_degrees: f64,
        inclination: Option<Inclination>,
    },
    Beam {
        start: XY,
        end: XY,
        width: f64,
        height: f64,
        #[serde(default)]
        top_offset: f64,
        #[serde(default)]
        slant_angle_degrees: f64,
    },
    Roof {
        outline: Vec<XY>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        pivot_start: XY,
        pivot_end: XY,
        rise_left: bool,
        pitch_degrees: f64,
        thickness: f64,
        #[serde(default)]
        pivot_offset: f64,
    },
    Stair {
        start: XY,
        end: XY,
        width: f64,
        total_rise: f64,
        risers: u16,
        slab_thickness: f64,
        handrail_height: f64,
    },
    Opening {
        host: Reference,
        opening: Opening,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        joinery: Option<crate::opening_joinery::OpeningJoinery>,
        width: f64,
        height: f64,
        sill: f64,
        offset: f64,
    },
    Polyline {
        points: Vec<XY>,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    Door,
    Window,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeMaterial {
    Concrete,
    Plaster,
    Timber,
}
impl From<NativeMaterial> for Material {
    fn from(m: NativeMaterial) -> Self {
        match m {
            NativeMaterial::Concrete => Self::Concrete,
            NativeMaterial::Plaster => Self::Plaster,
            NativeMaterial::Timber => Self::Timber,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub name: String,
    pub story: u32,
    pub layer: u32,
    pub material: NativeMaterial,
    pub geometry: Geometry,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Worksheet {
        edit: crate::worksheet::WorksheetEdit,
    },
    UseSurface {
        target: u64,
        slot: crate::surface_selection::Slot,
        surface: crate::surface_selection::Choice,
    },
    WallSurfaces {
        target: u64,
        enabled: bool,
        left: crate::surfaces::SurfaceId,
        right: crate::surfaces::SurfaceId,
        ends: crate::surfaces::SurfaceId,
    },
    ImportSurfaces {
        candidate_ids: Vec<String>,
    },
    CopyGsm {
        #[schemars(length(min = 1, max = 256))]
        targets: Vec<u64>,
        offset: XY,
        #[serde(default = "one_copy")]
        #[schemars(range(min = 1, max = 100))]
        copies: usize,
    },
    GsmLibraries {
        sources: Vec<crate::gsm::catalog::Registration>,
    },
    PatchSpatial {
        target: Reference,
        patch: crate::spatial_edit::SpatialPatch,
    },
    Constraint {
        edit: crate::constraints::Edit,
    },
    MassSpace {
        edit: crate::mass_spaces::Edit,
    },
    Diagram {
        edit: crate::diagrams::Edit,
    },
    Terrain {
        edit: crate::site::terrain::Edit,
    },
    Evidence {
        edit: crate::evidence::EvidenceEdit,
    },
    Program {
        edit: crate::program::ProgramEdit,
    },
    ApplySiteBoundary {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteBoundary,
    ApplySiteControlRegion {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteControlRegion,
    SetSiteContext {
        context: crate::site::SiteContext,
    },
    Set3dStyle {
        style: crate::view_settings::Model3dStyle,
    },
    Cutaway {
        edit: crate::cutaway::CutawayEdit,
    },
    SetStoryElevation {
        story: u32,
        elevation: f64,
    },
    Move {
        targets: Vec<Reference>,
        offset: XY,
    },
    Remove {
        targets: Vec<Reference>,
    },
    Update {
        target: Reference,
        geometry: Geometry,
    },
}
fn one_copy() -> usize {
    1
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeBatch {
    #[schemars(range(min = 1, max = 1))]
    pub version: u32,
    #[serde(default)]
    pub creates: Vec<Create>,
    #[serde(default)]
    pub edits: Vec<Edit>,
}
fn points(input: &[XY]) -> Vec<Point> {
    input.iter().copied().map(Into::into).collect()
}
impl Geometry {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Line { .. } => "line",
            Self::Arc { .. } => "arc",
            Self::Circle { .. } => "circle",
            Self::Fill { .. } => "fill",
            Self::Hotspot { .. } => "hotspot",
            Self::GsmObject { .. } => "gsm_object",
            Self::ConceptMass { .. } => "concept_mass",
            Self::Zone { .. } => "Zone",
            Self::Wall { .. } => "wall",
            Self::Slab { .. } => "slab",
            Self::Column { .. } => "column",
            Self::Beam { .. } => "beam",
            Self::Railing { .. } => "railing",
            Self::Morph { .. } => "morph",
            Self::Dimension { .. } => "dimension",
            Self::LevelDimension { .. } => "level_dimension",
            Self::RadialDimension { .. } => "radial_dimension",
            Self::AngleDimension { .. } => "angle_dimension",
            Self::Label { .. } => "label",
            Self::Spline { .. } => "spline",
            Self::GridElement { .. } => "grid_element",
            Self::Roof { .. } => "roof",
            Self::Stair { .. } => "stair",
            Self::Opening { .. } => "opening",
            Self::Polyline { .. } => "polyline",
        }
    }
    fn template(
        &self,
        editor: &Editor,
        existing: Option<&Element>,
        catalogue: Option<&crate::gsm::catalog::Catalogue>,
    ) -> Result<ElementTemplate, String> {
        if let Some(old) = existing {
            let unsupported = old.wall_contour.is_some()
                || old.slab_contour.as_ref().is_some_and(|c| {
                    c.arcs.iter().any(Option::is_some)
                        || c.holes.iter().any(|h| h.arcs.iter().any(Option::is_some))
                })
                || matches!(&old.shape, Shape::Beam { arc: Some(_), .. })
                || matches!(&old.shape,Shape::Polyline{arcs,..} if arcs.iter().any(Option::is_some));
            if matches!(&old.shape,Shape::ConceptMass{spec} if spec.is_locally_edited()) {
                return Err("This contour operation cannot preserve the local edge edits".into());
            }
            if unsupported {
                return Err("This native schema cannot update an existing curved variant; use its supported explicit command".into());
            }
        }
        let mut contour = None;
        let mut host = None;
        let shape = match self {
            Self::Morph { spec } => {
                // Full shell/self-intersection derivation belongs to the
                // shared prepare cache, not this pure wire lowering step.
                spec.validate_input()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err("Morph requires architectural model scope, not a worksheet".into());
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::Morph { .. })) {
                    return Err("Morph update requires an existing Morph; native type conversion is unsupported".into());
                }
                Shape::Morph { spec: spec.clone() }
            }
            Self::Railing { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Railing requires architectural model scope, not a worksheet".into(),
                    );
                }
                Shape::Railing { spec: spec.clone() }
            }
            Self::Dimension { .. }
            | Self::LevelDimension { .. }
            | Self::RadialDimension { .. }
            | Self::AngleDimension { .. }
            | Self::Label { .. }
            | Self::Spline { .. }
            | Self::GridElement { .. }
            | Self::Text { .. }
            | Self::Line { .. }
            | Self::Arc { .. }
            | Self::Circle { .. }
            | Self::Fill { .. }
            | Self::Hotspot { .. } => drafting::shape(self, existing)?,
            Self::GsmObject { instance } => {
                let instance = instance.resolve(&editor.project, catalogue)?;
                instance.validate()?;
                Shape::GsmObject {
                    spec: Box::new(instance.clone()),
                }
            }
            Self::ConceptMass {
                outline,
                holes,
                height,
                bottom_offset,
            } => Shape::ConceptMass {
                spec: crate::concept_mass::ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    arcs: vec![],
                    hole_arcs: vec![],
                    outline: points(outline),
                    holes: holes.iter().map(|p| points(p)).collect(),
                    height: *height,
                    bottom_offset: *bottom_offset,
                },
            },
            Self::Zone {
                space_name: _,
                purpose,
                outline,
                holes,
                height,
                bottom_offset,
                label_position,
                surface,
            } => Shape::Zone {
                spec: crate::zones::ZoneSpec {
                    surface: surface.clone().unwrap_or_else(|| {
                        if let Some(Element {
                            shape: Shape::Zone { spec },
                            ..
                        }) = existing
                        {
                            spec.surface.clone()
                        } else {
                            Default::default()
                        }
                    }),
                    purpose: purpose.clone(),
                    outline: points(outline),
                    holes: holes.iter().map(|p| points(p)).collect(),
                    height: *height,
                    bottom_offset: *bottom_offset,
                    label_position: label_position.map(Into::into),
                },
            },
            Self::Wall {
                start,
                end,
                thickness,
                height,
            } => Shape::Wall {
                start: (*start).into(),
                end: (*end).into(),
                thickness: *thickness,
                height: *height,
            },
            Self::Slab {
                outline,
                holes,
                thickness,
                elevation,
            } => {
                let c = SlabContour {
                    points: points(outline),
                    holes: holes
                        .iter()
                        .map(|h| SlabContour {
                            points: points(h),
                            ..Default::default()
                        })
                        .collect(),
                    elevation: *elevation,
                    ..Default::default()
                };
                let mut e = editor.slab_creation_candidate(c)?;
                contour = e.slab_contour.take();
                match e.shape {
                    Shape::Slab { min, max, .. } => Shape::Slab {
                        min,
                        max,
                        thickness: *thickness,
                    },
                    _ => unreachable!(),
                }
            }
            Self::Column {
                center,
                section,
                height,
                bottom_offset,
                axis_rotation_degrees,
                inclination,
            } => Shape::Column {
                center: (*center).into(),
                section: match section {
                    Section::Rectangular { width, depth } => {
                        crate::column::ColumnSection::Rectangular {
                            width: *width,
                            depth: *depth,
                        }
                    }
                    Section::Circular { diameter } => crate::column::ColumnSection::Circular {
                        diameter: *diameter,
                    },
                },
                height: *height,
                bottom_offset: *bottom_offset,
                axis_rotation: *axis_rotation_degrees,
                inclination: inclination.as_ref().map(|i| {
                    crate::column_inclination::ColumnInclination {
                        slant_degrees: i.slant_degrees,
                        direction_degrees: i.direction_degrees,
                    }
                }),
                plan: existing
                    .and_then(|e| {
                        if let Shape::Column { plan, .. } = &e.shape {
                            Some(plan.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default(),
            },
            Self::Beam {
                start,
                end,
                width,
                height,
                top_offset,
                slant_angle_degrees,
            } => Shape::Beam {
                start: (*start).into(),
                end: (*end).into(),
                width: *width,
                height: *height,
                top_offset: *top_offset,
                slant_angle: *slant_angle_degrees,
                arc: None,
            },
            Self::Roof {
                outline,
                holes,
                pivot_start,
                pivot_end,
                rise_left,
                pitch_degrees,
                thickness,
                pivot_offset,
            } => {
                let c = crate::roof_contour::RoofContour {
                    outer: points(outline),
                    holes: holes.iter().map(|h| points(h)).collect(),
                };
                let (min, max) = c.bounds().ok_or("Roof outline is empty")?;
                Shape::Roof {
                    spec: crate::roof::RoofSpec {
                        contour: Some(c),
                        min,
                        max,
                        pivot_start: (*pivot_start).into(),
                        pivot_end: (*pivot_end).into(),
                        rise_left: *rise_left,
                        pitch: *pitch_degrees,
                        thickness: *thickness,
                        pivot_offset: *pivot_offset,
                    },
                }
            }
            Self::Stair {
                start,
                end,
                width,
                total_rise,
                risers,
                slab_thickness,
                handrail_height,
            } => Shape::Stair {
                spec: crate::stairs::StairSpec {
                    start: (*start).into(),
                    end: (*end).into(),
                    width: *width,
                    total_rise: *total_rise,
                    risers: *risers,
                    slab_thickness: *slab_thickness,
                    handrail_height: *handrail_height,
                },
            },
            Self::Opening {
                host: h,
                opening,
                joinery: _,
                width,
                height,
                sill,
                offset,
            } => {
                host = Some(h.into());
                Shape::Opening {
                    host_wall: 0,
                    kind: match opening {
                        Opening::Door => OpeningKind::Door,
                        Opening::Window => OpeningKind::Window,
                    },
                    width: *width,
                    height: *height,
                    sill: *sill,
                    offset: *offset,
                }
            }
            Self::Polyline { points: p } => Shape::Polyline {
                points: points(p),
                arcs: vec![],
            },
        };
        if let Some(old) = existing {
            let same = std::mem::discriminant(&old.shape) == std::mem::discriminant(&shape);
            if !same {
                return Err("Update cannot change the native element type".into());
            }
        }
        let mut element = existing.cloned().unwrap_or_else(|| {
            editor.creation_candidate(editor.material, editor.wall_layer, shape.clone())
        });
        element.id = 0;
        element.shape = shape;
        if let Self::Zone { space_name, .. } = self {
            if space_name.trim().is_empty() || space_name.len() > 256 {
                return Err("Invalid space name".into());
            }
            element.name = space_name.clone();
        }
        if let Self::Opening {
            joinery: Some(settings),
            ..
        } = self
        {
            settings.validate()?;
            element.opening_joinery = Some(*settings);
        }
        element.slab_contour = contour;
        element.wall_contour = None;
        Ok(ElementTemplate { element, host })
    }
}
impl NativeBatch {
    pub fn lower(&self, editor: &Editor) -> Result<BatchChange, String> {
        self.lower_with_catalogue(editor, None)
    }
    pub(crate) fn lower_with_catalogue(
        &self,
        editor: &Editor,
        catalogue: Option<&crate::gsm::catalog::Catalogue>,
    ) -> Result<BatchChange, String> {
        if self.version != 1 {
            return Err("Unsupported native command schema version".into());
        }
        if self.creates.len() + self.edits.len() > 256 {
            return Err("Native batch exceeds 256 commands".into());
        }
        if let [
            Edit::CopyGsm {
                targets,
                offset,
                copies,
            },
        ] = self.edits.as_slice()
        {
            if !self.creates.is_empty() {
                return Err("GSM_COPY_REQUIRES_SEPARATE_BATCH".into());
            }
            if targets.is_empty()
                || targets.len() > 256
                || *copies == 0
                || *copies > 100
                || targets.len().saturating_mul(*copies) > 256
                || targets
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != targets.len()
            {
                return Err("GSM_COPY_INVALID_TARGETS_OR_COUNT".into());
            }
            if editor
                .project
                .edit_state
                .groups
                .iter()
                .any(|g| g.iter().any(|id| targets.contains(id)))
            {
                return Err("GSM_COPY_GROUPS_REQUIRE_NATIVE_GROUP_EDIT".into());
            }
            let scope = crate::view_settings::DesignOptionScope::active(
                editor.project.plan_options.active_design_option,
            );
            for id in targets {
                if editor.project.edit_state.display_order.contains_key(id) {
                    return Err("GSM_COPY_CUSTOM_DISPLAY_ORDER_REQUIRES_NATIVE_EDIT".into());
                }
                let e = editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .ok_or("GSM_COPY_TARGET_NOT_FOUND")?;
                if !scope.contains(e.design_option)
                    || e.worksheet != editor.project.plan_options.active_worksheet
                    || editor.project.drawings.reference_owner(*id).is_some()
                {
                    return Err("GSM_COPY_SOURCE_OUTSIDE_ACTIVE_CONTEXT".into());
                }
            }
            let command = crate::editing::EditCommand::Transform {
                offset: (*offset).into(),
                origin: Point::default(),
                angle: 0.,
                scale: 1.,
                mirror: false,
                copies: *copies,
            };
            let elements = crate::editing::gsm_preview_elements(editor, targets, &command)?;
            let order = editor
                .project
                .elements
                .iter()
                .filter(|e| targets.contains(&e.id))
                .map(|e| e.id)
                .collect::<Vec<_>>();
            let creates = elements
                .into_iter()
                .enumerate()
                .map(|(i, mut element)| {
                    element.id = 0;
                    NamedElement {
                        name: format!("copy_{}_{}", order[i % order.len()], i / order.len() + 1),
                        template: ElementTemplate {
                            element,
                            host: None,
                        },
                    }
                })
                .collect();
            return Ok(BatchChange {
                version: 1,
                creates,
                edits: Vec::new(),
            });
        }
        if self.edits.iter().any(|e| matches!(e, Edit::CopyGsm { .. })) {
            return Err("GSM_COPY_REQUIRES_SEPARATE_BATCH".into());
        }
        let mut creates = Vec::new();
        for c in &self.creates {
            let mut template = c.geometry.template(editor, None, catalogue)?;
            if !matches!(c.geometry, Geometry::Zone { .. }) {
                template.element.name = c.name.clone();
            }
            template.element.story = c.story;
            template.element.layer = crate::layers::ElementLayer(c.layer);
            template.element.material = c.material.into();
            creates.push(NamedElement {
                name: c.name.clone(),
                template,
            });
        }
        let mut edits = Vec::new();
        let mut surface_elements = std::collections::BTreeMap::<u64, crate::model::Element>::new();
        for edit in &self.edits {
            edits.push(match edit {
                Edit::Worksheet { edit } => ReferencedCommand::Worksheet { edit: edit.clone() },
                Edit::UseSurface {
                    target,
                    slot,
                    surface,
                } => {
                    let mut element = surface_elements
                        .get(target)
                        .cloned()
                        .or_else(|| {
                            editor
                                .project
                                .elements
                                .iter()
                                .find(|e| e.id == *target)
                                .cloned()
                        })
                        .ok_or("SURFACE_TARGET_NOT_FOUND")?;
                    let id = editor
                        .surface_choices
                        .choose(surface, &editor.project.surfaces)?;
                    crate::surface_selection::assign(&mut element, slot, id)?;
                    surface_elements.insert(*target, element.clone());
                    element.id = 0;
                    ReferencedCommand::Update {
                        target: ElementReference::Existing(*target),
                        template: ElementTemplate {
                            element,
                            host: None,
                        },
                    }
                }
                Edit::WallSurfaces {
                    target,
                    enabled,
                    left,
                    right,
                    ends,
                } => {
                    let mut element = editor
                        .project
                        .elements
                        .iter()
                        .find(|e| e.id == *target)
                        .cloned()
                        .ok_or("WALL_SURFACE_TARGET_NOT_FOUND")?;
                    if !matches!(element.shape, Shape::Wall { .. }) {
                        return Err("WALL_SURFACE_TARGET_NOT_WALL".into());
                    }
                    if element.wall_contour.is_some() {
                        return Err("WALL_SURFACE_CONTOUR_UNVERIFIED".into());
                    }
                    if [left, right, ends]
                        .iter()
                        .any(|id| editor.project.surfaces.surface(**id).is_none())
                    {
                        return Err("WALL_SURFACE_REFERENCE_NOT_FOUND".into());
                    }
                    let model = &mut element
                        .wall_settings
                        .get_or_insert_with(Default::default)
                        .model;
                    model.override_surfaces = *enabled;
                    model.left_surface = crate::surfaces::SurfaceRef::Id(*left);
                    model.right_surface = crate::surfaces::SurfaceRef::Id(*right);
                    model.end_surface = crate::surfaces::SurfaceRef::Id(*ends);
                    element.id = 0; // Existing target identity is assigned by the shared batch service.
                    ReferencedCommand::Update {
                        target: ElementReference::Existing(*target),
                        template: ElementTemplate {
                            element,
                            host: None,
                        },
                    }
                }
                Edit::ImportSurfaces { candidate_ids } => ReferencedCommand::ImportSurfaces {
                    candidate_ids: candidate_ids.clone(),
                },
                Edit::CopyGsm { .. } => return Err("GSM_COPY_REQUIRES_SEPARATE_BATCH".into()),
                Edit::PatchSpatial { target, patch } => ReferencedCommand::PatchSpatial {
                    target: target.into(),
                    patch: patch.clone(),
                },
                Edit::Terrain { edit } => ReferencedCommand::Terrain { edit: edit.clone() },
                Edit::Evidence { edit } => ReferencedCommand::Evidence { edit: edit.clone() },
                Edit::MassSpace { edit } => ReferencedCommand::MassSpaces { edit: edit.clone() },
                Edit::Constraint { edit } => ReferencedCommand::Constraint { edit: edit.clone() },
                Edit::Diagram { edit } => ReferencedCommand::Diagram { edit: edit.clone() },
                Edit::Program { edit } => ReferencedCommand::Program { edit: edit.clone() },
                Edit::ApplySiteBoundary { proposal } => ReferencedCommand::ApplySiteBoundary {
                    proposal: proposal.clone(),
                },
                Edit::DetachSiteBoundary => ReferencedCommand::DetachSiteBoundary,
                Edit::ApplySiteControlRegion { proposal } => {
                    ReferencedCommand::ApplySiteControlRegion {
                        proposal: proposal.clone(),
                    }
                }
                Edit::DetachSiteControlRegion => ReferencedCommand::DetachSiteControlRegion,
                Edit::GsmLibraries { sources } => ReferencedCommand::SetGsmLibraries {
                    sources: sources.clone(),
                },
                Edit::SetSiteContext { context } => ReferencedCommand::SetSiteContext {
                    context: context.clone(),
                },
                Edit::Set3dStyle { style } => ReferencedCommand::Set3dStyle { style: *style },
                Edit::Cutaway { edit } => ReferencedCommand::Cutaway { edit: edit.clone() },
                Edit::SetStoryElevation { story, elevation } => {
                    ReferencedCommand::SetStoryElevation {
                        story: *story,
                        elevation: *elevation,
                    }
                }
                Edit::Move { targets, offset } => ReferencedCommand::Move {
                    targets: targets.iter().map(Into::into).collect(),
                    offset: (*offset).into(),
                },
                Edit::Remove { targets } => ReferencedCommand::Remove {
                    targets: targets.iter().map(Into::into).collect(),
                },
                Edit::Update { target, geometry } => {
                    let original = match target {
                        Reference::Existing(id) => editor
                            .project
                            .elements
                            .iter()
                            .find(|e| e.id == *id)
                            .cloned(),
                        Reference::Temporary(name) => creates
                            .iter()
                            .find(|e| e.name == *name)
                            .map(|e| e.template.element.clone()),
                    }
                    .ok_or("Update target not found")?;
                    ReferencedCommand::Update {
                        target: target.into(),
                        template: geometry.template(editor, Some(&original), catalogue)?,
                    }
                }
            });
        }
        Ok(BatchChange {
            version: 1,
            creates,
            edits,
        })
    }
}
pub const COMMANDS: [&str; 26] = [
    "wall",
    "slab",
    "column",
    "beam",
    "roof",
    "stair",
    "opening",
    "polyline",
    "zone",
    "concept_mass",
    "gsm_object",
    "text",
    "line",
    "arc",
    "circle",
    "fill",
    "hotspot",
    "dimension",
    "level_dimension",
    "radial_dimension",
    "angle_dimension",
    "label",
    "spline",
    "grid_element",
    "railing",
    "morph",
];
/// Geometry creates include authored spaces alongside eight construction/drawing types; project edits are discoverable
/// separately and cannot masquerade as registered creation geometry.
pub fn command_names() -> Vec<&'static str> {
    COMMANDS
        .into_iter()
        .chain([
            "get_object_tool",
            "detect_gsm_libraries",
            "list_installed_gsm_libraries",
            "inspect_gsm_library",
            "inspect_surface_catalog",
            "import_surfaces",
            "wall_surfaces",
            "use_surface",
            "query_gsm_library",
            "evaluate_gsm_object",
            "gsm_libraries",
            "copy_gsm",
            "patch_spatial",
            "constraint",
            "story_elevation",
            "3d_style",
            "cutaway",
            "mass_space",
            "site_context",
            "diagram",
            "worksheet",
            "publication",
            "prepare_publication_change",
            "query_publication",
            "publish_pdf",
            "get_publication_result",
            "program",
            "evidence",
            "terrain",
            "apply_site_boundary",
            "detach_site_boundary",
            "apply_site_control_region",
            "detach_site_control_region",
        ])
        .collect()
}
pub fn schema() -> Value {
    serde_json::to_value(schemars::schema_for!(NativeBatch)).expect("schema serializes")
}
pub fn preview_schema() -> Value {
    serde_json::to_value(schemars::schema_for!(
        crate::automation_change::PreviewResult
    ))
    .expect("schema serializes")
}
fn referenced_defs(variant: &Value, definitions: &Value) -> Value {
    fn collect(value: &Value, refs: &mut std::collections::BTreeSet<String>) {
        match value {
            Value::Object(map) => {
                if let Some(name) = map
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|s| s.strip_prefix("#/$defs/"))
                {
                    refs.insert(name.to_owned());
                }
                for value in map.values() {
                    collect(value, refs);
                }
            }
            Value::Array(values) => {
                for value in values {
                    collect(value, refs);
                }
            }
            _ => {}
        }
    }
    let mut pending = std::collections::BTreeSet::new();
    let mut result = serde_json::Map::new();
    collect(variant, &mut pending);
    while let Some(name) = pending.pop_first() {
        if result.contains_key(&name) {
            continue;
        }
        if let Some(definition) = definitions.get(&name) {
            collect(definition, &mut pending);
            result.insert(name, definition.clone());
        }
    }
    Value::Object(result)
}
pub fn describe(name: &str) -> Option<Value> {
    if name == "worksheet" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(json!({
            "name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,
            "output_schema":preview_schema(),"units":{"id":"DrawingDocument worksheet identity","name":"UTF-8 text; no length unit"},
            "usage":"Put operation=worksheet with edit.action=create/rename/remove in change.edits of prepare_native_change or prepare_discovered_change. A worksheet batch contains only worksheet edits and no creates.",
            "semantics":"Independent metric worksheet; not a model-linked Detail/Section or imported image page. Shared pure planner returns DrawingDocument, committed by the existing typed SetDrawings transaction. Create allocates the existing shared drawing ID without changing active view. Name is nonblank, at most 256 UTF-8 bytes, no control characters; exact input is preserved. Rename/remove require exact expected_name. Removal refuses active worksheets and any element, CAD, image, external-reference, saved-view or Trace dependency; never cascade-delete or silently clear references. Multiple worksheet edits compose in order. Query get_context.worksheets for IDs/names and active_worksheet for current scope. No project cache or independent history.",
            "preconditions":["explicit current target and expected revision","explicit write permission","exact expected_name for rename/remove"],
            "effects":{"prepare":"immutable preview; project, IDs and history unchanged","commit":"atomic shared model transaction and one Undo","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "errors":["INVALID_WORKSHEET","WORKSHEET_INVALID_NAME","WORKSHEET_NOT_FOUND","WORKSHEET_NAME_CONFLICT","WORKSHEET_ACTIVE","WORKSHEET_REFERENCED","WORKSHEET_REQUIRES_SEPARATE_BATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED"],
            "unsupported":"Model-linked generation, image-page removal, cascading deletion and implicit view activation are outside this command."
        }));
    }
    if let Some(description) = crate::publication_api::description(name) {
        return Some(description);
    }
    if name == "copy_gsm" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"parameters_schema":input,"input_schema":input,"output_schema":preview_schema(),"units":{"offset":"m"},"usage":"Use as the only change.edits entry, with no creates. Existing ungrouped GSM target IDs with default display order, XY offset, copies=1..100; at most 256 output instances.","semantics":"Reuses the same pure typed GSM edit planner as native Option drag and the existing shared create/prepare/commit/cancel/safe-undo transaction. Preserves source identity, parameters and instance metadata; server assigns stable new IDs/random context. Sources never change. Grouped objects, custom display order, references and objects outside the active worksheet/option refuse explicitly. Unknown outcomes query the original request_id; reads never renew authorization."}),
        );
    }
    if name == "inspect_surface_catalog" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::gsm::surface_catalog::Inspect),"semantics":"Offline Surface Catalog libpack/lcf or GSM asset adapter. Inspection leaves the project unchanged; explicit install/update persists OA local library assets. Source reads require a pinned installed converter. Browse members then select relative member. action.kind=install converts the explicit catalog once into durable OA local assets, with per-member failures. update explicitly refreshes from the source; list_installed lists these libraries; installed with id browses/selects without any source or converter; installed_all searches all installed surface libraries with identity-prefixed member keys. Project import still requires prepare/commit. Returns candidate_id plus actual Basic RGB, embedded texture summary, source hashes and limits. No running Archicad. Cached extraction and lazy selected conversion run on a worker, never viewport repaint. Use import_surfaces in prepare_native_change; read admission is not write authorization."}),
        );
    }
    if name == "wall_surfaces" || name == "use_surface" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"parameters_schema":input,"input_schema":input,"output_schema":preview_schema(),"semantics":if name=="use_surface" {"Direct installed candidate or project surface assignment. Slot is element/wall_left/wall_right/wall_ends/object_material(parameter)/zone/slab_edge(index). Candidate materialization and assignment share one atomic prepare/commit/cancel/undo. No temporary display handles are persisted. Same-name assets stay distinct; authored project values are retained. Target, revisions and permission checks remain mandatory."}else{"Existing straight wall surface overrides by project SurfaceId. Left/right follow baseline direction; ends includes caps. Shared UpdateElement transaction, prepare/commit/cancel/undo and document permissions. Does not alter wall solids. Unknown ids, nonwalls and curved/polygon wall overrides reject. Read wall_surfaces projection to verify."}}),
        );
    }
    if name == "import_surfaces" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"parameters_schema":input,"input_schema":input,"output_schema":preview_schema(),"semantics":"1–32 candidate_ids from inspect_surface_catalog. Shared undoable SurfaceLibrary import; deduplicates identical immutable content, never by name. Prepare returns surface_change with assigned OA ids; confirm/cancel uses existing permissions, context and original request_id. Snapshot retains embedded images independently of the source/cache. Limits: 128 images/project, 16MiB encoded image payload, 32MiB document. Material bindings reference these OA SurfaceIds explicitly, never AC indices."}),
        );
    }
    if name == "evaluate_gsm_object" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::gsm::query::Request),"semantics":"Read-only parameter evaluation using the same independent Rust kernel as native objects. Frozen definition reference or small embedded input, bound to target and expected_revision at request acceptance. No file IO, Archicad process, project mutation or write authorization. Returns definition-local metres/degrees, input identity, warnings and bounded geometry pages; evaluated_with_limits never means complete compatibility. OpenBrep may consume this boundary for strict local verification; its HSF source edits stay in OpenBrep. Re-read target/revision before any project change; use prepare_native_change/commit/cancel for insertion, never treat evaluation as a commit."}),
        );
    }
    if name == "query_gsm_library" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::gsm::catalog::Query),"semantics":"Read the host-owned admitted catalogue without disk access or evaluation. Search/paginate definitions; exact definition_id distinguishes same names. limit=1 for paginated parameters or compatible immutable instance. Reloading a library changes admission identity; never infer identity from name. No model change or write authorization."}),
        );
    }

    if name == "inspect_gsm_library" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::gsm::catalog::Inspect),"semantics":"Read-only explicit file/folder admission on worker. Returns entries with typed instance and compatibility error. No running Archicad. First import requires hash-pinned LP_XMLConverter; later loads use durable OA local definitions without source or converter. refresh=true explicitly updates from source and retains the last usable installation on failure. Source files are never modified. Use gsm_object.instance with definition_id, parameters, position (m), rotation_degrees and bottom_offset (m) to reference this immutable host definition in prepare_native_change. Saved project definitions resolve by the same ID after reopening; unloaded or unknown IDs reject. Embedded instance input remains supported for small authored definitions; confirm/cancel using existing immutable operation protocol. Only verified numeric scalar parameters are editable; errors never become static geometry success."}),
        );
    }
    if name == "get_object_tool" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::automation::Target),"semantics":"Read host-owned per-document object tool defaults and settings draft without evaluation or model writes. Modify using invoke_workbench_command tool.object_settings and its discovered action schema; expected_generation protects intervening native edits. Project writes retain the original transaction and permission mechanism."}),
        );
    }
    if name == "list_installed_gsm_libraries" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":{"type":"object","additionalProperties":false},"semantics":"List durable OA-local GSM definitions. No source/converter access, execution or project write. inspect_gsm_library with the returned registration uses installed definitions; refresh=true explicitly reads the source and preserves the last usable snapshot on failure."}),
        );
    }
    if name == "detect_gsm_libraries" {
        return Some(
            json!({"name":name,"version":1,"method":name,"input_schema":{"type":"object","additionalProperties":false},"semantics":"Explicit read-only detection in known installation folders; returns library roots and converter path/hash. Does not start Archicad, scan the whole disk or grant write permission."}),
        );
    }

    if name == "gsm_libraries" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"usage":"Put this edit in change.edits of prepare_native_change; prepare then commit/cancel with the existing permission and operation identity. get_context.gsm_libraries reads confirmed sources.","semantics":"Replace the explicit source list as one undoable project setting. Absolute local paths and hash-pinned installed converter only; no scan, source writes, resource packaging or evaluation during the transaction. Saving/reopening preserves sources. Relocation does not replace frozen definitions of placed instances. Loading remains the explicit read-only inspect_gsm_library call."}),
        );
    }
    if name == "patch_spatial" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"units":{"height":"m","bottom_offset":"m"},"usage":"Use this edit in change.edits with target and typed patch; query_model spatial_edit returns current actual envelope and supported fields.","semantics":"Only explicit non-null parameters change; omitted parameters, contours, holes, arcs, surfaces and metadata are preserved. Concept mass height/bottom_offset use the same authored-envelope adapter as native 3D editing, including local deformation/polyhedra. Zone height is clear height. Not statutory building height or compliance. Edits resolve in batch order, including temporary creates. Empty/type-mismatched/invalid patches reject the whole batch. Existing locks, scope, revision/context and manual-edit write authorization remain enforced. Preview and immutable commit/cancel/safe undo use existing operation identity; reading fresh data never renews permission."}),
        );
    }
    if name == "evidence" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"semantics":"Shared undoable declared source quote/annotation and typed element/program-row links. Exact previous note required. Annotation edits preserve link baseline; refresh is explicit. Changed/missing links remain readable and do not block model edits. Model-only input is unverified; native repository import separately rechecks original DOCX text/hash. No source/client/survey approval is inferred."}),
        );
    }
    if name == "terrain" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m","area":"m2"},"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"semantics":"Shared undoable terrain import, numeric vertex edit or removal. Explicit source unit/frame and exact expected prior terrain; no survey approval. Rejects XY overlap, degeneracy and nonmanifold edges. User-edited geometry cannot be reimported. Missing/hole/outside terrain elevation remains unknown."}),
        );
    }
    if name == "constraint" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"units":{"height":"m","clearance":"m","footprint_area_sum":"m2"},"semantics":"Quantified design conditions over explicit ConceptMass or Zone objects / one candidate. Parameter height is not statutory building height. Area sums use real footprint holes, overlap counted separately, never net/statutory floor area. Spacing requires two explicit objects in one story/candidate, with a bounded ConceptMass-only exception for one Main shared object and one candidate member; different nonempty alternatives and mixed-scope area/height remain unsupported; reference boundary clearance uses the declared editable boundary and does not certify legal status. Missing thresholds, targets, sources/applicability remain unknown; NA requires a current explicit cited declaration. Cited Run additionally requires current original-byte and exact-quote admission at preparation and confirmation; an expired source lease cannot commit. Put alone preserves the previous report without executing. Default remote raw/native/discovered prepare and commit verify originals on the existing background source reader, recheck the original context/authorization after IO, and retain the server preview/payload/request identity. Missing, rejected or changed originals return CITED_ORIGINAL_UNAVAILABLE before intent; queries of an already committed request remain available without re-execution. Design-assumption Runs do not require originals. Put and Run use shared validation/preview/commit/undo, exact check SHA guards; stored reports have input fingerprints and become stale after dependencies change. Query current state/freshness via query_project_rules section checks, not a stale row's historic result. No original-source authority, mandatory coverage or project compliance pass; native19 when checks exist."}),
        );
    }
    if name == "mass_space" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"units":{"length":"m","area":"m2"},"semantics":"Explicit concept mass to editable Zone association in the same story/option. Create preserves the exact footprint/holes, uses explicit assumed clear height, leaves source geometry intact. LinkExisting checks containment but never authorizes geometry regeneration. Refresh requires the exact link SHA and original unchanged Zone fingerprint; user-edited spaces are never overwritten by reading a fresh revision. Missing/source/scope changes remain inspectable; detach keeps geometry. Shared preview/commit/undo, native17 when links exist. No inferred floor count, wall thickness, surveyed facts, approved use or statutory area."}),
        );
    }
    if name == "diagram" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m","area":"m2","volume":"m3"},"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"semantics":"Read-only linked Zone/concept-mass figure from an exact option/story/domain (not main-plus-option). Optional zone_functions presentation groups exact declared purpose text, stable colour/IDs/area; explicit unknown-purpose annotation is neutral and never edits Zone declarations or implies approved use. Optional exploded_axon uses checked authored prisms in fixed isometric projection with explicit bounded xyz display offsets in mm, never moving model coordinates or changing quantities; object separation is not a storey elevation or measured distance. Optional constraint_overlay (native20) derives the current candidate ConceptMass/Zone check snapshot using shared check definitions and row states; known failures/unknowns are never a project compliance pass. Stored cited results remain unknown without a live original read; original availability is not a permanent figure certificate. Condition/report/model changes make the figure stale; refresh retains its identity. Other/unlocated scopes remain explicit. Optional site_location/setback_study capture existing Site declarations and editable boundary Polyline; site domain allows exact current story/option authored spaces/masses or boundary-only context. A setback study requires source boundary, 0..100000 mm and explicit design assumption, sampled round inward buffer with all parts/holes/empty result retained; not a legal line, approved boundary, buildable area or compliance check. Missing boundary/reference/north remains unknown. Configure uses the exact prior record SHA and does not refresh stale source. Report edits create/update/delete a project-bound ordered template of existing linked figure IDs and chapter headings, using the exact prior report SHA for update/delete; missing references remain explicit, without new geometry, automatic refresh, PDF layout or compliance. Shared preview, commit, undo and persistence; exact record SHA guard for refresh/rename/delete. Snapshot remains inspectable when stale/missing; export requires current inputs. Authored quantities include overlaps separately, never compliance/net floor area. Catalogue declarations do not prove original-byte reads or approvals."}),
        );
    }
    if name == "program" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"area":"m2"},"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"semantics":"Shared undoable functional program import/edit/remove. Exact expected state, stable sheet/key and imported baselines protect user edits. Source declarations are unapproved; formulas are unknown. Native import verifies immutable source mapping; no Zone creation or statutory area claim."}),
        );
    }
    if matches!(
        name,
        "apply_site_boundary"
            | "detach_site_boundary"
            | "apply_site_control_region"
            | "detach_site_control_region"
    ) {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m","area":"m2"},"parameters_schema":input,"input_schema":input,"output_schema":preview_schema(),"usage":"Use this edit in change.edits. Native source preview verifies bytes/units before declaring the same proposal.","semantics":"One shared undoable Polyline+site provenance transaction. Declaration is not survey approval. Replace requires exact expected previous boundary and refuses user-edited or locked outlines. Detach keeps the Polyline. Projection frame must match the current site reference."}),
        );
    }
    if name == "site_context" {
        let root = schema();
        let edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "set_site_context")?
            .clone();
        let mut definitions = referenced_defs(&edit, &root["$defs"]);
        let mut input = edit;
        input["$defs"] = definitions.take();
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m","angle":"degrees"},"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"usage":"Use set_site_context in change.edits. Values are declared references, never survey approval.","semantics":"One undoable validated project-header change. Preserve every model coordinate and element. Grid rotation is model XY to projected EN counterclockwise; true north is separate and clockwise from model +Y. Missing references stay unknown; preview site_context_change shows full before/after. Control residual consistency is not source approval.","effects":{"prepare":"no mutation","commit":"shared Editor transaction and journal","cancel":"discard immutable preview","undo":"unchanged top transaction only"}}),
        );
    }
    if name == "cutaway" {
        let root = schema();
        let mut edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "cutaway")?
            .clone();
        edit["$defs"] = referenced_defs(&edit, &root["$defs"]);
        return Some(json!({
            "name":name,"version":1,"native_type":false,
            "units":{"length":"m","angle":"degrees"},"coordinate_space":"project",
            "input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),
            "usage":"Put this edit in change.edits of prepare_native_change or prepare_discovered_change; then commit_change or cancel_operation. Read confirmed state from get_context.cutaway.",
            "preconditions":["explicit target and unchanged document session","expected model revision","existing native write authorization","enable Cutaway before AddPlane","at most nine planes"],
            "semantics":"View clipping only; source elements and authored quantities are unchanged. Retain normal dot position_m <= offset_m; input normal and offset are normalized together. OffsetPlane moves positively along the unit normal. RotatePlane uses a right-hand axis through the explicit origin and angle in degrees (-3600..3600). Stable plane IDs survive edits and deletion never resets next_id. Total visibility and show_planes are independent; hiding handles keeps cuts effective, disabling cuts preserves planes. Settings edits compose in batch order. CutSurfaceAttributes stores both custom surface and pen even when use_element_attributes is true; the surface must exist, pen is 1..255.",
            "effects":{"prepare":"immutable preview with cutaway_change before/after; no project mutation or history","commit":"one shared SetOptions transaction and Undo","cancel":"discard uncommitted preview","undo":"only unchanged top transaction; later edits cause UNDO_CONFLICT"},
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","WRITE_AUTHORIZATION_SUSPENDED","INVALID_CUTAWAY","NO_CHANGE","UNDO_CONFLICT"],
            "example":{"version":1,"edits":[{"operation":"cutaway","edit":{"action":"set_enabled","enabled":true}},{"operation":"cutaway","edit":{"action":"add_plane","normal":[0,0,1],"offset_m":3.0}}]}
        }));
    }
    if name == "3d_style" {
        let root = schema();
        let mut edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "set3d_style")?
            .clone();
        edit["$defs"] = referenced_defs(&edit, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),"usage":"Set view presentation through change.edits; no geometry change. Shared preview, commit, cancel and Undo."}),
        );
    }
    if name == "story_elevation" {
        let root = schema();
        let edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "set_story_elevation")?
            .clone();
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m","area":"m2","angle":"degrees"},
            "input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),
            "usage":"Put this object in change.edits of prepare_native_change or prepare_discovered_change. It is an edit, never a creates.geometry command.",
            "semantics":"Set one existing story's absolute project elevation in metres. Preserve story ID/name and every element's relative parameters. No automatic upper-story cascade or wall resizing; explicitly batch required wall updates. Refuse missing story, nonfinite/out-of-range elevation, or locked elements on a moved story. One shared atomic transaction/Undo. Preview story_changes lists before/after elevations and world-geometry affected IDs; receipt changed_ids includes those IDs. No-op elevation changes produce no standalone transaction.",
            "preconditions":["explicit current target and expected revision","existing story; absolute elevation within -10000..10000m","fresh context guard for context-dependent input"],
            "effects":{"prepare":"immutable preview, no model/history change","commit":"existing Editor transaction and durable operation journal","cancel":"existing preview cancellation","undo":"unchanged top transaction only"}}),
        );
    }
    if !COMMANDS.contains(&name) {
        return None;
    }
    let root = schema();
    let variant = root["$defs"]["Geometry"]["oneOf"]
        .as_array()?
        .iter()
        .find(|v| v["properties"]["type"]["const"] == name)?
        .clone();
    let definitions = referenced_defs(&variant, &root["$defs"]);
    let mut parameters = variant.clone();
    parameters["properties"].as_object_mut()?.remove("type");
    if let Some(required) = parameters["required"].as_array_mut() {
        required.retain(|v| v != "type");
    }
    let parameters_schema = json!({"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[parameters],"$defs":definitions});
    if name == "morph" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"vertices":"m; project XY, Z relative to owning story","surface_area":"m2","material_volume":"m3","ray_distance":"m"},
            "coordinate_space":"project XY; story-relative Z",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native Morph with authoritative indexed vertices and outward oriented triangular faces. Requires one connected closed 2-manifold shell; concavity and through-holes (nonzero genus) are supported. Separate/nested shells, duplicate vertices/faces, nonmanifold topology, degenerate triangles and self-intersection refuse. Complete spec replacement preserves element identity, story, layer and metadata; updates cannot change any native Shape type. Lowering performs bounded structural validation; prepare performs full derived-shell validation before any mutation. query_model fields=shape returns the exact original vertices/faces. Nominal area is total triangle surface area; material volume is the closed polyhedral solid volume, not its bounding box. Plan queries use actual projected triangles and mesh edges, never a convex hull or fictitious single outline. Ray hits are physical metre distances independent of direction magnitude; invalid queries remain errors.",
            "limits":{"vertices":[4,crate::morph::MAX_VERTICES],"faces":[4,crate::morph::MAX_FACES],"coordinate_abs_exclusive_m":100000,"intersection_face_pairs_max":crate::morph::MAX_FACES*(crate::morph::MAX_FACES-1)/2},
            "preconditions":["explicit current target/revision and original write authorization","fresh expected_context_revision","existing writable architectural story/layer; worksheet creation refuses","full snapshot validation succeeds before prepare","prepare then immutable commit"],
            "effects":{"prepare":"no model/history/ID consumption","commit":"one typed shared transaction and Undo","cancel":"discard original uncommitted preview","undo":"unchanged top transaction only"},
            "unsupported":"Open surfaces, separate or nested shells, implicit welding/repair, NURBS/curved faces, booleans and per-face material assignment are not implemented. Concave marquee clipping is unsupported and errors; convex and height clipping use the actual mesh. Single-plan-outline requests refuse instead of inventing geometry. Numeric tolerances are f64 engineering bounds, not an exact-arithmetic proof.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL","INVALID_MORPH","INVALID_MORPH_SCOPE","INVALID_MORPH_RAY","MORPH_CLIP_FAILED","MORPH_PLAN_REQUIRES_TRIANGLES"]
        }));
    }
    if name == "railing" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,"units":{"length":"m"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native Railing element with one authoritative spec. Straight horizontal baseline; rectangular posts at both endpoints and equal intervals ceil(length/post_spacing). post_spacing is a maximum centre spacing; post_depth runs along the baseline and post_width across it. bottom_offset is relative to the owning story. height is the automatic top rail upper face; posts stop at its underside. rail_top_heights are optional intermediate upper faces relative to baseline bottom. All rails use rail_width across the baseline and vertical rail_height. Components are derived surfaces, never separate Project elements. Update replaces the full spec while preserving element identity and metadata. query_model fields=shape reads exact parameters; quantities reports nominal length and unknown net material volume.",
            "limits":{"max_components":crate::railing::MAX_COMPONENTS,"max_intermediate_rails":crate::railing::MAX_INTERMEDIATE_RAILS,"dimensions_m":[0.01,100.0]},
            "preconditions":["explicit current target/revision and existing write permission","architectural model scope; creation in worksheets refuses","existing writable story/layer","prepare before immutable commit"],
            "effects":{"prepare":"no mutation or IDs consumed","commit":"one typed shared transaction and Undo","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "unsupported":"Curved/slanted segments, associative hosts, configurable nodes/endings, nonrectangular profiles and net boolean material volume are not implemented; gaps are not solids.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
    if name == "grid_element" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"coordinates":"m","radius_m":"model m","text_height_m":"model m","line_width_mm":"paper mm"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native planar Drafting GridElement in the current story/worksheet. start/end are marker centres even when markers are disabled. Enabled markers inset the visible axis by radius_m at each respective endpoint. Each enabled end displays the same authored label centred at its endpoint, horizontal in project XY. Text height and radius are model metres; text may extend outside its circle and is never silently resized. Only line_pattern=solid is supported, with no fill. Duplicate labels are allowed and do not renumber or modify other axes. This element does not modify global construction/snap grid_settings. Complete spec replacement preserves identity, ownership and metadata; omitted style preserves existing style and cross-subtype updates refuse. Paths and text are derived, not separate persisted elements. Baseline length is the distance between authored centres; visible axis length excludes enabled marker radii, never includes marker circumference.",
            "limits":{"label_characters":crate::grid_element::MAX_LABEL_CHARS,"label_utf8_bytes":crate::grid_element::MAX_LABEL_BYTES,"radius_and_text_height_m":[0.0001,100.0],"coordinate_abs_exclusive_m":100000,"derived_points":crate::grid_element::MAX_DERIVED_POINTS,"circle_tolerance_m":crate::grid_element::PLAN_TOLERANCE_M},
            "preconditions":["explicit current target/revision and original write permission","fresh required expected_context_revision for current worksheet placement","existing writable story/layer","length exceeds enabled marker radii plus 0.000001m and complete derivation remains in model bounds","prepare then immutable commit"],
            "effects":{"prepare":"no mutation or ID consumption","commit":"shared typed transaction and one Undo","cancel":"discard preview","undo":"unchanged top transaction only"},
            "unsupported":"No automatic numbering, cross-storey grid system, curved axis, dashed pattern, 3D entity or structural-analysis association. Circle paths are bounded display approximations; glyph bounds depend on shared text layout.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
    if name == "spline" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"coordinates":"m","length":"m","line_width_mm":"paper mm"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native Drafting Spline. Authoritative spec stores basis=cubic_bezier, ordered cubic segments with start/control1/control2/end and closed. Adjacent endpoints must match exactly; closed requires matching first and last endpoints. C0 joins are allowed; C1 continuity is not forced. Update replaces the complete spec, preserves element identity and metadata, and cannot change the drafting subtype. Omitted style preserves existing style; fill colour refuses. Display samples and lengths are derived, never persisted as control geometry. query_model fields=shape returns exact authored parameters; fields=spline returns derived path, bounds and length. Length is a numeric estimate with f64 engineering error allowance, not exact arc length or a certified interval. Bounds use analytic extrema with a numerical outward allowance, not an infinite-precision enclosure proof.",
            "limits":{"segments":[1,crate::spline::MAX_SEGMENTS],"derived_points":crate::spline::MAX_DERIVED_POINTS,"sampling_tolerance_m":crate::spline::PLAN_TOLERANCE_M,"coordinate_abs_exclusive_m":100000},
            "preconditions":["explicit current target/revision and original write permission","fresh required expected_context_revision for current worksheet placement","existing writable story/layer","bounded snapshot derivation succeeds before prepare","prepare then immutable commit"],
            "effects":{"prepare":"no mutation or ID consumption","commit":"shared typed transaction and one Undo","cancel":"discard preview","undo":"unchanged top transaction only"},
            "unsupported":"Natural spline, NURBS, rational weights, automatic smoothing and cross-tool conversion are not implemented. Finite subdivision-budget exhaustion refuses instead of silently degrading accuracy.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
    if drafting::is_annotation_command(name) {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","angle":"degrees","text_height_m":"model m","marker_size_m":"model m","line_width_mm":"paper mm"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native Drafting Annotation with mode=static and an authoritative complete spec. dimension accepts only geometry.kind=linear; level_dimension=level; radial_dimension=radial; angle_dimension=angular; label=label. Linear value is abs(dot(end-start,unit(axis_degrees))), not diagonal length. Signed level value is elevation_m-datum_m, not inferred from the drawing position or home story. Radial value is radius_m with R prefix. Angular value is the directed modulo-360 sweep using clockwise; reflex angles are allowed, zero/full turns refuse. Label text is authored and coincident anchor/position explicitly omit its leader. Dimension text is derived; arbitrary value or text_override fields refuse. Geometry, markers and text runs are derived, never separate persisted elements. Update replaces the full spec and must preserve the annotation subtype, element identity and metadata. Omitted style preserves existing style; fill colour is unsupported.",
            "preconditions":["explicit current target/revision and original write permission","fresh expected_context_revision for current worksheet placement","existing writable story/layer","prepare then immutable commit"],
            "effects":{"prepare":"no mutation or ID consumption","commit":"shared typed transaction and one Undo","cancel":"discard preview","undo":"unchanged top transaction only"},
            "limits":{"length_decimals":[0,6],"angle_decimals":[0,6],"label_utf8_bytes":crate::annotation::MAX_TEXT_BYTES,"derived_points":crate::annotation::MAX_DERIVED_POINTS},
            "unsupported":"Static coordinates only. No BIM association, source rebinding, rich text, chain dimension or custom dimension-value override; this does not complete associative-dimension support. XY transforms preserve explicitly authored vertical elevation/datum values.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
    if drafting::is_command(name) {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","angle":"degrees","text_height":"model m","line_width_mm":"paper mm"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "output_applies_to":"prepare_native_change success structured result",
            "semantics":"Native 2D Drafting element. Create and update use the existing validated atomic transaction; geometry is authoritative and plan display is derived. Text height is model metres, angle is counterclockwise degrees, width_factor is dimensionless; no automatic paper-size conversion. Arc uses centre/radius/start angle/signed sweep; circle stores four exact quarter-circle arcs, never a polygon approximation. Fill is one outer ring minus holes. Update is complete geometry replacement restricted to the same drafting subtype (text/line/arc/circle/fill/hotspot); mixed or unrecognized paths reject. Omitted style preserves existing style on update and uses defaults on create; explicit style replaces the style. Existing provenance, element identity, story, layer and other metadata are retained. New elements use current worksheet scope. Read query_model fields=shape for exact native parameters; arc/circle readback is Path points/arcs, not sampled display lines. These are 2D document objects, not architectural solids or a text-layout compatibility claim.",
            "preconditions":["explicit current instance/document target and expected revision","fresh expected_context_revision for active worksheet or context-dependent input","existing writable story/layer","explicit write authorization; preparation never grants it"],
            "effects":{"prepare":"immutable preview; no IDs or history consumed","commit":"shared typed atomic transaction and one Undo","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"],
            "unsupported":"No 3D solid, associative annotation, spline, rich text/font compatibility or cross-tool type conversion. Degenerate geometry and invalid holes/units reject."
        }));
    }
    Some(
        json!({"name":name,"version":1,"units":{"length":"m","area":"m2","angle":"degrees"},"coordinate_space":"project","input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},"parameters_schema":parameters_schema,"output_schema":preview_schema(),"output_applies_to":"prepare_native_change success structured result, not an element created by describe_command","preconditions":["explicit instance/document target","expected revision","fresh expected_context_revision for selection/current-story dependent input","existing writable story/layer","prepare then immutable commit"],"concept_mass_semantics":if name=="concept_mass" {json!({"boundary":"authored straight polygon minus through holes; not a bounding box proxy", "height":"vertical envelope rise in metres; bottom_offset relative to home story", "footprint":"geometric footprint minus through holes, not floor or space area", "volume":"geometric envelope volume, not construction material or habitable space", "relationships":"no automatic Zone association; no floor count or facade/opening inference", "scope":"explicit concept intent, not surveyed/approved facts"})}else{Value::Null},"zone_semantics":if name=="zone" {json!({"space_name":"Unicode geometry.space_name; creates.name is only the ASCII transaction reference", "number":"Z plus stable element ID", "boundary":"explicit outline with holes; not associated with walls", "height":"clear height, default 3m; bottom_offset relative to home story", "label":"optional label_position; null finds an interior point automatically", "surface":"optional opaque solid RGB/name or inherit construction material. Omitted on update preserves the existing surface. Explicit inherit resets it. Separate from purpose/category and construction material; no texture or transparency support.", "area":"geometric boundary area minus holes", "volume":"area times clear height; not material volume", "analysis":"use analyze_spaces for overlap, near boundaries and explicit-domain coverage; no door/code compliance claim"})} else {Value::Null},"semantics":"native type; existing shared geometry, validation, atomic BatchChange, one undo; creates resolve together then edits in order. Update is a complete geometry replacement preserving identity/story/layer/material/other metadata; every geometry field is required unless schema supplies a default. Read shape plus slab_contour for complete slab outline, holes, arcs, edge settings and elevation; wall_contour exposes optional authored wall contours. Do not infer editable contours from display bounds. Remove of a host wall cascades to its hosted openings; preview changes and dependencies list the affected elements; any locked dependent rejects the batch. Move of a wall carries hosted geometry through its host reference; moving an opening alone follows the existing host-axis rules.","effects":{"prepare":"immutable preview; no IDs consumed, no history change","commit":"atomic shared typed transaction; one Undo; dependent opening hosts resolved together","cancel":"removes uncommitted preview; no rollback after commit","undo":"only unchanged top transaction; later edits cause UNDO_CONFLICT"},"errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","WRITE_AUTHORIZATION_SUSPENDED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL","PREVIEW_CAPACITY","BATCH_LIMIT"],"unsupported":"variants absent from schema are not silently approximated; advanced curved creates, multi-plane roofs, multi-flight stairs are outside this v1. Existing unsupported curved parameters cannot be replaced through this schema."}),
    )
}
