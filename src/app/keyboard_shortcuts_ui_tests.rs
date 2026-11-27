mod keyboard_shortcuts_page {
    use super::*;
    use crate::workbench::shortcuts::{self, Chord};

    fn frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) -> egui::FullOutput {
        let events = discrete_key_events(ctx, events);
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1600., 1400.))),
                events,
                ..Default::default()
            },
            |ui| app.workspace(ui),
        );
        output.textures_delta.clear();
        output
    }
    fn click_text(ctx: &Context, app: &mut AtelierApp, label: &str) {
        frame(ctx, app, vec![]);
        let output = frame(ctx, app, vec![]);
        let pos = output
            .shapes
            .iter()
            .rev()
            .find_map(|s| {
                text_center(std::slice::from_ref(s), label).filter(|p| s.clip_rect.contains(*p))
            })
            .unwrap_or_else(|| panic!("shortcut page control not visible: {label}"));
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    fn button(ctx: &Context, app: &mut AtelierApp, key: &str) {
        let label = app.language.translate(key).to_owned();
        click_text(ctx, app, &label);
    }
    fn open(ctx: &Context, app: &mut AtelierApp) {
        for key in ["OpenArchi", "Work Environment", "Keyboard Shortcuts…"] {
            button(ctx, app, key);
        }
        assert!(app.workbench.shortcut_page);
        assert!(app.workbench.configuration_open);
        assert!(app.command_dialog.is_none());
    }
    fn filter(ctx: &Context, app: &mut AtelierApp, text: &str) {
        frame(ctx, app, vec![]);
        let pos = app
            .workbench
            .shortcut_filter_rect
            .expect("visible shortcut search field")
            .center();
        // The query can equal the selected command's heading and list label.
        // Focus the actual visible TextEdit rather than a matching text shape.
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(
            ctx.egui_wants_keyboard_input(),
            "the search field owns text input"
        );
        frame(ctx, app, vec![key(Key::A, Modifiers::COMMAND)]);
        frame(ctx, app, vec![Event::Text(text.into())]);
        frame(ctx, app, vec![key(Key::Tab, Modifiers::NONE)]);
        assert_eq!(app.workbench.shortcut_filter, text);
    }
    fn record(ctx: &Context, app: &mut AtelierApp, key_code: Key) {
        let id = &app.workbench.shortcut_selected;
        let command = crate::workbench::CommandRegistry::resolve(id).unwrap();
        let label = format!(
            "{} · {}",
            app.language.translate("Record shortcut"),
            app.language.translate(command.label())
        );
        click_text(ctx, app, &label);
        assert!(app.workbench.shortcut_recording.is_some());
        frame(ctx, app, vec![key(key_code, Modifiers::NONE)]);
        assert!(app.workbench.shortcut_recording.is_none());
    }
    fn draft_keys(app: &AtelierApp, id: &str) -> Vec<Chord> {
        shortcuts::keys(
            &app.workbench
                .configuration_draft
                .as_ref()
                .unwrap()
                .1
                .shortcuts,
            id,
        )
    }

    #[test]
    fn keyboard_shortcuts_independent_page_records_assigns_detaches_cancels_and_saves_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup();
            ctx.global_style_mut(|s| s.animation_time = 0.);
            app.language = language;
            app.in_window_menus = true;
            let root = std::env::temp_dir().join(format!(
                "oa-shortcut-page-{}",
                storage::new_document_identity()
            ));
            std::fs::create_dir(&root).unwrap();
            app.initialize_work_mode(&root);
            let model = app.host.document.editor.project.clone();
            let context = app.host.context();
            open(&ctx, &mut app);
            let localized_select = language.translate("Select").to_owned();
            filter(&ctx, &mut app, &localized_select);
            assert_eq!(app.workbench.shortcut_selected, "tool.select");
            filter(&ctx, &mut app, "tool.select");
            assert_eq!(app.workbench.shortcut_selected, "tool.select");
            record(&ctx, &mut app, Key::W);
            assert!(
                app.workbench
                    .configuration_error
                    .contains("Shortcut conflicts with")
            );
            assert_eq!(
                draft_keys(&app, "tool.select"),
                shortcuts::default_keys("tool.select")
            );
            record(&ctx, &mut app, Key::F8);
            assert_eq!(
                draft_keys(&app, "tool.select"),
                shortcuts::default_keys("tool.select"),
                "recording is a proposal, not assignment"
            );
            button(&ctx, &mut app, "Assign");
            assert_eq!(
                draft_keys(&app, "tool.select"),
                vec![Chord::new("F8", false, false, false)]
            );
            click_text(&ctx, &mut app, "F8");
            button(&ctx, &mut app, "Detach selected");
            assert!(draft_keys(&app, "tool.select").is_empty());
            button(&ctx, &mut app, "Default shortcut");
            assert_eq!(
                draft_keys(&app, "tool.select"),
                shortcuts::default_keys("tool.select")
            );
            record(&ctx, &mut app, Key::F8);
            button(&ctx, &mut app, "Assign");
            button(&ctx, &mut app, "Cancel");
            assert!(!app.workbench.configuration_open);
            assert!(!root.join("work-environment.json").exists());
            assert_eq!(app.host.document.editor.project, model);
            assert_eq!(app.host.context(), context);
            open(&ctx, &mut app);
            record(&ctx, &mut app, Key::F8);
            button(&ctx, &mut app, "Assign");
            button(&ctx, &mut app, "OK");
            assert!(
                !app.workbench.configuration_open,
                "{}",
                app.workbench.configuration_error
            );
            assert!(root.join("work-environment.json").exists());
            frame(&ctx, &mut app, vec![key(Key::W, Modifiers::NONE)]);
            assert_eq!(app.host.document.editor.tool, Tool::Wall);
            frame(&ctx, &mut app, vec![key(Key::F8, Modifiers::NONE)]);
            assert_eq!(app.host.document.editor.tool, Tool::Select);
            assert_eq!(app.host.document.editor.project, model);
            assert_eq!(app.host.context(), context);
            let (_, mut reopened) = setup();
            reopened.initialize_work_mode(&root);
            assert_eq!(
                shortcuts::keys(reopened.shortcut_overrides(), "tool.select"),
                vec![Chord::new("F8", false, false, false)]
            );
            std::fs::remove_dir_all(root).unwrap();
        }
    }
}
