//! Shared-canvas audit. Authored data; recovery is enabled, GPU is not measured.
use super::*;

fn fixture() -> (Context, AtelierApp, Vec<(Tool, u64)>) {
    let mut app = super::gsm_navigation_tests::fixture();
    app.language = UiLanguage::English;
    let e = &mut app.host.document.editor;
    let mut ids = vec![(
        Tool::Object,
        e.project
            .elements
            .iter()
            .find(|e| matches!(e.shape, Shape::GsmObject { .. }))
            .unwrap()
            .id,
    )];
    let wall = e
        .place_wall_segments(vec![(Point::new(0., 10.), Point::new(10., 10.))])
        .unwrap()[0];
    ids.push((Tool::Wall, wall));
    for (tool, kind, station) in [
        (Tool::Door, OpeningKind::Door, 2.),
        (Tool::Window, OpeningKind::Window, 7.),
    ] {
        ids.push((
            tool,
            e.place_opening_on_wall(kind, wall, station, kind.defaults())
                .unwrap(),
        ));
    }
    ids.push((Tool::Column, e.place_column(Point::new(14., 2.)).unwrap()));
    ids.push((
        Tool::Beam,
        e.place_beam(Point::new(12., 4.), Point::new(17., 4.))
            .unwrap(),
    ));
    ids.push((
        Tool::Stair,
        e.place_stair(crate::stairs::StairSpec::default()).unwrap(),
    ));
    ids.push((
        Tool::Slab,
        e.place_slab_contour(crate::model::SlabContour {
            points: vec![
                Point::new(12., 6.),
                Point::new(17., 6.),
                Point::new(17., 9.),
                Point::new(12., 9.),
            ],
            ..Default::default()
        })
        .unwrap(),
    ));
    ids.push((
        Tool::Roof,
        e.place_roof(crate::roof::RoofSpec {
            contour: None,
            pivot_start: Point::new(0., 15.),
            pivot_end: Point::new(6., 15.),
            rise_left: true,
            min: Point::new(0., 15.),
            max: Point::new(6., 20.),
            pitch: 20.,
            thickness: 0.2,
            pivot_offset: 3.,
        })
        .unwrap(),
    ));
    ids.push((
        Tool::Polyline,
        e.place_polyline(
            vec![
                Point::new(12., 12.),
                Point::new(18., 12.),
                Point::new(18., 14.),
            ],
            vec![],
        )
        .unwrap(),
    ));
    let outline = vec![
        Point::new(20., 0.),
        Point::new(24., 0.),
        Point::new(24., 4.),
        Point::new(20., 4.),
    ];
    ids.push((
        Tool::Zone,
        e.place_zone(e.zone_candidate(outline.clone())).unwrap(),
    ));
    ids.push((
        Tool::ConceptMass,
        e.place_concept_mass(crate::concept_mass::ConceptMassSpec {
            outline: vec![
                Point::new(20., 6.),
                Point::new(24., 6.),
                Point::new(24., 10.),
                Point::new(20., 10.),
            ],
            height: 3.,
            ..Default::default()
        })
        .unwrap(),
    ));
    e.project.validate().unwrap();
    e.set_selection(vec![]);
    app.plan_center = Point::new(8., 6.);
    app.plan_scale = 24.;
    app.camera.target = glam::DVec3::new(8., 6., 1.);
    app.camera.span = 30.;
    let root = std::env::temp_dir().join(format!(
        "oa-all-tool-preview-{}",
        storage::new_document_identity()
    ));
    app.initialize_recovery(&root);
    app.runtime_metrics = Some(runtime_metrics::RuntimeMetrics::for_test(
        root.join("metrics.json"),
    ));
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    app.host.document.editor.set_tool(Tool::Select);
    app.view = View::Plan;
    for n in 0..3 {
        frame(&ctx, &mut app, false, vec![], 0.1 + n as f64 * 0.02);
    }
    app.finish_recovery_write(true);
    (ctx, app, ids)
}
fn frame(ctx: &Context, app: &mut AtelierApp, model: bool, events: Vec<Event>, time: f64) -> f64 {
    super::gsm_navigation_tests::frame(ctx, app, model, events, time).0
}
fn measure(
    mut app: AtelierApp,
    ctx: Context,
    model: bool,
    label: String,
    rows: &mut Vec<serde_json::Value>,
) {
    app.view = if model { View::Model } else { View::Plan };
    let p = pos2(720., 480.);
    for n in 0..3 {
        frame(
            &ctx,
            &mut app,
            model,
            vec![Event::PointerMoved(p)],
            1. + n as f64 * 0.02,
        );
    }
    app.finish_recovery_write(true);
    let before = app.host.document.editor.project.clone();
    let history = app.host.document.editor.undo.len();
    let revision = app.host.document.editor.revision;
    let path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let bytes = std::fs::read(&path).unwrap();
    let calls = crate::gsm::evaluation_calls();
    let writes = app.runtime_metrics.as_ref().unwrap().recovery_counts().0;
    let mut ms = vec![];
    for n in 0..10 {
        ms.push(frame(
            &ctx,
            &mut app,
            model,
            vec![Event::PointerMoved(p + vec2(n as f32 * 2., n as f32))],
            2. + n as f64 * 0.02,
        ));
    }
    let calls = crate::gsm::evaluation_calls() - calls;
    if label.starts_with("move/") || label.starts_with("copy/") {
        assert!(
            app.pointer_drag.is_some(),
            "{label}: preview was cancelled unexpectedly"
        );
        assert!(
            app.host
                .document
                .editor
                .status
                .contains("Enter Drag-to Point"),
            "{label}: {}",
            app.host.document.editor.status
        );
    }
    let writes = app.runtime_metrics.as_ref().unwrap().recovery_counts().0 - writes;
    assert!(
        app.host.document.editor.project == before,
        "{label}: model changed"
    );
    assert_eq!(app.host.document.editor.undo.len(), history, "{label}");
    assert_eq!(app.host.document.editor.revision, revision, "{label}");
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "{label}");
    assert_eq!(writes, 0, "{label}");
    ms.sort_by(f64::total_cmp);
    rows.push(serde_json::json!({"path":label,"model":model,"frames":10,"cpu_p50_ms":ms[5],"gdl_evaluations":calls,"recovery_writes":writes,"model_unchanged":true,"gpu_measured":false}));
    {
        assert_eq!(
            calls, 0,
            "{label}: unchanged GDL must not run per pointer frame"
        );
    }
    app.pointer_drag = None;
    app.host.document.editor.set_tool(Tool::Select);
    app.finish_recovery_write(true);
    let mut recovered = app.recovery_slot.as_ref().unwrap().read().unwrap().unwrap();
    // Portable recovery snapshots intentionally relocate immutable page assets.
    // Verify both copies by hash before normalizing only their paths; every
    // other model/header/asset field must still be identical.
    assert_eq!(recovered.drawings.pages.len(), before.drawings.pages.len());
    for page in &mut recovered.drawings.pages {
        let original = before
            .drawings
            .pages
            .iter()
            .find(|p| p.id == page.id)
            .unwrap();
        if page.path != original.path {
            assert_eq!(page.sha256, original.sha256);
            assert_eq!(
                crate::gsm::source::file_hash(&page.path, 1024 * 1024 * 1024).unwrap(),
                original.sha256
            );
            assert_eq!(
                crate::gsm::source::file_hash(&original.path, 1024 * 1024 * 1024).unwrap(),
                original.sha256
            );
            page.path = original.path.clone();
        }
    }
    assert!(
        recovered == before,
        "recovery differs beyond verified immutable asset relocation"
    );
}
#[test]
fn all_creation_and_common_drag_preview_audit_with_recovery() {
    let mut rows = vec![];
    for tool in [
        Tool::Wall,
        Tool::Slab,
        Tool::Roof,
        Tool::Beam,
        Tool::Column,
        Tool::Stair,
        Tool::Polyline,
        Tool::Door,
        Tool::Window,
        Tool::Zone,
        Tool::ConceptMass,
        Tool::Object,
        Tool::Select,
        Tool::Marquee,
    ] {
        let (ctx, mut app, ids) = fixture();
        if tool == Tool::Object {
            assert!(app.gsm_pick_up(ids[0].1));
        } else {
            let e = &mut app.host.document.editor;
            e.set_tool(tool);
            match tool {
                Tool::Roof => {
                    e.click(Point::new(25., 15.), 0.);
                    e.click(Point::new(31., 15.), 0.);
                    e.click(Point::new(26., 18.), 0.);
                }
                Tool::Column | Tool::Door | Tool::Window | Tool::Select | Tool::Marquee => {}
                Tool::Object => unreachable!(),
                Tool::Wall
                | Tool::Slab
                | Tool::Beam
                | Tool::Stair
                | Tool::Polyline
                | Tool::Zone
                | Tool::ConceptMass => {
                    e.anchor = Some(Point::new(25., 15.));
                }
            }
        }
        measure(app, ctx, false, format!("create/{tool:?}"), &mut rows);
    }
    for model in [false, true] {
        for index in 0..12 {
            for copy in [false, true] {
                let (ctx, mut app, ids) = fixture();
                let (tool, id) = ids[index];
                // Openings move with their host; an isolated hosted copy is forbidden.
                let targets = if matches!(tool, Tool::Door | Tool::Window) {
                    vec![ids.iter().find(|(t, _)| *t == Tool::Wall).unwrap().1, id]
                } else {
                    vec![id]
                };
                app.view = if model { View::Model } else { View::Plan };
                app.host.document.editor.set_tool(Tool::Select);
                app.host.document.editor.set_selection(targets);
                app.start_direct_pointer_drag(Point::new(0., 0.));
                if copy {
                    frame(
                        &ctx,
                        &mut app,
                        model,
                        vec![
                            Event::PointerMoved(pos2(720., 480.)),
                            Event::ModifiersChanged(Modifiers::ALT),
                        ],
                        0.5,
                    );
                }
                measure(
                    app,
                    ctx,
                    model,
                    format!("{}/{tool:?}", if copy { "copy" } else { "move" }),
                    &mut rows,
                );
            }
        }
    }
    let (ctx, mut app, _) = fixture();
    app.show_marquee_3d = true;
    app.host.document.editor.marquee = crate::editor::MarqueeArea::new(
        vec![
            Point::new(-50., -50.),
            Point::new(50., -50.),
            Point::new(50., 50.),
            Point::new(-50., 50.),
        ],
        crate::editor::MarqueeScope::CurrentStory,
        0,
    );
    measure(app, ctx, true, "view/3d_marquee".into(), &mut rows);
    use crate::drafting::{DraftingGeometry as D, DraftingSpec};
    for (label, geometry) in [
        (
            "path",
            D::Path {
                points: vec![Point::new(25., 15.), Point::new(28., 15.)],
                arcs: vec![],
            },
        ),
        (
            "fill",
            D::Fill {
                rings: vec![vec![
                    Point::new(25., 15.),
                    Point::new(28., 15.),
                    Point::new(28., 18.),
                    Point::new(25., 18.),
                ]],
            },
        ),
        (
            "text",
            D::Text {
                position: Point::new(25., 15.),
                text: "Authored QA".into(),
                height: 0.6,
                angle_degrees: 0.,
                width_factor: 1.,
            },
        ),
        (
            "point",
            D::Point {
                position: Point::new(25., 15.),
            },
        ),
    ] {
        let (ctx, mut app, _) = fixture();
        let e = &mut app.host.document.editor;
        let element = e.creation_candidate(
            Material::Plaster,
            crate::layers::ElementLayer(crate::layers::ARCHICAD_LAYER),
            Shape::Drafting {
                spec: DraftingSpec {
                    geometry,
                    style: Default::default(),
                    source_identity: None,
                },
            },
        );
        let id = element.id;
        e.apply(crate::command::ModelCommand::AddElement { element })
            .unwrap();
        app.activate_drafting_pickup(id);
        assert!(app.drafting_selection_type().is_some());
        measure(
            app,
            ctx,
            false,
            format!("create/drafting_{label}"),
            &mut rows,
        );
    }
    println!(
        "ALL_TOOL_PREVIEW_AUDIT={}",
        serde_json::to_string(&rows).unwrap()
    );
    if let Some(path) = std::env::var_os("OPENARCHI_PREVIEW_AUDIT_OUTPUT") {
        let path = std::path::PathBuf::from(path);
        assert!(!path.exists());
        std::fs::write(path, serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
    }
}

#[test]
fn preview_sources_match_fresh_geometry_and_recover_from_invalid_placement() {
    use crate::derivation_cache::GeometrySource;
    let (_, mut app, ids) = fixture();
    let id = ids[0].1;
    let mut p = app.host.document.editor.project.clone();
    // Out-of-range world placement must not become an error cached by local inputs.
    let Shape::GsmObject { spec } = &mut p.elements.iter_mut().find(|e| e.id == id).unwrap().shape
    else {
        unreachable!()
    };
    spec.position.x = crate::precision::LOCAL_COORDINATE_LIMIT_M - 0.1;
    assert!(
        app.host
            .document
            .editor
            .validate_preview_geometry(&p)
            .is_err()
    );
    let after_bad = crate::gsm::evaluation_calls();
    let Shape::GsmObject { spec } = &mut p.elements.iter_mut().find(|e| e.id == id).unwrap().shape
    else {
        unreachable!()
    };
    spec.position.x = 0.;
    app.host
        .document
        .editor
        .validate_preview_geometry(&p)
        .unwrap();
    assert_eq!(crate::gsm::evaluation_calls(), after_bad);
    for step in 0..9 {
        let Shape::GsmObject { spec } =
            &mut p.elements.iter_mut().find(|e| e.id == id).unwrap().shape
        else {
            unreachable!()
        };
        match step {
            0 => {
                spec.position = Point::new(3., 4.);
                spec.rotation_degrees = 37.;
                spec.bottom_offset = 0.4;
            }
            1 => {
                spec.parameters.insert("a".into(), 4.);
            }
            2 => {
                spec.random_seed += 1;
            }
            3 => {
                let mut library = spec.bundle.macros().clone();
                library.insert("unused_dep".into(), spec.bundle.definition().clone());
                spec.bundle = std::sync::Arc::new(
                    crate::gsm::instance::Bundle::new(
                        spec.bundle.definition().clone(),
                        library,
                        spec.bundle.source().clone(),
                    )
                    .unwrap(),
                );
            }
            4 => {
                let mut d = spec.bundle.definition().clone();
                d.name.push_str(" changed");
                spec.bundle = std::sync::Arc::new(
                    crate::gsm::instance::Bundle::new(
                        d,
                        spec.bundle.macros().clone(),
                        spec.bundle.source().clone(),
                    )
                    .unwrap(),
                );
            }
            5 => {
                spec.parameters.insert("unknown".into(), 1.);
            }
            6 => {
                spec.parameters.remove("unknown");
                spec.parameters.insert("a".into(), 2.);
            }
            7 => {
                spec.bottom_offset = 1.5;
            }
            8 => {
                p.stories[0].elevation += 1.;
            }
            _ => unreachable!(),
        }
        let count = crate::gsm::evaluation_calls();
        let cached = app
            .host
            .document
            .editor
            .with_preview_geometry_read(&p, |read| read.source(id))
            .unwrap();
        let delta = crate::gsm::evaluation_calls() - count;
        if matches!(step, 0 | 7 | 8) {
            assert_eq!(delta, 0);
        } else {
            assert!(delta > 0, "input change step {step} was not reevaluated");
        }
        let e = p.elements.iter().find(|e| e.id == id).unwrap();
        let fresh = crate::gsm::instance::derive(e, p.elevation(e.story));
        match (cached, fresh) {
            (Ok(cached), Ok(fresh)) => {
                let GeometrySource::GsmObject(g) = cached.source.as_ref() else {
                    unreachable!()
                };
                assert_eq!(g, &fresh);
            }
            (Err(cached), Err(fresh)) => assert_eq!(cached, fresh),
            _ => panic!("cached and fresh disagree at step {step}"),
        }
    }
    let original = app.host.document.editor.project.clone();
    app.host.document.editor.set_selection(vec![id]);
    let command = crate::editing::EditCommand::Transform {
        offset: Point::new(2., 3.),
        origin: Point::default(),
        angle: 20.,
        scale: 1.,
        mirror: false,
        copies: 1,
    };
    let (preview, created) = app
        .host
        .document
        .editor
        .preview_edit(&[id], &command)
        .unwrap();
    assert_eq!(app.host.document.editor.project, original);
    app.host.document.editor.edit(command).unwrap();
    assert_eq!(app.host.document.editor.project, preview);
    assert_eq!(app.host.document.editor.selection_ids(), created);
    assert!(app.host.document.editor.preview_geometry.borrow().is_none());
    app.host.document.editor.undo();
    assert_eq!(app.host.document.editor.project, original);
    app.host.document.editor.redo();
    assert_eq!(app.host.document.editor.project, preview);
    let text = serde_json::to_string(&preview).unwrap();
    let reopened: Project = serde_json::from_str(&text).unwrap();
    reopened.validate().unwrap();
    assert_eq!(reopened, preview);
}

#[test]
fn mixed_previews_and_cpu_scene_reuse_unchanged_gdl_and_keep_full_validation() {
    use crate::{editing::EditCommand, reshape::ReshapeCommand};
    let (_, mut app, ids) = fixture();
    let id = ids[0].1;
    let wall = ids.iter().find(|(t, _)| *t == Tool::Wall).unwrap().1;
    let targets = vec![id, wall];
    let baseline = app.host.document.editor.project.clone();
    let mut last = None;
    for i in 0..12 {
        let c = EditCommand::Transform {
            offset: Point::new(1. + i as f64 * 0.1, 0.5),
            origin: Point::default(),
            angle: 0.,
            scale: 1.,
            mirror: false,
            copies: 1,
        };
        let before = crate::gsm::evaluation_calls();
        let (p, selected) = app.host.document.editor.preview_edit(&targets, &c).unwrap();
        let view = crate::render::SceneView {
            selected: &selected,
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        let scene = app
            .host
            .document
            .editor
            .with_preview_geometry_read(&p, |read| {
                crate::render::prepare_scene(&p, view, Some(read))
            })
            .unwrap();
        if i > 0 {
            assert_eq!(
                crate::gsm::evaluation_calls(),
                before,
                "unchanged local geometry was reexecuted in mixed preview or scene"
            );
        }
        let paths = app
            .host
            .document
            .editor
            .preview_plan_paths(&p, &selected, 0)
            .unwrap();
        assert!(!paths.is_empty());
        let fresh = crate::render::prepare_scene(&p, view, None);
        assert_eq!(scene.content_fingerprint(), fresh.content_fingerprint());
        let command = ReshapeCommand::SelectionEdit {
            ids: targets.clone(),
            command: c,
        };
        let reference = crate::reshape::candidate_in_document(
            &baseline,
            &command,
            app.host.document.editor.project_identity(),
        )
        .unwrap();
        let shared = app.host.document.editor.preview_reshape(&command).unwrap();
        assert_eq!(shared, reference);
        last = Some(p);
    }
    assert_eq!(app.host.document.editor.project, baseline);
    let mut invalid = last.unwrap();
    invalid.elements[1].id = invalid.elements[0].id;
    assert!(invalid.validate().is_err());
    assert!(
        app.host
            .document
            .editor
            .validate_preview_geometry(&invalid)
            .is_err()
    );
    let mut invalid = baseline.clone();
    let Shape::GsmObject { spec } = &mut invalid
        .elements
        .iter_mut()
        .find(|e| e.id == id)
        .unwrap()
        .shape
    else {
        unreachable!()
    };
    let mut definition = spec.bundle.definition().clone();
    definition.placeable = false;
    spec.bundle = std::sync::Arc::new(
        crate::gsm::instance::Bundle::new(
            definition,
            spec.bundle.macros().clone(),
            spec.bundle.source().clone(),
        )
        .unwrap(),
    );
    assert!(invalid.validate().is_err());
    assert!(
        app.host
            .document
            .editor
            .validate_preview_geometry(&invalid)
            .is_err()
    );
    app.host
        .document
        .editor
        .project
        .edit_state
        .locked
        .insert(wall);
    let c = EditCommand::Transform {
        offset: Point::new(1., 0.),
        origin: Point::default(),
        angle: 0.,
        scale: 1.,
        mirror: false,
        copies: 0,
    };
    assert!(app.host.document.editor.preview_edit(&targets, &c).is_err());
    app.host.document.editor.clear_preview_geometry();
    assert!(app.host.document.editor.preview_geometry.borrow().is_none());
}

#[test]
#[ignore = "requires an explicit readonly private project and a new report path"]
fn private_mixed_drag_preview_audit_with_recovery() {
    assert!(std::env::var_os("OPENARCHI_GSM_NAV_PROJECT").is_some());
    let output = std::path::PathBuf::from(
        std::env::var_os("OPENARCHI_PREVIEW_AUDIT_OUTPUT").expect("new output"),
    );
    assert!(!output.exists());
    // One recovery snapshot over the shared readonly private input, rather
    // than copying a large drawing into dozens of per-tool test directories.
    let (ctx, mut app, ids) = fixture();
    let wall = ids.iter().find(|(tool, _)| *tool == Tool::Wall).unwrap().1;
    app.view = View::Model;
    app.host.document.editor.set_tool(Tool::Select);
    app.host.document.editor.set_selection(vec![ids[0].1, wall]);
    app.start_direct_pointer_drag(Point::default());
    frame(
        &ctx,
        &mut app,
        true,
        vec![
            Event::PointerMoved(pos2(720., 480.)),
            Event::ModifiersChanged(Modifiers::ALT),
        ],
        0.5,
    );
    let mut rows = vec![];
    measure(
        app,
        ctx,
        true,
        "copy/private_mixed_GSM_wall".into(),
        &mut rows,
    );
    std::fs::write(output, serde_json::to_vec_pretty(&rows).unwrap()).unwrap();
}
