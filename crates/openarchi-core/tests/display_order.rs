use openarchi_core::{
    display_order,
    drafting::{DraftingGeometry, DraftingSpec},
    editing::EditCommand,
    editor::Editor,
    geometry,
    model::{Material, Point, Project, Shape},
};
fn scene() -> Editor {
    let mut p = Project::default();
    p.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(-2., 0.),
            end: Point::new(2., 0.),
            thickness: 0.4,
            height: 3.,
        },
    );
    p.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Fill {
                    rings: vec![geometry::rectangle_polygon(
                        Point::new(-1., -1.),
                        Point::new(1., 1.),
                    )],
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    Editor::new(p)
}
fn ids(e: &Editor) -> Vec<u64> {
    display_order::elements(&e.project)
        .iter()
        .map(|v| v.id)
        .collect()
}
#[test]
fn display_levels_change_cross_type_picking_reset_only_selection_and_roundtrip() {
    let mut e = scene();
    assert_eq!(ids(&e), vec![2, 1]);
    assert_eq!(
        geometry::hit_plan(&e.project, 0, Point::new(0., 0.), 0.01),
        Some(1)
    );
    e.set_selection(vec![1]);
    e.edit(EditCommand::Order(1)).unwrap();
    assert_eq!(e.project.edit_state.display_order[&1], 7);
    e.set_selection(vec![2]);
    e.edit(EditCommand::Order(2)).unwrap();
    assert_eq!(e.project.edit_state.display_order[&2], 6);
    assert_eq!(ids(&e), vec![1, 2]);
    assert_eq!(
        geometry::hit_plan(&e.project, 0, Point::new(0., 0.), 0.01),
        Some(2)
    );
    let changed = e.project.clone();
    let reopened: Project =
        serde_json::from_str(&serde_json::to_string(&changed).unwrap()).unwrap();
    assert_eq!(reopened, changed);
    e.edit(EditCommand::Order(0)).unwrap();
    assert_eq!(e.project.edit_state.display_order.get(&2), None);
    assert_eq!(e.project.edit_state.display_order[&1], 7);
    assert_eq!(ids(&e), vec![2, 1]);
    e.undo();
    assert_eq!(e.project, changed);
    e.redo();
    assert_eq!(ids(&e), vec![2, 1]);
}
#[test]
fn display_levels_saturate_and_locked_invalid_input_preserve_state() {
    let mut e = scene();
    e.set_selection(vec![2]);
    for _ in 0..20 {
        e.edit(EditCommand::Order(1)).unwrap();
    }
    assert_eq!(e.project.edit_state.display_order[&2], 1);
    for _ in 0..20 {
        e.edit(EditCommand::Order(-1)).unwrap();
    }
    assert_eq!(e.project.edit_state.display_order[&2], 14);
    e.edit(EditCommand::Lock).unwrap();
    let before = e.project.clone();
    let n = e.undo.len();
    assert!(e.edit(EditCommand::Order(2)).is_err());
    assert_eq!(e.project, before);
    assert_eq!(e.undo.len(), n);
    let mut corrupt = before;
    corrupt.edit_state.display_order.insert(2, 15);
    assert!(corrupt.validate().is_err());
}
#[test]
fn copied_and_pasted_elements_keep_levels_delete_and_history_remap_ids() {
    let mut e = scene();
    e.set_selection(vec![2]);
    e.edit(EditCommand::Order(2)).unwrap();
    let level = e.project.edit_state.display_order[&2];
    e.copy_selection();
    assert_eq!(e.paste(Point::new(3., 0.)), 1);
    let id = e.selection_ids()[0];
    assert_ne!(id, 2);
    assert_eq!(e.project.edit_state.display_order[&id], level);
    let before = e.project.clone();
    e.delete();
    assert!(!e.project.edit_state.display_order.contains_key(&id));
    e.undo();
    assert_eq!(e.project, before);
    e.redo();
    assert!(!e.project.edit_state.display_order.contains_key(&id));
}

#[test]
fn same_display_level_keeps_annotation_ahead_of_structure_and_fill() {
    let mut e = scene();
    let text = e.project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Text {
                    position: Point::new(0., 0.),
                    text: "A".into(),
                    height: 0.3,
                    angle_degrees: 0.,
                    width_factor: 1.,
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    for id in [1, 2, text] {
        e.project.edit_state.display_order.insert(id, 1);
    }
    assert_eq!(ids(&e), vec![2, 1, text]);
    e.set_selection(vec![2]);
    e.edit(EditCommand::Order(2)).unwrap();
    assert_eq!(
        ids(&e),
        vec![2, 1, text],
        "top annotation must first be sent backward to allow another class above it"
    );
}
#[test]
fn zone_stamp_is_a_separate_annotation_level_and_front_uses_its_level() {
    let mut e = scene();
    let zone = e.project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: openarchi_core::zones::ZoneSpec {
                surface: Default::default(),
                purpose: "test".into(),
                outline: geometry::rectangle_polygon(Point::new(3., 3.), Point::new(5., 5.)),
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    let element = e.project.elements.iter().find(|v| v.id == zone).unwrap();
    assert_eq!(display_order::zone_label_level(&e.project, element), 5);
    e.set_selection(vec![1]);
    e.edit(EditCommand::Order(2)).unwrap();
    assert_eq!(
        e.project.edit_state.display_order[&1], 4,
        "front must account for zone stamp rather than fill only"
    );
    e.set_selection(vec![zone]);
    e.edit(EditCommand::Order(1)).unwrap();
    let element = e.project.elements.iter().find(|v| v.id == zone).unwrap();
    assert_eq!(display_order::level(&e.project, element), 8);
    assert_eq!(display_order::zone_label_level(&e.project, element), 4);
}

#[test]
#[ignore = "requires a maintainer-selected local project; never a bundled private fixture"]
fn local_case_display_order_preserves_original_and_history() {
    let path = std::path::PathBuf::from(
        std::env::var_os("OPENARCHI_CASE_PROJECT").expect("local project path"),
    );
    let original_bytes = std::fs::read(&path).unwrap();
    let project = openarchi_core::storage::load(&path).unwrap();
    let mut editor = Editor::new(project);
    let original = editor.project.clone();
    let id = editor
        .project
        .elements
        .iter()
        .find(|e| {
            e.worksheet == editor.project.plan_options.active_worksheet
                && !editor.locked_element(e.id)
        })
        .unwrap()
        .id;
    for direction in [2, -2, 1, -1, 0] {
        editor.set_selection(vec![id]);
        editor.edit(EditCommand::Order(direction)).unwrap();
        let modified = editor.project.clone();
        let bytes = serde_json::to_vec(&modified).unwrap();
        let reopened: Project = serde_json::from_slice(&bytes).unwrap();
        assert!(
            reopened == modified,
            "local project JSON roundtrip must preserve complete state"
        );
        if modified == original {
            continue;
        }
        editor.undo();
        assert!(
            editor.project == original,
            "local project undo must restore complete state"
        );
        editor.redo();
        assert!(
            editor.project == modified,
            "local project redo must restore complete state"
        );
        editor.undo();
        assert!(
            editor.project == original,
            "local project undo must restore complete state"
        );
    }
    if let Some(cad) = original.drawings.cad_underlays.iter().find(|u| !u.locked) {
        for direction in [2, -2, 1, -1, 0] {
            let doc =
                openarchi_core::drawings::reorder_external(&original, cad.id, direction).unwrap();
            doc.validate(&original.stories).unwrap();
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
    println!(
        "local project checked: {} elements, {} CAD placements; source unchanged",
        original.elements.len(),
        original.drawings.cad_underlays.len()
    );
}
