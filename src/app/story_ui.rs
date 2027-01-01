//! Story elevation dialog. Wraps the existing `SetStoryElevation` command in one
//! undoable transaction per apply; it never edits elements directly.
use super::*;
use crate::command::ModelCommand;

/// Parse a metre elevation exactly as the core command validates it: finite and
/// inside the accepted -10000..=10000 m range.
pub(super) fn parse_elevation(text: &str) -> Result<f64, String> {
    let value: f64 = text
        .trim()
        .parse()
        .map_err(|_| "Elevation must be a number".to_owned())?;
    if !value.is_finite() || value.abs() > 10_000. {
        return Err("Elevation must be a finite number within -10000..10000 m".to_owned());
    }
    Ok(value)
}

#[derive(Default)]
pub(super) struct StoryUi {
    pub open: bool,
    drafts: std::collections::BTreeMap<u32, String>,
    new_name: String,
    new_elevation: String,
    pub error: String,
    pub status: String,
    loaded_session: Option<u64>,
}

impl AtelierApp {
    fn reload_story_drafts(&mut self) {
        let session = self.host.document.editor.document_session();
        if self.story_ui.loaded_session == Some(session) && !self.story_ui.drafts.is_empty() {
            return;
        }
        self.story_ui.drafts.clear();
        for story in &self.host.document.editor.project.stories {
            self.story_ui
                .drafts
                .insert(story.id, format!("{:.3}", story.elevation));
        }
        self.story_ui.loaded_session = Some(session);
    }

    pub(super) fn open_story_elevations(&mut self) {
        self.story_ui.open = true;
        self.story_ui.error.clear();
        self.story_ui.status.clear();
        self.reload_story_drafts();
    }

    pub(super) fn story_ui_window(&mut self, ctx: &Context) {
        if !self.story_ui.open {
            return;
        }
        self.reload_story_drafts();
        let language = self.language;
        let mut open = self.story_ui.open;
        let stories: Vec<(u32, String, f64)> = self
            .host
            .document
            .editor
            .project
            .stories
            .iter()
            .map(|story| (story.id, story.name.clone(), story.elevation))
            .collect();
        let mut apply = false;
        let mut add_story = false;
        let mut close = false;
        Window::new(language.translate("Story Elevations"))
            .open(&mut open)
            .default_width(360.)
            .show(ctx, |ui| {
                ui.label(
                    RichText::new(
                        language
                            .translate("Set each story's absolute project elevation in metres."),
                    )
                    .small()
                    .color(theme::MUTED),
                );
                ui.separator();
                for (id, name, elevation) in &stories {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).strong());
                        ui.label(theme::mono_text(
                            format!("{} {elevation:.3} m", language.translate("current")),
                            theme::SIZE_SMALL,
                            theme::MUTED,
                        ));
                        let draft = self
                            .story_ui
                            .drafts
                            .entry(*id)
                            .or_insert_with(|| format!("{elevation:.3}"));
                        ui.add(
                            TextEdit::singleline(draft)
                                .desired_width(80.)
                                .hint_text(language.translate("Elevation (m)")),
                        );
                        if ui.button(language.translate("Reset")).clicked() {
                            *draft = format!("{elevation:.3}");
                        }
                    });
                }
                ui.separator();
                ui.label(RichText::new(language.translate("Add story")).strong());
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut self.story_ui.new_name)
                            .desired_width(130.)
                            .hint_text(language.translate("New story name")),
                    );
                    ui.add(
                        TextEdit::singleline(&mut self.story_ui.new_elevation)
                            .desired_width(80.)
                            .hint_text(language.translate("New story elevation (m)")),
                    );
                    if ui.button(language.translate("Add story")).clicked() {
                        add_story = true;
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !stories.is_empty(),
                            Button::new(language.translate("Apply")),
                        )
                        .clicked()
                    {
                        apply = true;
                    }
                    if ui.button(language.translate("Close")).clicked() {
                        close = true;
                    }
                });
                if !self.story_ui.error.is_empty() {
                    ui.colored_label(theme::ERROR, &self.story_ui.error);
                }
                if !self.story_ui.status.is_empty() {
                    ui.colored_label(theme::SUCCESS, &self.story_ui.status);
                }
            });
        self.story_ui.open = open && !close;
        if add_story {
            self.apply_add_story();
        }
        if apply {
            self.apply_story_elevations(&stories);
        }
    }

    fn apply_add_story(&mut self) {
        let elevation = match parse_elevation(&self.story_ui.new_elevation) {
            Ok(value) => value,
            Err(message) => {
                self.story_ui.error = message;
                return;
            }
        };
        match self.host.document.editor.apply(ModelCommand::AddStory {
            name: self.story_ui.new_name.clone(),
            elevation,
        }) {
            Ok(_) => {
                self.story_ui.new_name.clear();
                self.story_ui.new_elevation.clear();
                self.story_ui.error.clear();
                self.story_ui.loaded_session = None;
                self.story_ui.status = self.language.translate("Story added").into();
            }
            Err(message) => self.story_ui.error = message,
        }
    }

    fn apply_story_elevations(&mut self, stories: &[(u32, String, f64)]) {
        let mut changed = 0usize;
        let mut first_error: Option<String> = None;
        for (id, name, current) in stories {
            let draft = match self.story_ui.drafts.get(id) {
                Some(value) => value.clone(),
                None => continue,
            };
            let elevation = match parse_elevation(&draft) {
                Ok(value) => value,
                Err(message) => {
                    first_error.get_or_insert_with(|| format!("{name}: {message}"));
                    continue;
                }
            };
            if (elevation - current).abs() < f64::EPSILON {
                continue;
            }
            let command = ModelCommand::SetStoryElevation {
                story: *id,
                elevation,
            };
            match self.host.document.editor.apply(command) {
                Ok(_) => {
                    changed += 1;
                    self.story_ui.drafts.insert(*id, format!("{elevation:.3}"));
                }
                Err(message) => {
                    first_error.get_or_insert_with(|| format!("{name}: {message}"));
                }
            }
        }
        self.story_ui.error = first_error.unwrap_or_default();
        if changed > 0 {
            self.story_ui.loaded_session = None;
            self.story_ui.status = format!(
                "{} ({changed})",
                self.language.translate("Story elevation updated")
            );
        } else if self.story_ui.error.is_empty() {
            self.story_ui.status = self.language.translate("No elevation changes").into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevation_parser_matches_core_bounds() {
        assert_eq!(parse_elevation("3.5").unwrap(), 3.5);
        assert!(parse_elevation("  ").is_err());
        assert!(parse_elevation("nan").is_err());
        assert!(parse_elevation("20000").is_err());
        assert!(parse_elevation("-10000").is_ok());
    }
}
