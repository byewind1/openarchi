use super::*;
use crate::model::{Material, Point, Shape};

#[test]
fn historic_text_scene_serialization_keeps_its_default_anchor_implicit() {
    let old = serde_json::json!({
        "kind":"text", "position_m":[1.,2.], "text":"旧图纸",
        "height_m":0.25, "angle_degrees":30., "width_factor":1.2,
        "color":[30,40,50], "clip_polygon_m":null,
    });
    let mut primitive: Primitive = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&primitive).unwrap(), old);
    let Primitive::Text { anchor, .. } = &mut primitive else {
        panic!("Expected text")
    };
    assert_eq!(*anchor, crate::annotation::TextAnchor::LeftBottom);
    *anchor = crate::annotation::TextAnchor::Center;
    let centered = serde_json::to_value(&primitive).unwrap();
    assert_eq!(centered["anchor"], "center");
    assert_eq!(
        serde_json::from_value::<Primitive>(centered).unwrap(),
        primitive
    );
}

fn project() -> Project {
    let mut project = Project::default();
    project.add(
        0,
        Material::Timber,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(10., 5.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    project
}
fn apply_edit(project: &mut Project, edit: Edit) {
    project.drawings = apply(project, &edit).unwrap();
}
fn create_view(project: &mut Project) -> u64 {
    apply_edit(
        project,
        Edit::CreateView {
            name: "底层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-1., -1., 11., 6.],
            scale: 100,
        },
    );
    project.drawings.publication.views.last().unwrap().id
}
fn create_layout(project: &mut Project, view_id: u64, update_mode: UpdateMode) -> u64 {
    apply_edit(
        project,
        Edit::CreateLayout {
            name: "A-01 总平面".into(),
            view_id,
            update_mode,
            source: None,
        },
    );
    project.drawings.publication.layouts.last().unwrap().id
}

#[test]
fn publication_saved_settings_restore_capture_without_touching_authoritative_project() {
    let mut project = project();
    let view = create_view(&mut project);
    let saved = project.drawings.publication.views[0].clone();
    let scene = capture(&project, &saved).unwrap();
    let before = project.clone();
    assert_eq!(scene.scale, 100);
    assert_eq!(scene.crop_m, [-1., -1., 11., 6.]);
    assert_eq!(project, before);
    project.plan_options.drawing_scale = 500;
    project.plan_options.orientation_degrees = 90.;
    project
        .layers
        .layer_mut(project.elements[0].layer.0)
        .unwrap()
        .status
        .visible = false;
    assert_eq!(
        capture(&project, saved_view(&project, view).unwrap()).unwrap(),
        scene
    );
    let original = hash(&saved).unwrap();
    assert!(
        apply(
            &project,
            &Edit::Rename {
                kind: ItemKind::View,
                id: view,
                expected_sha256: "0".repeat(64),
                name: "wrong".into()
            }
        )
        .is_err()
    );
    apply_edit(
        &mut project,
        Edit::Rename {
            kind: ItemKind::View,
            id: view,
            expected_sha256: original,
            name: "底层出图".into(),
        },
    );
    assert_eq!(
        capture(&project, saved_view(&project, view).unwrap())
            .unwrap()
            .source_sha256,
        scene.source_sha256
    );
}

#[test]
fn publication_update_preserves_saved_settings_unless_explicitly_redefined() {
    let mut p = project();
    let id = create_view(&mut p);
    let original = saved_view(&p, id).unwrap().clone();
    p.plan_options.orientation_degrees = 90.;
    p.plan_options.drawing_scale = 500;
    let layer_id = p.elements[0].layer.0;
    p.layers.layer_mut(layer_id).unwrap().status.visible = false;
    p.layers.layer_mut(layer_id).unwrap().status.locked = true;
    // Existing CLI clients omit the new option; that must preserve the saved
    // display even when the current workspace has hidden the only element.
    let edit: Edit = serde_json::from_value(json!({
        "action":"update_view", "id":id,
        "expected_sha256":hash(&original).unwrap(), "name":"更名并改比例",
        "story":0, "worksheet":null, "crop_m":[-2.,-2.,12.,7.], "scale":200
    }))
    .unwrap();
    assert!(matches!(
        &edit,
        Edit::UpdateView {
            use_current_settings: false,
            ..
        }
    ));
    apply_edit(&mut p, edit);
    let retained = saved_view(&p, id).unwrap().clone();
    let mut expected_options = original.plan_options.clone();
    expected_options.drawing_scale = 200;
    assert_eq!(retained.plan_options, expected_options);
    assert_eq!(retained.layer_states, original.layer_states);
    assert_eq!(retained.crop_m, [-2., -2., 12., 7.]);
    assert_eq!(retained.scale, 200);
    assert_eq!(retained.name, "更名并改比例");
    let redefine = Edit::UpdateView {
        id,
        expected_sha256: hash(&retained).unwrap(),
        name: retained.name.clone(),
        story: 0,
        worksheet: None,
        crop_m: [-7., -2., 2., 12.],
        scale: 250,
        use_current_settings: true,
    };
    assert!(
        apply(&p, &redefine)
            .unwrap_err()
            .contains("no publishable visible content")
    );
    assert_eq!(saved_view(&p, id).unwrap(), &retained);
    p.layers.layer_mut(layer_id).unwrap().status.visible = true;
    apply_edit(&mut p, redefine);
    let updated = saved_view(&p, id).unwrap();
    assert_eq!(updated.plan_options.orientation_degrees, 90.);
    assert_eq!(updated.plan_options.drawing_scale, 250);
    assert!(
        updated
            .layer_states
            .iter()
            .find(|l| l.id == layer_id)
            .unwrap()
            .locked
    );
    assert_eq!(p.plan_options.drawing_scale, 500);
}

#[test]
fn publication_auto_and_manual_have_different_update_contracts() {
    let mut project = project();
    let view = create_view(&mut project);
    let auto = create_layout(&mut project, view, UpdateMode::Automatic);
    let manual = create_layout(&mut project, view, UpdateMode::Manual);
    let frozen = layout(&project, manual).unwrap().snapshot.clone();
    if let Shape::Slab { ref mut max, .. } = project.elements[0].shape {
        max.x = 15.;
    }
    let changed = render_layout(&project, layout(&project, auto).unwrap()).unwrap();
    assert_ne!(changed.source_sha256, frozen.source_sha256);
    let still_frozen = render_layout(&project, layout(&project, manual).unwrap()).unwrap();
    assert_eq!(still_frozen.primitives, frozen.primitives);
    assert_eq!(still_frozen.source_sha256, frozen.source_sha256);
    assert!(
        still_frozen
            .warnings
            .iter()
            .any(|w| w.contains("source has changed"))
    );
    assert_eq!(query(&project)["layouts"][0]["status"], "stale");
    assert!(
        query(&project)["layouts"][0]["snapshot"]
            .get("primitives")
            .is_none()
    );
    let expected = hash(layout(&project, manual).unwrap()).unwrap();
    apply_edit(
        &mut project,
        Edit::RefreshLayout {
            id: manual,
            expected_sha256: expected,
        },
    );
    assert_eq!(layout(&project, manual).unwrap().snapshot, changed);
    assert_eq!(query(&project)["layouts"][1]["status"], "current");
    project.stories.retain(|s| s.id != 0);
    assert!(render_layout(&project, layout(&project, auto).unwrap()).is_err());
    let missing = render_layout(&project, layout(&project, manual).unwrap()).unwrap();
    assert!(
        missing
            .warnings
            .iter()
            .any(|w| w.contains("source is unavailable"))
    );
}

#[test]
fn publication_reference_guards_order_and_storage_roundtrip() {
    use crate::model::ModelAdapter;
    let mut project = project();
    let view = create_view(&mut project);
    let first = create_layout(&mut project, view, UpdateMode::Automatic);
    let second = create_layout(&mut project, view, UpdateMode::Manual);
    apply_edit(
        &mut project,
        Edit::CreateSet {
            name: "发布集".into(),
            layout_ids: vec![second, first],
        },
    );
    assert_eq!(
        project.drawings.publication.sets[0].layout_ids,
        [second, first]
    );
    for (kind, id, digest) in [
        (
            ItemKind::View,
            view,
            hash(saved_view(&project, view).unwrap()).unwrap(),
        ),
        (
            ItemKind::Layout,
            first,
            hash(layout(&project, first).unwrap()).unwrap(),
        ),
    ] {
        assert!(
            apply(
                &project,
                &Edit::Delete {
                    kind,
                    id,
                    expected_sha256: digest
                }
            )
            .unwrap_err()
            .contains("referenced")
        );
    }
    assert!(
        apply(
            &project,
            &Edit::CreateSet {
                name: "duplicate".into(),
                layout_ids: vec![first, first]
            }
        )
        .is_err()
    );
    let exported = crate::storage::JsonAdapter.export(&project).unwrap();
    let imported = crate::storage::JsonAdapter.import(&exported).unwrap();
    assert_eq!(imported.drawings.publication, project.drawings.publication);
    assert_eq!(
        capture(&imported, saved_view(&imported, view).unwrap()).unwrap(),
        capture(&project, saved_view(&project, view).unwrap()).unwrap()
    );
}

#[test]
fn publication_rotated_bounds_and_paper_units_do_not_rescale_silently() {
    let mut project = project();
    project.plan_options.orientation_degrees = 90.;
    let bounds = bounds_for_current(&project, 0, None).unwrap();
    assert!((bounds[0] + 5.2).abs() < 1e-8 && (bounds[2] - 0.2).abs() < 1e-8);
    assert!((bounds[1] + 0.2).abs() < 1e-8 && (bounds[3] - 10.2).abs() < 1e-8);
    apply_edit(
        &mut project,
        Edit::CreateView {
            name: "Too large".into(),
            story: 0,
            worksheet: None,
            crop_m: [0., 0., 41., 27.7],
            scale: 100,
        },
    );
    assert!(
        apply(
            &project,
            &Edit::CreateLayout {
                name: "A3".into(),
                view_id: 1,
                update_mode: UpdateMode::Automatic,
                source: None,
            }
        )
        .unwrap_err()
        .contains("does not fit")
    );
    let view = project.drawings.publication.views[0].clone();
    apply_edit(
        &mut project,
        Edit::UpdateView {
            id: view.id,
            expected_sha256: hash(&view).unwrap(),
            name: view.name,
            story: 0,
            worksheet: None,
            crop_m: [0., 0., 40., 27.7],
            scale: 100,
            use_current_settings: false,
        },
    );
    create_layout(&mut project, 1, UpdateMode::Automatic);
}

#[test]
fn publication_raster_guard_and_portable_asset_relocation_preserve_saved_view_identity() {
    let mut project = project();
    project.drawings.pages.push(crate::drawings::SourcePage {
        id: 1,
        name: "Source image".into(),
        sha256: "a".repeat(64),
        path: "not-read.png".into(),
        pixels: [2, 2],
        display_scale: [1., 1.],
        placement: Some(crate::drawings::DrawingPlacement {
            worksheet: None,
            story: 0,
            origin: Point::new(0., 0.),
            angle: 0.,
            visible: true,
            opacity: 255,
            frame: None,
        }),
        linked_source: None,
    });
    assert!(
        bounds_for_current(&project, 0, None)
            .unwrap_err()
            .contains("Raster drawing 1")
    );
    project.drawings.pages[0]
        .placement
        .as_mut()
        .unwrap()
        .visible = false;
    create_view(&mut project);
    let saved = project.drawings.publication.views[0].clone();
    let manual = create_layout(&mut project, saved.id, UpdateMode::Manual);
    let frozen = render_layout(&project, layout(&project, manual).unwrap()).unwrap();
    project.drawings.pages[0].path = "renamed-project.assets/relocated.image".into();
    project.drawings.pages[0].linked_source = Some("/relocated/source.png".into());
    assert_eq!(source_hash(&project, &saved).unwrap(), frozen.source_sha256);
    assert_eq!(
        render_layout(&project, layout(&project, manual).unwrap()).unwrap(),
        frozen
    );
    // A newly visible unsupported raster is unavailable, rather than falsely
    // reporting that the frozen drawing is still current.
    project.drawings.pages[0]
        .placement
        .as_mut()
        .unwrap()
        .visible = true;
    assert!(
        source_hash(&project, &saved)
            .unwrap_err()
            .contains("Raster drawing")
    );
    project.drawings.pages[0]
        .placement
        .as_mut()
        .unwrap()
        .visible = false;
    project
        .drawings
        .worksheets
        .push(crate::drawings::Worksheet {
            id: 2,
            name: "独立工作表".into(),
        });
    project.elements[0].worksheet = Some(2);
    assert!(bounds_for_current(&project, 0, None).is_err());
    assert!(bounds_for_current(&project, 0, Some(2)).is_ok());
}

#[test]
fn publication_source_tracks_cross_worksheet_wall_context_dependencies() {
    let mut p = project();
    p.drawings.worksheets.push(crate::drawings::Worksheet {
        id: 1,
        name: "邻接墙工作表".into(),
    });
    p.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(5., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    p.elements.last_mut().unwrap().worksheet = Some(1);
    let view_id = create_view(&mut p);
    let saved = saved_view(&p, view_id).unwrap().clone();
    let before = source_hash(&p, &saved).unwrap();
    if let Shape::Wall { ref mut end, .. } = p.elements.last_mut().unwrap().shape {
        end.x = 7.;
    }
    assert_ne!(source_hash(&p, &saved).unwrap(), before);
}

#[test]
fn publication_switching_automatic_to_manual_freezes_current_not_old_cache() {
    let mut project = project();
    let view = create_view(&mut project);
    let id = create_layout(&mut project, view, UpdateMode::Automatic);
    let old = layout(&project, id).unwrap().clone();
    if let Shape::Slab { ref mut max, .. } = project.elements[0].shape {
        max.x = 12.;
    }
    let current = render_layout(&project, &old).unwrap();
    apply_edit(
        &mut project,
        Edit::UpdateLayout {
            id,
            expected_sha256: hash(&old).unwrap(),
            name: old.name,
            view_id: view,
            update_mode: UpdateMode::Manual,
            source: None,
        },
    );
    assert_eq!(layout(&project, id).unwrap().snapshot, current);
}

#[test]
fn publication_cad_uses_admitted_geometry_transforms_text_and_exact_frame_without_io() {
    use crate::cad_reference as cad;
    let mut p = Project::default();
    p.drawings.worksheets.push(crate::drawings::Worksheet {
        id: 1,
        name: "CAD工作表".into(),
    });
    let report = cad::Report {
        bounds: Some([0., 0., 10., 10.]),
        rendered_entities: 2,
        ..Default::default()
    };
    let data = cad::Data {
        version: 1,
        source_sha256: "a".repeat(64),
        primitives: vec![
            cad::Primitive {
                identity: "line".into(),
                layer: "Visible".into(),
                points: vec![[0., 0.], [10., 0.]],
                endpoints: vec![],
                text: None,
                fill: false,
                display_levels: vec![],
            },
            cad::Primitive {
                identity: "text".into(),
                layer: "Visible".into(),
                points: vec![[1., 2.]],
                endpoints: vec![],
                text: Some(cad::Text {
                    value: "中文图名".into(),
                    height: 0.5,
                    angle: 30.,
                }),
                fill: false,
                display_levels: vec![],
            },
        ],
        exact_primitives: vec![],
        exact_complete: false,
        exact_losses: Default::default(),
        exact_warnings: Default::default(),
        report: report.clone(),
        index: Default::default(),
    };
    let blob = cad::Blob {
        path: "must-not-be-read.bin".into(),
        sha256: "a".repeat(64),
    };
    p.drawings.cad_sources.push(cad::Source {
        id: 2,
        name: "Admitted CAD".into(),
        original: blob.clone(),
        dxf: blob.clone(),
        parsed: blob,
        linked_path: "must-not-be-read.dwg".into(),
        report,
        layer_mapping: Default::default(),
        data: Some(std::sync::Arc::new(data)),
        load_error: None,
    });
    p.drawings.cad_underlays.push(cad::Underlay {
        id: 3,
        worksheet: 1,
        source: 2,
        transform: cad::Transform {
            anchor: [0., 0.],
            metres_per_unit: 2.,
            xy: Point::new(100., 200.),
            angle: 90.,
            elevation: 0.,
        },
        frame: Some(crate::cad_frame::CadFrame::rectangle([0., 0., 5., 5.])),
        visible: true,
        show_3d: false,
        show_plan: false,
        locked: false,
        fade: 0,
        xray: false,
        hidden_layers: Default::default(),
        partial_accepted: true,
    });
    let view = make_view(
        &p,
        1,
        "CAD".into(),
        0,
        Some(1),
        [90., 190., 110., 220.],
        100,
    )
    .unwrap();
    let before = p.clone();
    let scene = capture(&p, &view).unwrap();
    assert_eq!(p, before);
    assert_eq!(scene.primitives.len(), 2);
    match &scene.primitives[0] {
        Primitive::Path {
            rings,
            clip_polygon_m,
            ..
        } => {
            assert_eq!(rings[0][0], [100., 200.]);
            assert!((rings[0][1][0] - 100.).abs() < 1e-9 && (rings[0][1][1] - 220.).abs() < 1e-9);
            assert!(
                clip_polygon_m
                    .as_ref()
                    .unwrap()
                    .iter()
                    .all(|p| p[0] >= 90. - 1e-9
                        && p[0] <= 100. + 1e-9
                        && p[1] >= 200. - 1e-9
                        && p[1] <= 210. + 1e-9)
            );
        }
        _ => panic!("Expected line"),
    }
    match &scene.primitives[1] {
        Primitive::Text {
            position_m,
            text,
            height_m,
            angle_degrees,
            ..
        } => {
            assert_eq!(text, "中文图名");
            assert_eq!(*position_m, [96., 202.]);
            assert_eq!(*height_m, 1.);
            assert_eq!(*angle_degrees, 120.);
        }
        _ => panic!("Expected text"),
    }
    assert!(scene.warnings.iter().any(|s| s.contains("font metrics")));
    p.drawings.cad_sources[0].data = None;
    assert!(
        capture(&p, &view)
            .unwrap_err()
            .contains("has not been loaded")
    );
}
