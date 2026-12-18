// Whole-object hit adapters only. Input, palette, tracking, preview and commits
// stay in the existing shared WallInsert/SelectionEdit session.
const OBJECT_COMMANDS: [WallPetCommand; 5] = [
    WallPetCommand::Drag,
    WallPetCommand::Rotate,
    WallPetCommand::Mirror,
    WallPetCommand::Elevate,
    WallPetCommand::Multiply,
];
impl AtelierApp {
    pub(super) fn selected_object_plan_hit(&self, point: Point, tolerance: f64) -> Option<u64> {
        let e = &self.host.document.editor;
        let id = geometry::hit_plan(&e.project, e.story, point, tolerance)?;
        (e.selection_ids().contains(&id)
            && e.project
                .elements
                .iter()
                .any(|x| x.id == id && matches!(x.shape, Shape::GsmObject { .. })))
        .then_some(id)
    }
    pub(super) fn selected_object_model_hit(
        &self,
        rect: Rect,
        at: Pos2,
    ) -> Option<(u64, Point, f64)> {
        let e = &self.host.document.editor;
        let ids = e.selection_ids();
        let selected: std::collections::HashSet<u64> = ids.iter().copied().collect();
        if selected.is_empty()
            || !e
                .project
                .elements
                .iter()
                .any(|x| selected.contains(&x.id) && matches!(x.shape, Shape::GsmObject { .. }))
        {
            return None;
        }
        let id = e
            .pick_model(
                &self.camera,
                [
                    f64::from((at.x - rect.left()) / rect.width() * 2. - 1.),
                    f64::from(1. - (at.y - rect.top()) / rect.height() * 2.),
                ],
                rect.aspect_ratio().into(),
                self.model_view_filter(&ids),
            )
            .ok()??;
        if !selected.contains(&id) {
            return None;
        }
        let object = e.project.elements.iter().find(|x| x.id == id)?;
        let Shape::GsmObject { spec } = &object.shape else {
            return None;
        };
        let z = e.project.elevation(object.story) + spec.bottom_offset;
        Some((id, Self::screen_to_ground(&self.camera, rect, at, z)?, z))
    }
    pub(super) fn start_object_pet(
        &mut self,
        id: u64,
        point: Point,
        at: Pos2,
        z: Option<f64>,
        dragging: bool,
    ) {
        if self.host.document.editor.locked_element(id) {
            self.host.document.editor.status = "Selection contains locked elements".into();
            return;
        }
        self.open_wall_edit(id, None, at);
        self.set_wall_edit_hit(point, z);
        self.start_wall_pet(WallPetCommand::Drag);
        self.wall_edit = None;
        if let Some(edit) = &mut self.wall_insert {
            edit.object = true;
            edit.anchor = point;
            edit.point = point;
            edit.canvas_drag = dragging;
            edit.model_canvas = Some(z.is_some());
            edit.elevation = z;
            edit.point_z = z;
        }
    }
}

#[cfg(test)]
mod object_pet_tests {
    use super::*;
    use crate::gsm::{
        self,
        instance::{Bundle, Instance},
        source::SourceIdentity,
    };
    use std::{collections::BTreeMap, sync::Arc};

    fn fixture(language: UiLanguage, model: bool) -> (Context, AtelierApp, Vec<u64>) {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let mut app = AtelierApp::from_renderer(None, "Object pet test".into());
        app.recovery_slot = None;
        app.language = language;
        app.view = if model { View::Model } else { View::Plan };
        let definition = gsm::parse_xml("Authored pet block", r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000071"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[w=A*(0.75+rnd(0.25))
BLOCK w,1,0.8]]></Script_3D><Script_2D><![CDATA[w=A*(0.75+rnd(0.25))
RECT2 0,0,w,1]]></Script_2D></Symbol>"#).unwrap();
        let bundle = Arc::new(
            Bundle::new(
                definition,
                Default::default(),
                SourceIdentity {
                    path: "authored-pet.gsm".into(),
                    sha256: "authored".into(),
                    converter_path: "unused".into(),
                    converter_sha256: "unused".into(),
                    container: None,
                },
            )
            .unwrap(),
        );
        let mut project = Project::default();
        let ids = [Point::new(1., 1.), Point::new(5., 1.)]
            .into_iter()
            .map(|position| {
                project.add(
                    0,
                    Material::Timber,
                    Shape::GsmObject {
                        spec: Box::new(Instance {
                            material_bindings: Default::default(),
                            bundle: bundle.clone(),
                            random_seed: 41,
                            parameters: BTreeMap::from([("a".into(), 2.)]),
                            position,
                            rotation_degrees: 0.,
                            bottom_offset: 0.6,
                        }),
                    },
                )
            })
            .collect::<Vec<_>>();
        app.host.document.editor = Editor::new(project);
        app.host.document.editor.set_tool(Tool::Select);
        app.host.document.editor.set_selection(ids.clone());
        app.host.document.editor.snap = false;
        app.plan_center = Point::new(3., 2.);
        app.plan_scale = 45.;
        app.camera.target = glam::DVec3::new(3., 2., 0.7);
        app.camera.span = 14.;
        (ctx, app, ids)
    }

    fn frame(ctx: &Context, app: &mut AtelierApp, model: bool, events: Vec<Event>) {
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
                    let rect = ui.available_rect_before_wrap();
                    let response = ui.allocate_rect(rect, Sense::click_and_drag());
                    app.wall_insert_canvas(ui, rect, &response, model);
                });
                app.autosave_recovery(ui.ctx());
            },
        );
        output.textures_delta.clear();
    }
    fn key(ctx: &Context, app: &mut AtelierApp, model: bool, key: Key) {
        frame(
            ctx,
            app,
            model,
            [true, false]
                .into_iter()
                .map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                })
                .collect(),
        );
    }
    fn tap(ctx: &Context, app: &mut AtelierApp, model: bool, point: Pos2) {
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                model,
                vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    fn icon(ctx: &Context, command: WallPetCommand) -> Pos2 {
        ctx.data(|data| data.get_temp::<Rect>(Id::new(("wall_pet", command as u8))))
            .expect("shared pet command")
            .center()
    }
    fn begin(ctx: &Context, app: &mut AtelierApp, model: bool, id: u64, command: WallPetCommand) {
        app.start_object_pet(
            id,
            Point::new(1., 1.),
            pos2(70., 70.),
            model.then_some(0.6),
            false,
        );
        for _ in 0..3 {
            frame(ctx, app, model, vec![]);
        }
        assert!(app.wall_insert.as_ref().unwrap().object);
        tap(ctx, app, model, icon(ctx, command));
        assert_eq!(app.wall_insert.as_ref().unwrap().command, command);
        if command == WallPetCommand::Rotate {
            for point in [Point::default(), Point::new(1., 0.)] {
                let edit = app.wall_insert.as_mut().unwrap();
                edit.point = point;
                edit.numeric = true;
                assert!(
                    edit.operation(&app.host.document.editor.project)
                        .unwrap()
                        .is_none()
                );
                key(ctx, app, model, Key::Enter);
                assert!(
                    app.host.document.editor.undo.is_empty(),
                    "rotation reference stages cannot commit"
                );
            }
        }
        let edit = app.wall_insert.as_mut().unwrap();
        edit.numeric = true;
        edit.point = if command == WallPetCommand::Rotate {
            Point::new(0., 1.)
        } else {
            Point::new(3., 4.)
        };
        edit.height = 1.25;
        edit.copies = 2;
    }
    fn geometries(project: &Project) -> BTreeMap<u64, (Vec<[glam::DVec3; 3]>, Vec<[Point; 2]>)> {
        project
            .elements
            .iter()
            .map(|element| {
                let Shape::GsmObject { spec } = &element.shape else {
                    panic!("authored object")
                };
                let result = spec
                    .snapshot(element.id, project.elevation(element.story))
                    .unwrap();
                (element.id, (result.mesh.triangles, result.plan_lines))
            })
            .collect()
    }
    fn spec(project: &Project, id: u64) -> &Instance {
        let Shape::GsmObject { spec } =
            &project.elements.iter().find(|e| e.id == id).unwrap().shape
        else {
            panic!("GSM")
        };
        spec
    }

    #[test]
    fn object_pet_shared_operations_preview_cancel_confirm_and_history_bilingual_2d_3d() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for model in [false, true] {
                for command in [
                    WallPetCommand::Drag,
                    WallPetCommand::Rotate,
                    WallPetCommand::Elevate,
                    WallPetCommand::Multiply,
                ] {
                    let (ctx, mut app, ids) = fixture(language, model);
                    let before = app.host.document.editor.project.clone();
                    let revision = app.host.context().revision;
                    begin(&ctx, &mut app, model, ids[0], command);
                    let edit = app.wall_insert.as_ref().unwrap();
                    assert_eq!(edit.model_canvas, Some(model));
                    let operation = edit.operation(&before).unwrap().unwrap();
                    let ReshapeCommand::SelectionEdit {
                        ids: affected,
                        command: typed,
                    } = &operation
                    else {
                        panic!("whole object must use shared SelectionEdit")
                    };
                    assert_eq!(affected, &ids);
                    match (command, typed) {
                        (
                            WallPetCommand::Drag,
                            EditCommand::Transform {
                                offset,
                                copies: 0,
                                scale,
                                mirror: false,
                                ..
                            },
                        ) => {
                            assert_eq!(*offset, Point::new(2., 3.));
                            assert_eq!(*scale, 1.);
                        }
                        (
                            WallPetCommand::Rotate,
                            EditCommand::Transform {
                                angle,
                                copies: 0,
                                scale,
                                mirror: false,
                                ..
                            },
                        ) => {
                            assert!((*angle - 90.).abs() < 1e-12);
                            assert_eq!(*scale, 1.);
                        }
                        (WallPetCommand::Elevate, EditCommand::Elevate(height)) => {
                            assert_eq!(*height, 1.25)
                        }
                        (
                            WallPetCommand::Multiply,
                            EditCommand::Transform {
                                offset,
                                copies: 2,
                                scale,
                                mirror: false,
                                ..
                            },
                        ) => {
                            assert_eq!(*offset, Point::new(2., 3.));
                            assert_eq!(*scale, 1.);
                        }
                        _ => panic!("unexpected shared operation: {command:?}"),
                    }
                    let (preview, preview_ids) = reshape::candidate_in_document(
                        &before,
                        &operation,
                        app.host.document.editor.project_identity(),
                    )
                    .unwrap();
                    assert_eq!(
                        preview,
                        reshape::candidate_in_document(
                            &before,
                            &operation,
                            app.host.document.editor.project_identity()
                        )
                        .unwrap()
                        .0,
                        "repeated preview must not reroll random copies"
                    );
                    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
                    for id in &preview_ids {
                        let element = preview.elements.iter().find(|e| e.id == *id).unwrap();
                        let object = spec(&preview, *id);
                        let geometry = object
                            .snapshot(*id, preview.elevation(element.story))
                            .unwrap();
                        let edges = if model {
                            geometry.mesh.edges
                        } else {
                            geometry
                                .plan_lines
                                .into_iter()
                                .map(|line| line.map(|p| glam::DVec3::new(p.x, p.y, 0.6)))
                                .collect()
                        };
                        let project = |p: glam::DVec3| {
                            if model {
                                app.wall_project_point(viewport, Point::new(p.x, p.y), p.z)
                            } else {
                                Some(app.screen(viewport, Point::new(p.x, p.y)))
                            }
                        };
                        assert!(
                            edges.iter().any(|edge| edge
                                .iter()
                                .all(|p| project(*p).is_some_and(|p| viewport.contains(p)))),
                            "preview has a genuinely visible edge: {model} {command:?} {id}"
                        );
                        ctx.data_mut(|data| {
                            data.remove::<i32>(Id::new(("object_edit_preview", *id, model)))
                        });
                    }
                    for _ in 0..3 {
                        frame(&ctx, &mut app, model, vec![]);
                    }
                    for id in &preview_ids {
                        let count = ctx
                            .data(|data| {
                                data.get_temp::<i32>(Id::new(("object_edit_preview", *id, model)))
                            })
                            .unwrap_or(0);
                        assert!(
                            count > 0,
                            "shared canvas must actually paint the GSM preview: {language:?} {model} {command:?} {id}"
                        );
                    }
                    assert_eq!(app.host.document.editor.project, before);
                    assert_eq!(app.host.context().revision, revision);
                    assert!(app.host.document.editor.undo.is_empty());
                    key(&ctx, &mut app, model, Key::Escape);
                    assert!(app.wall_insert.is_none());
                    assert_eq!(app.host.document.editor.project, before);
                    assert!(app.host.document.editor.undo.is_empty());
                    begin(&ctx, &mut app, model, ids[0], command);
                    key(&ctx, &mut app, model, Key::Enter);
                    assert!(
                        app.wall_insert.is_none(),
                        "{language:?} {model} {command:?}: {}",
                        app.host.document.editor.status
                    );
                    let result = &app.host.document.editor.project;
                    assert_eq!(
                        geometries(result),
                        geometries(&preview),
                        "committed 2D/3D result matches the reviewed geometric candidate"
                    );
                    assert_eq!(app.host.context().revision, revision + 1);
                    assert_eq!(app.host.document.editor.undo.len(), 1);
                    for id in &ids {
                        let original = spec(&before, *id);
                        let changed = spec(result, *id);
                        assert_eq!(changed.parameters, original.parameters);
                        assert_eq!(changed.bundle, original.bundle);
                        match command {
                            WallPetCommand::Drag => assert_eq!(
                                changed.position,
                                Point::new(original.position.x + 2., original.position.y + 3.)
                            ),
                            WallPetCommand::Rotate => {
                                assert!(
                                    changed.position.distance(Point::new(
                                        -original.position.y,
                                        original.position.x
                                    )) < 1e-10
                                );
                                assert!((changed.rotation_degrees - 90.).abs() < 1e-10);
                            }
                            WallPetCommand::Elevate => {
                                assert!((changed.bottom_offset - 1.85).abs() < 1e-12)
                            }
                            WallPetCommand::Multiply => assert_eq!(changed, original),
                            _ => unreachable!(),
                        }
                    }
                    assert_eq!(
                        result.elements.len(),
                        if command == WallPetCommand::Multiply {
                            6
                        } else {
                            2
                        }
                    );
                    let accepted = result.clone();
                    app.host.document.editor.undo();
                    assert_eq!(app.host.document.editor.project, before);
                    app.host.document.editor.redo();
                    assert_eq!(app.host.document.editor.project, accepted);
                }
            }
        }
    }

    #[test]
    fn object_pet_hover_preserves_rotation_stages_and_disabled_mirror_is_not_activated() {
        for model in [false, true] {
            let (ctx, mut app, ids) = fixture(UiLanguage::English, model);
            let before = app.host.document.editor.project.clone();
            begin(&ctx, &mut app, model, ids[0], WallPetCommand::Rotate);
            let stages = app.wall_insert.as_ref().unwrap().stages.clone();
            assert_eq!(stages.len(), 2);
            for command in OBJECT_COMMANDS {
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![Event::PointerMoved(icon(&ctx, command))],
                );
                let edit = app.wall_insert.as_ref().unwrap();
                assert_eq!(edit.command, WallPetCommand::Rotate);
                assert_eq!(edit.stages, stages);
                assert_eq!(app.host.document.editor.project, before);
            }
            assert!(
                !app.wall_insert
                    .as_ref()
                    .unwrap()
                    .command_enabled(WallPetCommand::Mirror)
            );
            tap(&ctx, &mut app, model, icon(&ctx, WallPetCommand::Mirror));
            assert_eq!(
                app.wall_insert.as_ref().unwrap().command,
                WallPetCommand::Rotate
            );
            assert_eq!(app.wall_insert.as_ref().unwrap().stages, stages);
            tap(&ctx, &mut app, model, icon(&ctx, WallPetCommand::Drag));
            assert_eq!(
                app.wall_insert.as_ref().unwrap().command,
                WallPetCommand::Drag
            );
            assert!(app.wall_insert.as_ref().unwrap().stages.is_empty());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }

    fn measure_object_drag() {
        let mut rows = Vec::new();
        for model in [false, true] {
            let (ctx, mut app, mut ids) = fixture(UiLanguage::English, model);
            if let Some(path) = std::env::var_os("OPENARCHI_GSM_EDIT_PROJECT") {
                app.host.document.editor =
                    Editor::from_stored_document(std::path::Path::new(&path)).unwrap();
                ids = app
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .filter(|e| matches!(e.shape, Shape::GsmObject { .. }))
                    .take(2)
                    .map(|e| e.id)
                    .collect();
                app.host.document.editor.set_tool(Tool::Select);
                app.host.document.editor.set_selection(ids.clone());
            }
            let mut changed = app
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == ids[0])
                .unwrap()
                .clone();
            changed.name.push_str(" QA unsaved");
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Apply {
                        request_id: storage::new_document_identity(),
                        commands: vec![crate::command::ModelCommand::UpdateElement {
                            element: changed,
                        }],
                    },
                )
                .unwrap();
            let root = std::env::temp_dir()
                .join(format!("oa-gsm-edit-{}", storage::new_document_identity()));
            app.initialize_recovery(&root);
            app.runtime_metrics = Some(runtime_metrics::RuntimeMetrics::for_test(
                root.join("metrics.json"),
            ));
            frame(&ctx, &mut app, model, vec![]);
            app.finish_recovery_write(true);
            let original = app.host.document.editor.project.clone();
            let history = app.host.document.editor.undo.len();
            let snapshot = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
            let bytes = std::fs::read(&snapshot).unwrap();
            app.start_object_pet(
                ids[0],
                Point::new(1., 1.),
                pos2(70., 70.),
                model.then_some(0.6),
                true,
            );
            let p = pos2(430., 350.);
            frame(
                &ctx,
                &mut app,
                model,
                vec![
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            let calls = crate::gsm::evaluation_calls();
            let writes = app.runtime_metrics.as_ref().unwrap().recovery_counts().0;
            let mut ms = Vec::new();
            for i in 0..10 {
                let t = Instant::now();
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![Event::PointerMoved(p + vec2(20. + i as f32 * 3., 10.))],
                );
                ms.push(t.elapsed().as_secs_f64() * 1000.);
            }
            let calls = crate::gsm::evaluation_calls() - calls;
            assert_eq!(
                calls, 0,
                "unchanged object geometry must not execute scripts each edit frame"
            );
            let writes = app.runtime_metrics.as_ref().unwrap().recovery_counts().0 - writes;
            ms.sort_by(f64::total_cmp);
            assert_eq!(app.host.document.editor.project, original);
            assert_eq!(app.host.document.editor.undo.len(), history);
            assert_eq!(std::fs::read(&snapshot).unwrap(), bytes);
            assert_eq!(writes, 0);
            key(&ctx, &mut app, model, Key::Escape);
            app.finish_recovery_write(true);
            assert!(app.wall_insert.is_none());
            assert_eq!(
                app.recovery_slot
                    .as_ref()
                    .unwrap()
                    .read()
                    .unwrap()
                    .unwrap()
                    .elements,
                original.elements
            );
            rows.push(serde_json::json!({"model":model,"frames":10,"cpu_p50_ms":ms[5],"cpu_max_ms":ms[9],"gdl_evaluations":calls,"recovery_writes_during_edit":writes,"cancel_preserves_model":true,"gpu_measured":false}));
            app.recovery_slot = None;
            drop(app.runtime_metrics.take());
            std::fs::remove_dir_all(root).unwrap();
        }
        println!(
            "GSM_EDIT_MEASUREMENT={}",
            serde_json::to_string(&rows).unwrap()
        );
        if let Some(path) = std::env::var_os("OPENARCHI_GSM_EDIT_OUTPUT") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .unwrap();
            f.write_all(&serde_json::to_vec_pretty(&rows).unwrap())
                .unwrap();
        }
    }
    #[test]
    fn object_drag_cpu_recovery_measurement() {
        measure_object_drag();
    }

    #[test]
    fn object_option_during_move_copies_with_stable_preview_and_single_history_bilingual() {
        let alt = Modifiers {
            alt: true,
            ..Modifiers::NONE
        };
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for model in [false, true] {
                let (ctx, mut app, ids) = fixture(language, model);
                let before = app.host.document.editor.project.clone();
                begin(&ctx, &mut app, model, ids[0], WallPetCommand::Drag);
                frame(&ctx, &mut app, model, vec![Event::ModifiersChanged(alt)]);
                assert!(app.wall_insert.as_ref().unwrap().copy_drag);
                let calls = crate::gsm::evaluation_calls();
                for i in 0..5 {
                    app.wall_insert.as_mut().unwrap().point = Point::new(3. + i as f64, 4.);
                    frame(&ctx, &mut app, model, vec![Event::ModifiersChanged(alt)]);
                }
                assert_eq!(
                    crate::gsm::evaluation_calls(),
                    calls,
                    "copy preview must reuse its new random geometry"
                );
                assert_eq!(app.host.document.editor.project, before);
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![Event::ModifiersChanged(Modifiers::NONE)],
                );
                assert!(!app.wall_insert.as_ref().unwrap().copy_drag);
                frame(&ctx, &mut app, model, vec![Event::ModifiersChanged(alt)]);
                let operation = app
                    .wall_insert
                    .as_ref()
                    .unwrap()
                    .operation(&before)
                    .unwrap()
                    .unwrap();
                let (expected, expected_ids) = reshape::candidate_in_document(
                    &before,
                    &operation,
                    app.host.document.editor.project_identity(),
                )
                .unwrap();
                let items = app
                    .wall_insert
                    .as_mut()
                    .unwrap()
                    .object_preview
                    .prepare(
                        &app.host.document.editor,
                        &ids,
                        &match &operation {
                            ReshapeCommand::SelectionEdit { command, .. } => command.clone(),
                            _ => unreachable!(),
                        },
                    )
                    .unwrap();
                for item in &items {
                    assert_eq!(
                        &item.element,
                        expected
                            .elements
                            .iter()
                            .find(|e| e.id == item.element.id)
                            .unwrap()
                    );
                    let Shape::GsmObject { spec } = &item.element.shape else {
                        unreachable!()
                    };
                    let exact = spec
                        .snapshot(item.element.id, expected.elevation(item.element.story))
                        .unwrap();
                    let normalize = |edges: Vec<[glam::DVec3; 2]>| {
                        edges
                            .into_iter()
                            .map(|e| {
                                let mut p = e.map(|p| {
                                    [
                                        (p.x * 1e7).round() as i64,
                                        (p.y * 1e7).round() as i64,
                                        (p.z * 1e7).round() as i64,
                                    ]
                                });
                                p.sort();
                                p
                            })
                            .collect::<std::collections::BTreeSet<_>>()
                    };
                    if model {
                        assert_eq!(normalize(item.edges(true)), normalize(exact.mesh.edges));
                    } else {
                        let normalize_xy = |edges: Vec<[glam::DVec3; 2]>| {
                            normalize(
                                edges
                                    .into_iter()
                                    .map(|e| e.map(|p| glam::DVec3::new(p.x, p.y, 0.)))
                                    .collect(),
                            )
                        };
                        assert_eq!(
                            normalize_xy(item.edges(false)),
                            normalize_xy(
                                exact
                                    .plan_lines
                                    .into_iter()
                                    .map(|e| e.map(|p| glam::DVec3::new(p.x, p.y, 0.)))
                                    .collect()
                            )
                        );
                    }
                }
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![
                        Event::ModifiersChanged(alt),
                        Event::Key {
                            key: Key::Enter,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: alt,
                        },
                    ],
                );
                assert!(app.wall_insert.is_none());
                assert_eq!(app.host.document.editor.project, expected);
                assert_eq!(app.host.document.editor.selection_ids(), expected_ids);
                assert_eq!(app.host.document.editor.undo.len(), 1);
                app.host.document.editor.undo();
                assert_eq!(app.host.document.editor.project, before);
                app.host.document.editor.redo();
                assert_eq!(app.host.document.editor.project, expected);
            }
        }
    }

    #[test]
    fn model_alt_drag_selected_object_copies_and_alt_click_still_picks_up() {
        fn model_frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(ui.ctx());
                    CentralPanel::default()
                        .frame(Frame::NONE)
                        .show(ui, |ui| app.model_view(ui));
                },
            );
            out.textures_delta.clear();
        }
        let alt = Modifiers {
            alt: true,
            ..Modifiers::NONE
        };
        for held_before_drag in [false, true] {
            let (ctx, mut app, ids) = fixture(UiLanguage::English, true);
            app.host.document.editor.set_selection(vec![ids[0]]);
            for _ in 0..3 {
                model_frame(&ctx, &mut app, vec![]);
            }
            let before = app.host.document.editor.project.clone();
            let g = app.host.document.editor.geometry_source(ids[0]).unwrap();
            let crate::derivation_cache::GeometrySource::GsmObject(g) = g.source.as_ref() else {
                unreachable!()
            };
            let r = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let p = g
                .mesh
                .triangles
                .iter()
                .map(|t| (t[0] + t[1] + t[2]) / 3.)
                .filter_map(|p| {
                    let n = app.camera.matrix(r.aspect_ratio().into()).project_point3(p);
                    let s = pos2((n.x as f32 + 1.) * 400., (1. - n.y as f32) * 300.);
                    (s.x > 330.
                        && r.shrink(20.).contains(s)
                        && app.selected_object_model_hit(r, s).is_some())
                    .then_some(s)
                })
                .next()
                .expect("visible selected object body outside parameters");
            let initial = if held_before_drag {
                alt
            } else {
                Modifiers::NONE
            };
            model_frame(
                &ctx,
                &mut app,
                vec![
                    Event::ModifiersChanged(initial),
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: initial,
                    },
                ],
            );
            model_frame(
                &ctx,
                &mut app,
                vec![Event::PointerMoved(p + vec2(20., 15.))],
            );
            assert!(
                app.wall_insert.as_ref().is_some_and(|e| e.object),
                "3D selected body must start object move"
            );
            model_frame(
                &ctx,
                &mut app,
                vec![
                    Event::ModifiersChanged(alt),
                    Event::PointerMoved(p + vec2(45., 25.)),
                ],
            );
            assert!(app.wall_insert.as_ref().unwrap().copy_drag);
            model_frame(
                &ctx,
                &mut app,
                vec![
                    Event::ModifiersChanged(alt),
                    Event::PointerButton {
                        pos: p + vec2(45., 25.),
                        button: PointerButton::Primary,
                        pressed: false,
                        modifiers: alt,
                    },
                ],
            );
            assert!(
                app.wall_insert.is_none(),
                "copy gesture did not confirm; status={}",
                app.host.document.editor.status
            );
            assert_eq!(
                app.host.document.editor.project.elements.len(),
                before.elements.len() + 1
            );
            for old in &before.elements {
                assert_eq!(
                    app.host
                        .document
                        .editor
                        .project
                        .elements
                        .iter()
                        .find(|e| e.id == old.id),
                    Some(old)
                );
            }
            assert_eq!(app.host.document.editor.undo.len(), 1);
            app.host.document.editor.undo();
            assert_eq!(app.host.document.editor.project, before);
            app.host.document.editor.set_selection(vec![ids[0]]);
            model_frame(
                &ctx,
                &mut app,
                vec![
                    Event::ModifiersChanged(alt),
                    Event::PointerMoved(p),
                    Event::PointerButton {
                        pos: p,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: alt,
                    },
                ],
            );
            model_frame(
                &ctx,
                &mut app,
                vec![Event::PointerButton {
                    pos: p,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: alt,
                }],
            );
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(
                app.host.document.editor.tool,
                Tool::Object,
                "Option click must preserve parameter pickup"
            );
        }
    }
    #[test]
    #[ignore = "explicit private GSM project and unused output required"]
    fn private_object_drag_cpu_recovery_measurement() {
        assert!(std::env::var_os("OPENARCHI_GSM_EDIT_PROJECT").is_some());
        assert!(std::env::var_os("OPENARCHI_GSM_EDIT_OUTPUT").is_some());
        measure_object_drag();
    }

    #[test]
    fn wall_curve_and_polyline_node_operations_remain_specific_before_whole_selection_fallback() {
        let (_ctx, mut app, _) = fixture(UiLanguage::English, false);
        let wall = app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 8.),
                end: Point::new(4., 8.),
                thickness: 0.2,
                height: 3.,
            },
        );
        let polyline = app.host.document.editor.project.add(
            0,
            Material::Concrete,
            Shape::Polyline {
                points: vec![
                    Point::new(0., 12.),
                    Point::new(4., 12.),
                    Point::new(4., 14.),
                ],
                arcs: vec![],
            },
        );
        app.host.document.editor.set_selection(vec![wall]);
        app.open_wall_edit(wall, None, pos2(60., 60.));
        app.start_wall_pet(WallPetCommand::Curve);
        let edit = app.wall_insert.as_mut().unwrap();
        assert!(!edit.object);
        edit.point = Point::new(2., 9.);
        let operation = edit
            .operation(&app.host.document.editor.project)
            .unwrap()
            .unwrap();
        assert!(!matches!(operation, ReshapeCommand::SelectionEdit { .. }));
        let curved = reshape::candidate(&app.host.document.editor.project, &operation)
            .unwrap()
            .0;
        assert!(
            curved
                .elements
                .iter()
                .find(|e| e.id == wall)
                .unwrap()
                .wall_contour
                .is_some()
        );
        app.wall_insert = None;
        app.host.document.editor.set_selection(vec![polyline]);
        app.start_polyline_pet(
            polyline,
            Some(1),
            None,
            pos2(60., 60.),
            Point::new(4., 12.),
            false,
        );
        let edit = app.wall_insert.as_mut().unwrap();
        assert!(!edit.object);
        assert_eq!(edit.command, WallPetCommand::MoveNode);
        edit.point = Point::new(5., 13.);
        let operation = edit
            .operation(&app.host.document.editor.project)
            .unwrap()
            .unwrap();
        assert!(matches!(operation, ReshapeCommand::Polyline { .. }));
        let changed = reshape::candidate(&app.host.document.editor.project, &operation)
            .unwrap()
            .0;
        let Shape::Polyline { points, .. } = &changed
            .elements
            .iter()
            .find(|e| e.id == polyline)
            .unwrap()
            .shape
        else {
            panic!()
        };
        assert_eq!(
            points,
            &vec![
                Point::new(0., 12.),
                Point::new(5., 13.),
                Point::new(4., 14.)
            ]
        );
        assert_eq!(
            changed.elements.iter().find(|e| e.id == wall),
            app.host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == wall)
        );
    }
}
