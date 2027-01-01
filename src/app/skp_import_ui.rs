use super::*;
use openarchi_core::ifc_import::ImportReceipt;
use openarchi_core::skp_import::{
    SKP_CONVERTER_REPOSITORY, SkpImportRun, SkpPipelineError, import_skp_file, skp_path_allowed,
};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

#[derive(Clone, Copy)]
enum SkpPickerPurpose {
    Import,
    BrowsePath,
}

#[derive(Default)]
pub(super) struct SkpImportUi {
    pub open: bool,
    pub path: String,
    pub converter: String,
    pub dry_run: bool,
    pub error: String,
    pub status_key: String,
    pub receipt: Option<ImportReceipt>,
    pub imported_ids: Vec<u64>,
    pub pending: Option<Receiver<Result<SkpImportRun, SkpPipelineError>>>,
    picker_pending: Option<(SkpPickerPurpose, Receiver<Option<PathBuf>>)>,
    #[cfg(test)]
    pub(super) file_choices: std::collections::VecDeque<Option<PathBuf>>,
    #[cfg(test)]
    pub(super) picker_requests: usize,
}

impl AtelierApp {
    #[cfg(test)]
    fn pick_skp_file(&mut self) -> Option<PathBuf> {
        self.skp_import.picker_requests += 1;
        self.skp_import.file_choices.pop_front().flatten()
    }

    fn request_skp_picker(&mut self, purpose: SkpPickerPurpose, ctx: Option<&Context>) {
        #[cfg(test)]
        {
            let selected = self.pick_skp_file();
            self.finish_skp_picker(purpose, selected, ctx);
        }
        #[cfg(not(test))]
        {
            if self.skp_import.picker_pending.is_some() {
                return;
            }
            let future = rfd::AsyncFileDialog::new()
                .set_title(self.language.translate("Import SKP…"))
                .add_filter("SKP", &["skp"])
                .pick_file();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let selected =
                    super::block_on_dialog_future(future).map(|file| file.path().to_path_buf());
                let _ = tx.send(selected);
            });
            self.skp_import.picker_pending = Some((purpose, rx));
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        }
    }

    fn finish_skp_picker(
        &mut self,
        purpose: SkpPickerPurpose,
        selected: Option<PathBuf>,
        ctx: Option<&Context>,
    ) {
        match purpose {
            SkpPickerPurpose::Import => self.accept_finder_skp_path(selected, ctx),
            SkpPickerPurpose::BrowsePath => {
                if let Some(path) = selected {
                    if skp_path_allowed(&path) {
                        self.skp_import.path = path.display().to_string();
                        self.skp_import.error.clear();
                    } else {
                        self.skp_import.error = self
                            .language
                            .translate("Choose an existing .skp file")
                            .to_owned();
                    }
                }
            }
        }
    }

    fn poll_skp_picker(&mut self, ctx: &Context) {
        let Some((purpose, rx)) = self.skp_import.picker_pending.as_ref() else {
            return;
        };
        let purpose = *purpose;
        match rx.try_recv() {
            Ok(selected) => {
                self.skp_import.picker_pending = None;
                self.finish_skp_picker(purpose, selected, Some(ctx));
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(TryRecvError::Disconnected) => {
                self.skp_import.picker_pending = None;
                self.finish_skp_picker(purpose, None, Some(ctx));
            }
        }
    }

    fn accept_finder_skp_path(&mut self, path: Option<PathBuf>, ctx: Option<&Context>) {
        let Some(path) = path else {
            self.skp_import.open = false;
            return;
        };
        self.skp_import.error.clear();
        if !skp_path_allowed(&path) {
            self.skp_import.open = true;
            self.skp_import.status_key.clear();
            self.skp_import.error = self
                .language
                .translate("Choose an existing .skp file")
                .to_owned();
            self.host.document.editor.status = self.skp_import.error.clone();
            return;
        }
        self.skp_import.path = path.display().to_string();
        self.skp_import.open = true;
        self.start_skp_import(ctx);
    }

    /// Finder-first SKP import: opens the system file dialog with a `.skp`
    /// filter immediately, then starts the shared import pipeline.
    pub(super) fn open_skp_import_dialog(&mut self) {
        self.open_skp_import_dialog_with_context(None);
    }

    pub(super) fn open_skp_import_dialog_with_context(&mut self, ctx: Option<&Context>) {
        if self.skp_import.picker_pending.is_some() {
            return;
        }
        self.skp_import.error.clear();
        self.skp_import.status_key.clear();
        self.skp_import.receipt = None;
        self.request_skp_picker(SkpPickerPurpose::Import, ctx);
    }

    fn poll_skp_import(&mut self) {
        let Some(rx) = self.skp_import.pending.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(result) => {
                self.skp_import.pending = None;
                self.finish_skp_import(result);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.skp_import.pending = None;
                self.skp_import.error = self
                    .language
                    .translate("SKP import worker stopped unexpectedly")
                    .to_owned();
            }
        }
    }

    fn finish_skp_import(&mut self, result: Result<SkpImportRun, SkpPipelineError>) {
        let language = self.language;
        match result {
            Ok(run) => {
                self.skp_import.receipt = Some(run.receipt.clone());
                self.skp_import.imported_ids = run.imported_ids.clone();
                self.skp_import.status_key = if run.receipt.status == "partial" {
                    "SKP import completed with degraded steps".into()
                } else if run.imported_ids.is_empty() {
                    "SKP import completed with no geometry".into()
                } else {
                    "SKP import completed".into()
                };
                if !self.skp_import.dry_run
                    && run.receipt.status != "failed"
                    && let Some(project) = run.project
                {
                    let before_revision = self.host.document.editor.revision;
                    match self.host.document.editor.apply_atomic_project(project) {
                        Ok(()) => {
                            if let Some(receipt) = self.skp_import.receipt.as_mut() {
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
                        Err(error) => self.skp_import.error = error,
                    }
                }
                self.skp_import.error.clear();
            }
            Err(error) => {
                self.skp_import.error = if error.code == "SKP_CONVERTER_NOT_FOUND" {
                    language
                        .translate(
                            "SKP converter not found. Install openskp, set OPENARCHI_SKP_CLI or put openskp on PATH. Project page: https://github.com/iamahsanmehmood/openskp. OpenArchi never downloads executables automatically.",
                        )
                        .to_owned()
                } else {
                    error.message
                };
                self.skp_import.status_key.clear();
                self.skp_import.open = true;
                self.host.document.editor.status = self.skp_import.error.clone();
            }
        }
    }

    fn start_skp_import(&mut self, ctx: Option<&Context>) {
        let language = self.language;
        let path = PathBuf::from(self.skp_import.path.trim());
        if self.skp_import.path.trim().is_empty() || !path.is_file() || !skp_path_allowed(&path) {
            self.skp_import.error = language
                .translate("Choose an existing .skp file")
                .to_owned();
            self.skp_import.open = true;
            self.host.document.editor.status = self.skp_import.error.clone();
            return;
        }
        let converter = {
            let raw = self.skp_import.converter.trim();
            (!raw.is_empty()).then(|| PathBuf::from(raw))
        };
        let base = self.host.document.editor.project.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let result = import_skp_file(
                &path,
                converter.as_deref(),
                Duration::from_secs(120),
                Some(&base),
                false,
            );
            let _ = tx.send(result);
        });
        self.skp_import.pending = Some(rx);
        self.skp_import.error.clear();
        self.skp_import.receipt = None;
        self.skp_import.status_key = "Converting SKP with the external converter…".into();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    pub(super) fn skp_import_window(&mut self, ctx: &Context) {
        self.poll_skp_picker(ctx);
        self.poll_skp_import();
        if !self.skp_import.open {
            return;
        }
        let language = self.language;
        let mut open = true;
        egui::Window::new(language.translate("Import SKP"))
            .open(&mut open)
            .default_width(620.)
            .show(ctx, |ui| {
                if self.skp_import.pending.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            language.translate("Converting SKP with the external converter…"),
                        );
                    });
                    return;
                }
                if !self.skp_import.error.is_empty() {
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
                                RichText::new(&self.skp_import.error)
                                    .color(Color32::from_rgb(120, 32, 22)),
                            );
                        });
                    ui.add_space(6.);
                }
                if !self.skp_import.status_key.is_empty() {
                    ui.strong(language.translate(&self.skp_import.status_key));
                }
                if !self.skp_import.path.is_empty() {
                    ui.label(format!(
                        "{}: {}",
                        language.translate("SKP source file"),
                        self.skp_import.path
                    ));
                }
                ui.horizontal(|ui| {
                    if ui.button(language.translate("Choose another SKP…")).clicked() {
                        self.request_skp_picker(SkpPickerPurpose::Import, Some(ctx));
                    }
                });
                egui::CollapsingHeader::new(language.translate("Advanced import options"))
                    .default_open(
                        !self.skp_import.error.is_empty() || self.skp_import.path.is_empty(),
                    )
                    .show(ui, |ui| {
                        ui.label(language.translate("SKP source file"));
                        ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.skp_import.path)
                                    .desired_width(430.)
                                    .hint_text(".skp"),
                            );
                            if ui.button(language.translate("Browse SKP…")).clicked() {
                                self.request_skp_picker(
                                    SkpPickerPurpose::BrowsePath,
                                    Some(ctx),
                                );
                            }
                        });
                        ui.label(language.translate(
                            "Optional openskp converter path (otherwise OPENARCHI_SKP_CLI or PATH)",
                        ));
                        ui.horizontal(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut self.skp_import.converter)
                                    .desired_width(430.)
                                    .hint_text("openskp"),
                            );
                            if ui.button(language.translate("Browse converter…")).clicked()
                                && let Some(path) = rfd::FileDialog::new().pick_file()
                            {
                                self.skp_import.converter = path.display().to_string();
                            }
                        });
                        ui.checkbox(
                            &mut self.skp_import.dry_run,
                            language.translate(
                                "Dry run: report only, do not add to the project",
                            ),
                        );
                        ui.label(language.translate(
                            "The converter runs as an external process. Its license is separate from OpenArchi.",
                        ));
                        if ui.button(language.translate("Import SKP")).clicked() {
                            self.start_skp_import(Some(ctx));
                        }
                    });
                if let Some(receipt) = self.skp_import.receipt.clone() {
                    ui.separator();
                    super::receipt_ui::show_receipt(ui, language, &receipt.unified);
                    ui.separator();
                    ui.heading(language.translate("SKP import report"));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Concept masses"),
                        receipt.mesh_only_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Native faces"),
                        receipt.mesh_proxy_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Open surfaces"),
                        receipt.mesh_only_by_type.get("open_surface").copied().unwrap_or(0)
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Closed solids"),
                        receipt.mesh_only_by_type.get("closed_solid").copied().unwrap_or(0)
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Skipped"),
                        receipt.skipped_mesh_proxy_count
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Converter"),
                        receipt
                            .tool
                            .as_ref()
                            .map(|tool| format!("{} ({})", tool.version, tool.license))
                            .unwrap_or_default()
                    ));
                    ui.label(format!(
                        "{}: {}",
                        language.translate("Project page"),
                        SKP_CONVERTER_REPOSITORY
                    ));
                    if !receipt.warnings.is_empty() {
                        ui.separator();
                        ui.label(language.translate("Import warnings"));
                        egui::ScrollArea::vertical()
                            .max_height(120.)
                            .show(ui, |ui| {
                                for warning in &receipt.warnings {
                                    ui.label(warning);
                                }
                            });
                    }
                }
            });
        self.skp_import.open = open;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skp_finder_entry_requests_picker_and_filters_extension() {
        let mut app = AtelierApp::from_renderer(None, "SKP finder test".into());
        app.recovery_slot = None;
        app.skp_import.file_choices.push_back(None);
        app.open_skp_import_dialog();
        assert_eq!(app.skp_import.picker_requests, 1);
        assert!(!app.skp_import.open);

        app.skp_import
            .file_choices
            .push_back(Some(PathBuf::from("/tmp/not-skp.txt")));
        app.open_skp_import_dialog();
        assert_eq!(app.skp_import.picker_requests, 2);
        assert!(app.skp_import.open);
        assert!(
            app.skp_import
                .error
                .contains("Choose an existing .skp file")
        );
        assert!(app.skp_import.pending.is_none());
        assert!(!skp_path_allowed(std::path::Path::new("/tmp/model.ifc")));
    }

    #[test]
    fn skp_picker_slot_is_independent_of_the_ifc_picker() {
        let mut app = AtelierApp::from_renderer(None, "SKP picker slot test".into());
        app.recovery_slot = None;
        app.skp_import.file_choices.push_back(None);
        app.open_skp_import_dialog();
        app.ifc_import.file_choices.push_back(None);
        app.open_ifc_import_dialog();
        assert_eq!(app.skp_import.picker_requests, 1);
        assert_eq!(app.ifc_import.picker_requests, 1);
    }
}
