//! Name/identity drafts for independent worksheets over the shared command planner.
use super::*;

#[derive(Clone)]
pub(super) struct Draft {
    context: crate::application_host::CommandContext,
    original: Option<crate::drawings::Worksheet>,
    name: String,
    error: String,
}

impl AtelierApp {
    pub(super) fn present_worksheet_navigation(
        &mut self,
        effects: crate::application_host::worksheet_navigation::WorksheetNavigationEffects,
    ) {
        if !effects.scope_changed {
            return;
        }
        if let Some(id) = effects.active_worksheet {
            self.present_worksheet_scope(id);
            self.fit_worksheet(id);
        } else {
            self.ensure_canvas_selection_mode();
            self.view = View::Plan;
            self.restore_trace_window();
        }
    }
    pub(super) fn open_worksheet_creation(&mut self) {
        self.finish_measurement();
        self.preview_tool = None;
        self.drafting_ui.active = None;
        self.element_creation = None;
        self.host.document.editor.set_tool(Tool::Select);
        self.drawings_ui.worksheet_draft = Some(Draft {
            context: self.host.context(),
            original: None,
            name: self.language.translate("Worksheet").into(),
            error: String::new(),
        });
    }
    pub(super) fn open_active_worksheet_settings(&mut self) -> bool {
        if self.view != View::Plan
            || self.drawings_ui.canvas_selected
            || self.cad_canvas_selected().is_some()
        {
            return false;
        }
        let Some(worksheet) = self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet
            .and_then(|id| {
                self.host
                    .document
                    .editor
                    .project
                    .drawings
                    .worksheets
                    .iter()
                    .find(|w| w.id == id)
            })
            .cloned()
        else {
            return false;
        };
        self.drawings_ui.worksheet_draft = Some(Draft {
            context: self.host.context(),
            name: worksheet.name.clone(),
            original: Some(worksheet),
            error: String::new(),
        });
        true
    }
    pub(super) fn apply_worksheet_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .drawings_ui
            .worksheet_draft
            .as_ref()
            .ok_or("No worksheet draft")?
            .clone();
        if draft.context != self.host.context() {
            return Err("Document context changed".into());
        }
        let edit = match draft.original {
            Some(w) => crate::worksheet::Edit::Rename {
                id: w.id,
                expected_name: w.name,
                name: draft.name,
            },
            None => crate::worksheet::Edit::Create { name: draft.name },
        };
        let (document, id) = crate::worksheet::plan(&self.host.document.editor.project, &edit)?;
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::SetDrawings { document }],
            },
        )?;
        let id = id.ok_or("Worksheet identity missing")?;
        self.drawings_ui.worksheet_draft = None;
        self.open_worksheet(id);
        Ok(id)
    }
    pub(super) fn worksheet_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.drawings_ui.worksheet_draft.take() else {
            return;
        };
        let mut apply = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new("worksheet_parameters")).show(ctx, |ui| {
            ui.set_min_width(420.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate("Worksheet"),
                self.language.translate("Settings")
            ));
            if let Some(w) = &draft.original {
                ui.label(format!("ID: {}", w.id));
            }
            ui.label(self.language.translate("Name"));
            ui.text_edit_singleline(&mut draft.name);
            if !draft.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &draft.error);
            }
            ui.horizontal(|ui| {
                apply = ui
                    .button(self.language.translate(if draft.original.is_some() {
                        "OK"
                    } else {
                        "Create"
                    }))
                    .clicked();
                cancel = ui.button(self.language.translate("Cancel")).clicked();
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        self.drawings_ui.worksheet_draft = Some(draft);
        if apply
            && let Err(error) = self.apply_worksheet_parameters()
            && let Some(draft) = &mut self.drawings_ui.worksheet_draft
        {
            draft.error = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worksheet_tool_create_cmd_t_rename_cancel_and_context_guard() {
        let ctx = Context::default();
        let mut app = AtelierApp::from_renderer(None, "Worksheet test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        app.activate_named_tool("Worksheet");
        assert!(app.preview_tool.is_none());
        assert!(
            app.host
                .document
                .editor
                .project
                .drawings
                .worksheets
                .is_empty()
        );
        app.drawings_ui.worksheet_draft.as_mut().unwrap().name = "独立工作表".into();
        let id = app.apply_worksheet_parameters().unwrap();
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            Some(id)
        );
        let mut output = ctx.run_ui(
            RawInput {
                focused: true,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 900.))),
                events: vec![
                    Event::ModifiersChanged(Modifiers::COMMAND),
                    Event::Key {
                        key: Key::T,
                        physical_key: Some(Key::T),
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::COMMAND,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                app.shortcuts(ui.ctx());
                app.worksheet_parameters_dialog(ui.ctx());
            },
        );
        output.textures_delta.clear();
        assert_eq!(
            app.drawings_ui
                .worksheet_draft
                .as_ref()
                .unwrap()
                .original
                .as_ref()
                .unwrap()
                .id,
            id
        );
        app.drawings_ui.worksheet_draft.as_mut().unwrap().name = "修改名称".into();
        app.apply_worksheet_parameters().unwrap();
        assert_eq!(
            app.host.document.editor.project.drawings.worksheet_name(id),
            Some("修改名称")
        );
        assert!(app.open_active_worksheet_settings());
        let before = app.host.document.editor.project.clone();
        app.activate_named_tool("Arrow");
        assert!(app.drawings_ui.worksheet_draft.is_none());
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.open_active_worksheet_settings());
        app.host.document.editor.revision += 1;
        assert!(app.apply_worksheet_parameters().is_err());
        assert_eq!(app.host.document.editor.project, before);
        app.drawings_ui.worksheet_draft = None;
        let request = crate::application_host::worksheet_navigation::NavigateWorksheet {
            worksheet: None,
            expected_context_revision: app.host.worksheet_context_revision(),
        };
        let effects = app
            .host
            .navigate_worksheet(app.host.context(), &request)
            .unwrap();
        let revision = app.host.document.editor.revision;
        let dirty = app.host.document.editor.dirty();
        app.present_worksheet_navigation(effects);
        assert_eq!(app.view, View::Plan);
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            None
        );
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.dirty(), dirty);
    }
}
