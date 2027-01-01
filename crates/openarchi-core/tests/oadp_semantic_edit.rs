//! Integration tests for `oa_apply_semantic_edit` atomic batch edits,
//! dry_run/idempotency, and lock mutual exclusion with oa_manage_design_locks.

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::drafting::{DraftingGeometry, DraftingSpec, DraftingStyle};
use openarchi_core::governance::{DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget};
use openarchi_core::model::{Material, Point, Project, Shape};
use openarchi_core::storage::{ProjectStorage, default_storage, new_document_identity};
use openarchi_core::zones::ZoneSpec;
use serde_json::{Value, json};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "oa-oadp-semantic-{label}-{}",
            &new_document_identity()[..12]
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn call(transport: &mut HeadlessTransport<'_>, method: &str, params: Option<Value>) -> Value {
    let mut frame = json!({ "method": method });
    if let Some(params) = params {
        frame["params"] = params;
    }
    transport.handle_line(&serde_json::to_vec(&frame).unwrap())
}
fn target_and_rev(transport: &mut HeadlessTransport<'_>) -> (Value, u64) {
    let target = call(transport, "get_target", None)["result"]["target"].clone();
    let rev = call(transport, "get_context", Some(target.clone()))["result"]["revision"]
        .as_u64()
        .expect("revision");
    (target, rev)
}
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
    vec![
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}
fn add_zone(
    project: &mut Project,
    name: &str,
    key: &str,
    purpose: &str,
    outline: Vec<Point>,
) -> u64 {
    let id = project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: ZoneSpec {
                surface: Default::default(),
                purpose: purpose.into(),
                outline,
                holes: vec![],
                height: 3.0,
                bottom_offset: 0.0,
                label_position: None,
            },
        },
    );
    let el = project.elements.iter_mut().find(|e| e.id == id).unwrap();
    el.name = name.into();
    el.semantic_key = Some(key.into());
    el.scope = Some("interior".into());
    id
}
fn fixture_project(with_human_lock: bool) -> Project {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0., 10.),
            end: Point::new(8., 10.),
            thickness: 0.2,
            height: 3.0,
        },
    );
    {
        let el = project.elements.iter_mut().find(|e| e.id == wall).unwrap();
        el.name = "West wall".into();
        el.semantic_key = Some("wall.west".into());
        el.scope = Some("envelope".into());
    }
    add_zone(
        &mut project,
        "Office",
        "zone.office",
        "office",
        rect(0., 0., 4., 4.),
    );
    add_zone(
        &mut project,
        "Lobby",
        "zone.lobby",
        "lobby",
        rect(5., 0., 9., 4.),
    );
    let column = project.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(2., 6.),
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.0,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    {
        let el = project
            .elements
            .iter_mut()
            .find(|e| e.id == column)
            .unwrap();
        el.name = "Column A".into();
        el.semantic_key = Some("col.a".into());
        el.scope = Some("structure".into());
    }
    let drafting = project.add(
        0,
        Material::Concrete,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Path {
                    points: vec![Point::new(1., 1.), Point::new(2., 1.)],
                    arcs: vec![None],
                },
                style: DraftingStyle::default(),
                source_identity: Some("0/A".into()),
            },
        },
    );
    {
        let el = project
            .elements
            .iter_mut()
            .find(|e| e.id == drafting)
            .unwrap();
        el.name = "CAD line".into();
        el.scope = Some("cad".into());
    }
    if with_human_lock {
        project.design_locks = DesignLockSet {
            locks: vec![DesignLock {
                lock_id: "lock.human.col".into(),
                kind: LockKind::GeometryLock,
                owner: LockOwner::Human,
                target: LockTarget::Element {
                    semantic_key: Some("col.a".into()),
                    element_id: None,
                },
                reason: Some("human protected column".into()),
            }],
        };
    }
    project
}
fn setup_host(project: Project, dir: &TempDir) -> ApplicationHost {
    let project_dir = dir.0.join("project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");
    let store = default_storage();
    store
        .save_document(&project, &model_file, &new_document_identity())
        .unwrap();
    let (loaded, version, id) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(loaded);
    if let Some(id) = id {
        host.document.editor.adopt_document_identity(id).unwrap();
    }
    host.document.editor.bind_file_generation(version.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    host
}
fn with_transport<R>(
    host: &mut ApplicationHost,
    dir: &TempDir,
    test: impl FnOnce(&mut HeadlessTransport<'_>) -> R,
) -> R {
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    let model_file = project_dir.join("model.openarchi.json");
    let mut transport = HeadlessTransport::attach(
        host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir),
        },
    )
    .unwrap();
    transport.bind_file(model_file);
    test(&mut transport)
}

#[test]
fn semantic_edit_dry_run_commit_undo_redo_and_idempotency() {
    let dir = TempDir::new("flow");
    let mut host = setup_host(fixture_project(false), &dir);
    let before = host.document.editor.project.clone();
    let revision = host.document.editor.revision;
    let payload = json!({
        "selector": {"kinds": ["Zone"], "scopes": ["interior"]},
        "patch": {"height_m": 3.4, "purpose": "workspace"}
    });
    let dry = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let mut p = payload.clone();
        p["target"] = target;
        p["expected_revision"] = json!(rev);
        p["dry_run"] = json!(true);
        call(transport, "oa_apply_semantic_edit", Some(p))
    });
    assert_eq!(dry["result"]["status"], "dry_run", "{dry}");
    assert_eq!(dry["result"]["applied"], false);
    assert_eq!(dry["result"]["matched_count"], 2);
    assert_eq!(dry["result"]["changed_ids"], json!([2, 3]));
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(host.document.editor.undo.len(), 0);

    let applied = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let mut p = payload.clone();
        p["target"] = target;
        p["expected_revision"] = json!(rev);
        p["dry_run"] = json!(false);
        p["idempotency_key"] = json!("sem-edit-1");
        let first = call(transport, "oa_apply_semantic_edit", Some(p.clone()));
        let (_target2, rev2) = target_and_rev(transport);
        let mut replay_payload = p.clone();
        replay_payload["expected_revision"] = json!(rev2);
        let replay = call(transport, "oa_apply_semantic_edit", Some(replay_payload));
        assert_eq!(replay, first, "same key+payload returns prior receipt");
        let mut conflict = p;
        conflict["expected_revision"] = json!(rev2);
        conflict["patch"]["height_m"] = json!(5.0);
        let refused = call(transport, "oa_apply_semantic_edit", Some(conflict));
        assert_eq!(
            refused["error"]["code"], "IDEMPOTENCY_KEY_CONFLICT",
            "{refused}"
        );
        first
    });
    assert_eq!(applied["result"]["status"], "updated", "{applied}");
    assert_eq!(applied["result"]["applied"], true);
    assert_eq!(applied["result"]["matched_count"], 2);
    for id in [2u64, 3u64] {
        let el = host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap();
        let Shape::Zone { spec } = &el.shape else {
            panic!("zone expected")
        };
        assert_eq!(spec.height, 3.4);
        assert_eq!(spec.purpose, "workspace");
    }
    assert_eq!(host.document.editor.undo.len(), 1);
    let after = host.document.editor.project.clone();
    host.document.editor.undo();
    assert_eq!(host.document.editor.project, before);
    host.document.editor.redo();
    assert_eq!(host.document.editor.project, after);
}

#[test]
fn semantic_edit_selectors_are_strict_and_atomic() {
    let dir = TempDir::new("selectors");
    let mut host = setup_host(fixture_project(false), &dir);
    let before = host.document.editor.project.clone();
    let results = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let dry = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": true,
                "selector": {"semantic_keys": ["zone.office"]},
                "patch": {"bottom_offset_m": 0.3}
            })),
        );
        let anchor_dry = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": true,
                "selector": {"source_anchors": ["0/A"]},
                "patch": {"height_m": 2.5}
            })),
        );
        let source_key = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": true,
                "selector": {"source_anchors": ["zone.lobby"]},
                "patch": {"height_m": 2.8}
            })),
        );
        let mixed = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": false,
                "idempotency_key": "atomic-1",
                "selector": {"kinds": ["Zone", "Wall"]},
                "patch": {"purpose": "shared"}
            })),
        );
        let empty_selector = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev,
                "selector": {}, "patch": {"height_m": 3.1}, "dry_run": true
            })),
        );
        let empty_patch = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev,
                "selector": {"semantic_keys": ["zone.office"]}, "patch": {}, "dry_run": true
            })),
        );
        let no_match = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev,
                "selector": {"semantic_keys": ["missing"]}, "patch": {"height_m": 3.1}, "dry_run": true
            })),
        );
        (
            dry,
            anchor_dry,
            source_key,
            mixed,
            empty_selector,
            empty_patch,
            no_match,
        )
    });
    let (dry, anchor_dry, source_key, mixed, empty_selector, empty_patch, no_match) = results;
    assert_eq!(dry["result"]["matched_ids"], json!([2]), "{dry}");
    assert_eq!(
        anchor_dry["error"]["code"], "UNSUPPORTED_SEMANTIC_PARAMETER",
        "drafting primitive has no height_m; {anchor_dry}"
    );
    assert!(
        anchor_dry["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Element 5"),
        "{anchor_dry}"
    );
    assert_eq!(
        source_key["result"]["matched_ids"],
        json!([3]),
        "{source_key}"
    );
    assert_eq!(
        mixed["error"]["code"], "UNSUPPORTED_SEMANTIC_PARAMETER",
        "{mixed}"
    );
    assert_eq!(empty_selector["error"]["code"], "EMPTY_SEMANTIC_SELECTOR");
    assert_eq!(empty_patch["error"]["code"], "EMPTY_SEMANTIC_PATCH");
    assert_eq!(no_match["error"]["code"], "NO_MATCHING_ELEMENTS");
    assert_eq!(host.document.editor.project, before, "atomic rejection");
    assert_eq!(host.document.editor.undo.len(), 0);
}

#[test]
fn semantic_edit_hard_rejects_agent_and_human_locks_with_owner_and_unlock_enables_write() {
    let dir = TempDir::new("agent-lock");
    let mut host = setup_host(fixture_project(false), &dir);
    let before_elements = host.document.editor.project.elements.clone();
    with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let lock = call(
            transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target, "expected_revision": rev,
                "action": "lock", "lock_id": "lock.agent.office",
                "kind": "geometry_lock",
                "lock_target": {"type": "region", "story": 0, "polygon": [[0,0],[4,0],[4,4],[0,4]]},
                "dry_run": false, "idempotency_key": "lock-agent-1"
            })),
        );
        assert_eq!(lock["result"]["status"], "locked", "{lock}");
    });
    with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let blocked = call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": false,
                "idempotency_key": "sem-locked-1",
                "selector": {"semantic_keys": ["zone.office"]},
                "patch": {"height_m": 4.1}
            })),
        );
        assert_eq!(
            blocked["error"]["code"], "DESIGN_LOCK_VIOLATION",
            "{blocked}"
        );
        assert_eq!(blocked["error"]["lock_id"], "lock.agent.office");
        assert_eq!(blocked["error"]["lock_owner"], "agent");
        assert_eq!(
            blocked["error"]["avoidance_boundary"],
            json!([[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]])
        );
    });
    assert_eq!(host.document.editor.project.elements, before_elements);
    assert_eq!(
        host.document.editor.undo.len(),
        1,
        "only the lock operation"
    );
    with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let unlocked = call(
            transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target, "expected_revision": rev,
                "action": "unlock", "lock_id": "lock.agent.office",
                "dry_run": false, "idempotency_key": "lock-agent-2"
            })),
        );
        assert_eq!(unlocked["result"]["status"], "unlocked", "{unlocked}");
    });
    let allowed = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": false,
                "idempotency_key": "sem-unlocked-1",
                "selector": {"semantic_keys": ["zone.office"]},
                "patch": {"height_m": 4.1}
            })),
        )
    });
    assert_eq!(allowed["result"]["status"], "updated", "{allowed}");
    assert_eq!(host.document.editor.undo.len(), 3);

    let dir = TempDir::new("human-lock");
    let mut host = setup_host(fixture_project(true), &dir);
    let before = host.document.editor.project.clone();
    let blocked = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        call(
            transport,
            "oa_apply_semantic_edit",
            Some(json!({
                "target": target, "expected_revision": rev, "dry_run": true,
                "selector": {"semantic_keys": ["col.a"]},
                "patch": {"height_m": 4.0}
            })),
        )
    });
    assert_eq!(
        blocked["error"]["code"], "DESIGN_LOCK_VIOLATION",
        "{blocked}"
    );
    assert_eq!(blocked["error"]["lock_id"], "lock.human.col");
    assert_eq!(blocked["error"]["lock_owner"], "human");
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.document.editor.undo.len(), 0);
}

#[test]
fn semantic_edit_returns_proposal_apply_receipt_with_stable_fingerprint() {
    let dir = TempDir::new("receipt");
    let mut host = setup_host(fixture_project(false), &dir);
    let before = host.document.editor.project.clone();
    let payload = json!({
        "selector": {"kinds": ["Zone"], "scopes": ["interior"]},
        "patch": {"height_m": 3.6, "purpose": "receipt-room"}
    });
    let first = with_transport(&mut host, &dir, |transport| {
        let (target, rev) = target_and_rev(transport);
        let mut p = payload.clone();
        p["target"] = target;
        p["expected_revision"] = json!(rev);
        p["idempotency_key"] = json!("receipt-edit-1");
        call(transport, "oa_apply_semantic_edit", Some(p))
    });
    let receipt = &first["result"]["receipt"];
    assert_eq!(receipt["operation_kind"], "proposal_apply", "{first}");
    assert_eq!(receipt["apply_id"], "receipt-edit-1");
    assert_eq!(receipt["affected"]["added"].as_array().unwrap().len(), 0);
    assert_eq!(receipt["affected"]["removed"].as_array().unwrap().len(), 0);
    assert_eq!(receipt["affected"]["modified"].as_array().unwrap().len(), 2);
    assert!(
        receipt["affected"]["modified"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["id"].as_u64().is_some() && item["description"].as_str().is_some())
    );
    assert_eq!(receipt["property_diff"]["modified"], 2);
    assert!(
        receipt["property_diff"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["field"] == "height_m"
                && change["before"] == 3.0
                && change["after"] == 3.6)
    );
    assert_eq!(receipt["undo_ref"]["in_undo_stack"], true);
    assert_eq!(
        receipt["undo_ref"]["command_id"],
        "oadp-semantic-receipt-edit-1"
    );
    assert_eq!(receipt["undo_ref"]["revision_before"], 0);
    assert_eq!(receipt["undo_ref"]["revision_after"], 1);
    let input_digest = receipt["input_digest"].as_str().unwrap().to_owned();
    let fingerprint = receipt["replay_fingerprint"].as_str().unwrap().to_owned();
    assert_eq!(input_digest.len(), 64);
    assert_eq!(fingerprint.len(), 64);
    assert!(!first.to_string().contains("timestamp"));
    assert!(first["result"]["receipt"].get("timestamp").is_none());

    host.document.editor.undo();
    assert_eq!(host.document.editor.project, before);

    let dir2 = TempDir::new("receipt-second");
    let mut host2 = setup_host(fixture_project(false), &dir2);
    let second = with_transport(&mut host2, &dir2, |transport| {
        let (target, rev) = target_and_rev(transport);
        let mut p = payload.clone();
        p["target"] = target;
        p["expected_revision"] = json!(rev);
        p["idempotency_key"] = json!("receipt-edit-2");
        call(transport, "oa_apply_semantic_edit", Some(p))
    });
    let second_receipt = &second["result"]["receipt"];
    assert_eq!(second_receipt["apply_id"], "receipt-edit-2", "{second}");
    assert_eq!(
        second_receipt["input_digest"].as_str().unwrap(),
        input_digest,
        "same semantic input must have same input digest"
    );
    assert_eq!(
        second_receipt["replay_fingerprint"].as_str().unwrap(),
        fingerprint,
        "same input and operation sequence must have same replay fingerprint"
    );
    assert_eq!(
        second_receipt["property_diff"], receipt["property_diff"],
        "same input must produce the same property diff summary"
    );
    host2.document.editor.undo();
    assert_eq!(host2.document.editor.project, before);
}
