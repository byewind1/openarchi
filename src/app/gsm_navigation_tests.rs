use super::*;
use std::sync::Arc;

pub(super) fn fixture() -> AtelierApp {
    let mut app = AtelierApp::from_renderer(None, "GSM viewport measurement".into());
    app.language = UiLanguage::English;
    if let Some(path) = std::env::var_os("OPENARCHI_GSM_NAV_PROJECT") {
        app.host.document.editor =
            Editor::from_stored_document(std::path::Path::new(&path)).unwrap();
    } else {
        let definition = crate::gsm::parse_xml("Authored navigation object", r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000081"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[FOR i=1 TO 12
BLOCK A,1,0.1
ADDZ 0.12
NEXT i]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,1
HOTSPOT2 0,0]]></Script_2D></Symbol>"#).unwrap();
        let bundle = Arc::new(
            crate::gsm::instance::Bundle::new(
                definition,
                Default::default(),
                crate::gsm::source::SourceIdentity {
                    path: "authored-navigation.gsm".into(),
                    sha256: "authored".into(),
                    converter_path: "unused".into(),
                    converter_sha256: "unused".into(),
                    container: None,
                },
            )
            .unwrap(),
        );
        let mut project = Project::default();
        for i in 0..4 {
            project.add(
                0,
                Material::Timber,
                Shape::GsmObject {
                    spec: Box::new(crate::gsm::instance::Instance {
                        material_bindings: Default::default(),
                        bundle: bundle.clone(),
                        parameters: Default::default(),
                        position: Point::new(i as f64 * 3., 0.),
                        random_seed: i + 1,
                        rotation_degrees: 0.,
                        bottom_offset: 0.,
                    }),
                },
            );
        }
        app.host.document.editor = Editor::new(project);
    }
    let id = app
        .host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| matches!(e.shape, Shape::GsmObject { .. }))
        .expect("GSM fixture")
        .id;
    app.host.document.editor.story = app
        .host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
        .story;
    // A real committed unsaved change: recovery stays enabled throughout.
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
    element.name.push_str(" QA unsaved");
    app.host
        .dispatch(
            app.host.context(),
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::UpdateElement { element }],
            },
        )
        .unwrap();
    app.host.document.editor.set_selection(vec![id]);
    app
}

pub(super) fn frame(
    ctx: &Context,
    app: &mut AtelierApp,
    model: bool,
    events: Vec<Event>,
    time: f64,
) -> (f64, f64, bool) {
    let started = Instant::now();
    let mut output = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
            focused: true,
            events,
            time: Some(time),
            ..Default::default()
        },
        |ui| {
            app.shortcuts(ui.ctx());
            CentralPanel::default().show(ui, |ui| {
                if model {
                    app.model_view(ui)
                } else {
                    app.plan(ui)
                }
            });
            app.autosave_recovery(ui.ctx());
        },
    );
    let cpu = started.elapsed().as_secs_f64() * 1000.;
    output.textures_delta.clear();
    let tess = Instant::now();
    let _ = ctx.tessellate(output.shapes, output.pixels_per_point);
    (
        cpu,
        tess.elapsed().as_secs_f64() * 1000.,
        app.recovery_write.is_some(),
    )
}

fn measure() {
    let mut rows = Vec::new();
    for model in [false, true] {
        for object_tool in [false, true] {
            let ctx = Context::default();
            AtelierApp::style(&ctx);
            let mut app = fixture();
            app.view = if model { View::Model } else { View::Plan };
            app.plan_center = Point::new(4., 2.);
            app.plan_scale = 40.;
            app.persist_trace_state(true);
            app.camera.target = glam::DVec3::new(4., 2., 0.5);
            app.camera.span = 20.;
            if object_tool {
                let id = app.host.document.editor.selected.unwrap();
                assert!(app.gsm_pick_up(id));
            } else {
                app.host.document.editor.set_tool(Tool::Select);
            }
            let root = std::env::temp_dir()
                .join(format!("oa-gsm-nav-{}", storage::new_document_identity()));
            app.initialize_recovery(&root);
            app.runtime_metrics = Some(runtime_metrics::RuntimeMetrics::for_test(
                root.join("metrics.json"),
            ));
            assert!(app.recovery_slot.is_some() && !app.recovery_open);
            let mut time = 1.;
            for _ in 0..3 {
                frame(&ctx, &mut app, model, vec![], time);
                time += 0.02;
            }
            app.finish_recovery_write(true);
            let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
            let original_project = app.host.document.editor.project.clone();
            let history = app.host.document.editor.undo.len();
            for mode in ["hover", "pan", "wheel"] {
                let p = pos2(700., 550.);
                if mode == "pan" {
                    frame(
                        &ctx,
                        &mut app,
                        model,
                        vec![
                            Event::PointerMoved(p),
                            Event::PointerButton {
                                pos: p,
                                button: PointerButton::Secondary,
                                pressed: true,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                        time,
                    );
                    time += 0.02;
                }
                let before = crate::gsm::evaluation_calls();
                let original = std::fs::read(&path).unwrap();
                let write_before = app.runtime_metrics.as_ref().unwrap().recovery_counts().0;
                let mut ms = Vec::new();
                let mut tess = Vec::new();
                let mut writes = 0;
                for i in 0..10 {
                    let mut events = vec![Event::PointerMoved(p + vec2(i as f32 * 2., i as f32))];
                    if mode == "wheel" {
                        events.push(Event::MouseWheel {
                            unit: MouseWheelUnit::Point,
                            phase: TouchPhase::Move,
                            delta: vec2(0., 3.),
                            modifiers: Modifiers::NONE,
                        });
                    }
                    let (a, b, w) = frame(&ctx, &mut app, model, events, time);
                    time += 0.02;
                    ms.push(a);
                    tess.push(b);
                    writes += usize::from(w);
                }
                let calls = crate::gsm::evaluation_calls() - before;
                assert_eq!(
                    calls, 0,
                    "unchanged pointer frame executed GDL: model={model}, tool={object_tool}, mode={mode}"
                );
                let writes_started =
                    app.runtime_metrics.as_ref().unwrap().recovery_counts().0 - write_before;
                ms.sort_by(f64::total_cmp);
                tess.sort_by(f64::total_cmp);
                assert_eq!(
                    writes, 0,
                    "{model}/{object_tool}/{mode} writes during input"
                );
                assert_eq!(std::fs::read(&path).unwrap(), original);
                assert_eq!(writes_started, 0, "new recovery started during input");
                if mode == "pan" {
                    frame(
                        &ctx,
                        &mut app,
                        model,
                        vec![Event::PointerButton {
                            pos: p + vec2(18., 9.),
                            button: PointerButton::Secondary,
                            pressed: false,
                            modifiers: Modifiers::NONE,
                        }],
                        time,
                    );
                    time += 0.02;
                }
                for _ in 0..20 {
                    frame(&ctx, &mut app, model, vec![], time);
                    time += 0.05;
                }
                app.finish_recovery_write(true);
                assert_eq!(
                    app.host.document.editor.project.elements,
                    original_project.elements
                );
                assert_eq!(app.host.document.editor.undo.len(), history);
                let recovered = app.recovery_slot.as_ref().unwrap().read().unwrap().unwrap();
                assert_eq!(recovered.elements, original_project.elements);
                assert_eq!(recovered.trace, app.host.document.editor.project.trace);
                let after_release =
                    app.runtime_metrics.as_ref().unwrap().recovery_counts().0 - write_before;
                rows.push(serde_json::json!({"model":model,"object_tool":object_tool,"mode":mode,"frames":10,"cpu_p50_ms":ms[5],"cpu_max_ms":ms[9],"tessellation_p50_ms":tess[5],"gdl_evaluations":calls,"recovery_writes_during_input":writes_started,"recovery_writes_after_release":after_release,"saved_model_preserved":true,"gpu_measured":false}));
            }
            app.recovery_slot = None;
            drop(app.runtime_metrics.take());
            std::fs::remove_dir_all(root).unwrap();
        }
    }
    println!(
        "GSM_NAVIGATION_MEASUREMENT={}",
        serde_json::to_string(&rows).unwrap()
    );
    if let Some(output) = std::env::var_os("OPENARCHI_GSM_NAV_OUTPUT") {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(output)
            .unwrap();
        file.write_all(&serde_json::to_vec_pretty(&rows).unwrap())
            .unwrap();
    }
}

#[test]
fn gsm_navigation_recovery_and_evaluation_measurement() {
    measure();
}

#[test]
#[ignore = "explicit private saved GSM project and unused output required"]
fn private_gsm_navigation_recovery_measurement() {
    assert!(std::env::var_os("OPENARCHI_GSM_NAV_PROJECT").is_some());
    assert!(std::env::var_os("OPENARCHI_GSM_NAV_OUTPUT").is_some());
    measure();
}

#[test]
fn gsm_pointer_cache_preserves_snap_hover_and_invalidates_parameters_seed_transform_and_history() {
    use crate::derivation_cache::GeometrySource;
    let definition=crate::gsm::parse_xml("Authored random cache probe",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000082"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A*(0.75+rnd(0.25)),1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A*(0.75+rnd(0.25)),1
HOTSPOT2 0,0]]></Script_2D></Symbol>"#).unwrap();
    let bundle = Arc::new(
        crate::gsm::instance::Bundle::new(
            definition,
            Default::default(),
            crate::gsm::source::SourceIdentity {
                path: "authored-cache.gsm".into(),
                sha256: "authored".into(),
                converter_path: "unused".into(),
                converter_sha256: "unused".into(),
                container: None,
            },
        )
        .unwrap(),
    );
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(crate::gsm::instance::Instance {
                material_bindings: Default::default(),
                bundle,
                parameters: Default::default(),
                position: Point::new(1., 2.),
                random_seed: 41,
                rotation_degrees: 0.,
                bottom_offset: 0.,
            }),
        },
    );
    let mut editor = Editor::new(project);
    let p = Point::new(1.001, 2.001);
    let expected = geometry::snap(&editor.project, 0, p, 0.1, true);
    let hover = geometry::plan_hover_kind(&editor.project, 0, p, 0.1, 0.05);
    let settings = editor.project.guide_settings.clone();
    let guide = crate::guides::snap_candidates(&editor.project, 0, p, 0.1, &settings);
    let first = editor.geometry_source(id).unwrap();
    let calls = crate::gsm::evaluation_calls();
    for _ in 0..8 {
        let batch = editor.gsm_plan_batch().unwrap();
        assert_eq!(editor.snap_plan(p, 0.1, true), expected);
        assert_eq!(editor.guide_snap_candidates(p, 0.1, &settings), guide);
        assert_eq!(
            geometry::plan_hover_kind_with_batch(&editor.project, 0, p, 0.1, 0.05, &batch),
            hover
        );
    }
    assert_eq!(crate::gsm::evaluation_calls(), calls);
    let mut previous = first.clone();
    for change in 0..6 {
        if change == 4 {
            editor.project.stories[0].elevation += 0.5;
        } else {
            let Shape::GsmObject { spec } = &mut editor.project.elements[0].shape else {
                unreachable!()
            };
            match change {
                0 => {
                    spec.parameters.insert("a".into(), 3.);
                }
                1 => spec.random_seed = 73,
                2 => spec.position.x += 5.,
                3 => {
                    spec.rotation_degrees = 37.;
                    spec.bottom_offset = 0.8;
                }
                5 => {
                    let mut definition = spec.bundle.definition().clone();
                    definition.name.push_str(" revision");
                    definition.xml_sha256.push('1');
                    spec.bundle = Arc::new(
                        crate::gsm::instance::Bundle::new(
                            definition,
                            spec.bundle.macros().clone(),
                            spec.bundle.source().clone(),
                        )
                        .unwrap(),
                    );
                }
                _ => unreachable!(),
            }
        }
        let next = editor.geometry_source(id).unwrap();
        assert!(
            !Arc::ptr_eq(&previous.source, &next.source),
            "change {change} did not invalidate"
        );
        if change == 1 {
            let (GeometrySource::GsmObject(a), GeometrySource::GsmObject(b)) =
                (previous.source.as_ref(), next.source.as_ref())
            else {
                unreachable!()
            };
            assert_ne!(
                a.bounds, b.bounds,
                "seed must change actual random geometry"
            );
        }
        previous = next;
    }
    let original = editor.project.clone();
    let mut changed = original.elements[0].clone();
    let Shape::GsmObject { spec } = &mut changed.shape else {
        unreachable!()
    };
    spec.parameters.insert("a".into(), 5.);
    editor
        .apply(crate::command::ModelCommand::UpdateElement { element: changed })
        .unwrap();
    let updated = editor.geometry_source(id).unwrap();
    editor.undo();
    let undone = editor.geometry_source(id).unwrap();
    assert_eq!(undone.source, previous.source);
    editor.redo();
    assert_eq!(editor.geometry_source(id).unwrap().source, updated.source);
    // A failed script evaluation is retained in the existing cache as well.
    let Shape::GsmObject { spec } = &mut editor.project.elements[0].shape else {
        unreachable!()
    };
    spec.parameters.insert("unknown_parameter".into(), 1.);
    assert!(editor.geometry_source(id).is_err());
    let calls = crate::gsm::evaluation_calls();
    for _ in 0..4 {
        editor.snap_plan(p, 0.1, true);
        editor.guide_snap_candidates(p, 0.1, &settings);
    }
    assert_eq!(
        crate::gsm::evaluation_calls(),
        calls,
        "failed objects must not execute each hover"
    );
}
