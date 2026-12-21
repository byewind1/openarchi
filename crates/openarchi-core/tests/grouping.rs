use openarchi_core::{
    drafting::{DraftingGeometry, DraftingSpec},
    editing::EditCommand,
    editor::Editor,
    model::{Material, ModelAdapter, Point, Project, Shape},
    storage,
};

fn scene() -> Editor {
    let mut project = Project::default();
    for x in 0..6 {
        project.add(
            0,
            Material::Concrete,
            Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Path {
                        points: vec![
                            Point::new(x as f64 * 3., 0.),
                            Point::new(x as f64 * 3. + 1., 0.),
                        ],
                        arcs: vec![],
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            },
        );
    }
    Editor::new(project)
}

#[test]
fn ungroup_outer_membership_is_independent_of_saved_group_order() {
    let nested = [vec![1, 2], vec![1, 2, 3], vec![1, 2, 3, 4]];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut editor = scene();
        editor.project.edit_state.groups = order.map(|i| nested[i].clone()).to_vec();
        editor.project.edit_state.groups.push(vec![5, 6]);
        editor.set_selection(vec![1]);
        assert_eq!(editor.selection_ids(), vec![1, 2, 3, 4]);
        let before = editor.project.clone();
        editor.edit(EditCommand::Ungroup).unwrap();
        assert_eq!(editor.project.elements, before.elements);
        assert_eq!(editor.project.edit_state.groups.len(), 3);
        assert!(editor.project.edit_state.groups.contains(&nested[0]));
        assert!(editor.project.edit_state.groups.contains(&nested[1]));
        assert!(editor.project.edit_state.groups.contains(&vec![5, 6]));
        assert!(!editor.project.edit_state.groups.contains(&nested[2]));
        assert_eq!(editor.undo.len(), 1);
        let after = editor.project.clone();
        editor.set_selection(vec![4]);
        assert_eq!(editor.selection_ids(), vec![4]);
        editor.set_selection(vec![1]);
        assert_eq!(editor.selection_ids(), vec![1, 2, 3]);
        editor.undo();
        assert_eq!(editor.project, before);
        editor.redo();
        assert_eq!(editor.project, after);

        let bytes = storage::JsonAdapter.export(&after).unwrap();
        let restored = storage::JsonAdapter.import(&bytes).unwrap();
        assert_eq!(restored.edit_state, after.edit_state);
        let mut restored = Editor::new(restored);
        restored.set_selection(vec![1]);
        assert_eq!(restored.selection_ids(), vec![1, 2, 3]);
        restored.edit(EditCommand::Ungroup).unwrap();
        restored.set_selection(vec![1]);
        assert_eq!(restored.selection_ids(), vec![1, 2]);
        restored.edit(EditCommand::Ungroup).unwrap();
        restored.set_selection(vec![1]);
        assert_eq!(restored.selection_ids(), vec![1]);
        assert_eq!(restored.project.edit_state.groups, vec![vec![5, 6]]);
    }
}

#[test]
fn suspended_ungroup_extracts_selected_members_from_every_containing_group() {
    let mut editor = scene();
    editor.project.edit_state.groups = vec![vec![1, 2, 3, 4], vec![1, 2], vec![2, 3], vec![5, 6]];
    editor.project.edit_state.suspend_groups = true;
    editor.set_selection(vec![2]);
    assert_eq!(editor.selection_ids(), vec![2]);
    let before = editor.project.clone();
    editor.edit(EditCommand::Ungroup).unwrap();
    assert_eq!(
        editor.project.edit_state.groups,
        vec![vec![1, 3, 4], vec![5, 6]]
    );
    assert!(editor.project.edit_state.suspend_groups);
    assert_eq!(editor.project.elements, before.elements);
    let after = editor.project.clone();
    editor.undo();
    assert_eq!(editor.project, before);
    editor.redo();
    assert_eq!(editor.project, after);
    editor.edit(EditCommand::SuspendGroups).unwrap();
    editor.set_selection(vec![2]);
    assert_eq!(editor.selection_ids(), vec![2]);
    editor.set_selection(vec![1]);
    assert_eq!(editor.selection_ids(), vec![1, 3, 4]);
}

#[test]
fn creating_a_subgroup_while_suspended_does_not_break_outer_ungroup() {
    // This is a native model regression, not an Archicad runtime observation.
    let mut editor = scene();
    editor.set_selection(vec![1, 2, 3]);
    editor.edit(EditCommand::Group).unwrap();
    editor.edit(EditCommand::SuspendGroups).unwrap();
    editor.set_selection(vec![1, 2]);
    editor.edit(EditCommand::Group).unwrap();
    assert_eq!(
        editor.project.edit_state.groups,
        vec![vec![1, 2], vec![1, 2, 3]]
    );
    editor.edit(EditCommand::SuspendGroups).unwrap();
    editor.set_selection(vec![1]);
    assert_eq!(editor.selection_ids(), vec![1, 2, 3]);
    editor.edit(EditCommand::Ungroup).unwrap();
    assert_eq!(editor.project.edit_state.groups, vec![vec![1, 2]]);
    editor.set_selection(vec![1]);
    assert_eq!(editor.selection_ids(), vec![1, 2]);
}

#[test]
fn deleting_group_members_cleans_membership_in_the_same_undo_transaction() {
    for suspended in [false, true] {
        let mut editor = scene();
        editor.project.edit_state.groups = vec![vec![1, 2], vec![1, 2, 3], vec![5, 6]];
        editor.project.edit_state.suspend_groups = suspended;
        editor.set_selection(vec![1]);
        let before = editor.project.clone();
        editor.delete();
        assert_eq!(editor.undo.len(), 1);
        let after = editor.project.clone();
        assert_eq!(after.elements.len(), if suspended { 5 } else { 3 });
        assert_eq!(
            after.edit_state.groups,
            if suspended {
                vec![vec![2, 3], vec![5, 6]]
            } else {
                vec![vec![5, 6]]
            }
        );
        assert!(
            after
                .edit_state
                .groups
                .iter()
                .flatten()
                .all(|id| after.elements.iter().any(|e| e.id == *id))
        );
        editor.undo();
        assert_eq!(editor.project, before);
        editor.redo();
        assert_eq!(editor.project, after);
        let bytes = storage::JsonAdapter.export(&after).unwrap();
        assert_eq!(
            storage::JsonAdapter.import(&bytes).unwrap().edit_state,
            after.edit_state
        );
    }
}
