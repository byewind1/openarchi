use super::*;
use std::sync::Arc;

fn fixture() -> (Context, AtelierApp, u64) {
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    let mut app = AtelierApp::from_renderer(None, "Object entry test".into());
    app.recovery_slot = None;
    app.host.document.editor = Editor::new(Project::default());
    let definition = crate::gsm::parse_xml(
        "Authored entry fixture",
        r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000011"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,1]]></Script_2D></Symbol>"#,
    ).unwrap();
    let instance = crate::gsm::instance::Instance {
        material_bindings: Default::default(),
        random_seed: 0,
        bundle: std::sync::Arc::new(
            crate::gsm::instance::Bundle::new(
                definition,
                Default::default(),
                crate::gsm::source::SourceIdentity {
                    path: "authored-entry-fixture.gsm".into(),
                    sha256: "authored-fixture".into(),
                    converter_path: "unused".into(),
                    converter_sha256: "unused".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: Default::default(),
        position: Point::default(),
        rotation_degrees: 0.,
        bottom_offset: 0.,
    };
    let id = app.host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(instance.clone()),
        },
    );
    app.host
        .object_tool
        .sync_document(app.host.context().session);
    let mut defaults = instance;
    defaults.parameters.insert("a".into(), 3.);
    app.host.object_tool.defaults = Some(crate::gsm::tool::Defaults {
        instance: defaults,
        story: 0,
    });
    (ctx, app, id)
}

fn toolbox_frame(ctx: &Context, app: &mut AtelierApp, time: f64, events: Vec<Event>) -> FullOutput {
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(240., 1000.))),
            time: Some(time),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| {
            CentralPanel::default().show(ui, |ui| app.toolbox_contents(ui));
        },
    );
    output.textures_delta.clear();
    output
}

fn object_label(shapes: &[egui::epaint::ClippedShape], label: &str) -> (Pos2, Color32) {
    fn find(shape: &egui::epaint::Shape, label: &str) -> Option<(Pos2, Color32)> {
        match shape {
            egui::epaint::Shape::Text(text) if text.galley.job.text == label => Some((
                text.pos + text.galley.size() * 0.5,
                text.galley.job.sections[0].format.color,
            )),
            egui::epaint::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label)),
            _ => None,
        }
    }
    shapes
        .iter()
        .find_map(|shape| find(&shape.shape, label))
        .expect("Object toolbox label")
}

fn toolbox_click(ctx: &Context, app: &mut AtelierApp, time: f64, at: Pos2) {
    for (offset, pressed) in [(0., true), (0.04, false)] {
        toolbox_frame(
            ctx,
            app,
            time + offset,
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn object_toolbox_single_click_highlights_and_double_click_opens_defaults_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, id) = fixture();
        app.language = language;
        app.host.document.editor.set_selection(vec![id]);
        let project = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let before = toolbox_frame(&ctx, &mut app, 0., vec![]);
        let (at, _) = object_label(&before.shapes, language.translate("Object"));
        toolbox_click(&ctx, &mut app, 0.1, at);
        assert_eq!(app.host.document.editor.tool, Tool::Object);
        assert!(app.preview_tool.is_none());
        assert!(
            !app.host.object_tool.open,
            "single click only activates placement"
        );
        let highlighted = toolbox_frame(&ctx, &mut app, 0.16, vec![]);
        assert_eq!(
            object_label(&highlighted.shapes, language.translate("Object")).1,
            ACCENT
        );
        toolbox_click(&ctx, &mut app, 0.2, at);
        assert!(app.host.object_tool.open);
        let draft = app.host.object_tool.draft.as_ref().unwrap();
        assert!(
            draft.source.is_none(),
            "active Object tool opens defaults even with an old selected instance"
        );
        assert_eq!(draft.value.instance.parameters["a"], 3.);
        let generation = app.host.object_tool.generation;
        app.host
            .object_settings_action(crate::gsm::tool::Action::Cancel {
                expected_generation: generation,
            })
            .unwrap();
        assert_eq!(app.host.document.editor.tool, Tool::Object);
        assert_eq!(
            app.host
                .object_tool
                .defaults
                .as_ref()
                .unwrap()
                .instance
                .parameters["a"],
            3.
        );
        assert_eq!(app.host.document.editor.project, project);
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
    }
}

#[test]
fn object_tool_settings_dispatches_selected_instance_and_preserves_wall_slab_tools() {
    let (ctx, mut app, id) = fixture();
    app.host.document.editor.set_tool(Tool::Select);
    app.host.document.editor.set_selection(vec![id]);
    let mut output = ctx.run_ui(
        RawInput {
            events: vec![Event::Key {
                key: Key::T,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            }],
            focused: true,
            ..Default::default()
        },
        |ui| app.shortcuts(ui.ctx()),
    );
    output.textures_delta.clear();
    assert!(app.host.object_tool.open);
    assert_eq!(
        app.host
            .object_tool
            .draft
            .as_ref()
            .unwrap()
            .source
            .as_ref()
            .unwrap()
            .id,
        id
    );
    assert!(app.element_settings.is_none());
    app.host
        .object_settings_action(crate::gsm::tool::Action::Cancel {
            expected_generation: app.host.object_tool.generation,
        })
        .unwrap();
    app.host.document.editor.set_selection(vec![]);
    app.activate_named_tool("Wall");
    assert_eq!(app.host.document.editor.tool, Tool::Wall);
    assert!(matches!(
        app.host.document.editor.drawing_method(),
        Some(crate::drawing_input::DrawingMethod::Wall(_))
    ));
    app.activate_named_tool("Slab");
    assert_eq!(app.host.document.editor.tool, Tool::Slab);
    assert!(matches!(
        app.host.document.editor.drawing_method(),
        Some(crate::drawing_input::DrawingMethod::Slab(_))
    ));
    let before = app.host.document.editor.project.clone();
    app.host.document.editor.set_tool(Tool::Object);
    assert!(app.host.document.editor.drawing_method().is_none());
    app.host.document.editor.click(Point::new(4., 5.), 0.1);
    assert_eq!(
        app.host.document.editor.project, before,
        "generic drawing dispatch cannot commit an Object proxy"
    );
    assert!(app.host.document.editor.undo.is_empty());
}

#[test]
fn object_activation_does_not_rewrite_existing_recovery_snapshot() {
    let (ctx, mut app, _) = fixture();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "openarchi-object-entry-{}-{stamp}",
        std::process::id()
    ));
    app.recovery_slot = Some(crate::recovery::RecoverySlot::create(&root).unwrap());
    app.autosave_recovery(&ctx);
    app.finish_recovery_write(true);
    let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let bytes = std::fs::read(&path).unwrap();
    let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
    let revision = app.host.document.editor.revision;
    for _ in 0..5 {
        app.activate_named_tool("Object");
        app.autosave_recovery(&ctx);
        assert!(app.recovery_write.is_none());
    }
    assert_eq!(app.host.document.editor.revision, revision);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        modified
    );
    app.recovery_slot = None;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn library_manager_file_menu_opens_the_real_manager_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (_ctx, mut app, _) = fixture();
        app.language = language;
        let project = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        app.open_command_preview("Library Manager…".into());
        assert!(app.gsm_manager_open());
        assert!(
            app.command_dialog.is_none(),
            "real manager replaces the command preview"
        );
        assert!(
            !app.host.object_tool.open,
            "manager and Object Settings have distinct entry points"
        );
        assert_eq!(app.host.document.editor.project, project);
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_object_and_library_manager_menu_actions_use_the_shared_entrypoints() {
    let (ctx, mut app, _) = fixture();
    let project = app.host.document.editor.project.clone();
    let revision = app.host.document.editor.revision;
    app.perform_menu_action(native_menu::MenuAction::Tool("Object"), &ctx);
    assert_eq!(app.host.document.editor.tool, Tool::Object);
    assert!(app.preview_tool.is_none());
    app.perform_menu_action(native_menu::MenuAction::Command("Library Manager…"), &ctx);
    assert!(app.gsm_manager_open());
    assert!(app.command_dialog.is_none());
    assert_eq!(app.host.document.editor.project, project);
    assert_eq!(app.host.document.editor.revision, revision);
    assert!(app.host.document.editor.undo.is_empty());
}

#[cfg(unix)]
#[test]
fn object_tool_real_cli_subprocess_uses_app_dispatcher_and_isolated_permissions() {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    fn publish_marker(root: &std::path::Path, name: &str, bytes: &[u8]) {
        let temporary = root.join(format!(".{name}.pending"));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .unwrap();
        file.write_all(bytes).unwrap();
        drop(file);
        std::fs::rename(temporary, root.join(name)).unwrap();
    }
    fn copy_evidence(source: &std::path::Path, destination: &std::path::Path) {
        std::fs::create_dir(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            let to = destination.join(entry.file_name());
            if kind.is_dir() {
                copy_evidence(&entry.path(), &to);
            } else if kind.is_file() {
                std::fs::copy(entry.path(), to).unwrap();
            }
            // A finished runtime socket and symlinks are not evidence files.
        }
    }
    // Keep sockets in /tmp (Unix socket paths are length-limited). A caller may
    // explicitly retain successful receipts elsewhere without mutating global
    // environment or embedding a private evidence path in the repository.
    let evidence_root =
        std::env::var_os("OPENARCHI_OBJECT_TOOL_CLI_EVIDENCE_DIR").map(PathBuf::from);
    let (ctx, mut app, id) = fixture();
    let (denied_ctx, mut denied, _) = fixture();
    let root =
        PathBuf::from("/tmp").join(format!("oa-ot-{}", &storage::new_document_identity()[..12]));
    std::fs::create_dir(&root).unwrap();
    let socket = root.join("write/app.sock");
    let denied_socket = root.join("read/app.sock");
    // bind_application delegates to this same constructor after reading global
    // environment. Explicit arguments keep this parallel unit test isolated.
    app.automation = Some(
        crate::automation_ipc::Endpoint::bind_for_host(
            socket.clone(),
            true,
            Some(root.join("write-journal")),
            &mut app.host,
        )
        .unwrap(),
    );
    denied.automation = Some(
        crate::automation_ipc::Endpoint::bind_for_host(
            denied_socket.clone(),
            false,
            Some(root.join("read-journal")),
            &mut denied.host,
        )
        .unwrap(),
    );
    let Shape::GsmObject { spec } = &mut app
        .host
        .document
        .editor
        .project
        .elements
        .iter_mut()
        .find(|e| e.id == id)
        .unwrap()
        .shape
    else {
        panic!()
    };
    let mut definition = spec.bundle.definition().clone();
    let mut material = definition.parameters[0].clone();
    material.name = "top".into();
    material.kind = "Material".into();
    material.value = None;
    material.raw_value = "14".into();
    definition.parameters.push(material);
    definition
        .scripts
        .insert("Script_3D".into(), "MATERIAL top\nBLOCK A,1,1".into());
    spec.bundle = Arc::new(
        crate::gsm::instance::Bundle::new(
            definition,
            Default::default(),
            spec.bundle.source().clone(),
        )
        .unwrap(),
    );
    app.host
        .object_tool
        .defaults
        .as_mut()
        .unwrap()
        .instance
        .bundle = spec.bundle.clone();
    spec.position = Point::new(3., 4.);
    spec.bottom_offset = 0.2;
    let replacement_id = object_replacement_catalogue(&mut app, id);
    let baseline = app.host.document.editor.project.clone();
    let denied_baseline = denied.host.document.editor.project.clone();
    let Shape::GsmObject { spec } = &baseline.elements.iter().find(|e| e.id == id).unwrap().shape
    else {
        panic!("authored GSM fixture")
    };
    let asset = crate::gsm::surface_catalog::Candidate {
        name: "CLI native choice".into(),
        color: [30, 120, 180],
        transparency: 0,
        imported: Arc::new(crate::surfaces::ImportedSurface {
            source_path: "authored".into(),
            source_sha256: "1".repeat(64),
            member_sha256: "2".repeat(64),
            converter_sha256: "3".repeat(64),
            main_guid: "10000000-0000-4000-8000-000000000088".into(),
            limitations: vec![],
            texture: None,
        }),
    };
    let candidate_id = crate::gsm::surface_catalog::admit(&asset).unwrap();
    let input = root.join("fixture.json");
    std::fs::write(
        &input,
        serde_json::to_vec(&serde_json::json!({"element_id": id, "instance": spec,"replacement_definition_id":replacement_id,"surface_candidate_id":candidate_id})).unwrap(),
    )
    .unwrap();
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repository.join("tests/tooling/object_tool_cli_scenario.py"))
        .arg(repository.join("scripts/openarchi-cli.py"))
        .arg(socket)
        .arg(denied_socket)
        .arg(&root)
        .arg(input)
        .stdout(Stdio::from(
            std::fs::File::create(root.join("stdout.txt")).unwrap(),
        ))
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr.txt")).unwrap(),
        ))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut manual_applied = false;
    let mut manual_cancelled = false;
    let mut native_takeover = false;
    let status = loop {
        app.poll_automation(&ctx);
        denied.poll_automation(&denied_ctx);
        if !manual_applied && root.join("manual-edit-request.json").exists() {
            let mut value = app.host.object_tool.draft.as_ref().unwrap().value.clone();
            value.instance.parameters.insert("a".into(), 7.);
            app.gsm_apply_settings_action(crate::gsm::tool::Action::Set {
                expected_generation: app.host.object_tool.generation,
                instance: crate::gsm::instance::Input::Embedded(value.instance),
                story: value.story,
            })
            .unwrap();
            publish_marker(
                &root,
                "manual-edit-applied.json",
                &serde_json::to_vec(&app.host.object_tool.readback(app.host.context().session))
                    .unwrap(),
            );
            manual_applied = true;
        }
        if !manual_cancelled && root.join("manual-denial-observed.json").exists() {
            app.gsm_apply_settings_action(crate::gsm::tool::Action::Cancel {
                expected_generation: app.host.object_tool.generation,
            })
            .unwrap();
            // Native user cancels settings, then Escape ends the restored
            // placement preview before handing control back to the agent.
            app.gsm_cancel_insertion();
            publish_marker(&root, "manual-cancelled.json", b"{}");
            manual_cancelled = true;
        }
        if !native_takeover && root.join("native-takeover-request.json").exists() {
            let mut element = app
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == id)
                .unwrap()
                .clone();
            element.name = "Native protected object name".into();
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Apply {
                        request_id: "native-takeover-test".into(),
                        commands: vec![crate::command::ModelCommand::UpdateElement { element }],
                    },
                )
                .unwrap();
            publish_marker(&root, "native-takeover-applied.json", b"{}");
            native_takeover = true;
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(120) {
            child.kill().unwrap();
            panic!("Object CLI scenario timed out; evidence {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = std::fs::read_to_string(root.join("stdout.txt")).unwrap();
    let stderr = std::fs::read_to_string(root.join("stderr.txt")).unwrap();
    assert!(
        status.success(),
        "{stdout}\n{stderr}\nEvidence: {}",
        root.display()
    );
    assert!(manual_applied && manual_cancelled && native_takeover);
    assert_eq!(denied.host.document.editor.project, denied_baseline);
    assert!(denied.host.document.editor.undo.is_empty());
    assert_eq!(app.host.document.editor.undo.len(), 4);
    let accepted = app.host.document.editor.project.clone();
    let saved = root.join("accepted.openarchi.json");
    storage::save_document(
        &accepted,
        &saved,
        app.host.document.editor.project_identity(),
    )
    .unwrap();
    assert_eq!(
        Editor::from_stored_document(&saved).unwrap().project,
        accepted
    );
    for _ in 0..4 {
        app.host.document.editor.undo();
    }
    assert_eq!(app.host.document.editor.project, baseline);
    for _ in 0..4 {
        app.host.document.editor.redo();
    }
    assert_eq!(app.host.document.editor.project, accepted);
    assert_eq!(
        app.host
            .object_tool
            .defaults
            .as_ref()
            .unwrap()
            .instance
            .parameters["a"],
        4.25
    );
    println!("{stdout}");
    drop(app);
    drop(denied);
    if let Some(evidence_root) = evidence_root {
        assert!(
            evidence_root.is_absolute(),
            "Evidence root must be absolute"
        );
        std::fs::create_dir_all(&evidence_root).unwrap();
        let destination = evidence_root.join(root.file_name().unwrap());
        copy_evidence(&root, &destination);
        println!("OBJECT_TOOL_CLI_EVIDENCE={}", destination.display());
    }
    std::fs::remove_dir_all(root).unwrap();
}

fn object_input_frame(ctx: &Context, app: &mut AtelierApp, mut events: Vec<Event>) {
    let modifiers = events
        .iter()
        .rev()
        .find_map(|e| match e {
            Event::Key { modifiers, .. } | Event::PointerButton { modifiers, .. } => {
                Some(*modifiers)
            }
            _ => None,
        })
        .unwrap_or_default();
    events.insert(0, Event::ModifiersChanged(modifiers));
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ui.ctx());
            CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                if app.view == View::Model {
                    app.model_view(ui)
                } else {
                    app.plan(ui)
                }
            });
            app.gsm_object_dialogs(ui.ctx());
        },
    );
    output.textures_delta.clear();
}
fn object_key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}
fn object_click(ctx: &Context, app: &mut AtelierApp, at: Pos2, modifiers: Modifiers) {
    for pressed in [true, false] {
        object_input_frame(
            ctx,
            app,
            vec![
                Event::PointerMoved(at),
                Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ],
        );
    }
}
#[test]
fn object_preview_allows_cmd_t_v_and_idle_escape_without_model_or_history_changes() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, id) = fixture();
        app.language = language;
        app.host.document.editor.set_selection(vec![]);
        app.gsm_activate_object_tool();
        let before = app.host.document.editor.project.clone();
        assert!(app.gsm_placing());
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::T, Modifiers::COMMAND, true)],
        );
        assert!(
            app.host.object_tool.open,
            "Cmd+T while hovering must reach settings"
        );
        assert!(
            app.host
                .object_tool
                .draft
                .as_ref()
                .unwrap()
                .source
                .is_none()
        );
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::T, Modifiers::COMMAND, false)],
        );
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::Escape, Modifiers::NONE, true)],
        );
        assert!(!app.host.object_tool.open);
        assert_eq!(
            app.host.document.editor.tool,
            Tool::Object,
            "modal Escape has one owner"
        );
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::Escape, Modifiers::NONE, false)],
        );
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::Escape, Modifiers::NONE, true)],
        );
        assert_eq!(
            app.host.document.editor.tool,
            Tool::Select,
            "idle ghost isn't accepted drawing input"
        );
        assert!(!app.gsm_placing());
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::Escape, Modifiers::NONE, false)],
        );
        app.gsm_activate_object_tool();
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::V, Modifiers::NONE, true)],
        );
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
        assert!(
            app.host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| e.id == id)
        );
    }
}
#[test]
fn object_cmd_t_selection_wins_over_active_tool_and_keeps_selection_and_defaults() {
    for tool in [Tool::Object, Tool::Wall, Tool::Slab, Tool::Select] {
        let (ctx, mut app, id) = fixture();
        app.host.document.editor.set_selection(vec![id]);
        if tool == Tool::Object {
            app.gsm_activate_object_tool()
        } else {
            app.host.document.editor.set_tool(tool)
        };
        let before = app.host.document.editor.project.clone();
        object_input_frame(
            &ctx,
            &mut app,
            vec![object_key(Key::T, Modifiers::COMMAND, true)],
        );
        assert!(app.host.object_tool.open);
        assert_eq!(
            app.host
                .object_tool
                .draft
                .as_ref()
                .unwrap()
                .source
                .as_ref()
                .unwrap()
                .id,
            id
        );
        assert_eq!(app.host.document.editor.tool, tool);
        assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
        assert_eq!(
            app.host
                .object_tool
                .defaults
                .as_ref()
                .unwrap()
                .instance
                .parameters["a"],
            3.
        );
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
    }
}
#[test]
fn object_shift_click_uses_normal_selection_and_escape_then_plain_click_selects_without_creating() {
    let (ctx, mut app, id) = fixture();
    app.plan_center = Point::new(1., 0.5);
    app.plan_scale = 80.;
    app.host.document.editor.set_selection(vec![]);
    app.gsm_activate_object_tool();
    let before = app.host.document.editor.project.clone();
    object_input_frame(&ctx, &mut app, vec![]);
    let at = app.screen(
        Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)),
        Point::new(1., 0.),
    );
    object_click(&ctx, &mut app, at, Modifiers::SHIFT);
    assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
    assert_eq!(app.host.document.editor.project, before);
    object_click(&ctx, &mut app, at, Modifiers::SHIFT);
    assert!(app.host.document.editor.selection_ids().is_empty());
    object_input_frame(
        &ctx,
        &mut app,
        vec![object_key(Key::Escape, Modifiers::NONE, true)],
    );
    assert_eq!(app.host.document.editor.tool, Tool::Select);
    object_click(&ctx, &mut app, at, Modifiers::NONE);
    assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
    assert_eq!(app.host.document.editor.project, before);
    assert!(app.host.document.editor.undo.is_empty());
}

fn object_replacement_catalogue(app: &mut AtelierApp, id: u64) -> String {
    let Shape::GsmObject { spec } = &app
        .host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
        .shape
    else {
        panic!()
    };
    let original = (**spec).clone();
    let definition=crate::gsm::parse_xml("Authored replacement seat",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000015"><ParamSection><Parameters><Length Name="A"><Value>1.25</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,2,0.5]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,2]]></Script_2D></Symbol>"#).unwrap();
    let mut replacement = original.clone();
    replacement.bundle = Arc::new(
        crate::gsm::instance::Bundle::new(
            definition,
            Default::default(),
            original.bundle.source().clone(),
        )
        .unwrap(),
    );
    replacement.parameters.clear();
    replacement.position = Point::default();
    replacement.rotation_degrees = 0.;
    replacement.bottom_offset = 0.;
    let key = replacement.bundle.identity().to_owned();
    let entries = [original, replacement]
        .into_iter()
        .map(|instance| crate::gsm::catalog::Entry {
            path: instance.bundle.source().path.clone(),
            name: instance.bundle.definition().name.clone(),
            instance: Some(instance),
            error: None,
            warnings: vec![],
            parameter_rules: Default::default(),
        })
        .collect();
    *app.host.gsm_catalogue.lock().unwrap() = Some(Arc::new(crate::gsm::catalog::Catalogue {
        source: "authored-ui-library".into(),
        entries,

        resident: Default::default(),
    }));
    key
}
#[test]
fn object_cmd_t_browser_changes_definition_in_place_cancel_and_one_undo_bilingual() {
    for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
        let (ctx, mut app, id) = fixture();
        app.language = language;
        let Shape::GsmObject { spec } = &mut app
            .host
            .document
            .editor
            .project
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .shape
        else {
            panic!()
        };
        spec.position = Point::new(10., 20.);
        spec.rotation_degrees = 30.;
        spec.bottom_offset = 0.7;
        let before = app.host.document.editor.project.clone();
        let defaults = app.host.object_tool.defaults.clone().unwrap().instance;
        let key = object_replacement_catalogue(&mut app, id);
        app.host.document.editor.set_selection(vec![id]);
        for accept in [false, true] {
            object_input_frame(
                &ctx,
                &mut app,
                vec![object_key(Key::T, Modifiers::COMMAND, true)],
            );
            object_input_frame(
                &ctx,
                &mut app,
                vec![object_key(Key::T, Modifiers::COMMAND, false)],
            );
            let rect = ctx
                .data(|d| d.get_temp::<Rect>(Id::new(("gsm_object_choice", key.as_str()))))
                .unwrap();
            object_click(&ctx, &mut app, rect.center(), Modifiers::NONE);
            assert_eq!(
                app.host
                    .object_tool
                    .draft
                    .as_ref()
                    .unwrap()
                    .value
                    .instance
                    .bundle
                    .identity(),
                key
            );
            assert_eq!(
                app.host.document.editor.project, before,
                "choosing only changes a draft"
            );
            let button = if accept {
                "gsm_settings_ok"
            } else {
                "gsm_settings_cancel"
            };
            let rect = ctx.data(|d| d.get_temp::<Rect>(Id::new(button))).unwrap();
            object_click(&ctx, &mut app, rect.center(), Modifiers::NONE);
            assert!(!app.host.object_tool.open);
            if !accept {
                assert_eq!(app.host.document.editor.project, before);
                assert!(app.host.document.editor.undo.is_empty());
            }
        }
        let changed = app.host.document.editor.project.clone();
        let Shape::GsmObject { spec } =
            &changed.elements.iter().find(|e| e.id == id).unwrap().shape
        else {
            panic!()
        };
        assert_eq!(spec.bundle.identity(), key);
        assert_eq!(spec.position, Point::new(10., 20.));
        assert_eq!(spec.rotation_degrees, 30.);
        assert_eq!(spec.bottom_offset, 0.7);
        assert!(spec.parameters.is_empty());
        assert_eq!(changed.elements.len(), before.elements.len());
        assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
        assert_eq!(app.host.document.editor.undo.len(), 1);
        assert_eq!(
            app.host.object_tool.defaults.as_ref().unwrap().instance,
            defaults
        );
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project, before);
        app.host.document.editor.redo();
        assert_eq!(app.host.document.editor.project, changed);
    }
}
