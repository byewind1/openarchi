use super::*;
use openarchi_core::ifc_import::{
    IfcImportRun, IfcPipelineError, ImportReceipt, apply_transform_to_elements,
    convert_proxy_to_zone, ifc_path_allowed, import_ifc_file, imported_proxy_bounds,
    is_imported_proxy, lock_imported_skeleton,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

const DOWNLOAD_URL: &str = "https://github.com/openbimrs/ifc/releases";

#[derive(Clone, Copy)]
enum IfcPickerPurpose {
    Import,
    BrowsePath,
}

#[derive(Default)]
pub(super) struct IfcImportUi {
    pub open: bool,
    pub path: String,
    pub converter: String,
    pub dry_run: bool,
    pub error: String,
    pub status_key: String,
    pub receipt: Option<ImportReceipt>,
    pub imported_ids: Vec<u64>,
    pub pending: Option<Receiver<Result<IfcImportRun, IfcPipelineError>>>,
    picker_pending: Option<(IfcPickerPurpose, Receiver<Option<PathBuf>>)>,
    pub align_active: bool,
    pub source_a: [f64; 2],
    pub source_b: [f64; 2],
    pub target_a: [f64; 2],
    pub target_b: [f64; 2],
    pub align_elevation: f64,
    #[cfg(test)]
    pub(super) file_choices: std::collections::VecDeque<Option<PathBuf>>,
    #[cfg(test)]
    pub(super) picker_requests: usize,
}

impl AtelierApp {
    #[cfg(test)]
    fn pick_ifc_file(&mut self) -> Option<PathBuf> {
        self.ifc_import.picker_requests += 1;
        self.ifc_import.file_choices.pop_front().flatten()
    }

    fn request_ifc_picker(&mut self, purpose: IfcPickerPurpose, ctx: Option<&Context>) {
        #[cfg(test)]
        {
            let selected = self.pick_ifc_file();
            self.finish_ifc_picker(purpose, selected, ctx);
        }
        #[cfg(not(test))]
        {
            if self.ifc_import.picker_pending.is_some() {
                return;
            }
            let future = rfd::AsyncFileDialog::new()
                .set_title(self.language.translate("Import IFC…"))
                .add_filter("IFC", &["ifc"])
                .pick_file();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let selected =
                    super::block_on_dialog_future(future).map(|file| file.path().to_path_buf());
                let _ = tx.send(selected);
            });
            self.ifc_import.picker_pending = Some((purpose, rx));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        }
    }

    fn finish_ifc_picker(
        &mut self,
        purpose: IfcPickerPurpose,
        selected: Option<PathBuf>,
        ctx: Option<&Context>,
    ) {
        match purpose {
            IfcPickerPurpose::Import => self.accept_finder_ifc_path(selected, ctx),
            IfcPickerPurpose::BrowsePath => {
                if let Some(path) = selected {
                    if ifc_path_allowed(&path) {
                        self.ifc_import.path = path.display().to_string();
                        self.ifc_import.error.clear();
                    } else {
                        self.ifc_import.error = self
                            .language
                            .translate("Choose an existing .ifc file")
                            .to_owned();
                    }
                }
            }
        }
    }

    fn poll_ifc_picker(&mut self, ctx: &Context) {
        let Some((purpose, rx)) = self.ifc_import.picker_pending.as_ref() else {
            return;
        };
        let purpose = *purpose;
        match rx.try_recv() {
            Ok(selected) => {
                self.ifc_import.picker_pending = None;
                self.finish_ifc_picker(purpose, selected, Some(ctx));
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(TryRecvError::Disconnected) => {
                self.ifc_import.picker_pending = None;
                self.finish_ifc_picker(purpose, None, Some(ctx));
            }
        }
    }

    fn accept_finder_ifc_path(&mut self, path: Option<PathBuf>, ctx: Option<&Context>) {
        let Some(path) = path else {
            self.ifc_import.open = false;
            return;
        };
        self.ifc_import.error.clear();
        if !ifc_path_allowed(&path) {
            self.ifc_import.open = true;
            self.ifc_import.status_key.clear();
            self.ifc_import.error = self
                .language
                .translate("Choose an existing .ifc file")
                .to_owned();
            self.host.document.editor.status = self.ifc_import.error.clone();
            return;
        }
        self.ifc_import.path = path.display().to_string();
        self.ifc_import.open = true;
        self.start_ifc_import(ctx);
    }

    /// Finder-first IFC import: opens the system file dialog with an .ifc filter
    /// immediately, then starts the existing import pipeline with the chosen path.
    pub(super) fn open_ifc_import_dialog(&mut self) {
        self.open_ifc_import_dialog_with_context(None);
    }

    pub(super) fn open_ifc_import_dialog_with_context(&mut self, ctx: Option<&Context>) {
        if self.ifc_import.picker_pending.is_some() {
            return;
        }
        self.ifc_import.error.clear();
        self.ifc_import.status_key.clear();
        self.ifc_import.receipt = None;
        self.request_ifc_picker(IfcPickerPurpose::Import, ctx);
    }

    fn poll_ifc_import(&mut self) {
        let Some(rx) = self.ifc_import.pending.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => {
                self.ifc_import.pending = None;
                self.finish_ifc_import(result);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.ifc_import.pending = None;
                self.ifc_import.error = self
                    .language
                    .translate("IFC import worker stopped unexpectedly")
                    .to_owned();
            }
        }
    }

    fn finish_ifc_import(&mut self, result: Result<IfcImportRun, IfcPipelineError>) {
        let language = self.language;
        match result {
            Ok(run) => {
                self.ifc_import.receipt = Some(run.receipt.clone());
                self.ifc_import.imported_ids = run.imported_ids.clone();
                self.ifc_import.status_key = if run.receipt.status == "validation_failed" {
                    "IFC validation found issues; import stopped".into()
                } else if run.receipt.status == "partial" {
                    "IFC import completed with degraded steps".into()
                } else {
                    "IFC import completed".into()
                };
                if !self.ifc_import.dry_run
                    && run.receipt.status != "validation_failed"
                    && let Some(project) = run.project
                {
                    self.ifc_import.align_active = true;
                    if let Some([[x0, y0], [x1, y1]]) =
                        imported_proxy_bounds(&project, &run.imported_ids)
                    {
                        self.ifc_import.source_a = [x0, y0];
                        self.ifc_import.source_b = [x1, y1];
                        self.ifc_import.target_a = [x0, y0];
                        self.ifc_import.target_b = [x1, y1];
                    }
                    let before_revision = self.host.document.editor.revision;
                    match self.host.document.editor.apply_atomic_project(project) {
                        Ok(()) => {
                            if let Some(receipt) = self.ifc_import.receipt.as_mut() {
                                receipt.unified.undo_ref =
                                    openarchi_core::receipt::ReceiptUndoRef::recorded_without_id(
                                        before_revision,
                                        self.host.document.editor.revision,
                                    );
                            }
                            self.host.document.editor.set_selection(Vec::new());
                            self.view = View::Model;
                            self.fit();
                        }
                        Err(error) => self.ifc_import.error = error,
                    }
                }
                self.ifc_import.error.clear();
            }
            Err(error) => {
                self.ifc_import.error = if error.code == "IFC_CONVERTER_NOT_FOUND" {
                    language
                        .translate(
                            "IFC converter not found. Install openbim-ifc, set OPENARCHI_IFC_CLI or put openbim-ifc on PATH. Download page: https://github.com/openbimrs/ifc/releases. OpenArchi never downloads executables automatically.",
                        )
                        .replace("{url}", DOWNLOAD_URL)
                } else {
                    error.message
                };
                self.ifc_import.status_key.clear();
                self.ifc_import.open = true;
                self.host.document.editor.status = self.ifc_import.error.clone();
            }
        }
    }

    fn start_ifc_import(&mut self, ctx: Option<&Context>) {
        let language = self.language;
        let path = PathBuf::from(self.ifc_import.path.trim());
        if self.ifc_import.path.trim().is_empty() || !path.is_file() || !ifc_path_allowed(&path) {
            self.ifc_import.error = language
                .translate("Choose an existing .ifc file")
                .to_owned();
            self.ifc_import.open = true;
            self.host.document.editor.status = self.ifc_import.error.clone();
            return;
        }
        let converter = {
            let raw = self.ifc_import.converter.trim();
            (!raw.is_empty()).then(|| PathBuf::from(raw))
        };
        let base = self.host.document.editor.project.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = import_ifc_file(
                &path,
                converter.as_deref(),
                Duration::from_secs(120),
                Some(&base),
                false,
            );
            let _ = tx.send(result);
        });
        self.ifc_import.pending = Some(rx);
        self.ifc_import.error.clear();
        self.ifc_import.receipt = None;
        self.ifc_import.status_key = "Converting IFC with the external converter…".into();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    fn apply_ifc_alignment(&mut self) {
        let language = self.language;
        let transform = match openarchi_core::cad_reference::Transform::from_two_points(
            self.ifc_import.source_a,
            self.ifc_import.source_b,
            Point::new(self.ifc_import.target_a[0], self.ifc_import.target_a[1]),
            Point::new(self.ifc_import.target_b[0], self.ifc_import.target_b[1]),
            self.ifc_import.align_elevation,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                self.ifc_import.error = error;
                return;
            }
        };
        let mut next = self.host.document.editor.project.clone();
        match apply_transform_to_elements(&mut next, &self.ifc_import.imported_ids, &transform) {
            Ok(count) => match self.host.document.editor.apply_atomic_project(next) {
                Ok(()) => {
                    self.ifc_import.error.clear();
                    self.ifc_import.status_key =
                        "Aligned imported IFC geometry as one undoable edit".into();
                    self.host.document.editor.status = format!(
                        "{} · {count}",
                        language.translate("Aligned imported IFC geometry as one undoable edit")
                    );
                }
                Err(error) => self.ifc_import.error = error,
            },
            Err(error) => self.ifc_import.error = error,
        }
    }

    fn selected_import_proxies(&self) -> Vec<u64> {
        let project = &self.host.document.editor.project;
        self.host
            .document
            .editor
            .selection_ids()
            .into_iter()
            .filter(|id| {
                project
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .is_some_and(is_imported_proxy)
            })
            .collect()
    }

    fn convert_selected_proxy_to_zone(&mut self) {
        let ids = self.selected_import_proxies();
        if ids.is_empty() {
            self.ifc_import.error = self
                .language
                .translate("Select an imported mesh proxy or Space reference first")
                .to_owned();
            return;
        }
        let mut next = self.host.document.editor.project.clone();
        for id in &ids {
            if let Err(error) = convert_proxy_to_zone(&mut next, *id) {
                self.ifc_import.error = error;
                return;
            }
        }
        match self.host.document.editor.apply_atomic_project(next) {
            Ok(()) => {
                self.ifc_import.error.clear();
                self.ifc_import.status_key =
                    "Converted imported proxy to editable Zone as one undoable edit".into();
            }
            Err(error) => self.ifc_import.error = error,
        }
    }

    fn lock_selected_skeleton(&mut self) {
        let ids = self.selected_import_proxies();
        let mut next = self.host.document.editor.project.clone();
        match lock_imported_skeleton(&mut next, &ids) {
            Ok(_) => match self.host.document.editor.apply_atomic_project(next) {
                Ok(()) => {
                    self.ifc_import.error.clear();
                    self.ifc_import.status_key =
                        "Locked imported skeleton as one undoable edit".into();
                }
                Err(error) => self.ifc_import.error = error,
            },
            Err(error) => self.ifc_import.error = error,
        }
    }

    pub(super) fn ifc_import_window(&mut self, ctx: &Context) {
        self.poll_ifc_picker(ctx);
        self.poll_ifc_import();
        if !self.ifc_import.open {
            return;
        }
        let language = self.language;
        let mut open = true;
        egui::Window::new(language.translate("Import IFC"))
            .open(&mut open)
            .default_width(620.)
            .show(ctx, |ui| {
                if self.ifc_import.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(language.translate("Converting IFC with the external converter…"));
                    });
                    return;
                }
                if !self.ifc_import.error.is_empty() {
                    egui::Frame::new()
                        .fill(Color32::from_rgb(253, 236, 234))
                        .stroke(Stroke::new(1.5, Color32::from_rgb(177, 60, 40)))
                        .inner_margin(10.)
                        .corner_radius(theme::RADIUS_SM)
                        .show(ui, |ui| {
                            ui.heading(
                                RichText::new(language.translate("Import failed"))
                                    .color(Color32::from_rgb(177, 60, 40)),
                            );
                            ui.add_space(4.);
                            ui.label(
                                RichText::new(&self.ifc_import.error)
                                    .color(Color32::from_rgb(120, 32, 22)),
                            );
                        });
                    ui.add_space(6.);
                }
                if !self.ifc_import.status_key.is_empty() {
                    ui.strong(language.translate(&self.ifc_import.status_key));
                }
                if !self.ifc_import.path.is_empty() {
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC source file"),
                        self.ifc_import.path
                    ));
                }
                ui.horizontal(|ui| {
                    if ui.button(language.translate("Choose another IFC…")).clicked() {
                        self.request_ifc_picker(IfcPickerPurpose::Import, Some(ctx));
                    }
                });
                egui::CollapsingHeader::new(language.translate("Advanced import options"))
                    .default_open(!self.ifc_import.error.is_empty() || self.ifc_import.path.is_empty())
                    .show(ui, |ui| {
                        ui.label(language.translate("IFC source file"));
                        ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.ifc_import.path)
                                    .desired_width(430.)
                                    .hint_text(".ifc"),
                            );
                            if ui.button(language.translate("Browse IFC…")).clicked() {
                                self.request_ifc_picker(IfcPickerPurpose::BrowsePath, Some(ctx));
                            }
                        });
                        ui.label(language.translate("Optional openbim-ifc converter path (otherwise OPENARCHI_IFC_CLI or PATH)"));
                        ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.ifc_import.converter)
                                    .desired_width(430.)
                                    .hint_text("openbim-ifc"),
                            );
                            if ui.button(language.translate("Browse converter…")).clicked()
                                && let Some(path) = rfd::FileDialog::new().pick_file()
                            {
                                self.ifc_import.converter = path.display().to_string();
                            }
                        });
                        ui.checkbox(
                            &mut self.ifc_import.dry_run,
                            language.translate("Dry run: report only, do not add to the project"),
                        );
                        ui.label(language.translate("The converter runs as an external process. Its license is separate from OpenArchi."));
                        if ui.button(language.translate("Import IFC")).clicked() {
                            self.start_ifc_import(Some(ctx));
                        }
                    });
                if let Some(receipt) = self.ifc_import.receipt.clone() {
                    ui.separator();
                    super::receipt_ui::show_receipt(ui, language, &receipt.unified);
                    ui.separator();
                    ui.heading(language.translate("IFC import loss report"));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Mapped semantic"),
                        receipt.mapped_semantic_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Mesh-only"),
                        receipt.mesh_only_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Attribute missing"),
                        receipt.attribute_missing_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Zone references"),
                        receipt.zone_reference_count
                    ));
                    ui.label(format!(
                        "{}: {} / {}",
                        language.translate("Mesh proxies built"),
                        receipt.built_mesh_proxy_count,
                        receipt.mesh_proxy_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Parametric rebuild"),
                        receipt.parametric_rebuild_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Mesh fallback"),
                        receipt.mesh_fallback_count
                    ));
                    if !receipt.parametric_rebuild_by_type.is_empty() {
                        ui.label(format!(
                            "{}: {}",
                            language.translate("Parametric rebuild by type"),
                            receipt
                                .parametric_rebuild_by_type
                                .iter()
                                .map(|(kind, count)| format!("{kind} {count}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    if !receipt.mesh_fallback_by_type.is_empty() {
                        ui.label(format!(
                            "{}: {}",
                            language.translate("Mesh fallback by type"),
                            receipt
                                .mesh_fallback_by_type
                                .iter()
                                .map(|(kind, count)| format!("{kind} {count}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC semantic nodes"),
                        receipt.semantic_spatial_node_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC semantic elements"),
                        receipt.semantic_element_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC openings (semantic only)"),
                        receipt.semantic_opening_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC semantic relations"),
                        receipt.semantic_relation_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("IFC semantic properties"),
                        receipt.semantic_property_count
                    ));
                    ui.label(format!(
                        "{}: {} / {}",
                        language.translate("IFC Brep display"),
                        receipt.brep_display_count,
                        receipt.brep_simplified_display_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Unrecognized entities"),
                        receipt.unrecognized_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Validation"),
                        if receipt.validation.as_ref().is_some_and(|v| v.passed) {
                            language.translate("passed")
                        } else {
                            language.translate("findings")
                        }
                    ));
                    egui::ScrollArea::vertical()
                        .id_salt("ifc_import_receipt_scroll")
                        .max_height(180.)
                        .show(ui, |ui| {
                            for issue in &receipt.attribute_missing {
                                ui.label(format!(
                                    "{}: {} · {}",
                                    language.translate("Attribute missing"),
                                    issue
                                        .name
                                        .clone()
                                        .or(issue.global_id.clone())
                                        .unwrap_or_else(|| "?".into()),
                                    issue.reason
                                ));
                            }
                            for issue in &receipt.unrecognized {
                                ui.label(format!(
                                    "{}: {} · {}",
                                    language.translate("Unrecognized entities"),
                                    issue
                                        .entity_type
                                        .clone()
                                        .unwrap_or_else(|| "?".into()),
                                    issue.reason
                                ));
                            }
                            for warning in &receipt.warnings {
                                ui.label(format!("{}: {warning}", language.translate("Warning")));
                            }
                            if receipt.attribute_missing.is_empty()
                                && receipt.unrecognized.is_empty()
                                && receipt.warnings.is_empty()
                            {
                                ui.label(language.translate("No missing attributes or unrecognized entities"));
                            }
                        });
                    if self.ifc_import.align_active && !self.ifc_import.imported_ids.is_empty() {
                        ui.separator();
                        ui.heading(language.translate("Align to anchor"));
                        ui.label(language.translate("Two-point alignment maps imported geometry onto the project; elevation maps vertical offset."));
                        ui.horizontal(|ui| {
                            ui.label(language.translate("Source point A"));
                            ui.add(DragValue::new(&mut self.ifc_import.source_a[0]).speed(0.1).prefix("x "));
                            ui.add(DragValue::new(&mut self.ifc_import.source_a[1]).speed(0.1).prefix("y "));
                            ui.label(language.translate("Source point B"));
                            ui.add(DragValue::new(&mut self.ifc_import.source_b[0]).speed(0.1).prefix("x "));
                            ui.add(DragValue::new(&mut self.ifc_import.source_b[1]).speed(0.1).prefix("y "));
                        });
                        ui.horizontal(|ui| {
                            ui.label(language.translate("Target point A"));
                            ui.add(DragValue::new(&mut self.ifc_import.target_a[0]).speed(0.1).prefix("x "));
                            ui.add(DragValue::new(&mut self.ifc_import.target_a[1]).speed(1.).prefix("y "));
                            ui.label(language.translate("Target point B"));
                            ui.add(DragValue::new(&mut self.ifc_import.target_b[0]).speed(0.1).prefix("x "));
                            ui.add(DragValue::new(&mut self.ifc_import.target_b[1]).speed(1.).prefix("y "));
                            ui.label(language.translate("Elevation offset"));
                            ui.add(DragValue::new(&mut self.ifc_import.align_elevation).speed(0.1).suffix(" m"));
                        });
                        if ui.button(language.translate("Apply alignment")).clicked() {
                            self.apply_ifc_alignment();
                        }
                    }
                    ui.separator();
                    ui.heading(language.translate("Imported proxy actions"));
                    let selected = self.selected_import_proxies();
                    if selected.is_empty() {
                        ui.label(language.translate("Select an imported mesh proxy or Space reference first"));
                    }
                    if ui
                        .add_enabled(
                            !selected.is_empty(),
                            egui::Button::new(language.translate("Convert proxy to Zone")),
                        )
                        .clicked()
                    {
                        self.convert_selected_proxy_to_zone();
                    }
                    if ui
                        .add_enabled(
                            !selected.is_empty(),
                            egui::Button::new(language.translate("Lock skeleton")),
                        )
                        .clicked()
                    {
                        self.lock_selected_skeleton();
                    }
                }
            });
        self.ifc_import.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ifc_finder_entry_requests_picker_and_filters_extension() {
        let mut app = AtelierApp::from_renderer(None, "IFC finder test".into());
        app.recovery_slot = None;
        app.ifc_import.file_choices.push_back(None);
        app.open_ifc_import_dialog();
        assert_eq!(app.ifc_import.picker_requests, 1);
        assert!(!app.ifc_import.open);

        app.ifc_import
            .file_choices
            .push_back(Some(PathBuf::from("/tmp/not-ifc.txt")));
        app.open_ifc_import_dialog();
        assert_eq!(app.ifc_import.picker_requests, 2);
        assert!(app.ifc_import.open);
        assert!(
            app.ifc_import
                .error
                .contains("Choose an existing .ifc file")
        );
        assert!(app.ifc_import.pending.is_none());
        assert!(!ifc_path_allowed(std::path::Path::new("/tmp/model.dwg")));
    }

    #[test]
    fn imported_ifc_project_prepare_scene_has_visible_triangles() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("crates/openarchi-core/tests/fixtures/ifc_probe");
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let mut entities = Vec::new();
        for class in [
            "IfcWall",
            "IfcSlab",
            "IfcColumn",
            "IfcBeam",
            "IfcSpace",
            "IfcGrid",
            "IfcBuildingStorey",
        ] {
            entities.extend(
                openarchi_core::ifc_import::parse_select_entities(&read(&format!(
                    "select_{class}.json"
                )))
                .unwrap(),
            );
        }
        let input = openarchi_core::ifc_import::IfcImportInput {
            spatial: openarchi_core::ifc_import::parse_spatial_tree(&read("tree.txt")),
            entities,
            support_entities: Vec::new(),
            meshes: openarchi_core::ifc_import::parse_obj_meshes(&read("mesh_sample.obj")),
        };
        let mapped = openarchi_core::ifc_import::map_import(&input);
        let built = openarchi_core::ifc_import::apply_import_to_project(
            &openarchi_core::model::Project::default(),
            &mapped,
            true,
        );
        built
            .project
            .validate()
            .expect("imported project validates");
        let view = crate::render::SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        let scene = crate::render::prepare_scene(&built.project, view, None);
        assert!(
            scene.triangle_count() > 0,
            "imported project must produce visible triangles: {:?}",
            scene.diagnostics
        );
        assert!(
            scene.diagnostics.is_empty(),
            "scene diagnostics: {:?}",
            scene.diagnostics
        );
    }

    #[test]
    fn finish_ifc_import_clears_selection_and_fits_camera_to_imported_geometry() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("crates/openarchi-core/tests/fixtures/ifc_probe");
        let read = |name: &str| std::fs::read_to_string(root.join(name)).unwrap();
        let mut entities = Vec::new();
        for class in [
            "IfcWall",
            "IfcSlab",
            "IfcColumn",
            "IfcBeam",
            "IfcSpace",
            "IfcGrid",
            "IfcBuildingStorey",
        ] {
            entities.extend(
                openarchi_core::ifc_import::parse_select_entities(&read(&format!(
                    "select_{class}.json"
                )))
                .unwrap(),
            );
        }
        let input = openarchi_core::ifc_import::IfcImportInput {
            spatial: openarchi_core::ifc_import::parse_spatial_tree(&read("tree.txt")),
            entities,
            support_entities: Vec::new(),
            meshes: openarchi_core::ifc_import::parse_obj_meshes(&read("mesh_sample.obj")),
        };
        let mapped = openarchi_core::ifc_import::map_import(&input);
        let built = openarchi_core::ifc_import::apply_import_to_project(
            &openarchi_core::model::Project::default(),
            &mapped,
            true,
        );
        assert!(!built.imported_ids.is_empty());
        let project = built.project.clone();
        let imported_ids = built.imported_ids.clone();
        let run = openarchi_core::ifc_import::IfcImportRun {
            mapped: Default::default(),
            receipt: openarchi_core::ifc_import::ImportReceipt::default(),
            project: Some(project.clone()),
            imported_ids,
            converter_path: PathBuf::new(),
        };
        let mut app = AtelierApp::from_renderer(None, "IFC selection and fit test".into());
        app.recovery_slot = None;
        app.finish_ifc_import(Ok(run));
        assert!(
            app.host.document.editor.selection_ids().is_empty(),
            "IFC import must leave no selection"
        );
        assert_eq!(app.view, View::Model);
        let mut expected = AtelierApp::from_renderer(None, "IFC expected fit".into());
        expected.recovery_slot = None;
        expected.host.document.editor = Editor::new(project);
        expected.view = View::Model;
        expected.fit();
        assert_eq!(app.camera.target, expected.camera.target);
        assert_eq!(app.camera.span, expected.camera.span);
        assert!(
            app.camera.target != crate::geometry::Camera::default().target
                || app.camera.span != crate::geometry::Camera::default().span,
            "camera must move from its default to fit the imported geometry"
        );
    }

    #[test]
    fn brep_semantic_element_prepares_visible_scene_triangles() {
        use crate::ifc_brep_display::bounding_box_morph_spec;
        use crate::ifc_semantic::{
            IfcBrepBound, IfcBrepFace, IfcBrepGeometry, IfcSemanticElement, IfcSemanticLayer,
            IfcSemanticRelation, IfcSpatialNode,
        };
        let mut project = openarchi_core::model::Project::default();
        project.ifc_semantics = IfcSemanticLayer {
            schema_version: 1,
            spatial: vec![IfcSpatialNode {
                ifc_id: Some(2),
                global_id: Some("G-STOREY".into()),
                entity_type: "IfcBuildingStorey".into(),
                name: Some("Ground floor".into()),
                children: Vec::new(),
            }],
            elements: vec![IfcSemanticElement {
                ifc_id: Some(5),
                global_id: Some("G-WINDOW".into()),
                entity_type: "IfcWindow".into(),
                name: Some("Window 1".into()),
                property_sets: Vec::new(),
                breps: vec![IfcBrepGeometry {
                    entity_type: "IfcFacetedBrep".into(),
                    vertices: vec![[0., 0., 0.], [2., 0., 0.], [2., 1., 0.], [0., 1., 0.]],
                    faces: vec![IfcBrepFace {
                        bounds: vec![IfcBrepBound {
                            orientation: true,
                            outer: true,
                            vertices: vec![0, 1, 2, 3],
                        }],
                    }],
                }],
            }],
            relationships: vec![IfcSemanticRelation {
                kind: "IfcRelContainedInSpatialStructure".into(),
                global_id: None,
                relating_id: Some(2),
                related_ids: vec![5],
            }],
        };
        project.rebuild_ifc_brep_display_cache();
        let item = project.ifc_brep_display.item_by_global("G-WINDOW").unwrap();
        let spec = bounding_box_morph_spec(item, 0.0).unwrap();
        let id = project.add(
            0,
            openarchi_core::model::Material::Concrete,
            openarchi_core::model::Shape::Morph { spec },
        );
        let element = project.elements.iter_mut().find(|e| e.id == id).unwrap();
        element.semantic_key = Some("G-WINDOW".into());
        element.scope = Some("ifc_import:IfcWindow".into());
        let view = crate::render::SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        let scene = crate::render::prepare_scene(&project, view, None);
        assert!(scene.diagnostics.is_empty(), "{:?}", scene.diagnostics);
        assert!(
            scene.triangle_count() >= 2,
            "Brep window display must produce visible triangles"
        );
        // Selection/highlight uses the same Brep display path.
        let selected = crate::render::prepare_scene(
            &project,
            crate::render::SceneView {
                selected: std::slice::from_ref(&id),
                ..view
            },
            None,
        );
        assert!(selected.triangle_count() >= 2);
        assert!(selected.diagnostics.is_empty());
    }
}
