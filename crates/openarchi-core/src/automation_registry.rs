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
/// Wire input for one optional arc segment; radius is positive metres.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcInput {
    pub radius: f64,
    pub clockwise: bool,
    pub large_arc: bool,
}
impl ArcInput {
    fn segment(&self) -> Result<Option<crate::model::ArcSegment>, String> {
        if !self.radius.is_finite() || self.radius <= 0. {
            return Err("Invalid arc radius".into());
        }
        Ok(Some(crate::model::ArcSegment {
            radius: self.radius,
            clockwise: self.clockwise,
            large_arc: self.large_arc,
        }))
    }
}
fn ramp_slab_thickness() -> f64 {
    0.18
}
fn ramp_side_wall_thickness() -> f64 {
    0.10
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Reference {
    Existing(u64),
    Temporary(String),
    SemanticKey(String),
}
fn resolve_ref(
    r: &Reference,
    editor: &Editor,
    creates: &[NamedElement],
) -> Result<ElementReference, String> {
    match r {
        Reference::Existing(id) => Ok(ElementReference::Existing(*id)),
        Reference::Temporary(name) => Ok(ElementReference::Temporary(name.clone())),
        Reference::SemanticKey(key) => {
            let trimmed = key.trim();
            if trimmed.is_empty() {
                return Err(format!(
                    "SEMANTIC_KEY_INVALID:semantic_key {key:?} must not be empty|Provide a non-empty semantic_key matching an element, or use kind=existing / kind=temporary"
                ));
            }
            if let Some(el) =
                crate::governance::find_element_by_semantic_key(&editor.project, trimmed)
            {
                return Ok(ElementReference::Existing(el.id));
            }
            if let Some(created) = creates
                .iter()
                .find(|c| c.template.element.semantic_key.as_deref() == Some(trimmed))
            {
                return Ok(ElementReference::Temporary(created.name.clone()));
            }
            Err(format!(
                "SEMANTIC_KEY_NOT_FOUND:No element with semantic_key {trimmed:?} in active document|Call get_design_brief or query_model to inspect available semantic_keys, or reference an existing element id"
            ))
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
    VoidOpening {
        spec: crate::void_opening::VoidOpeningSpec,
    },
    WallEnd {
        spec: crate::wall_end::WallEndSpec,
    },
    CornerWindow {
        spec: crate::corner_window::CornerWindowSpec,
    },
    Skylight {
        spec: crate::skylight::SkylightSpec,
    },
    Mesh {
        spec: crate::mesh_element::MeshSpec,
    },
    Shell {
        spec: crate::shell_element::ShellSpec,
    },
    CurtainWall {
        spec: crate::curtain_wall::CurtainWallSpec,
    },
    Lamp {
        spec: crate::lamp::LampSpec,
    },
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
        /// Per-outline-segment arc metadata, parallel to `outline`: `arcs[i]`
        /// curves the segment `outline[i] -> outline[i+1]` (wrapping). Empty
        /// means all straight. Hole boundaries remain straight polygons.
        #[serde(default)]
        arcs: Vec<Option<ArcInput>>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        height: f64,
        #[serde(default)]
        bottom_offset: f64,
        #[serde(default)]
        exclude_from_gfa: Option<bool>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arc: Option<ArcInput>,
        #[serde(default, skip_serializing_if = "crate::beam::is_zero")]
        bottom_offset: f64,
        /// Optional body alignment relative to the start/end reference line.
        /// Omitted keeps the historic centre reference line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference_line: Option<WallReferenceLineInput>,
    },
    Slab {
        outline: Vec<XY>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        arcs: Vec<Option<ArcInput>>,
        #[serde(default)]
        holes: Vec<Vec<XY>>,
        thickness: f64,
        #[serde(default)]
        elevation: f64,
        #[serde(default)]
        exclude_from_gfa: Option<bool>,
        /// Outer-plan corner fillet radius (m); omitted preserves existing or 0 on create.
        #[serde(default)]
        corner_radius: Option<f64>,
        /// Top-edge bevel size (m); omitted preserves existing or 0 on create.
        #[serde(default)]
        top_chamfer: Option<f64>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        arc: Option<ArcInput>,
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
        #[serde(default, skip_serializing_if = "crate::stairs::StairKind::is_straight")]
        kind: crate::stairs::StairKind,
        #[serde(default, skip_serializing_if = "crate::beam::is_zero")]
        bottom_offset: f64,
    },
    Ramp {
        start: XY,
        end: XY,
        width: f64,
        #[serde(default)]
        bottom_offset: f64,
        total_rise: f64,
        #[serde(default = "ramp_slab_thickness")]
        slab_thickness: f64,
        #[serde(default)]
        side_wall_height: f64,
        #[serde(default = "ramp_side_wall_thickness")]
        side_wall_thickness: f64,
        /// Straight (default) or a two-flight U/L switchback with a seamless
        /// half-platform. Omitted keeps the historic straight flight.
        #[serde(default, skip_serializing_if = "crate::ramp::RampKind::is_straight")]
        kind: crate::ramp::RampKind,
        /// Half-platform depth along the flight axis at the turn. Omitted uses
        /// `width`; only turn ramps read it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        landing_depth: Option<f64>,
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
    Void,
}
/// Which face of the wall body rides the drawn start/end reference line.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WallReferenceLineInput {
    Center,
    Inside,
    Outside,
}
impl WallReferenceLineInput {
    fn value(self) -> crate::wall::WallReferenceLine {
        match self {
            Self::Center => crate::wall::WallReferenceLine::Center,
            Self::Inside => crate::wall::WallReferenceLine::Inside,
            Self::Outside => crate::wall::WallReferenceLine::Outside,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeMaterial {
    Concrete,
    Plaster,
    Timber,
    Greenery,
    Paving,
    Glass,
    Road,
    Soil,
    Metal,
    Fabric,
    BlackIron,
    Aluminium,
    WhitePlaster,
}
impl From<NativeMaterial> for Material {
    fn from(m: NativeMaterial) -> Self {
        match m {
            NativeMaterial::Concrete => Self::Concrete,
            NativeMaterial::Plaster => Self::Plaster,
            NativeMaterial::Timber => Self::Timber,
            NativeMaterial::Greenery => Self::Greenery,
            NativeMaterial::Paving => Self::Paving,
            NativeMaterial::Glass => Self::Glass,
            NativeMaterial::Road => Self::Road,
            NativeMaterial::Soil => Self::Soil,
            NativeMaterial::Metal => Self::Metal,
            NativeMaterial::Fabric => Self::Fabric,
            NativeMaterial::BlackIron => Self::BlackIron,
            NativeMaterial::Aluminium => Self::Aluminium,
            NativeMaterial::WhitePlaster => Self::WhitePlaster,
        }
    }
}
fn is_false_bool(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub name: String,
    pub story: u32,
    pub layer: u32,
    /// Built-in snake_case material, legacy name, project surface name, or
    /// decimal SurfaceId. The project surface library resolves it at lowering.
    pub material: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "is_false_bool")]
    pub manual_lock: bool,
    pub geometry: Geometry,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    UpsertSurface {
        name: String,
        color: [u8; 3],
        transparency: u8,
    },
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<crate::view_settings::Model3dStyle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        zone_3d_display: Option<crate::view_settings::Zone3dDisplayMode>,
        /// 3D edge line width in whole pixels, clamped to 1..=5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        line_width_px: Option<u8>,
    },
    SetSchedules {
        schedules: Vec<crate::schedule::ScheduleDefinition>,
    },
    Cutaway {
        edit: crate::cutaway::CutawayEdit,
    },
    SetStoryElevation {
        story: u32,
        elevation: f64,
    },
    AddStory {
        name: String,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_scopes: Option<Vec<String>>,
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
            Self::Lamp { .. } => "lamp",
            Self::CurtainWall { .. } => "curtain_wall",
            Self::VoidOpening { .. } => "void_opening",
            Self::WallEnd { .. } => "wall_end",
            Self::CornerWindow { .. } => "corner_window",
            Self::Skylight { .. } => "skylight",
            Self::Mesh { .. } => "mesh",
            Self::Shell { .. } => "shell",
            Self::Dimension { .. } => "dimension",
            Self::LevelDimension { .. } => "level_dimension",
            Self::RadialDimension { .. } => "radial_dimension",
            Self::AngleDimension { .. } => "angle_dimension",
            Self::Label { .. } => "label",
            Self::Spline { .. } => "spline",
            Self::GridElement { .. } => "grid_element",
            Self::Roof { .. } => "roof",
            Self::Stair { .. } => "stair",
            Self::Ramp { .. } => "ramp",
            Self::Opening { .. } => "opening",
            Self::Polyline { .. } => "polyline",
        }
    }
    fn template(
        &self,
        editor: &Editor,
        existing: Option<&Element>,
        catalogue: Option<&crate::gsm::catalog::Catalogue>,
        creates: &[NamedElement],
    ) -> Result<ElementTemplate, String> {
        if let Some(old) = existing {
            let unsupported = matches!(
                old.wall_contour,
                Some(crate::model::WallContour::Trapezoid { .. })
            ) || old
                .slab_contour
                .as_ref()
                .is_some_and(|c| c.holes.iter().any(|h| h.arcs.iter().any(Option::is_some)))
                || matches!(&old.shape,Shape::Polyline{arcs,..} if arcs.iter().any(Option::is_some));
            if matches!(&old.shape,Shape::ConceptMass{spec} if spec.is_locally_edited()) {
                return Err("This contour operation cannot preserve the local edge edits".into());
            }
            if unsupported {
                return Err("This native schema cannot update an existing curved variant; use its supported explicit command".into());
            }
        }
        let mut contour = None;
        let mut wall_contour = None;
        let mut host = None;
        let mut wall_reference_line = None;
        let shape = match self {
            Self::VoidOpening { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Void Opening requires architectural model scope, not a worksheet".into(),
                    );
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::VoidOpening { .. })) {
                    return Err(
                        "Void Opening update requires an existing Void Opening; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::VoidOpening { spec: spec.clone() }
            }
            Self::WallEnd { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Wall End requires architectural model scope, not a worksheet".into(),
                    );
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::WallEnd { .. })) {
                    return Err(
                        "Wall End update requires an existing Wall End; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::WallEnd { spec: spec.clone() }
            }
            Self::CornerWindow { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Corner-Window requires architectural model scope, not a worksheet".into(),
                    );
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::CornerWindow { .. })) {
                    return Err(
                        "Corner-Window update requires an existing Corner-Window; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::CornerWindow { spec: spec.clone() }
            }
            Self::Skylight { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Skylight requires architectural model scope, not a worksheet".into(),
                    );
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::Skylight { .. })) {
                    return Err(
                        "Skylight update requires an existing Skylight; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::Skylight { spec: spec.clone() }
            }
            Self::Mesh { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err("Mesh requires architectural model scope, not a worksheet".into());
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::Mesh { .. })) {
                    return Err(
                        "Mesh update requires an existing Mesh; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::Mesh { spec: spec.clone() }
            }
            Self::Shell { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err("Shell requires architectural model scope, not a worksheet".into());
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::Shell { .. })) {
                    return Err(
                        "Shell update requires an existing Shell; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::Shell { spec: spec.clone() }
            }
            Self::CurtainWall { spec } => {
                spec.validate_input()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err(
                        "Curtain Wall requires architectural model scope, not a worksheet".into(),
                    );
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::CurtainWall { .. })) {
                    return Err(
                        "Curtain Wall update requires an existing Curtain Wall; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::CurtainWall { spec: spec.clone() }
            }
            Self::Lamp { spec } => {
                spec.validate()?;
                if existing.is_none() && editor.project.plan_options.active_worksheet.is_some() {
                    return Err("Lamp requires architectural model scope, not a worksheet".into());
                }
                if existing.is_some_and(|old| !matches!(old.shape, Shape::Lamp { .. })) {
                    return Err(
                        "Lamp update requires an existing Lamp; native type conversion is unsupported"
                            .into(),
                    );
                }
                Shape::Lamp { spec: spec.clone() }
            }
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
                arcs,
                holes,
                height,
                bottom_offset,
                exclude_from_gfa,
            } => {
                if !arcs.is_empty() && arcs.len() != outline.len() {
                    return Err("Concept mass arcs must be empty or parallel to outline".into());
                }
                let mut segments = Vec::with_capacity(arcs.len());
                for arc in arcs {
                    segments.push(match arc {
                        Some(arc) => arc.segment()?,
                        None => None,
                    });
                }
                let exclude = exclude_from_gfa.unwrap_or_else(|| {
                    existing.is_some_and(|element| element.is_excluded_from_gfa())
                });
                let spec = crate::concept_mass::ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    arcs: segments,
                    hole_arcs: vec![],
                    outline: points(outline),
                    holes: holes.iter().map(|p| points(p)).collect(),
                    height: *height,
                    bottom_offset: *bottom_offset,
                    exclude_from_gfa: exclude,
                    imported_open_surface: false,
                };
                spec.validate()?;
                Shape::ConceptMass { spec }
            }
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
                arc,
                bottom_offset,
                reference_line,
            } => {
                if !bottom_offset.is_finite() || !(-100. ..=100.).contains(bottom_offset) {
                    return Err("Wall bottom offset must be finite and within -100..=100 m".into());
                }
                if let Some(arc) = arc {
                    wall_contour = arc
                        .segment()?
                        .map(|arc| crate::model::WallContour::Arc { arc });
                }
                wall_reference_line = (*reference_line).map(WallReferenceLineInput::value);
                Shape::Wall {
                    start: (*start).into(),
                    end: (*end).into(),
                    thickness: *thickness,
                    height: *height,
                }
            }
            Self::Slab {
                outline,
                arcs,
                holes,
                thickness,
                elevation,
                exclude_from_gfa,
                corner_radius,
                top_chamfer,
            } => {
                if !arcs.is_empty() && arcs.len() != outline.len() {
                    return Err("Slab arcs must be empty or parallel to outline".into());
                }
                crate::model::validate_slab_thickness(*thickness)?;
                let mut segments = Vec::with_capacity(arcs.len());
                for arc in arcs {
                    segments.push(match arc {
                        Some(arc) => arc.segment()?,
                        None => None,
                    });
                }
                let c = SlabContour {
                    points: points(outline),
                    arcs: segments,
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
                let (existing_corner_radius, existing_top_chamfer) =
                    match existing.map(|element| &element.shape) {
                        Some(Shape::Slab {
                            corner_radius,
                            top_chamfer,
                            ..
                        }) => (*corner_radius, *top_chamfer),
                        _ => (0.0, 0.0),
                    };
                let corner_radius = corner_radius.unwrap_or(existing_corner_radius);
                let top_chamfer = top_chamfer.unwrap_or(existing_top_chamfer);
                crate::slab_geometry::validate_slab_features(
                    &c,
                    *thickness,
                    corner_radius,
                    top_chamfer,
                )?;
                let mut e = editor.slab_creation_candidate(c)?;
                contour = e.slab_contour.take();
                let exclude = exclude_from_gfa.unwrap_or_else(|| {
                    existing.is_some_and(|element| element.is_excluded_from_gfa())
                });
                match e.shape {
                    Shape::Slab { min, max, .. } => Shape::Slab {
                        min,
                        max,
                        thickness: *thickness,
                        exclude_from_gfa: exclude,
                        corner_radius,
                        top_chamfer,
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
                arc,
            } => Shape::Beam {
                start: (*start).into(),
                end: (*end).into(),
                width: *width,
                height: *height,
                top_offset: *top_offset,
                slant_angle: *slant_angle_degrees,
                arc: match arc {
                    Some(arc) => arc.segment()?,
                    None => None,
                },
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
                kind,
                bottom_offset,
            } => Shape::Stair {
                spec: crate::stairs::StairSpec {
                    start: (*start).into(),
                    end: (*end).into(),
                    width: *width,
                    total_rise: *total_rise,
                    risers: *risers,
                    slab_thickness: *slab_thickness,
                    handrail_height: *handrail_height,
                    kind: *kind,
                    bottom_offset: *bottom_offset,
                },
            },
            Self::Ramp {
                start,
                end,
                width,
                bottom_offset,
                total_rise,
                slab_thickness,
                side_wall_height,
                side_wall_thickness,
                kind,
                landing_depth,
            } => Shape::Ramp {
                spec: crate::ramp::RampSpec {
                    start: (*start).into(),
                    end: (*end).into(),
                    width: *width,
                    bottom_offset: *bottom_offset,
                    total_rise: *total_rise,
                    slab_thickness: *slab_thickness,
                    side_wall_height: *side_wall_height,
                    side_wall_thickness: *side_wall_thickness,
                    kind: *kind,
                    landing_depth: *landing_depth,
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
                host = Some(resolve_ref(h, editor, creates)?);
                Shape::Opening {
                    host_wall: 0,
                    kind: match opening {
                        Opening::Door => OpeningKind::Door,
                        Opening::Window => OpeningKind::Window,
                        Opening::Void => OpeningKind::Void,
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
        // Associative dimensions must resolve both anchors against the live
        // project at creation/update time, not only at derivation.
        if let Shape::Drafting { spec } = &shape
            && let crate::drafting::DraftingGeometry::Annotation { spec: annotation } =
                &spec.geometry
            && crate::annotation::is_associative(annotation)
        {
            crate::annotation::resolve_linear_source(&editor.project, annotation)?;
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
            opening,
            joinery: Some(settings),
            ..
        } = self
            && !matches!(opening, Opening::Void)
        {
            settings.validate()?;
            element.opening_joinery = Some(*settings);
        }
        if matches!(
            self,
            Self::Opening {
                opening: Opening::Void,
                ..
            }
        ) {
            // A net wall void has no frame, leaf or glazing pane of any kind.
            element.opening_joinery = None;
        }
        element.slab_contour = contour;
        element.wall_contour = wall_contour;
        if let Self::Wall { bottom_offset, .. } = self {
            // Capture whether the element already carried a settings block
            // before this command touches the vertical offsets.
            let had_settings = element.wall_settings.is_some();
            if *bottom_offset != 0. {
                let mut settings = element.wall_settings.take().unwrap_or_default();
                settings.geometry.bottom_offset = *bottom_offset;
                settings.geometry.top_offset = *bottom_offset;
                settings.validate()?;
                element.wall_settings = Some(settings);
            } else if let Some(mut settings) = element.wall_settings.take() {
                settings.geometry.bottom_offset = 0.;
                settings.geometry.top_offset = 0.;
                settings.validate()?;
                element.wall_settings = Some(settings);
            }
            if element.wall_contour.is_some() {
                crate::wall_geometry::validate(&element)?;
            }
            match wall_reference_line {
                Some(reference_line) => {
                    // A centre request must not fabricate a settings block that
                    // did not exist; any non-centre alignment needs one.
                    if reference_line != crate::wall::WallReferenceLine::Center || had_settings {
                        let mut settings = element.wall_settings.take().unwrap_or_default();
                        settings.geometry.reference_line = reference_line;
                        settings.validate()?;
                        element.wall_settings = Some(settings);
                    }
                }
                None => {
                    // A controlled update that omits the field resets any
                    // previously authored alignment back to centre.
                    if let Some(mut settings) = element.wall_settings.take() {
                        settings.geometry.reference_line = crate::wall::WallReferenceLine::Center;
                        settings.validate()?;
                        element.wall_settings = Some(settings);
                    }
                }
            }
        }
        Ok(ElementTemplate { element, host })
    }
}
impl NativeBatch {
    pub fn lower(&self, editor: &Editor) -> Result<BatchChange, String> {
        self.lower_with_catalogue(editor, None)
    }
    pub fn lower_with_catalogue(
        &self,
        editor: &Editor,
        catalogue: Option<&crate::gsm::catalog::Catalogue>,
    ) -> Result<BatchChange, String> {
        if self.version != 1 {
            return Err("Unsupported native command schema version".into());
        }
        if self.creates.len() + self.edits.len() > 512 {
            return Err("Native batch exceeds 512 commands".into());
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
        // Surface names are authoring handles; allocate/update them in a
        // working library first so creates in the same batch can reference a
        // freshly declared custom surface by name.
        let mut surface_library = editor.project.surfaces.clone();
        for edit in &self.edits {
            if let Edit::UpsertSurface {
                name,
                color,
                transparency,
            } = edit
            {
                surface_library.upsert_named(name, *color, *transparency)?;
            }
        }
        let mut creates = Vec::new();
        for c in &self.creates {
            let mut template = c.geometry.template(editor, None, catalogue, &creates)?;
            if !matches!(c.geometry, Geometry::Zone { .. }) {
                template.element.name = c.name.clone();
            }
            template.element.story = c.story;
            template.element.layer = crate::layers::ElementLayer(c.layer);
            template.element.material = surface_library
                .material_by_name(&c.material)
                .ok_or_else(|| format!("Unknown material {:?}", c.material))?;
            if let Some(raw_key) = &c.semantic_key {
                let valid = crate::governance::validate_semantic_key(raw_key)
                    .map_err(|e| format!("{}:{}|{}", e.code, e.message, e.fix_hint))?;
                template.element.semantic_key = Some(valid);
            }
            if let Some(raw_scope) = &c.scope {
                let valid = crate::governance::validate_scope(raw_scope)
                    .map_err(|e| format!("{}:{}|{}", e.code, e.message, e.fix_hint))?;
                template.element.scope = Some(valid);
            }
            if c.manual_lock {
                template.element.manual_lock = true;
            }
            creates.push(NamedElement {
                name: c.name.clone(),
                template,
            });
        }
        let mut edits = Vec::new();
        let mut surface_elements = std::collections::BTreeMap::<u64, crate::model::Element>::new();
        for edit in &self.edits {
            edits.push(match edit {
                Edit::UpsertSurface {
                    name,
                    color,
                    transparency,
                } => ReferencedCommand::UpsertSurface {
                    name: name.clone(),
                    color: *color,
                    transparency: *transparency,
                },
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
                    surface_elements.insert(*target, element.clone());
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
                    target: resolve_ref(target, editor, &creates)?,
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
                Edit::Set3dStyle {
                    style,
                    zone_3d_display,
                    line_width_px,
                } => ReferencedCommand::Set3dStyle {
                    style: *style,
                    zone_3d_display: *zone_3d_display,
                    line_width_px: *line_width_px,
                },
                Edit::SetSchedules { schedules } => ReferencedCommand::SetSchedules {
                    schedules: schedules.clone(),
                },
                Edit::Cutaway { edit } => ReferencedCommand::Cutaway { edit: edit.clone() },
                Edit::SetStoryElevation { story, elevation } => {
                    ReferencedCommand::SetStoryElevation {
                        story: *story,
                        elevation: *elevation,
                    }
                }
                Edit::AddStory { name, elevation } => ReferencedCommand::AddStory {
                    name: name.clone(),
                    elevation: *elevation,
                },
                Edit::Move { targets, offset } => ReferencedCommand::Move {
                    targets: targets
                        .iter()
                        .map(|t| resolve_ref(t, editor, &creates))
                        .collect::<Result<Vec<_>, _>>()?,
                    offset: (*offset).into(),
                },
                Edit::Remove { targets } => ReferencedCommand::Remove {
                    targets: targets
                        .iter()
                        .map(|t| resolve_ref(t, editor, &creates))
                        .collect::<Result<Vec<_>, _>>()?,
                },
                Edit::Update { target, geometry } => {
                    let resolved_target = resolve_ref(target, editor, &creates)?;
                    let original = match &resolved_target {
                        ElementReference::Existing(id) => {
                            surface_elements.get(id).cloned().or_else(|| {
                                editor
                                    .project
                                    .elements
                                    .iter()
                                    .find(|e| e.id == *id)
                                    .cloned()
                            })
                        }
                        ElementReference::Temporary(name) => creates
                            .iter()
                            .find(|e| e.name == *name)
                            .map(|e| e.template.element.clone()),
                    }
                    .ok_or("Update target not found")?;
                    let template =
                        geometry.template(editor, Some(&original), catalogue, &creates)?;
                    if let ElementReference::Existing(id) = resolved_target {
                        let mut updated = template.element.clone();
                        updated.id = id;
                        surface_elements.insert(id, updated);
                    }
                    ReferencedCommand::Update {
                        target: resolved_target,
                        template,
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
pub const COMMANDS: [&str; 35] = [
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
    "lamp",
    "curtain_wall",
    "void_opening",
    "wall_end",
    "corner_window",
    "skylight",
    "mesh",
    "shell",
    "ramp",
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
            "upsert_surface",
            "query_gsm_library",
            "evaluate_gsm_object",
            "gsm_libraries",
            "copy_gsm",
            "patch_spatial",
            "constraint",
            "remove",
            "story_elevation",
            "add_story",
            "3d_style",
            "set_schedules",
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
            "render_view_snapshot",
            "export_ifc",
            "audit_model_geometry",
            "highlight_elements",
            "camera",
            "prepare_camera_change",
            "query_cameras",
            "query_viewport_camera",
            "section",
            "elevation",
            "interior_elevation",
            "detail",
            "document_3d",
            "prepare_viewpoint_change",
            "query_viewpoints",
            "drawing",
            "prepare_drawing_change",
            "query_drawings",
            "figure",
            "prepare_figure_change",
            "query_figures",
            "program",
            "evidence",
            "terrain",
            "apply_site_boundary",
            "detach_site_boundary",
            "apply_site_control_region",
            "detach_site_control_region",
            "set_element_governance",
            "manage_branches",
            "get_design_brief",
            "oa_inspect_design_context",
            "oa_define_program_graph",
            "oa_manage_design_locks",
            "oa_lowlevel_catalog_exec",
            "oa_audit_architecture",
            "oa_capture_annotated_view",
            "oa_define_site_envelope",
            "oa_explore_branches",
            "oa_compile_zones_to_bim",
            "oa_propose_zone_layout",
            "oa_apply_semantic_edit",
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
/// Canonical `target` object shared by the IPC/MCP discovery contracts:
/// identical required fields and constraints, so a schema never advertises a
/// `document_session` field the transports cannot accept.
fn target_schema() -> Value {
    json!({
        "type":"object","additionalProperties":false,
        "required":["instance_id","project_id","document_session_id"],
        "properties":{
            "instance_id":{"type":"string"},
            "project_id":{"type":"string","minLength":64,"maxLength":64},
            "document_session_id":{"type":"integer","minimum":1}
        }
    })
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
    if name == "upsert_surface" {
        let root = schema();
        let mut input = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == name)?
            .clone();
        input["$defs"] = referenced_defs(&input, &root["$defs"]);
        return Some(json!({
            "name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,
            "output_schema":preview_schema(),
            "usage":"Put operation=upsert_surface in change.edits of prepare_native_change (or prepare_script v2). Creates may reference the same name via their material field in that batch.",
            "semantics":"Idempotent name-addressed SurfaceLibrary write: trim/look up case-insensitively or allocate one new SurfaceId, store RGB [r,g,b] and transparency 0..95. Name must be 1–256 bytes. Existing texture/imported payload is preserved. One atomic SetSurfaces command, Undo/Redo and preview surface_change, with no partial write. An identical repeat makes no model change.",
            "limits":{"name_bytes":[1,256],"color":[0,255,255],"transparency":[0,95]},
            "effects":{"prepare":"no mutation or ID consumption","commit":"shared atomic transaction and journal","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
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
    if name == "export_ifc" {
        let schema =
            serde_json::to_value(schemars::schema_for!(crate::ifc_export::ExportRequest)).ok()?;
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,
            "method":"export_ifc","input_schema":schema,"parameters_schema":schema,
            "units":{"model_length":"m"},
            "usage":"Call directly with target, expected_revision and an absolute output_path (an existing directory plus optional plain file_name, or an absolute .ifc file). No prepare/commit and no write authorization.",
            "semantics":"Pure read-only native IFC4 (STEP-21) export through the shared DerivationCache and export engine. Writes one immutable .ifc file with an atomic install, returns the structured IfcExportReceipt plus a validate_ifc4_text summary, and never changes revision, dirty state, selection, undo stack or any project field. Relative paths, parent-directory traversal (..), symlinked destinations and non-.ifc extensions are rejected. GSM objects whose object/definition name contains stair/spiral/楼梯 map to IFCSTAIR (other GSM objects stay IFCBUILDINGELEMENTPROXY); script-defined DEFINE MATERIAL surfaces are emitted as real IFCCOLOURRGB/IFCSURFACESTYLERENDERING/IFCSURFACESTYLE. include_geometry defaults to true; file_name/timestamp keep deterministic FILE_NAME metadata.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","INVALID_EXPORT_PATH","IFC_EXPORT_BUSY","IFC_EXPORT_FAILED","IFC_EXPORT_TIMEOUT"],
            "effects":{"call":"read-only; one output file atomically installed","revision":"unchanged","dirty":"unchanged","selection":"unchanged","undo":"unchanged"}
        }));
    }
    if name == "get_design_brief" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "audit_profile":{"type":"string","enum":["core","standard"]},
                "max_bytes":{"type":"integer","minimum":512,"maximum":16384}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,"method":"get_design_brief",
            "input_schema":input_schema,"parameters_schema":input_schema,
            "usage":"Call directly for a bounded <=4KB cold-start architectural summary (stories, grids, zones, governance locks/scopes/semantic_keys, branch state, open audit findings).",
            "semantics":"Pure read-only bounded architectural digest. Respects max_bytes (default 4096) and active branch context without mutating revision, dirty state, selection or undo history.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","BRIEF_OVER_BUDGET"],
            "effects":{"call":"read-only","revision":"unchanged","dirty":"unchanged","selection":"unchanged","undo":"unchanged"}
        }));
    }
    if name == "set_element_governance" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "element_id":{"type":"integer","minimum":1},
                "by_semantic_key":{"type":"string"},
                "semantic_key":{"type":["string","null"]},
                "scope":{"type":["string","null"]},
                "manual_lock":{"type":["boolean","null"]}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":"set_element_governance",
            "input_schema":input_schema,"parameters_schema":input_schema,
            "usage":"Attach/update/clear semantic_key or scope on an element addressed by element_id or by_semantic_key. Requires active write grant. Automation calls enforce MutationPolicy::agent_default() and reject manual_lock toggles or locked targets.",
            "semantics":"Shared undoable Editor::set_element_governance transaction with semantic_key syntax/uniqueness and scope validation. Returns structured fix_hint on rejection.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","ELEMENT_NOT_FOUND","SEMANTIC_KEY_NOT_FOUND","SEMANTIC_KEY_INVALID","SEMANTIC_KEY_CONFLICT","SCOPE_INVALID","ELEMENT_MANUAL_LOCKED","LOCK_PERMISSION_DENIED"],
            "effects":{"call":"atomic undoable metadata transaction; increments revision","undo":"safe metadata-only Undo/Redo"}
        }));
    }
    if name == "manage_branches" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","action"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "action":{"type":"string","enum":["fork","switch","list","diff","commit","discard"]},
                "name":{"type":"string","description":"Branch name (never use 'branch'; unknown fields are rejected). Required for fork; optional for diff/commit/discard (defaults to active branch)."},
                "from_branch":{"type":"string","description":"Optional source branch for action='fork'. Defaults to the active branch; pass 'base' to fork from Main."},
                "to_base":{"type":"boolean","description":"Set true with action='switch' to return to Main/base (passing name='base' without to_base=true returns BRANCH_UNKNOWN)."}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":"manage_branches",
            "input_schema":input_schema,"parameters_schema":input_schema,
            "usage":"Fork, switch, list, diff, commit or discard named design branches in ApplicationHost. Always pass branch name in 'name' (not 'branch'). Use action='switch' with to_base=true to return to Main. Fork defaults to the active branch (pass from_branch='base' to fork from Main) and returns source_branch. diff/commit/discard default to the active branch when 'name' is omitted. list and diff do not require write authorization. switch/commit/active-discard rotate document_session_id and return fresh target/revision. Commit requires write grant and refuses on base-drift or manual_lock conflicts with structured fix_hint. Saving main project file refuses while switched onto a non-base branch.",
            "semantics":"In-memory copy-on-write BranchSandbox integrated with ApplicationHost. Switching rotates document_session_id; committing advances base_revision atomically.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","HOST_SESSION_UNAVAILABLE","WRITE_NOT_AUTHORIZED","BRANCH_NO_SANDBOX","BRANCH_INVALID_NAME","BRANCH_UNKNOWN","BRANCH_ALREADY_EXISTS","BRANCH_COMMIT_CONFLICT","BRANCH_ERROR"],
            "effects":{"fork":"creates isolated branch copy","switch":"loads branch or base and rotates session","diff":"read-only diff vs live base","commit":"merges branch onto base and rotates session","discard":"drops branch"}
        }));
    }
    if name == "oa_inspect_design_context" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "scope":{"type":"array","items":{"type":"string","enum":["site","program","skeleton","zones","locks","kpis","audit_digest","branches"]}},
                "story_filter":{"type":"integer","minimum":0},
                "zone_key":{"type":"string"},
                "response_format":{"type":"string","enum":["concise","detailed"]},
                "max_bytes":{"type":"integer","minimum":512,"maximum":32768}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Architect-level aggregated context brief reusing design_brief, branch state, program_graph, zones and design_locks. Default concise output stays <=4KB.",
            "example":{"scope":["program","zones","locks","kpis"],"story_filter":0,"response_format":"concise"}
        }));
    }
    if name == "oa_propose_zone_layout" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "story":{"type":"integer","minimum":0},
                "origin":{"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2},
                "max_candidates":{"type":"integer","minimum":2,"maximum":3}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Deterministic rule-engine proposal of 2-3 orthogonal editable Zone layouts from the project's ProgramGraph (flow/adjacency order, preferred orientation bands, balanced area slicing; area tolerance, min width/aspect and required relation checks). Read-only: no LLM, no random numbers, no model write and no lock override; identical input returns identical candidates.",
            "example":{"story":0,"max_candidates":3}
        }));
    }
    if name == "oa_define_program_graph" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","spaces"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "spaces":{"type":"array"},
                "relations":{"type":"array"},
                "zoning_limits":{"type":"object"},
                "structural_intent":{"type":"object"},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Validate and persist strongly-typed ProgramGraph inside Project via ProjectStorage as one undoable transaction. Returns quantitative Steering Errors on budget overflow or contradictions.",
            "example":{"dry_run":true,"spaces":[{"key":"lobby","label":"Lobby","story":0,"category":"public","area_target_m2":60}],"relations":[]}
        }));
    }
    if name == "oa_manage_design_locks" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","action"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "action":{"type":"string","enum":["list","lock","unlock"]},
                "lock_id":{"type":"string"},
                "kind":{"type":"string","enum":["hard_lock","geometry_lock","program_lock"]},
                "owner":{"type":"string","enum":["human","agent"]},
                "lock_target":{"type":"object"},
                "reason":{"type":"string"},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Query or declare element/region DesignLocks. AI may only create/unlock owner='agent' locks; human locks are hard-enforced by the Rust kernel and return lock_id + avoidance_boundary.",
            "example":{"action":"lock","lock_id":"lock.agent_zone","kind":"geometry_lock","lock_target":{"type":"region","story":0,"polygon":[[0,0],[5,0],[5,5],[0,5]]},"idempotency_key":"lock-1"}
        }));
    }
    if name == "oa_apply_semantic_edit" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","selector","patch"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "selector":{
                    "type":"object","additionalProperties":false,
                    "properties":{
                        "semantic_keys":{"type":"array","items":{"type":"string"}},
                        "kinds":{"type":"array","items":{"type":"string"}},
                        "scopes":{"type":"array","items":{"type":"string"}},
                        "source_anchors":{"type":"array","items":{"type":"string"}},
                        "story":{"type":"integer","minimum":0}
                    }
                },
                "patch":{
                    "type":"object","additionalProperties":false,
                    "properties":{
                        "height_m":{"type":"number"},
                        "thickness_m":{"type":"number"},
                        "bottom_offset_m":{"type":"number"},
                        "purpose":{"type":"string"}
                    }
                },
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Semantic batch parameter edit: select existing elements by semantic_keys, element kinds/categories, scopes, source_anchors (Drafting source_identity/semantic key/compiled_from edge) and/or story (OR within a criterion, AND across criteria; empty selector rejected), then apply height_m/thickness_m/bottom_offset_m/purpose where the element type supports it. Every selected element must accept every requested parameter or the whole batch rejects. Validation uses shared atomic UpdateElement commands, dry_run, idempotency_key, one undo. Hard-rejects manual_lock, human/agent DesignLocks on elements or intersecting lock regions and returns the lock_id, lock_owner and avoidance_boundary.",
            "example":{"selector":{"kinds":["Zone"],"scopes":["interior"]},"patch":{"height_m":3.2,"purpose":"office"},"dry_run":true}
        }));
    }
    if name == "oa_lowlevel_catalog_exec" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","action"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "action":{"type":"string","enum":["search_and_describe","execute_batch"]},
                "query":{"type":"string"},
                "limit":{"type":"integer","minimum":1,"maximum":20},
                "steps":{"type":"array"},
                "allowed_scopes":{"type":"array","items":{"type":"string"}},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Folded catalog search and declarative atomic batch executor with $ref:'step_0.id' chaining, governance checks, dry_run, idempotency_key, and single-step undo.",
            "example":{"action":"search_and_describe","query":"wall","limit":3}
        }));
    }
    if name == "oa_audit_architecture" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "story":{"type":"integer","minimum":0},
                "dimensions":{"type":"array","items":{"type":"string","enum":["geometry","program","topology","circulation","daylight_proportion","rule_pack","structure"]}},
                "rule_pack":{"type":"object"},
                "max_issues":{"type":"integer","minimum":1,"maximum":200}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Read-only 7-dimension architectural audit (geometry/program/topology/circulation/daylight_proportion/rule_pack/structure) returning overall_score, status, KPIs and Steering Errors.",
            "example":{"dimensions":["geometry","program","topology","circulation","daylight_proportion","structure"]}
        }));
    }
    if name == "oa_capture_annotated_view" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "view_type":{"type":"string","enum":["plan","section","elevation","axonometric_cut"]},
                "story":{"type":"integer","minimum":0},
                "elevation_side":{"type":"string","enum":["south","north","east","west"]},
                "crop_to_entities":{"type":"array","items":{"type":"string"}},
                "overlays":{"type":"array","items":{"type":"string","enum":["room_labels_and_area","grid_bubbles","audit_error_markers","human_locks","north_arrow_scale","flow_arrows","site_envelope","daylight_depth","structural_skeleton"]}},
                "resolution":{"type":"string"},
                "output_path":{"type":"string"},
                "include_base64":{"type":"boolean"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":true,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Read-only semantic review snapshot with high-contrast SVG overlays (room labels/area, grid bubbles, audit error markers, human locks, north arrow/scale) and optional entity crop.",
            "example":{"view_type":"plan","story":0,"output_path":"/tmp/plan.png","overlays":["room_labels_and_area","audit_error_markers","human_locks","north_arrow_scale"]}
        }));
    }
    if name == "oa_define_site_envelope" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","plot_polygon","zoning_limits","source"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "plot_polygon":{"type":"array"},
                "north_angle_deg":{"type":["number","null"]},
                "setbacks":{"type":"array"},
                "zoning_limits":{"type":"object"},
                "source":{"type":"object"},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Validate and persist declarative SiteConstraints (plot polygon, per-edge setbacks, zoning limits, SourceCredibility) inside Project as one undoable transaction. Derives analytical buildable_footprint; rejects collapsed/self-intersecting setbacks with SteeringError. Declared inputs are not legal approval.",
            "example":{"dry_run":true,"plot_polygon":[[0,0],[15,0],[15,20],[0,20]],"setbacks":[{"edge_index":0,"distance_m":4,"role":"road"}],"zoning_limits":{"max_height_m":6},"source":{"credibility":"design_assumption"}}
        }));
    }
    if name == "oa_compile_zones_to_bim" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "story":{"type":"integer","minimum":0},
                "zone_keys":{"type":"array","items":{"type":"string"}},
                "exterior_wall_thickness_m":{"type":"number"},
                "interior_wall_thickness_m":{"type":"number"},
                "wall_height_m":{"type":"number"},
                "facade_wwr_by_orientation":{"type":"object"},
                "generate_slabs":{"type":"boolean"},
                "slab_thickness_m":{"type":"number"},
                "door_width_m":{"type":"number"},
                "door_height_m":{"type":"number"},
                "window_sill_m":{"type":"number"},
                "window_height_m":{"type":"number"},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Reversible orthogonal Zone-to-BIM compiler: generates exterior walls + WWR windows (avoiding corners), deduplicated shared interior walls verified by wall_join2d, doors from ProgramGraph flow/adjacent relations, and optional slabs. Preserves manual_override/manual_lock elements, hard-rejects human DesignLocks, enforces dry_run/idempotency_key and commits in one undoable transaction.",
            "example":{"story":0,"generate_slabs":true,"dry_run":true}
        }));
    }
    if name == "oa_explore_branches" {
        let input_schema = json!({
            "type":"object","additionalProperties":false,"required":["target","expected_revision","action"],
            "properties":{
                "target":target_schema(),
                "expected_revision":{"type":"integer","minimum":0},
                "action":{"type":"string","enum":["fork","switch","list","compare_kpis","promote","discard"]},
                "name":{"type":"string"},
                "from_branch":{"type":"string"},
                "to_base":{"type":"boolean"},
                "branches":{"type":"array","items":{"type":"string"}},
                "baseline":{"type":"string"},
                "dry_run":{"type":"boolean"},
                "idempotency_key":{"type":"string"}
            }
        });
        return Some(json!({
            "name":name,"version":1,"native_type":false,"read_only":false,"method":name,
            "input_schema":input_schema,"parameters_schema":input_schema,
            "semantics":"Multi-branch exploration over BranchSandbox. compare_kpis is strictly read-only (GFA, net zone, efficiency_ratio, perimeter/area ratio, 6-dim audit score, site violations, delta_vs_baseline, credibility notice). promote requires write grant, dry_run/idempotency_key, single-step undo, and hard-rejects human manual_lock or DesignLockSet(owner='human') with lock_id and avoidance_boundary.",
            "example":{"action":"compare_kpis","baseline":"base"}
        }));
    }
    if let Some(description) = crate::publication_api::description(name) {
        return Some(description);
    }
    if let Some(mut description) = crate::view_snapshot::description(name) {
        let cp_schema = json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["output_dir"],
            "properties": {
                "output_dir": {
                    "type": "string",
                    "description": "Absolute path to an existing ordinary directory (no '..' or symlinks)."
                },
                "prefix": {
                    "type": "string",
                    "description": "Literal file-name prefix added in front of each channel file name. Callers must supply their own trailing separator (for example \"persp_\"), because no separator is inserted and the prefix is concatenated verbatim."
                },
                "channels": {
                    "type": "array",
                    "description": "Channels to export; defaults to all four (shaded, line, depth, id_mask).",
                    "items": {"type": "string", "enum": ["shaded", "line", "depth", "id_mask"]}
                }
            }
        });
        if let Some(obj) = description.as_object_mut() {
            obj.insert(
                "usage".to_owned(),
                json!("Pass either output_path (absolute .png) or control_pack:{output_dir,prefix?,channels?}. control_pack supports single-camera views only (perspective_3d, axon_3d, cutaway_axon, elevation, section); plan, sheet and arch_review are rejected. render_style='shaded' works on axon_3d, elevation, perspective_3d and cutaway_axon (plan/section reject). view uses 'kind' tag; section start/end are {x,y} objects while eye_m/target_m/up_m/origin_m/view_direction are [x,y,z] arrays."),
            );
        }
        for key in ["input_schema", "parameters_schema"] {
            if let Some(schema) = description.get_mut(key).and_then(Value::as_object_mut) {
                if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
                    props.insert("control_pack".to_owned(), cp_schema.clone());
                }
                if let Some(req) = schema.get_mut("required").and_then(Value::as_array_mut) {
                    req.retain(|v| v != "output_path");
                }
            }
        }
        return Some(description);
    }
    if let Some(description) = crate::model_audit::description(name) {
        return Some(description);
    }
    if let Some(description) = crate::model_audit::highlight_description(name) {
        return Some(description);
    }
    if let Some(description) = crate::viewpoint_api::description(name) {
        return Some(description);
    }
    if let Some(description) = crate::figure_api::description(name) {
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
            json!({"name":name,"version":1,"method":name,"input_schema":schemars::schema_for!(crate::gsm::catalog::Query),"semantics":"Read the host-owned admitted catalogue without disk access or evaluation. Search/paginate definitions across all resident libraries (bounded LRU); exact definition_id distinguishes same names and remains resolvable after another library is loaded until evicted. limit=1 for paginated parameters or compatible immutable instance. With include_instance=true, optional fields trims the instance summary to named keys to avoid oversized output; empty preserves the full legacy instance. Reloading a library changes admission identity; never infer identity from name. No model change or write authorization."}),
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
            json!({"name":name,"version":1,"native_type":false,"input_schema":input,"parameters_schema":input,"output_schema":preview_schema(),"units":{"height":"m","bottom_offset":"m","radius":"m","x":"m","y":"m"},"usage":"Use this edit in change.edits with target and typed patch; query_model spatial_edit returns current actual envelope and supported fields.","semantics":"Only explicit non-null parameters change; omitted parameters, contours, holes, arcs, surfaces and metadata are preserved. Concept mass height/bottom_offset use the same authored-envelope adapter as native 3D editing, including local deformation/polyhedra. Optional concept-mass footprint replaces the outline through the exact shared service used by the 2D/3D editing palettes (insert_node/insert_arc_node/move_node/curve_edge/tangent_arc/offset_edge/offset_all/fillet/chamfer; index is the global ring index, outer ring first then holes; footprint runs before explicit envelope overrides; polyhedral masses reject contour edits and keep envelope-only support; deformed masses keep per-node offsets — insert_node/insert_arc_node interpolate them, offset_edge remaps them, fillet/chamfer/offset_all reject like the shared palette). Zone height is clear height. Not statutory building height or compliance. Edits resolve in batch order, including temporary creates. Empty/type-mismatched/invalid patches reject the whole batch. Existing locks, scope, revision/context and manual-edit write authorization remain enforced. Preview and immutable commit/cancel/safe undo use existing operation identity; reading fresh data never renews permission."}),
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
            json!({"name":name,"version":1,"native_type":false,"input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),"usage":"Set 3D view presentation (style: wireframe|hidden_line|shaded|shaded_with_edges and/or zone_3d_display: hidden|wireframe|translucent and/or line_width_px 1..=5) through change.edits; no geometry change. Shared preview, commit, cancel and Undo. 2D floor plan Zone tints and area labels are unaffected."}),
        );
    }
    if name == "set_schedules" {
        let root = schema();
        let mut edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "set_schedules")?
            .clone();
        edit["$defs"] = referenced_defs(&edit, &root["$defs"]);
        return Some(
            json!({"name":name,"version":1,"native_type":false,"input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),"usage":"Put this edit in change.edits of prepare_native_change to replace the saved schedule definitions; prepare then commit/cancel with existing operation identity.","semantics":"Complete replacement of the project-bound schedule definition list (create/update/delete by list position), one shared atomic undo. Definitions store only filters (unique non-empty name; kinds from the canonical element-kind list; existing story ids); rows and quantities are always recomputed live queries over the authoritative model, never stored copies, and never a second model. Read tables with query_schedule by definition name; edit element names through patch_spatial. Saved schedules can be placed on A3 layouts through prepare_publication_change with source kind schedule (schedule_name plus optional 1-based page_index) and exported with publish_pdf; deleting or renaming a schedule still referenced by a layout is rejected atomically and names the referencing layout. No expression fields or component/surface classes; those remain explicit future work. Invalid names, unknown kinds/stories or duplicate names reject the whole batch."}),
        );
    }
    if name == "remove" {
        let root = schema();
        let edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "remove")?
            .clone();
        return Some(json!({"name":name,"version":1,"native_type":false,
            "input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),
            "usage":"Put this object in change.edits of prepare_native_change or prepare_discovered_change as {\"operation\":\"remove\",\"targets\":[...]}. It is an edit, never a creates.geometry command.",
            "semantics":"Delete one or many existing elements in a single atomic operation. Single and batch removal are both supported; this is not a whole-model reset and there is no one-click clear. Each target is a structured reference. Removing a host wall cascades to its hosted openings and the preview lists the affected dependencies. Any locked (manual_lock) target rejects the whole batch as a hard rejection independent of write authorization. One shared atomic transaction and Undo.",
            "preconditions":["explicit current target and expected revision","existing element references; no locked manual_lock target","fresh context guard for context-dependent references"],
            "effects":{"prepare":"immutable preview; no model, ID or history change","commit":"existing Editor transaction and durable operation journal","cancel":"existing preview cancellation","undo":"unchanged top transaction only"}}));
    }
    if name == "add_story" {
        let root = schema();
        let edit = root["$defs"]["Edit"]["oneOf"]
            .as_array()?
            .iter()
            .find(|v| v["properties"]["operation"]["const"] == "add_story")?
            .clone();
        return Some(
            json!({"name":name,"version":1,"native_type":false,"units":{"length":"m"},
            "input_schema":edit,"parameters_schema":edit,"output_schema":preview_schema(),
            "usage":"Put this object in change.edits of prepare_native_change or prepare_discovered_change. It is an edit, never a creates.geometry command.",
            "semantics":"Append one new story with an absolute project elevation in metres. Negative elevations support valley/basement levels; independent high elevations support roof-only levels. Name must be non-empty (<=256 characters, no control characters) and unique case-insensitively; elevation must be finite within -10000..10000 m; project story count stays <=100. New story id is max existing id + 1. Existing stories/elements are unchanged and every element keeps its relative parameters. One shared atomic transaction/Undo; preview reports header change.",
            "preconditions":["explicit current target and expected revision","unique non-empty story name; elevation within -10000..10000m","fewer than 100 existing stories"],
            "effects":{"prepare":"immutable preview, no model/history change","commit":"existing Editor transaction and durable operation journal","cancel":"existing preview cancellation","undo":"unchanged top transaction only"}}),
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
            "usage":"Wrap vertices and faces inside 'spec' (required). vertices are [x,y,z] number arrays (never {x,y,z} objects); faces are 0-based outward-oriented CCW [i,j,k] triangles.",
            "example":{"type":"morph","spec":{"vertices":[[0,0,0],[2,0,0],[0,2,0],[0,0,2]],"faces":[[0,2,1],[0,1,3],[1,2,3],[2,0,3]]}},
            "semantics":"One native Morph with authoritative indexed vertices and outward oriented triangular faces. Requires one connected closed 2-manifold shell; concavity and through-holes (nonzero genus) are supported. Separate/nested shells, duplicate vertices/faces, nonmanifold topology, degenerate triangles and self-intersection refuse. Complete spec replacement preserves element identity, story, layer and metadata; updates cannot change any native Shape type. Lowering performs bounded structural validation; prepare performs full derived-shell validation before any mutation. query_model fields=shape returns the exact original vertices/faces. Nominal area is total triangle surface area; material volume is the closed polyhedral solid volume, not its bounding box. Plan queries use actual projected triangles and mesh edges, never a convex hull or fictitious single outline. Ray hits are physical metre distances independent of direction magnitude; invalid queries remain errors.",
            "limits":{"vertices":[4,crate::morph::MAX_VERTICES],"faces":[4,crate::morph::MAX_FACES],"coordinate_abs_exclusive_m":100000,"intersection_face_pairs_max":crate::morph::MAX_FACES*(crate::morph::MAX_FACES-1)/2},
            "preconditions":["explicit current target/revision and original write authorization","fresh expected_context_revision","existing writable architectural story/layer; worksheet creation refuses","full snapshot validation succeeds before prepare","prepare then immutable commit"],
            "effects":{"prepare":"no model/history/ID consumption","commit":"one typed shared transaction and Undo","cancel":"discard original uncommitted preview","undo":"unchanged top transaction only"},
            "unsupported":"Open surfaces, separate or nested shells, implicit welding/repair, NURBS/curved faces, booleans and per-face material assignment are not implemented. Concave marquee clipping is unsupported and errors; convex and height clipping use the actual mesh. Single-plan-outline requests refuse instead of inventing geometry. Numeric tolerances are f64 engineering bounds, not an exact-arithmetic proof.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL","INVALID_MORPH","INVALID_MORPH_SCOPE","INVALID_MORPH_RAY","MORPH_CLIP_FAILED","MORPH_PLAN_REQUIRES_TRIANGLES"]
        }));
    }
    if name == "void_opening" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","volume":"m3","angle":"degrees"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"Generic architectural/structural Void Opening prism/cylinder (distinct from Door/Window). Reports real void_volume_m3 and material_volume_m3=null. Optional host_element_id is validated to exist in project; boolean subtraction from host solid is not implemented.",
            "limits":{"dimensions_m":[crate::void_opening::MIN_DIM_M,crate::void_opening::MAX_DIM_M],"segments":[8,64]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","if host_element_id set, host element must exist","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Host solid boolean subtraction, inclined custom extrusions and multi-host cutting are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_VOID_OPENING","VOID_OPENING_HOST_MISSING"]
        }));
    }
    if name == "wall_end" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","volume":"m3","angle":"degrees"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"Architectural Wall End cap/pilaster (rectangular, chamfered or rounded profile). When host_wall is specified, aligns automatically to that Wall's start or end endpoint and tangent direction; reports real closed material_volume_m3.",
            "limits":{"extension_m":[0.02,10.0],"width_m":[0.02,10.0],"height_m":[0.05,100.0]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","if host_wall set, host must be an existing Wall","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Curved-wall end wrap returns/skin-wrapping and GDL custom wall-end macros are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_WALL_END","WALL_END_HOST_MISSING"]
        }));
    }
    if name == "corner_window" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","angle":"degrees"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"L-shaped Corner-Window with two angular wings (wing1_angle_degrees, wing2_angle_degrees), perimeter frames, glass panes and optional corner_post. Nominal area is (wing1_length_m + wing2_length_m) * height_m; overlapping frame joints report material_volume_m3=null.",
            "limits":{"wing_length_m":[0.2,30.0],"height_m":[0.2,20.0]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Automatic dual-wall boolean corner cutout and operable sash animation are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_CORNER_WINDOW"]
        }));
    }
    if name == "skylight" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","angle":"degrees"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"Sloped roof Skylight assembly (frame + glass). When host_roof is specified, resolves elevation, azimuth and pitch directly from the host Roof plane. Reports nominal area width_m * length_m and material_volume_m3=null.",
            "limits":{"width_m":[0.2,20.0],"length_m":[0.2,20.0],"pitch_degrees":[0.0,75.0]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","if host_roof set, host must be an existing Roof","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Automatic Roof slab boolean hole cutout and operable skylight vents are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_SKYLIGHT","SKYLIGHT_HOST_MISSING"]
        }));
    }
    if name == "mesh" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","volume":"m3"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"Solid 2.5D architectural/terrain Mesh body defined by a simple boundary polygon with per-vertex Z elevations [x,y,z], optional interior_points and solid skirt_depth_m down to a flat base plane. Reports real closed solid material_volume_m3 and plan_area_m2.",
            "limits":{"boundary_vertices":[3,crate::mesh_element::MAX_BOUNDARY_VERTICES],"interior_points":[0,crate::mesh_element::MAX_RIDGE_POINTS],"skirt_depth_m":[0.05,200.0]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","simple non-self-intersecting boundary","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Constrained Delaunay ridge-line editing, mesh holes and smooth contour interpolation are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_MESH"]
        }));
    }
    if name == "shell" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","volume":"m3","angle":"degrees"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"Watertight thickened structural Shell element supporting Extruded (profile [x,z] extruded along local +Y) and Revolved (profile [radius,z] swept around local Z) methods. Reports real closed solid material_volume_m3 and surface_area_m2.",
            "limits":{"profile_points":[2,crate::shell_element::MAX_PROFILE_POINTS],"thickness_m":[0.01,10.0],"revolved_segments":[4,64]},
            "preconditions":["explicit target/revision and write authorization","architectural model scope; worksheet refuses","prepare before immutable commit"],
            "effects":{"prepare":"no mutation","commit":"one typed transaction and Undo","cancel":"discard preview","undo":"top transaction only"},
            "unsupported":"Ruled two-profile shells, shell contour holes and SEO trimming are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_SHELL"]
        }));
    }
    if name == "curtain_wall" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","area":"m2","count":"integer"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One vertical straight-or-circular-arc Curtain Wall element derived from one authoritative CurtainWallSpec (boundary_frame, mullion, transom and clear glass panels). start/end are bottom outer boundary endpoints in project XY metres; when arc is present it is the exact circular arc segment between those endpoints and the baseline length is arc length. bottom_offset is relative to owning story; frame depths are centred on the reference plane. frame_surface and panel_surface optionally override the frame/glazing display and shaded surfaces (default: element.material). Derived frames and glass panels never become separate Project elements. Update replaces the full spec while preserving element identity and metadata; cross-type updates refuse. query_model nominal measure is gross elevation area (length × height); overlapping frame joints report unknown net material volume (material_volume_m3=null).",
            "limits":{"divisions":[1,crate::curtain_wall::MAX_DIVISIONS],"max_components":crate::curtain_wall::MAX_COMPONENTS,"max_triangles":crate::curtain_wall::MAX_DERIVED_TRIANGLES,"frame_section_m":[0.001,10.0],"panel_thickness_m":[0.001,1.0],"min_clear_panel_m":crate::curtain_wall::MIN_CLEAR_SIZE_M,"height_m":[0.01,1000.0]},
            "preconditions":["explicit current target/revision and existing write permission","fresh expected_context_revision","architectural model scope; creation in worksheets refuses","existing writable story/layer","prepare before immutable commit"],
            "effects":{"prepare":"no mutation or IDs consumed","commit":"one typed shared transaction and Undo","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "unsupported":"Inclined or multi-segment baselines, curves other than one circular arc, door/window panels, custom patterns, hollow profile sections, boolean net material volume and optical refraction are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL","INVALID_CURTAIN_WALL","CURTAIN_WALL_CLIP_FAILED"]
        }));
    }
    if name == "lamp" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"length":"m","angle":"degrees","light_rgb":"sRGB8","luminous_flux_lm":"lm"},
            "coordinate_space":"project",
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native pendant Lamp element with one authoritative LampSpec (round_pendant or linear_pendant). position{x,y,z} is fixture body bottom-centre in metres, z relative to owning story. rotation_degrees rotates about vertical axis. light_rgb, luminous_flux_lm and is_on store lighting intent only; no illuminance, shadow or light transport is solved (lighting_calculated=false). Components are derived solids, never separate Project elements. Update replaces the full spec while preserving element identity and metadata; cross-type updates refuse. query_model fields=shape returns exact authored parameters; quantities reports unknown net material volume (material_volume_m3=null).",
            "limits":{"max_components":crate::lamp::MAX_COMPONENTS,"max_triangles":crate::lamp::MAX_DERIVED_TRIANGLES,"dimensions_m":[0.01,20.0],"luminous_flux_lm":[0.0,crate::lamp::MAX_LUMINOUS_FLUX_LM]},
            "preconditions":["explicit current target/revision and existing write permission","fresh expected_context_revision","architectural model scope; creation in worksheets refuses","existing writable story/layer","prepare before immutable commit"],
            "effects":{"prepare":"no mutation or IDs consumed","commit":"one typed shared transaction and Undo","cancel":"discard uncommitted preview","undo":"unchanged top transaction only"},
            "unsupported":"Photometric lighting/illuminance calculation, real-time shadows, GSM library substitution, wall-mounted/recessed variants and net material shell volume are not implemented.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_REQUIRED","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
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
    if name == "stair" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"coordinates":"m","width":"m","total_rise":"m","slab_thickness":"m","handrail_height":"m","bottom_offset":"m"},
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "limits":{"run_min_m":0.3,"width_m":[0.5,5.0],"total_rise_m":[0.1,10.0],"risers":[2,100],"slab_thickness_m":[0.05,0.5],"handrail_height_m":[0.5,1.5],"bottom_offset_m":[-100.0,100.0]},
            "semantics":"One native Stair solid. kind is straight (default) or two-flight u_turn/l_turn (schema v63). Optional bottom_offset (default 0.0, omitted when 0.0) shifts the start datum relative to the owning story elevation; negative values support suspended or split-level flights (nonzero bottom_offset requires schema v66). Update replaces the full spec while preserving identity and uses the shared undo transaction.",
            "errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL"]
        }));
    }
    if name == "ramp" {
        return Some(json!({
            "name":name,"version":1,"native_type":true,
            "units":{"coordinates":"m","width":"m","bottom_offset":"m","total_rise":"m","slab_thickness":"m","side_wall_height":"m","side_wall_thickness":"m"},
            "input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},
            "parameters_schema":parameters_schema,"output_schema":preview_schema(),
            "semantics":"One native Ramp solid. kind is straight (default, historic field set) or a two-flight u_turn/l_turn switchback: two flights joined by a seamless flat half-platform at half rise (its depth is landing_depth, default width), with a true U/L plan footprint (a plain rectangle for a flush tight double-run) and exact slab volume plan_area*slab_thickness. start/end are the slab top-centreline endpoints; bottom_offset is relative to the owning story. At start the underside is exactly story_elevation+bottom_offset; at end the top is exactly story_elevation+bottom_offset+total_rise. total_rise=0 is a horizontal platform at one slab thickness above base; positive total_rise must be at least slab_thickness. width is the full slab width. Straight ramps allow optional solid side guard walls that follow the slope (side_wall_height=0 means none); turn ramps are a single slab body and require side_wall_height=0. The mesh is one closed manifold; plan exposes the outline and rising slope arrow. Turn ramps serialise kind and require native document version 64; straight ramps keep version 61. Schedule kind is Ramp (never Roof). Update replaces the full spec, preserves identity and uses the shared undo transaction.",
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
            "semantics":"One native planar Drafting GridElement in the current story/worksheet. start/end are marker centres even when markers are disabled. Enabled markers inset the visible axis by radius_m at each respective endpoint. Each enabled end displays the same authored label centred at its endpoint, horizontal in project XY. Text height and radius are model metres; text may extend outside its circle and is never silently resized. line_pattern=solid or dash_dot (dash_dot prints a fine architectural point-dash axis); no fill. Duplicate labels are allowed and do not renumber or modify other axes. Publication plans print the dashed axis inside the marker circles; elevation/section projections draw a vertical axis where a horizontal grid line intersects the projection baseline, with circle labels at top and bottom when the point lies inside the crop. This element does not modify global construction/snap grid_settings. Complete spec replacement preserves identity, ownership and metadata; omitted style preserves existing style and cross-subtype updates refuse. Paths and text are derived, not separate persisted elements. Baseline length is the distance between authored centres; visible axis length excludes enabled marker radii, never includes marker circumference.",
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
            "unsupported":"Static coordinates by default; the optional associative linear source resolves two wall-endpoint anchors live from one host wall (move/stretch updates the value with no annotation edit; deleting the host explicitly detaches the dimension to its last resolved static values in the same atomic command). No guessed host, no silent rebinding, no node anchors on polygonal outlines, no rich text, chain dimension or custom dimension-value override. XY transforms preserve explicitly authored vertical elevation/datum values.",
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
        json!({"name":name,"version":1,"units":{"length":"m","area":"m2","angle":"degrees","radius":"m"},"coordinate_space":"project","input_schema":{"$schema":"https://json-schema.org/draft/2020-12/schema","allOf":[variant],"$defs":definitions},"parameters_schema":parameters_schema,"output_schema":preview_schema(),"output_applies_to":"prepare_native_change success structured result, not an element created by describe_command","preconditions":["explicit instance/document target","expected revision","fresh expected_context_revision for selection/current-story dependent input","existing writable story/layer","prepare then immutable commit"],"concept_mass_semantics":if name=="concept_mass" {json!({"boundary":"authored polygon with optional per-segment outline arcs (parallel arcs array) minus through holes; not a bounding box proxy", "height":"vertical envelope rise in metres; bottom_offset relative to home story", "footprint":"geometric footprint minus through holes, not floor or space area", "volume":"geometric envelope volume, not construction material or habitable space", "relationships":"no automatic Zone association; no floor count or facade/opening inference", "scope":"explicit concept intent, not surveyed/approved facts"})}else{Value::Null},"zone_semantics":if name=="zone" {json!({"space_name":"Unicode geometry.space_name; creates.name is only the ASCII transaction reference", "number":"Z plus stable element ID", "boundary":"explicit outline with holes; not associated with walls", "height":"clear height, default 3m; bottom_offset relative to home story", "label":"optional label_position; null finds an interior point automatically", "surface":"optional opaque solid RGB/name or inherit construction material. Omitted on update preserves the existing surface. Explicit inherit resets it. Separate from purpose/category and construction material; no texture or transparency support.", "area":"geometric boundary area minus holes", "volume":"area times clear height; not material volume", "analysis":"use analyze_spaces for overlap, near boundaries and explicit-domain coverage; no door/code compliance claim"})} else {Value::Null},"semantics":"native type; existing shared geometry, validation, atomic BatchChange, one undo; creates resolve together then edits in order. Update is a complete geometry replacement preserving identity/story/layer/material/other metadata; every geometry field is required unless schema supplies a default. Read shape plus slab_contour for complete slab outline, holes, arcs, edge settings and elevation; wall_contour exposes optional authored wall contours. Do not infer editable contours from display bounds. Remove of a host wall cascades to its hosted openings; preview changes and dependencies list the affected elements; any locked dependent rejects the batch. Move of a wall carries hosted geometry through its host reference; moving an opening alone follows the existing host-axis rules.","effects":{"prepare":"immutable preview; no IDs consumed, no history change","commit":"atomic shared typed transaction; one Undo; dependent opening hosts resolved together","cancel":"removes uncommitted preview; no rollback after commit","undo":"only unchanged top transaction; later edits cause UNDO_CONFLICT"},"errors":["TARGET_MISMATCH","REVISION_CONFLICT","CONTEXT_CONFLICT","WRITE_NOT_AUTHORIZED","WRITE_AUTHORIZATION_SUSPENDED","INVALID_NATIVE_COMMAND","INVALID_PROPOSAL","PREVIEW_CAPACITY","BATCH_LIMIT"],"unsupported":"variants absent from schema are not silently approximated; concept-mass outline arcs are supported through the parallel arcs array; other curved creates, hole arcs, multi-plane roofs, multi-flight stairs are outside this v1. Existing unsupported curved parameters cannot be replaced through this schema; concept-mass contour edits route through patch_spatial footprint."}),
    )
}

#[cfg(test)]
mod contract_tests {
    use super::*;

    #[test]
    fn control_pack_prefix_schema_documents_literal_separator() {
        let description = describe("render_view_snapshot").expect("render_view_snapshot contract");
        let prefix = &description["input_schema"]["properties"]["control_pack"]["properties"]["prefix"]
            ["description"];
        let text = prefix.as_str().expect("prefix description");
        assert!(text.contains("Literal file-name prefix"), "{text}");
        assert!(text.contains("trailing separator"), "{text}");
        assert!(text.contains("concatenated verbatim"), "{text}");
    }

    #[test]
    fn discovered_schema_states_remove_and_story_elevation_support() {
        let text = discovered_schema().to_string();
        assert!(text.contains("batch removal"), "{text}");
        assert!(text.contains("set_story_elevation"), "{text}");
        assert!(text.contains("Creating a new story"), "{text}");
    }

    #[test]
    fn remove_and_story_elevation_runtime_contracts_are_non_empty() {
        for name in ["remove", "story_elevation"] {
            let contract = describe(name).unwrap_or_else(|| panic!("{name} contract missing"));
            let usage = contract["usage"].as_str().unwrap_or_default();
            let semantics = contract["semantics"].as_str().unwrap_or_default();
            assert!(!usage.trim().is_empty(), "{name} usage must stay non-empty");
            assert!(
                !semantics.trim().is_empty(),
                "{name} semantics must stay non-empty"
            );
            assert!(
                contract["parameters_schema"].is_object(),
                "{name} parameters_schema must stay present"
            );
        }
        let remove = describe("remove").unwrap();
        assert!(
            remove["semantics"]
                .as_str()
                .unwrap()
                .contains("manual_lock")
        );
        assert!(
            remove["parameters_schema"]["properties"]
                .get("targets")
                .is_some(),
            "remove must keep its targets parameter"
        );
        let story = describe("story_elevation").unwrap();
        let props = &story["input_schema"]["properties"];
        assert!(
            props.get("story").is_some() && props.get("elevation").is_some(),
            "story_elevation must keep story and elevation parameters"
        );
    }

    #[test]
    fn aligned_command_descriptions_cover_branch_snapshot_morph_and_stair() {
        let snapshot = describe("render_view_snapshot").unwrap();
        let snap_usage = snapshot["usage"].as_str().unwrap();
        assert!(snap_usage.contains("control_pack"), "{snap_usage}");
        assert!(snap_usage.contains("output_path"), "{snap_usage}");
        assert!(snap_usage.contains("cutaway_axon"), "{snap_usage}");
        assert!(snap_usage.contains("[x,y,z]"), "{snap_usage}");

        let branches = describe("manage_branches").unwrap();
        let branch_props = &branches["input_schema"]["properties"];
        assert!(
            branch_props["name"]["description"]
                .as_str()
                .unwrap()
                .contains("never use 'branch'")
        );
        assert!(
            branch_props["to_base"]["description"]
                .as_str()
                .unwrap()
                .contains("BRANCH_UNKNOWN")
        );
        assert!(
            branches["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "HOST_SESSION_UNAVAILABLE")
        );

        let morph = describe("morph").unwrap();
        assert!(morph["usage"].as_str().unwrap().contains("spec"));
        assert!(morph["example"]["spec"]["vertices"].is_array());
        assert!(morph["example"]["spec"]["faces"].is_array());

        let stair = describe("stair").unwrap();
        assert!(
            stair["semantics"]
                .as_str()
                .unwrap()
                .contains("bottom_offset")
        );
        assert!(stair["limits"]["bottom_offset_m"].is_array());
    }
}
