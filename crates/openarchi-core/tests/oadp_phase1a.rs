//! OADP Phase 1A integration tests:
//! - `oa_inspect_design_context` (scope/story filter, concise <= 4KB, detailed)
//! - `oa_define_program_graph` (quantitative Steering Errors, dry_run, idempotency, undo, v66 storage)
//! - `oa_manage_design_locks` (human lock kernel hard-rejection with lock_id + avoidance_boundary)
//! - `oa_lowlevel_catalog_exec` (search_and_describe, $ref batch chaining, atomic rollback, undo)

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::governance::{
    DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget, MutationPolicy,
};
use openarchi_core::model::Project;
use openarchi_core::storage::{ProjectStorage, default_storage, new_document_identity};
use serde_json::{Value, json};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "oa-oadp-1a-{label}-{}",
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
    let line = serde_json::to_vec(&frame).unwrap();
    transport.handle_line(&line)
}

fn target_and_rev(transport: &mut HeadlessTransport<'_>) -> (Value, u64) {
    let target = call(transport, "get_target", None)["result"]["target"].clone();
    let rev = call(transport, "get_context", Some(target.clone()))["result"]["revision"]
        .as_u64()
        .expect("revision");
    (target, rev)
}

fn new_host(dir: &TempDir) -> (ApplicationHost, PathBuf, PathBuf) {
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");
    let store = default_storage();
    let identity = new_document_identity();
    store
        .save_document(&Project::default(), &model_file, &identity)
        .unwrap();
    let (project, version, id) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(project);
    if let Some(id) = id {
        host.document.editor.adopt_document_identity(id).unwrap();
    }
    host.document.editor.bind_file_generation(version.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    (host, project_dir, journal_dir)
}

#[test]
fn oadp_phase1a_context_program_locks_and_lowlevel_batch() {
    let dir = TempDir::new("main");
    let (mut host, project_dir, journal_dir) = new_host(&dir);
    let model_file = project_dir.join("model.openarchi.json");

    // 1. Human installs a region hard_lock directly via human_default()
    let human_lock = DesignLock {
        lock_id: "lock.human_core".into(),
        kind: LockKind::HardLock,
        owner: LockOwner::Human,
        target: LockTarget::Region {
            story: Some(0),
            polygon: vec![[10.0, 10.0], [16.0, 10.0], [16.0, 16.0], [10.0, 16.0]],
        },
        reason: Some("Protected core footprint".into()),
    };
    host.document
        .editor
        .set_design_locks(
            &MutationPolicy::human_default(),
            DesignLockSet {
                locks: vec![human_lock.clone()],
            },
        )
        .unwrap();
    host.operations
        .borrow_mut()
        .authorize_current(&host.document.editor);

    {
        let mut transport = HeadlessTransport::attach(
            &mut host,
            None,
            HeadlessOptions {
                write_enabled: true,
                journal_directory: Some(journal_dir.clone()),
                file_root: Some(project_dir.clone()),
            },
        )
        .unwrap();
        transport.bind_file(model_file.clone());

        let (target, rev) = target_and_rev(&mut transport);

        // 2. oa_inspect_design_context: concise <= 4096 B, scope + story filter
        let ctx_concise = call(
            &mut transport,
            "oa_inspect_design_context",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "scope": ["skeleton", "locks", "kpis", "branches"],
                "story_filter": 0,
                "response_format": "concise"
            })),
        );
        assert!(ctx_concise.get("result").is_some(), "{ctx_concise}");
        let bytes = ctx_concise["result"]["bytes"].as_u64().unwrap();
        assert!(bytes <= 4096, "concise context exceeded 4KB: {bytes}");
        assert_eq!(
            ctx_concise["result"]["context"]["locks"]["design_locks"][0]["lock_id"],
            "lock.human_core"
        );

        // 3. oa_define_program_graph: budget overflow returns quantitative Steering Error
        let over_budget = call(
            &mut transport,
            "oa_define_program_graph",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "dry_run": false,
                "idempotency_key": "prog-over-1",
                "spaces": [
                    {"key": "lobby", "label": "Lobby", "story": 0, "category": "public", "area_target_m2": 120.0},
                    {"key": "hall", "label": "Hall", "story": 0, "category": "public", "area_target_m2": 100.0}
                ],
                "relations": [],
                "zoning_limits": {"max_total_area_m2": 200.0, "circulation_allowance_pct": 10.0}
            })),
        );
        assert_eq!(
            over_budget["error"]["code"], "PROGRAM_AREA_OVER_BUDGET",
            "{over_budget}"
        );
        assert!(over_budget["error"]["measured"].is_string());
        assert!(over_budget["error"]["limit"].is_string());
        assert!(over_budget["error"]["suggested_fix"].is_string());

        // Contradictory relations rejected with Steering Error
        let contradiction = call(
            &mut transport,
            "oa_define_program_graph",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "dry_run": true,
                "spaces": [
                    {"key": "lobby", "label": "Lobby", "story": 0, "category": "public", "area_target_m2": 80.0},
                    {"key": "kitchen", "label": "Kitchen", "story": 0, "category": "service", "area_target_m2": 40.0}
                ],
                "relations": [
                    {"from": "lobby", "to": "kitchen", "type": "adjacent"},
                    {"from": "kitchen", "to": "lobby", "type": "separated"}
                ]
            })),
        );
        assert_eq!(
            contradiction["error"]["code"], "PROGRAM_RELATION_CONTRADICTION",
            "{contradiction}"
        );

        // dry_run does not mutate revision
        let prog_payload = json!({
            "target": target,
            "expected_revision": rev,
            "dry_run": true,
            "spaces": [
                {"key": "lobby", "label": "Lobby", "story": 0, "category": "public", "area_target_m2": 60.0, "min_width_m": 4.0, "max_aspect_ratio": 2.5, "daylight": "required"},
                {"key": "office", "label": "Office", "story": 0, "category": "work", "area_target_m2": 80.0, "daylight": "required"}
            ],
            "relations": [
                {"from": "site_entry", "to": "lobby", "type": "flow", "required": true},
                {"from": "lobby", "to": "office", "type": "adjacent", "max_walk_m": 15.0}
            ],
            "zoning_limits": {"max_total_area_m2": 200.0, "circulation_allowance_pct": 15.0}
        });
        let dry = call(
            &mut transport,
            "oa_define_program_graph",
            Some(prog_payload.clone()),
        );
        assert_eq!(dry["result"]["status"], "dry_run", "{dry}");
        assert_eq!(target_and_rev(&mut transport).1, rev);

        // Non-dry-run requires idempotency_key
        let mut no_key = prog_payload.clone();
        no_key["dry_run"] = json!(false);
        let missing_key = call(
            &mut transport,
            "oa_define_program_graph",
            Some(no_key.clone()),
        );
        assert_eq!(missing_key["error"]["code"], "IDEMPOTENCY_KEY_REQUIRED");

        // Commit ProgramGraph with idempotency_key
        no_key["idempotency_key"] = json!("prog-v1");
        let saved_prog = call(
            &mut transport,
            "oa_define_program_graph",
            Some(no_key.clone()),
        );
        assert_eq!(saved_prog["result"]["status"], "updated", "{saved_prog}");
        let rev_after_prog = saved_prog["result"]["revision"].as_u64().unwrap();
        assert_eq!(rev_after_prog, rev + 1);

        // Replay same idempotency_key + payload returns cached receipt without double bump
        let mut replay = no_key.clone();
        replay["expected_revision"] = json!(rev_after_prog);
        let replayed = call(&mut transport, "oa_define_program_graph", Some(replay));
        assert_eq!(replayed["result"]["status"], "updated", "{replayed}");
        assert_eq!(target_and_rev(&mut transport).1, rev_after_prog);

        // Same idempotency_key with different payload conflicts
        let mut conflict = no_key.clone();
        conflict["expected_revision"] = json!(rev_after_prog);
        conflict["spaces"][0]["area_target_m2"] = json!(55.0);
        let idem_conflict = call(&mut transport, "oa_define_program_graph", Some(conflict));
        assert_eq!(idem_conflict["error"]["code"], "IDEMPOTENCY_KEY_CONFLICT");

        // 4. oa_manage_design_locks: list, AI cannot unlock/forge human lock, agent can lock/unlock
        let (target, rev) = target_and_rev(&mut transport);
        let list = call(
            &mut transport,
            "oa_manage_design_locks",
            Some(json!({"target": target, "expected_revision": rev, "action": "list"})),
        );
        assert_eq!(list["result"]["locks"].as_array().unwrap().len(), 1);

        let forge = call(
            &mut transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "lock",
                "lock_id": "lock.forged",
                "owner": "human",
                "lock_target": {"type": "region", "story": 0, "polygon": [[0,0],[2,0],[2,2],[0,2]]},
                "idempotency_key": "lock-forge-1"
            })),
        );
        assert_eq!(forge["error"]["code"], "HUMAN_LOCK_FORBIDDEN", "{forge}");

        let unlock_human = call(
            &mut transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "unlock",
                "lock_id": "lock.human_core",
                "idempotency_key": "unlock-human-1"
            })),
        );
        assert_eq!(
            unlock_human["error"]["code"], "HUMAN_LOCK_IMMUTABLE",
            "{unlock_human}"
        );
        assert_eq!(unlock_human["error"]["lock_id"], "lock.human_core");
        assert!(unlock_human["error"]["avoidance_boundary"].is_array());

        let agent_lock = call(
            &mut transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "lock",
                "lock_id": "lock.agent_temp",
                "kind": "geometry_lock",
                "owner": "agent",
                "lock_target": {"type": "region", "story": 0, "polygon": [[20,0],[24,0],[24,4],[20,4]]},
                "idempotency_key": "lock-agent-1"
            })),
        );
        assert_eq!(agent_lock["result"]["status"], "locked", "{agent_lock}");
        let (target, rev) = target_and_rev(&mut transport);

        let agent_unlock = call(
            &mut transport,
            "oa_manage_design_locks",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "unlock",
                "lock_id": "lock.agent_temp",
                "idempotency_key": "unlock-agent-1"
            })),
        );
        assert_eq!(
            agent_unlock["result"]["status"], "unlocked",
            "{agent_unlock}"
        );
        let (target, rev) = target_and_rev(&mut transport);

        // 5. oa_lowlevel_catalog_exec: search_and_describe
        let search = call(
            &mut transport,
            "oa_lowlevel_catalog_exec",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "search_and_describe",
                "query": "wall",
                "limit": 3
            })),
        );
        assert_eq!(search["result"]["status"], "ok", "{search}");
        assert!(!search["result"]["commands"].as_array().unwrap().is_empty());

        // Atomic rollback when step 2 collides with human lock region [10..16, 10..16]
        let rollback = call(
            &mut transport,
            "oa_lowlevel_catalog_exec",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "execute_batch",
                "idempotency_key": "batch-rollback-1",
                "steps": [
                    {
                        "step_id": "step_0",
                        "create": {
                            "command": "wall", "story": 0, "material": "concrete",
                            "parameters": {"start": {"x": 0.0, "y": 0.0}, "end": {"x": 6.0, "y": 0.0}, "thickness": 0.2, "height": 3.0}
                        }
                    },
                    {
                        "step_id": "step_1",
                        "create": {
                            "command": "wall", "story": 0, "material": "concrete",
                            "parameters": {"start": {"x": 11.0, "y": 11.0}, "end": {"x": 15.0, "y": 11.0}, "thickness": 0.2, "height": 3.0}
                        }
                    }
                ]
            })),
        );
        assert_eq!(
            rollback["error"]["code"], "DESIGN_LOCK_VIOLATION",
            "{rollback}"
        );
        assert_eq!(rollback["error"]["lock_id"], "lock.human_core");
        assert!(rollback["error"]["avoidance_boundary"].is_array());
        assert_eq!(
            target_and_rev(&mut transport).1,
            rev,
            "rollback must leave revision unchanged"
        );

        // $ref chaining: step_0 creates wall, step_1 places door hosted on $ref step_0.id
        let ok_batch = call(
            &mut transport,
            "oa_lowlevel_catalog_exec",
            Some(json!({
                "target": target,
                "expected_revision": rev,
                "action": "execute_batch",
                "idempotency_key": "batch-ok-1",
                "steps": [
                    {
                        "step_id": "step_0",
                        "create": {
                            "command": "wall", "story": 0, "material": "concrete",
                            "semantic_key": "wall.entry",
                            "parameters": {"start": {"x": 0.0, "y": 0.0}, "end": {"x": 6.0, "y": 0.0}, "thickness": 0.2, "height": 3.0}
                        }
                    },
                    {
                        "step_id": "step_1",
                        "create": {
                            "command": "opening", "story": 0, "material": "timber",
                            "parameters": {
                                "host": {"$ref": "step_0.id"},
                                "opening": "door",
                                "width": 1.0, "height": 2.1, "sill": 0.0, "offset": 3.0
                            }
                        }
                    }
                ]
            })),
        );
        assert_eq!(ok_batch["result"]["status"], "committed", "{ok_batch}");
        let rev_after_batch = ok_batch["result"]["revision"].as_u64().unwrap();
        assert_eq!(rev_after_batch, rev + 1);

        drop(transport);
    }

    // Single Undo reverts the entire atomic $ref batch (both wall and door)
    assert_eq!(host.document.editor.project.elements.len(), 2);
    host.document.editor.undo();
    assert_eq!(host.document.editor.project.elements.len(), 0);
    host.document.editor.redo();
    assert_eq!(host.document.editor.project.elements.len(), 2);
    host.operations
        .borrow_mut()
        .authorize_current(&host.document.editor);

    // Save via ProjectStorage (must write schema_version 66) & reopen losslessly
    {
        let mut transport = HeadlessTransport::attach(
            &mut host,
            None,
            HeadlessOptions {
                write_enabled: true,
                journal_directory: Some(journal_dir.clone()),
                file_root: Some(project_dir.clone()),
            },
        )
        .unwrap();
        transport.bind_file(model_file.clone());
        let (target, rev_after_batch) = target_and_rev(&mut transport);

        let save_resp = call(
            &mut transport,
            "save_project",
            Some(json!({
                "target": target,
                "expected_revision": rev_after_batch,
                "filename": "model.openarchi.json"
            })),
        );
        assert_eq!(save_resp["result"]["status"], "saved", "{save_resp}");
        let raw: Value = openarchi_core::storage::load_json_value(&model_file).unwrap();
        assert_eq!(raw["schema_version"], 66);

        let reopen_resp = call(
            &mut transport,
            "reopen_project",
            Some(json!({
                "target": target,
                "expected_revision": rev_after_batch,
                "filename": "model.openarchi.json"
            })),
        );
        assert_eq!(reopen_resp["result"]["status"], "reopened", "{reopen_resp}");

        let (t2, r2) = target_and_rev(&mut transport);
        let ctx_detailed = call(
            &mut transport,
            "oa_inspect_design_context",
            Some(json!({
                "target": t2,
                "expected_revision": r2,
                "response_format": "detailed"
            })),
        );
        assert_eq!(
            ctx_detailed["result"]["context"]["program"]["spaces_count"],
            2
        );
        assert_eq!(
            ctx_detailed["result"]["context"]["locks"]["design_locks"][0]["lock_id"],
            "lock.human_core"
        );
    }
}
