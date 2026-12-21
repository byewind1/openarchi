//! Saved plan views, linked A3 layouts and publisher sets. All edits return a
//! proposed DrawingDocument; the existing model service owns commit and history.
//! Captures are immutable derived scenes, never a second editable project.
use crate::{drawings::DrawingDocument, model::Project, view_settings::PlanOptions};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod capture;
mod dimensions;
pub mod output;
mod schedule_capture;
pub mod viewpoint_capture;
pub use capture::{bounds_for_current, capture, project_to_view, source_hash};
pub use schedule_capture::ROWS_PER_PAGE as SCHEDULE_ROWS_PER_PAGE;

pub const PAGE_MM: [f64; 2] = [420., 297.];
pub const MARGIN_MM: f64 = 10.;
pub const MAX_RECORDS: usize = 128;
pub const MAX_SET_LAYOUTS: usize = 32;
pub const MAX_PRIMITIVES: usize = 200_000;

/// Optional publication extras. Both entries default to off so existing A3
/// vector output, receipts and serialized scenes stay byte-compatible.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicationOptions {
    /// Two-tier architectural dimensions outside an orthogonal plan grid.
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_grid_dimensions: bool,
    /// Standard A3 bottom-right title block, resolved per page at prepare time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_block: Option<TitleBlockMeta>,
}

impl PublicationOptions {
    pub fn is_default(&self) -> bool {
        !self.auto_grid_dimensions && self.title_block.is_none()
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(meta) = &self.title_block {
            if !text_field_ok(&meta.drawing_number, 64)
                || !text_field_ok(&meta.date, 32)
                || meta
                    .revision
                    .as_ref()
                    .is_some_and(|revision| !text_field_ok(revision, 32))
                || meta
                    .project_name
                    .as_ref()
                    .is_some_and(|name| !text_field_ok(name, 128))
            {
                return Err("Invalid title block metadata".into());
            }
        }
        Ok(())
    }
}

/// Authored, page-independent title block metadata. The drawing name, scale
/// and level/source are resolved from each published layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TitleBlockMeta {
    /// Drawing number prefix; the page index is appended for multi-page sets.
    pub drawing_number: String,
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
}

fn text_field_ok(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub next_id: u64,
    pub views: Vec<SavedView>,
    pub layouts: Vec<Layout>,
    pub sets: Vec<PublisherSet>,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            next_id: 1,
            views: vec![],
            layouts: vec![],
            sets: vec![],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedView {
    pub id: u64,
    pub name: String,
    pub story: u32,
    pub worksheet: Option<u64>,
    /// Min x/y, max x/y in rotated view coordinates, metres, Y up.
    pub crop_m: [f64; 4],
    pub scale: u32,
    pub plan_options: PlanOptions,
    pub layer_states: Vec<LayerState>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerState {
    pub id: u32,
    pub visible: bool,
    pub locked: bool,
    pub solid_3d: bool,
    pub group: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    #[default]
    Automatic,
    Manual,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub id: u64,
    pub name: String,
    pub view_id: u64,
    pub update_mode: UpdateMode,
    pub snapshot: Scene,
    /// Non-saved-view drawing source (engineering viewpoint). `None` keeps the
    /// historic saved-view layout (view_id must reference an existing view).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<LayoutSource>,
}
/// Which engineering viewpoint kind a layout captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LayoutViewpointKind {
    Section,
    Elevation,
    InteriorElevation,
    Detail,
    Document3d,
}
/// What a layout draws: a saved plan view or a derived engineering viewpoint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LayoutSource {
    SavedView {
        view_id: u64,
    },
    Viewpoint {
        viewpoint_kind: LayoutViewpointKind,
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        marker_id: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        crop_m: Option<[f64; 4]>,
        scale: u32,
    },
    /// Live model schedule table rendered as a 1:1 paper-millimetre vector
    /// table. `page_index` is 1-based and optional (None means page 1).
    Schedule {
        schedule_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page_index: Option<u32>,
    },
}
impl LayoutSource {
    /// Structural validation without project access; existence is checked at
    /// capture time.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            LayoutSource::SavedView { view_id } => {
                if *view_id == 0 {
                    return Err("Layout source saved view identity is required".into());
                }
            }
            LayoutSource::Viewpoint {
                viewpoint_kind,
                id,
                marker_id,
                crop_m,
                scale,
            } => {
                if *id == 0 {
                    return Err("Layout source viewpoint identity is required".into());
                }
                if !matches!(
                    viewpoint_kind,
                    LayoutViewpointKind::Section
                        | LayoutViewpointKind::Elevation
                        | LayoutViewpointKind::InteriorElevation
                        | LayoutViewpointKind::Detail
                        | LayoutViewpointKind::Document3d
                ) {
                    return Err("Layout source viewpoint kind is unsupported".into());
                }
                if *viewpoint_kind == LayoutViewpointKind::InteriorElevation
                    && marker_id.is_none_or(|m| m == 0)
                {
                    return Err(
                        "Interior Elevation layout source requires a non-zero marker_id".into(),
                    );
                }
                if !(1..=10_000).contains(scale) {
                    return Err(
                        "Layout source scale denominator must be in 1..10000 (metres)".into(),
                    );
                }
                if let Some(c) = crop_m
                    && (c.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
                        || c[2] - c[0] < 1e-6
                        || c[3] - c[1] < 1e-6)
                {
                    return Err("Layout source crop must be finite with a positive span".into());
                }
            }
            LayoutSource::Schedule {
                schedule_name,
                page_index,
            } => {
                if schedule_name.trim().is_empty()
                    || schedule_name.len() > 256
                    || schedule_name.chars().any(char::is_control)
                {
                    return Err("Schedule layout source requires a non-empty schedule_name".into());
                }
                if let Some(page) = page_index
                    && !(1..=10_000).contains(page)
                {
                    return Err("Schedule layout page_index must be 1-based within 1..10000".into());
                }
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublisherSet {
    pub id: u64,
    pub name: String,
    pub layout_ids: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub crop_m: [f64; 4],
    pub scale: u32,
    pub source_sha256: String,
    pub primitives: Vec<Primitive>,
    pub warnings: Vec<String>,
    /// Explicit paper footer for non-scale drawings (schedule tables). `None`
    /// keeps the historic `1:scale · A3 · OpenArchi` footer and serialization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer: Option<String>,
}
/// Paths use even-odd filling. Text defaults to its historic left baseline;
/// Center places the laid-out glyph bounds at position. Height is the font em
/// in model metres. Per-item clip polygons and scene crop both apply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Primitive {
    Path {
        rings: Vec<Vec<[f64; 2]>>,
        closed: bool,
        line_rgb: [u8; 3],
        line_width_mm: f64,
        fill_rgb: Option<[u8; 3]>,
        clip_polygon_m: Option<Vec<[f64; 2]>>,
    },
    Text {
        position_m: [f64; 2],
        text: String,
        height_m: f64,
        angle_degrees: f64,
        width_factor: f64,
        #[serde(
            default,
            skip_serializing_if = "crate::annotation::TextAnchor::is_left_bottom"
        )]
        anchor: crate::annotation::TextAnchor,
        color: [u8; 3],
        clip_polygon_m: Option<Vec<[f64; 2]>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    View,
    Layout,
    Set,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    CreateView {
        name: String,
        story: u32,
        worksheet: Option<u64>,
        crop_m: [f64; 4],
        scale: u32,
    },
    UpdateView {
        id: u64,
        expected_sha256: String,
        name: String,
        story: u32,
        worksheet: Option<u64>,
        crop_m: [f64; 4],
        scale: u32,
        #[serde(default)]
        use_current_settings: bool,
    },
    CreateLayout {
        name: String,
        view_id: u64,
        update_mode: UpdateMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<LayoutSource>,
    },
    UpdateLayout {
        id: u64,
        expected_sha256: String,
        name: String,
        view_id: u64,
        update_mode: UpdateMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<LayoutSource>,
    },
    RefreshLayout {
        id: u64,
        expected_sha256: String,
    },
    CreateSet {
        name: String,
        layout_ids: Vec<u64>,
    },
    UpdateSet {
        id: u64,
        expected_sha256: String,
        name: String,
        layout_ids: Vec<u64>,
    },
    Rename {
        kind: ItemKind,
        id: u64,
        expected_sha256: String,
        name: String,
    },
    Delete {
        kind: ItemKind,
        id: u64,
        expected_sha256: String,
    },
}

pub fn hash<T: Serialize + ?Sized>(value: &T) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    serde_json::to_vec(value)
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .map_err(|e| e.to_string())
}
fn name_valid(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}
fn digest_valid(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn point_valid(p: &[f64; 2]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= 1e12)
}
fn validate_crop(crop: [f64; 4], scale: u32) -> Result<(), String> {
    if !(1..=10_000).contains(&scale)
        || crop.iter().any(|v| !v.is_finite() || v.abs() > 1e12)
        || crop[2] - crop[0] < 1e-6
        || crop[3] - crop[1] < 1e-6
    {
        return Err("Invalid saved view crop or scale (metres, scale denominator 1..10000)".into());
    }
    Ok(())
}
pub fn validate_fits_a3(scene: &Scene) -> Result<(), String> {
    validate_crop(scene.crop_m, scene.scale)?;
    let factor = 1000. / f64::from(scene.scale);
    if (scene.crop_m[2] - scene.crop_m[0]) * factor > PAGE_MM[0] - 2. * MARGIN_MM + 1e-6
        || (scene.crop_m[3] - scene.crop_m[1]) * factor > PAGE_MM[1] - 2. * MARGIN_MM + 1e-6
    {
        return Err("Saved view does not fit the A3 landscape printable area at this scale; change the crop or scale".into());
    }
    Ok(())
}
impl Scene {
    pub fn validate(&self) -> Result<(), String> {
        validate_crop(self.crop_m, self.scale)?;
        if !digest_valid(&self.source_sha256)
            || self.primitives.len() > MAX_PRIMITIVES
            || self.warnings.len() > 64
            || self.warnings.iter().any(|w| w.len() > 2048)
            || self.footer.as_ref().is_some_and(|footer| {
                footer.is_empty() || footer.len() > 256 || footer.chars().any(char::is_control)
            })
        {
            return Err("Invalid publication scene identity or capacity".into());
        }
        let mut vertices = 0usize;
        for primitive in &self.primitives {
            let clip = match primitive {
                Primitive::Path {
                    rings,
                    line_width_mm,
                    clip_polygon_m,
                    ..
                } => {
                    if rings.is_empty()
                        || !line_width_mm.is_finite()
                        || !(0. ..=100.).contains(line_width_mm)
                        || rings
                            .iter()
                            .any(|r| r.is_empty() || r.iter().any(|p| !point_valid(p)))
                    {
                        return Err("Invalid publication path".into());
                    }
                    vertices += rings.iter().map(Vec::len).sum::<usize>();
                    clip_polygon_m
                }
                Primitive::Text {
                    position_m,
                    text,
                    height_m,
                    angle_degrees,
                    width_factor,
                    clip_polygon_m,
                    ..
                } => {
                    if !point_valid(position_m)
                        || text.is_empty()
                        || text.len() > 131_072
                        || !height_m.is_finite()
                        || !(1e-8..=1e6).contains(height_m)
                        || !angle_degrees.is_finite()
                        || !width_factor.is_finite()
                        || !(1e-4..=1e4).contains(width_factor)
                    {
                        return Err("Invalid publication text".into());
                    }
                    clip_polygon_m
                }
            };
            if let Some(clip) = clip {
                vertices += clip.len();
                if clip.len() < 3 || clip.iter().any(|p| !point_valid(p)) {
                    return Err("Invalid publication clipping polygon".into());
                }
            }
            if vertices > 2_000_000 {
                return Err("Publication scene exceeds vertex limit".into());
            }
        }
        Ok(())
    }
}
impl SavedView {
    pub fn validate(&self) -> Result<(), String> {
        if self.id == 0 || !name_valid(&self.name) || self.layer_states.len() > 10000 {
            return Err("Invalid saved view".into());
        }
        validate_crop(self.crop_m, self.scale)?;
        self.plan_options.validate()?;
        let ids: BTreeSet<_> = self.layer_states.iter().map(|l| l.id).collect();
        if ids.len() != self.layer_states.len() || self.plan_options.drawing_scale != self.scale {
            return Err("Invalid saved view layer states or scale".into());
        }
        Ok(())
    }
}
impl Document {
    pub fn is_empty(&self) -> bool {
        self.views.is_empty()
            && self.layouts.is_empty()
            && self.sets.is_empty()
            && self.next_id == 1
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.next_id == 0
            || self.views.len() > MAX_RECORDS
            || self.layouts.len() > MAX_RECORDS
            || self.sets.len() > MAX_RECORDS
        {
            return Err("Publication document exceeds capacity".into());
        }
        let mut ids = BTreeSet::new();
        for view in &self.views {
            view.validate()?;
            if !ids.insert(view.id) {
                return Err("Duplicate publication identity".into());
            }
        }
        for layout in &self.layouts {
            if layout.id == 0 || !name_valid(&layout.name) || !ids.insert(layout.id) {
                return Err("Invalid layout or view reference".into());
            }
            match &layout.source {
                None => {
                    if !self.views.iter().any(|v| v.id == layout.view_id) {
                        return Err("Invalid layout or view reference".into());
                    }
                }
                Some(LayoutSource::SavedView { view_id }) => {
                    if layout.view_id != *view_id || !self.views.iter().any(|v| v.id == *view_id) {
                        return Err("Invalid layout or view reference".into());
                    }
                }
                Some(source @ LayoutSource::Viewpoint { .. }) => {
                    if layout.view_id != 0 {
                        return Err("Viewpoint layouts must not reference a saved view".into());
                    }
                    source.validate()?;
                }
                Some(source @ LayoutSource::Schedule { .. }) => {
                    if layout.view_id != 0 {
                        return Err("Schedule layouts must not reference a saved view".into());
                    }
                    source.validate()?;
                }
            }
            layout.snapshot.validate()?;
            validate_fits_a3(&layout.snapshot)?;
        }
        for set in &self.sets {
            if set.id == 0 || !name_valid(&set.name) || !ids.insert(set.id) {
                return Err("Invalid publisher set".into());
            }
            self.validate_layout_ids(&set.layout_ids)?;
        }
        if ids.last().is_some_and(|id| *id >= self.next_id) {
            return Err("Publication identity counter is stale".into());
        }
        Ok(())
    }
    fn validate_layout_ids(&self, ids: &[u64]) -> Result<(), String> {
        if ids.is_empty()
            || ids.len() > MAX_SET_LAYOUTS
            || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
            || ids
                .iter()
                .any(|id| !self.layouts.iter().any(|l| l.id == *id))
        {
            return Err("Publisher set needs distinct existing layout references".into());
        }
        Ok(())
    }
    fn allocate(&mut self) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or("Publication identities exhausted")?;
        Ok(id)
    }
}
pub fn saved_view(project: &Project, id: u64) -> Result<&SavedView, String> {
    project
        .drawings
        .publication
        .views
        .iter()
        .find(|v| v.id == id)
        .ok_or_else(|| "Saved view is missing".into())
}
pub fn layout(project: &Project, id: u64) -> Result<&Layout, String> {
    project
        .drawings
        .publication
        .layouts
        .iter()
        .find(|v| v.id == id)
        .ok_or_else(|| "Layout is missing".into())
}
pub fn publisher_set(project: &Project, id: u64) -> Result<&PublisherSet, String> {
    project
        .drawings
        .publication
        .sets
        .iter()
        .find(|v| v.id == id)
        .ok_or_else(|| "Publisher set is missing".into())
}
impl Layout {
    /// The drawing source this layout captures from: an explicit viewpoint
    /// source, or the historic saved view (view_id).
    pub fn effective_source(&self) -> LayoutSource {
        self.source.clone().unwrap_or(LayoutSource::SavedView {
            view_id: self.view_id,
        })
    }
}
/// Capture the current scene of any layout source (saved view or viewpoint).
pub fn capture_scene(project: &Project, source: &LayoutSource) -> Result<Scene, String> {
    match source {
        LayoutSource::SavedView { view_id } => capture(project, saved_view(project, *view_id)?),
        LayoutSource::Viewpoint { .. } => viewpoint_capture::capture(project, source),
        LayoutSource::Schedule { .. } => schedule_capture::capture(project, source),
    }
}
/// Change-detection fingerprint of any layout source.
pub fn source_fingerprint(project: &Project, source: &LayoutSource) -> Result<String, String> {
    match source {
        LayoutSource::SavedView { view_id } => source_hash(project, saved_view(project, *view_id)?),
        LayoutSource::Viewpoint { .. } => viewpoint_capture::source_hash(project, source),
        LayoutSource::Schedule { .. } => schedule_capture::source_hash(project, source),
    }
}
/// Resolve an edit's optional source: an embedded saved view folds back into
/// view_id; a viewpoint source requires view_id == 0.
fn normalize_layout_source(
    view_id: u64,
    source: &Option<LayoutSource>,
) -> Result<(u64, Option<LayoutSource>), String> {
    match source {
        None => Ok((view_id, None)),
        Some(LayoutSource::SavedView { view_id: v }) => Ok((*v, None)),
        Some(s @ LayoutSource::Viewpoint { .. }) => {
            if view_id != 0 {
                return Err(
                    "Viewpoint layouts must set view_id to 0; pass the viewpoint in source".into(),
                );
            }
            s.validate()?;
            Ok((0, Some(s.clone())))
        }
        Some(s @ LayoutSource::Schedule { .. }) => {
            if view_id != 0 {
                return Err(
                    "Schedule layouts must set view_id to 0; pass the schedule in source".into(),
                );
            }
            s.validate()?;
            Ok((0, Some(s.clone())))
        }
    }
}
pub fn render_layout(project: &Project, layout: &Layout) -> Result<Scene, String> {
    let source = layout.effective_source();
    let mut scene = match layout.update_mode {
        UpdateMode::Automatic => capture_scene(project, &source)?,
        UpdateMode::Manual => layout.snapshot.clone(),
    };
    if layout.update_mode == UpdateMode::Manual {
        match source_fingerprint(project, &source) {
            Ok(current) if current != scene.source_sha256 => scene.warnings.push("Manual layout publishes its saved snapshot; the source has changed and was not refreshed.".into()),
            Err(error) => scene.warnings.push(format!("Manual layout publishes its saved snapshot; current source is unavailable: {error}")),
            _ => {}
        }
    }
    scene.validate()?;
    validate_fits_a3(&scene)?;
    Ok(scene)
}

/// Render a layout and, when explicitly enabled, append the optional
/// two-tier grid dimensions. Default options take the historic path verbatim.
pub fn render_layout_with_options(
    project: &Project,
    layout: &Layout,
    options: &PublicationOptions,
) -> Result<Scene, String> {
    options.validate()?;
    let mut scene = render_layout(project, layout)?;
    if options.auto_grid_dimensions {
        dimensions::append_grid_dimensions(project, layout, &mut scene)?;
        scene.validate()?;
    }
    Ok(scene)
}
fn check_expected<T: Serialize>(value: &T, expected: &str) -> Result<(), String> {
    if hash(value)? != expected {
        return Err("Publication item changed; review the original draft".into());
    }
    Ok(())
}
fn make_view(
    project: &Project,
    id: u64,
    name: String,
    story: u32,
    worksheet: Option<u64>,
    crop_m: [f64; 4],
    scale: u32,
) -> Result<SavedView, String> {
    let mut options = project.plan_options.clone();
    options.active_worksheet = None;
    options.drawing_scale = scale;
    let view = SavedView {
        id,
        name,
        story,
        worksheet,
        crop_m,
        scale,
        plan_options: options,
        layer_states: project
            .layers
            .layers
            .iter()
            .map(|l| LayerState {
                id: l.id,
                visible: l.status.visible,
                locked: l.status.locked,
                solid_3d: l.status.solid_3d,
                group: l.group,
            })
            .collect(),
    };
    view.validate()?;
    capture::validate_source(project, &view)?;
    Ok(view)
}

pub fn apply(project: &Project, edit: &Edit) -> Result<DrawingDocument, String> {
    let mut drawings = project.drawings.clone();
    let d = &mut drawings.publication;
    match edit {
        Edit::CreateView {
            name,
            story,
            worksheet,
            crop_m,
            scale,
        } => {
            let id = d.allocate()?;
            let view = make_view(
                project,
                id,
                name.clone(),
                *story,
                *worksheet,
                *crop_m,
                *scale,
            )?;
            // Validate real visible content now, not only the saved field schema.
            capture(project, &view)?;
            d.views.push(view);
        }
        Edit::UpdateView {
            id,
            expected_sha256,
            name,
            story,
            worksheet,
            crop_m,
            scale,
            use_current_settings,
        } => {
            let old = saved_view(project, *id)?;
            check_expected(old, expected_sha256)?;
            let view = if *use_current_settings {
                make_view(
                    project,
                    *id,
                    name.clone(),
                    *story,
                    *worksheet,
                    *crop_m,
                    *scale,
                )?
            } else {
                let mut view = old.clone();
                view.name = name.clone();
                view.story = *story;
                view.worksheet = *worksheet;
                view.crop_m = *crop_m;
                view.scale = *scale;
                view.plan_options.drawing_scale = *scale;
                view
            };
            capture(project, &view)?;
            *d.views
                .iter_mut()
                .find(|v| v.id == *id)
                .ok_or("Saved view is missing")? = view;
        }
        Edit::CreateLayout {
            name,
            view_id,
            update_mode,
            source,
        } => {
            let (view_id, source) = normalize_layout_source(*view_id, source)?;
            let effective = source
                .clone()
                .unwrap_or(LayoutSource::SavedView { view_id });
            let snapshot = capture_scene(project, &effective)?;
            validate_fits_a3(&snapshot)?;
            let id = d.allocate()?;
            d.layouts.push(Layout {
                id,
                name: name.clone(),
                view_id,
                update_mode: *update_mode,
                snapshot,
                source,
            });
        }
        Edit::UpdateLayout {
            id,
            expected_sha256,
            name,
            view_id,
            update_mode,
            source,
        } => {
            let old = layout(project, *id)?;
            check_expected(old, expected_sha256)?;
            if old.source.is_some() && source.is_none() {
                return Err("Layouts with an explicit source require it on every update".into());
            }
            let (view_id, source) = normalize_layout_source(*view_id, source)?;
            let new_effective = source
                .clone()
                .unwrap_or(LayoutSource::SavedView { view_id });
            let snapshot = if old.effective_source() == new_effective
                && !(old.update_mode == UpdateMode::Automatic && *update_mode == UpdateMode::Manual)
            {
                old.snapshot.clone()
            } else {
                capture_scene(project, &new_effective)?
            };
            validate_fits_a3(&snapshot)?;
            *d.layouts
                .iter_mut()
                .find(|v| v.id == *id)
                .ok_or("Layout is missing")? = Layout {
                id: *id,
                name: name.clone(),
                view_id,
                update_mode: *update_mode,
                snapshot,
                source,
            };
        }
        Edit::RefreshLayout {
            id,
            expected_sha256,
        } => {
            let old = layout(project, *id)?;
            check_expected(old, expected_sha256)?;
            let snapshot = capture_scene(project, &old.effective_source())?;
            validate_fits_a3(&snapshot)?;
            d.layouts
                .iter_mut()
                .find(|v| v.id == *id)
                .ok_or("Layout is missing")?
                .snapshot = snapshot;
        }
        Edit::CreateSet { name, layout_ids } => {
            d.validate_layout_ids(layout_ids)?;
            let id = d.allocate()?;
            d.sets.push(PublisherSet {
                id,
                name: name.clone(),
                layout_ids: layout_ids.clone(),
            });
        }
        Edit::UpdateSet {
            id,
            expected_sha256,
            name,
            layout_ids,
        } => {
            check_expected(publisher_set(project, *id)?, expected_sha256)?;
            d.validate_layout_ids(layout_ids)?;
            *d.sets
                .iter_mut()
                .find(|v| v.id == *id)
                .ok_or("Publisher set is missing")? = PublisherSet {
                id: *id,
                name: name.clone(),
                layout_ids: layout_ids.clone(),
            };
        }
        Edit::Rename {
            kind,
            id,
            expected_sha256,
            name,
        } => match kind {
            ItemKind::View => {
                check_expected(saved_view(project, *id)?, expected_sha256)?;
                d.views.iter_mut().find(|v| v.id == *id).unwrap().name = name.clone();
            }
            ItemKind::Layout => {
                check_expected(layout(project, *id)?, expected_sha256)?;
                d.layouts.iter_mut().find(|v| v.id == *id).unwrap().name = name.clone();
            }
            ItemKind::Set => {
                check_expected(publisher_set(project, *id)?, expected_sha256)?;
                d.sets.iter_mut().find(|v| v.id == *id).unwrap().name = name.clone();
            }
        },
        Edit::Delete {
            kind,
            id,
            expected_sha256,
        } => match kind {
            ItemKind::View => {
                check_expected(saved_view(project, *id)?, expected_sha256)?;
                if d.layouts.iter().any(|l| l.view_id == *id) {
                    return Err("Saved view is referenced by a layout".into());
                }
                d.views.retain(|v| v.id != *id);
            }
            ItemKind::Layout => {
                check_expected(layout(project, *id)?, expected_sha256)?;
                if d.sets.iter().any(|s| s.layout_ids.contains(id)) {
                    return Err("Layout is referenced by a publisher set".into());
                }
                d.layouts.retain(|v| v.id != *id);
            }
            ItemKind::Set => {
                check_expected(publisher_set(project, *id)?, expected_sha256)?;
                d.sets.retain(|v| v.id != *id);
            }
        },
    }
    d.validate()?;
    if drawings == project.drawings {
        return Err("Publication edit is unchanged".into());
    }
    Ok(drawings)
}

pub fn query(project: &Project) -> Value {
    let d = &project.drawings.publication;
    let views: Vec<_> = d.views.iter().map(|v| {
        let source = source_hash(project, v);
        json!({"view":v,"expected_sha256":hash(v).ok(),"status":if source.is_ok(){"available"}else{"missing"},"source_sha256":source.as_ref().ok(),"error":source.err()})
    }).collect();
    let layouts: Vec<_> = d.layouts.iter().map(|l| {
        let source = l.effective_source();
        let current = source_fingerprint(project, &source);
        let status = match &current { Err(_)=>"missing",Ok(h) if *h==l.snapshot.source_sha256=>"current",_=>"stale" };
        json!({"layout":{"id":l.id,"name":l.name,"view_id":l.view_id,"update_mode":l.update_mode,"source":l.source},"snapshot":{"source_sha256":l.snapshot.source_sha256,"crop_m":l.snapshot.crop_m,"scale":l.snapshot.scale,"primitive_count":l.snapshot.primitives.len(),"warnings":l.snapshot.warnings},"expected_sha256":hash(l).ok(),"status":status,"current_source_sha256":current.as_ref().ok(),"error":current.err(),"publication_behavior":if l.update_mode==UpdateMode::Automatic{"capture_current_source"}else{"publish_saved_snapshot"}})
    }).collect();
    let sets: Vec<_> = d
        .sets
        .iter()
        .map(|s| json!({"set":s,"expected_sha256":hash(s).ok()}))
        .collect();
    json!({"version":1,"units":{"scene":"m","paper":"mm","angle":"degrees"},"page_mm":PAGE_MM,"margin_mm":MARGIN_MM,"views":views,"layouts":layouts,"sets":sets,"scope":"saved plan views, engineering viewpoints (section, elevation, interior elevation, detail, 3D document) and live model schedules (paginated 1:1 vector tables) as A3 landscape layout sources; single drawing per layout; ordered PDF publisher sets; manual layouts keep snapshots and report stale sources; no master layouts, cloning or revision management"})
}

#[cfg(test)]
mod tests;
