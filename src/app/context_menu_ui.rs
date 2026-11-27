use super::*;

// A transient menu adapter: every edit uses the existing capability check and
// command dispatcher. Opening/dismissing it never commits document changes.
const OPEN_CONTEXT_MENU: &str = "canvas_context_menu_was_open";
impl AtelierApp {
    pub(super) fn canvas_context_menu_escape(ctx: &Context) -> bool {
        let id = Id::new(OPEN_CONTEXT_MENU);
        if ctx.data(|d| d.get_temp::<bool>(id).unwrap_or(false))
            && ctx.input(|i| i.key_pressed(Key::Escape))
        {
            egui::Popup::close_all(ctx);
            ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Escape);
            });
            ctx.data_mut(|d| d.insert_temp(id, false));
            return true;
        }
        false
    }

    pub(super) fn canvas_context_menu(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        paths: &[crate::screen_selection::SelectionPath],
        model: bool,
    ) {
        if response.secondary_clicked() && self.canvas_keyboard_blocked(ui) {
            return;
        }
        if self.navigation.mode != viewport_navigation::Mode::Edit
            || self.canvas_editing_owns_input()
            || self.host.measurement.active()
            || self.cad_canvas_edit_active()
            || self.host.document.editor.tool != Tool::Select
        {
            return;
        }
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
        {
            let hit = if model {
                let selected = self.host.document.editor.selection_ids();
                self.host
                    .document
                    .editor
                    .model_pick_candidates(
                        &self.camera,
                        [
                            f64::from(
                                (pos.x - response.rect.left()) / response.rect.width() * 2. - 1.,
                            ),
                            f64::from(
                                1. - (pos.y - response.rect.top()) / response.rect.height() * 2.,
                            ),
                        ],
                        response.rect.aspect_ratio().into(),
                        self.model_view_filter(&selected),
                        true,
                        12. / f64::from(response.rect.width().min(response.rect.height()).max(1.)),
                    )
                    .ok()
                    .and_then(|hits| hits.first().copied())
            } else {
                crate::screen_selection::pick_paths(
                    paths,
                    Point::new(pos.x.into(), pos.y.into()),
                    6.,
                    true,
                )
                .first()
                .copied()
            };
            let external = if model {
                None
            } else {
                self.foremost_external_hit(self.world(response.rect, pos))
                    .filter(|(id, _)| self.external_hit_above_model(*id, hit))
            };
            if let Some((id, cad)) = external {
                self.select_external_for_context(id, cad);
            } else if let Some(id) = hit {
                self.cancel_cad_canvas_selection();
                self.drawings_ui.canvas_selected = false;
                if !self.host.document.editor.selection_ids().contains(&id) {
                    self.host.document.editor.set_selection(vec![id]);
                }
            }
        }
        let opened = response
            .context_menu(|ui| {
                self.edit_menu_items(
                    ui,
                    &["Tool Settings", "Undo", "Redo", "Repeat Last Command"],
                );
                ui.separator();
                self.edit_menu_items(
                    ui,
                    &[
                        "Cut",
                        "Copy",
                        "Paste",
                        "Delete",
                        "Select All",
                        "Find & Select…",
                        "Search & Replace Text…",
                    ],
                );
                ui.separator();
                for &(group, items) in super::edit_menu::EDIT_GROUPS {
                    if group.is_empty() || (model && group == "Display Order") {
                        continue;
                    }
                    ui.menu_button(self.language.translate(group), |ui| {
                        self.edit_menu_items(ui, items);
                    });
                }
                ui.separator();
                let selected = !self.host.document.editor.selection_ids().is_empty()
                    || self.host.document.editor.marquee.is_some();
                if ui
                    .add_enabled(
                        selected,
                        Button::new(
                            self.language
                                .translate("Show selection / Marquee in 3D  F5"),
                        ),
                    )
                    .clicked()
                {
                    self.show_marquee_3d = true;
                    if self.host.document.editor.marquee.is_some() {
                        self.marquee_outside = false;
                        self.fit_marquee();
                    } else {
                        self.fit_selection();
                    }
                    ui.close();
                }
                if ui
                    .button(self.language.translate("Fit in Window · F"))
                    .clicked()
                {
                    self.navigation_fit();
                    ui.close();
                }
            })
            .is_some();
        // egui can dismiss a popup before the next application shortcut pass.
        // Remember its last rendered state so Escape cannot leak to selection.
        if opened || !egui::Popup::is_any_open(ui.ctx()) {
            ui.ctx()
                .data_mut(|d| d.insert_temp(Id::new(OPEN_CONTEXT_MENU), opened));
        }
    }
}
