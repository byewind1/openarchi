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
    pub(super) fn visible_or_selected_zone_ids(&self) -> (&'static str, Vec<u64>) {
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
        if selected_zones.is_empty() {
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
        }
    }
    pub(super) fn preview_reset_space_surfaces(&mut self, ids: Vec<u64>, seed: String) {
        if self.menu_gated() || self.workbench_pointer_active() || self.pending_design_parameters()
        {
            return;
        }
        let editor = &self.host.document.editor;
        let result =
            crate::zones::surfaces::reset_to_category_commands(editor, &ids).and_then(|commands| {
                editor
                    .prepare_change(editor.revision, commands)
                    .map_err(|e| e.message)
            });
        if let Err(error) = &result {
            self.host.document.editor.status = error.clone();
        }
        self.process_set_preview(seed, "Assign space surfaces", result);
    }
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
    pub(super) fn apply_zone_3d_display(&mut self, mode: crate::view_settings::Zone3dDisplayMode) {
        if self.menu_gated() || self.workbench_pointer_active() || self.pending_design_parameters()
        {
            return;
        }
        self.zone_3d_display = mode;
        self.persist_work_preference();
        let editor = &self.host.document.editor;
        if editor.project.plan_options.zone_3d_display == mode {
            return;
        }
        let result = editor
            .prepare_change(editor.revision, vec![mode.command(&editor.project)])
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
    pub(super) fn apply_line_width_px(&mut self, width_px: u8) {
        if self.menu_gated() || self.workbench_pointer_active() || self.pending_design_parameters()
        {
            return;
        }
        let width_px = crate::view_settings::clamp_line_width_px(width_px);
        let editor = &self.host.document.editor;
        if editor.project.plan_options.line_width_px == width_px {
            return;
        }
        let result = editor
            .prepare_change(
                editor.revision,
                vec![crate::view_settings::line_width_command(
                    &editor.project,
                    width_px,
                )],
            )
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
    /// Compact/menu path: keeps the capsule in normal vertical flow.
    pub(super) fn model_surfaces_ui(&mut self, ui: &mut Ui) {
        self.model_surfaces_content(ui);
    }

    /// Desktop path: float the capsule over the canvas so no full-width dark
    /// strip is reserved above the warm paper viewport.
    pub(super) fn model_surfaces_overlay(&mut self, ctx: &Context, canvas: Rect) {
        let pos = canvas.left_top() + vec2(8., 8.);
        let area = egui::Area::new(Id::new("model_surfaces_overlay"))
            // Middle keeps the capsule above the canvas but below modal dialogs
            // (Cmd+T) and other Foreground overlays.
            .order(Order::Middle)
            .movable(false)
            .fixed_pos(pos)
            .constrain_to(canvas)
            .show(ctx, |ui| {
                ui.set_max_width((canvas.width() - 16.).max(1.));
                self.model_surfaces_content(ui);
            });
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(Id::new("model_surfaces_overlay_rect"), area.response.rect);
        });
    }

    fn model_surfaces_content(&mut self, ui: &mut Ui) {
        self.sync_trace_context();
        use crate::view_settings::Model3dStyle;
        let language = self.language;
        let gated = self.menu_gated()
            || self.workbench_pointer_active()
            || self.pending_design_parameters();
        let (scope, ids) = self.visible_or_selected_zone_ids();
        let has_override = ids.iter().any(|id| {
            self.host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == *id)
                .is_some_and(
                    |e| matches!(&e.shape, Shape::Zone { spec } if !spec.surface.is_inherit()),
                )
        });
        let editor = &self.host.document.editor;
        let old = editor.project.plan_options.model_3d_style;
        let old_zone_mode = editor.project.plan_options.zone_3d_display;
        let old_line_width = editor.project.plan_options.line_width_px;
        let mut style = old;
        let mut zone_mode = old_zone_mode;
        let mut line_width = old_line_width;
        let mut random = false;
        let mut reset_category = false;
        ui.add_enabled_ui(!gated, |ui| {
            Frame::new()
                .fill(theme::floating_capsule_bg())
                .stroke(Stroke::new(1.0, theme::floating_capsule_border()))
                .corner_radius(theme::RADIUS_PILL)
                .inner_margin(Margin::symmetric(12, 4))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for option in Model3dStyle::ALL {
                            ui.selectable_value(
                                &mut style,
                                option,
                                language.translate(option.label()),
                            );
                        }
                        ui.separator();
                        let width_enabled = old.supports_line_width();
                        let effective_width = if width_enabled {
                            old_line_width
                        } else {
                            crate::view_settings::LINE_WIDTH_MIN_PX
                        };
                        ui.add_enabled_ui(width_enabled, |ui| {
                            ui.menu_button(
                                format!(
                                    "{}: {}",
                                    language.translate("Line Width"),
                                    language.translate(crate::view_settings::line_width_px_label(
                                        effective_width
                                    ))
                                ),
                                |ui| {
                                    for width_px in crate::view_settings::LINE_WIDTH_PX_OPTIONS {
                                        if ui
                                            .selectable_label(
                                                effective_width == width_px,
                                                language.translate(
                                                    crate::view_settings::line_width_px_label(
                                                        width_px,
                                                    ),
                                                ),
                                            )
                                            .clicked()
                                        {
                                            line_width = width_px;
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        });
                        ui.separator();
                        ui.menu_button(language.translate(old_zone_mode.short_label()), |ui| {
                            for option in crate::view_settings::Zone3dDisplayMode::ALL {
                                if ui
                                    .selectable_label(
                                        old_zone_mode == option,
                                        language.translate(option.label()),
                                    )
                                    .clicked()
                                {
                                    zone_mode = option;
                                    ui.close();
                                }
                            }
                        });
                        ui.separator();
                        let previous_padding = ui.spacing().button_padding.x;
                        ui.spacing_mut().button_padding.x = 17.;
                        let display_btn =
                            ui.menu_button(language.translate("Display"), |ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{}: {}",
                                        language.translate(scope),
                                        ids.len()
                                    ))
                                    .small()
                                    .color(theme::MUTED),
                                );
                                random = ui
                                    .add_enabled(
                                        !ids.is_empty(),
                                        egui::Button::new(
                                            language.translate("Randomize space surfaces"),
                                        ),
                                    )
                                    .clicked();
                                if random {
                                    ui.close();
                                }
                                reset_category = ui
                                    .add_enabled(
                                        has_override,
                                        egui::Button::new(
                                            language.translate("Color spaces by category"),
                                        ),
                                    )
                                    .clicked();
                                if reset_category {
                                    ui.close();
                                }
                                ui.separator();
                                if ui
                                    .button(format!(
                                        "{} · {}",
                                        language.translate("Trace Reference"),
                                        self.trace_reference_label()
                                    ))
                                    .on_hover_text(language.translate(
                                        "3D CAD reference follows the model plan Trace.",
                                    ))
                                    .clicked()
                                {
                                    self.open_trace_palette();
                                    ui.close();
                                }
                            });
                        ui.spacing_mut().button_padding.x = previous_padding;
                        let chevron_center = pos2(
                            display_btn.response.rect.right() - 10.,
                            display_btn.response.rect.center().y,
                        );
                        ui.painter().add(egui::Shape::line(
                            vec![
                                chevron_center + vec2(-3., -1.5),
                                chevron_center + vec2(0., 1.5),
                                chevron_center + vec2(3., -1.5),
                            ],
                            Stroke::new(1.3, theme::MUTED),
                        ));
                    });
                });
        });
        if old != style {
            self.apply_3d_style(style);
        }
        if old_zone_mode != zone_mode {
            self.apply_zone_3d_display(zone_mode);
        }
        if old_line_width != line_width {
            self.apply_line_width_px(line_width);
        }
        if random {
            self.preview_space_surfaces(ids, storage::new_document_identity());
        } else if reset_category {
            self.preview_reset_space_surfaces(ids, storage::new_document_identity());
        }
    }
}
