//! Saved interactive schedule panel. Definitions are project state; every row
//! is a recomputed live query, and element renames go through the shared
//! model command path (one undo, invalid input never touches the model).
use super::*;
use crate::command::ModelCommand;

#[derive(Default)]
pub(super) struct ScheduleUi {
    pub(super) open: bool,
    pub(super) selected: Option<String>,
    /// Rename draft: element id plus the pending name text. Tests may seed the
    /// draft the same way the focused TextEdit would hold it after typing.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) rename: Option<(u64, String)>,
    computed: Option<(u64, Vec<crate::schedule::ScheduleTable>)>,
}
impl ScheduleUi {
    fn clear(&mut self) {
        self.computed = None;
    }
}
impl AtelierApp {
    pub(super) fn schedule_window(&mut self, ctx: &Context) {
        if !self.schedule_ui.open {
            return;
        }
        let lang = self.language;
        // Escape cancels the rename draft first, not the panel.
        if self.schedule_ui.rename.is_some()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.schedule_ui.rename = None;
        }
        let revision = self.host.document.editor.revision;
        // Live tables: recompute when the model changed; rows are never cached
        // between revisions because they are derived queries, not copies.
        if self
            .schedule_ui
            .computed
            .as_ref()
            .is_none_or(|(seen, _)| *seen != revision)
        {
            let tables = self.schedule_tables();
            let names: Vec<String> = tables.iter().map(|t| t.name.clone()).collect();
            let selected = self.schedule_ui.selected.clone();
            self.schedule_ui.selected = match selected {
                Some(name) if names.contains(&name) => Some(name),
                _ => names.first().cloned(),
            };
            self.schedule_ui.computed = Some((revision, tables));
        }
        let mut new_schedule = false;
        let mut open = self.schedule_ui.open;
        Window::new(lang.translate("Model schedules"))
            .id(Id::new("schedule_window"))
            .open(&mut open)
            .default_pos(pos2(80., 120.))
            .default_width(560.)
            .default_height(420.)
            .show(ctx, |ui| {
                let new_button = ui.button(lang.translate("New schedule"));
                ui.ctx().data_mut(|d| {
                    d.insert_temp(Id::new("schedule_new"), new_button.rect);
                });
                if new_button.clicked() {
                    new_schedule = true;
                }
                if self.host.document.editor.project.schedules.is_empty() {
                    ui.label(lang.translate("No schedules yet"));
                }
                let names: Vec<String> = self
                    .host
                    .document
                    .editor
                    .project
                    .schedules
                    .iter()
                    .map(|d| d.name.clone())
                    .collect();
                ui.horizontal_wrapped(|ui| {
                    for name in &names {
                        let selected = self.schedule_ui.selected.as_deref() == Some(name);
                        if ui.selectable_label(selected, name).clicked() {
                            self.schedule_ui.selected = Some(name.clone());
                            self.schedule_ui.rename = None;
                        }
                    }
                    if let Some(selected) = self.schedule_ui.selected.clone() {
                        let place_button = ui.button(lang.translate("Add to A3 layout…"));
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(Id::new("schedule_to_layout"), place_button.rect);
                        });
                        if place_button.clicked() {
                            self.open_schedule_layout_draft(selected.clone());
                        }
                        if ui.button(lang.translate("Delete")).clicked() {
                            let mut schedules = self.host.document.editor.project.schedules.clone();
                            schedules.retain(|d| d.name != selected);
                            let command = ModelCommand::SetSchedules { schedules };
                            match self.host.document.editor.apply(command) {
                                Ok(_) => {
                                    self.schedule_ui.selected = self
                                        .host
                                        .document
                                        .editor
                                        .project
                                        .schedules
                                        .first()
                                        .map(|d| d.name.clone());
                                    self.schedule_ui.rename = None;
                                    self.schedule_ui.clear();
                                }
                                Err(e) => self.host.document.editor.status = e,
                            }
                        }
                    }
                });
                let Some(selected) = self.schedule_ui.selected.clone() else {
                    return;
                };
                let Some((_, tables)) = &self.schedule_ui.computed else {
                    return;
                };
                let Some(table) = tables.iter().find(|t| t.name == selected) else {
                    return;
                };
                let story_names: std::collections::BTreeMap<u32, String> = self
                    .host
                    .document
                    .editor
                    .project
                    .stories
                    .iter()
                    .map(|s| (s.id, s.name.clone()))
                    .collect();
                ScrollArea::vertical()
                    .id_salt("schedule_rows")
                    .show(ui, |ui| {
                        egui::Grid::new("schedule_grid")
                            .striped(true)
                            .min_col_width(56.)
                            .show(ui, |ui| {
                                for header in
                                    ["Kind", "Story", "Name", "Length", "Schedule area", "Volume"]
                                {
                                    ui.strong(lang.translate(header));
                                }
                                ui.end_row();
                                for row in &table.rows {
                                    ui.label(lang.translate(row.kind));
                                    ui.label(
                                        story_names
                                            .get(&row.story)
                                            .cloned()
                                            .unwrap_or_else(|| row.story.to_string()),
                                    );
                                    let name_button = ui.add(
                                        egui::Button::new(egui::RichText::new(&row.name).weak())
                                            .fill(Color32::TRANSPARENT),
                                    );
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(
                                            Id::new(("schedule_row", row.id)),
                                            name_button.rect,
                                        );
                                    });
                                    if name_button.clicked() {
                                        self.schedule_ui.rename = Some((row.id, row.name.clone()));
                                        ui.ctx().memory_mut(|m| {
                                            m.request_focus(Id::new((
                                                "schedule_bottom_rename",
                                                row.id,
                                            )));
                                        });
                                    }
                                    for value in [row.length_m, row.area_m2, row.volume_m3] {
                                        ui.label(match value {
                                            Some(v) => format!("{v:.2}"),
                                            None => "—".into(),
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                    });
                ui.separator();
                let t = &table.totals;
                ui.horizontal_wrapped(|ui| {
                    ui.strong(lang.translate("Total"));
                    ui.label(format!("{}: {}", lang.translate("Count"), t.count));
                    if let Some(v) = t.length_m {
                        ui.label(format!("{}: {v:.2} m", lang.translate("Length")));
                    }
                    if let Some(v) = t.area_m2 {
                        ui.label(format!("{}: {v:.2} m²", lang.translate("Schedule area")));
                    }
                    if let Some(v) = t.volume_m3 {
                        ui.label(format!("{}: {v:.2} m³", lang.translate("Volume")));
                    }
                });
                if let Some((id_at, draft)) = self.schedule_ui.rename.clone() {
                    let mut draft = draft;
                    let mut commit: Option<String> = None;
                    let mut cancel = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label(lang.translate("Element name"));
                        let response = ui.add_sized(
                            [200., 20.],
                            TextEdit::singleline(&mut draft)
                                .id(Id::new(("schedule_bottom_rename", id_at))),
                        );
                        let apply_button = ui.button(lang.translate("Apply"));
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(Id::new("schedule_apply"), apply_button.rect);
                        });
                        if apply_button.clicked()
                            || (response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                        {
                            commit = Some(draft.trim().to_owned());
                        }
                        if ui.button(lang.translate("Cancel")).clicked() {
                            cancel = true;
                        }
                    });
                    if cancel {
                        self.schedule_ui.rename = None;
                    } else if let Some(name) = commit {
                        let mut element = self
                            .host
                            .document
                            .editor
                            .project
                            .elements
                            .iter()
                            .find(|e| e.id == id_at)
                            .cloned();
                        let invalid =
                            name.is_empty() || element.as_ref().is_some_and(|e| e.name == name);
                        if invalid {
                            self.host.document.editor.status =
                                "Element name must be non-empty and changed".into();
                            self.schedule_ui.rename = Some((id_at, draft));
                        } else if let Some(element) = element.as_mut() {
                            element.name = name;
                            match self
                                .host
                                .document
                                .editor
                                .apply(ModelCommand::UpdateElement {
                                    element: element.clone(),
                                }) {
                                Ok(_) => self.schedule_ui.rename = None,
                                Err(e) => {
                                    self.host.document.editor.status = e;
                                    self.schedule_ui.rename = Some((id_at, draft));
                                }
                            }
                        } else {
                            self.schedule_ui.rename = None;
                        }
                    } else {
                        self.schedule_ui.rename = Some((id_at, draft));
                    }
                } else {
                    ui.label(lang.translate("Select a row to edit its name"));
                }
            });
        self.schedule_ui.open = open;
        if new_schedule {
            let base = "Schedule";
            let mut name = base.to_owned();
            let mut n = 1;
            while self
                .host
                .document
                .editor
                .project
                .schedules
                .iter()
                .any(|d| d.name == name)
            {
                n += 1;
                name = format!("{base} {n}");
            }
            let mut schedules = self.host.document.editor.project.schedules.clone();
            schedules.push(crate::schedule::ScheduleDefinition {
                name,
                kinds: vec![],
                stories: vec![],
            });
            let command = ModelCommand::SetSchedules { schedules };
            match self.host.document.editor.apply(command) {
                Ok(_) => {
                    self.schedule_ui.selected = self
                        .host
                        .document
                        .editor
                        .project
                        .schedules
                        .last()
                        .map(|d| d.name.clone());
                    self.schedule_ui.clear();
                }
                Err(e) => self.host.document.editor.status = e,
            }
        }
    }
    fn schedule_tables(&mut self) -> Vec<crate::schedule::ScheduleTable> {
        let editor = &self.host.document.editor;
        let project = &editor.project;
        let definitions = project.schedules.clone();
        let Ok(mut batch) = editor.geometry_batch(
            &project.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
            None,
        ) else {
            return definitions
                .iter()
                .map(|d| crate::schedule::table(project, d, |_| Default::default()))
                .collect();
        };
        definitions
            .iter()
            .map(|d| {
                crate::schedule::table(project, d, |e| {
                    batch
                        .source(e.id)
                        .map(|h| crate::schedule::quantities_from_source(h.source.as_ref()))
                        .unwrap_or_default()
                })
            })
            .collect()
    }
}
