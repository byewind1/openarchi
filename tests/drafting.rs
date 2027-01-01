use atelier_bim::{
    drafting::{self, DraftingGeometry, DraftingSpec, DraftingStyle},
    editing::EditCommand,
    editor::Editor,
    geometry,
    model::{ArcSegment, Material, ModelAdapter, Point, Project, Shape},
    polyline_edit::{self, PolylineChange},
    storage::JsonAdapter,
};
fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}
fn spec(geometry: DraftingGeometry) -> DraftingSpec {
    DraftingSpec {
        geometry,
        style: DraftingStyle::default(),
        source_identity: Some("dxf:A1".into()),
    }
}
fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    vec![p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)]
}
fn path() -> DraftingSpec {
    spec(DraftingGeometry::Path {
        points: vec![p(0., 0.), p(0.005, 0.)],
        arcs: vec![],
    })
}
#[test]
fn imported_short_lines_keep_parameters_and_share_node_edit_without_relaxing_architectural_lines() {
    let mut project = Project::default();
    let original = path();
    let id = project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: original.clone(),
        },
    );
    project.validate().unwrap();
    let g = drafting::derive(&project, &project.elements[0]).unwrap();
    assert_eq!(g.geometry.length_m, 0.005);
    assert!(atelier_bim::polyline_geometry::snapshot(&[p(0., 0.), p(0.005, 0.)], &[], 0.).is_err());
    let changed = polyline_edit::changed_shape(
        &project.elements[0],
        Some(1),
        None,
        PolylineChange::MoveNode,
        p(0.005, 0.),
        p(0.006, 0.001),
    )
    .unwrap();
    let Shape::Drafting { spec: changed } = changed else {
        panic!("drafting identity was discarded")
    };
    assert_eq!(changed.style, original.style);
    assert_eq!(changed.source_identity, original.source_identity);
    changed.validate().unwrap();
    assert_eq!(
        geometry::hit_plan(&project, 0, p(0.003, 0.), 0.0001),
        Some(id)
    );
}
#[test]
fn exact_arc_extrema_survive_uniform_transform_and_undo_save_reopen() {
    let mut project = Project::default();
    let data = spec(DraftingGeometry::Path {
        points: vec![p(0., 0.), p(2., 0.)],
        arcs: vec![Some(ArcSegment {
            radius: 1.,
            clockwise: false,
            large_arc: false,
        })],
    });
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec: data.clone() });
    project
        .trace
        .recent
        .push(atelier_bim::trace::TraceReference::Story(0));
    let mut editor = Editor::new(project);
    editor.set_selection(vec![id]);
    let before = editor.project.elements.clone();
    editor
        .edit(EditCommand::Transform {
            offset: p(3., 4.),
            origin: p(0., 0.),
            angle: 90.,
            scale: 2.,
            mirror: false,
            copies: 0,
        })
        .unwrap();
    let Shape::Drafting { spec: moved } = &editor.project.elements[0].shape else {
        panic!()
    };
    let DraftingGeometry::Path { arcs, .. } = &moved.geometry else {
        panic!()
    };
    assert_eq!(arcs[0].unwrap().radius, 2.);
    assert!(
        moved
            .snapshot(0.)
            .unwrap()
            .bounds
            .iter()
            .all(|p| p.is_finite())
    );
    editor.undo();
    assert_eq!(editor.project.elements, before);
    editor.redo();
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["schema_version"],
        39
    );
    assert_eq!(
        JsonAdapter.import(&bytes).unwrap().elements,
        editor.project.elements
    );
    assert_eq!(
        JsonAdapter.import(&bytes).unwrap().trace,
        editor.project.trace
    );
    let mut wrong: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    wrong["schema_version"] = 38.into();
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&wrong).unwrap())
            .is_err()
    );
}
#[test]
fn fill_holes_remain_empty_in_native_hit_and_shared_screen_paths_and_marquee() {
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: spec(DraftingGeometry::Fill {
                rings: vec![rectangle(0., 0., 10., 10.), rectangle(3., 3., 4., 4.)],
            }),
        },
    );
    project.validate().unwrap();
    let e = &project.elements[0];
    let g = drafting::derive(&project, e).unwrap();
    assert!((g.geometry.area_m2 - 84.).abs() < 1e-9);
    assert_eq!(geometry::hit_plan(&project, 0, p(5., 5.), 0.01), None);
    assert_eq!(geometry::hit_plan(&project, 0, p(1., 1.), 0.01), Some(id));
    assert!(!geometry::element_intersects_polygon(
        &project,
        e,
        &rectangle(4., 4., 1., 1.)
    ));
    let editor = Editor::new(project);
    let paths = editor
        .with_geometry_read(|r| r.batch(&[id], Some(0)).selection_plan_paths(&[id]).unwrap())
        .unwrap();
    assert_eq!(
        atelier_bim::screen_selection::pick_path(&paths, p(5., 5.), 0.01),
        None
    );
    assert_eq!(
        atelier_bim::screen_selection::pick_path(&paths, p(1., 1.), 0.01),
        Some(id)
    );
}
#[test]
fn text_and_points_are_native_editable_2d_and_never_emit_solids() {
    let mut project = Project::default();
    let text = spec(DraftingGeometry::Text {
        position: p(10., 20.),
        text: "标高\n12.345".into(),
        height: 0.25,
        angle_degrees: 30.,
        width_factor: 0.8,
    });
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec: text });
    project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: spec(DraftingGeometry::Point {
                position: p(2., 3.),
            }),
        },
    );
    project.validate().unwrap();
    let mut editor = Editor::new(project);
    editor.set_selection(vec![id]);
    editor
        .edit(EditCommand::Transform {
            offset: p(5., -2.),
            origin: p(0., 0.),
            angle: 0.,
            scale: 1.,
            mirror: false,
            copies: 0,
        })
        .unwrap();
    let Shape::Drafting { spec } = &editor.project.elements[0].shape else {
        panic!()
    };
    let DraftingGeometry::Text { position, text, .. } = &spec.geometry else {
        panic!()
    };
    assert_eq!(*position, p(15., 18.));
    assert_eq!(text, "标高\n12.345");
    assert!(spec.snapshot(0.).unwrap().approximate_text_bounds);
    let source = editor.geometry_source(id).unwrap();
    assert_eq!(source.source.material_volume_m3(), None);
    assert_eq!(source.source.concept_volume_m3(), None);
    let scene = atelier_bim::render::prepare_scene(
        &editor.project,
        atelier_bim::render::SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        },
        None,
    );
    assert!(scene.diagnostics.is_empty());
    assert_eq!(scene.triangle_count(), 0);
}
#[test]
fn invalid_drafting_is_rejected_without_repairing_or_filling_a_bad_hole() {
    for data in [
        spec(DraftingGeometry::Fill {
            rings: vec![rectangle(0., 0., 2., 2.), rectangle(3., 3., 1., 1.)],
        }),
        spec(DraftingGeometry::Path {
            points: vec![p(0., 0.), p(1e-10, 0.)],
            arcs: vec![],
        }),
        spec(DraftingGeometry::Text {
            position: p(0., 0.),
            text: "x".into(),
            height: f64::NAN,
            angle_degrees: 0.,
            width_factor: 1.,
        }),
    ] {
        assert!(data.validate().is_err());
    }
    let mut project = Project::default();
    project.add(0, Material::Plaster, Shape::Drafting { spec: path() });
    if let Shape::Drafting { spec } = &mut project.elements[0].shape {
        if let DraftingGeometry::Path { points, .. } = &mut spec.geometry {
            points[0].x = f64::NAN;
        }
    }
    let g = drafting::derive(&project, &project.elements[0]).unwrap_err();
    assert_eq!(g.code, "INVALID_DRAFTING_GEOMETRY");
    assert!(geometry::element_plan_outline(&project, &project.elements[0]).is_empty());
}

#[test]
fn sub_millimetre_drafting_uses_the_same_curve_and_offset_kernel_in_a_local_frame() {
    let mut project = Project::default();
    project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: spec(DraftingGeometry::Path {
                points: vec![p(0., 0.), p(2e-7, 0.)],
                arcs: vec![],
            }),
        },
    );
    let original = &project.elements[0];
    let curved = polyline_edit::changed_shape(
        original,
        None,
        Some(0),
        PolylineChange::CurveEdge,
        p(1e-7, 0.),
        p(1e-7, 1e-7),
    )
    .unwrap();
    let g = drafting::path_geometry(&curved, 0.).unwrap();
    assert!((g.length_m - std::f64::consts::PI * 1e-7).abs() < 1e-15);
    assert!(g.bounds[1].y > 0.99e-7);
    let shifted = polyline_edit::changed_shape(
        original,
        None,
        Some(0),
        PolylineChange::OffsetPolyline,
        p(1e-7, 0.),
        p(1e-7, 1e-7),
    )
    .unwrap();
    let (points, _) = drafting::path_parts(&shifted).unwrap();
    assert!((points[0].y - 1e-7).abs() < 1e-15);
    assert!((points[1].y - 1e-7).abs() < 1e-15);
    assert!((points[0].distance(points[1]) - 2e-7).abs() < 1e-15);
}

#[test]
fn rejected_out_of_range_native_move_is_atomic_instead_of_silently_ignored() {
    let mut project = Project::default();
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec: path() });
    let editor = Editor::new(project);
    let before = editor.project.clone();
    let commands = vec![atelier_bim::command::ModelCommand::MoveElements {
        ids: vec![id],
        offset: p(1e13, 0.),
    }];
    assert!(editor.prepare_change(editor.revision, commands).is_err());
    assert_eq!(editor.project, before);
    assert!(editor.undo.is_empty());
}

#[test]
fn typed_readback_can_filter_native_drafting_and_keeps_building_volumes_absent() {
    let mut project = Project::default();
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec: path() });
    let editor = Editor::new(project);
    let reader = atelier_bim::automation::ReadService::new("native-drafting-readback".into());
    let query = atelier_bim::automation::Query {
        target: reader.target(&editor),
        expected_revision: editor.revision,
        ids: vec![id],
        kind: Some("Drafting primitive".into()),
        story: None,
        region: None,
        fields: vec![
            "id".into(),
            "kind".into(),
            "shape".into(),
            "bounds".into(),
            "quantities".into(),
        ],
        limit: 10,
        cursor: None,
        design_scope: Default::default(),
    };
    let result = reader.query(&editor, &query).unwrap();
    assert_eq!(result["summary"]["count"], 1);
    assert_eq!(result["elements"][0]["kind"], "Drafting primitive");
    assert_eq!(result["elements"][0]["shape"]["kind"], "Drafting");
    assert_eq!(result["elements"][0]["bounds"]["max"][0], 0.005);
    for field in ["material_volume_m3", "concept_volume_m3", "space_volume_m3"] {
        assert!(result["elements"][0]["quantities"][field].is_null());
    }
}

#[test]
fn worksheet_accepts_each_native_2d_primitive_and_roundtrips_without_admitting_solids() {
    let mut project = Project::default();
    project
        .drawings
        .worksheets
        .push(atelier_bim::drawings::Worksheet {
            id: 700,
            name: "CAD worksheet".into(),
        });
    project.plan_options.active_worksheet = Some(700);
    for geometry in [
        path().geometry,
        DraftingGeometry::Text {
            position: p(1., 2.),
            text: "图纸文字".into(),
            height: 0.2,
            angle_degrees: 15.,
            width_factor: 1.,
        },
        DraftingGeometry::Fill {
            rings: vec![rectangle(0., 0., 10., 10.), rectangle(3., 3., 4., 4.)],
        },
        DraftingGeometry::Point {
            position: p(5., 6.),
        },
    ] {
        project.add(
            0,
            Material::Plaster,
            Shape::Drafting {
                spec: spec(geometry),
            },
        );
    }
    project.validate().unwrap();
    assert!(project.elements.iter().all(|e| e.worksheet == Some(700)));
    let bytes = JsonAdapter.export(&project).unwrap();
    let reopened = JsonAdapter.import(&bytes).unwrap();
    // Plain storage restores persistent geometry, not the runtime canvas scope.
    assert_eq!(
        serde_json::to_value(&reopened).unwrap(),
        serde_json::to_value(&project).unwrap()
    );
    assert_eq!(reopened.elements, project.elements);
    assert_eq!(reopened.drawings, project.drawings);
    assert_eq!(reopened.plan_options.active_worksheet, None);
    let mut worksheet_editor = Editor::new(reopened);
    worksheet_editor.switch_worksheet(Some(700));
    assert_eq!(worksheet_editor.project, project);
    let reopened_worksheet = worksheet_editor.project.clone();
    let directory = std::env::temp_dir().join(format!(
        "oa-native-drafting-worksheet-{}",
        atelier_bim::storage::new_document_identity()
    ));
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("worksheet.openarchi.json");
    atelier_bim::storage::save(&project, &path).unwrap();
    let loaded = atelier_bim::storage::load(&path).unwrap();
    assert_eq!(
        serde_json::to_value(&loaded).unwrap(),
        serde_json::to_value(&project).unwrap()
    );
    assert_eq!(loaded.elements, project.elements);
    assert_eq!(loaded.drawings, project.drawings);
    assert_eq!(loaded.plan_options.active_worksheet, None);
    let mut loaded_editor = Editor::new(loaded);
    loaded_editor.switch_worksheet(Some(700));
    assert_eq!(loaded_editor.project, project);
    std::fs::remove_dir_all(&directory).unwrap();
    for (shape, expected) in [
        (
            Shape::Slab {
                min: p(0., 0.),
                max: p(1., 1.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
            "Worksheets contain only 2D drawing elements",
        ),
        (
            Shape::Wall {
                start: p(0., 0.),
                end: p(1., 0.),
                thickness: 0.2,
                height: 3.,
            },
            "Worksheets contain only 2D drawing elements",
        ),
    ] {
        let mut invalid = reopened_worksheet.clone();
        invalid.add(0, Material::Concrete, shape);
        assert!(invalid.validate().unwrap_err().contains(expected));
    }
}

#[test]
fn exact_zero_length_cad_edges_are_retained_without_discarding_their_whole_polyline() {
    let anchor = p(60000.125, 40000.375);
    let points = vec![
        anchor,
        anchor,
        p(anchor.x + 0.0001, anchor.y),
        p(anchor.x + 0.0001, anchor.y + 1.),
        p(anchor.x + 0.0001, anchor.y + 1.),
    ];
    let source = spec(DraftingGeometry::Path {
        points: points.clone(),
        arcs: vec![None; 4],
    });
    let mut world = source.clone();
    world
        .transform(p(0., 0.), 0., 1., false, p(0., 0.))
        .unwrap();
    let g = world.snapshot(0.).unwrap();
    assert!((g.length_m - 1.0001).abs() < 1e-9);
    assert_eq!(g.edit_nodes, points);
    let curve = atelier_bim::polyline_geometry::drafting_snapshot(&points, &[None; 4], 0.).unwrap();
    assert_eq!(
        curve.parameters(),
        (points.as_slice(), [None; 4].as_slice())
    );
    assert_eq!(curve.segments.len(), 4);
    assert_eq!(curve.segments[0].length_m(), 0.);
    assert_eq!(curve.segments[3].length_m(), 0.);
    assert!(atelier_bim::polyline_geometry::snapshot(&points, &[None; 4], 0.).is_err());
    let zero = spec(DraftingGeometry::Path {
        points: vec![anchor, anchor],
        arcs: vec![],
    });
    let zero_g = zero.snapshot(0.).unwrap();
    assert_eq!(zero_g.length_m, 0.);
    assert_eq!(zero_g.edit_nodes, vec![anchor, anchor]);
    let mut project = Project::default();
    let id = project.add(0, Material::Plaster, Shape::Drafting { spec: world });
    project.validate().unwrap();
    assert_eq!(
        geometry::hit_plan(&project, 0, p(anchor.x + 0.0001, anchor.y + 0.5), 0.00001),
        Some(id)
    );
    assert_eq!(
        JsonAdapter
            .import(&JsonAdapter.export(&project).unwrap())
            .unwrap()
            .elements,
        project.elements
    );
    let invalid_arc = spec(DraftingGeometry::Path {
        points: vec![anchor, anchor],
        arcs: vec![Some(ArcSegment {
            radius: 1.,
            clockwise: false,
            large_arc: false,
        })],
    });
    assert!(invalid_arc.validate().is_err());
}

#[test]
fn shared_pet_edits_valid_segments_while_retaining_other_exact_duplicate_cad_vertices() {
    let anchor = p(60000.125, 40000.375);
    let points = vec![
        anchor,
        anchor,
        p(anchor.x + 0.0001, anchor.y),
        p(anchor.x + 0.0001, anchor.y + 1.),
        p(anchor.x + 0.0001, anchor.y + 1.),
    ];
    let original = spec(DraftingGeometry::Path {
        points: points.clone(),
        arcs: vec![None; 4],
    });
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: original.clone(),
        },
    );
    for (node, edge, change, point) in [
        (
            Some(2),
            None,
            PolylineChange::MoveNode,
            p(anchor.x + 0.0002, anchor.y),
        ),
        (
            None,
            Some(1),
            PolylineChange::InsertNode,
            p(anchor.x + 0.00005, anchor.y),
        ),
        (
            None,
            Some(2),
            PolylineChange::CurveEdge,
            p(anchor.x + 0.2, anchor.y + 0.5),
        ),
    ] {
        let mut editor = Editor::new(project.clone());
        editor
            .reshape(atelier_bim::reshape::ReshapeCommand::Polyline {
                id,
                node,
                edge,
                change,
                anchor,
                point,
            })
            .unwrap();
        editor.project.validate().unwrap();
        let Shape::Drafting { spec: edited } = &editor.project.elements[0].shape else {
            panic!()
        };
        assert_eq!(edited.style, original.style);
        assert_eq!(edited.source_identity, original.source_identity);
        let (edited_points, edited_arcs) = edited.path().unwrap();
        assert_eq!(&edited_points[..2], &points[..2]);
        assert_eq!(&edited_points[edited_points.len() - 2..], &points[3..]);
        assert_eq!(edited_arcs.len(), edited_points.len() - 1);
        if change == PolylineChange::InsertNode {
            assert_eq!(edited_points.len(), points.len() + 1);
        } else {
            assert_eq!(edited_points.len(), points.len());
        }
        if change == PolylineChange::CurveEdge {
            assert!(edited_arcs[2].is_some());
        }
        assert_eq!(editor.undo.len(), 1);
        editor.undo();
        assert_eq!(editor.project.elements, project.elements);
    }
    assert!(
        polyline_edit::changed_shape(
            &project.elements[0],
            None,
            Some(0),
            PolylineChange::CurveEdge,
            anchor,
            p(anchor.x + 0.1, anchor.y)
        )
        .is_err()
    );
}
