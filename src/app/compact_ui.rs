//! Viewport-only presentation. Never changes saved panel placement or project state.
use super::*;
use crate::workbench::WorkbenchCommand;

impl AtelierApp {
    pub(super) fn compact_viewport(ctx: &Context) -> bool {
        let size = ctx.content_rect().size();
        size.x < 760. || size.y < 480.
    }

    // Both axes scroll: some existing parameter rows intentionally keep a
    // label/input group together. They must remain reachable in a 320pt window.
    fn compact_contents(ui: &mut Ui, id: &str, contents: impl FnOnce(&mut Ui)) {
        let size = ui.ctx().content_rect().size();
        let width = (size.x - 32.).clamp(120., 380.);
        ui.set_width(width);
        ScrollArea::both()
            .id_salt(id)
            .max_height((size.y - 100.).max(64.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(width);
                contents(ui);
            });
    }

    pub(super) fn compact_header(&mut self, ui: &mut Ui) {
        let language = self.language;
        egui::Panel::top("compact_header")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(4, 3)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    ui.menu_button(language.translate("Toolbox"), |ui| {
                        let before = (self.host.document.editor.tool, self.preview_tool.clone());
                        Self::compact_contents(ui, "compact_tools", |ui| self.toolbox_contents(ui));
                        if before != (self.host.document.editor.tool, self.preview_tool.clone()) {
                            ui.close();
                        }
                    });
                    let parameters = ui.button(language.translate("INFO BOX"));
                    Popup::menu(&parameters)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .show(|ui| {
                            Self::compact_contents(ui, "compact_parameters", |ui| {
                                if self.host.document.editor.drawing_input_started() {
                                    self.tracker(ui);
                                    ui.separator();
                                }
                                self.info_box_contents(ui)
                            });
                        });
                    for (icon, redo) in [("Undo", false), ("Redo", true)] {
                        if Self::vector_icon_button(ui, icon, language.translate(icon), false) {
                            self.dispatch_history(redo);
                        }
                    }
                    ui.menu_button("⋯", |ui| {
                        Self::compact_contents(ui, "compact_more", |ui| {
                            ui.menu_button(language.translate("Changes"), |ui| {
                                self.ai_context_contents(ui, false);
                            });
                            if self.host.document.editor.dirty() {
                                ui.small(language.translate("Unsaved changes"));
                            }
                            if ui.button(language.translate("Save")).clicked() {
                                self.request_project_save();
                                ui.close();
                            }
                            if ui.button(language.translate("Find command…")).clicked() {
                                self.workbench.search_open = true;
                                ui.close();
                            }
                            let idle = self.collaboration_switch_available();
                            for (enabled, label) in
                                [(true, "AI collaboration"), (false, "Manual editing")]
                            {
                                if ui
                                    .add_enabled(
                                        idle,
                                        Button::new(language.translate(label))
                                            .selected(self.ai_workspace.enabled == enabled),
                                    )
                                    .clicked()
                                {
                                    self.set_ai_workspace(enabled);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            for command in [
                                WorkbenchCommand::Conditions,
                                WorkbenchCommand::Checks,
                                WorkbenchCommand::Explore,
                                WorkbenchCommand::Drawings,
                                WorkbenchCommand::Reports,
                                WorkbenchCommand::Environment,
                            ] {
                                if ui.button(language.translate(command.label())).clicked() {
                                    self.dispatch_workbench(command);
                                    ui.close();
                                }
                            }
                            if ui.button(language.translate("AI Operations…")).clicked() {
                                self.automation_window = true;
                                ui.close();
                            }
                            if ui.button(language.translate("MCP Settings…")).clicked() {
                                self.mcp_settings.open = true;
                                ui.close();
                            }
                            ui.menu_button(language.translate("Language"), |ui| {
                                for value in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
                                    let label = match value {
                                        UiLanguage::English => "English",
                                        UiLanguage::SimplifiedChinese => "简体中文",
                                    };
                                    if ui.selectable_label(self.language == value, label).clicked()
                                    {
                                        self.language = value;
                                        self.language.save_preference();
                                        ui.close();
                                    }
                                }
                            });
                        });
                    });
                    ui.separator();
                    self.ai_access_chip(ui);
                });
            });
    }

    pub(super) fn compact_view_bar(&mut self, ui: &mut Ui) {
        let language = self.language;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            let view = ui.button(language.translate("View"));
            Popup::menu(&view)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    Self::compact_contents(ui, "compact_view", |ui| {
                        self.ai_view_bar(ui);
                        if matches!(self.view, View::Model | View::Split) {
                            self.model_surfaces_ui(ui);
                        }
                        ui.menu_button(language.translate("Guides"), |ui| self.guides_menu(ui));
                        ui.menu_button(language.translate("Grids"), |ui| self.grids_menu(ui));
                        self.trace_toolbar_menu(ui);
                    });
                });
            if ui.button(language.translate("Fit")).clicked() {
                self.navigation_fit();
            }
            let details = ui.button(language.translate("Object details"));
            Popup::menu(&details)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    Self::compact_contents(ui, "compact_inspector", |ui| {
                        self.inspector_contents(ui, 0.)
                    });
                });
        });
    }
}
