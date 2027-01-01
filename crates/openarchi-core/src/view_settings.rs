use crate::layers::LayerDocument;
use crate::model::{Element, Material};
use serde::{Deserialize, Serialize};

/// Archicad's default wall cut fill is a light neutral grey in floor plan.
const WALL_CUT_FILL: [u8; 3] = [211, 211, 211];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenovationStatus {
    #[default]
    Existing,
    Demolition,
    New,
}

impl RenovationStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Existing => "Existing",
            Self::Demolition => "Demolition",
            Self::New => "New",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PenSet {
    ColorConceptual,
    Site500,
    #[default]
    Architectural100,
    BuildingPlans50,
    Detailing,
    Structural,
    Mechanical,
    Electrical,
    Grayscale,
}

impl PenSet {
    pub const ALL: [Self; 9] = [
        Self::ColorConceptual,
        Self::Site500,
        Self::Architectural100,
        Self::BuildingPlans50,
        Self::Detailing,
        Self::Structural,
        Self::Mechanical,
        Self::Electrical,
        Self::Grayscale,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ColorConceptual => "01 Color Conceptual",
            Self::Site500 => "02 Site 500",
            Self::Architectural100 => "03 Architectural 100",
            Self::BuildingPlans50 => "04 Building plans 50",
            Self::Detailing => "05 Detailing",
            Self::Structural => "06 Structural",
            Self::Mechanical => "07 Mechanical",
            Self::Electrical => "08 Electrical",
            Self::Grayscale => "09 Grayscale",
        }
    }

    pub fn palette(self) -> PenPalette {
        match self {
            Self::ColorConceptual => PenPalette::new([48, 86, 142], Some([228, 238, 250]), 1.0),
            Self::Site500 => PenPalette::new([74, 102, 66], Some([226, 235, 216]), 1.0),
            Self::Architectural100 => PenPalette::new([52, 60, 66], None, 1.0),
            Self::BuildingPlans50 => PenPalette::new([35, 68, 96], Some([224, 236, 246]), 0.9),
            Self::Detailing => PenPalette::new([32, 32, 35], None, 0.9),
            Self::Structural => PenPalette::new([58, 64, 74], Some([228, 231, 236]), 1.05),
            Self::Mechanical => PenPalette::new([30, 94, 104], Some([220, 240, 240]), 1.0),
            Self::Electrical => PenPalette::new([128, 78, 28], Some([246, 235, 216]), 1.0),
            Self::Grayscale => PenPalette::new([70, 70, 70], Some([232, 232, 232]), 0.9),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PenPalette {
    pub line: [u8; 3],
    pub fill_tint: Option<[u8; 3]>,
    pub line_scale: f64,
}

impl PenPalette {
    const fn new(line: [u8; 3], fill_tint: Option<[u8; 3]>, line_scale: f64) -> Self {
        Self {
            line,
            fill_tint,
            line_scale,
        }
    }

    pub fn line_for(self, part: PlanPart) -> [u8; 3] {
        match part {
            PlanPart::Wall => self.line,
            PlanPart::Slab => mix(self.line, [255, 255, 255], 0.18),
            PlanPart::Stair => mix(self.line, [235, 205, 150], 0.12),
            PlanPart::Polyline => mix(self.line, [0, 0, 0], 0.1),
            PlanPart::Opening => self.line,
        }
    }

    pub fn width_mm(self, part: PlanPart) -> f64 {
        let base = match part {
            PlanPart::Wall => 0.35,
            PlanPart::Slab => 0.18,
            PlanPart::Stair => 0.25,
            PlanPart::Polyline => 0.13,
            PlanPart::Opening => 0.25,
        };
        (base * self.line_scale).clamp(0.08, 1.2)
    }

    pub fn tint_fill(self, color: [u8; 3]) -> [u8; 3] {
        self.fill_tint.map_or(color, |tint| mix(color, tint, 0.34))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartialStructureDisplay {
    #[default]
    EntireModel,
    WithoutFinishes,
    CoreOnly,
    CoreOfLoadBearingOnly,
}

impl PartialStructureDisplay {
    pub const ALL: [Self; 4] = [
        Self::EntireModel,
        Self::WithoutFinishes,
        Self::CoreOnly,
        Self::CoreOfLoadBearingOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::EntireModel => "Entire Model",
            Self::WithoutFinishes => "Without Finishes",
            Self::CoreOnly => "Core Only",
            Self::CoreOfLoadBearingOnly => "Core of Load-Bearing Elements Only",
        }
    }

    pub fn shows(self, material: Material) -> bool {
        match self {
            Self::EntireModel => true,
            Self::WithoutFinishes => material != Material::Plaster,
            Self::CoreOnly | Self::CoreOfLoadBearingOnly => material == Material::Concrete,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelViewOptions {
    Site,
    Drafting,
    #[default]
    BuildingPlans,
    CeilingPlans,
    SectionsElevations,
}

impl ModelViewOptions {
    pub const ALL: [Self; 5] = [
        Self::Site,
        Self::Drafting,
        Self::BuildingPlans,
        Self::CeilingPlans,
        Self::SectionsElevations,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Site => "01 Site",
            Self::Drafting => "02 Drafting",
            Self::BuildingPlans => "03 Building Plans",
            Self::CeilingPlans => "04 Ceiling Plans",
            Self::SectionsElevations => "05 Sections and Elevations",
        }
    }

    pub fn shows(self, part: PlanPart) -> bool {
        match self {
            Self::CeilingPlans => part != PlanPart::Slab,
            Self::SectionsElevations => {
                matches!(
                    part,
                    PlanPart::Wall | PlanPart::Polyline | PlanPart::Opening
                )
            }
            _ => true,
        }
    }

    pub fn fills(self, part: PlanPart) -> bool {
        match self {
            Self::Drafting | Self::SectionsElevations => false,
            Self::CeilingPlans => part != PlanPart::Stair,
            _ => true,
        }
    }

    pub fn draw_treads(self) -> bool {
        !matches!(self, Self::CeilingPlans | Self::SectionsElevations)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphicOverrides {
    #[default]
    NoOverrides,
    CeilingPlan,
    FirePlan,
    HighlightProblems,
    SamMembersEditedManually,
    SimplifiedPlan,
    SitePlan,
    StructuralPlan,
}

impl GraphicOverrides {
    pub const ALL: [Self; 8] = [
        Self::NoOverrides,
        Self::CeilingPlan,
        Self::FirePlan,
        Self::HighlightProblems,
        Self::SamMembersEditedManually,
        Self::SimplifiedPlan,
        Self::SitePlan,
        Self::StructuralPlan,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::NoOverrides => "No Overrides",
            Self::CeilingPlan => "Ceiling Plan",
            Self::FirePlan => "Fire Plan",
            Self::HighlightProblems => "Highlight Problems",
            Self::SamMembersEditedManually => "SAM Members Edited Manually",
            Self::SimplifiedPlan => "Simplified Plan",
            Self::SitePlan => "Site Plan",
            Self::StructuralPlan => "Structural Plan",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenovationFilter {
    #[default]
    ShowAllElements,
    ExistingPlan,
    DemolitionPlan,
    AfterDemolition,
    ChangePlan,
    NewConstruction,
    PlannedStatus,
}

impl RenovationFilter {
    pub const ALL: [Self; 7] = [
        Self::ShowAllElements,
        Self::ExistingPlan,
        Self::DemolitionPlan,
        Self::AfterDemolition,
        Self::ChangePlan,
        Self::NewConstruction,
        Self::PlannedStatus,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::ShowAllElements => "00 Show All Elements",
            Self::ExistingPlan => "01 Existing Plan",
            Self::DemolitionPlan => "02 Demolition Plan",
            Self::AfterDemolition => "03 After Demolition",
            Self::ChangePlan => "04 Change Plan",
            Self::NewConstruction => "05 New Construction",
            Self::PlannedStatus => "06 Planned Status",
        }
    }

    pub fn shows(self, status: RenovationStatus) -> bool {
        match self {
            Self::ShowAllElements | Self::ChangePlan | Self::PlannedStatus => true,
            Self::ExistingPlan | Self::DemolitionPlan => {
                matches!(
                    status,
                    RenovationStatus::Existing | RenovationStatus::Demolition
                )
            }
            Self::AfterDemolition | Self::NewConstruction => {
                matches!(status, RenovationStatus::Existing | RenovationStatus::New)
            }
        }
    }

    pub fn highlights_demolition(self) -> bool {
        matches!(self, Self::DemolitionPlan | Self::ChangePlan)
    }

    pub fn highlights_new(self) -> bool {
        matches!(
            self,
            Self::ChangePlan | Self::NewConstruction | Self::PlannedStatus
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DimensionStyle {
    Din,
    #[default]
    PlainMeter,
    PlainMillimeter,
    UsArchitect,
    UsBuilder,
    UsDetailing,
}

impl DimensionStyle {
    pub const ALL: [Self; 6] = [
        Self::Din,
        Self::PlainMeter,
        Self::PlainMillimeter,
        Self::UsArchitect,
        Self::UsBuilder,
        Self::UsDetailing,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Din => "DIN",
            Self::PlainMeter => "Plain Meter",
            Self::PlainMillimeter => "Plain Millimeter",
            Self::UsArchitect => "US Architect",
            Self::UsBuilder => "US Builder",
            Self::UsDetailing => "US Detailing",
        }
    }

    pub fn format_length(self, meters: f64) -> String {
        let meters = meters.max(0.);
        match self {
            Self::Din => format!("{:.0} mm", meters * 1000.),
            Self::PlainMeter => format!("{:.3} m", meters),
            Self::PlainMillimeter => format!("{:.0} mm", meters * 1000.),
            Self::UsArchitect => {
                let total_inches = meters * 39.370_08;
                let feet = (total_inches / 12.).floor();
                let inches = total_inches - feet * 12.;
                format!("{feet:.0}'-{inches:.2}\"")
            }
            Self::UsBuilder => format!("{:.2} ft", meters * 3.280_84),
            Self::UsDetailing => format!("{:.2}\"", meters * 39.370_08),
        }
    }

    pub fn format_signed_length(self, meters: f64) -> String {
        if meters < 0. {
            format!("-{}", self.format_length(-meters))
        } else {
            self.format_length(meters)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignOption {
    pub id: u32,
    pub name: String,
}

/// Explicit membership scope shared by view filtering and authored-space analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignOptionScope {
    All {},
    Main {},
    Option { id: u32 },
}
impl DesignOptionScope {
    pub fn active(id: Option<u32>) -> Self {
        id.map_or(Self::Main {}, |id| Self::Option { id })
    }
    pub fn contains(self, membership: Option<u32>) -> bool {
        match self {
            Self::All {} => true,
            Self::Main {} => membership.is_none(),
            Self::Option { id } => membership.is_none() || membership == Some(id),
        }
    }
}

impl Default for DesignOptionScope {
    fn default() -> Self {
        Self::All {}
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignOptions {
    #[serde(default)]
    pub options: Vec<DesignOption>,
    #[serde(default)]
    pub next_id: u32,
}

impl DesignOptions {
    pub fn create(&mut self, name: String) -> u32 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.options.push(DesignOption { id, name });
        id
    }

    pub fn remove(&mut self, id: u32) {
        self.options.retain(|option| option.id != id);
    }

    pub fn name(&self, id: u32) -> Option<&str> {
        self.options
            .iter()
            .find(|option| option.id == id)
            .map(|option| option.name.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanPart {
    Wall,
    Slab,
    Stair,
    Polyline,
    Opening,
}

impl Element {
    pub fn plan_part(&self) -> PlanPart {
        match self.shape {
            crate::model::Shape::Beam { .. }
            | crate::model::Shape::Column { .. }
            | crate::model::Shape::Railing { .. }
            | crate::model::Shape::Lamp { .. }
            | crate::model::Shape::CurtainWall { .. }
            | crate::model::Shape::VoidOpening { .. }
            | crate::model::Shape::WallEnd { .. }
            | crate::model::Shape::CornerWindow { .. }
            | crate::model::Shape::Skylight { .. }
            | crate::model::Shape::Mesh { .. }
            | crate::model::Shape::Shell { .. }
            | crate::model::Shape::Morph { .. } => PlanPart::Wall,
            crate::model::Shape::Wall { .. } => PlanPart::Wall,
            crate::model::Shape::GsmObject { .. }
            | crate::model::Shape::ConceptMass { .. }
            | crate::model::Shape::Zone { .. }
            | crate::model::Shape::Roof { .. }
            | crate::model::Shape::Slab { .. } => PlanPart::Slab,
            crate::model::Shape::Stair { .. } | crate::model::Shape::Ramp { .. } => PlanPart::Stair,
            crate::model::Shape::Polyline { .. } | crate::model::Shape::Drafting { .. } => {
                PlanPart::Polyline
            }
            crate::model::Shape::Opening { .. } => PlanPart::Opening,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanElementStyle {
    pub fill: Option<[u8; 3]>,
    pub line: [u8; 3],
    pub line_width_mm: f64,
    pub draw_treads: bool,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Zone3dDisplayMode {
    #[default]
    Hidden,
    Wireframe,
    Translucent,
}

impl Zone3dDisplayMode {
    pub const ALL: [Self; 3] = [Self::Hidden, Self::Wireframe, Self::Translucent];

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Hidden => "Hidden",
            Self::Wireframe => "Wireframe",
            Self::Translucent => "Translucent",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Hidden => "Zones: Hidden",
            Self::Wireframe => "Zones: Wireframe",
            Self::Translucent => "Zones: Translucent",
        }
    }

    pub fn command(self, project: &crate::model::Project) -> crate::command::ModelCommand {
        let mut plan = project.plan_options.clone();
        plan.zone_3d_display = self;
        crate::command::ModelCommand::SetOptions {
            plan: Some(plan),
            design: None,
            guide: None,
            grid: None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Model3dStyle {
    Wireframe,
    Shaded,
    #[default]
    ShadedWithEdges,
    HiddenLine,
}
impl Model3dStyle {
    /// Presentation order shared by every menu surface.
    pub const ALL: [Self; 4] = [
        Self::Wireframe,
        Self::HiddenLine,
        Self::Shaded,
        Self::ShadedWithEdges,
    ];
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    /// The adjustable 3D line width only applies to the edge-drawing styles.
    /// Wireframe and Shaded stay at the legacy 1 px regardless of the stored
    /// width preference; menus disable the width control for those styles.
    pub fn supports_line_width(self) -> bool {
        matches!(self, Self::HiddenLine | Self::ShadedWithEdges)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Wireframe => "Wireframe",
            Self::HiddenLine => "Hidden Line",
            Self::Shaded => "Shaded",
            Self::ShadedWithEdges => "Shaded with edges",
        }
    }
    pub fn command(self, project: &crate::model::Project) -> crate::command::ModelCommand {
        let mut plan = project.plan_options.clone();
        plan.model_3d_style = self;
        crate::command::ModelCommand::SetOptions {
            plan: Some(plan),
            design: None,
            guide: None,
            grid: None,
        }
    }
}

/// Runtime-only display switches for OADP design intent overlays in 2D/3D
/// viewports. Never serialized, never bumps schema_version, and never marks a
/// document dirty on toggle or pan/zoom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesignIntentOverlays {
    pub show_flow_and_adjacency: bool,
    pub show_human_locks: bool,
    pub show_site_envelope: bool,
    pub show_daylight_depth: bool,
    pub show_structural_skeleton: bool,
}

impl DesignIntentOverlays {
    pub fn any_enabled(self) -> bool {
        self.show_flow_and_adjacency
            || self.show_human_locks
            || self.show_site_envelope
            || self.show_daylight_depth
            || self.show_structural_skeleton
    }

    pub fn all_enabled(self) -> bool {
        self.show_flow_and_adjacency
            && self.show_human_locks
            && self.show_site_envelope
            && self.show_daylight_depth
            && self.show_structural_skeleton
    }

    pub fn set_all(&mut self, enabled: bool) {
        self.show_flow_and_adjacency = enabled;
        self.show_human_locks = enabled;
        self.show_site_envelope = enabled;
        self.show_daylight_depth = enabled;
        self.show_structural_skeleton = enabled;
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanOptions {
    /// Confirmed three-dimensional view cuts; interaction drafts are not saved.
    #[serde(
        default,
        skip_serializing_if = "crate::cutaway::CutawayDocument::is_default"
    )]
    pub cutaway: crate::cutaway::CutawayDocument,
    /// A coordinate reference only. Geometry and the grid retain project coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_origin: Option<crate::model::Point>,
    #[serde(default, skip_serializing_if = "Model3dStyle::is_default")]
    pub model_3d_style: Model3dStyle,
    /// Whole-pixel 3D edge line width (1..=5). Applies to the line-bearing
    /// styles (HiddenLine / Wireframe / ShadedWithEdges); older documents
    /// without this field read as 1 px.
    #[serde(
        default = "default_line_width_px",
        deserialize_with = "deserialize_line_width_px",
        skip_serializing_if = "is_default_line_width_px"
    )]
    pub line_width_px: u8,
    /// Interactive 3D viewport display mode for Zone volumes. Defaults to
    /// `Hidden` so rooms never occlude architectural solids on open. 2D floor
    /// plan Zone tints and area labels are always unaffected.
    #[serde(default, skip_serializing_if = "Zone3dDisplayMode::is_default")]
    pub zone_3d_display: Zone3dDisplayMode,
    /// Currently consumed by inclined columns; legacy elements keep their display.
    #[serde(
        default,
        skip_serializing_if = "crate::column_plan::FloorPlanCutSettings::is_default"
    )]
    pub floor_plan_cut: crate::column_plan::FloorPlanCutSettings,
    /// Runtime canvas scope. Never serialized or recorded as a document edit.
    #[serde(skip)]
    pub active_worksheet: Option<u64>,
    /// Runtime-only 2D/3D design intent overlay toggles. Never serialized.
    #[serde(skip)]
    pub design_intent_overlays: DesignIntentOverlays,
    #[serde(default = "default_drawing_scale")]
    pub drawing_scale: u32,
    #[serde(default)]
    pub orientation_degrees: f64,
    #[serde(default)]
    pub pen_set: PenSet,
    #[serde(default)]
    pub partial_structure: PartialStructureDisplay,
    #[serde(default)]
    pub model_view: ModelViewOptions,
    #[serde(default)]
    pub graphic_overrides: GraphicOverrides,
    #[serde(default)]
    pub renovation_filter: RenovationFilter,
    #[serde(default)]
    pub dimension_style: DimensionStyle,
    /// Active design option. `None` means Main Model Only.
    #[serde(default)]
    pub active_design_option: Option<u32>,
}

const fn default_drawing_scale() -> u32 {
    100
}

pub const LINE_WIDTH_MIN_PX: u8 = 1;
pub const LINE_WIDTH_MAX_PX: u8 = 5;
pub const LINE_WIDTH_PX_OPTIONS: [u8; 5] = [1, 2, 3, 4, 5];

/// Stable translation key for each selectable width step.
pub const fn line_width_px_label(width_px: u8) -> &'static str {
    match width_px {
        2 => "2 px",
        3 => "3 px",
        4 => "4 px",
        5 => "5 px",
        _ => "1 px",
    }
}

pub const fn clamp_line_width_px(width_px: u8) -> u8 {
    if width_px < LINE_WIDTH_MIN_PX {
        LINE_WIDTH_MIN_PX
    } else if width_px > LINE_WIDTH_MAX_PX {
        LINE_WIDTH_MAX_PX
    } else {
        width_px
    }
}

const fn default_line_width_px() -> u8 {
    LINE_WIDTH_MIN_PX
}

fn is_default_line_width_px(width_px: &u8) -> bool {
    *width_px == LINE_WIDTH_MIN_PX
}

fn deserialize_line_width_px<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u8, D::Error> {
    Ok(clamp_line_width_px(u8::deserialize(deserializer)?))
}

/// Shared SetOptions command for the 3D line width so menus, the capsule and
/// the CLI/MCP path all commit through the same undoable transaction.
pub fn line_width_command(
    project: &crate::model::Project,
    width_px: u8,
) -> crate::command::ModelCommand {
    let mut plan = project.plan_options.clone();
    plan.line_width_px = clamp_line_width_px(width_px);
    crate::command::ModelCommand::SetOptions {
        plan: Some(plan),
        design: None,
        guide: None,
        grid: None,
    }
}

impl Default for PlanOptions {
    fn default() -> Self {
        Self {
            cutaway: Default::default(),
            user_origin: None,
            model_3d_style: Default::default(),
            line_width_px: default_line_width_px(),
            zone_3d_display: Default::default(),
            floor_plan_cut: Default::default(),
            active_worksheet: None,
            design_intent_overlays: DesignIntentOverlays::default(),
            drawing_scale: default_drawing_scale(),
            orientation_degrees: 0.,
            pen_set: PenSet::default(),
            partial_structure: PartialStructureDisplay::default(),
            model_view: ModelViewOptions::default(),
            graphic_overrides: GraphicOverrides::default(),
            renovation_filter: RenovationFilter::default(),
            dimension_style: DimensionStyle::default(),
            active_design_option: None,
        }
    }
}

pub const SCALE_PRESETS: [u32; 16] = [
    300, 75, 30, 150, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000,
];
pub const ORIENTATION_PRESETS: [f64; 6] = [3.22, 183.22, 0., 90., 180., 270.];
pub const ZOOM_PRESETS: [u32; 7] = [1000, 500, 200, 100, 50, 20, 10];

impl PlanOptions {
    pub fn validate(&self) -> Result<(), String> {
        self.cutaway.validate()?;
        if self
            .user_origin
            .is_some_and(|point| !crate::precision::GeometryContext::point_in_range(point))
        {
            return Err("Invalid user origin".into());
        }
        self.floor_plan_cut.validate()?;
        if !self.orientation_degrees.is_finite()
            || !(-3600. ..=3600.).contains(&self.orientation_degrees)
        {
            return Err("Plan orientation must be finite".into());
        }
        if self.drawing_scale == 0 || self.drawing_scale > 10_000 {
            return Err("Drawing scale denominator must be between 1 and 10000".into());
        }
        Ok(())
    }

    pub fn normalized_orientation(&self) -> f64 {
        let value = self.orientation_degrees % 360.;
        if value < 0. { value + 360. } else { value }
    }

    pub fn element_visible(&self, element: &Element, layers: &LayerDocument) -> bool {
        element.worksheet == self.active_worksheet
            && layers.is_visible(element.layer.0)
            && self.partial_structure.shows(element.material)
            && self.renovation_filter.shows(element.renovation)
            && self.model_view.shows(element.plan_part())
            && DesignOptionScope::active(self.active_design_option).contains(element.design_option)
    }

    pub fn style_for(
        &self,
        element: &Element,
        pen: PenPalette,
        layers: &LayerDocument,
    ) -> Option<PlanElementStyle> {
        if !self.element_visible(element, layers) {
            return None;
        }
        let part = element.plan_part();
        let base_fill = match part {
            PlanPart::Wall => Some(WALL_CUT_FILL),
            PlanPart::Slab => Some(match element.material {
                Material::Timber => [233, 219, 193],
                _ => [237, 238, 230],
            }),
            PlanPart::Stair => Some([218, 211, 194]),
            PlanPart::Polyline => None,
            PlanPart::Opening => None,
        };
        let mut fill = if self.model_view.fills(part) {
            base_fill.map(|color| pen.tint_fill(color))
        } else {
            None
        };
        let mut line = pen.line_for(part);
        let mut width = pen.width_mm(part);
        let mut draw_treads = part == PlanPart::Stair && self.model_view.draw_treads();

        match self.graphic_overrides {
            GraphicOverrides::NoOverrides | GraphicOverrides::SamMembersEditedManually => {}
            GraphicOverrides::CeilingPlan => {
                fill = Some([236, 239, 243]);
                line = [48, 70, 102];
            }
            GraphicOverrides::FirePlan => {
                fill = Some([247, 219, 216]);
                line = [176, 45, 42];
                width *= 1.12;
            }
            GraphicOverrides::HighlightProblems => {
                fill = None;
                line = [214, 116, 30];
                width *= 1.45;
            }
            GraphicOverrides::SimplifiedPlan => {
                fill = None;
                line = [92, 98, 104];
                width *= 0.68;
                draw_treads = false;
            }
            GraphicOverrides::SitePlan => {
                fill = Some([220, 231, 207]);
                line = [64, 98, 52];
            }
            GraphicOverrides::StructuralPlan => {
                fill = Some([204, 209, 214]);
                line = [56, 61, 68];
                if part == PlanPart::Polyline {
                    return None;
                }
            }
        }

        if self.renovation_filter.highlights_demolition()
            && element.renovation == RenovationStatus::Demolition
        {
            fill = Some([246, 205, 199]);
            line = [190, 48, 42];
            width *= 1.2;
        }
        if self.renovation_filter.highlights_new() && element.renovation == RenovationStatus::New {
            fill = Some([204, 234, 212]);
            line = [43, 126, 69];
            width *= 1.1;
        }

        Some(PlanElementStyle {
            fill,
            line,
            line_width_mm: width.clamp(0.05, 4.),
            draw_treads,
        })
    }
}

fn mix(a: [u8; 3], b: [u8; 3], amount: f64) -> [u8; 3] {
    let amount = amount.clamp(0., 1.);
    [
        (a[0] as f64 * (1. - amount) + b[0] as f64 * amount) as u8,
        (a[1] as f64 * (1. - amount) + b[1] as f64 * amount) as u8,
        (a[2] as f64 * (1. - amount) + b[2] as f64 * amount) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{ARCHICAD_LAYER, ElementLayer, LayerDocument, LayerStatus};
    use crate::model::{Point, Shape};

    fn wall(layer: u32, renovation: RenovationStatus) -> Element {
        Element {
            worksheet: None,
            id: 1,
            name: "Wall 001".into(),
            story: 0,
            material: Material::Concrete,
            layer: ElementLayer(layer),
            renovation,
            design_option: None,
            wall_contour: None,
            slab_contour: None,
            opening_joinery: None,
            wall_settings: None,
            semantic_key: None,
            manual_lock: false,
            scope: None,
            compiled_from: None,
            manual_override: false,
            shape: Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(1., 0.),
                thickness: 0.2,
                height: 3.,
            },
        }
    }

    #[test]
    fn options_gate_layers_partial_structure_and_renovation() {
        let options = PlanOptions::default();
        let mut layers = LayerDocument::template();
        let structural_wall = layers
            .layers
            .iter()
            .find(|l| l.name == "Structural - Wall")
            .unwrap()
            .id;
        let element = wall(structural_wall, RenovationStatus::Demolition);

        layers.layer_mut(structural_wall).unwrap().status.visible = false;
        assert!(!options.element_visible(&element, &layers));

        layers.layer_mut(structural_wall).unwrap().status.visible = true;
        let mut demolition = options.clone();
        demolition.renovation_filter = RenovationFilter::DemolitionPlan;
        assert!(demolition.element_visible(&element, &layers));

        let mut core_only = demolition.clone();
        core_only.partial_structure = PartialStructureDisplay::CoreOnly;
        assert!(core_only.element_visible(&element, &layers));
        let mut without_finishes = demolition.clone();
        without_finishes.partial_structure = PartialStructureDisplay::WithoutFinishes;
        assert!(without_finishes.element_visible(&element, &layers));

        let mut plaster = element.clone();
        plaster.material = Material::Plaster;
        assert!(!without_finishes.element_visible(&plaster, &layers));
    }

    #[test]
    fn hidden_layer_hides_elements_until_restored() {
        let options = PlanOptions::default();
        let mut layers = LayerDocument::template();
        let element = wall(ARCHICAD_LAYER, RenovationStatus::Existing);
        assert!(options.element_visible(&element, &layers));
        layers.set_status(
            ARCHICAD_LAYER,
            LayerStatus {
                visible: false,
                ..LayerStatus::default()
            },
        );
        assert!(
            options.element_visible(&element, &layers),
            "protected layer stays visible"
        );
    }

    #[test]
    fn dimension_style_formats_the_same_length_in_declared_units() {
        assert_eq!(DimensionStyle::PlainMeter.format_length(2.5), "2.500 m");
        assert_eq!(
            DimensionStyle::PlainMillimeter.format_length(2.5),
            "2500 mm"
        );
        assert_eq!(DimensionStyle::UsBuilder.format_length(3.048), "10.00 ft");
        assert!(
            DimensionStyle::UsArchitect
                .format_length(0.3048)
                .contains('\'')
        );
    }

    #[test]
    fn renovation_filters_show_and_highlight_the_expected_statuses() {
        assert!(!RenovationFilter::AfterDemolition.shows(RenovationStatus::Demolition));
        assert!(RenovationFilter::DemolitionPlan.shows(RenovationStatus::Demolition));
        assert!(RenovationFilter::NewConstruction.shows(RenovationStatus::New));
        assert!(!RenovationFilter::ExistingPlan.shows(RenovationStatus::New));
        assert!(RenovationFilter::ChangePlan.highlights_demolition());
        assert!(RenovationFilter::ChangePlan.highlights_new());
    }

    #[test]
    fn model3d_hidden_line_roundtrips_and_legacy_styles_are_unchanged() {
        assert_eq!(
            serde_json::to_string(&Model3dStyle::HiddenLine).unwrap(),
            "\"hidden_line\""
        );
        assert_eq!(
            serde_json::from_str::<Model3dStyle>("\"hidden_line\"").unwrap(),
            Model3dStyle::HiddenLine
        );
        for (style, wire) in [
            (Model3dStyle::Wireframe, "\"wireframe\""),
            (Model3dStyle::Shaded, "\"shaded\""),
            (Model3dStyle::ShadedWithEdges, "\"shaded_with_edges\""),
        ] {
            assert_eq!(serde_json::to_string(&style).unwrap(), wire);
            assert_eq!(serde_json::from_str::<Model3dStyle>(wire).unwrap(), style);
        }
        assert_eq!(Model3dStyle::default(), Model3dStyle::ShadedWithEdges);
        assert_eq!(Model3dStyle::HiddenLine.label(), "Hidden Line");
        assert_eq!(Model3dStyle::ALL.len(), 4);
        assert!(Model3dStyle::ALL.contains(&Model3dStyle::HiddenLine));
        let project = crate::model::Project::default();
        match Model3dStyle::HiddenLine.command(&project) {
            crate::command::ModelCommand::SetOptions {
                plan: Some(plan), ..
            } => {
                assert_eq!(plan.model_3d_style, Model3dStyle::HiddenLine);
            }
            _ => panic!("style command must use SetOptions"),
        }
    }

    #[test]
    fn line_width_defaults_to_one_and_clamps_to_1_through_5() {
        let plan: PlanOptions = serde_json::from_str("{}").unwrap();
        assert_eq!(plan.line_width_px, 1);
        assert_eq!(
            serde_json::from_str::<PlanOptions>("{\"line_width_px\":3}")
                .unwrap()
                .line_width_px,
            3
        );
        assert_eq!(
            serde_json::from_str::<PlanOptions>("{\"line_width_px\":0}")
                .unwrap()
                .line_width_px,
            1
        );
        assert_eq!(
            serde_json::from_str::<PlanOptions>("{\"line_width_px\":200}")
                .unwrap()
                .line_width_px,
            5
        );
        for width in LINE_WIDTH_PX_OPTIONS {
            assert_eq!(clamp_line_width_px(width), width);
        }
        let default_json = serde_json::to_value(PlanOptions::default()).unwrap();
        assert!(default_json.get("line_width_px").is_none());
        let mut changed = PlanOptions::default();
        changed.line_width_px = 4;
        let serialized = serde_json::to_value(&changed).unwrap();
        assert_eq!(
            serialized.get("line_width_px").and_then(|v| v.as_u64()),
            Some(4)
        );
        assert_eq!(
            serde_json::from_value::<PlanOptions>(serialized)
                .unwrap()
                .line_width_px,
            4
        );
    }

    #[test]
    fn line_width_command_sets_clamped_width_through_shared_options_channel() {
        let project = crate::model::Project::default();
        match line_width_command(&project, 9) {
            crate::command::ModelCommand::SetOptions {
                plan: Some(plan), ..
            } => {
                assert_eq!(plan.line_width_px, 5);
                assert_eq!(plan.model_3d_style, project.plan_options.model_3d_style);
            }
            _ => panic!("line width command must use SetOptions"),
        }
        assert_eq!(line_width_px_label(1), "1 px");
        assert_eq!(line_width_px_label(5), "5 px");
    }

    #[test]
    fn default_wall_cut_fill_is_light_gray_for_every_material() {
        let options = PlanOptions::default();
        let layers = LayerDocument::template();
        let pen = PenSet::default().palette();
        for material in crate::surfaces::SurfaceLibrary::template().ids() {
            let mut element = wall(ARCHICAD_LAYER, RenovationStatus::Existing);
            element.material = material;
            let style = options
                .style_for(&element, pen, &layers)
                .expect("wall is visible");
            assert_eq!(style.fill, Some([211, 211, 211]), "{material:?}");
        }
    }
}
