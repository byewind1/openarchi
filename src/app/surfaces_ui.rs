//! Presentation controls beside the existing canvas; no independent model state.
use super::*;
use std::hash::Hash;

/// One shared picker for every element-level surface field.
pub(crate) fn surface_combo(
    ui: &mut Ui,
    language: UiLanguage,
    library: &crate::surfaces::SurfaceLibrary,
    value: &mut crate::surfaces::SurfaceId,
    salt: impl Hash + std::fmt::Debug,
) -> Response {
    super::surface_picker_ui::picker(ui, language, library, value, salt)
}

/// Wall face picker: `None` inherits the element surface.
pub(crate) fn wall_face_surface_combo(
    ui: &mut Ui,
    language: UiLanguage,
    library: &crate::surfaces::SurfaceLibrary,
    value: &mut crate::surfaces::SurfaceRef,
    salt: impl Hash + std::fmt::Debug,
) -> Response {
    let mut selected = value.id().unwrap_or(crate::surfaces::SurfaceId(0));
    let label = language.translate("Use element surface");
    let response = super::surface_picker_ui::picker_label(
        ui,
        language,
        library,
        &mut selected,
        salt,
        if value.id().is_none() {
            Some(label)
        } else {
            None
        },
        Some(label),
    );
    if response.changed() {
        *value = if selected.0 == 0 {
            crate::surfaces::SurfaceRef::Inherit
        } else {
            crate::surfaces::SurfaceRef::Id(selected)
        };
    }
    response
}

/// Space picker: inherit the element surface or reference one library entry.
pub(crate) fn zone_surface_combo(
    ui: &mut Ui,
    language: UiLanguage,
    library: &crate::surfaces::SurfaceLibrary,
    value: &mut crate::zones::surfaces::ZoneSurface,
    salt: impl Hash + std::fmt::Debug,
) -> Response {
    let mut selected = match value {
        crate::zones::surfaces::ZoneSurface::Surface { id } => *id,
        _ => crate::surfaces::SurfaceId(0),
    };
    let label = language.translate("Inherit element surface");
    let inherited = selected.0 == 0;
    let response = super::surface_picker_ui::picker_label(
        ui,
        language,
        library,
        &mut selected,
        salt,
        if inherited { Some(label) } else { None },
        Some(label),
    );
    if response.changed() {
        *value = if selected.0 == 0 {
            crate::zones::surfaces::ZoneSurface::Inherit
        } else {
            crate::zones::surfaces::ZoneSurface::Surface { id: selected }
        };
    }
    response
}
impl AtelierApp {
    pub(super) fn preview_space_surfaces(&mut self, ids: Vec<u64>, seed: String) {
        if self.menu_gated() || self.workbench_pointer_active() || self.pending_design_parameters()
        {
            return;
        }
        let editor = &self.host.document.editor;
        let result =
            crate::zones::surfaces::random_commands(editor, &ids, &seed).and_then(|commands| {
                editor
                    .prepare_change(editor.revision, commands)
                    .map_err(|e| e.message)
            });
        if let Err(error) = &result {
            self.host.document.editor.status = error.clone();
        }
        self.process_set_preview(seed, "Assign space surfaces", result);
    }
    pub(super) fn apply_3d_style(&mut self, style: crate::view_settings::Model3dStyle) {
        if self.menu_gated() || self.workbench_pointer_active() || self.pending_design_parameters()
        {
            return;
        }
        let editor = &self.host.document.editor;
        if editor.project.plan_options.model_3d_style == style {
            return;
        }
        let result = editor
            .prepare_change(editor.revision, vec![style.command(&editor.project)])
            .map_err(|e| e.message)
            .and_then(|change| {
                self.host
                    .commit_prepared(
                        self.host.context(),
                        &storage::new_document_identity(),
                        &change,
                    )
                    .map(|_| ())
            });
        if let Err(error) = result {
            self.host.document.editor.status = error;
        }
    }
    pub(super) fn model_surfaces_ui(&mut self, ui: &mut Ui) {
        self.sync_trace_context();
        use crate::view_settings::Model3dStyle;
        let language = self.language;
        let gated = self.menu_gated()
            || self.workbench_pointer_active()
            || self.pending_design_parameters();
        let editor = &self.host.document.editor;
        let selected = editor.selection_ids();
        let filter = self.model_view_filter(&selected);
        let selected_zones: Vec<_> = editor
            .project
            .elements
            .iter()
            .filter(|e| selected.contains(&e.id) && matches!(e.shape, Shape::Zone { .. }))
            .map(|e| e.id)
            .collect();
        let (scope, ids) = if selected_zones.is_empty() {
            (
                "Visible spaces",
                editor
                    .project
                    .elements
                    .iter()
                    .filter(|e| {
                        matches!(e.shape, Shape::Zone { .. }) && filter.includes(&editor.project, e)
                    })
                    .map(|e| e.id)
                    .collect::<Vec<_>>(),
            )
        } else {
            ("Selected spaces", selected_zones)
        };
        let old = editor.project.plan_options.model_3d_style;
        let mut style = old;
        let mut random = false;
        ui.add_enabled_ui(!gated, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(language.translate("3D display"));
                for option in [
                    Model3dStyle::Wireframe,
                    Model3dStyle::Shaded,
                    Model3dStyle::ShadedWithEdges,
                ] {
                    ui.selectable_value(&mut style, option, language.translate(option.label()));
                }
                ui.separator();
                random = ui
                    .add_enabled(
                        !ids.is_empty(),
                        egui::Button::new(language.translate("Randomize space surfaces")),
                    )
                    .clicked();
                ui.label(format!("{}: {}", language.translate(scope), ids.len()));
                ui.separator();
                if ui
                    .button(format!(
                        "{} · {}",
                        language.translate("Trace Reference"),
                        self.trace_reference_label()
                    ))
                    .on_hover_text(
                        language.translate("3D CAD reference follows the model plan Trace."),
                    )
                    .clicked()
                {
                    self.open_trace_palette();
                }
            })
        });
        if old != style {
            self.apply_3d_style(style);
        }
        if random {
            self.preview_space_surfaces(ids, storage::new_document_identity());
        }
    }
}
