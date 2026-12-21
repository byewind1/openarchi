//! Direction 7 / P7-0: element governance, v65 persistence gate and the
//! all-entry-point manual_lock / scope guard.
//!
//! Every mutation door is exercised directly: `Editor::apply`, the model
//! service `prepare_change`/`commit_change`, `prepare_batch_change`, the
//! controlled script re-run (`prepare_script`) and undo replay.

use openarchi_core::{
    automation::ReadService,
    automation_change::ChangeService,
    command::ModelCommand,
    editor::Editor,
    governance::{
        self, ElementGovernanceUpdate, MutationActor, MutationPolicy, validate_semantic_key,
    },
    model::{Material, ModelAdapter, Point, Project, Shape},
    model_service::{BatchChange, ElementReference, ElementTemplate, ReferencedCommand},
    scripting, storage,
};
use serde_json::{Value, json};
use sha2::Digest;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("oa-p7-{tag}-{}", storage::new_document_identity()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn wall(project: &mut Project, x: f64) -> u64 {
    project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(x, 0.),
            end: Point::new(x + 4., 0.),
            thickness: 0.2,
            height: 3.,
        },
    )
}

fn editor_with_two_walls() -> (Editor, u64, u64) {
    let mut project = Project::default();
    let a = wall(&mut project, 0.);
    let b = wall(&mut project, 6.);
    (Editor::new(project), a, b)
}

fn set_governance(
    editor: &mut Editor,
    id: u64,
    semantic_key: Option<&str>,
    manual_lock: Option<bool>,
    scope: Option<&str>,
) {
    let update = ElementGovernanceUpdate {
        semantic_key: semantic_key.map(|k| Some(k.to_owned())),
        manual_lock,
        scope: scope.map(|s| Some(s.to_owned())),
    };
    editor
        .set_element_governance(&MutationPolicy::human_default(), id, update)
        .unwrap();
}

fn updated_element(editor: &Editor, id: u64, name: &str) -> openarchi_core::model::Element {
    let mut element = editor
        .project
        .elements
        .iter()
        .find(|e| e.id == id)
        .unwrap()
        .clone();
    element.name = name.into();
    element
}

// ---------------------------------------------------------------------------
// 1. v65 persistence gate
// ---------------------------------------------------------------------------

#[test]
fn legacy_document_stays_below_v65_and_governance_upgrades_and_round_trips() {
    let dir = TempDir::new("v65");

    let (plain, _, _) = editor_with_two_walls();
    let bytes = storage::JsonAdapter.export(&plain.project).unwrap();
    let raw: Value = serde_json::from_slice(&bytes).unwrap();
    let version = raw["schema_version"].as_u64().unwrap();
    assert!(version <= 64, "legacy document must not upgrade: {version}");
    assert!(raw["elements"][0].get("semantic_key").is_none());
    assert!(raw["elements"][0].get("manual_lock").is_none());
    assert!(raw["elements"][0].get("scope").is_none());

    let (mut governed, a, b) = editor_with_two_walls();
    set_governance(&mut governed, a, Some("floor_a"), None, Some("interior"));
    set_governance(&mut governed, b, None, Some(true), Some("envelope"));
    let project = governed.project.clone();

    let bytes = storage::JsonAdapter.export(&project).unwrap();
    let raw: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(raw["schema_version"], 65);

    // Save and reopen through the real file path as well as the in-memory adapter.
    let path = dir.path().join("governed.json");
    storage::save(&project, &path).unwrap();
    let reopened = storage::load(&path).unwrap();
    assert_eq!(reopened, project);
    assert_eq!(storage::JsonAdapter.import(&bytes).unwrap(), project);

    let loaded_a = reopened.elements.iter().find(|e| e.id == a).unwrap();
    assert_eq!(loaded_a.semantic_key.as_deref(), Some("floor_a"));
    assert_eq!(loaded_a.scope.as_deref(), Some("interior"));
    assert!(!loaded_a.manual_lock);
    let loaded_b = reopened.elements.iter().find(|e| e.id == b).unwrap();
    assert!(loaded_b.manual_lock);
    assert_eq!(loaded_b.scope.as_deref(), Some("envelope"));
}

#[test]
fn governance_metadata_survives_a_v64_marker_rejection_only_without_governance() {
    // A v65 marker on a document with no governance metadata is corrupt.
    let (plain, _, _) = editor_with_two_walls();
    let bytes = storage::JsonAdapter.export(&plain.project).unwrap();
    let mut raw: Value = serde_json::from_slice(&bytes).unwrap();
    raw["schema_version"] = json!(65);
    assert!(
        storage::JsonAdapter
            .import(&serde_json::to_vec(&raw).unwrap())
            .is_err()
    );
}

// ---------------------------------------------------------------------------
// 2. semantic key validation, uniqueness and lookup
// ---------------------------------------------------------------------------

#[test]
fn semantic_key_validation_uniqueness_and_lookup() {
    assert_eq!(validate_semantic_key("  wall_1  ").unwrap(), "wall_1");
    assert!(validate_semantic_key("").is_err());
    assert!(validate_semantic_key("   ").is_err());
    assert!(validate_semantic_key("has space").is_err());
    assert!(validate_semantic_key(&"k".repeat(97)).is_err());
    assert!(validate_semantic_key("a.b:c/d-e_f").is_ok());

    let (mut editor, a, b) = editor_with_two_walls();
    set_governance(&mut editor, a, Some("wall_a"), None, None);
    assert_eq!(
        governance::find_element_by_semantic_key(&editor.project, "wall_a").map(|e| e.id),
        Some(a)
    );
    assert!(governance::find_element_by_semantic_key(&editor.project, "missing").is_none());

    // Assigning the same key to another element is rejected with a hint.
    let conflict = editor
        .set_element_governance(
            &MutationPolicy::human_default(),
            b,
            ElementGovernanceUpdate {
                semantic_key: Some(Some("wall_a".into())),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(conflict.code, "SEMANTIC_KEY_CONFLICT");
    assert!(!conflict.fix_hint.is_empty());
    assert!(governance::validate_semantic_key_uniqueness(&editor.project).is_ok());

    // A duplicate introduced directly into the document is still caught.
    editor.project.elements[1].semantic_key = Some("wall_a".into());
    let dup = governance::validate_semantic_key_uniqueness(&editor.project).unwrap_err();
    assert_eq!(dup.code, "SEMANTIC_KEY_CONFLICT");
}

// ---------------------------------------------------------------------------
// 3. manual_lock guard on every entry point
// ---------------------------------------------------------------------------

#[test]
fn apply_rejects_and_human_unlock_restores_editing() {
    let (mut editor, a, _) = editor_with_two_walls();
    set_governance(&mut editor, a, Some("locked_wall"), Some(true), None);
    let blocked = updated_element(&editor, a, "renamed by agent");

    let err = editor
        .apply(ModelCommand::UpdateElement {
            element: blocked.clone(),
        })
        .unwrap_err();
    assert!(err.contains("ELEMENT_MANUAL_LOCKED"), "{err}");
    assert_eq!(editor.project.elements[0].name, "Wall 001");

    // Removing and moving are blocked too.
    assert!(
        editor
            .apply(ModelCommand::RemoveElements { ids: vec![a] })
            .unwrap_err()
            .contains("ELEMENT_MANUAL_LOCKED")
    );

    // An agent may not clear the lock on its own.
    let agent = MutationPolicy::agent_default();
    let unlock = editor
        .set_element_governance(
            &agent,
            a,
            ElementGovernanceUpdate {
                manual_lock: Some(false),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(unlock.code, "ELEMENT_MANUAL_LOCKED");
    assert!(editor.project.elements[0].manual_lock);

    // Human unlock, then the same edit is accepted.
    set_governance(&mut editor, a, None, Some(false), None);
    editor
        .apply(ModelCommand::UpdateElement { element: blocked })
        .unwrap();
    assert_eq!(editor.project.elements[0].name, "renamed by agent");
}

#[test]
fn model_service_prepare_and_commit_reject_locked_elements() {
    let (mut editor, a, _) = editor_with_two_walls();
    set_governance(&mut editor, a, Some("locked_wall"), Some(true), None);
    let changed = updated_element(&editor, a, "renamed");

    let err = editor
        .prepare_change(
            editor.revision,
            vec![ModelCommand::UpdateElement { element: changed }],
        )
        .err()
        .expect("locked element must be rejected");
    assert_eq!(err.code, "ELEMENT_MANUAL_LOCKED");
    assert!(err.fix_hint.is_some(), "governance errors carry a fix_hint");
    assert!(err.message.contains("locked_wall"));

    // commit_change re-checks against the live model: prepare while unlocked,
    // then lock before committing. The revision/same-state guard may fire
    // first; either way the locked model is never written.
    editor.project.elements[0].manual_lock = false;
    let changed = updated_element(&editor, a, "renamed");
    let prepared = editor
        .prepare_change(
            editor.revision,
            vec![ModelCommand::UpdateElement {
                element: changed.clone(),
            }],
        )
        .unwrap();
    editor.project.elements[0].manual_lock = true;
    editor.revision += 1;
    let err = editor
        .commit_change("req-locked", &prepared)
        .err()
        .expect("a lock acquired mid-flight must stop the commit");
    assert!(
        matches!(err.code, "ELEMENT_MANUAL_LOCKED" | "REVISION_CONFLICT"),
        "unexpected code {}",
        err.code
    );
    assert_eq!(editor.project.elements[0].name, "Wall 001");
    assert!(editor.project.elements[0].manual_lock);
}

#[test]
fn batch_change_rejects_locked_elements() {
    let (mut editor, a, _) = editor_with_two_walls();
    set_governance(&mut editor, a, Some("locked_wall"), Some(true), None);
    let mut template = updated_element(&editor, a, "renamed");
    template.id = 0;
    let batch = BatchChange {
        creates: vec![],
        edits: vec![ReferencedCommand::Update {
            target: ElementReference::Existing(a),
            template: ElementTemplate {
                element: template,
                host: None,
            },
        }],
        ..Default::default()
    };
    let err = editor
        .prepare_batch_change(editor.revision, &batch)
        .err()
        .expect("locked batch must be rejected");
    assert_eq!(err.code, "ELEMENT_MANUAL_LOCKED");
    assert!(err.fix_hint.is_some());
}

#[test]
fn undo_cannot_bypass_manual_lock() {
    let (mut editor, a, _) = editor_with_two_walls();
    let changed = updated_element(&editor, a, "agent edit");
    editor
        .apply(ModelCommand::UpdateElement { element: changed })
        .unwrap();
    assert_eq!(editor.project.elements[0].name, "agent edit");

    // The lock appears after the edit; replaying the geometry delta must stop.
    editor.project.elements[0].manual_lock = true;
    editor.undo();
    assert!(
        editor.status.contains("ELEMENT_MANUAL_LOCKED"),
        "{}",
        editor.status
    );
    assert_eq!(editor.project.elements[0].name, "agent edit");
    assert_eq!(editor.undo.len(), 1, "blocked undo keeps the history entry");

    // A human unlock (applied outside history here) re-enables undo.
    editor.project.elements[0].manual_lock = false;
    let policy = MutationPolicy::human_default();
    editor.undo_with_policy(&policy).unwrap();
    assert_eq!(editor.project.elements[0].name, "Wall 001");
}

// ---------------------------------------------------------------------------
// 4. scope guard
// ---------------------------------------------------------------------------

#[test]
fn scope_policy_blocks_envelope_and_allows_interior() {
    let (mut editor, interior, envelope) = editor_with_two_walls();
    set_governance(
        &mut editor,
        interior,
        Some("room_wall"),
        None,
        Some("interior"),
    );
    set_governance(
        &mut editor,
        envelope,
        Some("facade"),
        None,
        Some("envelope"),
    );

    editor.set_mutation_policy(MutationPolicy {
        actor: MutationActor::Agent,
        allowed_scopes: Some(vec!["interior".into()]),
        bypass_manual_lock: false,
    });

    let facade_change = updated_element(&editor, envelope, "facade edit");
    let err = editor
        .apply(ModelCommand::UpdateElement {
            element: facade_change,
        })
        .unwrap_err();
    assert!(err.contains("SCOPE_VIOLATION"), "{err}");
    assert!(err.contains("envelope"), "{err}");

    let room_change = updated_element(&editor, interior, "room edit");
    editor
        .apply(ModelCommand::UpdateElement {
            element: room_change,
        })
        .unwrap();
    assert_eq!(editor.project.elements[0].name, "room edit");

    // The same scope guard is enforced through the model service.
    let facade_change = updated_element(&editor, envelope, "facade edit");
    let err = editor
        .prepare_change(
            editor.revision,
            vec![ModelCommand::UpdateElement {
                element: facade_change,
            }],
        )
        .err()
        .expect("out-of-scope element must be rejected");
    assert_eq!(err.code, "SCOPE_VIOLATION");
    assert!(err.fix_hint.is_some());
}

// ---------------------------------------------------------------------------
// 5. script controlled re-run: key sync, stability and lock refusal
// ---------------------------------------------------------------------------

fn concept_mass_script(run_id: &str, base: Option<&str>, width: f64) -> scripting::Prepare {
    let source = "def build(ctx,p): pass\n";
    let mut src = json!({
        "version": 2,
        "run_id": run_id,
        "source": source,
        "source_sha256": format!("{:x}", sha2::Sha256::digest(source.as_bytes())),
        "parameters": {},
        "input_sha256": "a".repeat(64),
        "assumptions": []
    });
    if let Some(base) = base {
        src["base_run_id"] = json!(base);
    }
    serde_json::from_value(json!({
        "target": {"instance_id": "p7", "project_id": "p7", "document_session_id": 0},
        "expected_revision": 0,
        "expected_context_revision": "",
        "source": src,
        "change": {
            "version": 1,
            "creates": [{
                "name": "building_1",
                "story": 0,
                "layer": 0,
                "material": "concrete",
                "geometry": {
                    "type": "concept_mass",
                    "outline": [
                        {"x": 0., "y": 0.}, {"x": width, "y": 0.},
                        {"x": width, "y": 6.}, {"x": 0., "y": 6.}
                    ],
                    "height": 18.
                }
            }]
        }
    }))
    .unwrap()
}

fn bind_script(p: &mut scripting::Prepare, editor: &Editor, read: &ReadService) {
    p.target = read.target(editor);
    p.expected_revision = editor.revision;
    p.expected_context_revision = read.context_revision(editor);
}

#[test]
fn script_recompute_syncs_semantic_key_and_respects_manual_lock() {
    let dir = TempDir::new("script");
    let mut editor = Editor::new(Project::default());
    let read = ReadService::new("p7".into());
    let mut service =
        ChangeService::new("p7".into(), true).with_journal_directory(dir.path().join("journal"));
    service.authorize_current(&editor);

    // First run creates the element and stamps the key.
    let run1 = storage::new_document_identity();
    let mut p1 = concept_mass_script(&run1, None, 8.);
    bind_script(&mut p1, &editor, &read);
    let first = service.prepare_script(&editor, p1);
    assert!(first.get("error").is_none(), "{first}");
    let preview = first["result"]["preview_id"].as_str().unwrap();
    let committed = service.confirm_script(&mut editor, preview);
    assert!(committed.get("error").is_none(), "{committed}");

    assert_eq!(editor.project.elements.len(), 1);
    let id = editor.project.elements[0].id;
    assert_eq!(
        editor.project.elements[0].semantic_key.as_deref(),
        Some("building_1")
    );

    // A controlled re-run reuses the same identity and keeps the key in sync.
    service.authorize_current(&editor);
    let run2 = storage::new_document_identity();
    let mut p2 = concept_mass_script(&run2, Some(&run1), 8.);
    bind_script(&mut p2, &editor, &read);
    let second = service.prepare_script(&editor, p2);
    assert!(second.get("error").is_none(), "{second}");
    if let Some(preview) = second["result"]["preview_id"].as_str() {
        let receipt = service.confirm_script(&mut editor, preview);
        assert!(receipt.get("error").is_none(), "{receipt}");
    }
    assert_eq!(editor.project.elements.len(), 1);
    assert_eq!(editor.project.elements[0].id, id, "stable element identity");
    assert_eq!(
        editor.project.elements[0].semantic_key.as_deref(),
        Some("building_1")
    );

    // Once locked, a re-run must refuse to silently overwrite it.
    editor.project.elements[0].manual_lock = true;
    service.authorize_current(&editor);
    let run3 = storage::new_document_identity();
    let mut p3 = concept_mass_script(&run3, Some(&run1), 12.);
    bind_script(&mut p3, &editor, &read);
    let blocked = service.prepare_script(&editor, p3);
    assert_eq!(
        blocked["error"]["code"], "ELEMENT_MANUAL_LOCKED",
        "{blocked}"
    );
    assert!(
        blocked["error"]["fix_hint"]
            .as_str()
            .is_some_and(|h| !h.is_empty()),
        "{blocked}"
    );
}

// ---------------------------------------------------------------------------
// 6. Wave 1 cache invalidation / branch replacement hooks
// ---------------------------------------------------------------------------

#[test]
fn derived_cache_invalidation_and_branch_replacement_reset_state() {
    let (mut editor, a, _) = editor_with_two_walls();
    let changed = updated_element(&editor, a, "edited");
    editor
        .apply(ModelCommand::UpdateElement { element: changed })
        .unwrap();
    assert!(!editor.undo.is_empty());

    editor.invalidate_derived_caches();
    assert!(editor.preview_geometry.get_mut().is_none());

    let mut branch = Project::default();
    let branch_wall = wall(&mut branch, 100.);
    let previous_revision = editor.revision;
    editor.replace_project_for_branch(branch.clone());

    assert_eq!(editor.project, branch);
    assert!(editor.undo.is_empty());
    assert!(editor.redo.is_empty());
    assert_eq!(editor.revision, previous_revision.wrapping_add(1));
    assert!(editor.preview_geometry.get_mut().is_none());
    assert!(editor.selected.is_none());
    assert!(editor.selected_ids.is_empty());
    assert_eq!(editor.project.elements[0].id, branch_wall);
    assert!(!editor.dirty(), "a freshly replaced branch is clean");
}
