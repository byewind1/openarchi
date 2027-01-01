use openarchi_core::{
    editor::Editor,
    element_settings::SelectionSettings,
    model::{Element, Material, Point, Project, Shape},
    storage,
};

fn fixture() -> Editor {
    let mut p = Project::default();
    p.elements.clear();
    for (x, thickness, height) in [(0., 0.2, 3.), (10., 0.4, 5.)] {
        p.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(x, 0.),
                end: Point::new(x + 4., 0.),
                thickness,
                height,
            },
        );
    }
    p.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 4.),
            max: Point::new(4., 8.),
            thickness: 0.25,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    Editor::new(p)
}
fn height(e: &mut Element, value: f64) {
    let Shape::Wall { height, .. } = &mut e.shape else {
        panic!()
    };
    *height = value;
}

#[test]
fn selection_settings_only_changed_property_atomic_undo_redo_and_save_reopen() {
    let mut e = fixture();
    let original = e.project.clone();
    let ids = original.elements.iter().map(|v| v.id).collect::<Vec<_>>();
    let mut edit = SelectionSettings::new(&e, ids[1], &ids).unwrap();
    assert_eq!(edit.count(), 2);
    let mut draft = edit.original.clone();
    height(&mut draft, 4.2);
    edit.apply(&mut e, &draft).unwrap();
    let mut expected = original.clone();
    for wall in &mut expected.elements[..2] {
        height(wall, 4.2);
    }
    assert_eq!(e.project.elements, expected.elements);
    assert_eq!(e.undo.len(), 1);
    let after = e.project.clone();
    // Applying the unchanged draft creates no extra history entry.
    edit.apply(&mut e, &draft).unwrap();
    assert_eq!(e.undo.len(), 1);
    e.undo();
    assert_eq!(e.project.elements, original.elements);
    e.redo();
    assert_eq!(e.project.elements, after.elements);
    let path = std::env::temp_dir().join(format!(
        "oa-settings-{}.json",
        storage::new_document_identity()
    ));
    storage::save(&e.project, &path).unwrap();
    assert_eq!(storage::load(&path).unwrap().elements, after.elements);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn selection_settings_invalid_locked_stale_and_cross_project_fail_without_partial_write() {
    for mode in 0..4 {
        let mut e = fixture();
        let ids = e.project.elements.iter().map(|v| v.id).collect::<Vec<_>>();
        let mut edit = SelectionSettings::new(&e, ids[0], &ids).unwrap();
        let mut draft = edit.original.clone();
        height(&mut draft, if mode == 0 { -1. } else { 6. });
        match mode {
            1 => {
                e.project.edit_state.locked.insert(ids[1]);
            }
            2 => {
                e.project.elements[1].name = "concurrent change".into();
            }
            3 => {
                e = fixture();
            }
            _ => {}
        }
        let before = e.project.clone();
        let revision = e.revision;
        assert!(edit.apply(&mut e, &draft).is_err(), "mode {mode}");
        assert_eq!(e.project, before);
        assert_eq!(e.revision, revision);
        assert!(e.undo.is_empty());
    }
}

#[test]
fn selection_settings_nested_wall_property_preserves_other_targets_settings() {
    let mut e = fixture();
    let mut second = openarchi_core::wall::WallSettings::default();
    second.classification.property_id = "keep-second".into();
    e.project.elements[1].wall_settings = Some(second);
    let ids = e.project.elements[..2]
        .iter()
        .map(|v| v.id)
        .collect::<Vec<_>>();
    let mut edit = SelectionSettings::new(&e, ids[0], &ids).unwrap();
    let mut draft = edit.original.clone();
    draft
        .wall_settings
        .get_or_insert_default()
        .classification
        .property_id = "shared".into();
    edit.apply(&mut e, &draft).unwrap();
    assert!(
        e.project.elements[..2].iter().all(|e| e
            .wall_settings
            .as_ref()
            .unwrap()
            .classification
            .property_id
            == "shared")
    );
    // A second Apply modifies only height, retaining the already-applied ID.
    let mut draft = edit.original.clone();
    height(&mut draft, 3.8);
    edit.apply(&mut e, &draft).unwrap();
    assert_eq!(e.undo.len(), 2);
    assert_eq!(
        e.project.elements[1]
            .wall_settings
            .as_ref()
            .unwrap()
            .classification
            .property_id,
        "shared"
    );
}

#[test]
fn selection_settings_slab_elevation_does_not_copy_first_contour() {
    let mut p = Project::default();
    p.elements.clear();
    for x in [0., 10.] {
        p.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(x, 0.),
                max: Point::new(x + 4., 4.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
    }
    let mut e = Editor::new(p);
    let ids = e.project.elements.iter().map(|v| v.id).collect::<Vec<_>>();
    let original_second = openarchi_core::slab_geometry::contour(&e.project.elements[1]);
    let mut edit = SelectionSettings::new(&e, ids[0], &ids).unwrap();
    let mut draft = edit.original.clone();
    let mut contour = openarchi_core::slab_geometry::contour(&draft);
    contour.elevation = 0.8;
    draft.slab_contour = Some(contour);
    edit.apply(&mut e, &draft).unwrap();
    let mut expected = original_second;
    expected.elevation = 0.8;
    assert_eq!(e.project.elements[1].slab_contour, Some(expected));
}

#[test]
fn selection_settings_first_selection_is_chronological_even_when_ids_sort() {
    let mut e = fixture();
    let ids = e.project.elements.iter().map(|v| v.id).collect::<Vec<_>>();
    e.set_scoped_selection(vec![ids[2]], &ids);
    e.toggle_scoped_selection(vec![ids[0]], &ids);
    assert_eq!(e.selection_ids(), vec![ids[0], ids[2]]);
    assert_eq!(e.ordered_selection_ids(), vec![ids[2], ids[0]]);
    e.toggle_scoped_selection(vec![ids[2]], &ids);
    assert_eq!(e.ordered_selection_ids(), vec![ids[0]]);
    e.toggle_scoped_selection(vec![ids[2]], &ids);
    assert_eq!(e.ordered_selection_ids(), vec![ids[0], ids[2]]);
    e.set_selection(vec![ids[2], ids[0]]);
    assert_eq!(e.ordered_selection_ids(), vec![ids[2], ids[0]]);
    // Legacy callers replacing public fields cannot inherit an old order.
    e.selected_ids = vec![ids[1]];
    e.selected = Some(ids[1]);
    assert_eq!(e.ordered_selection_ids(), vec![ids[1]]);
}

#[test]
#[ignore = "requires explicitly supplied private local case paths and output directory"]
fn selection_settings_local_cases_preserve_inputs_and_roundtrip_batch() {
    let inputs = std::env::var_os("OPENARCHI_SELECTION_CASES").expect("local case paths");
    let output = std::path::PathBuf::from(
        std::env::var_os("OPENARCHI_SELECTION_EVIDENCE").expect("evidence directory"),
    );
    std::fs::create_dir_all(&output).unwrap();
    for (index, path) in std::env::split_paths(&inputs).enumerate() {
        let original_bytes = std::fs::read(&path).unwrap();
        let mut e = Editor::from_stored_document(&path).unwrap();
        let original = e.project.clone();
        let candidate = original.design_process.task().filter(|t| {
            t.candidates
                .iter()
                .any(|c| Some(c.option) == original.plan_options.active_design_option)
        });
        let first = original
            .elements
            .iter()
            .find(|v| {
                !e.locked_element(v.id)
                    && candidate.map_or_else(
                        || matches!(v.shape, Shape::Wall { .. } | Shape::ConceptMass { .. }),
                        |task| {
                            v.story == task.story
                                && v.design_option == original.plan_options.active_design_option
                                && if task.is_mass() {
                                    matches!(v.shape, Shape::ConceptMass { .. })
                                } else {
                                    matches!(v.shape, Shape::Zone { .. })
                                }
                        },
                    )
            })
            .expect("editable active-candidate element");
        let ids = original
            .elements
            .iter()
            .filter(|v| {
                v.kind() == first.kind()
                    && v.design_option == first.design_option
                    && v.story == first.story
                    && !e.locked_element(v.id)
            })
            .take(2)
            .map(|e| e.id)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        let mut edit = SelectionSettings::new(&e, first.id, &ids).unwrap();
        let mut draft = edit.original.clone();
        match &mut draft.shape {
            Shape::Wall { height, .. } => *height += 0.1,
            Shape::ConceptMass { spec } => spec.height += 0.1,
            Shape::Zone { spec } => spec.height += 0.1,
            _ => unreachable!(),
        }
        edit.apply(&mut e, &draft).unwrap();
        assert_eq!(e.undo.len(), 1);
        e.project.validate().unwrap();
        let after = e.project.clone();
        for target in &after.elements {
            let old = original
                .elements
                .iter()
                .find(|v| v.id == target.id)
                .unwrap();
            let mut expected = old.clone();
            if ids.contains(&target.id) {
                match (&mut expected.shape, &draft.shape) {
                    (Shape::Wall { height, .. }, Shape::Wall { height: h, .. }) => *height = *h,
                    (Shape::ConceptMass { spec }, Shape::ConceptMass { spec: s }) => {
                        spec.height = s.height
                    }
                    (Shape::Zone { spec }, Shape::Zone { spec: s }) => spec.height = s.height,
                    _ => unreachable!(),
                }
            }
            assert_eq!(*target, expected);
        }
        e.undo();
        assert_eq!(e.project.elements, original.elements);
        e.redo();
        assert_eq!(e.project.elements, after.elements);
        let saved = output.join(format!("case-{index}-batch.openarchi.json"));
        storage::save_document(&e.project, &saved, e.project_identity()).unwrap();
        assert_eq!(storage::load(&saved).unwrap().elements, after.elements);
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
        std::fs::write(
            output.join(format!("case-{index}-result.json")),
            serde_json::to_vec_pretty(&serde_json::json!({
                "input": path, "output": saved, "elements": original.elements.len(), "targets": ids,
                "engineering": "pass", "native": "unverified", "input_unchanged": true,
                "undo_redo_save_reopen": "pass"
            }))
            .unwrap(),
        )
        .unwrap();
    }
}
