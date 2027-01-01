//! Pure read-only view snapshots for Agents: one-shot plan / axonometric /
//! elevation / section PNGs rendered through the same publication capture
//! pipeline. No model, history, selection, revision or recovery state changes.
use crate::model::{Point, Project};
use crate::publication::{
    self, LayerState, LayoutViewpointKind, SavedView, Scene, output, viewpoint_capture,
};
use crate::viewpoint_projections::{
    self as vp, Document3dSpec, Document3dViewpoint, ElevationSpec, ElevationViewpoint, LookSide,
    SectionSpec, SectionViewpoint,
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write as _,
    path::{Component, Path, PathBuf},
};

pub const VIEW_SNAPSHOT_VERSION: u32 = 1;
pub const DEFAULT_MAX_WIDTH: u32 = 1200;
pub const MIN_MAX_WIDTH: u32 = 320;
pub const MAX_MAX_WIDTH: u32 = 2000;
/// Conservative printable area inside the A3 landscape page (mm).
pub const PRINTABLE_WIDTH_MM: f64 = 390.;
pub const PRINTABLE_HEIGHT_MM: f64 = 267.;
const COMMON_SCALES: [u32; 10] = [20, 50, 100, 150, 200, 250, 500, 1000, 2000, 5000];
const MAX_SCALE: u32 = 10_000;
const AXON_DEFAULT_DIRECTION: [f64; 3] = [-1., -1., -0.8];
const MODEL_BOUNDS_MARGIN_M: f64 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ElevationSide {
    South,
    North,
    East,
    West,
}

impl ElevationSide {
    fn label(self) -> &'static str {
        match self {
            Self::South => "south",
            Self::North => "north",
            Self::East => "east",
            Self::West => "west",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum View {
    Plan {
        story: u32,
        #[serde(default)]
        crop_m: Option<[f64; 4]>,
        #[serde(default)]
        scale: Option<u32>,
    },
    #[serde(rename = "axon_3d")]
    Axon3d {
        #[serde(default)]
        origin_m: Option<[f64; 3]>,
        #[serde(default)]
        view_direction: Option<[f64; 3]>,
        #[serde(default)]
        crop_m: Option<[f64; 4]>,
        #[serde(default)]
        scale: Option<u32>,
    },
    Elevation {
        side: ElevationSide,
        #[serde(default)]
        scale: Option<u32>,
    },
    Section {
        #[schemars(with = "crate::automation_registry::XY")]
        start: Point,
        #[schemars(with = "crate::automation_registry::XY")]
        end: Point,
        #[serde(default)]
        look_side: LookSide,
        depth_m: f64,
        z_min_m: f64,
        z_max_m: f64,
        #[serde(default)]
        scale: Option<u32>,
    },
    /// True perspective camera (eye -> target, vertical field of view in
    /// degrees). Line output is a deth-free wireframe; shaded output uses the
    /// same z-buffered renderer with directional sun shadow maps.
    #[serde(rename = "perspective_3d")]
    Perspective3d {
        eye_m: [f64; 3],
        target_m: [f64; 3],
        fov_deg: f64,
        #[serde(default)]
        up_m: Option<[f64; 3]>,
    },
    /// 2x2 labelled multi-view sheet. Exactly four cells are rendered at
    /// max_width/2 each and composed left-to-right, top-to-bottom.
    Sheet { cells: Vec<SheetCell> },
    /// Horizontal cutaway axonometric: a solid-capped band `[z_lo, z_hi]` of
    /// the requested story is clipped and drawn either shaded (sun + shadow)
    /// or as an orthographic line net.
    #[serde(rename = "cutaway_axon")]
    CutawayAxon {
        story: u32,
        /// Cut plane height above story elevation in metres (default 1.2 m).
        #[serde(default)]
        cut_offset_m: Option<f64>,
        /// Bottom clip offset relative to story elevation in metres (default -0.25 m).
        #[serde(default)]
        floor_offset_m: Option<f64>,
        #[serde(default)]
        view_direction: Option<[f64; 3]>,
        #[serde(default)]
        crop_m: Option<[f64; 4]>,
        #[serde(default)]
        scale: Option<u32>,
    },
    /// One-shot 2x2 architectural review sheet: shaded SW perspective, a
    /// shaded story cutaway, a line story plan and a shaded south elevation.
    #[serde(rename = "arch_review")]
    ArchReview {
        story: u32,
        #[serde(default)]
        cut_offset_m: Option<f64>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SheetCell {
    pub view: View,
    /// Defaults to line for plan/section cells and inherits the request
    /// render_style for 3D/elevation cells.
    #[serde(default)]
    pub render_style: Option<RenderStyle>,
    #[serde(default)]
    pub label: Option<String>,
}

impl View {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Plan { .. } => "plan",
            Self::Axon3d { .. } => "axon_3d",
            Self::Elevation { .. } => "elevation",
            Self::Section { .. } => "section",
            Self::Perspective3d { .. } => "perspective_3d",
            Self::Sheet { .. } => "sheet",
            Self::CutawayAxon { .. } => "cutaway_axon",
            Self::ArchReview { .. } => "arch_review",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderStyle {
    #[default]
    Line,
    Shaded,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub view: View,
    /// Existing directory + file name ending in `.png`; absolute path.
    pub output_path: String,
    /// Optional output width in pixels; default 1200 and range 320..=2000.
    #[serde(default)]
    pub max_width: Option<u32>,
    /// `line` is the historic HLR-only output; `shaded` adds a read-only
    /// z-buffered sun-lit surface fill for axon_3d/elevation/perspective_3d.
    #[serde(default)]
    pub render_style: RenderStyle,
    /// Optional normalised pixel-space zoom rectangle `[x0, y0, x1, y1]` in
    /// 0..=1 (origin top-left) applied to the final PNG. Unlike the model-space
    /// `crop_m`, this is a look-only local enlargement and never changes HLR.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    /// Optional sun direction (vector pointing toward the sun) for the
    /// deterministic hard-shadow map. Defaults to [0.36, -0.48, 0.80].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sun_direction: Option<[f64; 3]>,
    /// Optional switch for the deterministic directional shadow map
    /// (default true). false keeps only the diffuse sun shading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadows: Option<bool>,
    /// Show 3D/elevation/section solid Zone volumes. Defaults to false so Zone
    /// rooms never occlude interiors or cast roof shadows; Plan views always keep
    /// Zone room labels and tints.
    #[serde(default, skip_serializing_if = "is_false")]
    pub show_zones: bool,
}

/// Structured failure returned by the snapshot module. The handler maps this
/// to the existing `{error:{code,message}}` transport envelope.
#[derive(Clone, Debug)]
pub struct SnapshotError {
    pub code: &'static str,
    pub message: String,
}

impl SnapshotError {
    fn invalid(message: impl Into<String>) -> Self {
        Self {
            code: "INVALID_VIEW_SNAPSHOT",
            message: message.into(),
        }
    }
    fn output(message: impl Into<String>) -> Self {
        Self {
            code: "INVALID_OUTPUT_PATH",
            message: message.into(),
        }
    }
    fn render(message: impl Into<String>) -> Self {
        Self {
            code: "SNAPSHOT_RENDER_FAILED",
            message: message.into(),
        }
    }
    fn write(message: impl Into<String>) -> Self {
        Self {
            code: "SNAPSHOT_WRITE_FAILED",
            message: message.into(),
        }
    }
    pub fn response(self) -> Value {
        json!({"error":{"code":self.code,"message":self.message}})
    }
}

/// Build the one-shot scene for the requested view. Pure: only reads project.
fn view_scene(project: &Project, view: &View, show_zones: bool) -> Result<Scene, SnapshotError> {
    match view {
        View::Plan {
            story,
            crop_m,
            scale,
        } => plan_scene(project, *story, *crop_m, *scale),
        View::Axon3d {
            origin_m,
            view_direction,
            crop_m,
            scale,
        } => axon_scene(
            project,
            *origin_m,
            *view_direction,
            *crop_m,
            *scale,
            show_zones,
        ),
        View::Elevation { side, scale } => elevation_scene(project, *side, *scale, show_zones),
        View::Section {
            start,
            end,
            look_side,
            depth_m,
            z_min_m,
            z_max_m,
            scale,
        } => section_scene(
            project, *start, *end, *look_side, *depth_m, *z_min_m, *z_max_m, *scale, show_zones,
        ),
        View::Perspective3d { .. } => Err(SnapshotError::invalid(
            "perspective_3d has no shared HLR scene; render_style line/shaded is rendered by the software perspective camera",
        )),
        View::Sheet { .. } => Err(SnapshotError::invalid(
            "sheet views are composed from four independent cell renders",
        )),
        View::CutawayAxon { .. } => Err(SnapshotError::invalid(
            "cutaway_axon is rendered by the software cutaway renderer",
        )),
        View::ArchReview { .. } => Err(SnapshotError::invalid(
            "arch_review is composed from four independent cell renders",
        )),
    }
}

fn plan_scene(
    project: &Project,
    story: u32,
    crop_m: Option<[f64; 4]>,
    scale: Option<u32>,
) -> Result<Scene, SnapshotError> {
    if !project.stories.iter().any(|s| s.id == story) {
        return Err(SnapshotError::invalid(format!(
            "Plan story {story} does not exist"
        )));
    }
    let crop_m = match crop_m {
        Some(crop) => crop,
        None => {
            publication::bounds_for_current(project, story, None).map_err(SnapshotError::invalid)?
        }
    };
    let scale = match scale {
        Some(scale) => {
            validate_scale(scale)?;
            scale
        }
        None => auto_scale(crop_m)?,
    };
    let mut options = project.plan_options.clone();
    options.active_worksheet = None;
    options.drawing_scale = scale;
    let view = SavedView {
        id: 1,
        name: "View snapshot · Plan".into(),
        story,
        worksheet: None,
        crop_m,
        scale,
        plan_options: options,
        layer_states: project
            .layers
            .layers
            .iter()
            .map(|layer| LayerState {
                id: layer.id,
                visible: layer.status.visible,
                locked: layer.status.locked,
                solid_3d: layer.status.solid_3d,
                group: layer.group,
            })
            .collect(),
    };
    let mut scene = publication::capture(project, &view).map_err(SnapshotError::render)?;
    // The shared publication capture draws a stair's [Point;4] footprint. For
    // two-flight L/U stairs that field is only the bounding rectangle, so this
    // read-only snapshot swaps in the true plan_outline here without touching
    // the sibling-owned publication module.
    for element in &project.elements {
        let crate::model::Shape::Stair { spec } = &element.shape else {
            continue;
        };
        if spec.kind == crate::stairs::StairKind::Straight {
            continue;
        }
        let Ok(snapshot) = crate::stair_geometry::snapshot(spec, 0.0) else {
            continue;
        };
        let map = |points: &[Point]| -> Vec<[f64; 2]> {
            points
                .iter()
                .map(|point| {
                    publication::project_to_view(*point, view.plan_options.orientation_degrees)
                })
                .collect()
        };
        let footprint = map(&snapshot.source.footprint);
        let outline = map(&snapshot.source.plan_outline);
        for primitive in &mut scene.primitives {
            if let publication::Primitive::Path { rings, .. } = primitive
                && rings.len() == 1
                && rings[0] == footprint
            {
                rings[0] = outline.clone();
            }
        }
    }
    ensure_paper_fit(&scene)?;
    Ok(scene)
}

fn axon_scene(
    project: &Project,
    origin_m: Option<[f64; 3]>,
    view_direction: Option<[f64; 3]>,
    crop_m: Option<[f64; 4]>,
    scale: Option<u32>,
    show_zones: bool,
) -> Result<Scene, SnapshotError> {
    let (lo, hi) = visible_model_bounds(project)?;
    let origin = origin_m.unwrap_or_else(|| {
        [
            (lo[0] + hi[0]) * 0.5,
            (lo[1] + hi[1]) * 0.5,
            (lo[2] + hi[2]) * 0.5,
        ]
    });
    let direction = view_direction.unwrap_or(AXON_DEFAULT_DIRECTION);
    if let Some(crop) = crop_m {
        validate_crop(crop)?;
    }
    if let Some(scale) = scale {
        validate_scale(scale)?;
    }
    let span = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]) * 2.).clamp(1., 10_000.);
    let probe_scale = scale.unwrap_or(100);
    let viewpoint = Document3dViewpoint {
        id: 1,
        name: "View snapshot · Axon 3D".into(),
        spec: Document3dSpec {
            origin_m: origin,
            view_direction: direction,
            up: [0., 0., 1.],
            vertical_span_m: span,
            crop_m,
            scale: f64::from(probe_scale),
        },
    };
    let projection = vp::derive_document_3d_with_zones(project, &viewpoint, show_zones)
        .map_err(SnapshotError::render)?;
    projection_scene(
        project,
        LayoutViewpointKind::Document3d,
        &projection,
        crop_m,
        scale,
        None,
    )
}

fn elevation_scene(
    project: &Project,
    side: ElevationSide,
    scale: Option<u32>,
    show_zones: bool,
) -> Result<Scene, SnapshotError> {
    let (lo, hi) = visible_model_bounds(project)?;
    let (xmin, ymin, xmax, ymax, zmin, zmax) = (
        lo[0] - MODEL_BOUNDS_MARGIN_M,
        lo[1] - MODEL_BOUNDS_MARGIN_M,
        hi[0] + MODEL_BOUNDS_MARGIN_M,
        hi[1] + MODEL_BOUNDS_MARGIN_M,
        lo[2] - MODEL_BOUNDS_MARGIN_M,
        hi[2] + MODEL_BOUNDS_MARGIN_M,
    );
    // All four baselines use LookSide::Left, with baseline direction chosen so
    // that the building is not mirrored: south looks +Y, north -Y, east -X,
    // west +X. The baseline lies outside the 2 m expanded model bounds.
    let (start, end, depth_m) = match side {
        ElevationSide::South => (Point::new(xmin, ymin), Point::new(xmax, ymin), ymax - ymin),
        ElevationSide::North => (Point::new(xmax, ymax), Point::new(xmin, ymax), ymax - ymin),
        ElevationSide::East => (Point::new(xmax, ymin), Point::new(xmax, ymax), xmax - xmin),
        ElevationSide::West => (Point::new(xmin, ymax), Point::new(xmin, ymin), xmax - xmin),
    };
    if let Some(scale) = scale {
        validate_scale(scale)?;
    }
    let probe_scale = scale.unwrap_or(100);
    let spec = ElevationSpec {
        start,
        end,
        look_side: LookSide::Left,
        depth_m,
        z_min_m: zmin,
        z_max_m: zmax,
        scale: f64::from(probe_scale),
    };
    let viewpoint = ElevationViewpoint {
        id: 1,
        name: format!("View snapshot · Elevation {}", side.label()),
        spec,
    };
    let projection = vp::derive_elevation_with_zones(project, &viewpoint, show_zones)
        .map_err(SnapshotError::render)?;
    let grid_frame = viewpoint_capture::VerticalGridFrame::new(start, end);
    projection_scene(
        project,
        LayoutViewpointKind::Elevation,
        &projection,
        None,
        scale,
        grid_frame.as_ref(),
    )
}

fn section_scene(
    project: &Project,
    start: Point,
    end: Point,
    look_side: LookSide,
    depth_m: f64,
    z_min_m: f64,
    z_max_m: f64,
    scale: Option<u32>,
    show_zones: bool,
) -> Result<Scene, SnapshotError> {
    if let Some(scale) = scale {
        validate_scale(scale)?;
    }
    let probe_scale = scale.unwrap_or(100);
    let spec = SectionSpec {
        start,
        end,
        look_side,
        depth_m,
        z_min_m,
        z_max_m,
        scale: f64::from(probe_scale),
    };
    let viewpoint = SectionViewpoint {
        id: 1,
        name: "View snapshot · Section".into(),
        spec,
    };
    let projection = vp::derive_section_with_zones(project, &viewpoint, show_zones)
        .map_err(SnapshotError::render)?;
    let grid_frame = viewpoint_capture::VerticalGridFrame::new(start, end);
    projection_scene(
        project,
        LayoutViewpointKind::Section,
        &projection,
        None,
        scale,
        grid_frame.as_ref(),
    )
}

fn projection_scene(
    project: &Project,
    kind: LayoutViewpointKind,
    projection: &crate::viewpoint_projections::DerivedProjection2D,
    crop_m: Option<[f64; 4]>,
    scale: Option<u32>,
    grid_frame: Option<&viewpoint_capture::VerticalGridFrame>,
) -> Result<Scene, SnapshotError> {
    if let Some(scale) = scale {
        validate_scale(scale)?;
        let scene = viewpoint_capture::capture_projection(
            project, kind, projection, crop_m, scale, grid_frame,
        )
        .map_err(SnapshotError::render)?;
        ensure_paper_fit(&scene)?;
        return Ok(scene);
    }
    for scale in COMMON_SCALES.into_iter().chain([MAX_SCALE]) {
        let scene = viewpoint_capture::capture_projection(
            project, kind, projection, crop_m, scale, grid_frame,
        )
        .map_err(SnapshotError::render)?;
        if fits_printable(&scene) {
            return Ok(scene);
        }
    }
    Err(SnapshotError::invalid(
        "View snapshot does not fit the A3 printable area at 1:10000; reduce the crop or view extent",
    ))
}

fn validate_scale(scale: u32) -> Result<(), SnapshotError> {
    if !(1..=MAX_SCALE).contains(&scale) {
        return Err(SnapshotError::invalid(format!(
            "scale denominator must be in 1..={MAX_SCALE}"
        )));
    }
    Ok(())
}

fn validate_crop(crop: [f64; 4]) -> Result<(), SnapshotError> {
    if crop.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        || crop[2] - crop[0] < 1e-6
        || crop[3] - crop[1] < 1e-6
    {
        return Err(SnapshotError::invalid(
            "crop_m must be finite [min_x, min_y, max_x, max_y] with a positive span",
        ));
    }
    Ok(())
}

fn auto_scale(crop_m: [f64; 4]) -> Result<u32, SnapshotError> {
    validate_crop(crop_m)?;
    let required = ((crop_m[2] - crop_m[0]) * 1000. / PRINTABLE_WIDTH_MM)
        .max((crop_m[3] - crop_m[1]) * 1000. / PRINTABLE_HEIGHT_MM);
    if let Some(scale) = COMMON_SCALES
        .into_iter()
        .find(|scale| f64::from(*scale) >= required - 1e-9)
    {
        return Ok(scale);
    }
    if required <= f64::from(MAX_SCALE) {
        return Ok(MAX_SCALE);
    }
    Err(SnapshotError::invalid(
        "View snapshot does not fit the A3 printable area at 1:10000; reduce the crop or view extent",
    ))
}

fn fits_printable(scene: &Scene) -> bool {
    let factor = 1000. / f64::from(scene.scale);
    (scene.crop_m[2] - scene.crop_m[0]) * factor <= PRINTABLE_WIDTH_MM + 1e-6
        && (scene.crop_m[3] - scene.crop_m[1]) * factor <= PRINTABLE_HEIGHT_MM + 1e-6
}

fn ensure_paper_fit(scene: &Scene) -> Result<(), SnapshotError> {
    publication::validate_fits_a3(scene).map_err(|_| {
        SnapshotError::invalid(format!(
            "View snapshot does not fit the A3 landscape printable area at 1:{}; change the scale or crop",
            scene.scale
        ))
    })
}

/// Visible architectural model bounds in project metres, union of the actual
/// derived display bounds. Elements with no derived geometry are ignored.
fn visible_model_bounds(project: &Project) -> Result<([f64; 3], [f64; 3]), SnapshotError> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut read = cache
        .read(project, 0, 0)
        .map_err(|d| SnapshotError::render(format!("Cannot read model geometry: {}", d.message)))?;
    for element in &project.elements {
        if element.worksheet.is_some()
            || !project
                .plan_options
                .element_visible(element, &project.layers)
        {
            continue;
        }
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let Some([a, b]) = handle.source.display_bounds() else {
            continue;
        };
        let a = a.to_array();
        let b = b.to_array();
        for axis in 0..3 {
            lo[axis] = lo[axis].min(a[axis]).min(b[axis]);
            hi[axis] = hi[axis].max(a[axis]).max(b[axis]);
        }
    }
    if !lo.iter().all(|v| v.is_finite()) || !hi.iter().all(|v| v.is_finite()) {
        return Err(SnapshotError::invalid(
            "The project has no visible finite model geometry for a view snapshot",
        ));
    }
    Ok((lo, hi))
}

enum ShadedProjection {
    Ortho {
        center_u: f64,
        center_v: f64,
        f_per_mm: f64,
    },
    Perspective {
        tan_half_fov: f64,
    },
}

struct ShadedCamera {
    origin: V,
    right: V,
    up: V,
    forward: V,
    projection: ShadedProjection,
}

fn perspective_basis(view: &View) -> Result<(V, V, V, V, f64), SnapshotError> {
    let View::Perspective3d {
        eye_m,
        target_m,
        fov_deg,
        up_m,
    } = view
    else {
        return Err(SnapshotError::invalid("expected perspective_3d view"));
    };
    let eye = V::from_array(*eye_m);
    let target = V::from_array(*target_m);
    if !eye.is_finite()
        || !target.is_finite()
        || !fov_deg.is_finite()
        || !(1.0..179.0).contains(fov_deg)
    {
        return Err(SnapshotError::invalid(
            "perspective_3d requires finite eye_m/target_m and fov_deg in 1..179",
        ));
    }
    let forward = (target - eye).try_normalize().ok_or_else(|| {
        SnapshotError::invalid("perspective_3d eye_m and target_m must be distinct")
    })?;
    let up_hint = V::from_array(up_m.unwrap_or([0., 0., 1.]));
    if !up_hint.is_finite() || up_hint.length_squared() < 1e-12 {
        return Err(SnapshotError::invalid(
            "perspective_3d up vector must be finite and non-zero",
        ));
    }
    let right = forward.cross(up_hint).try_normalize().ok_or_else(|| {
        SnapshotError::invalid("perspective_3d up must not be parallel to the view direction")
    })?;
    let up = right
        .cross(forward)
        .try_normalize()
        .ok_or_else(|| SnapshotError::invalid("perspective_3d camera basis is degenerate"))?;
    Ok((eye, right, up, forward, fov_deg.to_radians() * 0.5))
}

fn shaded_camera(
    project: &Project,
    view: &View,
    scene: Option<&Scene>,
    max_width: u32,
) -> Result<ShadedCamera, SnapshotError> {
    match view {
        View::Axon3d {
            origin_m,
            view_direction,
            ..
        } => {
            let (lo, hi) = visible_model_bounds(project)?;
            let origin = origin_m.unwrap_or_else(|| {
                [
                    (lo[0] + hi[0]) * 0.5,
                    (lo[1] + hi[1]) * 0.5,
                    (lo[2] + hi[2]) * 0.5,
                ]
            });
            let direction = view_direction.unwrap_or(AXON_DEFAULT_DIRECTION);
            let span =
                ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]) * 2.).clamp(1., 10_000.);
            let spec = Document3dSpec {
                origin_m: origin,
                view_direction: direction,
                up: [0., 0., 1.],
                vertical_span_m: span,
                crop_m: None,
                scale: 100.,
            };
            let (origin, right, up, forward) = spec.frame().map_err(SnapshotError::render)?;
            let scene = scene.ok_or_else(|| SnapshotError::invalid("shaded axon needs a scene"))?;
            let crop = scene.crop_m;
            Ok(ShadedCamera {
                origin,
                right,
                up,
                forward,
                projection: ShadedProjection::Ortho {
                    center_u: (crop[0] + crop[2]) * 0.5,
                    center_v: (crop[1] + crop[3]) * 0.5,
                    f_per_mm: 1000. / f64::from(scene.scale),
                },
            })
        }
        View::Elevation { side, .. } => {
            let (lo, hi) = visible_model_bounds(project)?;
            let (xmin, ymin, xmax, ymax) = (
                lo[0] - MODEL_BOUNDS_MARGIN_M,
                lo[1] - MODEL_BOUNDS_MARGIN_M,
                hi[0] + MODEL_BOUNDS_MARGIN_M,
                hi[1] + MODEL_BOUNDS_MARGIN_M,
            );
            let (start, end) = match side {
                ElevationSide::South => (Point::new(xmin, ymin), Point::new(xmax, ymin)),
                ElevationSide::North => (Point::new(xmax, ymax), Point::new(xmin, ymax)),
                ElevationSide::East => (Point::new(xmax, ymin), Point::new(xmax, ymax)),
                ElevationSide::West => (Point::new(xmin, ymax), Point::new(xmin, ymin)),
            };
            let len = start.distance(end);
            if !len.is_finite() || len <= 1e-9 {
                return Err(SnapshotError::invalid(
                    "Elevation camera has no finite baseline",
                ));
            }
            let ux = V::new((end.x - start.x) / len, (end.y - start.y) / len, 0.);
            let look = V::new(-ux.y, ux.x, 0.);
            let scene =
                scene.ok_or_else(|| SnapshotError::invalid("shaded elevation needs a scene"))?;
            let crop = scene.crop_m;
            Ok(ShadedCamera {
                origin: V::new(start.x, start.y, 0.),
                right: ux,
                up: V::Z,
                forward: look,
                projection: ShadedProjection::Ortho {
                    center_u: (crop[0] + crop[2]) * 0.5,
                    center_v: (crop[1] + crop[3]) * 0.5,
                    f_per_mm: 1000. / f64::from(scene.scale),
                },
            })
        }
        View::Perspective3d { .. } => {
            let (origin, right, up, forward, half_fov) = perspective_basis(view)?;
            let _ = max_width;
            Ok(ShadedCamera {
                origin,
                right,
                up,
                forward,
                projection: ShadedProjection::Perspective {
                    tan_half_fov: half_fov.tan().max(1e-6),
                },
            })
        }
        _ => Err(SnapshotError::invalid(
            "render_style shaded supports axon_3d and elevation only",
        )),
    }
}

#[derive(Clone, Copy)]
struct ShadedTri {
    p: [(f64, f64, f64); 3],
    world: [V; 3],
    color: [f32; 3],
    shadow: [f32; 3],
    alpha: f32,
    /// Source element id used by the Control Pack id mask; 0 for the historic
    /// shaded snapshot path that never reads the id buffer.
    id: u64,
}

impl ShadedCamera {
    /// Forward projection used by both the historic shaded snapshot and the
    /// multi-channel Control Pack raster. Ortho maps through the A3 paper
    /// formula; perspective divides by the view depth. Returns `(x, y, w)`
    /// where `w` is the depth compared against the z-buffer.
    fn projector(&self, width: usize, height: usize) -> impl Fn(V) -> (f64, f64, f64) + '_ {
        let paper = width as f64 / 420.;
        move |p: V| {
            let d = p - self.origin;
            let u = d.dot(self.right);
            let v = d.dot(self.up);
            let w = d.dot(self.forward);
            match &self.projection {
                ShadedProjection::Ortho {
                    center_u,
                    center_v,
                    f_per_mm,
                } => (
                    (210. + (u - center_u) * f_per_mm) * paper,
                    (148.5 - (v - center_v) * f_per_mm) * paper,
                    w,
                ),
                ShadedProjection::Perspective { tan_half_fov } => {
                    let focal = 0.5 * height as f64 / tan_half_fov;
                    (
                        width as f64 * 0.5 + u / w * focal,
                        height as f64 * 0.5 - v / w * focal,
                        w,
                    )
                }
            }
        }
    }

    fn is_perspective(&self) -> bool {
        matches!(self.projection, ShadedProjection::Perspective { .. })
    }
}

struct ShadowMap {
    resolution: usize,
    depth: Vec<f32>,
    right: V,
    up: V,
    min_r: f64,
    min_u: f64,
    scale_r: f64,
    scale_u: f64,
    bias: f64,
}

impl ShadowMap {
    fn is_shadowed(&self, point: V, sun: V) -> bool {
        let r = point.dot(self.right);
        let u = point.dot(self.up);
        let x = ((r - self.min_r) * self.scale_r).round() as i64;
        let y = ((u - self.min_u) * self.scale_u).round() as i64;
        if x < 0 || y < 0 || x >= self.resolution as i64 || y >= self.resolution as i64 {
            return false;
        }
        let stored = self.depth[y as usize * self.resolution + x as usize];
        stored.is_finite() && f64::from(stored) > point.dot(sun) + self.bias
    }
}

fn build_shadow_map(triangles: &[ShadedTri], sun: V) -> Option<ShadowMap> {
    if triangles.is_empty() {
        return None;
    }
    let up_hint = if sun.z.abs() > 0.95 { V::Y } else { V::Z };
    let right = sun.cross(up_hint).try_normalize()?;
    let up = right.cross(sun).try_normalize()?;
    let mut rmin = f64::INFINITY;
    let mut rmax = f64::NEG_INFINITY;
    let mut umin = f64::INFINITY;
    let mut umax = f64::NEG_INFINITY;
    let mut dmin = f64::INFINITY;
    let mut dmax = f64::NEG_INFINITY;
    for triangle in triangles {
        if triangle.alpha < 0.5 {
            continue;
        }
        for point in triangle.world {
            let r = point.dot(right);
            let u = point.dot(up);
            let d = point.dot(sun);
            rmin = rmin.min(r);
            rmax = rmax.max(r);
            umin = umin.min(u);
            umax = umax.max(u);
            dmin = dmin.min(d);
            dmax = dmax.max(d);
        }
    }
    if !rmin.is_finite() || !rmax.is_finite() || !umin.is_finite() || !umax.is_finite() {
        return None;
    }
    let pad_r = (rmax - rmin) * 0.02 + 0.01;
    let pad_u = (umax - umin) * 0.02 + 0.01;
    let rmin = rmin - pad_r;
    let umin = umin - pad_u;
    let rmax = rmax + pad_r;
    let umax = umax + pad_u;
    let resolution = 1024usize;
    let scale_r = (resolution as f64 - 1.) / (rmax - rmin).max(1e-9);
    let scale_u = (resolution as f64 - 1.) / (umax - umin).max(1e-9);
    let mut depth = vec![f32::NEG_INFINITY; resolution * resolution];
    for triangle in triangles {
        if triangle.alpha < 0.5 {
            continue;
        }
        let q: [(f64, f64, f64); 3] = std::array::from_fn(|i| {
            let p = triangle.world[i];
            (
                (p.dot(right) - rmin) * scale_r,
                (p.dot(up) - umin) * scale_u,
                p.dot(sun),
            )
        });
        let [a, b, c] = q;
        let denom = (b.1 - c.1) * (a.0 - c.0) + (c.0 - b.0) * (a.1 - c.1);
        if !denom.is_finite() || denom.abs() < 1e-12 {
            continue;
        }
        let xmin = a.0.min(b.0).min(c.0).floor().max(0.) as usize;
        let xmax = a.0.max(b.0).max(c.0).ceil().min((resolution - 1) as f64) as usize;
        let ymin = a.1.min(b.1).min(c.1).floor().max(0.) as usize;
        let ymax = a.1.max(b.1).max(c.1).ceil().min((resolution - 1) as f64) as usize;
        if xmin > xmax || ymin > ymax {
            continue;
        }
        for y in ymin..=ymax {
            for x in xmin..=xmax {
                let px = x as f64 + 0.5;
                let py = y as f64 + 0.5;
                let l0 = ((b.1 - c.1) * (px - c.0) + (c.0 - b.0) * (py - c.1)) / denom;
                let l1 = ((c.1 - a.1) * (px - c.0) + (a.0 - c.0) * (py - c.1)) / denom;
                let l2 = 1. - l0 - l1;
                if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
                    continue;
                }
                let d = l0 * a.2 + l1 * b.2 + l2 * c.2;
                let index = y * resolution + x;
                if d as f32 > depth[index] {
                    depth[index] = d as f32;
                }
            }
        }
    }
    let bias = ((dmax - dmin).max(1e-6) * 0.008).max(0.002);
    Some(ShadowMap {
        resolution,
        depth,
        right,
        up,
        min_r: rmin,
        min_u: umin,
        scale_r,
        scale_u,
        bias,
    })
}

/// Gather the coloured, camera-projected triangles and world-space source
/// edges for a shaded render. Extracted from `shaded_preview` so the Control
/// Pack reuses the exact same geometry selection, material resolution and
/// shading maths without re-deriving any camera.
fn gather_shaded_triangles(
    project: &Project,
    camera: &ShadedCamera,
    width: usize,
    height: usize,
    light: V,
    show_zones: bool,
) -> Result<(Vec<ShadedTri>, Vec<(f64, ShadedTri)>, Vec<([V; 2], u64)>), String> {
    let to_pixel = camera.projector(width, height);
    let perspective = camera.is_perspective();
    let mut opaque: Vec<ShadedTri> = Vec::new();
    let mut transparent: Vec<(f64, ShadedTri)> = Vec::new();
    let mut edges: Vec<([V; 2], u64)> = Vec::new();
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut read = cache
        .read(project, 0, 0)
        .map_err(|_| "Cannot read model geometry for shaded snapshot".to_string())?;
    for element in &project.elements {
        if element.worksheet.is_some()
            || !project
                .plan_options
                .element_visible(element, &project.layers)
        {
            continue;
        }
        if !show_zones && matches!(element.shape, crate::model::Shape::Zone { .. }) {
            continue;
        }
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let mut colored: Vec<([V; 3], [f32; 3], f32)> = Vec::new();
        match handle.source.as_ref() {
            crate::derivation_cache::GeometrySource::CurtainWall(g) => {
                let crate::model::Shape::CurtainWall { spec } = &element.shape else {
                    continue;
                };
                for component in &g.geometry.components {
                    let material = match component.material_role {
                        crate::curtain_wall::MaterialRole::Frame => {
                            spec.frame_surface.unwrap_or(element.material)
                        }
                        crate::curtain_wall::MaterialRole::Glass => {
                            spec.panel_surface.unwrap_or(element.material)
                        }
                    };
                    let base = project.surfaces.color(material);
                    let alpha = (100. - f32::from(project.surfaces.transparency(material)))
                        .clamp(0., 100.)
                        / 100.;
                    for triangle in &component.mesh.triangles {
                        colored.push((*triangle, base, alpha));
                    }
                }
            }
            crate::derivation_cache::GeometrySource::GsmObject(g) => {
                let fallback = project.surfaces.color(element.material);
                let fallback_alpha = (100.
                    - f32::from(project.surfaces.transparency(element.material)))
                .clamp(0., 100.)
                    / 100.;
                let aligned = g.triangle_materials.len() == g.mesh.triangles.len();
                for (index, triangle) in g.mesh.triangles.iter().enumerate() {
                    let material = if aligned {
                        g.triangle_materials[index].unwrap_or(element.material)
                    } else {
                        element.material
                    };
                    if let Some(custom) = g
                        .custom_materials
                        .iter()
                        .find(|custom| custom.surface == material)
                    {
                        let base = [
                            custom.color[0].clamp(0., 1.) as f32,
                            custom.color[1].clamp(0., 1.) as f32,
                            custom.color[2].clamp(0., 1.) as f32,
                        ];
                        let alpha = (1. - custom.transparency.clamp(0., 1.) as f32).clamp(0., 1.);
                        colored.push((*triangle, base, alpha));
                    } else if material == element.material {
                        colored.push((*triangle, fallback, fallback_alpha));
                    } else {
                        let base = project.surfaces.color(material);
                        let alpha = (100. - f32::from(project.surfaces.transparency(material)))
                            .clamp(0., 100.)
                            / 100.;
                        colored.push((*triangle, base, alpha));
                    }
                }
            }
            _ => {
                let base = project.surfaces.color(element.material);
                let alpha = (100. - f32::from(project.surfaces.transparency(element.material)))
                    .clamp(0., 100.)
                    / 100.;
                if let Some(mesh) =
                    crate::viewpoint_projections::source_surface_mesh(handle.source.as_ref())
                {
                    for triangle in &mesh.triangles {
                        colored.push((*triangle, base, alpha));
                    }
                }
            }
        }
        if let Some(mesh) =
            crate::viewpoint_projections::source_surface_mesh(handle.source.as_ref())
        {
            for &[a, b] in &mesh.edges {
                edges.push(([a, b], element.id));
            }
        }
        for (triangle, base, alpha) in colored {
            if alpha <= 0.001 {
                continue;
            }
            let normal = (triangle[1] - triangle[0])
                .cross(triangle[2] - triangle[0])
                .normalize_or_zero();
            if normal == V::ZERO {
                continue;
            }
            let pa = to_pixel(triangle[0]);
            let pb = to_pixel(triangle[1]);
            let pc = to_pixel(triangle[2]);
            if perspective && (pa.2 <= 0.05 || pb.2 <= 0.05 || pc.2 <= 0.05) {
                continue;
            }
            let diffuse = normal.dot(light).abs().clamp(0., 1.) as f32;
            let lit_shade = 0.52 + 0.48 * diffuse;
            let shadow_shade = 0.30 + 0.12 * diffuse;
            let shaded = |shade: f32| {
                [
                    (base[0] * shade).clamp(0., 1.),
                    (base[1] * shade).clamp(0., 1.),
                    (base[2] * shade).clamp(0., 1.),
                ]
            };
            let tri = ShadedTri {
                p: [pa, pb, pc],
                world: triangle,
                color: shaded(lit_shade),
                shadow: shaded(shadow_shade),
                alpha,
                id: element.id,
            };
            if alpha >= 0.999 {
                opaque.push(tri);
            } else {
                let avg = (pa.2 + pb.2 + pc.2) / 3.;
                transparent.push((avg, tri));
            }
        }
    }
    Ok((opaque, transparent, edges))
}

/// Single z-buffered colour pass shared by the historic shaded snapshot and the
/// Control Pack. Writes the colour image, the depth buffer and (when a triangle
/// carries a non-zero id) the element id buffer in lockstep: the id is written
/// only on the exact fragment that wins the depth test, so the depth and id
/// masks can never drift by a pixel.
fn rasterize_triangles(
    opaque: &[ShadedTri],
    transparent: &mut Vec<(f64, ShadedTri)>,
    width: usize,
    height: usize,
    perspective: bool,
    shadow_map: Option<&ShadowMap>,
    light: V,
) -> (Vec<[f32; 3]>, Vec<f64>, Vec<u32>) {
    let mut pixels = vec![[1.0_f32; 3]; width * height];
    let mut z = vec![f64::INFINITY; width * height];
    let mut id_buf = vec![0u32; width * height];
    let draw = |tri: &ShadedTri,
                pixels: &mut Vec<[f32; 3]>,
                z: &mut Vec<f64>,
                id_buf: &mut Vec<u32>,
                write_z: bool| {
        let [a, b, c] = tri.p;
        let denom = (b.1 - c.1) * (a.0 - c.0) + (c.0 - b.0) * (a.1 - c.1);
        if !denom.is_finite() || denom.abs() < 1e-9 {
            return;
        }
        let xmin = a.0.min(b.0).min(c.0).floor().max(0.) as usize;
        let xmax = a.0.max(b.0).max(c.0).ceil().min((width - 1) as f64) as usize;
        let ymin = a.1.min(b.1).min(c.1).floor().max(0.) as usize;
        let ymax = a.1.max(b.1).max(c.1).ceil().min((height - 1) as f64) as usize;
        if xmin > xmax || ymin > ymax {
            return;
        }
        for y in ymin..=ymax {
            let py = y as f64 + 0.5;
            for x in xmin..=xmax {
                let px = x as f64 + 0.5;
                let l0 = ((b.1 - c.1) * (px - c.0) + (c.0 - b.0) * (py - c.1)) / denom;
                let l1 = ((c.1 - a.1) * (px - c.0) + (a.0 - c.0) * (py - c.1)) / denom;
                let l2 = 1. - l0 - l1;
                if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
                    continue;
                }
                // Perspective-correct interpolation. The screen-space barycentric
                // weights l0..l2 are affine in pixel space, which is only correct
                // for orthographic projection. Under a perspective camera they
                // must be divided by the vertex view depth before interpolating,
                // otherwise long wall triangles get a non-monotonic depth/world
                // (columns behind a wall bleed through it and shadow the wrong
                // fragments). Vertex depths a.2/b.2/c.2 > 0.05 are guaranteed
                // above, so every divisor is safely positive.
                let (w, world) = if perspective {
                    let inv_w = l0 / a.2 + l1 / b.2 + l2 / c.2;
                    if !inv_w.is_finite() || inv_w <= 1e-12 {
                        continue;
                    }
                    let w = 1.0 / inv_w;
                    let p0 = (l0 / a.2) * w;
                    let p1 = (l1 / b.2) * w;
                    let p2 = (l2 / c.2) * w;
                    let world = tri.world[0] * p0 + tri.world[1] * p1 + tri.world[2] * p2;
                    (w, world)
                } else {
                    let w = l0 * a.2 + l1 * b.2 + l2 * c.2;
                    let world = tri.world[0] * l0 + tri.world[1] * l1 + tri.world[2] * l2;
                    (w, world)
                };
                let index = y * width + x;
                if write_z {
                    if w >= z[index] {
                        continue;
                    }
                    z[index] = w;
                    id_buf[index] = tri.id as u32;
                    pixels[index] = if shadow_map
                        .as_ref()
                        .is_some_and(|map| map.is_shadowed(world, light))
                    {
                        tri.shadow
                    } else {
                        tri.color
                    };
                } else {
                    if w >= z[index] {
                        continue;
                    }
                    let color = if shadow_map
                        .as_ref()
                        .is_some_and(|map| map.is_shadowed(world, light))
                    {
                        tri.shadow
                    } else {
                        tri.color
                    };
                    let dst = &mut pixels[index];
                    let a = tri.alpha;
                    for channel in 0..3 {
                        dst[channel] = dst[channel] * (1. - a) + color[channel] * a;
                    }
                }
            }
        }
    };
    for tri in opaque {
        draw(tri, &mut pixels, &mut z, &mut id_buf, true);
    }
    transparent.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, tri) in transparent.iter() {
        draw(tri, &mut pixels, &mut z, &mut id_buf, false);
    }
    (pixels, z, id_buf)
}

fn shaded_preview(
    project: &Project,
    view: &View,
    page: Option<&output::Page>,
    max_width: u32,
    sun_direction: V,
    shadows: bool,
    show_zones: bool,
) -> Result<output::Preview, String> {
    let camera = shaded_camera(project, view, page.map(|p| &p.scene), max_width)
        .map_err(|error| error.message)?;
    let width = max_width as usize;
    let height = (f64::from(max_width) * 297. / 420.).ceil() as usize;
    let light = sun_direction
        .try_normalize()
        .unwrap_or(V::new(0.36, -0.48, 0.80).normalize());
    let (opaque, mut transparent, _edges) =
        gather_shaded_triangles(project, &camera, width, height, light, show_zones)?;
    let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
    let (pixels, _z, _id) = rasterize_triangles(
        &opaque,
        &mut transparent,
        width,
        height,
        camera.is_perspective(),
        shadow_map.as_ref(),
        light,
    );
    if let Some(page) = page {
        let line = output::preview(page, max_width)?;
        if line.width as usize != width || line.height as usize != height {
            return Err("Shaded and line preview sizes differ".into());
        }
        let mut rgba = Vec::with_capacity(width * height * 4);
        for i in 0..width * height {
            for channel in 0..3 {
                let ink = line.rgba[i * 4 + channel] as f32 / 255.;
                rgba.push((pixels[i][channel] * ink * 255.).round().clamp(0., 255.) as u8);
            }
            rgba.push(255);
        }
        Ok(output::Preview {
            width: max_width,
            height: height as u32,
            rgba,
        })
    } else {
        let mut rgba = Vec::with_capacity(width * height * 4);
        for pixel in &pixels {
            rgba.push((pixel[0] * 255.).round().clamp(0., 255.) as u8);
            rgba.push((pixel[1] * 255.).round().clamp(0., 255.) as u8);
            rgba.push((pixel[2] * 255.).round().clamp(0., 255.) as u8);
            rgba.push(255);
        }
        Ok(output::Preview {
            width: max_width,
            height: height as u32,
            rgba,
        })
    }
}

fn default_elevation_sun(side: ElevationSide) -> V {
    match side {
        ElevationSide::South => V::new(0.36, -0.48, 0.80).normalize(),
        ElevationSide::North => V::new(-0.36, 0.48, 0.80).normalize(),
        ElevationSide::East => V::new(0.48, -0.36, 0.80).normalize(),
        ElevationSide::West => V::new(-0.48, -0.36, 0.80).normalize(),
    }
}

fn sun_for_view(view: &View, explicit_sun: Option<[f64; 3]>) -> Result<V, SnapshotError> {
    if explicit_sun.is_some() {
        return sun_from_request(explicit_sun);
    }
    match view {
        View::Elevation { side, .. } => Ok(default_elevation_sun(*side)),
        _ => sun_from_request(None),
    }
}

fn sun_from_request(sun: Option<[f64; 3]>) -> Result<V, SnapshotError> {
    let Some(sun) = sun else {
        return Ok(V::new(0.36, -0.48, 0.80).normalize());
    };
    let v = V::from_array(sun);
    if !v.is_finite() || v.length_squared() < 1e-12 {
        return Err(SnapshotError::invalid(
            "sun_direction must be a finite non-zero vector pointing toward the sun",
        ));
    }
    Ok(v.normalize())
}

fn validate_zoom_crop(crop: [f64; 4]) -> Result<(), SnapshotError> {
    if crop.iter().any(|v| !v.is_finite())
        || crop[0] < 0.
        || crop[1] < 0.
        || crop[2] > 1.
        || crop[3] > 1.
        || crop[2] - crop[0] < 1e-4
        || crop[3] - crop[1] < 1e-4
    {
        return Err(SnapshotError::invalid(
            "crop must be finite normalised [x0,y0,x1,y1] with 0 <= x0 < x1 <= 1 and 0 <= y0 < y1 <= 1",
        ));
    }
    Ok(())
}

fn sample_bilinear(rgba: &[u8], w: usize, h: usize, x: f64, y: f64) -> [u8; 4] {
    let x = x.clamp(0., (w.saturating_sub(1)) as f64);
    let y = y.clamp(0., (h.saturating_sub(1)) as f64);
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(w.saturating_sub(1));
    let y1 = (y0 + 1).min(h.saturating_sub(1));
    let fx = x - x.floor();
    let fy = y - y.floor();
    let mut out = [0u8; 4];
    for c in 0..4 {
        let p00 = rgba[(y0 * w + x0) * 4 + c] as f64;
        let p10 = rgba[(y0 * w + x1) * 4 + c] as f64;
        let p01 = rgba[(y1 * w + x0) * 4 + c] as f64;
        let p11 = rgba[(y1 * w + x1) * 4 + c] as f64;
        let top = p00 * (1. - fx) + p10 * fx;
        let bottom = p01 * (1. - fx) + p11 * fx;
        out[c] = (top * (1. - fy) + bottom * fy).round().clamp(0., 255.) as u8;
    }
    out
}

fn resize_rgba(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
    let mut out = vec![255u8; dw * dh * 4];
    for y in 0..dh {
        for x in 0..dw {
            let sx = (x as f64 + 0.5) * sw as f64 / dw as f64 - 0.5;
            let sy = (y as f64 + 0.5) * sh as f64 / dh as f64 - 0.5;
            let pixel = sample_bilinear(src, sw, sh, sx, sy);
            out[(y * dw + x) * 4..(y * dw + x) * 4 + 4].copy_from_slice(&pixel);
        }
    }
    out
}

fn crop_zoom(preview: &output::Preview, crop: [f64; 4]) -> Result<output::Preview, SnapshotError> {
    validate_zoom_crop(crop)?;
    let w = preview.width as usize;
    let h = preview.height as usize;
    let mut rgba = vec![255u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let sx = (crop[0] + (x as f64 + 0.5) / w as f64 * (crop[2] - crop[0])) * w as f64 - 0.5;
            let sy = (crop[1] + (y as f64 + 0.5) / h as f64 * (crop[3] - crop[1])) * h as f64 - 0.5;
            let pixel = sample_bilinear(&preview.rgba, w, h, sx, sy);
            rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&pixel);
        }
    }
    Ok(output::Preview {
        width: preview.width,
        height: preview.height,
        rgba,
    })
}

fn draw_line_rgba(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    a: (f64, f64),
    b: (f64, f64),
    color: [u8; 3],
) {
    let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.) as i64;
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = (a.0 + (b.0 - a.0) * t).round() as i64;
        let y = (a.1 + (b.1 - a.1) * t).round() as i64;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && px < w as i64 && py < h as i64 {
                    let i = (py as usize * w + px as usize) * 4;
                    rgba[i] = color[0];
                    rgba[i + 1] = color[1];
                    rgba[i + 2] = color[2];
                    rgba[i + 3] = 255;
                }
            }
        }
    }
}

/// Depth-tested line overlay for shaded cutaway imaging. Walks the projected
/// segment, linearly interpolates the orthogonal depth `w = w0 + (w1-w0)*t`,
/// and only writes a pixel when `w <= z[index] + eps`, so edges that lie on or
/// in front of the nearest filled surface survive while back-facing wall lines
/// and edges hidden behind slabs are discarded.
fn draw_line_depth_tested(
    rgba: &mut [u8],
    w: usize,
    h: usize,
    a: (f64, f64),
    b: (f64, f64),
    w0: f64,
    w1: f64,
    z: &[f64],
    color: [u8; 3],
    eps: f64,
) {
    let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.) as i64;
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = (a.0 + (b.0 - a.0) * t).round() as i64;
        let y = (a.1 + (b.1 - a.1) * t).round() as i64;
        let depth = w0 + (w1 - w0) * t;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (px, py) = (x + dx, y + dy);
                if px < 0 || py < 0 || px >= w as i64 || py >= h as i64 {
                    continue;
                }
                let index = py as usize * w + px as usize;
                if depth <= z[index] + eps {
                    let i = index * 4;
                    rgba[i] = color[0];
                    rgba[i + 1] = color[1];
                    rgba[i + 2] = color[2];
                    rgba[i + 3] = 255;
                }
            }
        }
    }
}

/// Perspective wireframe used by `render_style=line` for perspective_3d.
/// Perspective hidden-line removal is intentionally not claimed: all visible
/// source edges are projected with the same camera; shaded mode is z-buffered.
fn perspective_line_preview(
    project: &Project,
    view: &View,
    max_width: u32,
    show_zones: bool,
) -> Result<output::Preview, SnapshotError> {
    let (origin, right, up, forward, half_fov) = perspective_basis(view)?;
    let tan_half = half_fov.tan().max(1e-6);
    let width = max_width as usize;
    let height = (f64::from(max_width) * 297. / 420.).ceil() as usize;
    let mut rgba = vec![255u8; width * height * 4];
    let focal = 0.5 * height as f64 / tan_half;
    let project_point = |p: V| -> Option<(f64, f64)> {
        let d = p - origin;
        let w = d.dot(forward);
        if w <= 0.05 {
            return None;
        }
        Some((
            width as f64 * 0.5 + d.dot(right) / w * focal,
            height as f64 * 0.5 - d.dot(up) / w * focal,
        ))
    };
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let Ok(mut read) = cache.read(project, 0, 0) else {
        return Err(SnapshotError::render(
            "Cannot read model geometry for perspective snapshot",
        ));
    };
    for element in &project.elements {
        if element.worksheet.is_some()
            || !project
                .plan_options
                .element_visible(element, &project.layers)
        {
            continue;
        }
        if !show_zones && matches!(element.shape, crate::model::Shape::Zone { .. }) {
            continue;
        }
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let Some(mesh) = crate::viewpoint_projections::source_surface_mesh(handle.source.as_ref())
        else {
            continue;
        };
        for &[a, b] in &mesh.edges {
            if let (Some(pa), Some(pb)) = (project_point(a), project_point(b)) {
                draw_line_rgba(&mut rgba, width, height, pa, pb, [32, 42, 52]);
            }
        }
    }
    Ok(output::Preview {
        width: max_width,
        height: height as u32,
        rgba,
    })
}

fn view_page_name(view: &View) -> String {
    match view {
        View::Plan { story, .. } => format!("View snapshot · Plan · story {story}"),
        View::Axon3d { .. } => "View snapshot · Axon 3D".into(),
        View::Elevation { side, .. } => {
            format!("View snapshot · Elevation {}", side.label())
        }
        View::Section { .. } => "View snapshot · Section".into(),
        View::Perspective3d { .. } => "View snapshot · Perspective 3D".into(),
        View::Sheet { .. } => "View snapshot · Sheet".into(),
        View::CutawayAxon { story, .. } => {
            format!("View snapshot · Cutaway Axon · story {story}")
        }
        View::ArchReview { story, .. } => {
            format!("View snapshot · Arch Review · story {story}")
        }
    }
}

struct RenderedView {
    preview: output::Preview,
    scale: Option<u32>,
    plan_crop_m: Option<[f64; 4]>,
    warnings: Vec<String>,
}

fn render_single_view(
    project: &Project,
    view: &View,
    render_style: RenderStyle,
    max_width: u32,
    sun: V,
    shadows: bool,
    show_zones: bool,
) -> Result<RenderedView, SnapshotError> {
    match view {
        View::Sheet { .. } => Err(SnapshotError::invalid(
            "sheet views cannot be nested inside another sheet",
        )),
        View::Perspective3d { .. } => {
            let preview = match render_style {
                RenderStyle::Line => {
                    perspective_line_preview(project, view, max_width, show_zones)?
                }
                RenderStyle::Shaded => {
                    shaded_preview(project, view, None, max_width, sun, shadows, show_zones)
                        .map_err(SnapshotError::render)?
                }
            };
            Ok(RenderedView {
                preview,
                scale: None,
                plan_crop_m: None,
                warnings: Vec::new(),
            })
        }
        View::CutawayAxon {
            story,
            cut_offset_m,
            floor_offset_m,
            view_direction,
            crop_m,
            scale,
        } => {
            if let Some(crop) = crop_m {
                validate_crop(*crop)?;
            }
            if let Some(scale) = scale {
                validate_scale(*scale)?;
            }
            let preview = cutaway_axon_preview(
                project,
                *story,
                *cut_offset_m,
                *floor_offset_m,
                *view_direction,
                render_style,
                max_width,
                sun,
                shadows,
                show_zones,
            )?;
            Ok(RenderedView {
                preview,
                scale: *scale,
                plan_crop_m: None,
                warnings: Vec::new(),
            })
        }
        View::ArchReview {
            story,
            cut_offset_m,
        } => {
            let preview = arch_review_preview(
                project,
                *story,
                *cut_offset_m,
                max_width,
                sun,
                shadows,
                show_zones,
            )?;
            Ok(RenderedView {
                preview,
                scale: None,
                plan_crop_m: None,
                warnings: Vec::new(),
            })
        }
        _ => {
            if render_style == RenderStyle::Shaded
                && !matches!(view, View::Axon3d { .. } | View::Elevation { .. })
            {
                return Err(SnapshotError::invalid(
                    "render_style shaded supports axon_3d and elevation only; use line for plan/section",
                ));
            }
            let scene = view_scene(project, view, show_zones)?;
            let warnings = scene.warnings.clone();
            let scale = scene.scale;
            let plan_crop_m = matches!(view, View::Plan { .. }).then_some(scene.crop_m);
            let page = output::Page {
                layout_id: 0,
                view_id: 0,
                name: view_page_name(view),
                scene,
            };
            let preview = match render_style {
                RenderStyle::Line => {
                    output::preview(&page, max_width).map_err(SnapshotError::render)?
                }
                RenderStyle::Shaded => shaded_preview(
                    project,
                    view,
                    Some(&page),
                    max_width,
                    sun,
                    shadows,
                    show_zones,
                )
                .map_err(SnapshotError::render)?,
            };
            Ok(RenderedView {
                preview,
                scale: Some(scale),
                plan_crop_m,
                warnings,
            })
        }
    }
}

fn overlay_labels(
    rgba: &mut [u8],
    width: usize,
    height: usize,
    labels: &[(String, f64, f64)],
) -> Result<(), SnapshotError> {
    let mut svg = String::from(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"420\" height=\"297\" viewBox=\"0 0 420 297\">",
    );
    for (text, x, y) in labels {
        let escaped = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        svg.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"110\" height=\"9\" rx=\"1.2\" fill=\"#ffffff\" fill-opacity=\"0.80\"/><text x=\"{}\" y=\"{}\" font-family=\"Noto Sans SC\" font-size=\"4.2\" fill=\"#17232a\">{}</text>",
            x - 1.5,
            y - 6.,
            x,
            y,
            escaped
        ));
    }
    svg.push_str("</svg>");
    let mut options = svg2pdf::usvg::Options {
        font_family: "Noto Sans SC".into(),
        ..Default::default()
    };
    options
        .fontdb_mut()
        .load_font_data(crate::bundled_font::BUNDLED_CJK_FONT.to_vec());
    let tree = svg2pdf::usvg::Tree::from_str(&svg, &options)
        .map_err(|error| SnapshotError::render(error.to_string()))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width as u32, height as u32)
        .ok_or_else(|| SnapshotError::render("Cannot allocate the sheet label layer"))?;
    let sx = width as f32 / tree.size().width();
    let sy = height as f32 / tree.size().height();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    let layer = pixmap.data();
    for i in 0..width * height {
        let alpha = layer[i * 4 + 3] as f32 / 255.;
        if alpha <= 0. {
            continue;
        }
        for c in 0..3 {
            let src = layer[i * 4 + c] as f32;
            let dst = rgba[i * 4 + c] as f32;
            rgba[i * 4 + c] = (src + dst * (1. - alpha)).round().clamp(0., 255.) as u8;
        }
        rgba[i * 4 + 3] = 255;
    }
    Ok(())
}

fn render_sheet(
    project: &Project,
    cells: &[SheetCell],
    request_style: RenderStyle,
    max_width: u32,
    explicit_sun: Option<[f64; 3]>,
    shadows: bool,
    show_zones: bool,
) -> Result<output::Preview, SnapshotError> {
    if cells.len() != 4 {
        return Err(SnapshotError::invalid(
            "sheet requires exactly four cells (2x2), ordered left-to-right then top-to-bottom",
        ));
    }
    if cells
        .iter()
        .any(|cell| matches!(cell.view, View::Sheet { .. } | View::ArchReview { .. }))
    {
        return Err(SnapshotError::invalid(
            "sheet cells may not nest another sheet or arch_review",
        ));
    }
    let width = max_width as usize;
    let height = (f64::from(max_width) * 297. / 420.).ceil() as usize;
    let cw = width / 2;
    let ch = height / 2;
    let mut rgba = vec![255u8; width * height * 4];
    let mut labels = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        let style = match cell.render_style {
            Some(style) => style,
            None => match cell.view {
                View::Plan { .. } | View::Section { .. } => RenderStyle::Line,
                _ => request_style,
            },
        };
        let cell_sun = sun_for_view(&cell.view, explicit_sun)?;
        let rendered = render_single_view(
            project, &cell.view, style, cw as u32, cell_sun, shadows, show_zones,
        )?;
        let cell_w = if index % 2 == 0 { cw } else { width - cw };
        let cell_h = if index < 2 { ch } else { height - ch };
        let resized = resize_rgba(
            &rendered.preview.rgba,
            rendered.preview.width as usize,
            rendered.preview.height as usize,
            cell_w,
            cell_h,
        );
        let ox = (index % 2) * cw;
        let oy = (index / 2) * ch;
        for y in 0..cell_h {
            let src = y * cell_w * 4;
            let dst = ((oy + y) * width + ox) * 4;
            rgba[dst..dst + cell_w * 4].copy_from_slice(&resized[src..src + cell_w * 4]);
        }
        let label = cell
            .label
            .clone()
            .unwrap_or_else(|| format!("{} · {}", ["A", "B", "C", "D"][index], cell.view.kind()));
        labels.push((
            label,
            if index % 2 == 0 { 5. } else { 215. },
            if index < 2 { 9. } else { 157. },
        ));
    }
    // Thin separators and a neat outer frame over the 2x2 mosaic.
    let dark = [60u8, 68, 74];
    for y in 0..height {
        for x in [cw.saturating_sub(0), (cw + 1).min(width - 1)] {
            let i = (y * width + x) * 4;
            rgba[i..i + 3].copy_from_slice(&dark);
        }
    }
    for y in [ch.saturating_sub(0), (ch + 1).min(height - 1)] {
        for x in 0..width {
            let i = (y * width + x) * 4;
            rgba[i..i + 3].copy_from_slice(&dark);
        }
    }
    overlay_labels(&mut rgba, width, height, &labels)?;
    Ok(output::Preview {
        width: max_width,
        height: height as u32,
        rgba,
    })
}

/// One-shot horizontal cutaway axonometric. Clips every visible architectural
/// solid (Zone volumes excluded unless `show_zones`) to the closed band
/// `[story_elev + floor_offset, story_elev + cut_offset]`, caps the real slice
/// networks, then draws a z-buffered, sun-lit + shadowed orthographic axon with
/// the clipped authored/cap edges overlaid. `line` style draws the same clipped
/// edge net without fill. The camera reuses the axon_3d framing convention.
#[allow(clippy::too_many_arguments)]
/// Clip every visible architectural solid to the two cutaway planes and return
/// the capped triangles and boundary edges together with their owning element
/// id. Shared by the historic shaded cutaway snapshot and the Control Pack so
/// both consume byte-identical slice geometry.
fn cutaway_band_slices(
    project: &Project,
    planes: &[crate::cutaway::CuttingPlane; 2],
    show_zones: bool,
) -> Result<(Vec<(u64, [V; 3], [f32; 3], f32)>, Vec<([V; 2], u64)>), SnapshotError> {
    let mut tris: Vec<(u64, [V; 3], [f32; 3], f32)> = Vec::new();
    let mut edges: Vec<([V; 2], u64)> = Vec::new();
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut read = cache
        .read(project, 0, 0)
        .map_err(|_| SnapshotError::render("Cannot read model geometry for cutaway snapshot"))?;
    for element in &project.elements {
        if element.worksheet.is_some()
            || !project
                .plan_options
                .element_visible(element, &project.layers)
        {
            continue;
        }
        if !show_zones && matches!(element.shape, crate::model::Shape::Zone { .. }) {
            continue;
        }
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let Some(mesh) = crate::viewpoint_projections::source_surface_mesh(handle.source.as_ref())
        else {
            continue;
        };
        let Ok(clipped) = crate::cutaway_geometry::clip_mesh(&mesh, planes, true) else {
            continue;
        };
        let base = project.surfaces.color(element.material);
        let alpha = (100. - f32::from(project.surfaces.transparency(element.material)))
            .clamp(0., 100.)
            / 100.;
        if alpha <= 0.001 {
            continue;
        }
        for tri in &clipped.triangles {
            tris.push((element.id, tri.points, base, alpha));
        }
        for edge in &clipped.edges {
            edges.push((*edge, element.id));
        }
    }
    Ok((tris, edges))
}

fn cutaway_axon_preview(
    project: &Project,
    story: u32,
    cut_offset_m: Option<f64>,
    floor_offset_m: Option<f64>,
    view_direction: Option<[f64; 3]>,
    render_style: RenderStyle,
    max_width: u32,
    sun: V,
    shadows: bool,
    show_zones: bool,
) -> Result<output::Preview, SnapshotError> {
    let story_elev = project
        .stories
        .iter()
        .find(|s| s.id == story)
        .map(|s| s.elevation)
        .ok_or_else(|| {
            SnapshotError::invalid(format!("cutaway_axon story {story} does not exist"))
        })?;
    let cut = cut_offset_m.unwrap_or(1.2);
    if !cut.is_finite() || !(0.1..=5.0).contains(&cut) {
        return Err(SnapshotError::invalid(
            "cutaway_axon cut_offset_m must be finite in 0.1..=5.0",
        ));
    }
    let floor = floor_offset_m.unwrap_or(-0.25);
    if !floor.is_finite() || !(-2.0..=1.0).contains(&floor) {
        return Err(SnapshotError::invalid(
            "cutaway_axon floor_offset_m must be finite in -2.0..=1.0",
        ));
    }
    let z_lo = story_elev + floor;
    let z_hi = story_elev + cut;
    if !(z_lo < z_hi) {
        return Err(SnapshotError::invalid(
            "cutaway_axon requires story_elev+floor_offset_m < story_elev+cut_offset_m",
        ));
    }
    let planes = [
        crate::cutaway::CuttingPlane::new(1, [0., 0., -1.], -z_lo)
            .map_err(SnapshotError::render)?,
        crate::cutaway::CuttingPlane::new(2, [0., 0., 1.], z_hi).map_err(SnapshotError::render)?,
    ];

    let direction = view_direction.unwrap_or(AXON_DEFAULT_DIRECTION);
    let (lo, hi) = visible_model_bounds(project)?;
    let origin = [
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    ];
    let span = ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]) * 2.).clamp(1., 10_000.);
    let spec = Document3dSpec {
        origin_m: origin,
        view_direction: direction,
        up: [0., 0., 1.],
        vertical_span_m: span,
        crop_m: None,
        scale: 100.,
    };
    let (cam_origin, right, up, forward) = spec.frame().map_err(SnapshotError::render)?;

    let (slices, edge_slices) = cutaway_band_slices(project, &planes, show_zones)?;
    let mut tris: Vec<([V; 3], [f32; 3], f32)> = Vec::with_capacity(slices.len());
    let mut edges: Vec<[V; 2]> = Vec::with_capacity(edge_slices.len());
    for (_, points, base, alpha) in slices {
        tris.push((points, base, alpha));
    }
    for ([a, b], _) in edge_slices {
        edges.push([a, b]);
    }

    let width = max_width as usize;
    let height = (f64::from(max_width) * 297. / 420.).ceil() as usize;
    let project_point = |p: V| -> (f64, f64, f64) {
        let d = p - cam_origin;
        (d.dot(right), d.dot(up), d.dot(forward))
    };
    let mut umin = f64::INFINITY;
    let mut umax = f64::NEG_INFINITY;
    let mut vmin = f64::INFINITY;
    let mut vmax = f64::NEG_INFINITY;
    for (tri, _, _) in &tris {
        for p in tri {
            let (u, v, _) = project_point(*p);
            umin = umin.min(u);
            umax = umax.max(u);
            vmin = vmin.min(v);
            vmax = vmax.max(v);
        }
    }
    for edge in &edges {
        for p in edge {
            let (u, v, _) = project_point(*p);
            umin = umin.min(u);
            umax = umax.max(u);
            vmin = vmin.min(v);
            vmax = vmax.max(v);
        }
    }
    if !umin.is_finite() || !vmin.is_finite() || (umax - umin) < 1e-9 || (vmax - vmin) < 1e-9 {
        return Ok(output::Preview {
            width: max_width,
            height: height as u32,
            rgba: vec![255u8; width * height * 4],
        });
    }
    let margin = (width.min(height) as f64 * 0.05).max(2.);
    let scale_fit = (((width as f64 - 2. * margin) / (umax - umin))
        .min((height as f64 - 2. * margin) / (vmax - vmin)))
    .max(1e-6);
    let to_px = |u: f64, v: f64| -> (f64, f64) {
        (
            margin + (u - umin) * scale_fit,
            (height as f64 - margin) - (v - vmin) * scale_fit,
        )
    };

    let mut rgba = vec![255u8; width * height * 4];
    let mut zbuffer: Option<Vec<f64>> = None;
    if render_style == RenderStyle::Shaded {
        let light = sun;
        let mut opaque: Vec<ShadedTri> = Vec::new();
        let mut transparent: Vec<(f64, ShadedTri)> = Vec::new();
        for (tri, base, alpha) in &tris {
            let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
            if normal == V::ZERO {
                continue;
            }
            let (ua, va, wa) = project_point(tri[0]);
            let (ub, vb, wb) = project_point(tri[1]);
            let (uc, vc, wc) = project_point(tri[2]);
            let (xa, ya) = to_px(ua, va);
            let (xb, yb) = to_px(ub, vb);
            let (xc, yc) = to_px(uc, vc);
            let diffuse = normal.dot(light).abs().clamp(0., 1.) as f32;
            let lit = 0.52 + 0.48 * diffuse;
            let shade_shadow = 0.30 + 0.12 * diffuse;
            let shade = |k: f32| {
                [
                    (base[0] * k).clamp(0., 1.),
                    (base[1] * k).clamp(0., 1.),
                    (base[2] * k).clamp(0., 1.),
                ]
            };
            let shaded = ShadedTri {
                p: [(xa, ya, wa), (xb, yb, wb), (xc, yc, wc)],
                world: *tri,
                color: shade(lit),
                shadow: shade(shade_shadow),
                alpha: *alpha,
                id: 0,
            };
            if *alpha >= 0.999 {
                opaque.push(shaded);
            } else {
                let avg = (wa + wb + wc) / 3.;
                transparent.push((avg, shaded));
            }
        }
        let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
        let mut pixels = vec![[1.0_f32; 3]; width * height];
        let mut z = vec![f64::INFINITY; width * height];
        let draw =
            |tri: &ShadedTri, pixels: &mut Vec<[f32; 3]>, z: &mut Vec<f64>, write_z: bool| {
                let [a, b, c] = tri.p;
                let denom = (b.1 - c.1) * (a.0 - c.0) + (c.0 - b.0) * (a.1 - c.1);
                if !denom.is_finite() || denom.abs() < 1e-9 {
                    return;
                }
                let xmin = a.0.min(b.0).min(c.0).floor().max(0.) as usize;
                let xmax = a.0.max(b.0).max(c.0).ceil().min((width - 1) as f64) as usize;
                let ymin = a.1.min(b.1).min(c.1).floor().max(0.) as usize;
                let ymax = a.1.max(b.1).max(c.1).ceil().min((height - 1) as f64) as usize;
                if xmin > xmax || ymin > ymax {
                    return;
                }
                for y in ymin..=ymax {
                    let py = y as f64 + 0.5;
                    for x in xmin..=xmax {
                        let px = x as f64 + 0.5;
                        let l0 = ((b.1 - c.1) * (px - c.0) + (c.0 - b.0) * (py - c.1)) / denom;
                        let l1 = ((c.1 - a.1) * (px - c.0) + (a.0 - c.0) * (py - c.1)) / denom;
                        let l2 = 1. - l0 - l1;
                        if l0 < -1e-6 || l1 < -1e-6 || l2 < -1e-6 {
                            continue;
                        }
                        let w = l0 * a.2 + l1 * b.2 + l2 * c.2;
                        let index = y * width + x;
                        if w >= z[index] {
                            continue;
                        }
                        let world = tri.world[0] * l0 + tri.world[1] * l1 + tri.world[2] * l2;
                        let color = if shadow_map
                            .as_ref()
                            .is_some_and(|map| map.is_shadowed(world, light))
                        {
                            tri.shadow
                        } else {
                            tri.color
                        };
                        if write_z {
                            z[index] = w;
                            pixels[index] = color;
                        } else {
                            let a = tri.alpha;
                            let dst = &mut pixels[index];
                            for channel in 0..3 {
                                dst[channel] = dst[channel] * (1. - a) + color[channel] * a;
                            }
                        }
                    }
                }
            };
        for tri in &opaque {
            draw(tri, &mut pixels, &mut z, true);
        }
        transparent.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, tri) in &transparent {
            draw(tri, &mut pixels, &mut z, false);
        }
        for (index, pixel) in pixels.iter().enumerate() {
            rgba[index * 4] = (pixel[0] * 255.).round().clamp(0., 255.) as u8;
            rgba[index * 4 + 1] = (pixel[1] * 255.).round().clamp(0., 255.) as u8;
            rgba[index * 4 + 2] = (pixel[2] * 255.).round().clamp(0., 255.) as u8;
        }
        // Retain the depth buffer so the edge overlay below can depth-test.
        zbuffer = Some(z);
    }
    let dark = [30u8, 36, 42];
    match &zbuffer {
        Some(z) => {
            // Shaded: overlay edges with a per-pixel orthogonal depth test so
            // back-facing wall lines and edges behind slabs never read through
            // solid fills (fixes the cutaway_axon X-ray look).
            for [a, b] in &edges {
                let (ua, va, wa) = project_point(*a);
                let (ub, vb, wb) = project_point(*b);
                let (ax, ay) = to_px(ua, va);
                let (bx, by) = to_px(ub, vb);
                draw_line_depth_tested(
                    &mut rgba,
                    width,
                    height,
                    (ax, ay),
                    (bx, by),
                    wa,
                    wb,
                    z,
                    dark,
                    0.03,
                );
            }
        }
        None => {
            for [a, b] in &edges {
                let (ua, va, _) = project_point(*a);
                let (ub, vb, _) = project_point(*b);
                let (ax, ay) = to_px(ua, va);
                let (bx, by) = to_px(ub, vb);
                draw_line_rgba(&mut rgba, width, height, (ax, ay), (bx, by), dark);
            }
        }
    }
    Ok(output::Preview {
        width: max_width,
        height: height as u32,
        rgba,
    })
}

/// One-shot 2x2 architectural review sheet. Auto-derives a generous southwest
/// eye from the current model bounds so the whole building fits a 40 degree
/// vertical FOV, then composes a shaded SW perspective, a shaded story cutaway,
/// a line story plan (Zone tints kept) and a shaded south elevation.
fn arch_review_preview(
    project: &Project,
    story: u32,
    cut_offset_m: Option<f64>,
    max_width: u32,
    sun: V,
    shadows: bool,
    show_zones: bool,
) -> Result<output::Preview, SnapshotError> {
    if !project.stories.iter().any(|s| s.id == story) {
        return Err(SnapshotError::invalid(format!(
            "arch_review story {story} does not exist"
        )));
    }
    let cut = cut_offset_m.unwrap_or(1.2);
    if !cut.is_finite() || !(0.1..=5.0).contains(&cut) {
        return Err(SnapshotError::invalid(
            "arch_review cut_offset_m must be finite in 0.1..=5.0",
        ));
    }
    let (lo, hi) = visible_model_bounds(project)?;
    let center = [
        (lo[0] + hi[0]) * 0.5,
        (lo[1] + hi[1]) * 0.5,
        (lo[2] + hi[2]) * 0.5,
    ];
    let diag = ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2))
        .sqrt()
        .max(1.0);
    let eye = [
        center[0] - 1.15 * diag,
        center[1] - 1.15 * diag,
        center[2] + 0.85 * diag,
    ];
    let target = [center[0], center[1], center[2] - 0.05 * diag];
    let cells = vec![
        SheetCell {
            view: View::Perspective3d {
                eye_m: eye,
                target_m: target,
                fov_deg: 40.0,
                up_m: None,
            },
            render_style: Some(RenderStyle::Shaded),
            label: Some("Perspective SW (Shaded)".into()),
        },
        SheetCell {
            view: View::CutawayAxon {
                story,
                cut_offset_m: Some(cut),
                floor_offset_m: None,
                view_direction: None,
                crop_m: None,
                scale: None,
            },
            render_style: Some(RenderStyle::Shaded),
            label: Some(format!("Story {} Cutaway (+{cut:.1}m)", story)),
        },
        SheetCell {
            view: View::Plan {
                story,
                crop_m: None,
                scale: None,
            },
            render_style: Some(RenderStyle::Line),
            label: Some(format!("Story {story} Plan")),
        },
        SheetCell {
            view: View::Elevation {
                side: ElevationSide::South,
                scale: None,
            },
            render_style: Some(RenderStyle::Shaded),
            label: Some("South Elevation (Shaded)".into()),
        },
    ];
    render_sheet(
        project,
        &cells,
        RenderStyle::Shaded,
        max_width,
        Some(sun.to_array()),
        shadows,
        show_zones,
    )
}

/// Resolve and validate the output path without touching the filesystem except
/// for metadata inspection. Returns the canonical-directory destination.
fn checked_output_path(raw: &str) -> Result<PathBuf, SnapshotError> {
    if raw.trim().is_empty() {
        return Err(SnapshotError::output("output_path must not be empty"));
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(SnapshotError::output(
            "output_path must be an absolute path to an existing directory",
        ));
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(SnapshotError::output(
            "output_path must not contain parent-directory traversal (..)",
        ));
    }
    if path.file_name().is_none() {
        return Err(SnapshotError::output(
            "output_path must include a .png file name",
        ));
    }
    if path.extension().and_then(|extension| extension.to_str()) != Some("png") {
        return Err(SnapshotError::output(
            "output_path must end with the lowercase .png extension",
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| SnapshotError::output("output_path must have a parent directory"))?;
    let parent_metadata = fs::symlink_metadata(parent).map_err(|error| {
        SnapshotError::output(format!(
            "output_path parent directory is unavailable: {error}"
        ))
    })?;
    if parent_metadata.file_type().is_symlink() || !parent_metadata.is_dir() {
        return Err(SnapshotError::output(
            "output_path parent must be an existing ordinary directory, not a symlink or file",
        ));
    }
    let canonical_parent = parent.canonicalize().map_err(|error| {
        SnapshotError::output(format!(
            "output_path parent directory cannot be resolved: {error}"
        ))
    })?;
    let file_name = path
        .file_name()
        .ok_or_else(|| SnapshotError::output("output_path must include a file name"))?;
    let destination = canonical_parent.join(file_name);
    if let Ok(metadata) = fs::symlink_metadata(&destination) {
        if metadata.file_type().is_symlink() {
            return Err(SnapshotError::output(
                "output_path must not be a symbolic link",
            ));
        }
        if !metadata.is_file() {
            return Err(SnapshotError::output(
                "output_path must name a regular file destination",
            ));
        }
    }
    Ok(destination)
}

fn atomic_write(destination: &Path, bytes: &[u8]) -> Result<(), SnapshotError> {
    let parent = destination
        .parent()
        .ok_or_else(|| SnapshotError::write("output_path has no parent directory"))?;
    let mut last_error = None;
    for _ in 0..4 {
        let nonce = crate::storage::new_document_identity();
        let key = publication::hash(&(destination.to_string_lossy().as_ref(), nonce.as_str()))
            .unwrap_or_else(|_| nonce.clone());
        let temporary = parent.join(format!(".oa-view-{}.tmp", &key[..12]));
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                last_error = Some(error.to_string());
                continue;
            }
            Err(error) => {
                return Err(SnapshotError::write(format!(
                    "Cannot create the temporary snapshot file: {error}"
                )));
            }
        };
        let result = (|| -> Result<(), std::io::Error> {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, destination)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temporary);
            return Err(SnapshotError::write(format!(
                "Cannot atomically write the snapshot PNG: {error}"
            )));
        }
        return Ok(());
    }
    Err(SnapshotError::write(format!(
        "Cannot allocate a unique snapshot temporary file: {}",
        last_error.unwrap_or_else(|| "unknown error".into())
    )))
}

/// Shared `pub(crate)` bridge for OADP annotated snapshots. Keeps
/// [`render`] and Control Pack output byte-for-byte unchanged.
pub(crate) fn render_base_preview(
    project: &Project,
    view: &View,
    render_style: RenderStyle,
    max_width: u32,
    show_zones: bool,
) -> Result<
    (
        u32,
        u32,
        Vec<u8>,
        Option<u32>,
        Option<[f64; 4]>,
        Vec<String>,
    ),
    SnapshotError,
> {
    let sun = sun_for_view(view, None)?;
    let rendered = render_single_view(
        project,
        view,
        render_style,
        max_width,
        sun,
        true,
        show_zones,
    )?;
    Ok((
        rendered.preview.width,
        rendered.preview.height,
        rendered.preview.rgba,
        rendered.scale,
        rendered.plan_crop_m,
        rendered.warnings,
    ))
}

pub(crate) fn checked_png_output_path(raw: &str) -> Result<PathBuf, SnapshotError> {
    checked_output_path(raw)
}

pub(crate) fn write_png_atomically(destination: &Path, bytes: &[u8]) -> Result<(), SnapshotError> {
    atomic_write(destination, bytes)
}

/// Render one PNG snapshot. `target` and `expected_revision` are validated by
/// the IPC dispatcher before this pure module runs; this function only reads
/// the project and writes the requested output file atomically.
pub fn render(project: &Project, request: &Request) -> Result<Value, SnapshotError> {
    let max_width = request.max_width.unwrap_or(DEFAULT_MAX_WIDTH);
    if !(MIN_MAX_WIDTH..=MAX_MAX_WIDTH).contains(&max_width) {
        return Err(SnapshotError::invalid(format!(
            "max_width must be in {MIN_MAX_WIDTH}..={MAX_MAX_WIDTH}"
        )));
    }
    if let Some(scale) = match &request.view {
        View::Plan { scale, .. }
        | View::Axon3d { scale, .. }
        | View::Elevation { scale, .. }
        | View::Section { scale, .. }
        | View::CutawayAxon { scale, .. } => *scale,
        _ => None,
    } {
        validate_scale(scale)?;
    }
    if matches!(request.view, View::Perspective3d { .. }) {
        perspective_basis(&request.view)?;
    }
    if let View::Sheet { cells } = &request.view {
        if cells.len() != 4 {
            return Err(SnapshotError::invalid(
                "sheet requires exactly four cells (2x2), ordered left-to-right then top-to-bottom",
            ));
        }
        for cell in cells {
            if matches!(cell.view, View::Perspective3d { .. }) {
                perspective_basis(&cell.view)?;
            }
        }
    }
    if let Some(crop) = request.crop {
        validate_zoom_crop(crop)?;
    }
    let _ = sun_from_request(request.sun_direction)?;
    let shadows = request.shadows.unwrap_or(true);
    let destination = checked_output_path(&request.output_path)?;
    let rendered = match &request.view {
        View::Sheet { cells } => RenderedView {
            preview: render_sheet(
                project,
                cells,
                request.render_style,
                max_width,
                request.sun_direction,
                shadows,
                request.show_zones,
            )?,
            scale: None,
            plan_crop_m: None,
            warnings: Vec::new(),
        },
        _ => {
            let sun = sun_for_view(&request.view, request.sun_direction)?;
            render_single_view(
                project,
                &request.view,
                request.render_style,
                max_width,
                sun,
                shadows,
                request.show_zones,
            )?
        }
    };
    let preview = match request.crop {
        Some(crop) => crop_zoom(&rendered.preview, crop)?,
        None => rendered.preview,
    };
    let image = image::RgbaImage::from_raw(preview.width, preview.height, preview.rgba)
        .ok_or_else(|| SnapshotError::render("Cannot decode the preview pixels"))?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|error| {
            SnapshotError::render(format!("Cannot encode the snapshot PNG: {error}"))
        })?;
    let digest = format!("{:x}", Sha256::digest(&png));
    atomic_write(&destination, &png)?;
    Ok(json!({
        "status": "rendered",
        "path": destination.to_string_lossy(),
        "width": preview.width,
        "height": preview.height,
        "bytes": png.len(),
        "sha256": digest,
        "view_kind": request.view.kind(),
        "render_style": request.render_style,
        "scale": rendered.scale,
        "crop": request.crop,
        "warnings": rendered.warnings,
    }))
}

// ---------------------------------------------------------------------------
// Direction 7 / P7-C: single-camera multi-channel Control Pack raster.
// ---------------------------------------------------------------------------

/// One camera pass that yields shaded / line / depth / id-mask buffers of
/// identical width and height. Every channel is derived from the same z-buffer
/// so the depth and id masks can never drift by even one pixel.
pub struct ControlChannels {
    pub width: u32,
    pub height: u32,
    /// RGBA sun-lit fill (same pixels as the historic shaded snapshot).
    pub shaded: Vec<u8>,
    /// RGBA pure-white background with pure-black depth-tested edges.
    pub line: Vec<u8>,
    /// RGBA 8-bit grayscale depth (near bright, far dark, background 0).
    pub depth: Vec<u8>,
    /// RGBA flat, un-antialiased element id colours; background pure black.
    pub id_mask: Vec<u8>,
    /// Real `[z_min, z_max]` view depth in metres over the visible foreground.
    pub depth_range_m: Option<[f64; 2]>,
    /// Element ids actually present in the id mask, sorted ascending.
    pub visible_ids: Vec<u64>,
    /// Deterministic `(element_id, RGB)` pairs matching `visible_ids` order.
    pub id_colors: Vec<(u64, [u8; 3])>,
}

struct ProjectedSegment {
    a: (f64, f64),
    b: (f64, f64),
    wa: f64,
    wb: f64,
}

struct FitProjector {
    origin: V,
    right: V,
    up: V,
    forward: V,
    margin: f64,
    height: f64,
    umin: f64,
    vmin: f64,
    scale: f64,
}

impl FitProjector {
    fn project(&self, p: V) -> (f64, f64, f64) {
        let d = p - self.origin;
        let u = d.dot(self.right);
        let v = d.dot(self.up);
        let w = d.dot(self.forward);
        (
            self.margin + (u - self.umin) * self.scale,
            (self.height - self.margin) - (v - self.vmin) * self.scale,
            w,
        )
    }
}

fn make_fit_projector(
    origin: V,
    right: V,
    up: V,
    forward: V,
    points: &[V],
    width: usize,
    height: usize,
) -> Option<FitProjector> {
    let mut umin = f64::INFINITY;
    let mut umax = f64::NEG_INFINITY;
    let mut vmin = f64::INFINITY;
    let mut vmax = f64::NEG_INFINITY;
    for p in points {
        let d = *p - origin;
        let u = d.dot(right);
        let v = d.dot(up);
        umin = umin.min(u);
        umax = umax.max(u);
        vmin = vmin.min(v);
        vmax = vmax.max(v);
    }
    if !umin.is_finite() || !vmin.is_finite() || (umax - umin) < 1e-9 || (vmax - vmin) < 1e-9 {
        return None;
    }
    let margin = (width.min(height) as f64 * 0.05).max(2.);
    let scale = (((width as f64 - 2. * margin) / (umax - umin))
        .min((height as f64 - 2. * margin) / (vmax - vmin)))
    .max(1e-6);
    Some(FitProjector {
        origin,
        right,
        up,
        forward,
        margin,
        height: height as f64,
        umin,
        vmin,
        scale,
    })
}

fn project_segments(
    edges: &[([V; 2], u64)],
    project: &dyn Fn(V) -> (f64, f64, f64),
    perspective: bool,
) -> Vec<ProjectedSegment> {
    let mut out = Vec::with_capacity(edges.len());
    for ([a, b], _) in edges {
        let pa = project(*a);
        let pb = project(*b);
        if perspective && (pa.2 <= 0.05 || pb.2 <= 0.05) {
            continue;
        }
        if !pa.0.is_finite() || !pa.1.is_finite() || !pb.0.is_finite() || !pb.1.is_finite() {
            continue;
        }
        out.push(ProjectedSegment {
            a: (pa.0, pa.1),
            b: (pb.0, pb.1),
            wa: pa.2,
            wb: pb.2,
        });
    }
    out
}

fn clipped_to_shaded(
    slices: &[(u64, [V; 3], [f32; 3], f32)],
    project: &dyn Fn(V) -> (f64, f64, f64),
    light: V,
) -> (Vec<ShadedTri>, Vec<(f64, ShadedTri)>) {
    let mut opaque: Vec<ShadedTri> = Vec::new();
    let mut transparent: Vec<(f64, ShadedTri)> = Vec::new();
    for (id, tri, base, alpha) in slices {
        let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
        if normal == V::ZERO {
            continue;
        }
        let pa = project(tri[0]);
        let pb = project(tri[1]);
        let pc = project(tri[2]);
        let diffuse = normal.dot(light).abs().clamp(0., 1.) as f32;
        let lit = 0.52 + 0.48 * diffuse;
        let shade_shadow = 0.30 + 0.12 * diffuse;
        let shade = |k: f32| {
            [
                (base[0] * k).clamp(0., 1.),
                (base[1] * k).clamp(0., 1.),
                (base[2] * k).clamp(0., 1.),
            ]
        };
        let shaded = ShadedTri {
            p: [pa, pb, pc],
            world: *tri,
            color: shade(lit),
            shadow: shade(shade_shadow),
            alpha: *alpha,
            id: *id,
        };
        if *alpha >= 0.999 {
            opaque.push(shaded);
        } else {
            let avg = (pa.2 + pb.2 + pc.2) / 3.;
            transparent.push((avg, shaded));
        }
    }
    (opaque, transparent)
}

fn hsv_to_rgb(hue: f64, saturation: f64, value: f64) -> [u8; 3] {
    let h = (hue.rem_euclid(1.0)) * 6.0;
    let i = h.floor() as i32;
    let f = h - h.floor();
    let p = value * (1.0 - saturation);
    let q = value * (1.0 - saturation * f);
    let t = value * (1.0 - saturation * (1.0 - f));
    let (r, g, b) = match i % 6 {
        0 => (value, t, p),
        1 => (q, value, p),
        2 => (p, value, t),
        3 => (p, q, value),
        4 => (t, p, value),
        _ => (value, p, q),
    };
    [
        (r.clamp(0., 1.) * 255.0).round() as u8,
        (g.clamp(0., 1.) * 255.0).round() as u8,
        (b.clamp(0., 1.) * 255.0).round() as u8,
    ]
}

/// Deterministic high-contrast palette: golden-angle hues at full saturation
/// and value. Hues are distinct for distinct ranks, and a deterministic nudge
/// guarantees no two entries ever share an 8-bit RGB triple.
fn golden_palette(count: usize) -> Vec<[u8; 3]> {
    let mut palette: Vec<[u8; 3]> = Vec::with_capacity(count);
    for rank in 0..count {
        let mut hue = (rank as f64 * 0.618_033_988_749_894_9) % 1.0;
        let mut rgb = hsv_to_rgb(hue, 1.0, 1.0);
        let mut guard = 0;
        while palette.contains(&rgb) && guard < 4096 {
            hue = (hue + 0.007_812_5) % 1.0;
            rgb = hsv_to_rgb(hue, 1.0, 1.0);
            guard += 1;
        }
        palette.push(rgb);
    }
    palette
}

fn blank_channels(width: usize, height: usize) -> ControlChannels {
    let mut white = Vec::with_capacity(width * height * 4);
    for _ in 0..width * height {
        white.extend([255u8, 255, 255, 255]);
    }
    let mut clear = Vec::with_capacity(width * height * 4);
    for _ in 0..width * height {
        clear.extend([0u8, 0, 0, 255]);
    }
    ControlChannels {
        width: width as u32,
        height: height as u32,
        shaded: white.clone(),
        line: white,
        depth: clear.clone(),
        id_mask: clear,
        depth_range_m: None,
        visible_ids: Vec::new(),
        id_colors: Vec::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn assemble_channels(
    width: usize,
    height: usize,
    pixels: Vec<[f32; 3]>,
    z: Vec<f64>,
    id_buf: Vec<u32>,
    segments: &[ProjectedSegment],
    ink: Option<&[u8]>,
    overlay_edges: bool,
) -> ControlChannels {
    let count = width * height;
    // Visible ids: every non-zero id actually written by the depth pass.
    let mut visible_ids: Vec<u64> = id_buf
        .iter()
        .filter(|id| **id != 0)
        .map(|id| u64::from(*id))
        .collect();
    visible_ids.sort_unstable();
    visible_ids.dedup();
    let palette = golden_palette(visible_ids.len());
    let id_colors: Vec<(u64, [u8; 3])> = visible_ids
        .iter()
        .copied()
        .zip(palette.iter().copied())
        .collect();

    let mut shaded = Vec::with_capacity(count * 4);
    for i in 0..count {
        for channel in 0..3 {
            let mut value = pixels[i][channel];
            if let Some(ink) = ink {
                value *= ink[i * 4 + channel] as f32 / 255.;
            }
            shaded.push((value * 255.).round().clamp(0., 255.) as u8);
        }
        shaded.push(255);
    }

    let mut line = Vec::with_capacity(count * 4);
    for _ in 0..count {
        line.extend([255u8, 255, 255, 255]);
    }
    for seg in segments {
        draw_line_depth_tested(
            &mut line,
            width,
            height,
            seg.a,
            seg.b,
            seg.wa,
            seg.wb,
            &z,
            [0, 0, 0],
            0.03,
        );
    }
    if overlay_edges {
        for seg in segments {
            draw_line_depth_tested(
                &mut shaded,
                width,
                height,
                seg.a,
                seg.b,
                seg.wa,
                seg.wb,
                &z,
                [30, 36, 42],
                0.03,
            );
        }
    }

    let mut zmin = f64::INFINITY;
    let mut zmax = f64::NEG_INFINITY;
    for i in 0..count {
        if id_buf[i] != 0 && z[i].is_finite() {
            zmin = zmin.min(z[i]);
            zmax = zmax.max(z[i]);
        }
    }
    let has_depth = zmin.is_finite() && zmax.is_finite() && zmax > zmin;
    let span = if has_depth { zmax - zmin } else { 1.0 };
    let mut depth = Vec::with_capacity(count * 4);
    let mut id_mask = Vec::with_capacity(count * 4);
    for i in 0..count {
        let gray = if !has_depth || id_buf[i] == 0 || !z[i].is_finite() {
            0u8
        } else {
            let t = ((z[i] - zmin) / span).clamp(0., 1.);
            (255.0 - t * (255.0 - 32.0)).round().clamp(0., 255.) as u8
        };
        depth.extend([gray, gray, gray, 255]);
        let rgb = if id_buf[i] == 0 {
            [0u8, 0, 0]
        } else {
            match visible_ids.binary_search(&u64::from(id_buf[i])) {
                Ok(rank) => palette[rank],
                Err(_) => [255, 0, 255],
            }
        };
        id_mask.extend([rgb[0], rgb[1], rgb[2], 255]);
    }

    ControlChannels {
        width: width as u32,
        height: height as u32,
        shaded,
        line,
        depth,
        id_mask,
        depth_range_m: has_depth.then_some([zmin, zmax]),
        visible_ids,
        id_colors,
    }
}

/// Render the single-camera 4-channel Control Pack for one supported view.
/// `perspective_3d`, `axon_3d`, `cutaway_axon`, `elevation` and `section` are
/// supported. Composite views (`sheet`, `arch_review`) and the 2D `plan` view
/// return a structured, actionable error.
pub fn render_control_channels(
    project: &Project,
    view: &View,
    max_width: u32,
    sun_direction: Option<[f64; 3]>,
    shadows: bool,
    show_zones: bool,
) -> Result<ControlChannels, SnapshotError> {
    if !(MIN_MAX_WIDTH..=MAX_MAX_WIDTH).contains(&max_width) {
        return Err(SnapshotError::invalid(format!(
            "max_width must be in {MIN_MAX_WIDTH}..={MAX_MAX_WIDTH}"
        )));
    }
    let width = max_width as usize;
    let height = (f64::from(max_width) * 297. / 420.).ceil() as usize;
    let light = sun_for_view(view, sun_direction)?;
    match view {
        View::Perspective3d { .. } => {
            let camera = shaded_camera(project, view, None, max_width)?;
            let (opaque, mut transparent, edges) =
                gather_shaded_triangles(project, &camera, width, height, light, show_zones)
                    .map_err(SnapshotError::render)?;
            let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
            let (pixels, z, id) = rasterize_triangles(
                &opaque,
                &mut transparent,
                width,
                height,
                true,
                shadow_map.as_ref(),
                light,
            );
            let projector = camera.projector(width, height);
            let segments = project_segments(&edges, &projector, true);
            Ok(assemble_channels(
                width, height, pixels, z, id, &segments, None, false,
            ))
        }
        View::Axon3d { .. } | View::Elevation { .. } => {
            let scene = view_scene(project, view, show_zones)?;
            let page = output::Page {
                layout_id: 0,
                view_id: 0,
                name: view_page_name(view),
                scene,
            };
            let camera = shaded_camera(project, view, Some(&page.scene), max_width)?;
            let (opaque, mut transparent, edges) =
                gather_shaded_triangles(project, &camera, width, height, light, show_zones)
                    .map_err(SnapshotError::render)?;
            let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
            let (pixels, z, id) = rasterize_triangles(
                &opaque,
                &mut transparent,
                width,
                height,
                false,
                shadow_map.as_ref(),
                light,
            );
            let line = output::preview(&page, max_width).map_err(SnapshotError::render)?;
            if line.width as usize != width || line.height as usize != height {
                return Err(SnapshotError::render(
                    "Control Pack shaded ink layer size mismatch",
                ));
            }
            let projector = camera.projector(width, height);
            let segments = project_segments(&edges, &projector, false);
            Ok(assemble_channels(
                width,
                height,
                pixels,
                z,
                id,
                &segments,
                Some(&line.rgba),
                false,
            ))
        }
        View::CutawayAxon {
            story,
            cut_offset_m,
            floor_offset_m,
            view_direction,
            crop_m,
            scale,
        } => {
            if let Some(crop) = crop_m {
                validate_crop(*crop)?;
            }
            if let Some(scale) = scale {
                validate_scale(*scale)?;
            }
            let story_elev = project
                .stories
                .iter()
                .find(|s| s.id == *story)
                .map(|s| s.elevation)
                .ok_or_else(|| {
                    SnapshotError::invalid(format!("cutaway_axon story {story} does not exist"))
                })?;
            let cut = cut_offset_m.unwrap_or(1.2);
            if !cut.is_finite() || !(0.1..=5.0).contains(&cut) {
                return Err(SnapshotError::invalid(
                    "cutaway_axon cut_offset_m must be finite in 0.1..=5.0",
                ));
            }
            let floor = floor_offset_m.unwrap_or(-0.25);
            if !floor.is_finite() || !(-2.0..=1.0).contains(&floor) {
                return Err(SnapshotError::invalid(
                    "cutaway_axon floor_offset_m must be finite in -2.0..=1.0",
                ));
            }
            let z_lo = story_elev + floor;
            let z_hi = story_elev + cut;
            if !(z_lo < z_hi) {
                return Err(SnapshotError::invalid(
                    "cutaway_axon requires story_elev+floor_offset_m < story_elev+cut_offset_m",
                ));
            }
            let planes = [
                crate::cutaway::CuttingPlane::new(1, [0., 0., -1.], -z_lo)
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(2, [0., 0., 1.], z_hi)
                    .map_err(SnapshotError::render)?,
            ];
            let direction = view_direction.unwrap_or(AXON_DEFAULT_DIRECTION);
            let (lo, hi) = visible_model_bounds(project)?;
            let origin = [
                (lo[0] + hi[0]) * 0.5,
                (lo[1] + hi[1]) * 0.5,
                (lo[2] + hi[2]) * 0.5,
            ];
            let span =
                ((hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]) * 2.).clamp(1., 10_000.);
            let spec = Document3dSpec {
                origin_m: origin,
                view_direction: direction,
                up: [0., 0., 1.],
                vertical_span_m: span,
                crop_m: None,
                scale: 100.,
            };
            let (cam_origin, right, up, forward) = spec.frame().map_err(SnapshotError::render)?;
            let (slices, edges) = cutaway_band_slices(project, &planes, show_zones)?;
            let mut points: Vec<V> = Vec::with_capacity(slices.len() * 3 + edges.len() * 2);
            for (_, tri, _, _) in &slices {
                points.extend_from_slice(tri);
            }
            for ([a, b], _) in &edges {
                points.push(*a);
                points.push(*b);
            }
            let Some(fit) =
                make_fit_projector(cam_origin, right, up, forward, &points, width, height)
            else {
                return Ok(blank_channels(width, height));
            };
            let projector = |p: V| fit.project(p);
            let (opaque, mut transparent) = clipped_to_shaded(&slices, &projector, light);
            let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
            let (pixels, z, id) = rasterize_triangles(
                &opaque,
                &mut transparent,
                width,
                height,
                false,
                shadow_map.as_ref(),
                light,
            );
            let segments = project_segments(&edges, &projector, false);
            Ok(assemble_channels(
                width, height, pixels, z, id, &segments, None, true,
            ))
        }
        View::Section {
            start,
            end,
            look_side,
            depth_m,
            z_min_m,
            z_max_m,
            scale,
        } => {
            if let Some(scale) = scale {
                validate_scale(*scale)?;
            }
            let dx = end.x - start.x;
            let dy = end.y - start.y;
            let len = dx.hypot(dy);
            if !len.is_finite() || len < 0.05 {
                return Err(SnapshotError::invalid(
                    "section baseline length must be at least 0.05m",
                ));
            }
            if !depth_m.is_finite() || !(0.05..=10_000.).contains(depth_m) {
                return Err(SnapshotError::invalid(
                    "section depth_m must be in 0.05..10000m",
                ));
            }
            if !z_min_m.is_finite() || !z_max_m.is_finite() || z_max_m - z_min_m < 0.1 {
                return Err(SnapshotError::invalid(
                    "section z_min_m..z_max_m must span at least 0.1m",
                ));
            }
            let ux = V::new(dx / len, dy / len, 0.);
            let origin = V::new(start.x, start.y, 0.);
            let left_normal = V::new(-dy / len, dx / len, 0.);
            let look = match look_side {
                LookSide::Left => left_normal,
                LookSide::Right => -left_normal,
            };
            let planes = vec![
                crate::cutaway::CuttingPlane::new(1, (-ux).to_array(), (-ux).dot(origin))
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(2, ux.to_array(), ux.dot(origin) + len)
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(3, (-look).to_array(), (-look).dot(origin))
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(4, look.to_array(), look.dot(origin) + depth_m)
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(5, [0., 0., -1.], -z_min_m)
                    .map_err(SnapshotError::render)?,
                crate::cutaway::CuttingPlane::new(6, [0., 0., 1.], *z_max_m)
                    .map_err(SnapshotError::render)?,
            ];
            let (slices, edges) = section_band_slices(project, &planes, show_zones)?;
            let mut points: Vec<V> = Vec::with_capacity(slices.len() * 3 + edges.len() * 2);
            for (_, tri, _, _) in &slices {
                points.extend_from_slice(tri);
            }
            for ([a, b], _) in &edges {
                points.push(*a);
                points.push(*b);
            }
            let Some(fit) = make_fit_projector(origin, ux, V::Z, look, &points, width, height)
            else {
                return Ok(blank_channels(width, height));
            };
            let projector = |p: V| fit.project(p);
            let (opaque, mut transparent) = clipped_to_shaded(&slices, &projector, light);
            let shadow_map = shadows.then(|| build_shadow_map(&opaque, light)).flatten();
            let (pixels, z, id) = rasterize_triangles(
                &opaque,
                &mut transparent,
                width,
                height,
                false,
                shadow_map.as_ref(),
                light,
            );
            let segments = project_segments(&edges, &projector, false);
            Ok(assemble_channels(
                width, height, pixels, z, id, &segments, None, false,
            ))
        }
        View::Plan { .. } => Err(SnapshotError::invalid(
            "control_pack does not support the 2D plan view; use plan, axon_3d, elevation, section, cutaway_axon or perspective_3d with render_view_snapshot instead",
        )),
        View::Sheet { .. } | View::ArchReview { .. } => Err(SnapshotError::invalid(
            "control_pack does not support composite views (sheet, arch_review); request a single distinct camera view such as perspective_3d, axon_3d, cutaway_axon, elevation or section",
        )),
    }
}

fn section_band_slices(
    project: &Project,
    planes: &[crate::cutaway::CuttingPlane],
    show_zones: bool,
) -> Result<(Vec<(u64, [V; 3], [f32; 3], f32)>, Vec<([V; 2], u64)>), SnapshotError> {
    let mut tris: Vec<(u64, [V; 3], [f32; 3], f32)> = Vec::new();
    let mut edges: Vec<([V; 2], u64)> = Vec::new();
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut read = cache
        .read(project, 0, 0)
        .map_err(|_| SnapshotError::render("Cannot read model geometry for section snapshot"))?;
    for element in &project.elements {
        if element.worksheet.is_some()
            || !project
                .plan_options
                .element_visible(element, &project.layers)
        {
            continue;
        }
        if !show_zones && matches!(element.shape, crate::model::Shape::Zone { .. }) {
            continue;
        }
        let Ok(handle) = read.source(element.id) else {
            continue;
        };
        let Some(mesh) = crate::viewpoint_projections::source_surface_mesh(handle.source.as_ref())
        else {
            continue;
        };
        let Ok(clipped) = crate::cutaway_geometry::clip_mesh(&mesh, planes, true) else {
            continue;
        };
        let base = project.surfaces.color(element.material);
        let alpha = (100. - f32::from(project.surfaces.transparency(element.material)))
            .clamp(0., 100.)
            / 100.;
        if alpha <= 0.001 {
            continue;
        }
        for tri in &clipped.triangles {
            tris.push((element.id, tri.points, base, alpha));
        }
        for edge in &clipped.edges {
            edges.push((*edge, element.id));
        }
    }
    Ok((tris, edges))
}

/// Independent discovery payload, available through describe_command without
/// adding the request schema to the aggregate get_native_schema response.
pub fn description(name: &str) -> Option<Value> {
    if name != "render_view_snapshot" {
        return None;
    }
    let schema = serde_json::to_value(schemars::schema_for!(Request)).ok()?;
    Some(json!({
        "name": "render_view_snapshot",
        "version": 1,
        "native_type": false,
        "method": "render_view_snapshot",
        "read_only": true,
        "requires_write_authorization": false,
        "requires_receipt": false,
        "input_schema": schema,
        "parameters_schema": schema,
        "units": {"model_length": "m", "paper_length": "mm", "max_width": "px"},
        "semantics": "Pure read-only off-screen PNG snapshots of the current model through the existing publication capture and HLR projection pipeline, plus a software perspective camera. plan uses saved-view capture on the requested story and prints GridElement axes as dashed lines inside marker circles; axon_3d uses an orthographic 3D Document projection with default direction [-1,-1,-0.8]; elevation derives from the visible model bounds expanded by 2m and includes structural grid vertical axes with top/bottom circle labels; section derives the requested cut with closed fills, HLR, story level lines and vertical grid axes. perspective_3d {eye_m,target_m,fov_deg,optional up_m} is a true perspective camera: line is a projected edge wireframe (no perspective hidden-line removal claimed) and shaded is a z-buffered fill with the same materials as axon/elevation. A deterministic directional sun hard-shadow map (default sun_direction [0.36,-0.48,0.80], optional override) darkens occluded fragments for shaded perspective_3d, axon_3d and elevation. view.kind=sheet takes exactly four cells (2x2 left-to-right then top-to-bottom); each cell has view, optional render_style (defaults line for plan/section and inherits request render_style otherwise) and optional label; the sheet adds thin separators and a label for each cell. render_style defaults to line (historic HLR-only output); render_style shaded adds a read-only z-buffered sun-lit fill from visible model triangles, Evaluation.custom_materials DEFINE MATERIAL colours for GSM objects (synthetic SurfaceId -> per-face RGB/transparency), and Project.surfaces RGB/transparency with fine line overlay. It is supported for axon_3d, elevation and perspective_3d (plan/section return INVALID_VIEW_SNAPSHOT explicitly). Glass is alpha-blended from its transparency value. Optional crop [x0,y0,x1,y1] is a normalised top-left pixel-space zoom rectangle applied to the final PNG; model-space plan/axon crop_m and auto-fit scale are unchanged. Omitted crop/scale auto-fit the A3 printable area using common architectural scales. No model edit, revision change, selection change, undo/history change or recovery write occurs; the renderer never focuses a window. output_path must be an absolute .png path in an existing ordinary directory; symlinks and .. traversal are rejected and a short hashed .tmp is atomically renamed into place. Returns status, path, width, height, bytes, sha256, view_kind, render_style, scale (null for perspective_3d/sheet/cutaway_axon/arch_review when auto), crop and warnings. Agent modeling must follow with render_view_snapshot checks of both 3D and plan instead of osascript or screencapture. show_zones (default false) hides solid Zone room volumes from every 3D/elevation/section read-out (shaded fills, shadow map, HLR lines, cutaway solids) so rooms never occlude interiors or cast roof shadows; plan capture always keeps Zone tints and labels, and show_zones=true restores the Zone solids. view.kind=cutaway_axon {story, optional cut_offset_m default 1.2, optional floor_offset_m default -0.25, optional view_direction/crop_m/scale} clips every visible architectural solid to the closed horizontal band [story_elev+floor_offset_m, story_elev+cut_offset_m] with real capped slice networks and draws a shaded (sun + shadow) or line orthographic axon that shows wall thickness, door openings, column sections and slabs at the cut. view.kind=arch_review {story, optional cut_offset_m} is a one-shot 2x2 review sheet: a shaded auto southwest perspective (fov 40), a shaded story cutaway, a line story plan (Zone tints kept) and a shaded south elevation, with the same labelled mosaic frame as sheet.",
        "errors": ["TARGET_MISMATCH", "REVISION_CONFLICT", "SNAPSHOT_BUSY", "INVALID_VIEW_SNAPSHOT", "INVALID_OUTPUT_PATH", "SNAPSHOT_RENDER_FAILED", "SNAPSHOT_WRITE_FAILED"]
    }))
}
