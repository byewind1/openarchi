mod annotation_ui;
mod grid_element_ui;
mod morph_ui;
mod spline_ui;
#[cfg(test)]
use crate::layers::ARCHICAD_LAYER;
use crate::{
    cursor::CursorFeedback,
    editor::{Editor, MarqueeArea, MarqueeGeometry, MarqueeScope, Tool},
    geometry::{self, Camera, SnapKind},
    localization::UiLanguage,
    model::{Element, Material, OpeningDefaults, OpeningKind, Point, Project, Shape, Story},
    render::SceneRenderer,
    storage,
    view_settings::{
        DimensionStyle, GraphicOverrides, ModelViewOptions, ORIENTATION_PRESETS,
        PartialStructureDisplay, PenSet, PlanOptions, RenovationFilter, RenovationStatus,
        SCALE_PRESETS, ZOOM_PRESETS,
    },
    wall::{StructuralFunction, WallChoice, WallGeometryMethod, WallSettings},
    wall_ui::{
        WallDialogAction, WallSettingsDialog, WallSettingsDraft, localized_error, top_link_label,
    },
};
use eframe::egui::{self, *};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[cfg(not(test))]
pub(super) fn block_on_dialog_future<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context as TaskContext, Poll, Wake, Waker};
    struct DialogWaker(std::thread::Thread);
    impl Wake for DialogWaker {
        fn wake(self: std::sync::Arc<Self>) {
            self.0.unpark();
        }
    }
    let mut future = std::pin::pin!(future);
    let waker = Waker::from(std::sync::Arc::new(DialogWaker(std::thread::current())));
    let mut task_ctx = TaskContext::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut task_ctx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

mod ai_workspace_ui;
mod audit_ui;
mod automation_ui;
mod beam_ui;
mod cad_ui;
mod camera_ui;
mod canvas_selection;
mod cloud_drawing;
mod column_ui;
mod compact_ui;
mod comparison_3d_ui;
mod context_menu_ui;
mod cutaway_ui;
mod design_process_ui;
mod design_review_ui;
mod diagram_ui;
mod dialogs;
mod drafting_ui;
mod drag_tracker;
mod drawing_input;
mod drawing_preview;
mod drawings_ui;
mod edit_menu;
mod edit_shortcuts;
mod evidence_ui;
mod external_content;
mod external_display_order;
mod figure_ui;
mod file_io;
mod gsm_ui;
mod ifc_import_ui;
mod info_box;
mod input_origins;
mod inspector;
mod interop_menu;
mod layers_ui;
mod mass_edge_ui;
mod mass_edit_ui;
mod mass_push_pull_ui;
mod mass_spaces_ui;
mod mass_surface_ui;
mod mcp_settings;
mod measurement_ui;
#[cfg(test)]
mod measurement_ui_tests;
mod menu_ui;
mod model_view;
#[cfg(target_os = "macos")]
mod native_menu;
mod navigator_icons;
mod object_research_ui;
mod object_task_ui;
mod opening_ui;
mod parametric_ui;
mod personal_shortcuts;
mod plan;
mod plugins_ui;
mod program_ui;
mod project_conditions_ui;
mod project_sources_ui;
mod publication_ui;
mod receipt_ui;
mod runtime_metrics;
mod schedule_ui;
mod script_ui;
mod selection_settings_ui;
mod skp_import_ui;
mod story_ui;
mod toolbox_creation_ui;
mod viewpoint_ui;
mod viewport_navigation;
mod worksheet_ui;
use project_conditions_ui::{ConditionsGroup, ProjectConditionsUi};
mod checks_ui;
#[cfg(test)]
mod creation_performance_tests;
#[cfg(test)]
mod gsm_navigation_tests;
#[cfg(test)]
mod object_library_entry_tests;
mod quick_options;
mod report_ui;
mod reshape_ui;
mod roof_ui;
mod rule_register_ui;
mod rules_ui;
mod shell;
mod site_ui;
mod slab_ui;
mod solar_ui;
mod source_review_ui;
mod surface_attributes_ui;
mod surface_picker_ui;
pub(crate) mod surfaces_ui;
mod terrain_ui;
pub(crate) mod theme;
#[cfg(test)]
mod ui_tests;
mod wall_node_ui;
mod workbench_ui;
mod workspace_ui;
mod zones_ui;

// Screen coordinates are the only 2D precision narrowing boundary.
fn pos2(x: impl Into<f64>, y: impl Into<f64>) -> Pos2 {
    egui::pos2(x.into() as f32, y.into() as f32)
}
fn vec2(x: impl Into<f64>, y: impl Into<f64>) -> Vec2 {
    egui::vec2(x.into() as f32, y.into() as f32)
}

const INK: Color32 = theme::INK;
const MUTED: Color32 = theme::MUTED;
const ACCENT: Color32 = theme::ACCENT;
const PAPER: Color32 = theme::PAPER;
const CHROME: Color32 = theme::CHROME;
const PANEL: Color32 = theme::PANEL;
const PANEL_ALT: Color32 = theme::PANEL_ALT;
const LINE: Color32 = theme::BORDER;
// Archicad 29 wall-selection appearance, sampled from the running INT build:
// pale green fill, dark green outline, a pure-blue reference line and black
// square reference-line handles. OpenArchi paints these with its own code.
const WALL_SELECTION_FILL: Color32 = Color32::from_rgb(195, 213, 155);
const WALL_SELECTION_OUTLINE: Color32 = Color32::from_rgb(0, 102, 0);
const WALL_REFERENCE_LINE: Color32 = Color32::from_rgb(0, 0, 245);
const WALL_REFERENCE_LINE_WIDTH: f32 = 2.5;
const WALL_REFERENCE_HANDLE_SIZE: f32 = 6.0;

/// Paint the selected wall's reference line and its two square handles.
/// Kept independent of project state so other plan views and tests can reuse
/// the same Archicad 29-inspired selection treatment.
fn paint_selected_wall_baseline(painter: &Painter, start: Pos2, end: Pos2) {
    painter.line_segment(
        [start, end],
        Stroke::new(WALL_REFERENCE_LINE_WIDTH, WALL_REFERENCE_LINE),
    );
    for handle in [start, end] {
        painter.rect_filled(
            Rect::from_center_size(handle, Vec2::splat(WALL_REFERENCE_HANDLE_SIZE)),
            0.0,
            Color32::BLACK,
        );
    }
}

fn rectangle_wall_segments(a: Point, b: Point) -> Vec<(Point, Point)> {
    let min = Point::new(a.x.min(b.x), a.y.min(b.y));
    let max = Point::new(a.x.max(b.x), a.y.max(b.y));
    let corners = [min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)];
    (0..4)
        .map(|index| (corners[index], corners[(index + 1) % 4]))
        .collect()
}

/// File name for the window title: strips a trailing `.json` and the
/// `.openarchi` marker before it (`院子.openarchi.json` → `院子`).
fn file_display_name(path: &str) -> Option<String> {
    let raw = std::path::Path::new(path).file_name()?.to_str()?;
    let name = raw.strip_suffix(".json").unwrap_or(raw);
    let name = name.strip_suffix(".openarchi").unwrap_or(name);
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum View {
    Figure(u64),
    Plan,
    Split,
    Model,
}
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Properties,
    Library,
    Assistant,
}
#[derive(Clone, Copy, PartialEq)]
enum NavigatorView {
    ProjectMap,
    ViewMap,
    LayoutBook,
    Publisher,
}
#[derive(Clone, Copy, PartialEq)]
enum FileAction {
    Save,
    Open,
    New,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlanOptionKind {
    FloorPlanCut,
    PenSets,
    PartialStructure,
    ModelView,
    GraphicOverrides,
    Renovation,
    Dimensions,
    DesignOptions,
    Scale,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WallEditCommand {
    MoveNode,
    Move,
}
#[derive(Clone, Copy, Debug, PartialEq)]
struct WallSnap {
    element_id: u64,
    point: Point,
}
#[derive(Clone, Debug)]
struct WallEdit {
    element_id: u64,
    /// Bound when the palette first runs; the other split pane must not render it.
    model_canvas: Option<bool>,
    /// `0` is the reference-line start, `1` is its end. `None` means the whole
    /// line was grabbed rather than one of its handles.
    node: Option<usize>,
    command: WallEditCommand,
    palette_at: Pos2,
    insert_anchor: Point,
    elevation: Option<f64>,
    drag: Option<(Project, Point)>,
    snap: Option<WallSnap>,
    error: String,
}
#[derive(Clone, Debug)]
struct InfoBoxWallState {
    element_id: u64,
    draft: WallSettingsDraft,
    dirty: bool,
    error: String,
}
#[derive(Clone, Debug)]
struct InfoBoxWallToolState {
    draft: WallSettingsDraft,
    dirty: bool,
    error: String,
}
#[derive(Clone, Debug)]
struct InfoBoxConceptMassState {
    element_id: u64,
    height: f64,
    bottom_offset: f64,
    dirty: bool,
    error: String,
}
#[derive(Clone, Debug)]
struct InfoBoxOpeningState {
    joinery: crate::opening_joinery::OpeningJoinery,
    element_id: u64,
    host_wall: u64,
    kind: OpeningKind,
    width: f64,
    height: f64,
    sill: f64,
    offset: f64,
    dirty: bool,
    error: String,
}
#[derive(Clone, Debug)]
struct InfoBoxOpeningToolState {
    joinery: crate::opening_joinery::OpeningJoinery,
    kind: OpeningKind,
    defaults: OpeningDefaults,
    dirty: bool,
    error: String,
}
pub struct AtelierApp {
    ai_workspace: ai_workspace_ui::AiWorkspaceUi,
    automation_window: bool,
    script_preview_id: Option<String>,
    mcp_settings: mcp_settings::McpSettings,
    audit_ui: audit_ui::AuditUi,
    story_ui: story_ui::StoryUi,
    process_ui: design_process_ui::ProcessUi,
    review_ui: design_review_ui::ReviewUi,
    research_ui: object_research_ui::ObjectResearchUi,
    zone_analysis_open: bool,
    zone_analysis_cache: Option<(
        u64,
        u64,
        u32,
        crate::view_settings::DesignOptionScope,
        Result<crate::zones::analysis::SpaceAnalysis, String>,
    )>,
    automation_feedback: String,
    #[cfg(unix)]
    automation: Option<crate::automation_ipc::Endpoint>,
    drawings_ui: drawings_ui::DrawingsUi,
    schedule_ui: schedule_ui::ScheduleUi,
    publication_ui: publication_ui::PublicationUi,
    cad_ui: cad_ui::CadUi,
    drafting_ui: drafting_ui::DraftingUi,
    element_creation: Option<toolbox_creation_ui::ElementCreationDraft>,
    mass_spaces_ui: mass_spaces_ui::MassSpaceUi,
    reference_ui: external_content::ReferenceUi,
    cloud_drawing: cloud_drawing::CloudDrawingUi,
    pub host: crate::application_host::ApplicationHost,
    measurement_ui: measurement_ui::MeasurementUi,
    workbench: workbench_ui::WorkbenchUi,
    /// Plan-design UI density; production defaults to Simplified, tests to Full.
    workspace_mode: crate::workbench::WorkspaceMode,
    /// Interactive 3D Zone display mode (`Hidden` by default).
    zone_3d_display: crate::view_settings::Zone3dDisplayMode,
    plugins_ui: plugins_ui::PluginUi,
    source_ui: project_sources_ui::ProjectSourcesUi,
    ifc_import: ifc_import_ui::IfcImportUi,
    skp_import: skp_import_ui::SkpImportUi,
    project_conditions_ui: ProjectConditionsUi,
    program_ui: program_ui::ProgramUi,
    evidence_ui: evidence_ui::EvidenceUi,
    rules_ui: rules_ui::RulesUi,
    checks_ui: checks_ui::ChecksUi,
    terrain_ui: terrain_ui::TerrainUi,
    site_dialog: Option<site_ui::SiteDialog>,
    renderer: Option<SceneRenderer>,
    camera: Camera,
    navigation: viewport_navigation::Navigation,
    view: View,
    tab: Tab,
    preview_tool: Option<String>,
    preview_element_id: String,
    preview_layer: String,
    preview_offset: f64,
    navigator_view: NavigatorView,
    navigator_search: String,
    plan_center: Point,
    plan_scale: f64,
    split: f64,
    show_left: bool,
    show_right: bool,
    standard_toolbar_visible: bool,
    edit_toolbar_visible: bool,
    quick_options_visible: bool,
    quick_options_palette_visible: bool,
    plan_option_dialog: Option<PlanOptionKind>,
    plan_dialog_options: PlanOptions,
    orientation_pick_active: bool,
    orientation_pick_start: Option<Point>,
    design_option_new_name: String,
    saved_zooms: Vec<(String, f64)>,
    guide_ui: GuideUi,
    grid_dialog: Option<crate::grids::GridSettings>,
    grid_dialog_error: String,
    grid_dialog_just_opened: bool,
    grid_preview_zoom: f64,
    rotated_grid_tool: Option<RotatedGridTool>,
    trace: crate::trace::TraceState,
    trace_view: crate::trace_document::TraceView,
    groups_enabled: bool,
    cutaway_ui: cutaway_ui::CutawayUi,
    runtime_metrics: Option<runtime_metrics::RuntimeMetrics>,
    select_sub_elements: bool,
    select_locked_elements: bool,
    all_stories: bool,
    marquee_geometry: MarqueeGeometry,
    marquee_scope: MarqueeScope,
    marquee_outside: bool,
    show_marquee_3d: bool,
    marquee_points: Vec<Point>,
    marquee_preview: Option<(Point, Point)>,
    marquee_dx: f64,
    marquee_dy: f64,
    marquee_height: f64,
    marquee_3d_preview: Option<(Pos2, Pos2)>,
    marquee_3d_points: Vec<Pos2>,
    marquee_3d_cursor: Option<Pos2>,
    canvas_selection_box: Option<canvas_selection::SelectionBox>,
    canvas_pick: canvas_selection::CanvasPickState,
    polygon_creation_length: f64,
    polygon_creation_angle: f64,
    tracker_a: f64,
    tracker_b: f64,
    tracker_locked: bool,
    drawing_ime_composing: bool,
    user_origin_gesture: bool,
    hover_point: Point,
    draft: Option<Element>,
    mass_parameters: Option<mass_edit_ui::MassParameters>,
    mass_push_pull: mass_push_pull_ui::MassPushPull,
    mass_surface: mass_surface_ui::MassSurfaceEdit,
    mass_panel_input: mass_edit_ui::MassPanelInput,
    draft_id: Option<u64>,
    /// Model element from which the inspector draft was created. Track the
    /// element itself so unrelated document edits preserve pending fields.
    draft_source: Option<Element>,
    element_settings: Option<Element>,
    element_settings_sections: dialogs::ElementSettingsSections,
    element_settings_semantic_key: String,
    element_settings_scope: String,
    selection_settings: Option<crate::element_settings::SelectionSettings>,
    select_all_window: Option<selection_settings_ui::SelectionWindow>,
    element_settings_error: String,
    design_brief_cache: Option<(
        (u64, u64, Option<String>, usize),
        openarchi_core::design_brief::DesignBrief,
    )>,
    #[cfg(test)]
    design_brief_compute_count: usize,
    branch_manager_open: bool,
    branch_confirm_switch: Option<openarchi_core::application_host::BranchTarget>,
    branch_confirm_discard: Option<String>,
    branch_diff_view: Option<(String, openarchi_core::branch_store::BranchLiveDiff)>,
    branch_new_name: String,
    branch_error: String,
    control_pack_job: Option<
        std::sync::mpsc::Receiver<
            Result<
                openarchi_core::control_pack::ControlPackResult,
                openarchi_core::control_pack::ControlPackError,
            >,
        >,
    >,
    control_pack_status: Option<String>,
    last_canvas_aspect: f64,
    wall_settings_dialog: Option<WallSettingsDialog>,
    layer_settings: Option<crate::app::layers_ui::LayerSettingsState>,
    surface_attributes: Option<crate::app::surface_attributes_ui::SurfaceAttributesState>,
    info_box_visible: bool,
    info_box_wall: Option<InfoBoxWallState>,
    info_box_wall_tool: Option<InfoBoxWallToolState>,
    info_box_opening: Option<InfoBoxOpeningState>,
    info_box_opening_tool: Option<InfoBoxOpeningToolState>,
    info_box_concept_mass: Option<InfoBoxConceptMassState>,
    opening_resize: Option<opening_ui::OpeningResize>,
    stair_settings_open: bool,
    stair_settings_draft: crate::stairs::StairSpec,
    stair_settings_error: String,
    edit_dialog: Option<edit_menu::EditDialog>,
    pointer_drag: Option<edit_menu::PointerDrag>,
    reshape_session: Option<reshape_ui::ReshapeSession>,
    trim_shortcut_gesture: bool,
    clipboard_write_pending: bool,
    command_dialog: Option<String>,
    command_dialog_tab: usize,
    command_dialog_name: String,
    command_dialog_number: f64,
    command_dialog_enabled: bool,
    command_dialog_method: String,
    command_dialog_reference: String,
    command_dialog_representation: String,
    command_dialog_classification: String,
    drag: Option<(Project, Point, Vec<u64>)>,
    wall_edit: Option<WallEdit>,
    wall_insert: Option<wall_node_ui::WallInsert>,
    wall_edit_palette_rect: Option<Rect>,
    file_action: Option<FileAction>,
    project_open: file_io::ProjectOpenUi,
    /// File-dialog input only; failed or cancelled operations never rebind `path`.
    file_dialog_path: Option<String>,
    path: String,
    /// True once a project file has actually been opened or saved at `path`;
    /// until then the window title shows the localized "Untitled" even though
    /// `path` already carries a suggested location.
    path_confirmed: bool,
    file_baseline: Option<(PathBuf, storage::FileVersion)>,
    /// Last window title sent to the viewport; kept to avoid redundant
    /// `ViewportCommand::Title` messages every frame.
    sent_title: String,
    /// In-window egui menu strip. Hidden on macOS, where the menus live in the
    /// native system menu bar; headless UI tests force it back on to keep
    /// exercising the egui menu path shared with Windows/Linux.
    in_window_menus: bool,
    /// Native menu bar sync (macOS only). Enabled for the real app entry
    /// point, off for headless tests built through `from_renderer`.
    native_menu_enabled: bool,
    file_error: String,
    library_search: String,
    gsm_ui: gsm_ui::GsmUi,
    assistant_input: String,
    messages: Vec<(bool, String)>,
    help: bool,
    gpu_name: String,
    language: UiLanguage,
    close_prompt: bool,
    close_error: String,
    allow_close: bool,
    recovery_slot: Option<crate::recovery::RecoverySlot>,
    recovery_open: bool,
    recovery_candidates: Vec<crate::recovery::RecoveryCandidate>,
    recovery_choice: Option<usize>,
    recovery_error: String,
    last_recovery_save: Option<Instant>,
    last_recovery_revision: Option<u64>,
    recovery_write: Option<file_io::RecoveryWrite>,
    /// AC29-style parameter transfer: one-shot eyedropper/syringe modes and
    /// the Element Transfer Settings working copy.
    pick_armed: bool,
    inject_armed: bool,
    transfer_dialog: Option<crate::transfer::TransferSettings>,
    /// Element under the pointer while a transfer cursor is active; the
    /// active view recomputes it every frame and paints the hover highlight.
    transfer_hover: Option<u64>,
    /// Transfer cursor drawn this frame: glyph kind, primed state and the
    /// pointer position it is painted at. Recomputed every frame.
    transfer_cursor: Option<(
        crate::transfer_cursor::TransferCursor,
        bool,
        eframe::egui::Pos2,
    )>,
}
#[cfg(test)]
pub(crate) fn runtime_temp_dir(kind: &str) -> PathBuf {
    crate::runtime_temp::runtime_dir(kind)
}

impl AtelierApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::runtime_temp::sweep_runtime_temp_on_startup("desktop");
        Self::style(&cc.egui_ctx);
        let gpu_name = cc
            .wgpu_render_state
            .as_ref()
            .map(|s| {
                let a = s.adapter.get_info();
                format!("{} · {:?}", a.name, a.backend)
            })
            .unwrap_or_else(|| "GPU unavailable".into());
        let renderer = cc.wgpu_render_state.clone().map(SceneRenderer::new);
        let mut app = Self::from_renderer(renderer, gpu_name);
        app.start_blank_document();
        #[cfg(unix)]
        if let Some(endpoint) = &mut app.automation {
            let ctx = cc.egui_ctx.clone();
            endpoint.set_wake(move || ctx.request_repaint());
        }
        app.language = UiLanguage::load_preference();
        app.native_menu_enabled = cfg!(target_os = "macos");
        // The window title is the document name (file name, or the localized
        // "Untitled"), never the software name; see `document_title`.
        app.sent_title = app.document_title();
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Title(app.sent_title.clone()));
        if let Some(config) = crate::platform::config_dir() {
            app.project_open.initialize(&config);
            app.initialize_recovery(&config);
            app.initialize_work_mode(&config);
            app.initialize_source_connections(&config);
            app.initialize_cad_import_preferences(&config);
            if let Err(error) = app.host.configure_plugins(&config) {
                app.plugins_ui.error = error;
            }
            #[cfg(unix)]
            if let Some(jobs) = &mut app.host.jobs {
                jobs.require_process_worker();
                match std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|path| jobs.use_process_worker(&path))
                {
                    Ok(()) => {}
                    Err(error) => app.plugins_ui.error = error,
                }
            }
            let directory = std::env::var_os("OPENARCHI_AUTOMATION_JOURNAL_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| config.join("automation-journal"));
            if let Err(error) = app.host.configure_operation_journal(Some(directory)) {
                app.process_ui.error = error;
            }
        }
        app.gsm_start_local_assets();
        app.initialize_mcp_settings(&cc.egui_ctx);
        app.sent_title = app.document_title();
        cc.egui_ctx
            .send_viewport_cmd(egui::ViewportCommand::Title(app.sent_title.clone()));
        // Production default: manual editing in the simplified workspace unless
        // the saved work-mode.json explicitly recorded AI collaboration.
        app.ai_workspace.enabled = app.workbench.environment.ai_collaboration.unwrap_or(false);
        app.workspace_mode = app.workbench.environment.workspace_mode;
        app.apply_startup_view_preferences();
        app
    }
    /// Startup view preferences are not a user edit; keep the blank baseline clean.
    fn apply_startup_view_preferences(&mut self) {
        self.zone_3d_display = self.workbench.environment.zone_3d_display;
        self.host
            .document
            .editor
            .project
            .plan_options
            .zone_3d_display = self.zone_3d_display;
        let startup_blank = !self.path_confirmed
            && self.path.is_empty()
            && !self.recovery_open
            && self.host.document.editor.project.elements.is_empty()
            && !self.host.document.editor.recovered_unsaved;
        if startup_blank {
            self.host.document.editor.mark_saved();
        }
    }
    /// Desktop startup always opens an empty, unsaved document.
    fn start_blank_document(&mut self) {
        self.host.document.editor = Editor::new(Project::default());
        self.path.clear();
        self.view = View::Model;
        self.fit();
    }
    fn from_renderer(renderer: Option<SceneRenderer>, gpu_name: String) -> Self {
        let directory = std::env::current_dir()
            .ok()
            .filter(|p| p.parent().is_some())
            .unwrap_or_else(|| crate::platform::documents_dir().unwrap_or_else(std::env::temp_dir));
        let mut host = crate::application_host::ApplicationHost::new(Project::demo());
        #[cfg(unix)]
        let automation = std::env::var_os("OPENARCHI_AUTOMATION_SOCKET").and_then(|path| {
            let directory = std::env::var_os("OPENARCHI_AUTOMATION_JOURNAL_DIR")
                .map(std::path::PathBuf::from)
                .or_else(|| crate::platform::config_dir().map(|p| p.join("automation-journal")));
            let enabled = std::env::var("OPENARCHI_AUTOMATION_WRITE").as_deref() == Ok("1");
            match crate::automation_ipc::Endpoint::bind_for_host(
                path.into(),
                enabled,
                directory,
                &mut host,
            ) {
                Ok(endpoint) => Some(endpoint),
                Err(error) => {
                    eprintln!("OpenArchi automation disabled: {error}");
                    None
                }
            }
        });
        Self {
            automation_window: false, script_preview_id: None,
            ai_workspace: Default::default(),
            mcp_settings: Default::default(),
            audit_ui: Default::default(),
            story_ui: Default::default(),
            process_ui: Default::default(),
            review_ui: Default::default(),
            research_ui: Default::default(),
            zone_analysis_open:false,
            zone_analysis_cache:None,
            automation_feedback: String::new(),
            #[cfg(unix)]
            automation,
            drawings_ui: Default::default(),
            publication_ui: Default::default(),
            cad_ui: Default::default(),
            drafting_ui: Default::default(),
            element_creation: None,
            mass_spaces_ui: Default::default(),
            reference_ui: Default::default(),
            cloud_drawing: Default::default(),
            host, measurement_ui: Default::default(), plugins_ui: Default::default(), workbench: Default::default(), workspace_mode: crate::workbench::WorkspaceMode::Full, zone_3d_display: crate::view_settings::Zone3dDisplayMode::Hidden, source_ui: Default::default(), ifc_import: Default::default(), skp_import: Default::default(), project_conditions_ui: Default::default(), program_ui: Default::default(), evidence_ui: Default::default(), rules_ui: Default::default(), checks_ui: Default::default(), terrain_ui: Default::default(), site_dialog: None, renderer, camera: Camera::default(), navigation: Default::default(),
            view: View::Plan, tab: Tab::Properties, preview_tool: None,
            preview_element_id: "OA-001".into(), preview_layer: "03 Plans - Preliminary".into(),
            preview_offset: 0.,
            navigator_view: NavigatorView::ProjectMap,
            navigator_search: String::new(), plan_center: Point::new(6.,3.),
            plan_scale: 40., split: 0.53, show_left: true, show_right: true,
            standard_toolbar_visible: true,
            edit_toolbar_visible: true,
            quick_options_visible: true,
            quick_options_palette_visible: false,
            plan_option_dialog: None,
            plan_dialog_options: PlanOptions::default(),
            orientation_pick_active: false,
            orientation_pick_start: None,
            design_option_new_name: String::new(),
            saved_zooms: Vec::new(),
            guide_ui: GuideUi::default(), grid_dialog: None, grid_dialog_error: String::new(),
            grid_dialog_just_opened: false,
            grid_preview_zoom: 25., rotated_grid_tool: None, trace: Default::default(), trace_view: Default::default(),
            groups_enabled: true, cutaway_ui: Default::default(), runtime_metrics: runtime_metrics::RuntimeMetrics::from_env(), select_sub_elements: false,
            select_locked_elements: false, all_stories: true,
            marquee_geometry: MarqueeGeometry::Rectangle, marquee_scope: MarqueeScope::CurrentStory,
            marquee_outside: false, show_marquee_3d: false, marquee_points: Vec::new(), marquee_preview: None,
            marquee_dx: 1., marquee_dy: 0.,
            marquee_height: 3., marquee_3d_preview: None,
            marquee_3d_points: Vec::new(), marquee_3d_cursor: None,
            canvas_selection_box: None,
            canvas_pick: Default::default(),
            polygon_creation_length: 4., polygon_creation_angle: 0.,
            tracker_a: 4., tracker_b: 0., tracker_locked: false, drawing_ime_composing: false, user_origin_gesture: false, hover_point: Point::default(),
            draft: None, mass_parameters: None, schedule_ui: Default::default(), mass_push_pull: Default::default(), mass_surface: Default::default(), mass_panel_input: Default::default(), draft_id: None, draft_source: None, element_settings: None, element_settings_sections: Default::default(), element_settings_semantic_key: String::new(), element_settings_scope: String::new(), selection_settings: None, select_all_window: None, element_settings_error: String::new(),
            design_brief_cache: None,
            #[cfg(test)]
            design_brief_compute_count: 0,
            branch_manager_open: false,
            branch_confirm_switch: None,
            branch_confirm_discard: None,
            branch_diff_view: None,
            branch_new_name: String::new(),
            branch_error: String::new(),
            control_pack_job: None,
            control_pack_status: None,
            last_canvas_aspect: 16.0 / 9.0,
            wall_settings_dialog: None,
            layer_settings: None,
            surface_attributes: None,
            info_box_visible: true,
            info_box_wall: None,
            info_box_wall_tool: None,
            info_box_opening: None,
            info_box_opening_tool: None,
            info_box_concept_mass: None,
            opening_resize: None,
            stair_settings_open: false, stair_settings_draft: crate::stairs::StairSpec::default(), stair_settings_error: String::new(),
            clipboard_write_pending: false, edit_dialog: None, pointer_drag: None, reshape_session: None, trim_shortcut_gesture: false, command_dialog: None, command_dialog_tab: 0, command_dialog_name: String::new(),
            command_dialog_number: 1., command_dialog_enabled: true,
            command_dialog_method: "Default".into(), command_dialog_reference: "Center".into(),
            command_dialog_representation: "By Element".into(), command_dialog_classification: "Not assigned".into(),
            drag: None, wall_edit: None, wall_insert: None, wall_edit_palette_rect: None, file_action: None, project_open: Default::default(), file_dialog_path: None,
            path: directory.join("courtyard.openarchi.json").display().to_string(),
            path_confirmed: false,
            file_baseline: None,
            sent_title: String::new(),
            in_window_menus: !cfg!(target_os = "macos"),
            native_menu_enabled: false,
            file_error: String::new(), library_search: String::new(), gsm_ui:Default::default(), assistant_input: String::new(),
            messages: vec![(false, "Your design companion\n\nAsk for a project summary, quantities, or a model check. This demo runs local rules; no AI service is connected.".into())],
            help: false, gpu_name, language: UiLanguage::English,
            close_prompt: false, close_error: String::new(), allow_close: false,
            recovery_slot: None, recovery_open: false,
            recovery_candidates: Vec::new(), recovery_choice: None,
            recovery_error: String::new(), last_recovery_save: None,
            last_recovery_revision: None,
            recovery_write: None,
            pick_armed: false, inject_armed: false, transfer_dialog: None, transfer_hover: None, transfer_cursor: None,
        }
    }

    /// Document name shown in the native window title: the file name without
    /// the `.openarchi.json` extension pair, or localized "Untitled" until a
    /// file has actually been opened or saved.
    fn document_title(&self) -> String {
        if self.path_confirmed {
            file_display_name(self.path.trim())
                .unwrap_or_else(|| self.language.translate("Untitled").to_owned())
        } else {
            self.language.translate("Untitled").to_owned()
        }
    }
    fn sync_window_title(&mut self, ctx: &Context) {
        let title = self.document_title();
        if title != self.sent_title {
            self.sent_title = title.clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }
    #[cfg(target_os = "macos")]
    fn sync_native_menu(&mut self, ctx: &Context) {
        if self.native_menu_enabled {
            native_menu::sync(self, ctx);
        }
    }
    fn style(ctx: &Context) {
        Self::install_cjk_fallback(ctx);
        let mut s = Style {
            visuals: Visuals::dark(),
            ..Default::default()
        };
        s.visuals.panel_fill = theme::PANEL;
        s.visuals.window_fill = theme::PANEL_ALT;
        s.visuals.window_stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::BORDER);
        s.visuals.extreme_bg_color = theme::SURFACE_INPUT;
        s.visuals.faint_bg_color = theme::CHROME;
        // Keep `override_text_color = None` so disabled widgets visibly dim
        // instead of rendering identical to active controls.
        s.visuals.override_text_color = None;
        s.visuals.selection.bg_fill = theme::SELECTED_BG;
        s.visuals.selection.stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::ACCENT_BRIGHT);
        s.visuals.widgets.noninteractive.bg_fill = theme::PANEL;
        s.visuals.widgets.noninteractive.weak_bg_fill = theme::PANEL;
        s.visuals.widgets.noninteractive.bg_stroke =
            Stroke::new(theme::STROKE_HAIRLINE, theme::BORDER_SUBTLE);
        s.visuals.widgets.noninteractive.fg_stroke =
            Stroke::new(theme::STROKE_HAIRLINE, theme::INK);
        s.visuals.widgets.inactive.bg_fill = theme::PANEL_ALT;
        s.visuals.widgets.inactive.weak_bg_fill = theme::PANEL;
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::BORDER);
        s.visuals.widgets.inactive.fg_stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::INK);
        s.visuals.widgets.hovered.bg_fill = theme::HOVER_BG;
        s.visuals.widgets.hovered.weak_bg_fill = theme::HOVER_BG;
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::ACCENT);
        s.visuals.widgets.hovered.fg_stroke = Stroke::new(theme::STROKE_HAIRLINE, Color32::WHITE);
        s.visuals.widgets.active.bg_fill = theme::ACTIVE_BG;
        s.visuals.widgets.active.weak_bg_fill = theme::ACTIVE_BG;
        s.visuals.widgets.active.bg_stroke =
            Stroke::new(theme::STROKE_HAIRLINE, theme::ACCENT_BRIGHT);
        s.visuals.widgets.active.fg_stroke = Stroke::new(theme::STROKE_HAIRLINE, Color32::WHITE);
        s.visuals.widgets.open.bg_fill = theme::PANEL_ALT;
        s.visuals.widgets.open.weak_bg_fill = theme::PANEL_ALT;
        s.visuals.widgets.open.bg_stroke = Stroke::new(theme::STROKE_HAIRLINE, theme::ACCENT);
        s.visuals.widgets.open.fg_stroke = Stroke::new(theme::STROKE_HAIRLINE, Color32::WHITE);
        s.spacing.item_spacing = vec2(6., 6.);
        s.spacing.button_padding = vec2(8., 5.);
        s.spacing.interact_size.y = 26.;
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(theme::SIZE_BODY));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(12.));
        s.text_styles
            .insert(TextStyle::Small, FontId::proportional(theme::SIZE_SMALL));
        ctx.set_theme(Theme::Dark);
        ctx.set_global_style(s);
    }
    fn install_cjk_fallback(ctx: &Context) {
        crate::fonts::install_cjk(ctx);
    }
    fn label(ui: &mut Ui, text: &str) {
        ui.label(RichText::new(text).size(10.).color(MUTED).strong());
    }
    fn t(language: UiLanguage, text: &str) -> String {
        language.translate(text).to_owned()
    }
    fn element_count_label(&self, count: usize) -> String {
        match self.language {
            UiLanguage::English => {
                format!("{count} element{}", if count == 1 { "" } else { "s" })
            }
            UiLanguage::SimplifiedChinese => format!("{count} 个构件"),
        }
    }
    fn selected_count_label(&self, count: usize) -> String {
        match self.language {
            UiLanguage::English => format!("{count} selected"),
            UiLanguage::SimplifiedChinese => format!("已选 {count} 个"),
        }
    }
    fn localized_count_status(&self, status: &str) -> Option<String> {
        if let Some(count) = status
            .strip_prefix("Stretched nodes on ")
            .and_then(|rest| rest.strip_suffix(" element(s)"))
            .filter(|count| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(
                self.language
                    .translate("Stretched nodes on {count} element(s)")
                    .replace("{count}", count),
            );
        }
        for (prefix, template) in [
            ("Created Door ", "Created Door {id}"),
            ("Created Window ", "Created Window {id}"),
        ] {
            if let Some(id) = status
                .strip_prefix(prefix)
                .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
            {
                return Some(self.language.translate(template).replace("{id}", id));
            }
        }
        if let Some(id) = status
            .strip_prefix("Created Polyline ")
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(
                self.language
                    .translate("Created Polyline {id}")
                    .replace("{id}", id),
            );
        }
        if let Some(count) = status
            .strip_prefix("Polyline · ")
            .and_then(|rest| rest.strip_suffix(" node(s) · right-click to finish"))
            .filter(|count| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(
                self.language
                    .translate("Polyline · {count} node(s) · right-click to finish")
                    .replace("{count}", count),
            );
        }
        if let Some(id) = status
            .strip_prefix("Created element ")
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        {
            return Some(format!("已创建构件 {id}"));
        }
        for (prefix, suffix, chinese) in [
            ("Copied ", " element(s)", "已复制"),
            ("Cut ", " element(s)", "已剪切"),
            ("Pasted ", " element(s)", "已粘贴"),
            ("Selected ", " element(s) in Marquee", "在选区框中选择"),
        ] {
            if let Some(count) = status
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_suffix(suffix))
                .and_then(|count| count.parse::<usize>().ok())
            {
                return Some(format!("{chinese} {count} 个构件"));
            }
        }
        if let Some(count) = status
            .strip_prefix("Created ")
            .and_then(|rest| rest.strip_suffix(" Polyline copies"))
            .and_then(|count| count.parse::<usize>().ok())
        {
            return Some(format!("已创建 {count} 条多段线副本"));
        }
        for (suffix, chinese) in [
            (" connected wall segments", "段连续墙"),
            (" rectangular wall segments", "段矩形墙"),
            (" polygon wall segments", "段多边形墙"),
        ] {
            if let Some(count) = status
                .strip_prefix("Created ")
                .and_then(|rest| rest.strip_suffix(suffix))
                .and_then(|count| count.parse::<usize>().ok())
            {
                return Some(format!("已创建 {count} {chinese}"));
            }
        }
        None
    }
    fn status_text(&self) -> String {
        let status = self.host.document.editor.status.trim();
        if let Some(message) = self.language.geometry_error_message(status) {
            return message;
        }
        if self.language == UiLanguage::English || status.is_empty() {
            return status.to_owned();
        }
        if let Some(story) = status.strip_prefix("Activated Trace Reference · story ")
            && story.parse::<u32>().is_ok()
        {
            return self
                .language
                .translate("Activated Trace Reference · story {story}")
                .replace("{story}", story);
        }
        if let Some(tool) = status
            .strip_prefix("Command cancelled · ")
            .and_then(|rest| rest.strip_suffix(" restored"))
            .filter(|tool| {
                matches!(
                    *tool,
                    "Roof"
                        | "Beam"
                        | "Column"
                        | "Select"
                        | "Marquee"
                        | "Wall"
                        | "Slab"
                        | "Stair"
                        | "Polyline"
                        | "Door"
                        | "Window"
                )
            })
        {
            return self
                .language
                .translate("Command cancelled · {tool} restored")
                .replace("{tool}", self.language.translate(tool));
        }
        if let Some(name) = status
            .strip_prefix("Layer ")
            .and_then(|rest| rest.strip_suffix(" is locked"))
            .filter(|name| !name.trim().is_empty())
        {
            return self
                .language
                .translate("Layer {name} is locked")
                .replace("{name}", self.language.translate(name));
        }
        if let Some(id) = status
            .strip_prefix("Element ")
            .and_then(|rest| rest.strip_suffix(" is on a locked layer"))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        {
            return self
                .language
                .translate("Element {id} is on a locked layer")
                .replace("{id}", id);
        }
        if let Some(id) = status
            .strip_prefix("Element ")
            .and_then(|rest| rest.strip_suffix(" is locked or read-only"))
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
        {
            return self
                .language
                .translate("Element {id} is locked or read-only")
                .replace("{id}", id);
        }
        let translated_error = localized_error(self.language, status);
        if translated_error != status {
            return translated_error;
        }
        if let Some((id, openings)) = status
            .strip_prefix("Overlapping openings on wall ")
            .and_then(|rest| rest.split_once(": "))
            .filter(|(id, openings)| {
                !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && !openings.is_empty()
            })
        {
            return self
                .language
                .translate("Overlapping openings on wall {id}: {openings}")
                .replace("{id}", id)
                .replace("{openings}", openings);
        }
        if let Some(message) = self.localized_count_status(status) {
            return message;
        }
        if status.starts_with("Wall · ")
            || status.starts_with("Wall ")
            || status.starts_with("Rectangle ")
            || status.starts_with("Continuous wall ")
            || status.starts_with("Polygon wall ")
        {
            let translated = self.language.translate(status);
            if translated != status {
                return translated.to_owned();
            }
        }
        if let Some(rest) = status.strip_prefix("Element Settings · ")
            && rest.chars().last().is_some_and(|c| c.is_ascii_digit())
            && let Some((kind, id)) = rest.rsplit_once(' ')
            && id.chars().all(|c| c.is_ascii_digit())
        {
            return format!(
                "{} · {} {}",
                self.language.translate("Element Settings"),
                self.language.translate(kind),
                id
            );
        }
        for (suffix, replacement) in [
            (
                " tool selected · interface preview",
                " · 工具已选择 · 界面预览",
            ),
            (
                " tool selected · model interaction is not available in this demo",
                " · 工具已选择 · 此演示中暂不支持模型交互",
            ),
            (
                " preset active · Click in plan to place",
                "预设已启用 · 在平面中点击放置",
            ),
        ] {
            if let Some(command) = status.strip_suffix(suffix) {
                return format!("{}{}", self.language.translate(command), replacement);
            }
        }
        if let Some((command, rest)) = status.split_once(" · ")
            && (rest == "configuration preview" || rest == "preview values applied locally")
        {
            return format!(
                "{} · {}",
                self.language.translate(command),
                self.language.translate(rest)
            );
        }
        let exact = self.language.translate(status);
        if exact != status {
            return exact.to_owned();
        }
        let mut translated_any = false;
        let localized = status
            .split(" · ")
            .map(|segment| {
                let translated = self.language.translate(segment);
                if translated != segment {
                    translated_any = true;
                    translated.to_owned()
                } else {
                    segment.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" · ");
        if translated_any {
            localized
        } else {
            status.to_owned()
        }
    }
    /// True when a status line carries an error or a fresh result the user
    /// must notice. Ordinary historical action text (for example an element
    /// settings target left over from manual editing) does not qualify.
    fn status_needs_attention(raw: &str) -> bool {
        let lower = raw.to_ascii_lowercase();
        [
            "error",
            "failed",
            "failure",
            "cannot",
            "blocked",
            "invalid",
            "unavailable",
            "control pack export",
            "exported",
            "warning",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    pub(super) fn displayed_status_text(&self) -> String {
        let raw = self.host.document.editor.status.trim();
        if self.ai_workspace.enabled
            && self.ai_workspace.feedback.is_empty()
            && !Self::status_needs_attention(raw)
        {
            // AI collaboration has its own clean idle guidance. Do not keep a
            // stale manual action target glued to the status bar on entry.
            self.language
                .translate("AI collaboration ready · Review model, inspect changes, or export Control Pack")
                .to_owned()
        } else {
            self.status_text()
        }
    }
    fn preview_menu_items(ui: &mut Ui, language: UiLanguage, labels: &[&str]) -> Option<String> {
        for label in labels {
            if ui.button(language.translate(label)).clicked() {
                ui.close();
                return Some((*label).to_owned());
            }
        }
        None
    }
    fn paint_tool_icon(p: &Painter, rect: Rect, name: &str, color: Color32) {
        if navigator_icons::paint(p, rect, name, color) {
            return;
        }
        let q = |x: f64, y: f64| {
            pos2(
                f64::from(rect.left()) + x * f64::from(rect.width()),
                f64::from(rect.top()) + y * f64::from(rect.height()),
            )
        };
        let stroke = Stroke::new(1.35, color);
        let line = |a: (f64, f64), b: (f64, f64)| {
            p.line_segment([q(a.0, a.1), q(b.0, b.1)], stroke);
        };
        let path = |points: &[(f64, f64)]| {
            p.add(egui::Shape::line(
                points.iter().map(|&(x, y)| q(x, y)).collect(),
                stroke,
            ));
        };
        let closed = |points: &[(f64, f64)]| {
            p.add(egui::Shape::closed_line(
                points.iter().map(|&(x, y)| q(x, y)).collect(),
                stroke,
            ));
        };
        let box_outline = |x: f64, y: f64, w: f64, h: f64| {
            p.rect_stroke(
                Rect::from_min_max(q(x, y), q(x + w, y + h)),
                0.,
                stroke,
                StrokeKind::Inside,
            );
        };
        let circle = |x: f64, y: f64, r: f64| {
            p.circle_stroke(q(x, y), r as f32 * rect.width().min(rect.height()), stroke);
        };
        match name {
            "Home" => {
                path(&[(0.12, 0.48), (0.5, 0.16), (0.88, 0.48)]);
                line((0.23, 0.43), (0.23, 0.84));
                line((0.77, 0.43), (0.77, 0.84));
                line((0.23, 0.84), (0.77, 0.84));
                line((0.43, 0.84), (0.43, 0.59));
                line((0.43, 0.59), (0.59, 0.59));
                line((0.59, 0.59), (0.59, 0.84));
            }
            "Document" => {
                box_outline(0.19, 0.12, 0.62, 0.76);
                for y in [0.34, 0.48, 0.62, 0.76] {
                    line((0.31, y), (0.69, y));
                }
            }
            "Save" => {
                box_outline(0.17, 0.14, 0.66, 0.72);
                box_outline(0.31, 0.14, 0.38, 0.28);
                box_outline(0.29, 0.58, 0.42, 0.28);
            }
            "Undo" => {
                path(&[(0.4, 0.28), (0.2, 0.48), (0.4, 0.68)]);
                line((0.22, 0.48), (0.58, 0.48));
                path(&[(0.58, 0.48), (0.78, 0.57), (0.82, 0.75)]);
            }
            "Redo" => {
                path(&[(0.6, 0.28), (0.8, 0.48), (0.6, 0.68)]);
                line((0.78, 0.48), (0.42, 0.48));
                path(&[(0.42, 0.48), (0.22, 0.57), (0.18, 0.75)]);
            }
            "Zoom In" | "Zoom Out" => {
                circle(0.43, 0.42, 0.26);
                line((0.62, 0.62), (0.84, 0.84));
                line((0.3, 0.42), (0.56, 0.42));
                if name == "Zoom In" {
                    line((0.43, 0.29), (0.43, 0.55));
                }
            }
            "Orbit" => crate::transfer_cursor::paint_orbit_icon(p, rect, color),
            "Explore Model" => {
                path(&[
                    (0.18, 0.82),
                    (0.5, 0.14),
                    (0.82, 0.82),
                    (0.5, 0.66),
                    (0.18, 0.82),
                ]);
            }
            "Fit" => {
                box_outline(0.2, 0.2, 0.6, 0.6);
                path(&[(0.2, 0.4), (0.2, 0.2), (0.4, 0.2)]);
                path(&[(0.6, 0.2), (0.8, 0.2), (0.8, 0.4)]);
                path(&[(0.8, 0.6), (0.8, 0.8), (0.6, 0.8)]);
                path(&[(0.4, 0.8), (0.2, 0.8), (0.2, 0.6)]);
            }
            "Drag" => {
                line((0.5, 0.15), (0.5, 0.85));
                path(&[(0.34, 0.33), (0.5, 0.16), (0.66, 0.33)]);
                path(&[(0.34, 0.67), (0.5, 0.84), (0.66, 0.67)]);
                line((0.15, 0.5), (0.85, 0.5));
                path(&[(0.33, 0.34), (0.16, 0.5), (0.33, 0.66)]);
                path(&[(0.67, 0.34), (0.84, 0.5), (0.67, 0.66)]);
            }
            "Rotate" => {
                path(&[
                    (0.72, 0.38),
                    (0.67, 0.2),
                    (0.49, 0.13),
                    (0.3, 0.19),
                    (0.19, 0.36),
                    (0.2, 0.57),
                    (0.34, 0.73),
                    (0.55, 0.78),
                ]);
                path(&[(0.64, 0.63), (0.57, 0.8), (0.75, 0.79)]);
            }
            "Mirror" => {
                line((0.5, 0.14), (0.5, 0.86));
                path(&[(0.4, 0.27), (0.2, 0.4), (0.2, 0.69), (0.4, 0.79)]);
                path(&[(0.6, 0.27), (0.8, 0.4), (0.8, 0.69), (0.6, 0.79)]);
            }
            "Trim" => {
                circle(0.23, 0.27, 0.12);
                circle(0.23, 0.73, 0.12);
                line((0.3, 0.34), (0.88, 0.8));
                line((0.3, 0.66), (0.88, 0.2));
            }
            "Magic Wand" => {
                line((0.35, 0.38), (0.84, 0.87));
                line((0.18, 0.05), (0.18, 0.26));
                line((0.07, 0.16), (0.29, 0.16));
                path(&[(0.45, 0.12), (0.7, 0.17), (0.68, 0.42)]);
                path(&[(0.12, 0.43), (0.13, 0.69), (0.38, 0.72)]);
            }
            "Adjust" => {
                line((0.08, 0.15), (0.92, 0.15));
                for x in [0.25, 0.5, 0.75] {
                    line((x, 0.88), (x, 0.35));
                }
                path(&[(0.35, 0.47), (0.5, 0.3), (0.65, 0.47)]);
            }
            "Intersect" => {
                path(&[(0.18, 0.86), (0.18, 0.22), (0.86, 0.22)]);
                line((0.08, 0.63), (0.3, 0.63));
                line((0.63, 0.1), (0.63, 0.34));
            }
            "Fillet/Chamfer…" => {
                path(&[
                    (0.15, 0.88),
                    (0.17, 0.57),
                    (0.3, 0.35),
                    (0.52, 0.2),
                    (0.88, 0.18),
                ]);
                line((0.08, 0.65), (0.3, 0.65));
                line((0.65, 0.08), (0.65, 0.3));
            }
            "Resize…" => {
                box_outline(0.1, 0.47, 0.4, 0.4);
                box_outline(0.35, 0.12, 0.53, 0.53);
                path(&[(0.53, 0.46), (0.78, 0.22), (0.61, 0.22)]);
                line((0.78, 0.22), (0.78, 0.39));
            }
            "Trim Elements to Roof/Shell" => {
                path(&[(0.07, 0.5), (0.5, 0.12), (0.93, 0.5)]);
                path(&[(0.23, 0.43), (0.23, 0.88), (0.77, 0.88), (0.77, 0.43)]);
                line((0.13, 0.62), (0.87, 0.62));
            }
            "Multiply" => {
                box_outline(0.16, 0.34, 0.48, 0.48);
                box_outline(0.36, 0.16, 0.48, 0.48);
            }
            "Element" => {
                box_outline(0.21, 0.21, 0.58, 0.58);
                line((0.5, 0.1), (0.5, 0.9));
                line((0.1, 0.5), (0.9, 0.5));
            }
            "Area Selection" => {
                path(&[
                    (0.17, 0.23),
                    (0.79, 0.16),
                    (0.84, 0.71),
                    (0.42, 0.84),
                    (0.17, 0.23),
                ]);
            }
            "Quick Selection" => {
                circle(0.5, 0.5, 0.28);
                line((0.5, 0.08), (0.5, 0.33));
                line((0.5, 0.67), (0.5, 0.92));
                line((0.08, 0.5), (0.33, 0.5));
                line((0.67, 0.5), (0.92, 0.5));
            }
            "Navigator" | "Options" => {
                line((0.18, 0.27), (0.82, 0.27));
                line((0.18, 0.5), (0.82, 0.5));
                line((0.18, 0.73), (0.82, 0.73));
            }
            "Search" => {
                circle(0.43, 0.42, 0.27);
                line((0.62, 0.62), (0.84, 0.84));
            }
            "Split" => {
                box_outline(0.14, 0.2, 0.72, 0.6);
                line((0.5, 0.2), (0.5, 0.8));
            }
            "Floor Plan" => {
                box_outline(0.16, 0.16, 0.68, 0.68);
                line((0.16, 0.48), (0.84, 0.48));
                line((0.48, 0.16), (0.48, 0.48));
                line((0.65, 0.48), (0.65, 0.84));
            }
            "Perspective" => {
                closed(&[(0.16, 0.29), (0.84, 0.29), (0.72, 0.74), (0.28, 0.74)]);
                line((0.16, 0.29), (0.5, 0.53));
                line((0.84, 0.29), (0.5, 0.53));
                line((0.28, 0.74), (0.5, 0.53));
                line((0.72, 0.74), (0.5, 0.53));
            }
            "Elevation View" => {
                path(&[
                    (0.14, 0.76),
                    (0.14, 0.37),
                    (0.5, 0.17),
                    (0.86, 0.37),
                    (0.86, 0.76),
                ]);
                line((0.27, 0.76), (0.27, 0.43));
                line((0.73, 0.76), (0.73, 0.43));
                line((0.27, 0.58), (0.73, 0.58));
            }
            "Help" => {
                circle(0.5, 0.5, 0.36);
                path(&[
                    (0.36, 0.37),
                    (0.41, 0.25),
                    (0.56, 0.22),
                    (0.68, 0.31),
                    (0.66, 0.43),
                    (0.51, 0.54),
                    (0.51, 0.66),
                ]);
                circle(0.51, 0.82, 0.025);
            }
            "Reference" => {
                box_outline(0.18, 0.16, 0.64, 0.68);
                line((0.3, 0.32), (0.7, 0.32));
                line((0.3, 0.46), (0.7, 0.46));
                line((0.3, 0.6), (0.58, 0.6));
            }
            "Arrow" => closed(&[
                (0.2, 0.08),
                (0.2, 0.86),
                (0.43, 0.63),
                (0.57, 0.91),
                (0.7, 0.85),
                (0.55, 0.58),
                (0.87, 0.55),
            ]),
            "Marquee" => {
                box_outline(0.13, 0.22, 0.74, 0.56);
                for (a, b) in [
                    ((0.13, 0.22), (0.36, 0.22)),
                    ((0.13, 0.22), (0.13, 0.44)),
                    ((0.87, 0.78), (0.64, 0.78)),
                    ((0.87, 0.78), (0.87, 0.56)),
                ] {
                    line(a, b);
                }
            }
            "Wall" => {
                box_outline(0.13, 0.29, 0.74, 0.42);
                line((0.35, 0.3), (0.35, 0.7));
            }
            "Slab" => closed(&[(0.08, 0.58), (0.52, 0.24), (0.92, 0.44), (0.48, 0.78)]),
            "Column" => {
                circle(0.5, 0.5, 0.34);
                circle(0.5, 0.5, 0.12);
            }
            "Beam" => {
                line((0.16, 0.28), (0.84, 0.28));
                line((0.16, 0.72), (0.84, 0.72));
                line((0.3, 0.28), (0.3, 0.72));
                line((0.7, 0.28), (0.7, 0.72));
            }
            "Door" => {
                line((0.2, 0.15), (0.2, 0.84));
                line((0.2, 0.84), (0.78, 0.84));
                line((0.2, 0.22), (0.7, 0.22));
                path(&[
                    (0.7, 0.22),
                    (0.69, 0.35),
                    (0.64, 0.49),
                    (0.55, 0.61),
                    (0.42, 0.7),
                    (0.27, 0.75),
                ]);
            }
            "Window" => {
                line((0.18, 0.2), (0.18, 0.8));
                line((0.32, 0.2), (0.32, 0.8));
                line((0.68, 0.2), (0.68, 0.8));
                line((0.82, 0.2), (0.82, 0.8));
                line((0.18, 0.34), (0.32, 0.34));
                line((0.68, 0.66), (0.82, 0.66));
            }
            "Object" | "3D Document" => {
                closed(&[
                    (0.18, 0.34),
                    (0.5, 0.15),
                    (0.82, 0.34),
                    (0.82, 0.69),
                    (0.5, 0.87),
                    (0.18, 0.69),
                ]);
                line((0.18, 0.34), (0.5, 0.53));
                line((0.82, 0.34), (0.5, 0.53));
                line((0.5, 0.53), (0.5, 0.87));
            }
            "Lamp" => {
                circle(0.5, 0.38, 0.22);
                path(&[(0.34, 0.52), (0.41, 0.65), (0.59, 0.65), (0.66, 0.52)]);
                line((0.4, 0.75), (0.6, 0.75));
                line((0.44, 0.84), (0.56, 0.84));
                for (a, b) in [
                    ((0.5, 0.08), (0.5, 0.02)),
                    ((0.17, 0.2), (0.12, 0.14)),
                    ((0.83, 0.2), (0.88, 0.14)),
                ] {
                    line(a, b);
                }
            }
            "Roof" => {
                path(&[(0.1, 0.66), (0.5, 0.22), (0.9, 0.66)]);
                line((0.22, 0.55), (0.22, 0.82));
                line((0.78, 0.55), (0.78, 0.82));
                line((0.22, 0.82), (0.78, 0.82));
                line((0.5, 0.22), (0.5, 0.52));
            }
            "Shell" => {
                path(&[
                    (0.12, 0.72),
                    (0.2, 0.48),
                    (0.36, 0.3),
                    (0.56, 0.22),
                    (0.78, 0.33),
                    (0.9, 0.62),
                ]);
                path(&[
                    (0.12, 0.72),
                    (0.3, 0.7),
                    (0.48, 0.62),
                    (0.66, 0.47),
                    (0.9, 0.62),
                ]);
                line((0.12, 0.72), (0.9, 0.62));
            }
            "Stair" => path(&[
                (0.13, 0.82),
                (0.13, 0.67),
                (0.31, 0.67),
                (0.31, 0.52),
                (0.49, 0.52),
                (0.49, 0.37),
                (0.67, 0.37),
                (0.67, 0.22),
                (0.87, 0.22),
            ]),
            "Railing" => {
                line((0.16, 0.28), (0.84, 0.28));
                line((0.16, 0.42), (0.84, 0.42));
                line((0.2, 0.42), (0.2, 0.82));
                line((0.4, 0.42), (0.4, 0.82));
                line((0.6, 0.42), (0.6, 0.82));
                line((0.8, 0.42), (0.8, 0.82));
            }
            "Curtain Wall" => {
                box_outline(0.14, 0.15, 0.72, 0.7);
                for x in [0.38, 0.62] {
                    line((x, 0.16), (x, 0.84));
                }
                for y in [0.38, 0.62] {
                    line((0.15, y), (0.85, y));
                }
            }
            "Skylight" => {
                closed(&[(0.12, 0.34), (0.65, 0.17), (0.88, 0.32), (0.35, 0.5)]);
                line((0.35, 0.5), (0.35, 0.78));
                line((0.35, 0.78), (0.88, 0.59));
                line((0.88, 0.32), (0.88, 0.59));
            }
            "Corner-Window" => {
                path(&[(0.18, 0.82), (0.18, 0.22), (0.8, 0.22)]);
                path(&[(0.34, 0.82), (0.34, 0.38), (0.8, 0.38)]);
                line((0.18, 0.54), (0.34, 0.54));
                line((0.57, 0.22), (0.57, 0.38));
            }
            "Opening" => {
                line((0.17, 0.18), (0.83, 0.18));
                line((0.17, 0.82), (0.83, 0.82));
                line((0.17, 0.18), (0.17, 0.82));
                line((0.83, 0.18), (0.83, 0.34));
                line((0.83, 0.66), (0.83, 0.82));
            }
            "Wall End" => {
                line((0.2, 0.2), (0.8, 0.2));
                line((0.2, 0.8), (0.8, 0.8));
                line((0.2, 0.2), (0.2, 0.8));
                line((0.8, 0.2), (0.8, 0.8));
                line((0.62, 0.2), (0.62, 0.8));
            }
            "Mesh" => {
                closed(&[
                    (0.15, 0.37),
                    (0.5, 0.17),
                    (0.85, 0.38),
                    (0.75, 0.78),
                    (0.28, 0.82),
                ]);
                for y in [0.42, 0.58] {
                    line((0.22, y), (0.8, y));
                }
                line((0.5, 0.23), (0.5, 0.8));
                line((0.32, 0.3), (0.28, 0.8));
                line((0.69, 0.3), (0.75, 0.78));
            }
            "Morph" => {
                closed(&[
                    (0.16, 0.3),
                    (0.48, 0.16),
                    (0.82, 0.32),
                    (0.76, 0.72),
                    (0.42, 0.86),
                    (0.17, 0.65),
                ]);
                line((0.16, 0.3), (0.42, 0.48));
                line((0.48, 0.16), (0.42, 0.48));
                line((0.82, 0.32), (0.42, 0.48));
                line((0.76, 0.72), (0.42, 0.48));
                line((0.17, 0.65), (0.42, 0.48));
            }
            "Concept mass" => {
                closed(&[(0.15, 0.35), (0.65, 0.15), (0.85, 0.30), (0.35, 0.50)]);
                closed(&[(0.15, 0.35), (0.35, 0.50), (0.35, 0.85), (0.15, 0.70)]);
                closed(&[(0.35, 0.50), (0.85, 0.30), (0.85, 0.65), (0.35, 0.85)]);
            }
            "Zone" => {
                closed(&[
                    (0.18, 0.24),
                    (0.74, 0.18),
                    (0.84, 0.64),
                    (0.52, 0.82),
                    (0.16, 0.68),
                ]);
                line((0.31, 0.36), (0.69, 0.32));
                line((0.28, 0.48), (0.73, 0.44));
                line((0.26, 0.6), (0.62, 0.56));
            }
            "Section" => {
                line((0.16, 0.78), (0.84, 0.22));
                line((0.42, 0.52), (0.26, 0.36));
                path(&[(0.68, 0.18), (0.86, 0.16), (0.84, 0.34)]);
            }
            "Elevation" | "Interior Elevation" => {
                line((0.18, 0.78), (0.82, 0.78));
                line((0.5, 0.78), (0.5, 0.28));
                path(&[(0.34, 0.43), (0.5, 0.25), (0.66, 0.43)]);
                line((0.38, 0.56), (0.62, 0.56));
            }
            "Detail" => {
                circle(0.5, 0.5, 0.32);
                line((0.5, 0.18), (0.5, 0.82));
                line((0.18, 0.5), (0.82, 0.5));
                circle(0.5, 0.5, 0.1);
            }
            "Worksheet" | "Figure" | "Drawing" => {
                box_outline(0.2, 0.14, 0.6, 0.72);
                line((0.3, 0.3), (0.7, 0.3));
                line((0.3, 0.42), (0.7, 0.42));
                line((0.3, 0.54), (0.58, 0.54));
                line((0.3, 0.72), (0.7, 0.72));
            }
            "Dimension" | "Level Dimension" | "Radial Dimension" | "Angle Dimension" => {
                line((0.18, 0.68), (0.82, 0.32));
                line((0.2, 0.78), (0.17, 0.58));
                line((0.8, 0.42), (0.83, 0.22));
                line((0.31, 0.63), (0.24, 0.48));
                line((0.69, 0.37), (0.76, 0.52));
            }
            "Text" => {
                line((0.2, 0.27), (0.8, 0.27));
                line((0.5, 0.28), (0.5, 0.8));
            }
            "Label" => {
                path(&[
                    (0.18, 0.24),
                    (0.66, 0.24),
                    (0.84, 0.42),
                    (0.66, 0.6),
                    (0.18, 0.6),
                    (0.18, 0.24),
                ]);
                line((0.3, 0.42), (0.58, 0.42));
                line((0.58, 0.42), (0.8, 0.78));
            }
            "Fill" => {
                box_outline(0.18, 0.18, 0.64, 0.64);
                for i in 0..5 {
                    let n = i as f64 * 0.15;
                    line((0.22 + n, 0.76), (0.76, 0.22 + n));
                }
            }
            "Line" | "Polyline" => path(&[(0.16, 0.76), (0.38, 0.34), (0.56, 0.62), (0.84, 0.2)]),
            "Arc / Circle" => {
                circle(0.5, 0.5, 0.32);
                line((0.5, 0.5), (0.78, 0.32));
            }
            "Spline" => path(&[
                (0.14, 0.7),
                (0.28, 0.28),
                (0.48, 0.68),
                (0.67, 0.32),
                (0.86, 0.57),
            ]),
            "Hotspot" => {
                circle(0.5, 0.5, 0.23);
                line((0.5, 0.08), (0.5, 0.3));
                line((0.5, 0.7), (0.5, 0.92));
                line((0.08, 0.5), (0.3, 0.5));
                line((0.7, 0.5), (0.92, 0.5));
            }
            "Grid Element" => {
                box_outline(0.17, 0.17, 0.66, 0.66);
                for n in [0.38, 0.61] {
                    line((n, 0.18), (n, 0.82));
                    line((0.18, n), (0.82, n));
                }
            }
            "Camera" => {
                box_outline(0.16, 0.28, 0.68, 0.52);
                path(&[(0.35, 0.28), (0.42, 0.17), (0.62, 0.17), (0.69, 0.28)]);
                circle(0.5, 0.54, 0.16);
            }
            "Support" => {
                line((0.5, 0.18), (0.5, 0.82));
                line((0.25, 0.3), (0.75, 0.3));
                line((0.32, 0.82), (0.68, 0.82));
                line((0.38, 0.67), (0.62, 0.67));
            }
            "Link" => {
                circle(0.35, 0.5, 0.19);
                circle(0.65, 0.5, 0.19);
                line((0.43, 0.37), (0.57, 0.63));
                line((0.43, 0.63), (0.57, 0.37));
            }
            "Point Load" | "Line Load" | "Surface Load" => {
                line((0.5, 0.16), (0.5, 0.6));
                path(&[(0.32, 0.43), (0.5, 0.62), (0.68, 0.43)]);
                if name == "Line Load" {
                    line((0.22, 0.76), (0.78, 0.76));
                }
                if name == "Surface Load" {
                    closed(&[(0.2, 0.72), (0.5, 0.58), (0.8, 0.72), (0.5, 0.87)]);
                }
            }
            "Duct Route" | "Pipe Route" | "Cable Route" => {
                path(&[
                    (0.15, 0.72),
                    (0.15, 0.35),
                    (0.52, 0.35),
                    (0.52, 0.65),
                    (0.84, 0.65),
                ]);
                line((0.15, 0.28), (0.15, 0.42));
                line((0.84, 0.58), (0.84, 0.72));
            }
            "Branch" => {
                path(&[(0.5, 0.82), (0.5, 0.26), (0.25, 0.26), (0.25, 0.48)]);
                line((0.5, 0.5), (0.75, 0.5));
                line((0.75, 0.42), (0.75, 0.58));
            }
            "Fitting" => {
                closed(&[(0.5, 0.14), (0.84, 0.5), (0.5, 0.86), (0.16, 0.5)]);
                line((0.16, 0.5), (0.84, 0.5));
                line((0.5, 0.14), (0.5, 0.86));
            }
            "Terminal" => {
                box_outline(0.2, 0.2, 0.6, 0.6);
                line((0.32, 0.38), (0.68, 0.38));
                line((0.32, 0.5), (0.68, 0.5));
                line((0.32, 0.62), (0.68, 0.62));
            }
            "Accessory" | "Equipment" => {
                box_outline(0.23, 0.23, 0.54, 0.54);
                circle(0.5, 0.5, 0.13);
                for (a, b) in [
                    ((0.5, 0.08), (0.5, 0.23)),
                    ((0.5, 0.77), (0.5, 0.92)),
                    ((0.08, 0.5), (0.23, 0.5)),
                    ((0.77, 0.5), (0.92, 0.5)),
                ] {
                    line(a, b);
                }
            }
            "Element Snap" => {
                path(&[(0.18, 0.52), (0.18, 0.18), (0.52, 0.18)]);
                path(&[(0.48, 0.82), (0.82, 0.82), (0.82, 0.48)]);
                line((0.18, 0.82), (0.36, 0.64));
                circle(0.5, 0.5, 0.09);
            }
            "Grid Snap" => {
                for value in [0.24, 0.5, 0.76] {
                    line((value, 0.16), (value, 0.84));
                    line((0.16, value), (0.84, value));
                }
                circle(0.5, 0.5, 0.1);
            }
            "Guide Snap" => {
                for (a, b) in [
                    ((0.14, 0.7), (0.24, 0.7)),
                    ((0.32, 0.7), (0.42, 0.7)),
                    ((0.58, 0.7), (0.68, 0.7)),
                    ((0.76, 0.7), (0.86, 0.7)),
                ] {
                    line(a, b);
                }
                path(&[(0.5, 0.22), (0.5, 0.58)]);
                circle(0.5, 0.22, 0.08);
            }
            "Ortho" => {
                path(&[(0.2, 0.18), (0.2, 0.8), (0.82, 0.8)]);
                box_outline(0.14, 0.74, 0.12, 0.12);
            }
            "Construction Grid" => {
                for value in [0.2, 0.4, 0.6, 0.8] {
                    line((value, 0.12), (value, 0.88));
                }
                for value in [0.2, 0.4, 0.6, 0.8] {
                    line((0.12, value), (0.88, value));
                }
            }
            "Guide Lines" => {
                line((0.18, 0.82), (0.82, 0.18));
                line((0.18, 0.55), (0.55, 0.55));
                line((0.45, 0.32), (0.82, 0.32));
                circle(0.55, 0.55, 0.06);
            }
            "Trace" => {
                box_outline(0.16, 0.16, 0.56, 0.56);
                box_outline(0.32, 0.32, 0.52, 0.52);
                line((0.16, 0.72), (0.32, 0.84));
                line((0.72, 0.16), (0.84, 0.32));
            }
            "All Stories" => {
                closed(&[(0.5, 0.14), (0.82, 0.3), (0.5, 0.46), (0.18, 0.3)]);
                closed(&[(0.5, 0.38), (0.82, 0.54), (0.5, 0.7), (0.18, 0.54)]);
                closed(&[(0.5, 0.62), (0.82, 0.78), (0.5, 0.94), (0.18, 0.78)]);
            }
            "Orientation" => {
                path(&[
                    (0.74, 0.34),
                    (0.68, 0.18),
                    (0.52, 0.12),
                    (0.34, 0.18),
                    (0.22, 0.33),
                    (0.21, 0.52),
                    (0.3, 0.68),
                ]);
                path(&[(0.62, 0.62), (0.55, 0.79), (0.73, 0.78)]);
                line((0.5, 0.5), (0.5, 0.14));
                path(&[(0.4, 0.24), (0.5, 0.13), (0.6, 0.24)]);
            }
            "Scale" => {
                box_outline(0.1, 0.42, 0.8, 0.22);
                for x in [0.22, 0.36, 0.5, 0.64, 0.78] {
                    line((x, 0.42), (x, 0.58));
                }
                line((0.36, 0.58), (0.36, 0.68));
                line((0.64, 0.58), (0.64, 0.68));
            }
            "Layer Combination" => {
                closed(&[(0.5, 0.14), (0.86, 0.33), (0.5, 0.52), (0.14, 0.33)]);
                closed(&[(0.5, 0.32), (0.86, 0.51), (0.5, 0.7), (0.14, 0.51)]);
                closed(&[(0.5, 0.5), (0.86, 0.69), (0.5, 0.88), (0.14, 0.69)]);
            }
            "Partial Structure" => {
                box_outline(0.14, 0.2, 0.72, 0.6);
                line((0.3, 0.2), (0.3, 0.8));
                line((0.14, 0.5), (0.86, 0.5));
                for (x, y) in [(0.4, 0.55), (0.56, 0.55), (0.72, 0.55)] {
                    line((x, y), (x - 0.1, y + 0.18));
                }
            }
            "Pen Set" => {
                path(&[(0.5, 0.12), (0.68, 0.34), (0.62, 0.66), (0.5, 0.88)]);
                path(&[(0.5, 0.12), (0.32, 0.34), (0.38, 0.66), (0.5, 0.88)]);
                line((0.32, 0.4), (0.68, 0.4));
                line((0.5, 0.72), (0.5, 0.88));
            }
            "Model View" => {
                box_outline(0.12, 0.16, 0.76, 0.68);
                box_outline(0.3, 0.34, 0.4, 0.32);
                line((0.12, 0.5), (0.3, 0.5));
                line((0.7, 0.5), (0.88, 0.5));
            }
            "Graphic Overrides" => {
                box_outline(0.12, 0.34, 0.5, 0.5);
                box_outline(0.38, 0.16, 0.5, 0.5);
                path(&[(0.62, 0.07), (0.82, 0.07), (0.82, 0.27)]);
                path(&[(0.7, 0.19), (0.82, 0.07), (0.94, 0.19)]);
            }
            "Renovation" => {
                closed(&[
                    (0.12, 0.82),
                    (0.12, 0.4),
                    (0.5, 0.14),
                    (0.88, 0.4),
                    (0.88, 0.82),
                ]);
                line((0.28, 0.82), (0.28, 0.5));
                line((0.28, 0.5), (0.46, 0.5));
                path(&[(0.62, 0.5), (0.62, 0.74), (0.8, 0.62)]);
            }
            "Design Options" => {
                box_outline(0.12, 0.32, 0.52, 0.52);
                box_outline(0.36, 0.14, 0.52, 0.52);
                circle(0.3, 0.58, 0.05);
                circle(0.62, 0.4, 0.05);
            }
            "Dimension Style" => {
                line((0.12, 0.36), (0.12, 0.72));
                line((0.88, 0.36), (0.88, 0.72));
                line((0.12, 0.48), (0.88, 0.48));
                path(&[(0.2, 0.42), (0.12, 0.48), (0.2, 0.54)]);
                path(&[(0.8, 0.42), (0.88, 0.48), (0.8, 0.54)]);
                line((0.12, 0.3), (0.12, 0.14));
                line((0.88, 0.3), (0.88, 0.14));
            }
            "Pick Up" => {
                line((0.12, 0.88), (0.3, 0.66));
                line((0.12, 0.88), (0.42, 0.78));
                line((0.3, 0.66), (0.64, 0.32));
                line((0.42, 0.78), (0.76, 0.44));
                circle(0.8, 0.2, 0.13);
            }
            "Inject" => {
                line((0.1, 0.9), (0.3, 0.7));
                line((0.24, 0.64), (0.58, 0.3));
                line((0.36, 0.76), (0.7, 0.42));
                line((0.24, 0.64), (0.36, 0.76));
                line((0.58, 0.3), (0.7, 0.42));
                line((0.64, 0.36), (0.82, 0.18));
                line((0.74, 0.08), (0.92, 0.26));
            }
            _ => {
                closed(&[(0.5, 0.12), (0.84, 0.5), (0.5, 0.88), (0.16, 0.5)]);
                line((0.3, 0.5), (0.7, 0.5));
            }
        }
    }

    fn toolbox_tool_row(
        ui: &mut Ui,
        name: &str,
        display_name: &str,
        selected: bool,
        shortcut: Option<&str>,
    ) -> bool {
        Self::toolbox_tool_response(ui, name, display_name, selected, shortcut).clicked()
    }
    fn toolbox_tool_response(
        ui: &mut Ui,
        name: &str,
        display_name: &str,
        selected: bool,
        shortcut: Option<&str>,
    ) -> Response {
        let height = if shortcut.is_some() { 36. } else { 30. };
        let (r, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        response
            .widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, display_name));
        let p = ui.painter();
        if selected || response.hovered() {
            p.rect_filled(
                r,
                3.,
                if selected {
                    Color32::from_rgb(48, 83, 101)
                } else {
                    PANEL_ALT
                },
            );
        }
        let color = if selected { ACCENT } else { INK };
        Self::paint_tool_icon(
            p,
            Rect::from_min_size(r.left_top() + vec2(9., 6.), vec2(23., 23.)),
            name,
            color,
        );
        p.text(
            r.left_center() + vec2(39., 0.),
            Align2::LEFT_CENTER,
            display_name,
            FontId::proportional(13.),
            color,
        );
        if let Some(key) = shortcut {
            p.text(
                r.right_center() - vec2(8., 0.),
                Align2::RIGHT_CENTER,
                key,
                FontId::monospace(10.),
                MUTED,
            );
        }
        response.on_hover_text(if let Some(key) = shortcut {
            format!("{display_name} · {key}")
        } else {
            display_name.to_owned()
        })
    }
    fn vector_icon_button(ui: &mut Ui, icon: &str, tip: &str, selected: bool) -> bool {
        let (r, response) = ui.allocate_exact_size(vec2(30., 28.), Sense::click());
        response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, tip));
        if selected || response.hovered() {
            ui.painter().rect_filled(
                r,
                3.,
                if selected {
                    Color32::from_rgb(48, 83, 101)
                } else {
                    PANEL_ALT
                },
            );
        }
        Self::paint_tool_icon(
            ui.painter(),
            Rect::from_center_size(r.center(), vec2(18., 18.)),
            icon,
            if selected { ACCENT } else { INK },
        );
        response.on_hover_text(tip).clicked()
    }
    fn vector_labeled_button(
        ui: &mut Ui,
        icon: &str,
        label: &str,
        tip: &str,
        selected: bool,
    ) -> bool {
        let width = (43. + label.chars().count() as f64 * 7.1)
            .min(ui.available_width().into())
            .max(44.);
        let (r, response) = ui.allocate_exact_size(vec2(width, 28.), Sense::click());
        if selected || response.hovered() {
            ui.painter().rect_filled(
                r,
                3.,
                if selected {
                    Color32::from_rgb(48, 83, 101)
                } else {
                    PANEL_ALT
                },
            );
        }
        let color = if selected { ACCENT } else { INK };
        Self::paint_tool_icon(
            ui.painter(),
            Rect::from_min_size(r.left_top() + vec2(6., 5.), vec2(18., 18.)),
            icon,
            color,
        );
        ui.painter().text(
            r.left_center() + vec2(29., 0.),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.),
            color,
        );
        response.on_hover_text(tip).clicked()
    }
    fn navigator_item(ui: &mut Ui, icon: &str, label: &str) -> bool {
        let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(r, 2., PANEL_ALT);
        }
        Self::paint_tool_icon(
            ui.painter(),
            Rect::from_min_size(r.left_top() + vec2(5., 4.), vec2(18., 18.)),
            icon,
            INK,
        );
        ui.painter().text(
            r.left_center() + vec2(30., 0.),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.),
            INK,
        );
        response.on_hover_text(label).clicked()
    }
    fn inline_vector_icon(ui: &mut Ui, icon: &str, color: Color32) {
        let (r, _) = ui.allocate_exact_size(vec2(20., 20.), Sense::hover());
        Self::paint_tool_icon(
            ui.painter(),
            Rect::from_min_size(r.left_top() + vec2(1., 1.), vec2(18., 18.)),
            icon,
            color,
        );
    }
    fn place_marquee(&mut self, vertices: Vec<Point>) {
        if let Some(area) = MarqueeArea::new(
            vertices,
            self.marquee_scope,
            self.host.document.editor.story,
        ) {
            self.host.document.editor.marquee = Some(area);
            self.host.document.editor.set_selection(Vec::new());
            self.host.document.editor.status = format!(
                "Marquee placed · {}",
                if self.marquee_scope == MarqueeScope::AllStories {
                    "all stories"
                } else {
                    "current story"
                }
            );
        } else {
            self.host.document.editor.status = "Marquee needs three non-collinear points".into();
        }
        self.marquee_points.clear();
        self.marquee_preview = None;
        self.marquee_3d_preview = None;
        self.marquee_3d_points.clear();
        self.marquee_3d_cursor = None;
    }
    fn place_3d_marquee(&mut self, vertices: Vec<Point>, base_z: f64) {
        self.place_marquee(vertices);
        if let Some(area) = &mut self.host.document.editor.marquee {
            area.z_range = Some((base_z, base_z + self.marquee_height));
            self.show_marquee_3d = true;
            self.fit_marquee();
        }
    }
    fn open_element_settings(&mut self) {
        let selected = self.host.document.editor.ordered_selection_ids();
        if selected.is_empty()
            && (self.open_selected_figure_settings()
                || self.open_active_camera_settings()
                || self.open_active_worksheet_settings())
        {
            return;
        }
        let selected_object = !selected.is_empty()
            && self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|element| {
                    element.id == selected[0] && matches!(element.shape, Shape::GsmObject { .. })
                });
        if selected_object {
            if let Err(error) =
                self.gsm_apply_settings_action(crate::gsm::tool::Action::OpenSelection {
                    element_id: selected[0],
                })
            {
                self.host.document.editor.status = error;
            }
            return;
        }
        if selected.is_empty() && self.host.document.editor.tool == Tool::Object {
            self.gsm_open_object_settings();
            return;
        }
        if self.wall_settings_dialog.is_some() {
            return;
        }
        if self.info_box_wall.as_ref().is_some_and(|state| state.dirty)
            && !self.commit_info_box_wall()
        {
            return;
        }
        if self
            .info_box_wall_tool
            .as_ref()
            .is_some_and(|state| state.dirty)
            && !self.commit_info_box_wall_tool()
        {
            return;
        }
        if self
            .info_box_concept_mass
            .as_ref()
            .is_some_and(|state| state.dirty)
            && !self.commit_info_box_concept_mass()
        {
            return;
        }
        self.info_box_wall = None;
        self.info_box_concept_mass = None;
        self.selection_settings = None;
        let selected = self.host.document.editor.ordered_selection_ids();
        if !selected.is_empty() {
            let element = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|element| element.id == selected[0])
                .cloned();
            self.selection_settings = crate::element_settings::SelectionSettings::new(
                &self.host.document.editor,
                selected[0],
                &selected,
            )
            .ok();
            match element {
                Some(element) if matches!(element.shape, Shape::Wall { .. }) => {
                    self.wall_settings_dialog = WallSettingsDialog::selected(&element);
                    self.element_settings = None;
                    self.element_settings_error.clear();
                    self.host.document.editor.status = format!(
                        "Wall Settings · {} {:03}",
                        self.language.translate("Wall"),
                        element.id
                    );
                    return;
                }
                Some(element) => {
                    self.element_settings_semantic_key =
                        element.semantic_key.clone().unwrap_or_default();
                    self.element_settings_scope = element.scope.clone().unwrap_or_default();
                    self.element_settings = Some(element);
                    self.wall_settings_dialog = None;
                    self.element_settings_error.clear();
                    if let Some(element) = &self.element_settings {
                        self.host.document.editor.status =
                            format!("Element Settings · {} {:03}", element.kind(), element.id);
                    }
                    return;
                }
                None => {
                    self.host.document.editor.status =
                        "Element Settings · The selected element no longer exists".into();
                }
            }
        }
        if self.host.document.editor.tool == Tool::Wall {
            self.element_settings = None;
            self.wall_settings_dialog = Some(WallSettingsDialog::defaults(
                &self.host.document.editor.wall_settings,
                self.host.document.editor.thickness,
                self.host.document.editor.height,
                self.host.document.editor.story,
                self.host.document.editor.wall_layer,
                self.host.document.editor.wall_renovation,
            ));
            self.host.document.editor.status = self
                .language
                .translate("Wall Default Settings · New walls use these values")
                .into();
            return;
        }
        self.host.document.editor.status = "Element Settings · Select one element first".into();
    }
    fn open_command_preview(&mut self, command: String) {
        if command == "Library Manager…" {
            self.gsm_open_library_manager();
            return;
        }
        if command == "AI collaboration" {
            self.set_ai_workspace(true);
            return;
        }
        if command == "Save workspace layout" {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::SaveWorkspace);
            return;
        }
        if command == "Reset workspace layout" {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::ResetWorkspace);
            return;
        }
        if command == "Surfaces…" {
            self.open_surface_attributes();
            return;
        }
        if command == "Keyboard Shortcuts…" {
            self.open_keyboard_shortcuts();
            return;
        }
        if command == "Customize work environment…" {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Environment);
            return;
        }
        if command == "MCP Settings…" {
            self.mcp_settings.open = true;
            return;
        }
        if command == "Model Audit…" {
            self.open_model_audit();
            return;
        }
        if command == "Story Elevations…" {
            self.open_story_elevations();
            return;
        }
        if command == "AI Operations…" {
            self.automation_window = true;
            return;
        }
        if command == "Save As…" {
            self.file_action = Some(FileAction::Save);
            return;
        }
        if let Some(
            action @ (interop_menu::InteropAction::ImportIfc
            | interop_menu::InteropAction::ImportCad
            | interop_menu::InteropAction::ImportSkp),
        ) = interop_menu::interop_action_for_label(&command)
        {
            self.perform_interop_import(action, None);
            return;
        }
        if matches!(command.as_str(), "Column" | "Beam" | "Roof") {
            self.activate_named_tool(&command);
            return;
        }
        if self.external_content_command(&command) {
            return;
        }
        if edit_menu::EDIT_GROUPS
            .iter()
            .any(|(_, items)| items.contains(&command.as_str()))
        {
            self.dispatch_edit(&command);
            return;
        }
        self.command_dialog_tab = 0;
        self.command_dialog_name = command.clone();
        self.command_dialog = Some(command.clone());
        self.host.document.editor.status = format!("{command} · configuration preview");
    }
    fn activate_stair_tool(&mut self) {
        self.host.document.editor.set_tool(Tool::Stair);
        self.preview_tool = None;
        self.tracker_locked = false;
        self.stair_settings_draft = self.host.document.editor.stair_spec.clone();
        self.stair_settings_error.clear();
        self.stair_settings_open = true;
    }
    fn activate_polyline_tool(&mut self) {
        self.host.document.editor.set_tool(Tool::Polyline);
        self.preview_tool = None;
        self.tracker_locked = false;
    }
    fn apply_element_settings(&mut self) -> Result<(), String> {
        // A rejected governance/geometry commit must leave the live inspector
        // draft and its baseline untouched, even if an unlock was already
        // committed earlier in the same round.
        let draft_before = self.draft.clone();
        let draft_source_before = self.draft_source.clone();
        let result = self.apply_element_settings_inner();
        if result.is_err() {
            self.draft = draft_before;
            self.draft_source = draft_source_before;
        }
        result
    }

    fn apply_element_settings_inner(&mut self) -> Result<(), String> {
        let mut element = self
            .element_settings
            .clone()
            .ok_or_else(|| "No element settings are open".to_string())?;
        let pending_key = {
            let trimmed = self.element_settings_semantic_key.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let pending_scope = {
            let trimmed = self.element_settings_scope.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let current = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|item| item.id == element.id)
            .cloned()
            .ok_or_else(|| "Element no longer exists".to_string())?;
        // A single target commits through the Core atomic primitive: unlock,
        // semantic_key/scope, geometry and the new lock become ONE history
        // entry, and a rejected step leaves no half-applied unlock behind.
        // A real multi-selection keeps `SelectionSettings::apply`, whose
        // relative-increment merge fans the same delta out to every target.
        let single_target = self
            .selection_settings
            .as_ref()
            .is_none_or(|settings| settings.count() <= 1);
        if single_target {
            self.commit_element_settings_atomic(&element, pending_key, pending_scope)?;
        } else {
            self.commit_selection_element_settings(
                &mut element,
                pending_key,
                pending_scope,
                current.manual_lock,
            )?;
        }
        if let Some(updated) = &self.element_settings {
            self.element_settings_semantic_key = updated.semantic_key.clone().unwrap_or_default();
            self.element_settings_scope = updated.scope.clone().unwrap_or_default();
        }
        self.draft_id = None;
        self.element_settings_error.clear();
        self.host.document.editor.status =
            "Element settings applied · Plan and 3D views synchronized".into();
        Ok(())
    }

    /// One atomic settings commit for the focused element. The Core primitive
    /// plans unlock -> semantic_key/scope -> geometry -> relock and validates
    /// the whole candidate before committing, so a rejected round keeps both
    /// the model and the history stack exactly as they were.
    fn commit_element_settings_atomic(
        &mut self,
        element: &Element,
        pending_key: Option<String>,
        pending_scope: Option<String>,
    ) -> Result<(), String> {
        let update = openarchi_core::governance::ElementGovernanceUpdate {
            semantic_key: Some(pending_key),
            manual_lock: Some(element.manual_lock),
            scope: Some(pending_scope),
        };
        self.host
            .document
            .editor
            .apply_element_settings_atomic(
                element,
                update,
                &openarchi_core::governance::MutationPolicy::human_default(),
            )
            .map_err(|error| error.message)?;
        let Some(committed) = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|item| item.id == element.id)
            .cloned()
        else {
            return Ok(());
        };
        if let Some(source) = self.draft_source.as_mut()
            && source.id == committed.id
        {
            source.semantic_key = committed.semantic_key.clone();
            source.manual_lock = committed.manual_lock;
            source.scope = committed.scope.clone();
        }
        if let Some(draft) = self.draft.as_mut()
            && draft.id == committed.id
        {
            draft.semantic_key = committed.semantic_key.clone();
            draft.manual_lock = committed.manual_lock;
            draft.scope = committed.scope.clone();
        }
        if self.selection_settings.is_some() {
            let selected = self.host.document.editor.ordered_selection_ids();
            if selected.contains(&committed.id) {
                self.selection_settings = crate::element_settings::SelectionSettings::new(
                    &self.host.document.editor,
                    committed.id,
                    &selected,
                )
                .ok();
            }
        }
        self.element_settings = Some(committed);
        Ok(())
    }

    /// Multi-selection keeps the UI-layer relative-increment path: unlock,
    /// then semantic_key/scope, then the merged geometry delta for every
    /// target, then the new lock. Collapsing that into one history entry needs
    /// `apply_atomic_commands` aggregation and stays out of this round.
    fn commit_selection_element_settings(
        &mut self,
        element: &mut Element,
        pending_key: Option<String>,
        pending_scope: Option<String>,
        was_locked: bool,
    ) -> Result<(), String> {
        let target_locked = element.manual_lock;
        let unlocking = was_locked && !target_locked;
        let locking = !was_locked && target_locked;
        // Unlock first so the same round can edit geometry while the element
        // is still unblocked.
        if unlocking {
            self.apply_element_governance_fields(
                element,
                openarchi_core::governance::ElementGovernanceUpdate {
                    manual_lock: Some(false),
                    ..Default::default()
                },
            )?;
            self.element_settings = Some(element.clone());
        }
        if pending_key != element.semantic_key || pending_scope != element.scope {
            self.apply_element_governance_fields(
                element,
                openarchi_core::governance::ElementGovernanceUpdate {
                    semantic_key: Some(pending_key),
                    manual_lock: None,
                    scope: Some(pending_scope),
                },
            )?;
            self.element_settings = Some(element.clone());
        }
        // Geometry commits only after any unlock, and always carries the
        // committed lock value so an UpdateElement never toggles the lock as a
        // side effect. A new lock is applied last, after geometry.
        let current_lock = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|item| item.id == element.id)
            .is_some_and(|item| item.manual_lock);
        let mut geometry = element.clone();
        geometry.manual_lock = current_lock;
        if let Some(settings) = &mut self.selection_settings {
            settings.apply(&mut self.host.document.editor, &geometry)?;
            self.element_settings = Some(settings.original.clone());
        }
        if locking {
            self.apply_element_governance_fields(
                element,
                openarchi_core::governance::ElementGovernanceUpdate {
                    manual_lock: Some(true),
                    ..Default::default()
                },
            )?;
            self.element_settings = Some(element.clone());
        }
        Ok(())
    }

    /// Cmd/Ctrl+Z is the history shortcut; the same keystroke is consumed by
    /// `edit_shortcuts` later in this frame.
    fn history_shortcut_requested(ctx: &Context) -> bool {
        // Read the events rather than `input.modifiers`: a synthetic or
        // replayed frame may carry the chord only on the key event itself.
        ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(
                    event,
                    Event::Key {
                        key: Key::Z,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.command
                )
            })
        })
    }

    /// A live drag keeps its own pre-drag project snapshot outside the history
    /// stack, so Undo/Redo must never run on top of that preview: cancel and
    /// roll it back first, then let the history command apply to the last
    /// committed model. Previews never enter the undo stack themselves.
    fn cancel_active_drag_before_history(&mut self) -> bool {
        let mut cancelled = false;
        if let Some((before, _, _)) = self.drag.take() {
            self.host.document.editor.project = before;
            cancelled = true;
        }
        if let Some(edit) = self.wall_edit.as_mut()
            && let Some((before, _)) = edit.drag.take()
        {
            self.host.document.editor.project = before;
            cancelled = true;
        }
        cancelled
    }

    fn screen_to_ground(
        camera: &Camera,
        viewport: Rect,
        pos: Pos2,
        elevation: f64,
    ) -> Option<Point> {
        let ndc = [
            (pos.x - viewport.left()) / viewport.width() * 2. - 1.,
            1. - (pos.y - viewport.top()) / viewport.height() * 2.,
        ];
        camera.point_on_horizontal_plane(
            ndc.map(f64::from),
            viewport.aspect_ratio().into(),
            elevation,
        )
    }
    fn shortcuts(&mut self, ctx: &Context) {
        // Native object modals own their dismissal, like the ordinary settings
        // dialogs. Never let one Escape also exit the underlying tool.
        if self.host.object_tool.open || self.gsm_manager_open() {
            return;
        }
        if self.cutaway_shortcuts(ctx) {
            return;
        }
        if Self::canvas_context_menu_escape(ctx) {
            return;
        }
        if self.drawing_text_escape(ctx) {
            return;
        }
        if self.drafting_creation_shortcuts(ctx) {
            return;
        }
        if self.cad_canvas_shortcuts(ctx) {
            return;
        }
        if self.measurement_shortcuts(ctx) {
            return;
        }
        self.cancel_pointer_drag_outside_scope();
        let drag_ime_input = self.pointer_drag_ime_owns_input(ctx);
        let drawing_ime_input = self.drawing_ime_owns_input(ctx);
        if self.drawing_backtrack_shortcut(ctx, drawing_ime_input) {
            return;
        }
        if !ctx.input(|i| i.focused) {
            self.cancel_canvas_pick();
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            let editing = self.canvas_editing_owns_input();
            if self.cancel_canvas_pick() && !editing {
                return;
            }
        }
        if self.navigation_shortcuts(ctx) {
            return;
        }
        if self.process_ui.preview.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                if self
                    .process_ui
                    .preview
                    .as_ref()
                    .is_some_and(|p| p.sent_target.is_some())
                {
                    self.process_ui.status =
                        "Original operation retained; inspect it in Operations.".into();
                }
                self.process_ui.preview = None;
            }
            return;
        }
        if self.research_ui.canvas_move.is_some() {
            let conflict = !self.parametric_canvas_context_current();
            if conflict
                || ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused)
                || self.view != View::Plan
            {
                self.cancel_parametric_canvas_move(conflict);
            }
            return;
        }
        // Personal configuration owns keyboard input independently of canvas focus.
        // Do not cancel/commit the model gesture when closing this settings window.
        if self.workbench.configuration_open {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                if self.workbench.shortcut_recording.take().is_none() {
                    self.workbench.configuration_open = false;
                    self.workbench.configuration_draft = None;
                }
            }
            return;
        }
        if self.site_dialog.is_some() {
            return;
        }
        // A placement ghost is idle tool feedback, not a modal keyboard owner.
        // Only an actual selected-parameter draft owns cancellation here.
        if self.gsm_parameter_editing() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.gsm_cancel_insertion();
            }
            return;
        }
        if self.mass_surface_active() {
            if ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused)
                || self.view == View::Plan
                || self.host.document.editor.tool != Tool::Select
            {
                self.cancel_mass_surface();
                ctx.memory_mut(|m| m.surrender_focus(Id::new("mass_surface_offset")));
            }
            return;
        }
        if self.mass_parameter_editing() {
            if ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused) {
                self.cancel_mass_parameters(ctx);
            }
            return;
        }
        if self.mass_push_pull_active() {
            if ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused)
                || self.view == View::Plan
                || self.host.document.editor.tool != Tool::Select
            {
                self.cancel_mass_push_pull();
                self.cancel_mass_surface();
            }
            return;
        }
        if self.mass_push_pull.enabled && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.cancel_mass_push_pull();
            self.cancel_mass_surface();
            return;
        }
        if self.opening_resize.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused)
                || self.view == View::Plan
                || self.host.document.editor.tool != Tool::Select
            {
                self.opening_resize = None;
                self.host.document.editor.status = "Opening resize cancelled".into();
            }
            return;
        }
        // A focus transition can arrive in the same frame as queued key events.
        // Background windows must not apply document or tool shortcuts.
        if !ctx.input(|input| input.focused) {
            return;
        }
        if matches!(self.view, View::Figure(_)) {
            self.figure_shortcuts(ctx);
            return;
        }
        if self.host.document.editor.tool == Tool::Select
            && self.drawings_ui.mode.is_none()
            && self.drawings_ui.canvas_selected
            && ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace))
        {
            self.delete_selected_drawing();
            return;
        }

        if self.drawings_ui.mode.is_some()
            || self.drawings_ui.open
            || self.reference_ui.pending.is_some()
        {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.drawings_ui.cancel();
                self.reference_ui.pending = None;
            }
            return;
        }
        if let Some(insert) = self.wall_insert.as_mut() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.wall_insert = None;
                self.wall_edit_palette_rect = None;
                self.host.document.editor.status = "Edit cancelled".into();
            } else if ctx.input(|i| i.key_pressed(Key::P)) {
                insert.cycle(ctx.input(|i| i.modifiers.shift));
            } else if ctx.input(|i| i.key_pressed(Key::Enter)) {
                insert.confirm = true;
            }
            return;
        }

        if self.reshape_session.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.reshape_session = None;
                self.host.document.editor.status = "Reshape cancelled".into();
            }
            return;
        }
        if self.pointer_drag.is_some() {
            if drag_ime_input || self.canvas_keyboard_blocked_ctx(ctx) {
                return;
            }
            // The canvas owns this session. Tab changes Tracker fields, so it
            // must not also navigate to a toolbar button and retain its focus
            // after placement (which would block the next Undo/Save shortcut).
            ctx.memory_mut(|memory| {
                memory.move_focus(egui::FocusDirection::None);
                if let Some(id) = memory.focused() {
                    memory.surrender_focus(id);
                }
            });
            if ctx.input(|i| i.key_pressed(Key::Escape))
                && !self.cancel_pointer_drag_input(ctx.input(|i| i.modifiers.shift))
            {
                self.finish_pointer_drag();
            } else if ctx.input(|i| i.key_pressed(Key::Backspace)) && !self.pointer_drag_has_input()
            {
                self.finish_pointer_drag();
            }
            return;
        }
        if self.edit_dialog.is_some() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.edit_dialog = None;
            }
            return;
        }
        if self.trace.pointer_mode_active() {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.trace.cancel_pointer_modes();
                self.host.document.editor.status = "Trace pointer mode cancelled".into();
            }
            return;
        }
        if self.orientation_pick_active && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.cancel_orientation_pick();
            return;
        }
        if self.rotated_grid_tool.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.rotated_grid_tool = None;
            self.host.document.editor.status = "Set Rotated Grid cancelled".into();
            return;
        }
        if (self.pick_armed || self.inject_armed) && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.disarm_transfer();
            return;
        }
        if self.guide_shortcuts(ctx) {
            return;
        }
        if self.wall_settings_dialog.is_some() && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.wall_settings_dialog = None;
            self.host.document.editor.status =
                self.language.translate("Wall Settings cancelled").into();
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            // Text fields, IME and popups get the first cancellation. Do not
            // discard accepted drawing input while dismissing those surfaces.
            if drawing_ime_input || ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
                return;
            }
            if self.canvas_selection_box.take().is_some() {
                return;
            }
            let auxiliary_input_active = !self.marquee_points.is_empty()
                || self.marquee_preview.is_some()
                || self.marquee_3d_preview.is_some()
                || !self.marquee_3d_points.is_empty()
                || self.drag.is_some()
                || self.wall_edit.is_some()
                || self.stair_settings_open
                || self.element_settings.is_some()
                || self.wall_settings_dialog.is_some()
                || self.command_dialog.is_some()
                || self.orientation_pick_active
                || self.plan_option_dialog.is_some()
                || self.file_action.is_some()
                || self.ifc_import.open
                || self.skp_import.open;
            let operation_in_progress =
                self.host.document.editor.model_input_active() || auxiliary_input_active;
            let drawing_escape = self
                .host
                .document
                .editor
                .escape_drawing(auxiliary_input_active);
            if operation_in_progress {
                if let Some((before, _, _)) = self.drag.take() {
                    self.host.document.editor.project = before;
                }

                if let Some(edit) = self.wall_edit.take()
                    && let Some((before, _)) = edit.drag
                {
                    self.host.document.editor.project = before;
                }
                self.host.document.editor.cancel_wall_draft();
                self.host.document.editor.cancel_polyline();
                self.marquee_points.clear();
                self.marquee_preview = None;
                self.marquee_3d_preview = None;
                self.marquee_3d_points.clear();
                self.marquee_3d_cursor = None;
                self.stair_settings_open = false;
                self.element_settings = None;
                self.element_settings_semantic_key.clear();
                self.element_settings_scope.clear();
                self.element_settings_error.clear();
                self.wall_settings_dialog = None;
                self.command_dialog = None;
                self.orientation_pick_active = false;
                self.orientation_pick_start = None;
                self.plan_option_dialog = None;
                self.file_action = None;
                self.file_error.clear();
                self.tracker_locked = false;
            }
            if drawing_escape != crate::drawing_input::DrawingEscape::NotDrawing
                || self.preview_tool.is_some()
            {
                // One transition per press: cancel accepted input, or select
                // when idle. Completed geometry and selection stay untouched.
                self.preview_tool = None;
                if self.host.document.editor.tool != Tool::Object {
                    self.gsm_cancel_insertion();
                }
                self.clear_drawing_feedback();
                ctx.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::Escape);
                });
                self.tracker_locked = false;
                return;
            }
            if operation_in_progress {
                return;
            }
            if !self.host.document.editor.selected_ids.is_empty() {
                self.host.document.editor.set_selection(Vec::new());
                self.host.document.editor.status = "Selection cleared".into();
                return;
            }
            if self.host.document.editor.marquee.is_some() {
                self.host.document.editor.remove_marquee();
                self.marquee_points.clear();
                self.marquee_preview = None;
                return;
            }
            self.tracker_locked = false;
            self.preview_tool = None;
        }
        if ctx.egui_wants_keyboard_input()
            || self.file_action.is_some()
            || self.ifc_import.open
            || self.skp_import.open
            || self.help
            || self.close_prompt
            || self.recovery_open
            || self.element_settings.is_some()
            || self.layer_settings.is_some()
            || self.stair_settings_open
            || self.grid_dialog.is_some()
            || self.wall_settings_dialog.is_some()
            || self.command_dialog.is_some()
            || self.plan_option_dialog.is_some()
            || self.transfer_dialog.is_some()
            || self.guide_ui.values.is_some()
        {
            return;
        }
        if self.personal_shortcuts(ctx) {
            return;
        }
        if !self.shortcut_overridden("tool.measure")
            && ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::M) || i.consume_key(Modifiers::SHIFT, Key::M)
            })
        {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Measure);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S)) {
            self.open_command_preview("Save As…".into());
            return;
        }
        if Self::history_shortcut_requested(ctx) {
            self.cancel_active_drag_before_history();
        }
        if self.edit_shortcuts(ctx) {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::S)) {
            self.toggle_grid_snap();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::S)) {
            let settings = &mut self.host.document.editor.project.grid_settings;
            settings.snap_mode = match settings.snap_mode {
                crate::grids::GridSnapMode::None => crate::grids::GridSnapMode::SnapGrid,
                crate::grids::GridSnapMode::SnapGrid => {
                    crate::grids::GridSnapMode::ConstructionGrid
                }
                crate::grids::GridSnapMode::ConstructionGrid => crate::grids::GridSnapMode::None,
            };
            settings.grid_snap_enabled =
                !matches!(settings.snap_mode, crate::grids::GridSnapMode::None);
            self.host.document.editor.status = self
                .language
                .translate(settings.snap_mode.label_key())
                .into();
        }
        if !self.host.document.editor.selected_ids.is_empty()
            && self.host.document.editor.anchor.is_none()
            && self.host.document.editor.polyline_points.is_empty()
            && self.drag.is_none()
        {
            let large = ctx.input(|i| i.modifiers.shift);
            let settings = self.host.document.editor.project.grid_settings.clone();
            let mut nudge = |dx: f64, dy: f64| {
                let revision = self.host.document.editor.revision;
                self.host.document.editor.move_selection(Point::new(dx, dy));
                if self.host.document.editor.revision != revision {
                    self.host.document.editor.status = "Selection nudged".into();
                }
            };
            for (key, dx, dy) in [
                (Key::ArrowLeft, -1.0, 0.0),
                (Key::ArrowRight, 1.0, 0.0),
                (Key::ArrowUp, 0.0, 1.0),
                (Key::ArrowDown, 0.0, -1.0),
            ] {
                let modifiers = if large {
                    Modifiers::SHIFT
                } else {
                    Modifiers::NONE
                };
                if ctx.input_mut(|i| i.consume_key(modifiers, key)) {
                    let x = if dx == 0.0 {
                        0.0
                    } else {
                        settings.nudge_distance(true, large) * dx
                    };
                    let y = if dy == 0.0 {
                        0.0
                    } else {
                        settings.nudge_distance(false, large) * dy
                    };
                    nudge(x, y);
                }
            }
        }
        if self.host.document.editor.tool == Tool::Wall
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            match self
                .host
                .document
                .editor
                .wall_settings
                .geometry
                .geometry_method
            {
                WallGeometryMethod::Continuous | WallGeometryMethod::Polygonal => {
                    if self.tracker_locked {
                        if let Some(anchor) = self.host.document.editor.anchor {
                            let point = self.tracker_target(anchor);
                            self.host.document.editor.click(point, 0.);
                        }
                    } else if let Err(error) = self.host.document.editor.finish_wall(None) {
                        self.host.document.editor.status = localized_error(self.language, &error);
                    }
                }
                WallGeometryMethod::Single | WallGeometryMethod::Rectangular => {
                    if let Some(anchor) = self.host.document.editor.anchor {
                        let point = self.tracker_target(anchor);
                        if let Err(error) = self.host.document.editor.finish_wall(Some(point)) {
                            self.host.document.editor.status =
                                localized_error(self.language, &error);
                        }
                    }
                }
            }
            self.tracker_locked = false;
            self.draft_id = None;
        }
        if self.host.document.editor.tool == Tool::Polyline
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
        {
            if self.tracker_locked {
                if let Some(anchor) = self.host.document.editor.polyline_points.last().copied() {
                    let point = self.tracker_target(anchor);
                    self.commit_polyline_point(point, 0.01);
                }
            } else {
                self.finish_polyline();
            }
        }
        if !self.shortcut_overridden("file.save")
            && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S))
        {
            self.request_project_save();
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O)) {
            self.file_action = Some(FileAction::Open);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L))
            && self.layer_settings.is_none()
        {
            self.open_layer_settings();
        }
        if ctx.input(|i| i.modifiers.command || i.modifiers.alt) {
            return;
        }
        for (key, t) in [
            (Key::V, Tool::Select),
            (Key::W, Tool::Wall),
            (Key::L, Tool::Slab),
            (Key::P, Tool::Polyline),
        ] {
            if !match t {
                Tool::Select => self.shortcut_overridden("tool.select"),
                Tool::Wall => self.shortcut_overridden("tool.wall"),
                _ => false,
            } && ctx.input(|i| i.key_pressed(key))
            {
                self.host.document.editor.set_tool(t);
                self.preview_tool = None;
                self.tracker_locked = false;
            }
        }
        if ctx.input(|i| i.key_pressed(Key::S)) {
            self.activate_stair_tool();
        }
        if self.host.document.editor.wall_draft_active()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete))
        {
            self.host.document.editor.cancel_wall_draft();
            self.host.document.editor.status = "Wall cancelled".into();
            self.tracker_locked = false;
            return;
        }
        if ctx.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Delete)
                || i.consume_key(Modifiers::NONE, Key::Backspace)
        }) {
            self.dispatch_edit("Delete");
        }
        if ctx.input(|i| i.key_pressed(Key::F)) {
            self.navigation_fit();
        }
        if !self.shortcut_overridden("view.plan") && ctx.input(|i| i.key_pressed(Key::F2)) {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Plan);
            self.host.document.editor.status = "Floor plan · F2".into();
        }
        if !self.shortcut_overridden("view.model") && ctx.input(|i| i.key_pressed(Key::F3)) {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Model);
            self.host.document.editor.status = "Perspective 3D · F3".into();
        }
        if ctx.input(|i| i.key_pressed(Key::F5)) {
            let ids = self.host.document.editor.selection_ids();
            if self.host.document.editor.marquee.is_some() {
                self.show_marquee_3d = true;
                self.marquee_outside = false;
                self.fit_marquee();
                self.host.document.editor.status =
                    "Showing clipped Marquee volume in perspective 3D · F5".into();
            } else if !ids.is_empty() {
                self.show_marquee_3d = true;
                self.fit_selection();
                self.host.document.editor.status =
                    "Showing selected elements in perspective 3D · F5".into();
            } else {
                self.host.document.editor.status =
                    "Select elements or define a Marquee before F5".into();
            }
        }
        if !self.shortcut_overridden("view.plan") && ctx.input(|i| i.key_pressed(Key::Num1)) {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Plan);
        }
        if ctx.input(|i| i.key_pressed(Key::Num2)) {
            self.ensure_canvas_selection_mode();
            self.view = View::Split;
        }
        if !self.shortcut_overridden("view.model") && ctx.input(|i| i.key_pressed(Key::Num3)) {
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Model);
        }
    }
    fn fit(&mut self) {
        if let Some(id) = self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet
        {
            self.fit_worksheet(id);
            return;
        }
        let mut pts: Vec<_> = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                geometry::element_on_plan_story(
                    &self.host.document.editor.project,
                    e,
                    self.host.document.editor.story,
                ) && e.worksheet
                    == self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet
            })
            .flat_map(|e| {
                if matches!(
                    e.shape,
                    Shape::Column {
                        inclination: Some(_),
                        ..
                    }
                ) {
                    geometry::element_plan_outline_on_story(
                        &self.host.document.editor.project,
                        e,
                        self.host.document.editor.story,
                    )
                } else {
                    geometry::element_footprint(&self.host.document.editor.project, e).to_vec()
                }
            })
            .collect();
        if let Some(terrain) = &self.host.document.editor.project.site.terrain {
            pts.extend(
                terrain
                    .geometry
                    .vertices
                    .iter()
                    .map(|v| Point::new(v[0], v[1])),
            );
        }
        if pts.is_empty() {
            self.plan_center = Point::new(0., 0.);
        } else {
            let min = pts
                .iter()
                .fold(Point::new(f64::INFINITY, f64::INFINITY), |a, b| {
                    Point::new(a.x.min(b.x), a.y.min(b.y))
                });
            let max = pts
                .iter()
                .fold(Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |a, b| {
                    Point::new(a.x.max(b.x), a.y.max(b.y))
                });
            self.plan_center = Point::new((min.x + max.x) / 2., (min.y + max.y) / 2.);
            self.plan_scale = (420. / (max.x - min.x).max(max.y - min.y).max(5.)).clamp(4., 140.);
        }
        self.fit_model_contents();
    }
    fn fit_model_contents(&mut self) {
        self.fit_model_contents_for_aspect(self.navigation_model_aspect());
    }
    fn fit_model_contents_for_aspect(&mut self, aspect: f64) {
        let selected = self.host.document.editor.selection_ids();
        let filter = self.model_view_filter(&selected);
        let view = crate::render::SceneView {
            selected: &selected,
            hovered: None,
            story: filter.story,
            marquee: filter.marquee,
            outside_marquee: filter.outside_marquee,
            selection_only: filter.selection_only,
        };
        let editor = &self.host.document.editor;
        let scene = editor
            .with_geometry_read(|read| {
                crate::render::prepare_scene(&editor.project, view, Some(read))
            })
            .unwrap_or_else(|_| crate::render::prepare_scene(&editor.project, view, None));
        let mut points: Vec<_> = scene.framing_points().collect();
        // Authored objects are the requested fit target. Reference drawings remain
        // displayed, but neither their metadata nor construction aids shrink objects.
        // A reference-only 3D view still fits its actual visible lines.
        if points.is_empty() {
            for reference in crate::cad_reference::model_display::references(&editor.project) {
                let u = reference.underlay;
                if let Some(data) = editor
                    .project
                    .drawings
                    .cad_sources
                    .iter()
                    .find(|s| s.id == u.source)
                    .and_then(|s| s.data.as_ref())
                {
                    points.extend(u.model_segments_at(data, &reference.transform).flatten());
                }
            }
        }
        if !self.camera.fit_points(&points, aspect) {
            self.camera.target = Camera::default().target;
            self.camera.span = Camera::default().span;
        }
    }
    fn fit_marquee(&mut self) {
        let Some(area) = &self.host.document.editor.marquee else {
            return;
        };
        if area.vertices.is_empty() {
            return;
        }
        let min = area
            .vertices
            .iter()
            .fold(Point::new(f64::INFINITY, f64::INFINITY), |a, p| {
                Point::new(a.x.min(p.x), a.y.min(p.y))
            });
        let max = area
            .vertices
            .iter()
            .fold(Point::new(f64::NEG_INFINITY, f64::NEG_INFINITY), |a, p| {
                Point::new(a.x.max(p.x), a.y.max(p.y))
            });
        let z = area.z_range.map_or(
            self.host.document.editor.project.elevation(area.story) + 1.,
            |(a, b)| (a + b) * 0.5,
        );
        self.camera.target = glam::DVec3::new((min.x + max.x) * 0.5, (min.y + max.y) * 0.5, z);
        self.camera.span = ((max.x - min.x).max(max.y - min.y) * 1.7).max(6.);
        self.view = View::Model;
    }
    fn fit_selection(&mut self) {
        let ids = self.host.document.editor.selection_ids();
        let elements: Vec<_> = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .collect();
        if elements.is_empty() {
            return;
        }
        let bounds: Vec<_> = elements
            .iter()
            .flat_map(|e| geometry::corners(&self.host.document.editor.project, e))
            .collect();
        let lo = bounds
            .iter()
            .copied()
            .fold(glam::DVec3::splat(f64::INFINITY), glam::DVec3::min);
        let hi = bounds
            .iter()
            .copied()
            .fold(glam::DVec3::splat(f64::NEG_INFINITY), glam::DVec3::max);
        self.camera.target = (lo + hi) * 0.5;
        let radius = (hi - lo).length() * 0.5;
        self.camera.span = (2. * radius / 22.5_f64.to_radians().cos() * 1.1).max(8.);
        self.view = View::Model;
    }
    fn workspace(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        surface_picker_ui::bind(
            &ctx,
            &self.host.document.editor,
            self.host.object_tool.generation,
        );
        self.sync_trace_context();
        if (self.trace.pointer_mode_active() || self.trace.split_axis.is_some())
            && (!ctx.input(|i| i.focused)
                || self.view != View::Plan
                || self
                    .trace
                    .tool_on_entry
                    .is_some_and(|tool| tool != self.host.document.editor.tool))
        {
            self.trace.cancel_pointer_modes();
        }
        self.poll_control_pack(&ctx);
        self.handle_close_request(&ctx);
        self.sync_window_title(&ctx);
        #[cfg(target_os = "macos")]
        {
            for action in native_menu::take_pending() {
                self.perform_menu_action(action, &ctx);
            }
            self.sync_native_menu(&ctx);
        }
        let file_open_cancelled = self.cancel_open_with_escape(&ctx);
        // Observe composition lifecycle even when a modal suppresses shortcuts.
        self.drawing_ime_owns_input(&ctx);
        self.cancel_pointer_drag_outside_scope();
        if !file_open_cancelled
            && self.file_action.is_none()
            && !self.ifc_import.open
            && !self.skp_import.open
            && self.site_dialog.is_none()
            && !self.help
            && !self.close_prompt
            && !self.recovery_open
            && self.element_settings.is_none()
            && self.layer_settings.is_none()
            && !self.stair_settings_open
            && self.grid_dialog.is_none()
        {
            self.shortcuts(&ctx);
        }
        self.top(ui);
        self.agent_write_request_banner(ui);
        self.ai_workspace_header(ui);
        self.workbench_ui(ui);
        self.design_process_window(&ctx);
        self.design_review_window(&ctx);
        self.project_sources_ui(&ctx);
        self.source_review_window(&ctx);
        self.program_window(&ctx);
        self.evidence_window(&ctx);
        self.rules_window(&ctx);
        self.checks_window(&ctx);
        self.rule_register_window(&ctx);
        self.terrain_window(&ctx);
        self.site_reference_ui(&ctx);
        self.project_conditions_window(&ctx);
        self.zone_analysis_ui(&ctx);
        egui::Panel::bottom("status")
            .frame(
                Frame::new()
                    .fill(CHROME)
                    .inner_margin(Margin::symmetric(10, 5)),
            )
            .show(ui, |ui| {
                if Self::compact_viewport(&ctx) {
                    ui.add(egui::Label::new(self.displayed_status_text()).truncate());
                    return;
                }
                ui.horizontal(|ui| {
                    let ready_label = if self.ai_workspace.enabled {
                        self.language.translate("AI READY")
                    } else {
                        self.language.translate("READY")
                    };
                    ui.label(RichText::new(ready_label).color(ACCENT).strong());
                    ui.add(
                        egui::Label::new(RichText::new(self.displayed_status_text()).size(11.))
                            .truncate(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let active_branch = self.host.active_branch_name();
                        // Always show one lightweight branch capsule, including
                        // the default base branch with zero created branches.
                        let (label, fg, bg, border, tip) = if let Some(branch) =
                            active_branch.as_deref()
                        {
                            (
                                format!("{}: {branch}", self.language.translate("Branch")),
                                theme::BRANCH_FG,
                                theme::BRANCH_BG,
                                theme::BRANCH_ACCENT,
                                self.language.translate(
                                    "Active design branch (main save locked). Click to manage or switch branches.",
                                ),
                            )
                        } else {
                            (
                                format!(
                                    "{}: {}",
                                    self.language.translate("Branch"),
                                    self.language.translate("Base branch")
                                ),
                                theme::BRANCH_FG,
                                theme::BRANCH_BG,
                                theme::BRANCH_ACCENT,
                                self.language
                                    .translate("Default base branch. Click to manage branches."),
                            )
                        };
                        if ui
                            .add(
                                Button::new(RichText::new(label).small().strong().color(fg))
                                    .fill(bg)
                                    .stroke(Stroke::new(1.0, border))
                                    .corner_radius(theme::RADIUS_PILL),
                            )
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.branch_manager_open = !self.branch_manager_open;
                        }
                        // Keep clear breathing room between the branch capsule
                        // and the coordinate/count readout.
                        ui.add_space(12.);
                        let dimension_style = self
                            .host
                            .document
                            .editor
                            .project
                            .plan_options
                            .dimension_style;
                        ui.label(
                            RichText::new(format!(
                                "X {}   Y {}   |   {}",
                                dimension_style.format_signed_length(self.hover_point.x),
                                dimension_style.format_signed_length(self.hover_point.y),
                                self.element_count_label(
                                    self.host
                                        .document
                                        .editor
                                        .project
                                        .elements
                                        .iter()
                                        .filter(|e| e.worksheet
                                            == self
                                                .host
                                                .document
                                                .editor
                                                .project
                                                .plan_options
                                                .active_worksheet)
                                        .count()
                                )
                            ))
                            .monospace()
                            .size(10.)
                            .color(MUTED),
                        );
                    });
                });
            });
        if self.quick_options_visible && !self.ai_workspace.enabled && !Self::compact_viewport(&ctx)
        {
            self.quick_options_bar(ui);
        }
        if self.ai_workspace.enabled {
            self.ai_workspace_panel(ui);
        } else {
            self.native_workspace_ui(ui);
        }
        if self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet
            .is_some()
        {
            self.view = View::Plan;
        }
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            if !Self::compact_viewport(&ctx) {
                self.tracker(ui);
            }
            if Self::compact_viewport(&ctx) {
                self.compact_view_bar(ui);
            } else if self.ai_workspace.enabled {
                self.ai_view_bar(ui);
            } else {
                Frame::new()
                    .fill(PANEL_ALT)
                    .inner_margin(Margin::symmetric(8, 3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            Self::vector_icon_button(
                                ui,
                                "Navigator",
                                &Self::t(self.language, "Open Navigator"),
                                false,
                            );
                            ui.separator();
                            let floor_label = if let Some(sheet) = self
                                .host
                                .document
                                .editor
                                .project
                                .plan_options
                                .active_worksheet
                            {
                                format!(
                                    "{} · {}",
                                    self.language.translate("Worksheet"),
                                    self.host
                                        .document
                                        .editor
                                        .project
                                        .drawings
                                        .worksheet_name(sheet)
                                        .unwrap_or("")
                                )
                            } else {
                                format!(
                                    "F2 · {:02} · {}",
                                    self.host.document.editor.story,
                                    self.host
                                        .document
                                        .editor
                                        .project
                                        .stories
                                        .iter()
                                        .find(|s| s.id == self.host.document.editor.story)
                                        .map_or_else(
                                            || Self::t(self.language, "Floor plan"),
                                            |s| s.name.clone()
                                        )
                                )
                            };
                            let _ = Self::vector_labeled_button(
                                ui,
                                "Floor Plan",
                                &floor_label,
                                "Floor Plan · F2",
                                self.view == View::Plan,
                            )
                            .then(|| {
                                self.dispatch_workbench(crate::workbench::WorkbenchCommand::Plan)
                            });
                            let _ = Self::vector_labeled_button(
                                ui,
                                "Split",
                                &Self::t(self.language, "Split"),
                                &Self::t(self.language, "Split view"),
                                self.view == View::Split,
                            )
                            .then(|| {
                                self.ensure_canvas_selection_mode();
                                self.view = View::Split;
                            });
                            let _ = Self::vector_labeled_button(
                                ui,
                                "Perspective",
                                &format!("F3 · {}", Self::t(self.language, "3D Perspective")),
                                &format!("{} · F3", Self::t(self.language, "3D Perspective")),
                                self.view == View::Model,
                            )
                            .then(|| {
                                self.dispatch_workbench(crate::workbench::WorkbenchCommand::Model)
                            });
                            let _ = Self::vector_labeled_button(
                                ui,
                                "Elevation View",
                                &Self::t(self.language, "South Elevation"),
                                &Self::t(self.language, "South Elevation view preview"),
                                false,
                            );
                        });
                    });
            }
            if matches!(self.view, View::Model | View::Split) && !Self::compact_viewport(&ctx) {
                let canvas = ui.available_rect_before_wrap();
                let overlay_ctx = ui.ctx().clone();
                self.model_surfaces_overlay(&overlay_ctx, canvas);
            }
            let r = ui.available_rect_before_wrap();
            if r.width() > 1.0 && r.height() > 1.0 {
                self.last_canvas_aspect = f64::from(r.width() / r.height()).max(0.25);
            }
            #[cfg(test)]
            self.workbench.panel_rects.insert("view.canvas".into(), r);
            // Reset on every layout, including leaving collaboration or split
            // mode, so old floating controls never block a different canvas.
            self.navigation.control_rects = [None, None];
            match self.view {
                View::Figure(id) => self.figure_canvas(ui, id),
                View::Plan => {
                    self.navigation.control_rects[0] =
                        self.ai_canvas_navigation(ui, r, viewport_navigation::Pane::Plan);
                    self.plan(ui);
                }
                View::Model => {
                    self.navigation.control_rects[1] =
                        self.ai_canvas_navigation(ui, r, viewport_navigation::Pane::Model);
                    self.measured_model_view(ui);
                }
                View::Split => {
                    let x = r.left() + r.width() * self.split as f32;
                    let handle =
                        Rect::from_min_max(pos2(x - 3., r.top()), pos2(x + 3., r.bottom()));
                    let resp = ui.interact(handle, Id::new("view_split"), Sense::drag());
                    if resp.dragged() {
                        self.split = (self.split
                            + f64::from(ui.input(|i| i.pointer.delta().x) / r.width()))
                        .clamp(0.25, 0.75);
                    }
                    resp.on_hover_cursor(CursorIcon::ResizeHorizontal);
                    let left = Rect::from_min_max(r.min, pos2(x - 3., r.bottom()));
                    let right = Rect::from_min_max(pos2(x + 3., r.top()), r.max);
                    self.navigation.control_rects[0] =
                        self.ai_canvas_navigation(ui, left, viewport_navigation::Pane::Plan);
                    self.navigation.control_rects[1] =
                        self.ai_canvas_navigation(ui, right, viewport_navigation::Pane::Model);
                    ui.scope_builder(UiBuilder::new().max_rect(left), |ui| self.plan(ui));
                    ui.scope_builder(UiBuilder::new().max_rect(right), |ui| {
                        self.measured_model_view(ui)
                    });
                    ui.painter().rect_filled(handle, 0., LINE);
                }
            }
        });
        self.publication_window(&ctx);
        self.ifc_import_window(&ctx);
        self.skp_import_window(&ctx);
        self.file_window(&ctx);
        self.drawings_window(&ctx);
        self.schedule_window(&ctx);
        self.automation_window(&ctx);
        self.branch_manager_window(&ctx);
        self.audit_ui_window(&ctx);
        self.story_ui_window(&ctx);
        self.script_preview_window(&ctx);
        self.mcp_settings_window(&ctx);
        self.recovery_dialog(&ctx);
        self.close_window(&ctx);
        self.plan_options_dialog(&ctx);
        self.cutaway_attributes_dialog(&ctx);
        self.quick_options_palette(&ctx);
        self.gsm_object_dialogs(&ctx);
        self.element_settings_dialog(&ctx);
        self.drafting_parameters_dialog(&ctx);
        self.worksheet_parameters_dialog(&ctx);
        self.camera_parameters_dialog(&ctx);
        self.extended_viewpoint_parameters_dialog(&ctx);
        self.figure_parameters_dialog(&ctx);
        self.wall_settings_dialog(&ctx);
        self.layer_settings_dialog(&ctx);
        self.surface_attributes_dialog(&ctx);
        self.stair_settings_dialog(&ctx);
        self.command_preview_dialog(&ctx);
        self.edit_dialog_ui(&ctx);
        self.reshape_dialog(&ctx);
        if std::mem::take(&mut self.clipboard_write_pending) {
            // egui-winit emits Paste only when the OS clipboard contains text.
            // Model payload stays in the typed application clipboard.
            ctx.copy_text("OpenArchi elements".to_owned());
        }
        self.guides_dialog(&ctx);
        self.grids_dialog(&ctx);
        self.trace_palette(&ctx);
        self.transfer_settings_dialog(&ctx);
        self.trace_browse_dialog(&ctx);
        let help_edit_keys = ["Undo", "Redo", "Drag", "Drag a Copy"]
            .into_iter()
            .map(|name| self.edit_menu_label(name))
            .collect::<Vec<_>>()
            .join(" · ");
        Window::new(Self::t(self.language, "About OpenArchi")).open(&mut self.help).default_width(460.).show(&ctx, |ui| {
            if self.language == UiLanguage::SimplifiedChinese {
                ui.heading(self.language.translate("OpenArchi · 建筑设计工作台"));
                ui.label(format!("版本 {} · 原生 Rust 桌面应用", env!("CARGO_PKG_VERSION")));
                ui.label(self.language.translate("在平面图中绘制墙体、矩形楼板和二维多段线。可在二维与三维视图中选择并编辑构件，尺寸单位为米。"));
                ui.separator();
                for text in ["V 选择 · M 选区框 · W 墙 · L 楼板 · P 多段线 · S 楼梯", "多段线：逐点绘制，按 Enter 完成，Esc 取消草稿；空闲时按 Esc 返回选择", "楼梯：设置参数后在平面点击起点和终点", "Esc：绘制中取消草稿并保留工具；空闲或绘制完成后返回选择", "F2 楼层平面 · F3 三维透视", "选区框支持矩形、旋转矩形和多边形", "F5 在三维中显示选择构件或选区框裁剪体", "⌘A 选择选区框内的构件节点", "⌘Z 撤销 · ⌥⌘Z 重做 · ⌘D 拖动 · ⌥⌘D 拖动副本", "⌘S 保存 JSON · ⌘O 打开 JSON"] { ui.label(if text.contains("⌘D") { help_edit_keys.as_str() } else { text }); }
                ui.separator();
                ui.label(format!("渲染器：{}", self.gpu_name));
                ui.label(self.language.translate("原型限制：暂不支持 PDF/DWG 导出和原生 BIM 文件解析。当前助手为本地规则演示。"));
            } else {
                ui.heading(self.language.translate("OpenArchi · Architectural Design Workbench"));
                ui.label(format!("Version {} · Native Rust desktop application", env!("CARGO_PKG_VERSION")));
                ui.label(self.language.translate("Draw walls, rectangular slabs and 2D polylines in plan. Select and edit elements in plan; walls and slabs are also shown in 3D. All dimensions are metres."));
                ui.separator();
                for text in ["V · Select     M · Marquee     W · Wall     L · Slab     P · Polyline     S · Stair", "Polyline: left-click nodes, right-click to finish, click start to close; Esc cancels drawing input; when idle, Esc returns to Select", "Select a Polyline, then click a node or edge for the edit palette; drag to preview, release to commit", "Node palette: move, chamfer, fillet, move, rotate, mirror, multiply; edge palette: scale, move, rotate, mirror, multiply", "Esc · Cancel drawing input; when idle, return to Select", "F2 · Floor plan     F3 · Perspective 3D", "Marquee: rectangle, rotated rectangle or polygon", "F5 · Show selected elements or the clipped Marquee volume in 3D", "⌘A · Select elements with nodes inside Marquee", "Cmd/Ctrl+X/C/V · Cut / Copy / Paste selected elements", "Marquee controls: move area, stretch nodes, mirror, rotate, story", "Click start → click end, or type in Tracker → Create", "Drag selected elements in plan to move them", "Shift / Ortho · constrain walls to X or Y", "Right-drag · pan     Scroll · zoom     F · fit", "3D: Shift+middle-drag orbit, right-drag pan, click select", "⌘Z · Undo     ⌥⌘Z · Redo     ⌘D · Drag     ⌥⌘D · Drag a Copy", "Delete · Remove", "⌘S · Save JSON     ⌘O · Open JSON"] { ui.label(if text.contains("⌘D") { help_edit_keys.as_str() } else { text }); }
                ui.separator();
                ui.label(format!("Renderer: {}", self.gpu_name));
                ui.label(self.language.translate("Prototype limits: outside-volume filtering, PDF/DWG export and native BIM file parsing are not implemented. Local assistant is a rule-based demonstration."));
            }
        });
        // Capture confirmed state after this frame's input/commit, never its prior view.
        self.release_unused_preview_geometry();
        Self::remember_drawing_text_focus(&ctx);
        self.autosave_recovery(&ctx);
    }

    fn has_unapplied_draft(&self) -> bool {
        (self.draft.is_some() && self.draft != self.draft_source) || self.element_settings.is_some()
    }

    fn perform_branch_switch(&mut self, target: openarchi_core::application_host::BranchTarget) {
        match self.host.switch_branch(target) {
            Ok(summary) => {
                self.draft = None;
                self.draft_id = None;
                self.draft_source = None;
                self.element_settings = None;
                self.element_settings_semantic_key.clear();
                self.element_settings_scope.clear();
                self.element_settings_error.clear();
                self.selection_settings = None;
                self.design_brief_cache = None;
                self.branch_confirm_switch = None;
                self.branch_diff_view = None;
                self.branch_error.clear();
                let label = if self.host.is_on_base_branch() {
                    self.language.translate("Main").to_owned()
                } else {
                    summary.name
                };
                self.host.document.editor.status =
                    format!("{}: {label}", self.language.translate("Switched to branch"));
            }
            Err(err) => {
                self.branch_error = err.to_string();
            }
        }
    }

    fn branch_manager_window(&mut self, ctx: &Context) {
        if !self.branch_manager_open {
            return;
        }
        let mut open = self.branch_manager_open;
        let language = self.language;
        let on_base = self.host.is_on_base_branch();
        let active_name = self.host.active_branch_name();
        let branches = self.host.list_branches();
        let mut request_switch: Option<openarchi_core::application_host::BranchTarget> = None;
        let mut request_diff: Option<String> = None;
        let mut request_commit: Option<String> = None;
        let mut request_discard: Option<String> = None;
        let mut confirm_discard_now = false;
        let mut cancel_discard = false;
        let mut request_fork = false;
        let mut confirm_now = false;
        let mut cancel_confirm = false;
        Window::new(language.translate("Design Branches"))
            .open(&mut open)
            .default_width(420.)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(if let Some(name) = active_name.as_deref() {
                        format!("{}: {name} ({})", language.translate("Active branch"), language.translate("main save locked"))
                    } else {
                        language.translate("Active on Main branch").to_owned()
                    })
                    .small()
                    .color(if active_name.is_some() {
                        theme::BRANCH_ACCENT
                    } else {
                        theme::MUTED
                    }),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let prefix = if on_base { "● " } else { "" };
                    ui.strong(format!("{prefix}{}", language.translate("Main")));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(!on_base, Button::new(language.translate("Switch")))
                            .clicked()
                        {
                            request_switch =
                                Some(openarchi_core::application_host::BranchTarget::Base);
                        }
                    });
                });
                for branch in &branches {
                    ui.separator();
                    ui.horizontal(|ui| {
                        let prefix = if branch.is_active { "● " } else { "" };
                        ui.strong(format!("{prefix}{}", branch.name));
                        ui.label(
                            theme::mono_text(
                                format!("Δ{}", branch.changed_element_count),
                                theme::SIZE_MICRO,
                                theme::MUTED,
                            ),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    !branch.is_active,
                                    Button::new(language.translate("Switch")),
                                )
                                .clicked()
                            {
                                request_switch = Some(
                                    openarchi_core::application_host::BranchTarget::Named(
                                        branch.name.clone(),
                                    ),
                                );
                            }
                            if ui.button(language.translate("Diff")).clicked() {
                                request_diff = Some(branch.name.clone());
                            }
                            if ui.button(language.translate("Discard")).clicked() {
                                request_discard = Some(branch.name.clone());
                            }
                            if ui.button(language.translate("Commit")).clicked() {
                                request_commit = Some(branch.name.clone());
                            }
                        });
                    });
                }
                ui.separator();
                let fork_source = active_name
                    .as_deref()
                    .unwrap_or_else(|| language.translate("Main"));
                ui.label(
                    RichText::new(format!(
                        "{}: {fork_source}",
                        language.translate("Fork from")
                    ))
                    .small()
                    .color(theme::MUTED),
                );
                ui.horizontal(|ui| {
                    let name_resp = ui.add(
                        TextEdit::singleline(&mut self.branch_new_name)
                            .hint_text(language.translate("New branch name"))
                            .desired_width(210.),
                    );
                    let enter_pressed = name_resp.lost_focus()
                        && ui.input(|i| i.key_pressed(Key::Enter))
                        && !self.branch_new_name.trim().is_empty();
                    if enter_pressed
                        || ui
                            .add_enabled(
                                !self.branch_new_name.trim().is_empty(),
                                Button::new(language.translate("Fork branch")),
                            )
                            .clicked()
                    {
                        request_fork = true;
                    }
                });
                if let Some((name, diff)) = &self.branch_diff_view {
                    ui.separator();
                    Frame::new()
                        .fill(theme::CHROME)
                        .stroke(Stroke::new(1.0, theme::BORDER))
                        .corner_radius(theme::RADIUS_SM)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.strong(format!("{} · {name}", language.translate("Branch diff")));
                            ui.label(theme::mono_text(
                                format!(
                                    "+{}  ~{}  -{}  ({}: {})",
                                    diff.created.len(),
                                    diff.updated.len(),
                                    diff.removed.len(),
                                    language.translate("Conflicts"),
                                    diff.conflict_elements.len()
                                        + diff.conflict_domains.len()
                                        + diff.manual_locked_elements.len()
                                ),
                                theme::SIZE_SMALL,
                                if diff.would_conflict() {
                                    theme::WARNING
                                } else {
                                    theme::INK
                                },
                            ));
                        });
                }
                if self.branch_confirm_switch.is_some() {
                    ui.separator();
                    Frame::new()
                        .fill(theme::WARNING_BG)
                        .stroke(Stroke::new(1.0, theme::WARNING))
                        .corner_radius(theme::RADIUS_SM)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(language.translate(
                                    "Unapplied inspector or dialog draft edits will be discarded when switching branches.",
                                ))
                                .color(Color32::WHITE),
                            );
                            ui.horizontal(|ui| {
                                if ui.button(language.translate("Discard and switch")).clicked() {
                                    confirm_now = true;
                                }
                                if ui.button(language.translate("Cancel")).clicked() {
                                    cancel_confirm = true;
                                }
                            });
                        });
                }
                if let Some(name) = &self.branch_confirm_discard {
                    ui.separator();
                    Frame::new()
                        .fill(theme::WARNING_BG)
                        .stroke(Stroke::new(1.0, theme::WARNING))
                        .corner_radius(theme::RADIUS_SM)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} {name}?",
                                    language.translate("Discard branch")
                                ))
                                .color(Color32::WHITE),
                            );
                            ui.horizontal(|ui| {
                                if ui.button(language.translate("Discard")).clicked() {
                                    confirm_discard_now = true;
                                }
                                if ui.button(language.translate("Cancel")).clicked() {
                                    cancel_discard = true;
                                }
                            });
                        });
                }
                if !self.branch_error.is_empty() {
                    ui.colored_label(theme::ERROR, &self.branch_error);
                }
            });
        self.branch_manager_open = open;
        if request_fork {
            let name = self.branch_new_name.trim().to_owned();
            match self.host.fork_branch(&name) {
                Ok(_) => {
                    self.branch_new_name.clear();
                    self.branch_error.clear();
                }
                Err(err) => self.branch_error = err.to_string(),
            }
        }
        if let Some(name) = request_diff {
            match self.host.diff_branch(&name) {
                Ok(diff) => {
                    self.branch_diff_view = Some((name, diff));
                    self.branch_error.clear();
                }
                Err(err) => self.branch_error = err.to_string(),
            }
        }
        if let Some(name) = request_commit {
            match self.host.commit_branch(&name) {
                Ok(result) => {
                    self.branch_error.clear();
                    self.branch_confirm_discard = None;
                    self.branch_diff_view = None;
                    self.host.document.editor.status = format!(
                        "{}: +{} ~{} -{}",
                        self.language.translate("Branch committed"),
                        result.created.len(),
                        result.updated.len(),
                        result.removed.len()
                    );
                }
                Err(err) => self.branch_error = err.to_string(),
            }
        }
        if let Some(name) = request_discard {
            self.branch_confirm_discard = Some(name);
        }
        if confirm_discard_now {
            if let Some(name) = self.branch_confirm_discard.take() {
                match self.host.discard_branch(&name) {
                    Ok(()) => {
                        self.branch_error.clear();
                        self.branch_diff_view = None;
                        self.host.document.editor.status =
                            self.language.translate("Branch discarded").to_owned();
                    }
                    Err(err) => self.branch_error = err.to_string(),
                }
            }
        } else if cancel_discard {
            self.branch_confirm_discard = None;
        }
        if let Some(target) = request_switch {
            if self.has_unapplied_draft() {
                self.branch_confirm_switch = Some(target);
            } else {
                self.perform_branch_switch(target);
            }
        } else if confirm_now {
            if let Some(target) = self.branch_confirm_switch.take() {
                self.perform_branch_switch(target);
            }
        } else if cancel_confirm {
            self.branch_confirm_switch = None;
        }
    }

    pub(super) fn start_control_pack_export(&mut self, output_dir: PathBuf) {
        if self.control_pack_job.is_some() {
            return;
        }
        let editor = &self.host.document.editor;
        let project = editor.project.clone();
        let target = self.host.operations.borrow().current_target(editor);
        let revision = editor.revision;
        let aspect = self.last_canvas_aspect.max(0.25);
        let view = if matches!(self.view, View::Model | View::Split) {
            openarchi_core::view_snapshot::View::Perspective3d {
                eye_m: self.camera.eye(aspect).to_array(),
                target_m: self.camera.target.to_array(),
                fov_deg: 45.0,
                up_m: Some([0.0, 0.0, 1.0]),
            }
        } else {
            openarchi_core::view_snapshot::View::CutawayAxon {
                story: editor.story,
                cut_offset_m: None,
                floor_offset_m: None,
                view_direction: None,
                crop_m: None,
                scale: None,
            }
        };
        let req = openarchi_core::control_pack::ControlPackRequest {
            snapshot_request: openarchi_core::view_snapshot::Request {
                target,
                expected_revision: revision,
                view,
                output_path: output_dir.join("shaded.png").display().to_string(),
                max_width: Some(1200),
                render_style: openarchi_core::view_snapshot::RenderStyle::Shaded,
                crop: None,
                sun_direction: None,
                shadows: Some(true),
                show_zones: false,
            },
            channels: openarchi_core::control_pack::ControlChannel::ALL.to_vec(),
            output_dir: output_dir.clone(),
            prefix: String::new(),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.control_pack_job = Some(rx);
        self.control_pack_status = Some(
            self.language
                .translate("Exporting Control Pack…")
                .to_owned(),
        );
        std::thread::spawn(move || {
            let _ = tx.send(openarchi_core::control_pack::render(&project, &req));
        });
    }

    fn poll_control_pack(&mut self, ctx: &Context) {
        let Some(rx) = &self.control_pack_job else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(result)) => {
                self.control_pack_job = None;
                let dir = result
                    .files
                    .values()
                    .next()
                    .and_then(|p| std::path::Path::new(p).parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let msg = self
                    .language
                    .translate("Control Pack exported ({count} PNGs): {dir}")
                    .replace("{count}", &result.files.len().to_string())
                    .replace("{dir}", &dir);
                self.control_pack_status = Some(msg.clone());
                self.host.document.editor.status = msg;
            }
            Ok(Err(err)) => {
                self.control_pack_job = None;
                let msg = format!(
                    "{}: {}",
                    self.language.translate("Control Pack export failed"),
                    err.message
                );
                self.control_pack_status = Some(msg.clone());
                self.host.document.editor.status = msg;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.control_pack_job = None;
                self.control_pack_status = Some(
                    self.language
                        .translate("Control Pack export failed")
                        .to_owned(),
                );
            }
        }
    }
}

impl eframe::App for AtelierApp {
    fn raw_input_hook(&mut self, _ctx: &Context, raw: &mut egui::RawInput) {
        self.mass_panel_raw_input(raw);
    }

    fn logic(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll_automation(ctx);
        self.handle_close_request(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let started = self.runtime_metrics.as_ref().map(|_| Instant::now());
        self.workspace(ui);
        #[cfg(unix)]
        self.sync_live_viewport_camera();
        self.runtime_sample("ui", started, ui.ctx());
    }

    /// Graceful shutdown path shared by normal exit, signal-driven teardown and
    /// error unwinding. Terminate and reap the Python MCP adapter we started so
    /// its loopback listener cannot survive as an orphan, then emit one
    /// structured, credential-free exit record.
    fn on_exit(&mut self) {
        let adapter = self.mcp_settings.shutdown();
        crate::runtime_temp::cleanup_session();
        let record = serde_json::json!({
            "event": "openarchi_exit",
            "version": env!("CARGO_PKG_VERSION"),
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "mcp_adapter": adapter,
        });
        eprintln!("{record}");
    }
}

impl AtelierApp {
    fn release_unused_preview_geometry(&self) {
        if self.pointer_drag.is_none()
            && self.wall_insert.is_none()
            && self.edit_dialog.is_none()
            && self.reshape_session.is_none()
            && self.opening_resize.is_none()
            && self.mass_parameters.is_none()
            && !self.mass_surface_active()
            && !self.mass_push_pull_active()
            && !self.gsm_interaction_active()
            && self.script_preview_id.is_none()
            && !self.host.document.editor.model_input_active()
        {
            self.host.document.editor.clear_preview_geometry();
        }
    }
    #[cfg(unix)]
    fn sync_live_viewport_camera(&mut self) {
        if let Some(endpoint) = &mut self.automation {
            let view_kind = match self.view {
                View::Model => "model_3d",
                View::Split => "split_3d",
                View::Plan => "plan_2d",
                View::Figure(_) => "figure_2d",
            };
            let aspect = self.last_canvas_aspect.clamp(0.01, 100.0);
            endpoint.set_viewport_camera(openarchi_core::viewpoint_api::capture_legacy_viewport(
                view_kind,
                &self.camera,
                aspect,
            ));
        }
    }
    #[cfg(unix)]
    fn poll_automation(&mut self, ctx: &Context) {
        self.sync_live_viewport_camera();
        self.refresh_mcp_permissions();
        self.host.set_remote_interaction_blocked(
            self.workbench_pointer_active()
                || self.menu_gated()
                || self.pending_design_parameters()
                || self.project_conditions_has_draft()
                || self.drawings_ui.report_draft.is_some()
                || self.drawings_ui.worksheet_draft.is_some()
                || self.element_creation.is_some()
                || self.drafting_ui.active.is_some(),
        );
        if let Some(mut endpoint) = self.automation.take() {
            let canvas_before = self.capture_task_canvas();
            endpoint.poll_with_host(&mut self.host, self.source_ui.repository.as_ref());
            if let Some(effects) = endpoint.worksheet_navigation_effects.take() {
                self.present_worksheet_navigation(effects);
            }
            for (params, reply) in std::mem::take(&mut endpoint.documents) {
                let result = if self.path_confirmed
                    || self.pending_design_parameters()
                    || self.project_conditions_has_draft()
                    || self.drawings_ui.report_draft.is_some()
                {
                    serde_json::json!({"error":{"code":"DOCUMENT_ACTIVE"}})
                } else {
                    endpoint.recover_document(&mut self.host.document.editor, params)
                };
                if result.get("result").is_some() {
                    self.finish_automation_document_recovery();
                }
                let _ = reply.try_send(result);
            }

            for pending in std::mem::take(&mut endpoint.workbench_pending) {
                let result = self.execute_remote_workbench(&endpoint, &pending.params);
                endpoint.finish_workbench(pending, result);
            }
            for pending in std::mem::take(&mut endpoint.files) {
                let before = pending.params.target.clone();
                let revision = pending.params.expected_revision;
                let authorization = endpoint
                    .changes()
                    .unrestricted_write_authorization(&self.host.document.editor);
                let result = match authorization {
                    Err(error) => error,
                    Ok(()) => {
                        self.automation_file_with_endpoint(pending.params, pending.reopen, true)
                    }
                };
                if result["error"]["code"] == "WRITE_NOT_AUTHORIZED" {
                    endpoint
                        .changes()
                        .note_write_request(&self.host.document.editor);
                }
                endpoint.changes().finish_owned_file(
                    &before,
                    revision,
                    &self.host.document.editor,
                    &result,
                );
                let _ = pending.reply.try_send(result);
            }
            {
                let pending = {
                    let mut changes = endpoint.changes();
                    let pending = changes.write_request_pending();
                    changes.clear_write_request_pending();
                    pending
                };
                if let Some((session, project)) = pending {
                    if session == self.host.document.editor.document_session()
                        && project == self.host.document.editor.project_identity()
                    {
                        self.mcp_settings.write_request_pending = Some((session, project));
                    }
                }
            }
            self.finish_task_context_change(canvas_before);
            self.automation = Some(endpoint);
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }
    #[cfg(not(unix))]
    fn poll_automation(&mut self, _ctx: &Context) {}
}

include!("../guides_ui.rs");
include!("../grids_ui.rs");
include!("../trace_ui.rs");
include!("../transfer_ui.rs");

#[cfg(test)]
mod w1_atomic_settings_tests {
    use super::*;

    fn fixture() -> AtelierApp {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "Headless test".into());
        app.recovery_slot = None;
        app.in_window_menus = true;
        app.host.document.editor = Editor::new(Project::default());
        app.plan_scale = 50.;
        app
    }

    fn slab(app: &mut AtelierApp, x: f64, thickness: f64) -> u64 {
        app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(x, 0.),
                max: Point::new(x + 4., 4.),
                thickness,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        )
    }

    fn committed(app: &AtelierApp, id: u64) -> Element {
        app.host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|element| element.id == id)
            .cloned()
            .expect("element")
    }

    fn history_frame(ctx: &Context, app: &mut AtelierApp) {
        let events = vec![
            Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            },
            Event::Key {
                key: Key::Z,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            },
        ];
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 900.))),
            events,
            ..Default::default()
        };
        app.mass_panel_raw_input(&mut input);
        let mut output = ctx.run_ui(input, |ui| app.workspace(ui));
        output.textures_delta.clear();
    }

    #[test]
    fn single_element_settings_commit_is_one_history_entry() {
        let mut app = fixture();
        let id = slab(&mut app, 0., 0.2);
        app.host.document.editor.set_selection(vec![id]);
        app.open_element_settings();
        app.element_settings_semantic_key = "A-101".into();
        {
            let settings = app.element_settings.as_mut().unwrap();
            settings.manual_lock = true;
            let Shape::Slab { thickness, .. } = &mut settings.shape else {
                panic!("slab settings expected")
            };
            *thickness = 0.3;
        }
        let undo_before = app.host.document.editor.undo.len();
        app.apply_element_settings().unwrap();
        assert_eq!(
            app.host.document.editor.undo.len(),
            undo_before + 1,
            "unlock, governance, geometry and relock must share one entry"
        );
        let after = committed(&app, id);
        assert!(after.manual_lock);
        assert_eq!(after.semantic_key.as_deref(), Some("A-101"));
        assert_eq!(after.thickness(), 0.3);
        // The committed element is manually locked, so the ordinary human undo
        // must refuse to touch it; one bypassing undo still reverts the whole
        // transaction, because it was recorded as a single entry.
        let locked_state = app.host.document.editor.project.clone();
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project, locked_state);
        let mut bypass = openarchi_core::governance::MutationPolicy::human_default();
        bypass.bypass_manual_lock = true;
        app.host.document.editor.undo_with_policy(&bypass).unwrap();
        let restored = committed(&app, id);
        assert!(!restored.manual_lock);
        assert_eq!(restored.semantic_key, None);
        assert_eq!(restored.thickness(), 0.2);
    }

    #[test]
    fn rejected_element_settings_commit_leaves_no_half_applied_unlock() {
        let mut app = fixture();
        let taken = slab(&mut app, 0., 0.2);
        let id = slab(&mut app, 10., 0.2);
        app.host.document.editor.project.elements[0].semantic_key = Some("DUP".into());
        app.host.document.editor.project.elements[1].manual_lock = true;
        app.host.document.editor.set_selection(vec![id]);
        app.open_element_settings();
        let before = app.host.document.editor.project.clone();
        app.element_settings_semantic_key = "DUP".into();
        {
            let settings = app.element_settings.as_mut().unwrap();
            settings.manual_lock = false;
            let Shape::Slab { thickness, .. } = &mut settings.shape else {
                panic!("slab settings expected")
            };
            *thickness = 0.6;
        }
        assert!(app.apply_element_settings().is_err());
        assert_eq!(app.host.document.editor.project, before);
        assert!(committed(&app, id).manual_lock, "unlock must not leak");
        assert!(app.host.document.editor.undo.is_empty());
        assert_eq!(
            app.host.document.editor.project.elements[0]
                .semantic_key
                .as_deref(),
            Some("DUP")
        );
        assert!(app.host.document.editor.project.elements[0].id == taken);
    }

    #[test]
    fn undo_shortcut_cancels_and_rolls_back_the_active_drag_preview() {
        let ctx = Context::default();
        let mut app = fixture();
        let id = slab(&mut app, 0., 0.2);
        app.host.document.editor.set_selection(vec![id]);
        let pre_move = app.host.document.editor.project.clone();
        app.host.document.editor.move_selection(Point::new(1., 0.));
        let post_move = app.host.document.editor.project.clone();
        assert_eq!(app.host.document.editor.undo.len(), 1);
        app.drag = Some((post_move.clone(), Point::new(0., 0.), vec![id]));
        let mut preview = post_move.clone();
        if let Shape::Slab { max, .. } = &mut preview.elements[0].shape {
            max.x += 5.;
        }
        app.host.document.editor.project = preview;
        history_frame(&ctx, &mut app);
        assert!(app.drag.is_none(), "history must cancel the drag preview");
        assert_eq!(
            app.host.document.editor.project, pre_move,
            "the undo applies to the last committed model, not the preview"
        );
    }
}
