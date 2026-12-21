use super::*;

#[derive(Clone, Debug)]
pub(super) struct ElementSettingsSections {
    pub geometry: bool,
    pub governance: bool,
    pub advanced: bool,
}

impl Default for ElementSettingsSections {
    fn default() -> Self {
        Self {
            geometry: true,
            governance: true,
            advanced: false,
        }
    }
}

impl AtelierApp {
    pub(super) fn element_settings_dialog(&mut self, ctx: &Context) {
        let Some(mut element) = self.element_settings.clone() else {
            return;
        };
        let stories = self.host.document.editor.project.stories.clone();
        let surfaces = self.host.document.editor.project.surfaces.clone();
        let layer_name = self
            .host
            .document
            .editor
            .project
            .layers
            .layers
            .iter()
            .find(|l| l.id == element.layer.0)
            .map_or_else(
                || self.language.translate("Default layer").to_owned(),
                |l| self.language.translate(&l.name).to_owned(),
            );
        let total_selected = self.host.document.editor.selection_ids().len().max(1);
        let editable_selected = self.selection_settings.as_ref().map_or(1, |s| s.count());
        let mut sections = self.element_settings_sections.clone();
        let mut semantic_key_buf = self.element_settings_semantic_key.clone();
        let mut scope_buf = self.element_settings_scope.clone();
        let mut apply = false;
        let mut accept = false;
        let mut cancel = false;
        let language = self.language;
        let title = match language {
            UiLanguage::SimplifiedChinese => format!(
                "{}{} · {:03}",
                language.translate(element.kind()),
                language.translate("Settings"),
                element.id
            ),
            UiLanguage::English => format!(
                "{} {} · {:03}",
                language.translate(element.kind()),
                language.translate("Settings"),
                element.id
            ),
        };
        let count_badge = language
            .translate("Selected {total} · Editable {editable}")
            .replace("{total}", &total_selected.to_string())
            .replace("{editable}", &editable_selected.to_string());
        let max_body_height = (ctx.content_rect().height() - 200.).clamp(180., 680.);
        let project_snapshot = self.host.document.editor.project.clone();
        let error_text = self.element_settings_error.clone();

        let modal = Modal::new(Id::new("element_settings_dialog")).show(ctx, |ui| {
            ui.set_min_width(540.);
            ui.set_max_width(640.);
            ui.horizontal(|ui| {
                ui.heading(&title);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if element.manual_lock {
                        Frame::new()
                            .fill(theme::LOCK_BG)
                            .stroke(Stroke::new(1., theme::LOCK))
                            .corner_radius(theme::RADIUS_PILL)
                            .inner_margin(Margin::symmetric(8, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(language.translate("Locked"))
                                        .small()
                                        .strong()
                                        .color(theme::LOCK),
                                );
                            });
                    }
                    ui.label(theme::mono_text(
                        count_badge,
                        theme::SIZE_SMALL,
                        theme::MUTED,
                    ));
                });
            });
            ui.label(
                RichText::new(
                    language.translate(
                        "Changes preview after applying and synchronize across all views.",
                    ),
                )
                .small()
                .color(theme::MUTED),
            );
            self.selection_settings_notice(ui);
            ui.separator();

            ScrollArea::vertical()
                .id_salt("element_settings_scroll")
                .max_height(max_body_height)
                .min_scrolled_height(max_body_height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    crate::wall_ui::wall_section(
                        ui,
                        language,
                        "GEOMETRY AND POSITIONING",
                        &mut sections.geometry,
                        |ui| {
                            let current_story =
                                stories.iter().find(|story| story.id == element.story);
                            if Self::uses_two_column_schematic(&element) {
                                ui.columns(2, |cols| {
                                    cols[0].vertical(|ui| {
                                        Self::paint_element_schematic(ui, &element, language);
                                        ui.add_space(8.);
                                        ui.label(
                                            RichText::new(language.translate("Home Story"))
                                                .small()
                                                .color(theme::MUTED),
                                        );
                                        ComboBox::from_id_salt((
                                            "element_story",
                                            "dialog",
                                            element.id,
                                        ))
                                        .selected_text(current_story.map_or_else(
                                            || format!("Level {:02}", element.story),
                                            |story| story.name.clone(),
                                        ))
                                        .width(160.)
                                        .show_ui(
                                            ui,
                                            |ui| {
                                                for story in &stories {
                                                    ui.selectable_value(
                                                        &mut element.story,
                                                        story.id,
                                                        &story.name,
                                                    );
                                                }
                                            },
                                        );
                                        if let Some(story) = current_story {
                                            ui.add_space(4.);
                                            ui.label(theme::mono_text(
                                                format!(
                                                    "{}: {}",
                                                    language.translate("Story elevation"),
                                                    theme::fmt_length_m(story.elevation)
                                                ),
                                                theme::SIZE_MICRO,
                                                theme::MUTED,
                                            ));
                                        }
                                    });
                                    cols[1].vertical(|ui| {
                                        Self::dialog_geometry_fields(
                                            ui,
                                            &mut element,
                                            language,
                                            &surfaces,
                                            &project_snapshot,
                                        );
                                    });
                                });
                            } else {
                                ui.horizontal(|ui| {
                                    ui.label(language.translate("Home Story"));
                                    ComboBox::from_id_salt(("element_story", "dialog", element.id))
                                        .selected_text(current_story.map_or_else(
                                            || format!("Level {:02}", element.story),
                                            |story| story.name.clone(),
                                        ))
                                        .width(180.)
                                        .show_ui(ui, |ui| {
                                            for story in &stories {
                                                ui.selectable_value(
                                                    &mut element.story,
                                                    story.id,
                                                    &story.name,
                                                );
                                            }
                                        });
                                    if let Some(story) = current_story {
                                        ui.label(theme::mono_text(
                                            format!(
                                                "{}: {}",
                                                language.translate("Story elevation"),
                                                theme::fmt_length_m(story.elevation)
                                            ),
                                            theme::SIZE_MICRO,
                                            theme::MUTED,
                                        ));
                                    }
                                });
                                ui.add_space(6.);
                                Self::dialog_geometry_fields(
                                    ui,
                                    &mut element,
                                    language,
                                    &surfaces,
                                    &project_snapshot,
                                );
                            }
                        },
                    );

                    crate::wall_ui::wall_section(
                        ui,
                        language,
                        "IDENTIFICATION AND GOVERNANCE",
                        &mut sections.governance,
                        |ui| {
                            Grid::new(("element_dialog_governance", element.id))
                                .num_columns(2)
                                .spacing([14., 10.])
                                .show(ui, |ui| {
                                    ui.label(language.translate("Element name"));
                                    ui.add(
                                        TextEdit::singleline(&mut element.name).desired_width(260.),
                                    );
                                    ui.end_row();

                                    ui.label(language.translate("Semantic key"));
                                    ui.add(
                                        TextEdit::singleline(&mut semantic_key_buf)
                                            .hint_text(language.translate("e.g. roof.main.south"))
                                            .desired_width(260.),
                                    );
                                    ui.end_row();

                                    ui.label(language.translate("Scope"));
                                    ui.add(
                                        TextEdit::singleline(&mut scope_buf)
                                            .hint_text(language.translate("e.g. envelope"))
                                            .desired_width(260.),
                                    );
                                    ui.end_row();

                                    let lock_label = ui.label(language.translate("Manual lock"));
                                    let mut locked = element.manual_lock;
                                    ui.horizontal(|ui| {
                                        if ui
                                            .checkbox(&mut locked, "")
                                            .labelled_by(lock_label.id)
                                            .changed()
                                        {
                                            // Draft-only: the model is touched only
                                            // by Apply/OK, never by the checkbox.
                                            element.manual_lock = locked;
                                        }
                                    });
                                    ui.end_row();
                                });
                        },
                    );

                    if Self::has_advanced_geometry(&element) {
                        crate::wall_ui::wall_section(
                            ui,
                            language,
                            "ADVANCED GEOMETRY",
                            &mut sections.advanced,
                            |ui| {
                                Self::dialog_advanced_fields(
                                    ui,
                                    &mut element,
                                    language,
                                    &project_snapshot,
                                );
                            },
                        );
                    }
                });

            if !error_text.is_empty() {
                ui.add_space(4.);
                ui.colored_label(theme::ERROR, &error_text);
            }
            ui.add_space(10.);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}: {layer_name} · {}: {}",
                        language.translate("Layer"),
                        language.translate("Scope"),
                        element.scope.as_deref().unwrap_or("—")
                    ))
                    .small()
                    .color(theme::MUTED),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_sized(
                            [94., 32.],
                            Button::new(
                                RichText::new(Self::t(language, "OK")).color(Color32::WHITE),
                            )
                            .fill(theme::ACCENT),
                        )
                        .clicked()
                    {
                        accept = true;
                    }
                    if ui.button(Self::t(language, "Apply")).clicked() {
                        apply = true;
                    }
                    if ui.button(Self::t(language, "Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        });

        self.element_settings_sections = sections;
        self.element_settings_semantic_key = semantic_key_buf;
        self.element_settings_scope = scope_buf;

        self.element_settings = Some(element);
        if apply || accept {
            match self.apply_element_settings() {
                Ok(()) if accept => {
                    self.element_settings = None;
                    self.element_settings_semantic_key.clear();
                    self.element_settings_scope.clear();
                }
                Ok(()) => {}
                Err(error) => self.element_settings_error = self.language.translate(&error).into(),
            }
        }
        if cancel || modal.should_close() {
            self.element_settings = None;
            self.element_settings_semantic_key.clear();
            self.element_settings_scope.clear();
            self.element_settings_error.clear();
        }
    }
    pub(super) fn wall_settings_dialog(&mut self, ctx: &Context) {
        let Some(mut dialog) = self.wall_settings_dialog.take() else {
            return;
        };
        let stories = self.host.document.editor.project.stories.clone();
        let layers = self.host.document.editor.project.layers.clone();
        let surfaces = self.host.document.editor.project.surfaces.clone();
        dialog.selection_total = self.host.document.editor.selection_ids().len();
        dialog.selection_count = self.selection_settings.as_ref().map_or(1, |s| s.count());
        let action = dialog.show(ctx, self.language, &stories, &layers, &surfaces);
        if action == WallDialogAction::None {
            self.wall_settings_dialog = Some(dialog);
            return;
        }
        if action == WallDialogAction::Cancel {
            self.host.document.editor.status =
                self.language.translate("Wall Settings cancelled").into();
            return;
        }
        let result = match dialog.mode {
            crate::wall_ui::WallSettingsMode::Selected(id) => {
                let Some(mut element) = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|element| element.id == id)
                    .cloned()
                else {
                    self.host.document.editor.status = self
                        .language
                        .translate("Wall Settings · The selected wall no longer exists")
                        .into();
                    return;
                };
                dialog.draft.apply_to_element(&mut element).and_then(|()| {
                    if let Some(settings) = &mut self.selection_settings {
                        settings.apply(&mut self.host.document.editor, &element)
                    } else {
                        self.host.document.editor.replace_element(element)
                    }
                })
            }
            crate::wall_ui::WallSettingsMode::Default => dialog
                .draft
                .validate()
                .map(|()| self.apply_wall_default_draft(&dialog.draft)),
        };
        match result {
            Ok(()) => {
                match dialog.mode {
                    crate::wall_ui::WallSettingsMode::Selected(_) => {
                        self.host.document.editor.status =
                            "Wall settings applied · Plan and 3D synchronized".into()
                    }
                    crate::wall_ui::WallSettingsMode::Default => {
                        self.host.document.editor.status =
                            "Wall default settings applied · New walls use these values".into()
                    }
                }
                dialog.error.clear();
                if action != WallDialogAction::Ok {
                    self.wall_settings_dialog = Some(dialog);
                }
            }
            Err(error) => {
                dialog.error = self.language.translate(&error).into();
                self.wall_settings_dialog = Some(dialog);
            }
        }
    }
    pub(super) fn stair_settings_dialog(&mut self, ctx: &Context) {
        if !self.stair_settings_open {
            return;
        }
        let mut apply = false;
        let mut close = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new("stair_settings_dialog")).show(ctx, |ui| {
            ui.set_min_width(430.);
            ui.heading(self.language.translate("Stair Settings"));
            ui.label(
                RichText::new(
                    self.language.translate(
                        "Straight flight · click two plan points after applying settings.",
                    ),
                )
                .color(MUTED),
            );
            ui.separator();
            Grid::new("stair_settings_grid")
                .num_columns(2)
                .spacing([18., 11.])
                .show(ui, |ui| {
                    Self::number(
                        ui,
                        self.language,
                        "Width",
                        &mut self.stair_settings_draft.width,
                    );
                    Self::number(
                        ui,
                        self.language,
                        "Total rise",
                        &mut self.stair_settings_draft.total_rise,
                    );
                    ui.label(self.language.translate("Risers"));
                    ui.add(DragValue::new(&mut self.stair_settings_draft.risers).range(2..=100));
                    ui.end_row();
                    Self::number(
                        ui,
                        self.language,
                        "Slab thickness",
                        &mut self.stair_settings_draft.slab_thickness,
                    );
                    Self::number(
                        ui,
                        self.language,
                        "Handrail height",
                        &mut self.stair_settings_draft.handrail_height,
                    );
                });
            ui.label(self.language.translate("Rise per step: {rise} mm").replace(
                "{rise}",
                &format!(
                    "{:.0}",
                    self.stair_settings_draft.total_rise * 1000.
                        / f64::from(self.stair_settings_draft.risers.max(1))
                ),
            ));
            if !self.stair_settings_error.is_empty() {
                ui.colored_label(Color32::from_rgb(224, 125, 105), &self.stair_settings_error);
            }
            ui.add_space(10.);
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_sized(
                        [112., 32.],
                        Button::new(self.language.translate("Start Drawing")).fill(ACCENT),
                    )
                    .clicked()
                {
                    apply = true;
                    close = true;
                }
                if ui.button(self.language.translate("Apply")).clicked() {
                    apply = true;
                }
                if ui.button(self.language.translate("Cancel")).clicked() {
                    cancel = true;
                }
            });
        });
        if apply {
            match self.stair_settings_draft.validate() {
                Ok(()) => {
                    self.host.document.editor.stair_spec = self.stair_settings_draft.clone();
                    self.stair_settings_error.clear();
                    self.host.document.editor.status =
                        "Stair settings applied · click start and end points in plan".into();
                }
                Err(error) => self.stair_settings_error = error.into(),
            }
        }
        let dismissed = cancel || modal.should_close();
        if (close && self.stair_settings_error.is_empty()) || dismissed {
            self.stair_settings_open = false;
            if dismissed {
                self.host.document.editor.set_tool(Tool::Select);
            }
        }
    }
    pub(super) fn command_preview_dialog(&mut self, ctx: &Context) {
        let Some(title) = self.command_dialog.clone() else {
            return;
        };
        let mut close = false;
        let mut applied = false;
        let modal = Modal::new(Id::new("command_preview_dialog")).show(ctx, |ui| {
            ui.set_min_width(610.);
            ui.set_min_height(430.);
            ui.heading(&title);
            ui.label(RichText::new(self.language.translate("Configuration interface preview")).small().color(MUTED));
            ui.separator();
            ui.horizontal(|ui| {
                for (index, tab) in [(0, "General"), (1, "Geometry"), (2, "Representation"), (3, "Classification") ] {
                    ui.selectable_value(&mut self.command_dialog_tab, index, tab);
                }
            });
            ui.separator();
            ScrollArea::vertical().max_height(290.).show(ui, |ui| {
                match self.command_dialog_tab {
                    0 => {
                        Grid::new("command_preview_general").num_columns(2).spacing([14., 9.]).show(ui, |ui| {
                            ui.label(self.language.translate("Name")); ui.add(TextEdit::singleline(&mut self.command_dialog_name).desired_width(360.)); ui.end_row();
                            ui.label(self.language.translate("Element ID")); ui.add(TextEdit::singleline(&mut self.preview_element_id).desired_width(180.)); ui.end_row();
                            ui.label(self.language.translate("Home Story")); ComboBox::from_id_salt("command_preview_story").selected_text(self.language.translate("Current Story")).show_ui(ui, |ui| { for story in self.host.document.editor.project.stories.clone() { let _ = ui.selectable_label(story.id == self.host.document.editor.story, format!("{} · {}", story.id, story.name)); } }); ui.end_row();
                            ui.label(self.language.translate("Layer")); ComboBox::from_id_salt("command_preview_layer").selected_text(&self.preview_layer).show_ui(ui, |ui| { for layer in ["01 Site", "02 Drafting", "03 Plans - Preliminary", "04 Plans - Approval", "05 Plans - Detailed", "06 Plans - Mechanical", "07 Plans - Structural", "08 Rendering", "09 Layouting"] { ui.selectable_value(&mut self.preview_layer, layer.to_owned(), layer); } }); ui.end_row();
                            ui.label(self.language.translate("State")); ui.checkbox(&mut self.command_dialog_enabled, self.language.translate("Visible and enabled")); ui.end_row();
                        });
                    }
                    1 => {
                        Grid::new("command_preview_geometry").num_columns(2).spacing([14., 9.]).show(ui, |ui| {
                            ui.label(self.language.translate("Length / Width")); ui.add(DragValue::new(&mut self.command_dialog_number).speed(0.05).fixed_decimals(3).suffix(" m")); ui.end_row();
                            ui.label(self.language.translate("Height / Offset")); ui.add(DragValue::new(&mut self.preview_offset).speed(0.05).fixed_decimals(3).suffix(" m")); ui.end_row();
                            ui.label(self.language.translate("Reference")); ComboBox::from_id_salt("command_preview_reference").selected_text(&self.command_dialog_reference).show_ui(ui, |ui| { for value in ["Center", "Inside", "Outside"] { ui.selectable_value(&mut self.command_dialog_reference, value.into(), value); } }); ui.end_row();
                            ui.label(self.language.translate("Method")); ComboBox::from_id_salt("command_preview_method").selected_text(&self.command_dialog_method).show_ui(ui, |ui| { for value in ["Default", "Single", "Continuous", "Polygonal", "Rectangular"] { ui.selectable_value(&mut self.command_dialog_method, value.into(), value); } }); ui.end_row();
                        });
                    }
                    2 => {
                        for value in ["Model View Options", "Pen Set", "Surface Override", "Floor Plan Display", "3D Representation", "Cut Surface", "Line Type"] {
                            ui.horizontal(|ui| { ui.label(value); ComboBox::from_id_salt(value).selected_text(&self.command_dialog_representation).show_ui(ui, |ui| { for option in ["By Element", "By Building Material", "Override", "Hidden", "Visible"] { ui.selectable_value(&mut self.command_dialog_representation, option.into(), option); } }); });
                        }
                    }
                    _ => {
                        for value in ["Classification", "Property Set", "Building Material", "Zone Category", "Renovation Status", "Structural Function"] {
                            ui.horizontal(|ui| { ui.label(value); ComboBox::from_id_salt(value).selected_text(&self.command_dialog_classification).show_ui(ui, |ui| { for option in ["Not assigned", "Architecture", "Structure", "Existing", "New"] { ui.selectable_value(&mut self.command_dialog_classification, option.into(), option); } }); });
                        }
                    }
                }
                ui.separator();
                ui.label(RichText::new(self.language.translate("Preview values are local UI state. This command has no connected model backend.")).small().color(MUTED));
            });
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_sized([90., 30.], Button::new(self.language.translate("OK")).fill(ACCENT)).clicked() { close = true; applied = true; }
                if ui.button(self.language.translate("Apply")).clicked() { applied = true; }
                if ui.button(self.language.translate("Cancel")).clicked() { close = true; }
            });
        });
        if applied {
            self.host.document.editor.status =
                format!("{} · preview values applied locally", title);
        }
        if close || modal.should_close() {
            self.command_dialog = None;
        }
    }
    pub(super) fn plan_options_dialog(&mut self, ctx: &Context) {
        let Some(kind) = self.plan_option_dialog else {
            return;
        };
        if kind == PlanOptionKind::DesignOptions {
            self.design_options_dialog(ctx);
            return;
        }
        let language = self.language;
        let mut options = self.plan_dialog_options.clone();
        let mut apply = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new(("plan_options_dialog", kind as u8))).show(ctx, |ui| {
            ui.set_min_width(430.);
            ui.set_max_width(520.);
            ui.heading(Self::plan_option_title(language, kind));
            ui.separator();
            match kind {
                PlanOptionKind::FloorPlanCut => {
                    ui.label(language.translate("Currently applied to inclined columns"));
                    let cut = &mut options.floor_plan_cut;
                    Grid::new("floor_plan_cut_fields")
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (key, value) in [
                                ("Cut height above current story", &mut cut.height),
                                ("Lower range elevation offset", &mut cut.lower_offset),
                                ("Upper range elevation offset", &mut cut.upper_offset),
                                ("Absolute lower display limit", &mut cut.absolute_lower),
                            ] {
                                let label = ui.label(language.translate(key));
                                ui.add(
                                    DragValue::new(value)
                                        .speed(0.1)
                                        .fixed_decimals(3)
                                        .suffix(" m"),
                                )
                                .labelled_by(label.id);
                                ui.end_row();
                            }
                            for (key, value) in [
                                ("Lower range story offset", &mut cut.lower_story_offset),
                                ("Upper range story offset", &mut cut.upper_story_offset),
                            ] {
                                let label = ui.label(language.translate(key));
                                ui.add(DragValue::new(value).speed(1.))
                                    .labelled_by(label.id);
                                ui.end_row();
                            }
                        });
                    ui.label(
                        language
                            .translate("Story offsets: 0 current, positive above, negative below"),
                    );
                    if let Err(error) = cut.validate() {
                        ui.colored_label(
                            Color32::from_rgb(190, 65, 55),
                            language.translate(&error),
                        );
                    }
                }
                PlanOptionKind::Scale => {
                    ui.horizontal(|ui| {
                        ui.label("1 :");
                        ui.add(
                            DragValue::new(&mut options.drawing_scale)
                                .range(1..=10_000)
                                .speed(1.0),
                        );
                    });
                    ui.label(
                        RichText::new(
                            language
                                .translate("Plan scale controls pen widths and annotation size."),
                        )
                        .small()
                        .color(MUTED),
                    );
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        for preset in SCALE_PRESETS {
                            if ui
                                .selectable_label(
                                    options.drawing_scale == preset,
                                    format!("1:{preset}"),
                                )
                                .clicked()
                            {
                                options.drawing_scale = preset;
                            }
                        }
                    });
                }
                PlanOptionKind::PenSets => {
                    for pen_set in PenSet::ALL {
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(18., 18.), Sense::hover());
                            ui.painter().rect_filled(
                                rect,
                                3.,
                                Self::plan_color(pen_set.palette().line),
                            );
                            ui.radio_value(
                                &mut options.pen_set,
                                pen_set,
                                language.translate(pen_set.name()),
                            );
                        });
                    }
                }
                PlanOptionKind::PartialStructure => {
                    for display in PartialStructureDisplay::ALL {
                        ui.radio_value(
                            &mut options.partial_structure,
                            display,
                            language.translate(display.name()),
                        );
                    }
                }
                PlanOptionKind::ModelView => {
                    for model_view in ModelViewOptions::ALL {
                        ui.radio_value(
                            &mut options.model_view,
                            model_view,
                            language.translate(model_view.name()),
                        );
                    }
                }
                PlanOptionKind::GraphicOverrides => {
                    for overrides in GraphicOverrides::ALL {
                        ui.radio_value(
                            &mut options.graphic_overrides,
                            overrides,
                            language.translate(overrides.name()),
                        );
                    }
                }
                PlanOptionKind::Renovation => {
                    for filter in RenovationFilter::ALL {
                        ui.radio_value(
                            &mut options.renovation_filter,
                            filter,
                            language.translate(filter.name()),
                        );
                    }
                }
                PlanOptionKind::Dimensions => {
                    for style in DimensionStyle::ALL {
                        ui.radio_value(
                            &mut options.dimension_style,
                            style,
                            language.translate(style.name()),
                        );
                    }
                    ui.separator();
                    ui.label(format!(
                        "{} · 3.200 m → {}",
                        language.translate("Preview"),
                        options.dimension_style.format_length(3.2)
                    ));
                }
                PlanOptionKind::DesignOptions => {}
            }
            ui.add_space(12.);
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_sized(
                        [94., 32.],
                        Button::new(Self::t(self.language, "OK")).fill(ACCENT),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button(Self::t(self.language, "Cancel")).clicked() {
                    cancel = true;
                }
            });
        });
        self.plan_dialog_options = options;
        if apply && kind == PlanOptionKind::FloorPlanCut {
            match self
                .host
                .document
                .editor
                .apply(crate::command::ModelCommand::SetOptions {
                    plan: Some(self.plan_dialog_options.clone()),
                    design: None,
                    guide: None,
                    grid: None,
                }) {
                Ok(_) => {
                    self.host.document.editor.status = "Floor plan cut settings updated".into();
                    self.plan_option_dialog = None;
                }
                Err(error) => self.host.document.editor.status = error,
            }
        } else if apply {
            let before = self.host.document.editor.project.clone();
            self.host.document.editor.project.plan_options = self.plan_dialog_options.clone();
            match self.host.document.editor.project.plan_options.validate() {
                Ok(()) => {
                    if self.host.document.editor.project.plan_options != before.plan_options {
                        self.host.document.editor.commit(before);
                    }
                    self.host.document.editor.status = format!(
                        "{} {}",
                        Self::plan_option_title(self.language, kind),
                        self.language.translate("updated")
                    );
                    self.plan_option_dialog = None;
                }
                Err(error) => {
                    self.host.document.editor.project.plan_options = before.plan_options;
                    self.host.document.editor.status = error;
                }
            }
        }
        if cancel || modal.should_close() {
            self.plan_option_dialog = None;
        }
    }

    pub(super) fn design_options_dialog(&mut self, ctx: &Context) {
        #[derive(Clone, Copy)]
        enum DesignAction {
            SetActive(Option<u32>),
            Delete(u32),
            Create,
            AssignSelected,
            MoveSelectedToMain,
        }
        let mut actions = Vec::new();
        let mut create_name = self.design_option_new_name.clone();
        let mut close = false;
        let language = self.language;
        let modal = Modal::new(Id::new("design_options_manager")).show(ctx, |ui| {
            ui.set_min_width(500.);
            ui.heading(language.translate("Design Options"));
            ui.label(
                RichText::new(language.translate(
                    "Main Model Only shows elements that are not assigned to a design option.",
                ))
                .small()
                .color(MUTED),
            );
            ui.separator();
            let active = self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_design_option;
            if ui
                .radio(active.is_none(), language.translate("Main Model Only"))
                .clicked()
            {
                actions.push(DesignAction::SetActive(None));
            }
            ui.add_space(4.);
            let options: Vec<(u32, String)> = self
                .host
                .document
                .editor
                .project
                .design_options
                .options
                .iter()
                .map(|option| (option.id, option.name.clone()))
                .collect();
            for (id, name) in options {
                let count = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .filter(|element| element.design_option == Some(id))
                    .count();
                ui.horizontal(|ui| {
                    if ui.radio(active == Some(id), "").clicked() {
                        actions.push(DesignAction::SetActive(Some(id)));
                    }
                    ui.label(name);
                    ui.label(
                        RichText::new(format!(
                            "{count} {}",
                            language.translate(if count == 1 { "element" } else { "elements" })
                        ))
                        .small()
                        .color(MUTED),
                    );
                    if ui.small_button(language.translate("Delete")).clicked() {
                        actions.push(DesignAction::Delete(id));
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut create_name)
                        .hint_text(language.translate("New design option name"))
                        .desired_width(250.),
                );
                if ui.button(language.translate("New Design Option")).clicked() {
                    actions.push(DesignAction::Create);
                }
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                let assign_enabled = active.is_some();
                if ui
                    .add_enabled(
                        assign_enabled,
                        Button::new(language.translate("Assign Selected to Active Option")),
                    )
                    .clicked()
                {
                    actions.push(DesignAction::AssignSelected);
                }
                if ui
                    .button(language.translate("Move Selected to Main Model"))
                    .clicked()
                {
                    actions.push(DesignAction::MoveSelectedToMain);
                }
            });
            ui.add_space(12.);
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_sized(
                        [94., 32.],
                        Button::new(Self::t(self.language, "Close")).fill(ACCENT),
                    )
                    .clicked()
                {
                    close = true;
                }
            });
        });
        self.design_option_new_name = create_name;
        for action in actions {
            match action {
                DesignAction::SetActive(option) => self.set_active_design_option(option),
                DesignAction::Delete(id) => {
                    let before = self.host.document.editor.project.clone();
                    self.host.document.editor.project.design_options.remove(id);
                    if self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_design_option
                        == Some(id)
                    {
                        self.host
                            .document
                            .editor
                            .project
                            .plan_options
                            .active_design_option = None;
                    }
                    for element in &mut self.host.document.editor.project.elements {
                        if element.design_option == Some(id) {
                            element.design_option = None;
                        }
                    }
                    if self.host.document.editor.commit_checked(before) {
                        self.host.document.editor.status =
                            language.translate("Design option deleted").into();
                    }
                }
                DesignAction::Create => {
                    let before = self.host.document.editor.project.clone();
                    let next = self
                        .host
                        .document
                        .editor
                        .project
                        .design_options
                        .next_id
                        .max(1);
                    let name = if self.design_option_new_name.trim().is_empty() {
                        format!("{} {next}", language.translate("Design Option"))
                    } else {
                        self.design_option_new_name.trim().to_owned()
                    };
                    let id = self
                        .host
                        .document
                        .editor
                        .project
                        .design_options
                        .create(name.clone());
                    self.host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_design_option = Some(id);
                    self.host.document.editor.commit(before);
                    self.design_option_new_name.clear();
                    self.host.document.editor.status =
                        format!("{} · {name}", language.translate("Design option created"));
                }
                DesignAction::AssignSelected => {
                    let Some(active) = self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_design_option
                    else {
                        self.host.document.editor.status =
                            language.translate("Select a design option first").into();
                        continue;
                    };
                    let selection: Vec<u64> = self.host.document.editor.selection_ids();
                    if selection.is_empty() {
                        self.host.document.editor.status =
                            language.translate("Select elements to assign").into();
                        continue;
                    }
                    let before = self.host.document.editor.project.clone();
                    for element in &mut self.host.document.editor.project.elements {
                        if selection.contains(&element.id) {
                            element.design_option = Some(active);
                        }
                    }
                    if self.host.document.editor.commit_checked(before) {
                        self.host.document.editor.status = language
                            .translate("Selected elements assigned to design option")
                            .into();
                    }
                }
                DesignAction::MoveSelectedToMain => {
                    let selection: Vec<u64> = self.host.document.editor.selection_ids();
                    if selection.is_empty() {
                        self.host.document.editor.status =
                            language.translate("Select elements to move").into();
                        continue;
                    }
                    let before = self.host.document.editor.project.clone();
                    for element in &mut self.host.document.editor.project.elements {
                        if selection.contains(&element.id) {
                            element.design_option = None;
                        }
                    }
                    if self.host.document.editor.commit_checked(before) {
                        self.host.document.editor.status = language
                            .translate("Selected elements moved to Main Model")
                            .into();
                    }
                }
            }
        }
        if close || modal.should_close() {
            self.plan_option_dialog = None;
        }
    }
}
