//! Personal keys use the existing command dispatcher and configuration draft.
use super::*;
use crate::workbench::{
    CommandRegistry, WorkbenchCommand,
    environment::Profile,
    shortcuts::{self, Binding, Chord},
};

impl AtelierApp {
    pub(super) fn localized_shortcut_error(&self, message: &str) -> String {
        if let Some((prefix, detail)) = message.split_once(": ") {
            if matches!(prefix, "Shortcut is reserved" | "Shortcut conflicts with") {
                let (key, owner) = detail.split_once(" · ").unwrap_or((detail, ""));
                let owner = owner
                    .split(" ↔ ")
                    .map(|id| {
                        self.language.translate(
                            CommandRegistry::resolve(id)
                                .map(|c| c.label())
                                .unwrap_or(id),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ↔ ");
                return format!(
                    "{}: {} · {}",
                    self.language.translate(prefix),
                    key,
                    self.language.translate(&owner)
                );
            }
        }
        self.language.translate(message).into()
    }

    pub(super) fn shortcut_overrides(&self) -> &[Binding] {
        self.host
            .environment
            .as_ref()
            .and_then(|s| {
                s.configuration
                    .profiles
                    .iter()
                    .find(|p| p.id == self.workbench.active_profile)
            })
            .and_then(|p| p.shortcuts.as_deref())
            .unwrap_or(&[])
    }
    pub(super) fn shortcut_overridden(&self, id: &str) -> bool {
        shortcuts::overridden(self.shortcut_overrides(), id)
    }
    pub(super) fn personal_command_label(&self, id: &str, label: &str, default: &str) -> String {
        if !self.shortcut_overridden(id) {
            return default.into();
        }
        let hint = shortcuts::hint(self.shortcut_overrides(), id);
        let label = self.language.translate(label);
        if hint.is_empty() {
            label.into()
        } else {
            format!("{label}  {hint}")
        }
    }
    pub(super) fn personal_shortcuts(&mut self, ctx: &Context) -> bool {
        let bindings = self.shortcut_overrides().to_vec();
        if bindings.is_empty() {
            return false;
        }
        let mut matched = false;
        let mut command = None;
        ctx.input_mut(|input| {
            let mut modifiers = input.modifiers;
            input.events.retain(|event| {
                if let Event::ModifiersChanged(m) = event {
                    modifiers = *m;
                }
                // winit emits semantic clipboard events for some modified C/X/V
                // chords. Match the original modifiers, just like legacy editing.
                let stroke = match event {
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat,
                        ..
                    } => Some((*key, *modifiers, *repeat)),
                    Event::Copy => Some((Key::C, modifiers, false)),
                    Event::Cut => Some((Key::X, modifiers, false)),
                    Event::Paste(_) => Some((Key::V, modifiers, false)),
                    _ => None,
                };
                if let Some((key, modifiers, repeat)) = stroke {
                    if let Some(binding) = bindings
                        .iter()
                        .filter(|binding| {
                            !CommandRegistry::resolve(&binding.command_id)
                                .is_some_and(WorkbenchCommand::is_coordinate_input)
                        })
                        .find(|b| {
                            b.keys.iter().any(|k| {
                                crate::workbench_shortcuts::chord_matches(k, key, modifiers)
                            })
                        })
                    {
                        matched = true;
                        if !repeat && command.is_none() {
                            command = Some(binding.command_id.clone());
                        }
                        return false;
                    }
                }
                true
            });
        });
        if let Some(id) = command {
            if self.workbench_pointer_active()
                || self.drag.is_some()
                || self.pending_design_parameters()
            {
                self.host.document.editor.status =
                    "Finish or cancel the current edit before using a personal shortcut".into();
            } else if let Some(command) = CommandRegistry::resolve(&id) {
                self.dispatch_workbench(command);
            } else {
                self.host.document.editor.status =
                    "Command provider is unavailable; saved ID retained".into();
            }
        }
        matched
    }
    fn record_personal_shortcut(&mut self, ctx: &Context, profile: &mut Profile) {
        if !ctx.input(|input| input.focused) {
            self.workbench.shortcut_recording = None;
            return;
        }
        let Some((id, append)) = self.workbench.shortcut_recording.clone() else {
            return;
        };
        let mut capture = None;
        ctx.input_mut(|input| {
            let mut mods = input.modifiers;
            input.events.retain(|event| {
                if let Event::ModifiersChanged(m) = event {
                    mods = *m;
                }
                let key = match event {
                    Event::Key {
                        key,
                        modifiers,
                        pressed: true,
                        repeat: false,
                        ..
                    } => Some((*key, *modifiers)),
                    Event::Copy => Some((Key::C, mods)),
                    Event::Cut => Some((Key::X, mods)),
                    Event::Paste(_) => Some((Key::V, mods)),
                    _ => None,
                };
                if let Some((key, mods)) = key {
                    if capture.is_none() {
                        capture = Some(crate::workbench_shortcuts::chord_from_event(key, mods));
                    }
                    return false;
                }
                !matches!(event, Event::Text(_))
            });
        });
        if let Some(chord) = capture {
            self.workbench.shortcut_recording = None;
            let result = if let Some(chord) = chord {
                let mut keys = if append {
                    shortcuts::keys(&profile.shortcuts, &id)
                } else {
                    vec![]
                };
                keys.push(chord.clone());
                if self.workbench.shortcut_page {
                    self.workbench.shortcut_candidate = Some((chord, append));
                    let mut draft = profile.shortcuts.clone();
                    shortcuts::assign(&mut draft, &id, Some(keys))
                } else {
                    shortcuts::assign(&mut profile.shortcuts, &id, Some(keys))
                }
            } else {
                Err("Use a letter, digit or F1–F12; navigation and text keys are reserved".into())
            };
            self.workbench.configuration_error = result.err().unwrap_or_default();
        }
    }
    pub(super) fn personal_shortcuts_ui(&mut self, ui: &mut Ui, profile: &mut Profile) {
        self.record_personal_shortcut(ui.ctx(), profile);
        let language = self.language;
        let expand = std::mem::take(&mut self.workbench.shortcuts_expand);
        egui::CollapsingHeader::new(language.translate("Keyboard shortcuts"))
            .id_salt("personal_shortcuts").open(expand.then_some(true)).show(ui,|ui| {
                if ui.button(language.translate("Open keyboard shortcuts…")).clicked() {
                    self.workbench.shortcut_page = true;
                    self.workbench.shortcut_candidate = None;
                    self.workbench.shortcut_selected = "edit.resize".into();
                }
                ui.label(language.translate("Click Record, then press a key combination. Escape cancels recording. Changes apply when the mode is saved."));
                if let Some((id,_))=&self.workbench.shortcut_recording {
                    ui.label(format!("{}: {}",language.translate("Press shortcut"),CommandRegistry::resolve(id).map(|c|language.translate(c.label())).unwrap_or(id)));
                    if ui.button(language.translate("Cancel recording")).clicked() {self.workbench.shortcut_recording=None;}
                }
                ui.horizontal(|ui| {
                    let label=ui.label(language.translate("Filter shortcut commands"));
                    ui.add(TextEdit::singleline(&mut self.workbench.shortcut_filter).id_salt("shortcut_filter").hint_text(language.translate("Command name or ID"))).labelled_by(label.id);
                });
                egui::ScrollArea::vertical().id_salt("shortcut_bindings").max_height(300.).show(ui,|ui| {
                    let ids=WorkbenchCommand::ALL.iter().map(|c|c.id().to_string()).chain(profile.shortcuts.iter().filter(|b|CommandRegistry::resolve(&b.command_id).is_none()).map(|b|b.command_id.clone())).collect::<Vec<_>>();
                    for id in ids {
                        let filter=self.workbench.shortcut_filter.trim().to_lowercase();
                        if !filter.is_empty() && !id.to_lowercase().contains(&filter) && !CommandRegistry::resolve(&id).is_some_and(|c|language.translate(c.label()).to_lowercase().contains(&filter)) {continue;}
 ui.push_id(&id,|ui| {
                        let command=CommandRegistry::resolve(&id);
                        let label=command.map(|c|language.translate(c.label())).unwrap_or(&id);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(label).on_hover_text(&id);
                            let hint=shortcuts::hint(&profile.shortcuts,&id);
                            ui.monospace(if hint.is_empty() {language.translate("Unassigned")} else {&hint});
                            if command.is_none() {ui.label(language.translate("Command provider is unavailable; saved ID retained"));}
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (key,append) in [("Record shortcut",false),("Add shortcut",true)] {
                                let response=ui.button(format!("{} · {}",language.translate(key),label));
                                if response.clicked() { response.request_focus(); self.workbench.shortcut_recording=Some((id.clone(),append)); self.workbench.configuration_error.clear(); }
                            }
                            for (key,keys) in [("Unbind shortcut",Some(vec![])),("Default shortcut",None)] {
                                if ui.button(language.translate(key)).clicked() {
                                    self.workbench.shortcut_recording=None;
                                    self.workbench.configuration_error=shortcuts::assign(&mut profile.shortcuts,&id,keys).err().unwrap_or_default();
                                }
                            }
                        });
                        ui.separator();
                    }); }
                });
            });
    }

    pub(super) fn open_keyboard_shortcuts(&mut self) {
        if !self.workbench.configuration_open || self.workbench.configuration_draft.is_none() {
            self.dispatch_workbench(WorkbenchCommand::Environment);
            if !self.workbench.configuration_open || self.workbench.configuration_draft.is_none() {
                return;
            }
        }
        self.workbench.shortcut_page = true;
        self.workbench.shortcut_recording = None;
        self.workbench.shortcut_candidate = None;
        self.workbench.shortcut_key_selected = None;
        if self.workbench.shortcut_selected.is_empty() {
            self.workbench.shortcut_selected = "edit.resize".into();
        }
    }

    pub(super) fn keyboard_shortcuts_window(&mut self, ctx: &Context) {
        let Some((mut configuration, mut profile)) = self.workbench.configuration_draft.take()
        else {
            return;
        };
        self.record_personal_shortcut(ctx, &mut profile);
        let lang = self.language;
        let mut open = true;
        let mut save = false;
        let mut cancel = false;
        let groups = [
            "All configurable commands",
            "Editing",
            "Tools",
            "Views",
            "Project commands",
            "Workspace",
            "Coordinate input",
        ];
        egui::Window::new(lang.translate("Keyboard Shortcuts…"))
            .id(Id::new("keyboard_shortcuts_page"))
            .open(&mut open)
            .default_width(820.)
            .default_height(620.)
            .resizable(true)
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(lang.translate("Work mode"));
                    egui::ComboBox::from_id_salt("shortcut_profile")
                        .selected_text(if profile.builtin_name {
                            lang.translate(&profile.name)
                        } else {
                            &profile.name
                        })
                        .show_ui(ui, |ui| {
                            for other in configuration.profiles() {
                                let label = if other.builtin_name {
                                    lang.translate(&other.name)
                                } else {
                                    &other.name
                                };
                                if ui.selectable_label(profile.id == other.id, label).clicked() {
                                    configuration.apply_profile_draft(&profile);
                                    profile = other;
                                    self.workbench.shortcut_candidate = None;
                                    self.workbench.shortcut_recording = None;
                                    self.workbench.shortcut_key_selected = None;
                                    self.workbench.configuration_error.clear();
                                    ui.close();
                                }
                            }
                        });
                    ui.label(format!(
                        "{}: {}",
                        lang.translate("Configurable commands"),
                        WorkbenchCommand::ALL.len()
                    ));
                });
                ui.label(lang.translate(
                    "Only listed commands can be reassigned. Other menu and system shortcuts remain unchanged.",
                ));
                ui.separator();
                ui.columns(2, |columns| {
                    let ui = &mut columns[0];
                    egui::ComboBox::from_id_salt("shortcut_command_group")
                        .selected_text(lang.translate(groups[self.workbench.shortcut_category.min(groups.len() - 1)]))
                        .show_ui(ui, |ui| {
                            for (i, group) in groups.iter().enumerate() {
                                ui.selectable_value(&mut self.workbench.shortcut_category, i, lang.translate(group));
                            }
                        });
                    let response = ui.add(
                        TextEdit::singleline(&mut self.workbench.shortcut_filter)
                            .id_salt("shortcut_page_filter")
                            .hint_text(lang.translate("Command name or ID")),
                    );
                    #[cfg(test)]
                    { self.workbench.shortcut_filter_rect = Some(response.rect); }
                    response.on_hover_text(lang.translate("Filter shortcut commands"));
                    let filter = self.workbench.shortcut_filter.trim().to_lowercase();
                    let ids = WorkbenchCommand::ALL.iter().map(|c| c.id().to_owned())
                        .chain(profile.shortcuts.iter().filter(|b| CommandRegistry::resolve(&b.command_id).is_none()).map(|b| b.command_id.clone()))
                        .filter(|id| {
                            let category = match id.split('.').next().unwrap_or("") {
                                "edit" | "model" => 1,
                                "tool" => 2,
                                "view" => 3,
                                "project" | "analysis" | "query" | "file" => 4,
                                "workspace" => 5,
                                "input" => 6,
                                _ => 0,
                            };
                            (self.workbench.shortcut_category == 0 || category == self.workbench.shortcut_category)
                                && (filter.is_empty() || id.to_lowercase().contains(&filter)
                                    || CommandRegistry::resolve(id).is_some_and(|c| lang.translate(c.label()).to_lowercase().contains(&filter)))
                        }).collect::<Vec<_>>();
                    if !ids.contains(&self.workbench.shortcut_selected) {
                        self.workbench.shortcut_selected = ids.first().cloned().unwrap_or_default();
                        self.workbench.shortcut_candidate = None;
                        self.workbench.shortcut_recording = None;
                        self.workbench.shortcut_key_selected = None;
                    }
                    egui::ScrollArea::vertical().id_salt("shortcut_page_commands")
                        .max_height(350.).show(ui, |ui| {
                            for id in &ids {
                                let label = CommandRegistry::resolve(id).map(|c| lang.translate(c.label())).unwrap_or(id);
                                let hint = shortcuts::hint(&profile.shortcuts, id);
                                let response = ui.selectable_label(self.workbench.shortcut_selected == *id, label)
                                    .on_hover_text(format!("{id}\n{hint}"));
                                #[cfg(test)]
                                self.workbench.panel_rects.insert(format!("shortcut.command.{id}"), response.rect);
                                if response.clicked() {
                                    self.workbench.shortcut_selected = id.clone();
                                    self.workbench.shortcut_candidate = None;
                                    self.workbench.shortcut_recording = None;
                                    self.workbench.shortcut_key_selected = None;
                                    self.workbench.configuration_error.clear();
                                }
                            }
                            if ids.is_empty() { ui.label(lang.translate("No matching commands")); }
                        });
                    let ui = &mut columns[1];
                    let id = self.workbench.shortcut_selected.clone();
                    if id.is_empty() { return; }
                    let command = CommandRegistry::resolve(&id);
                    let label = command.map(|c| lang.translate(c.label())).unwrap_or(&id);
                    ui.heading(label);
                    ui.label(&id);
                    ui.label(lang.translate(if command.is_some_and(WorkbenchCommand::is_coordinate_input) {
                        "Context: active coordinate input"
                    } else { "Context: canvas commands" }));
                    if command.is_none() { ui.label(lang.translate("Command provider is unavailable; saved ID retained")); }
                    ui.separator();
                    ui.label(lang.translate("Assigned shortcuts"));
                    let keys = shortcuts::keys(&profile.shortcuts, &id);
                    for (index, chord) in keys.iter().enumerate() {
                        if ui.selectable_label(self.workbench.shortcut_key_selected == Some(index), chord.hint()).clicked() {
                            self.workbench.shortcut_key_selected = Some(index);
                        }
                    }
                    if keys.is_empty() { ui.label(lang.translate("Unassigned")); }
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(self.workbench.shortcut_key_selected.is_some_and(|i| i < keys.len()), Button::new(lang.translate("Detach selected"))).clicked() {
                            let mut next = keys.clone();
                            next.remove(self.workbench.shortcut_key_selected.unwrap());
                            self.workbench.configuration_error = shortcuts::assign(&mut profile.shortcuts, &id, Some(next)).err().unwrap_or_default();
                            self.workbench.shortcut_key_selected = None;
                        }
                        if ui.button(lang.translate("Default shortcut")).clicked() {
                            self.workbench.configuration_error = shortcuts::assign(&mut profile.shortcuts, &id, None).err().unwrap_or_default();
                            self.workbench.shortcut_key_selected = None;
                            self.workbench.shortcut_candidate = None;
                        }
                    });
                    ui.separator();
                    ui.label(lang.translate("New shortcut"));
                    ui.label(lang.translate("Supported keys: A–Z, 0–9 and F1–F12 with modifiers."));
                    if let Some((chord, _)) = &self.workbench.shortcut_candidate {
                        ui.monospace(chord.hint());
                    }
                    if self.workbench.shortcut_recording.is_some() {
                        ui.label(lang.translate("Press shortcut"));
                        if ui.button(lang.translate("Cancel recording")).clicked() { self.workbench.shortcut_recording = None; }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for (key, append) in [("Record shortcut", false), ("Add shortcut", true)] {
                                let response = ui.button(format!("{} · {}", lang.translate(key), label));
                                if response.clicked() {
                                    response.request_focus();
                                    self.workbench.shortcut_recording = Some((id.clone(), append));
                                    self.workbench.shortcut_candidate = None;
                                    self.workbench.configuration_error.clear();
                                }
                            }
                        });
                    }
                    if let Some((chord, append)) = self.workbench.shortcut_candidate.clone() {
                        let mut next = if append { keys } else { vec![] };
                        next.push(chord);
                        let mut draft = profile.shortcuts.clone();
                        let valid = shortcuts::assign(&mut draft, &id, Some(next));
                        ui.label(lang.translate("Currently assigned to"));
                        match &valid {
                            Ok(()) => { ui.label(lang.translate("Available")); }
                            Err(error) => { ui.colored_label(Color32::from_rgb(224,125,105), self.localized_shortcut_error(error)); }
                        }
                        if ui.add_enabled(valid.is_ok(), Button::new(lang.translate("Assign"))).clicked() {
                            profile.shortcuts = draft;
                            self.workbench.shortcut_candidate = None;
                            self.workbench.configuration_error.clear();
                        }
                    }
                });
                ui.separator();
                if !self.workbench.configuration_error.is_empty() {
                    ui.colored_label(Color32::from_rgb(224,125,105), self.localized_shortcut_error(&self.workbench.configuration_error));
                }
                ui.label(lang.translate("Personal settings are separate from the model and model Undo."));
                ui.horizontal(|ui| {
                    if ui.button(lang.translate("OK")).clicked() { save = true; }
                    if ui.button(lang.translate("Cancel")).clicked() { cancel = true; }
                });
            });
        self.workbench.configuration_draft = Some((configuration, profile));
        if save {
            match self.save_environment_draft() {
                Ok(()) => {
                    cancel = true;
                }
                Err(error) => self.workbench.configuration_error = error,
            }
        }
        if cancel || !open {
            self.workbench.configuration_open = false;
            self.workbench.configuration_draft = None;
            self.workbench.shortcut_page = false;
            self.workbench.shortcut_candidate = None;
            self.workbench.shortcut_recording = None;
        }
    }
}
