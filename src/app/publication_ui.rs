//! Navigator output workflow. All project edits use the host's prepared changes.
use super::*;
use crate::publication::{self as publication, Edit, ItemKind, UpdateMode};
use std::sync::mpsc::{Receiver, channel};

fn viewpoint_kind_name(
    language: UiLanguage,
    kind: publication::LayoutViewpointKind,
) -> &'static str {
    match kind {
        publication::LayoutViewpointKind::Section => language.translate("Section"),
        publication::LayoutViewpointKind::Elevation => language.translate("Elevation"),
        publication::LayoutViewpointKind::InteriorElevation => {
            language.translate("Interior Elevation")
        }
        publication::LayoutViewpointKind::Detail => language.translate("Detail"),
        publication::LayoutViewpointKind::Document3d => language.translate("3D Document"),
    }
}

/// Collapsed source selector text: kind plus the referenced viewpoint name so
/// the closed dropdown still identifies which section/elevation/detail it uses.
fn layout_source_label(
    language: UiLanguage,
    project: &Project,
    source: &Option<publication::LayoutSource>,
) -> String {
    match source {
        None => language.translate("Saved view").to_string(),
        Some(publication::LayoutSource::SavedView { .. }) => {
            language.translate("Saved view").to_string()
        }
        Some(publication::LayoutSource::Viewpoint {
            viewpoint_kind,
            id,
            marker_id,
            ..
        }) => {
            let vps = &project.drawings.viewpoints;
            let kind = viewpoint_kind_name(language, *viewpoint_kind);
            let name = match viewpoint_kind {
                publication::LayoutViewpointKind::Section => vps
                    .sections
                    .iter()
                    .find(|s| s.id == *id)
                    .map(|s| s.name.clone()),
                publication::LayoutViewpointKind::Elevation => vps
                    .elevations
                    .iter()
                    .find(|e| e.id == *id)
                    .map(|e| e.name.clone()),
                publication::LayoutViewpointKind::InteriorElevation => vps
                    .interior_elevations
                    .iter()
                    .find(|g| g.id == *id)
                    .and_then(|g| {
                        marker_id
                            .and_then(|mid| g.markers.iter().find(|m| m.id == mid))
                            .map(|m| format!("{} / {}", g.name, m.name))
                            .or_else(|| Some(g.name.clone()))
                    }),
                publication::LayoutViewpointKind::Detail => vps
                    .details
                    .iter()
                    .find(|d| d.id == *id)
                    .map(|d| d.name.clone()),
                publication::LayoutViewpointKind::Document3d => vps
                    .documents_3d
                    .iter()
                    .find(|d| d.id == *id)
                    .map(|d| d.name.clone()),
            };
            match name {
                Some(name) if !name.is_empty() => format!("{kind}: {name}"),
                _ => kind.to_string(),
            }
        }
        Some(publication::LayoutSource::Schedule {
            schedule_name,
            page_index,
        }) => {
            let kind = language.translate("Schedule");
            match page_index {
                Some(page) if *page > 1 => format!("{kind}: {schedule_name} · #{page}"),
                _ => format!("{kind}: {schedule_name}"),
            }
        }
    }
}

/// Scale carried by a Detail viewpoint itself (used when creating a layout
/// source so Detail keeps its own drawing scale instead of a hardcoded one).
fn detail_scale(detail: &crate::viewpoint_projections::DetailViewpoint) -> u32 {
    let scale = match &detail.mode {
        crate::viewpoint_projections::DetailMode::Independent { scale } => *scale,
        crate::viewpoint_projections::DetailMode::DerivedPlan { scale, .. } => *scale,
    };
    scale.clamp(1., 10_000.) as u32
}

#[derive(Default)]
pub(super) struct PublicationUi {
    open: bool,
    session: Option<u64>,
    selected: Option<(ItemKind, u64)>,
    draft: Option<Draft>,
    status: String,
    publication_status: &'static str,
    publication_details: String,
    published_path: Option<PathBuf>,
    output_dir: String,
    page: Option<TextureHandle>,
    source_stale: bool,
    preview_key: Option<(u64, u64, ItemKind, u64)>,
    preview: Option<Receiver<Result<publication::output::Preview, String>>>,
    publish: Option<Receiver<Result<publication::output::Receipt, String>>>,
    publication_request: Option<(PathBuf, String)>,
    publication_unresolved: bool,
    publication_worker_failed: bool,
    readback: Option<Receiver<Result<publication::output::PublicationStatus, String>>>,
}

struct Draft {
    kind: ItemKind,
    id: Option<u64>,
    expected: String,
    name: String,
    story: u32,
    worksheet: Option<u64>,
    crop: [f64; 4],
    scale: u32,
    use_current_settings: bool,
    view: u64,
    mode: UpdateMode,
    source: Option<publication::LayoutSource>,
    layouts: Vec<u64>,
    revision: u64,
}
impl Draft {
    fn edit(&self) -> Edit {
        match (self.kind, self.id) {
            (ItemKind::View, None) => Edit::CreateView {
                name: self.name.clone(),
                story: self.story,
                worksheet: self.worksheet,
                crop_m: self.crop,
                scale: self.scale,
            },
            (ItemKind::View, Some(id)) => Edit::UpdateView {
                id,
                expected_sha256: self.expected.clone(),
                name: self.name.clone(),
                story: self.story,
                worksheet: self.worksheet,
                crop_m: self.crop,
                scale: self.scale,
                use_current_settings: self.use_current_settings,
            },
            (ItemKind::Layout, None) => Edit::CreateLayout {
                name: self.name.clone(),
                view_id: if self.source.is_some() { 0 } else { self.view },
                update_mode: self.mode,
                source: self.source.clone(),
            },
            (ItemKind::Layout, Some(id)) => Edit::UpdateLayout {
                id,
                expected_sha256: self.expected.clone(),
                name: self.name.clone(),
                view_id: if self.source.is_some() { 0 } else { self.view },
                update_mode: self.mode,
                source: self.source.clone(),
            },
            (ItemKind::Set, None) => Edit::CreateSet {
                name: self.name.clone(),
                layout_ids: self.layouts.clone(),
            },
            (ItemKind::Set, Some(id)) => Edit::UpdateSet {
                id,
                expected_sha256: self.expected.clone(),
                name: self.name.clone(),
                layout_ids: self.layouts.clone(),
            },
        }
    }
}

impl AtelierApp {
    pub(super) fn proposed_publication(&self, after: &Project) -> Option<(ItemKind, u64)> {
        let before = &self.host.document.editor.project.drawings.publication;
        let after = &after.drawings.publication;
        after
            .views
            .iter()
            .find(|v| !before.views.contains(v))
            .map(|v| (ItemKind::View, v.id))
            .or_else(|| {
                after
                    .layouts
                    .iter()
                    .find(|v| !before.layouts.contains(v))
                    .map(|v| (ItemKind::Layout, v.id))
            })
            .or_else(|| {
                after
                    .sets
                    .iter()
                    .find(|v| !before.sets.contains(v))
                    .map(|v| (ItemKind::Set, v.id))
            })
    }
    pub(super) fn show_publication(&mut self, item: Option<(ItemKind, u64)>) {
        self.publication_guard();
        self.publication_ui.selected = item;
        self.publication_ui.open = item.is_some();
        if let Some((kind, _)) = item {
            self.navigator_view = match kind {
                ItemKind::View => NavigatorView::ViewMap,
                ItemKind::Layout => NavigatorView::LayoutBook,
                ItemKind::Set => NavigatorView::Publisher,
            };
        }
    }
    fn publication_guard(&mut self) {
        let session = self.host.document.editor.document_session();
        if self.publication_ui.session != Some(session) {
            // Detached workers own immutable output only and can never write into a new project.
            self.publication_ui = PublicationUi {
                session: Some(session),
                ..Default::default()
            };
        }
    }
    pub(super) fn publication_navigator(&mut self, ui: &mut Ui, kind: ItemKind) {
        self.publication_guard();
        let title = match kind {
            ItemKind::View => "Saved plan views",
            ItemKind::Layout => "A3 layouts",
            ItemKind::Set => "PDF publisher sets",
        };
        ui.strong(self.language.translate(title));
        let add = match kind {
            ItemKind::View => "Save plan view…",
            ItemKind::Layout => "New A3 layout…",
            ItemKind::Set => "New PDF publisher set…",
        };
        if ui.button(self.language.translate(add)).clicked() {
            self.publication_draft(kind, None);
        }
        let doc = &self.host.document.editor.project.drawings.publication;
        let rows: Vec<_> = match kind {
            ItemKind::View => doc.views.iter().map(|v| (v.id, v.name.clone())).collect(),
            ItemKind::Layout => doc.layouts.iter().map(|v| (v.id, v.name.clone())).collect(),
            ItemKind::Set => doc.sets.iter().map(|v| (v.id, v.name.clone())).collect(),
        };
        if rows.is_empty() {
            ui.weak(self.language.translate("No saved output items"));
        }
        let search = self.navigator_search.trim().to_lowercase();
        for (id, name) in rows {
            if !format!("{id} {name}").to_lowercase().contains(&search) {
                continue;
            }
            if ui
                .selectable_label(
                    self.publication_ui.selected == Some((kind, id)),
                    format!("{id} · {name}"),
                )
                .clicked()
            {
                self.publication_ui.selected = Some((kind, id));
                self.publication_ui.open = true;
                self.publication_ui.draft = None;
            }
        }
    }
    fn publication_draft(&mut self, kind: ItemKind, id: Option<u64>) {
        self.publication_guard();
        let e = &self.host.document.editor;
        let p = &e.project;
        let mut d = Draft {
            kind,
            id,
            expected: String::new(),
            name: String::new(),
            story: e.story,
            worksheet: p.plan_options.active_worksheet,
            crop: [0., 0., 10., 10.],
            scale: p.plan_options.drawing_scale,
            use_current_settings: false,
            view: 0,
            mode: UpdateMode::Automatic,
            source: None,
            layouts: vec![],
            revision: e.revision,
        };
        let result: Result<(), String> = (|| {
            match (kind, id) {
                (ItemKind::View, Some(id)) => {
                    let v = publication::saved_view(p, id)?;
                    d.name = v.name.clone();
                    d.expected = publication::hash(v)?;
                    d.story = v.story;
                    d.worksheet = v.worksheet;
                    d.crop = v.crop_m;
                    d.scale = v.scale;
                }
                (ItemKind::View, None) => {
                    d.crop = publication::bounds_for_current(p, e.story, d.worksheet)?;
                    d.name = format!(
                        "{} {}",
                        self.language.translate("Plan view"),
                        p.drawings.publication.views.len() + 1
                    );
                    // Explicit proposed scale; the user sees/edits it before preparation.
                    let fit = ((d.crop[2] - d.crop[0]) * 1000. / 400.)
                        .max((d.crop[3] - d.crop[1]) * 1000. / 277.)
                        .ceil() as u32;
                    d.scale = [50, 100, 200, 250, 500, 1000, 2000, 5000, 10000]
                        .into_iter()
                        .find(|s| *s >= fit.max(d.scale))
                        .unwrap_or(10000);
                }
                (ItemKind::Layout, Some(id)) => {
                    let v = publication::layout(p, id)?;
                    d.name = v.name.clone();
                    d.expected = publication::hash(v)?;
                    d.view = v.view_id;
                    d.mode = v.update_mode;
                    d.source = v.source.clone();
                }
                (ItemKind::Layout, None) => {
                    d.view = if let Some((ItemKind::View, id)) = self.publication_ui.selected {
                        id
                    } else {
                        p.drawings
                            .publication
                            .views
                            .first()
                            .map(|v| v.id)
                            .unwrap_or(0)
                    };
                    d.name = format!("A-{:03}", p.drawings.publication.layouts.len() + 1);
                }
                (ItemKind::Set, Some(id)) => {
                    let v = publication::publisher_set(p, id)?;
                    d.name = v.name.clone();
                    d.expected = publication::hash(v)?;
                    d.layouts = v.layout_ids.clone();
                }
                (ItemKind::Set, None) => {
                    d.layouts = vec![if let Some((ItemKind::Layout, id)) =
                        self.publication_ui.selected
                    {
                        id
                    } else {
                        p.drawings
                            .publication
                            .layouts
                            .first()
                            .ok_or("Create an A3 layout first")?
                            .id
                    }];
                    d.name = format!("PDF {}", p.drawings.publication.sets.len() + 1);
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.publication_ui.draft = Some(d);
                self.publication_ui.status.clear();
            }
            Err(e) => self.publication_ui.status = e,
        }
        self.publication_ui.open = true;
    }
    /// Open the shared publication draft from the model schedule window with
    /// this schedule preselected as the A3 layout source. No saved plan view
    /// is required.
    pub(super) fn open_schedule_layout_draft(&mut self, schedule_name: String) {
        self.publication_guard();
        let e = &self.host.document.editor;
        let p = &e.project;
        self.publication_ui.draft = Some(Draft {
            kind: ItemKind::Layout,
            id: None,
            expected: String::new(),
            name: format!("A-{:03}", p.drawings.publication.layouts.len() + 1),
            story: e.story,
            worksheet: p.plan_options.active_worksheet,
            crop: [0., 0., 10., 10.],
            scale: p.plan_options.drawing_scale,
            use_current_settings: false,
            view: 0,
            mode: UpdateMode::Automatic,
            source: Some(publication::LayoutSource::Schedule {
                schedule_name,
                page_index: None,
            }),
            layouts: vec![],
            revision: e.revision,
        });
        self.publication_ui.selected = None;
        self.publication_ui.status.clear();
        self.publication_ui.open = true;
    }
    fn publication_prepare(&mut self, edit: Edit) {
        if self.menu_gated()
            || self.workbench_pointer_active()
            || self.pending_design_parameters()
            || self.process_ui.preview.is_some()
        {
            self.publication_ui.status =
                "Finish or cancel the current model interaction before applying settings".into();
            return;
        }
        let e = &self.host.document.editor;
        let result = e
            .prepare_change(
                e.revision,
                vec![crate::command::ModelCommand::Publication { edit }],
            )
            .map_err(|e| e.message);
        let valid = result.is_ok();
        if let Err(e) = &result {
            self.publication_ui.status = e.clone();
        }
        self.process_set_preview(
            crate::storage::new_document_identity(),
            "Edit publication",
            result,
        );
        if valid {
            self.publication_ui.open = false;
            self.publication_ui.draft = None;
        }
    }
    pub(super) fn publication_window(&mut self, ctx: &Context) {
        self.publication_guard();
        if !self.publication_ui.open {
            return;
        }
        let mut state = std::mem::take(&mut self.publication_ui);
        if let Some(rx) = &state.publish {
            match rx.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(r) => {
                            state.publication_status = "PDF published";
                            state.published_path = Some(r.path.clone());
                            state.publication_details =
                                serde_json::to_string_pretty(&r).unwrap_or_default();
                            state.status = r
                                .pages
                                .iter()
                                .flat_map(|p| p.warnings.iter())
                                .cloned()
                                .collect::<Vec<_>>()
                                .join("\n");
                        }
                        Err(e) => {
                            state.publication_unresolved = true;
                            state.publication_worker_failed = true;
                            state.publication_status =
                                "Publication outcome unknown; inspect original request";
                            state.publication_details = e;
                        }
                    }
                    state.publish = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.publication_unresolved = true;
                    state.publication_worker_failed = false;
                    state.publication_status =
                        "Publication outcome unknown; inspect original request";
                    state.publication_details =
                        "Publication worker disconnected; inspect original request".into();
                    state.publish = None;
                }
                Err(_) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        if let Some(rx) = &state.readback {
            match rx.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(v) => {
                            use publication::output::PublicationStatus;
                            if matches!(
                                v,
                                PublicationStatus::Succeeded { .. }
                                    | PublicationStatus::Failed { .. }
                            ) || (matches!(v, PublicationStatus::NotFound)
                                && state.publication_worker_failed)
                            {
                                state.publication_unresolved = false;
                            }
                            state.published_path = None;
                            state.publication_status = match &v {
                                PublicationStatus::Succeeded { receipt } => {
                                    state.published_path = Some(receipt.path.clone());
                                    state.status = receipt
                                        .pages
                                        .iter()
                                        .flat_map(|p| p.warnings.iter())
                                        .cloned()
                                        .collect::<Vec<_>>()
                                        .join("\n");
                                    "PDF published"
                                }
                                PublicationStatus::Failed { .. } => "PDF publication failed",
                                PublicationStatus::InProgress { .. } => {
                                    "Publishing captured drawings…"
                                }
                                PublicationStatus::NotFound if state.publication_worker_failed => {
                                    "PDF publication failed"
                                }
                                PublicationStatus::NotFound => {
                                    "Publication outcome unknown; inspect original request"
                                }
                            };
                            state.publication_details =
                                serde_json::to_string_pretty(&v).unwrap_or_default();
                        }
                        Err(e) => {
                            state.publication_status =
                                "Publication outcome unknown; inspect original request";
                            state.publication_details = e;
                        }
                    }
                    state.readback = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.publication_status =
                        "Publication outcome unknown; inspect original request";
                    state.publication_details =
                        "Publication worker disconnected; inspect original request".into();
                    state.readback = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
        let e = &self.host.document.editor;
        let key = state
            .selected
            .map(|(kind, id)| (e.document_session(), e.revision, kind, id));
        if state.draft.is_none() && key != state.preview_key {
            state.preview_key = key;
            state.page = None;
            state.preview = None;
            state.source_stale = false;
            if let Some((_, _, kind, id)) = key {
                let p = &e.project;
                if kind == ItemKind::Layout {
                    if let Ok(l) = publication::layout(p, id) {
                        state.source_stale =
                            publication::source_fingerprint(p, &l.effective_source())
                                .is_ok_and(|h| h != l.snapshot.source_sha256);
                    }
                }
                let page = (|| -> Result<publication::output::Page, String> {
                    match kind {
                        ItemKind::View => {
                            let v = publication::saved_view(p, id)?;
                            Ok(publication::output::Page {
                                layout_id: 0,
                                view_id: id,
                                name: v.name.clone(),
                                scene: publication::capture(p, v)?,
                            })
                        }
                        ItemKind::Layout => {
                            let l = publication::layout(p, id)?;
                            Ok(publication::output::Page {
                                layout_id: id,
                                view_id: l.view_id,
                                name: l.name.clone(),
                                scene: publication::render_layout(p, l)?,
                            })
                        }
                        ItemKind::Set => publication::output::prepare(p, id)?
                            .pages()
                            .first()
                            .cloned()
                            .ok_or("Publisher set is empty".into()),
                    }
                })();
                match page {
                    Ok(page) => {
                        state.status = page.scene.warnings.join("\n");
                        let (tx, rx) = channel();
                        state.preview = Some(rx);
                        let ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let result = publication::output::preview(&page, 1400);
                            let _ = tx.send(result);
                            ctx.request_repaint();
                        });
                    }
                    Err(e) => state.status = e,
                }
            }
        }
        if let Some(rx) = &state.preview {
            if let Ok(result) = rx.try_recv() {
                match result {
                    Ok(image) => {
                        state.page = Some(ctx.load_texture(
                            "publication-paper",
                            ColorImage::from_rgba_unmultiplied(
                                [image.width as usize, image.height as usize],
                                &image.rgba,
                            ),
                            TextureOptions::LINEAR,
                        ))
                    }
                    Err(e) => state.status = e,
                }
                state.preview = None;
            }
        }
        let language = self.language;
        let output_target = self.host.operation_target();
        let mut open = state.open;
        let mut close_empty = false;
        let mut edit = None;
        let mut configure = None;
        let mut next = None;
        Window::new(language.translate("Publication workspace"))
            .id(Id::new("publication_workspace"))
            .vscroll(true)
            .open(&mut open)
            .default_size(vec2(850., 680.))
            .resizable(true)
            .show(ctx, |ui| {
                if let Some(d) = state.draft.as_mut() {
                    ui.heading(language.translate("Output item settings"));
                    ui.horizontal(|ui| {
                        ui.label(language.translate("Name"));
                        ui.text_edit_singleline(&mut d.name);
                    });
                    match d.kind {
                        ItemKind::View => {
                            let story = e
                                .project
                                .stories
                                .iter()
                                .find(|s| s.id == d.story)
                                .map(|s| s.name.clone())
                                .unwrap_or_else(|| d.story.to_string());
                            ui.label(format!("{}: {story}", language.translate("Story")));
                            if let Some(id) = d.worksheet {
                                let worksheet = e
                                    .project
                                    .drawings
                                    .worksheets
                                    .iter()
                                    .find(|w| w.id == id)
                                    .map(|w| w.name.clone())
                                    .unwrap_or_else(|| id.to_string());
                                ui.label(format!(
                                    "{}: {worksheet}",
                                    language.translate("Worksheet")
                                ));
                            }
                            if d.id.is_some() {
                                ui.checkbox(
                                    &mut d.use_current_settings,
                                    language.translate("Redefine using current display settings"),
                                );
                            } else {
                                ui.label(
                                    language
                                        .translate("Captures current layer and display settings"),
                                );
                            }
                            ui.horizontal(|ui| {
                                ui.label(language.translate("Scale"));
                                ui.label("1 :");
                                ui.add(DragValue::new(&mut d.scale).range(1..=10000));
                            });
                            Grid::new("publication-crop").num_columns(2).show(ui, |ui| {
                                for (label, value) in
                                    ["Min X (m)", "Min Y (m)", "Max X (m)", "Max Y (m)"]
                                        .into_iter()
                                        .zip(&mut d.crop)
                                {
                                    ui.label(language.translate(label));
                                    ui.add(DragValue::new(value).speed(0.1).max_decimals(3));
                                    ui.end_row();
                                }
                            });
                            ui.label(format!(
                                "{}: {:.1} × {:.1} mm",
                                language.translate("Drawing size"),
                                (d.crop[2] - d.crop[0]) * 1000. / d.scale as f64,
                                (d.crop[3] - d.crop[1]) * 1000. / d.scale as f64
                            ));
                        }
                        ItemKind::Layout => {
                            ui.label("A3 · 420 × 297 mm · 10 mm");
                            ui.label(language.translate("Drawing source"));
                            let vps = &e.project.drawings.viewpoints;
                            let source_text = layout_source_label(language, &e.project, &d.source);
                            ComboBox::from_id_salt("publication-layout-source")
                                .selected_text(source_text)
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut d.source,
                                        None,
                                        language.translate("Saved view"),
                                    );
                                    for schedule in &e.project.schedules {
                                        ui.selectable_value(
                                            &mut d.source,
                                            Some(publication::LayoutSource::Schedule {
                                                schedule_name: schedule.name.clone(),
                                                page_index: None,
                                            }),
                                            format!(
                                                "{}: {}",
                                                language.translate("Schedule"),
                                                schedule.name
                                            ),
                                        );
                                    }
                                    for s in &vps.sections {
                                        ui.selectable_value(
                                            &mut d.source,
                                            Some(publication::LayoutSource::Viewpoint {
                                                viewpoint_kind:
                                                    publication::LayoutViewpointKind::Section,
                                                id: s.id,
                                                marker_id: None,
                                                crop_m: None,
                                                scale: s.spec.scale.max(1.) as u32,
                                            }),
                                            format!(
                                                "{}: {}",
                                                language.translate("Section"),
                                                s.name
                                            ),
                                        );
                                    }
                                    for el in &vps.elevations {
                                        ui.selectable_value(
                                            &mut d.source,
                                            Some(publication::LayoutSource::Viewpoint {
                                                viewpoint_kind:
                                                    publication::LayoutViewpointKind::Elevation,
                                                id: el.id,
                                                marker_id: None,
                                                crop_m: None,
                                                scale: el.spec.scale.max(1.) as u32,
                                            }),
                                            format!(
                                                "{}: {}",
                                                language.translate("Elevation"),
                                                el.name
                                            ),
                                        );
                                    }
                                    for g in &vps.interior_elevations {
                                        for m in &g.markers {
                                            ui.selectable_value(
                                                &mut d.source,
                                                Some(publication::LayoutSource::Viewpoint {
                                                    viewpoint_kind: publication::
                                                        LayoutViewpointKind::InteriorElevation,
                                                    id: g.id,
                                                    marker_id: Some(m.id),
                                                    crop_m: None,
                                                    scale: m.scale.max(1.) as u32,
                                                }),
                                                format!(
                                                    "{}: {} / {}",
                                                    language.translate("Interior Elevation"),
                                                    g.name,
                                                    m.name
                                                ),
                                            );
                                        }
                                    }
                                    for dt in &vps.details {
                                        let scale = detail_scale(dt);
                                        ui.selectable_value(
                                            &mut d.source,
                                            Some(publication::LayoutSource::Viewpoint {
                                                viewpoint_kind:
                                                    publication::LayoutViewpointKind::Detail,
                                                id: dt.id,
                                                marker_id: None,
                                                crop_m: None,
                                                scale,
                                            }),
                                            format!(
                                                "{}: {}",
                                                language.translate("Detail"),
                                                dt.name
                                            ),
                                        );
                                    }
                                    for doc in &vps.documents_3d {
                                        ui.selectable_value(
                                            &mut d.source,
                                            Some(publication::LayoutSource::Viewpoint {
                                                viewpoint_kind:
                                                    publication::LayoutViewpointKind::Document3d,
                                                id: doc.id,
                                                marker_id: None,
                                                crop_m: None,
                                                scale: doc.spec.scale.max(1.) as u32,
                                            }),
                                            format!(
                                                "{}: {}",
                                                language.translate("3D Document"),
                                                doc.name
                                            ),
                                        );
                                    }
                                });
                            match &mut d.source {
                                None => {
                                    ComboBox::from_id_salt("publication-view")
                                        .selected_text(
                                            publication::saved_view(&e.project, d.view)
                                                .map(|v| v.name.clone())
                                                .unwrap_or_default(),
                                        )
                                        .show_ui(ui, |ui| {
                                            for v in &e.project.drawings.publication.views {
                                                ui.selectable_value(&mut d.view, v.id, &v.name);
                                            }
                                        });
                                }
                                Some(publication::LayoutSource::Viewpoint {
                                    viewpoint_kind:
                                        publication::LayoutViewpointKind::InteriorElevation,
                                    id,
                                    marker_id,
                                    scale,
                                    ..
                                }) => {
                                    let group =
                                        vps.interior_elevations.iter().find(|g| g.id == *id);
                                    if let Some(group) = group {
                                        let selected = marker_id
                                            .and_then(|mid| {
                                                group.markers.iter().find(|m| m.id == mid)
                                            })
                                            .map(|m| m.name.clone())
                                            .unwrap_or_default();
                                        ComboBox::from_id_salt("publication-ie-marker")
                                            .selected_text(selected)
                                            .show_ui(ui, |ui| {
                                                for m in &group.markers {
                                                    ui.selectable_value(
                                                        marker_id,
                                                        Some(m.id),
                                                        &m.name,
                                                    );
                                                }
                                            });
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(language.translate("Scale"));
                                        ui.label("1 :");
                                        ui.add(DragValue::new(scale).range(1..=10000));
                                    });
                                }
                                Some(publication::LayoutSource::Viewpoint { scale, .. }) => {
                                    ui.horizontal(|ui| {
                                        ui.label(language.translate("Scale"));
                                        ui.label("1 :");
                                        ui.add(DragValue::new(scale).range(1..=10000));
                                    });
                                }
                                Some(publication::LayoutSource::Schedule {
                                    page_index, ..
                                }) => {
                                    ui.horizontal(|ui| {
                                        ui.label(language.translate("Schedule page"));
                                        let mut page = (*page_index).unwrap_or(1);
                                        if ui
                                            .add(DragValue::new(&mut page).range(1..=1000))
                                            .changed()
                                        {
                                            *page_index = if page <= 1 { None } else { Some(page) };
                                        }
                                    });
                                }
                                Some(_) => {}
                            }
                            ui.radio_value(
                                &mut d.mode,
                                UpdateMode::Automatic,
                                language.translate("Automatic drawing update"),
                            );
                            ui.radio_value(
                                &mut d.mode,
                                UpdateMode::Manual,
                                language.translate("Manual drawing update"),
                            );
                        }
                        ItemKind::Set => {
                            ui.label(language.translate("Layouts in publication order"));
                            for l in &e.project.drawings.publication.layouts {
                                let mut on = d.layouts.contains(&l.id);
                                if ui.checkbox(&mut on, &l.name).changed() {
                                    if on {
                                        d.layouts.push(l.id)
                                    } else {
                                        d.layouts.retain(|id| *id != l.id)
                                    }
                                }
                            }
                            for i in 0..d.layouts.len() {
                                ui.horizontal(|ui| {
                                    ui.label(format!(
                                        "{}. {}",
                                        i + 1,
                                        publication::layout(&e.project, d.layouts[i])
                                            .map(|l| l.name.as_str())
                                            .unwrap_or("?")
                                    ));
                                    if i > 0 && ui.small_button("↑").clicked() {
                                        d.layouts.swap(i - 1, i);
                                    }
                                });
                            }
                        }
                    }
                    if e.revision != d.revision {
                        ui.colored_label(
                            Color32::YELLOW,
                            language.translate("Project changed; reopen these settings"),
                        );
                    }
                    let mut cancel = false;
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                e.revision == d.revision,
                                Button::new(language.translate("Review change…")),
                            )
                            .clicked()
                        {
                            edit = Some(d.edit());
                        }
                        cancel = ui.button(language.translate("Cancel")).clicked();
                    });
                    if cancel {
                        state.draft = None;
                        if state.selected.is_none() {
                            close_empty = true;
                        }
                    }
                } else if let Some((kind, id)) = state.selected {
                    let doc = &e.project.drawings.publication;
                    let name = match kind {
                        ItemKind::View => doc
                            .views
                            .iter()
                            .find(|v| v.id == id)
                            .map(|v| v.name.as_str()),
                        ItemKind::Layout => doc
                            .layouts
                            .iter()
                            .find(|v| v.id == id)
                            .map(|v| v.name.as_str()),
                        ItemKind::Set => doc
                            .sets
                            .iter()
                            .find(|v| v.id == id)
                            .map(|v| v.name.as_str()),
                    };
                    ui.heading(name.unwrap_or(language.translate("Output item was removed")));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(language.translate("Settings…")).clicked() {
                            configure = Some((kind, id));
                        }
                        if kind == ItemKind::View
                            && ui
                                .button(language.translate("Place on A3 layout…"))
                                .clicked()
                        {
                            next = Some(ItemKind::Layout);
                        }
                        if kind == ItemKind::Layout {
                            if ui
                                .button(language.translate("Add to PDF publisher set…"))
                                .clicked()
                            {
                                next = Some(ItemKind::Set);
                            }
                            if let Ok(l) = publication::layout(&e.project, id) {
                                if ui.button(language.translate("Update drawing…")).clicked() {
                                    edit = publication::hash(l).ok().map(|expected_sha256| {
                                        Edit::RefreshLayout {
                                            id,
                                            expected_sha256,
                                        }
                                    });
                                }
                                ui.label(language.translate(
                                    if l.update_mode == UpdateMode::Automatic {
                                        "Automatic drawing update"
                                    } else {
                                        "Manual drawing update"
                                    },
                                ));
                                if state.source_stale {
                                    ui.colored_label(
                                        Color32::YELLOW,
                                        language.translate("Source changed since stored drawing"),
                                    );
                                }
                            }
                        }
                        if ui.button(language.translate("Delete…")).clicked() {
                            let expected = match kind {
                                ItemKind::View => publication::saved_view(&e.project, id)
                                    .and_then(publication::hash),
                                ItemKind::Layout => {
                                    publication::layout(&e.project, id).and_then(publication::hash)
                                }
                                ItemKind::Set => publication::publisher_set(&e.project, id)
                                    .and_then(publication::hash),
                            };
                            if let Ok(expected_sha256) = expected {
                                edit = Some(Edit::Delete {
                                    kind,
                                    id,
                                    expected_sha256,
                                });
                            }
                        }
                    });
                    if kind == ItemKind::Set {
                        if let Ok(set) = publication::publisher_set(&e.project, id) {
                            ui.label(format!(
                                "{} · {}",
                                set.layout_ids.len(),
                                language.translate("PDF pages; preview shows the first page")
                            ));
                        }
                        ui.horizontal(|ui| {
                            ui.label(language.translate("Output folder"));
                            ui.text_edit_singleline(&mut state.output_dir);
                            if ui.button(language.translate("Browse folder")).clicked() {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    state.output_dir = dir.display().to_string();
                                }
                            }
                        });
                        if ui
                            .add_enabled(
                                state.publish.is_none()
                                    && !state.publication_unresolved
                                    && !state.output_dir.is_empty(),
                                Button::new(language.translate("Publish PDF")),
                            )
                            .clicked()
                        {
                            match publication::output::prepare(&e.project, id) {
                                Ok(plan) => {
                                    let request_id =
                                        format!("issue-{}", storage::new_document_identity());
                                    let dir = PathBuf::from(&state.output_dir);
                                    state.publication_request =
                                        Some((dir.clone(), request_id.clone()));
                                    state.publication_unresolved = false;
                                    state.publication_worker_failed = false;
                                    let request = crate::publication_api::Publish {
                                        target: output_target.clone(),
                                        expected_revision: e.revision,
                                        set_id: id,
                                        output_dir: dir.clone(),
                                        request_id: request_id.clone(),
                                        auto_grid_dimensions: None,
                                        title_block: None,
                                    };
                                    let (tx, rx) = channel();
                                    state.publish = Some(rx);
                                    state.publication_status = "Publishing captured drawings…";
                                    state.publication_details.clear();
                                    state.published_path = None;
                                    let ctx = ctx.clone();
                                    std::thread::spawn(move || {
                                        let result = plan
                                            .bind_request(&request)
                                            .and_then(|plan| plan.execute(&dir, &request_id));
                                        let _ = tx.send(result);
                                        ctx.request_repaint();
                                    });
                                }
                                Err(e) => state.status = e,
                            }
                        }
                    }
                    if let Some((dir, id)) = &state.publication_request {
                        if ui
                            .button(language.translate("Inspect publication result"))
                            .clicked()
                        {
                            let dir = dir.clone();
                            let id = id.clone();
                            let (tx, rx) = channel();
                            state.readback = Some(rx);
                            std::thread::spawn(move || {
                                let _ = tx.send(publication::output::status(&dir, &id));
                            });
                        }
                    }
                    // Outcome and its immutable receipt stay above the paper. A
                    // preview refresh must not replace a completed publication result.
                    if !state.publication_status.is_empty() {
                        ui.strong(language.translate(state.publication_status));
                    }
                    if let Some(path) = &state.published_path {
                        ui.label(language.translate("Output PDF"));
                        ui.add(
                            Label::new(path.display().to_string())
                                .selectable(true)
                                .wrap(),
                        );
                    }
                    if state.readback.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(language.translate("Checking publication result…"));
                        });
                    }
                    if state.publication_request.is_some() || !state.publication_details.is_empty()
                    {
                        ui.collapsing(language.translate("Technical details"), |ui| {
                            if let Some((dir, id)) = &state.publication_request {
                                ui.label(format!("{} · {}", dir.display(), id));
                            }
                            ScrollArea::vertical()
                                .id_salt("publication_receipt_details")
                                .max_height(160.)
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&state.publication_details).monospace(),
                                        )
                                        .selectable(true)
                                        .wrap(),
                                    );
                                });
                        });
                    }
                    if !state.status.is_empty() {
                        for line in state.status.lines() {
                            ui.colored_label(Color32::YELLOW, language.translate(line));
                        }
                    }
                    if state.preview.is_some() {
                        ui.spinner();
                    }
                    if let Some(texture) = &state.page {
                        // Subtract controls from the scroll viewport, not the
                        // scrolled cursor position, so scrolling cannot grow the image.
                        let controls_height = ui.cursor().top() - ui.max_rect().top();
                        let height = (ui.clip_rect().height() - controls_height - 16.).max(120.);
                        let width = ui.available_width().min(1000.).min(height * 420. / 297.);
                        ui.add(
                            Image::new(texture).fit_to_exact_size(vec2(width, width * 297. / 420.)),
                        );
                    }
                }
                if state.draft.is_some() && !state.status.is_empty() {
                    ui.separator();
                    for line in state.status.lines() {
                        ui.label(language.translate(line));
                    }
                }
            });
        state.open = open && !close_empty;
        self.publication_ui = state;
        if let Some(edit) = edit {
            self.publication_prepare(edit);
        }
        if let Some((kind, id)) = configure {
            self.publication_draft(kind, Some(id));
        }
        if let Some(kind) = next {
            self.publication_draft(kind, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(ctx: &Context, app: &mut AtelierApp, time: f64, events: Vec<Event>) -> FullOutput {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200., 900.))),
                time: Some(time),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                app.publication_window(ui.ctx());
                app.design_process_window(ui.ctx());
            },
        );
        // This headless frame consumes shapes only; explicitly discard texture
        // uploads instead of dropping an unhandled egui texture delta.
        output.textures_delta.clear();
        output
    }

    fn button_center(output: &FullOutput, label: &str) -> Pos2 {
        fn find(shape: &egui::Shape, label: &str) -> Option<Rect> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(Rect::from_min_size(text.pos, text.galley.size()))
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|shape| {
                find(&shape.shape, label)
                    .map(|rect| rect.intersect(shape.clip_rect))
                    .filter(Rect::is_positive)
                    .map(|rect| rect.center())
            })
            .expect("publication button is visible")
    }

    fn click(ctx: &Context, app: &mut AtelierApp, time: f64, point: Pos2) {
        for (offset, pressed) in [(0., true), (0.04, false)] {
            frame(
                ctx,
                app,
                time + offset,
                vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }

    fn press(ctx: &Context, app: &mut AtelierApp, time: &mut f64, label: &str) {
        frame(ctx, app, *time, vec![]);
        *time += 0.1;
        let output = frame(ctx, app, *time, vec![]);
        *time += 0.1;
        click(ctx, app, *time, button_center(&output, label));
        *time += 0.1;
    }

    #[test]
    fn publication_native_buttons_confirm_cancel_and_history_with_or_without_task() {
        for with_task in [false, true] {
            let ctx = Context::default();
            AtelierApp::style(&ctx);
            ctx.global_style_mut(|style| style.animation_time = 0.);
            let mut app = AtelierApp::from_renderer(None, "Publication native confirmation".into());
            app.recovery_slot = None;
            app.language = UiLanguage::English;
            app.host.document.editor =
                if let Some(path) = std::env::var_os("OPENARCHI_PUBLICATION_UI_PROJECT") {
                    Editor::from_stored_document(&PathBuf::from(path)).unwrap()
                } else {
                    let mut project = Project::default();
                    project.add(
                        0,
                        Material::Timber,
                        Shape::ConceptMass {
                            spec: crate::concept_mass::ConceptMassSpec {
                                outline: vec![
                                    Point::new(0., 0.),
                                    Point::new(8., 0.),
                                    Point::new(8., 6.),
                                    Point::new(0., 6.),
                                ],
                                height: 6.,
                                ..Default::default()
                            },
                        },
                    );
                    Editor::new(project)
                };
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .design_process
                    .task()
                    .is_none()
            );
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .drawings
                    .publication
                    .views
                    .is_empty()
            );
            if with_task {
                let e = &app.host.document.editor;
                let source = e
                    .project
                    .elements
                    .iter()
                    .find(|e| {
                        matches!(e.shape, Shape::ConceptMass { .. })
                            && e.design_option.is_none()
                            && e.worksheet.is_none()
                    })
                    .unwrap()
                    .id;
                let prepared = crate::design_process::service::prepare_create(
                    e,
                    &storage::new_document_identity(),
                    crate::design_process::service::Draft {
                        name: "Existing design task".into(),
                        question: "Compare two massing alternatives".into(),
                        statements: vec![],
                        candidate_names: ["Alternative A".into(), "Alternative B".into()],
                        source_ids: vec![source],
                        entry: crate::design_process::Entry::ManualInterface,
                    },
                )
                .unwrap();
                app.host
                    .document
                    .editor
                    .commit_change("Task fixture", &prepared)
                    .unwrap();
            }
            let before = app.host.document.editor.project.clone();
            let root = std::env::temp_dir().join(format!(
                "oa-publication-native-{}",
                storage::new_document_identity()
            ));
            app.host
                .configure_operation_journal(Some(root.clone()))
                .unwrap();
            let mut time = 0.;
            // Cancelling the first settings draft closes its otherwise empty window.
            app.publication_draft(ItemKind::View, None);
            press(&ctx, &mut app, &mut time, "Cancel");
            assert!(app.publication_ui.draft.is_none());
            assert!(!app.publication_ui.open);
            assert_eq!(app.host.document.editor.project, before);

            app.publication_draft(ItemKind::View, None);
            press(&ctx, &mut app, &mut time, "Review change…");
            assert!(
                app.process_ui.preview.is_some(),
                "{}",
                app.publication_ui.status
            );
            press(&ctx, &mut app, &mut time, "Cancel design proposal");
            assert!(app.process_ui.preview.is_none());
            assert_eq!(app.host.document.editor.project, before);

            for kind in [ItemKind::View, ItemKind::Layout, ItemKind::Set] {
                app.publication_draft(kind, None);
                press(&ctx, &mut app, &mut time, "Review change…");
                let request = app
                    .process_ui
                    .preview
                    .as_ref()
                    .expect("real review button prepares proposal")
                    .id
                    .clone();
                let target = app.host.operation_target();
                let revision = app.host.document.editor.revision;
                press(&ctx, &mut app, &mut time, "Confirm design change");
                assert!(app.process_ui.preview.is_none(), "{}", app.process_ui.error);
                assert_eq!(app.host.document.editor.revision, revision + 1);
                assert_eq!(
                    app.host.document.editor.project.design_process,
                    before.design_process
                );
                assert_eq!(app.host.document.editor.project.elements, before.elements);
                let result = app.host.inspect_operation(target, &request);
                assert_eq!(result["result"]["status"], "committed", "{result}");
                assert_eq!(result["result"]["current_effect"], "AfterImage", "{result}");
                let journal: serde_json::Value = serde_json::from_slice(
                    &std::fs::read(root.join(format!(
                        "{}.json",
                        app.host.document.editor.project_identity()
                    )))
                    .unwrap(),
                )
                .unwrap();
                let records = journal["records"].as_object().unwrap();
                assert!(records.values().all(|r| r["native_confirmation"] == true
                    && r["intent_payload"]["kind"] == "trusted_native_publication_proposal_v1"
                    && r["intent_payload"]["task_id"].is_null()));
                // Avoid launching a paper preview worker in this transaction test.
                let (selected_kind, id) = app.publication_ui.selected.unwrap();
                app.publication_ui.preview_key = Some((
                    app.host.document.editor.document_session(),
                    app.host.document.editor.revision,
                    selected_kind,
                    id,
                ));
            }
            let after = app.host.document.editor.project.clone();
            assert_eq!(after.drawings.publication.views.len(), 1);
            assert_eq!(after.drawings.publication.layouts.len(), 1);
            assert_eq!(after.drawings.publication.sets.len(), 1);
            for _ in 0..3 {
                app.dispatch_history(false);
            }
            assert_eq!(
                app.host.document.editor.project.drawings.publication,
                before.drawings.publication
            );
            assert_eq!(
                app.host.document.editor.project.design_process,
                before.design_process
            );
            for _ in 0..3 {
                app.dispatch_history(true);
            }
            assert_eq!(
                app.host.document.editor.project.drawings.publication,
                after.drawings.publication
            );
            assert_eq!(
                app.host.document.editor.project.design_process,
                before.design_process
            );
            drop(app);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn disconnected_publication_preserves_identity_until_original_result_is_known() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "Publication recovery test".into());
        app.recovery_slot = None;
        app.language = UiLanguage::English;
        let mut project = Project::default();
        project.add(
            0,
            Material::Timber,
            Shape::ConceptMass {
                spec: crate::concept_mass::ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(8., 0.),
                        Point::new(8., 6.),
                        Point::new(0., 6.),
                    ],
                    height: 6.,
                    ..Default::default()
                },
            },
        );
        for edit in [
            Edit::CreateView {
                name: "Saved view".into(),
                story: 0,
                worksheet: None,
                crop_m: [-1., -1., 9., 7.],
                scale: 100,
            },
            Edit::CreateLayout {
                name: "A3 layout".into(),
                view_id: 1,
                update_mode: UpdateMode::Automatic,
                source: None,
            },
            Edit::CreateSet {
                name: "PDF issue".into(),
                layout_ids: vec![2],
            },
        ] {
            project.drawings = publication::apply(&project, &edit).unwrap();
        }
        app.host.document.editor = Editor::new(project);
        let session = app.host.document.editor.document_session();
        let revision = app.host.document.editor.revision;
        // Never create this directory: even a regression which dispatches a
        // second worker cannot write an output artifact during this UI test.
        let output_dir = std::env::temp_dir().join(format!(
            "oa-publication-ui-{}",
            storage::new_document_identity()
        ));
        assert!(!output_dir.exists());
        let original = (output_dir.clone(), "original-request".into());
        let (tx, rx) = channel();
        drop(tx);
        app.publication_ui = PublicationUi {
            open: true,
            session: Some(session),
            selected: Some((ItemKind::Set, 3)),
            output_dir: output_dir.display().to_string(),
            preview_key: Some((session, revision, ItemKind::Set, 3)),
            publish: Some(rx),
            publication_request: Some(original.clone()),
            ..Default::default()
        };

        frame(&ctx, &mut app, 0., vec![]);
        let output = frame(&ctx, &mut app, 0.1, vec![]);
        assert!(app.publication_ui.publication_unresolved);
        assert!(!app.publication_ui.publication_worker_failed);
        assert!(app.publication_ui.publish.is_none());
        assert_eq!(
            app.publication_ui.publication_request,
            Some(original.clone())
        );
        // Exercise the real disabled button, rather than merely repeating its
        // boolean condition in a test. It must not allocate a new request ID.
        click(&ctx, &mut app, 0.2, button_center(&output, "Publish PDF"));
        assert_eq!(
            app.publication_ui.publication_request,
            Some(original.clone())
        );
        assert!(app.publication_ui.publish.is_none());

        let (tx, rx) = channel();
        tx.send(Ok(publication::output::PublicationStatus::NotFound))
            .unwrap();
        app.publication_ui.readback = Some(rx);
        frame(&ctx, &mut app, 0.3, vec![]);
        assert!(
            app.publication_ui.publication_unresolved,
            "NotFound after a disconnected worker does not prove no publication can still finish"
        );
        assert_eq!(
            app.publication_ui.publication_request,
            Some(original.clone())
        );

        let (tx, rx) = channel();
        drop(tx);
        app.publication_ui.readback = Some(rx);
        frame(&ctx, &mut app, 0.4, vec![]);
        assert!(
            app.publication_ui.readback.is_none(),
            "disconnected readback must stop polling its dead receiver"
        );
        frame(&ctx, &mut app, 0.5, vec![]);
        assert!(app.publication_ui.readback.is_none());
        assert!(app.publication_ui.publication_unresolved);
        assert_eq!(
            app.publication_ui.publication_request,
            Some(original.clone())
        );

        let (tx, rx) = channel();
        tx.send(Ok(publication::output::PublicationStatus::Failed {
            plan_sha256: "a".repeat(64),
            original_request: serde_json::json!({"request_id":"original-request"}),
            message: "Original output worker finished with a recorded failure".into(),
        }))
        .unwrap();
        app.publication_ui.readback = Some(rx);
        frame(&ctx, &mut app, 0.6, vec![]);
        assert!(!app.publication_ui.publication_unresolved);
        assert_eq!(app.publication_ui.publication_request, Some(original));
        let output = frame(&ctx, &mut app, 0.7, vec![]);
        click(&ctx, &mut app, 0.8, button_center(&output, "Publish PDF"));
        assert_ne!(
            app.publication_ui.publication_request.as_ref().unwrap().1,
            "original-request",
            "a new user publication is admitted only after resolving the original outcome"
        );
        assert!(app.publication_ui.publish.is_some());
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(!output_dir.exists());
    }
}
