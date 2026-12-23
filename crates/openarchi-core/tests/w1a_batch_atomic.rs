use openarchi_core::{
    command::ModelCommand,
    editor::Editor,
    governance::{ElementGovernanceUpdate, MutationPolicy},
    model::{Element, Material, Point, Project, Shape},
};

fn fixture() -> Editor {
    let mut project = Project::default();
    project.elements.clear();
    for x in [0., 10.] {
        project.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(x, 0.),
                end: Point::new(x + 4., 0.),
                thickness: 0.2,
                height: 3.,
            },
        );
    }
    Editor::new(project)
}
fn height(element: &mut Element, value: f64) {
    let Shape::Wall { height, .. } = &mut element.shape else {
        panic!("fixture element is a wall")
    };
    *height = value;
}
fn bypass_policy() -> MutationPolicy {
    let mut policy = MutationPolicy::human_default();
    policy.bypass_manual_lock = true;
    policy
}
fn governance(
    semantic_key: Option<&str>,
    manual_lock: Option<bool>,
    scope: Option<&str>,
) -> ElementGovernanceUpdate {
    ElementGovernanceUpdate {
        semantic_key: Some(semantic_key.map(str::to_owned)),
        manual_lock,
        scope: Some(scope.map(str::to_owned)),
    }
}

#[test]
fn element_settings_atomic_locked_unlock_edit_is_single_undo() {
    let mut editor = fixture();
    let id = editor.project.elements[0].id;
    editor.project.elements[0].manual_lock = true;
    let original = editor.project.clone();
    let mut target = original.elements[0].clone();
    target.manual_lock = false;
    height(&mut target, 4.5);
    let changed = editor
        .apply_element_settings_atomic(
            &target,
            governance(Some("w1a.wall"), Some(false), Some("envelope")),
            &MutationPolicy::human_default(),
        )
        .expect("human may unlock, edit and keep the element unlocked");
    assert_eq!(changed, vec![id]);
    let committed = editor.project.elements[0].clone();
    let Shape::Wall {
        height: committed_height,
        ..
    } = committed.shape
    else {
        panic!("fixture element is a wall")
    };
    assert_eq!(committed_height, 4.5);
    assert_eq!(committed.semantic_key.as_deref(), Some("w1a.wall"));
    assert_eq!(committed.scope.as_deref(), Some("envelope"));
    assert!(!committed.manual_lock);
    assert_eq!(editor.undo.len(), 1, "one transaction, one history entry");
    editor
        .undo_with_policy(&bypass_policy())
        .expect("bypassing human may undo the transaction");
    assert_eq!(editor.project, original);
    editor.redo_with_policy(&bypass_policy()).unwrap();
    assert_eq!(editor.project.elements[0], committed);
}

#[test]
fn element_settings_atomic_new_lock_is_applied_last_in_one_undo() {
    let mut editor = fixture();
    let original = editor.project.clone();
    let mut target = original.elements[0].clone();
    target.manual_lock = true;
    height(&mut target, 4.5);
    let changed = editor
        .apply_element_settings_atomic(
            &target,
            governance(None, Some(true), None),
            &MutationPolicy::human_default(),
        )
        .expect("geometry commits while unlocked, then the new lock lands last");
    assert_eq!(changed, vec![original.elements[0].id]);
    assert_eq!(editor.undo.len(), 1);
    let committed = editor.project.elements[0].clone();
    assert!(committed.manual_lock);
    editor.undo_with_policy(&bypass_policy()).unwrap();
    assert_eq!(editor.project, original);
    editor.redo_with_policy(&bypass_policy()).unwrap();
    assert_eq!(editor.project.elements[0], committed);
}

#[test]
fn element_settings_atomic_rejects_without_partial_write() {
    // Unknown identity.
    let mut editor = fixture();
    let mut missing = editor.project.elements[0].clone();
    missing.id = 9_999;
    let baseline = editor.project.clone();
    let revision = editor.revision;
    let err = editor
        .apply_element_settings_atomic(
            &missing,
            governance(None, None, None),
            &MutationPolicy::human_default(),
        )
        .unwrap_err();
    assert_eq!(err.code, "ELEMENT_NOT_FOUND");
    assert_eq!(editor.project, baseline);
    assert_eq!(editor.revision, revision);
    assert!(editor.undo.is_empty());

    // Invalid geometry is rejected by the candidate validation, never committed.
    let mut editor = fixture();
    let baseline = editor.project.clone();
    let revision = editor.revision;
    let mut invalid = baseline.elements[0].clone();
    height(&mut invalid, -1.);
    let err = editor
        .apply_element_settings_atomic(
            &invalid,
            governance(None, None, None),
            &MutationPolicy::human_default(),
        )
        .unwrap_err();
    assert_eq!(err.code, "VALIDATION_FAILED");
    assert_eq!(editor.project, baseline);
    assert_eq!(editor.revision, revision);
    assert!(editor.undo.is_empty());

    // A governance rejection on a later step must not keep the earlier unlock.
    let mut editor = fixture();
    editor.project.elements[0].manual_lock = true;
    editor.project.elements[1].semantic_key = Some("taken".into());
    let baseline = editor.project.clone();
    let revision = editor.revision;
    let mut target = baseline.elements[0].clone();
    target.manual_lock = false;
    height(&mut target, 4.2);
    let err = editor
        .apply_element_settings_atomic(
            &target,
            governance(Some("taken"), Some(false), None),
            &MutationPolicy::human_default(),
        )
        .unwrap_err();
    assert_eq!(err.code, "SEMANTIC_KEY_CONFLICT");
    assert_eq!(editor.project, baseline);
    assert_eq!(editor.revision, revision);
    assert!(editor.undo.is_empty());

    // An agent may not use the unlock step to reach a locked element.
    let mut editor = fixture();
    editor.project.elements[0].manual_lock = true;
    let baseline = editor.project.clone();
    let mut target = baseline.elements[0].clone();
    target.manual_lock = false;
    height(&mut target, 4.2);
    let err = editor
        .apply_element_settings_atomic(
            &target,
            governance(None, Some(false), None),
            &MutationPolicy::agent_default(),
        )
        .unwrap_err();
    assert_eq!(err.code, "ELEMENT_MANUAL_LOCKED");
    assert_eq!(editor.project, baseline);
    assert!(editor.undo.is_empty());
}

#[test]
fn atomic_commands_midway_failure_leaves_zero_half_commit() {
    let mut editor = fixture();
    let id = editor.project.elements[0].id;
    let baseline = editor.project.clone();
    let revision = editor.revision;
    let mut edited = baseline.elements[0].clone();
    height(&mut edited, 4.2);
    let err = editor
        .apply_atomic_commands(
            vec![
                ModelCommand::UpdateElement { element: edited },
                ModelCommand::MoveElements {
                    ids: vec![id],
                    offset: Point::new(f64::INFINITY, 0.),
                },
            ],
            &MutationPolicy::human_default(),
        )
        .unwrap_err();
    assert_eq!(err.code, "VALIDATION_FAILED");
    assert_eq!(editor.project, baseline);
    assert_eq!(editor.revision, revision);
    assert!(editor.undo.is_empty());
}

#[test]
fn atomic_commands_success_is_one_undo_entry() {
    let mut editor = fixture();
    let ids = editor
        .project
        .elements
        .iter()
        .map(|element| element.id)
        .collect::<Vec<_>>();
    let baseline = editor.project.clone();
    let mut edited = baseline.elements[0].clone();
    height(&mut edited, 4.2);
    let changed = editor
        .apply_atomic_commands(
            vec![
                ModelCommand::UpdateElement { element: edited },
                ModelCommand::MoveElements {
                    ids: ids.clone(),
                    offset: Point::new(0., 1.),
                },
            ],
            &MutationPolicy::human_default(),
        )
        .unwrap();
    assert_eq!(changed, ids);
    assert_eq!(editor.undo.len(), 1);
    let after = editor.project.clone();
    let Shape::Wall {
        height: committed, ..
    } = editor.project.elements[0].shape
    else {
        panic!("fixture element is a wall")
    };
    assert_eq!(committed, 4.2);
    editor.undo();
    assert_eq!(editor.project, baseline);
    editor.redo();
    assert_eq!(editor.project, after);
}
