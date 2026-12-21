//! Direction 7 (v0.5.0) end-to-end headless acceptance suite.
//! Drives `HeadlessTransport` (no GUI, no Unix socket) over all 5 core
//! v0.5.0 workflows: <4KB brief, human-agent governance loop, multi-branch
//! fork/diff/commit/conflict/save-guard, Control Pack 4-channel PNG alignment,
//! and governed SDK/native architectural build with zero audit findings.

mod common;

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::governance::{ElementGovernanceUpdate, MutationPolicy};
use openarchi_core::model::Project;
use openarchi_core::storage::{load_document, new_document_identity, save_document};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn call(transport: &mut HeadlessTransport<'_>, method: &str, params: Option<Value>) -> Value {
    let mut frame = json!({ "method": method });
    if let Some(params) = params {
        frame["params"] = params;
    }
    let line = serde_json::to_vec(&frame).unwrap();
    assert!(
        line.len() <= 65536,
        "request frame for {method} exceeds 64KiB: {}",
        line.len()
    );
    transport.handle_line(&line)
}

fn target_and_rev(transport: &mut HeadlessTransport<'_>) -> (Value, u64) {
    let target = call(transport, "get_target", None)["result"]["target"].clone();
    let rev = call(transport, "get_context", Some(target.clone()))["result"]["revision"]
        .as_u64()
        .expect("revision");
    (target, rev)
}

fn prepare_commit(
    transport: &mut HeadlessTransport<'_>,
    change: Value,
    req_id: &str,
) -> (Value, u64) {
    let (target, rev) = target_and_rev(transport);
    let prep = call(
        transport,
        "prepare_native_change",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "change": change,
        })),
    );
    assert!(
        prep.get("result").is_some(),
        "prepare_native_change({req_id}) failed: {prep}"
    );
    let preview_id = prep["result"]["preview_id"].as_str().unwrap().to_owned();
    let commit = call(
        transport,
        "commit_change",
        Some(json!({
            "target": target,
            "preview_id": preview_id,
            "request_id": req_id,
        })),
    );
    assert!(
        commit.get("result").is_some(),
        "commit_change({req_id}) failed: {commit}"
    );
    let (new_target, new_rev) = target_and_rev(transport);
    (new_target, new_rev)
}

fn decode_rgba(path: &Path) -> (u32, u32, Vec<u8>) {
    let img = image::open(path)
        .unwrap_or_else(|e| panic!("failed to open {}: {e}", path.display()))
        .to_rgba8();
    (img.width(), img.height(), img.into_raw())
}

#[test]
#[allow(clippy::too_many_lines)]
fn p7_v050_end_to_end_governance_branches_brief_and_control_pack() {
    let root = PathBuf::from("/tmp").join(format!(
        "oa-p7-v050-accept-{}",
        &new_document_identity()[..12]
    ));
    let project_dir = root.join("project");
    let journal_dir = root.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");

    let mut project = Project::default();
    let identity = new_document_identity();
    save_document(&project, &model_file, &identity).unwrap();
    let (loaded, ver, id_opt) = load_document(&model_file).unwrap();
    project = loaded;
    let mut host = ApplicationHost::new(project);
    if let Some(id) = id_opt {
        host.document.editor.adopt_document_identity(id).unwrap();
    }
    host.document.editor.bind_file_generation(ver.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir.clone()),
        },
    )
    .unwrap();
    transport.bind_file(model_file.clone());

    // Compact native schema budget check (<= 38,000 B)
    let schema_resp = call(&mut transport, "get_native_schema", None);
    let schema_bytes = serde_json::to_vec(&schema_resp["result"]).unwrap().len();
    assert!(
        schema_bytes <= 38_000,
        "get_native_schema compact exceeded 38,000 bytes: {schema_bytes}"
    );
    let commands = schema_resp["result"]["commands"].as_array().unwrap();
    for cmd in [
        "ramp",
        "set_element_governance",
        "manage_branches",
        "get_design_brief",
    ] {
        assert!(
            commands.iter().any(|v| v == cmd),
            "missing {cmd} in commands"
        );
    }

    // 1. Governed architectural build with semantic_key, scope, walls, slab, column, roof, facade curtain wall & zone
    let build_batch = json!({
        "version": 1,
        "creates": [
            {
                "name": "slab_l0",
                "story": 0, "layer": 0, "material": "concrete",
                "semantic_key": "struct.slab_l0", "scope": "shell",
                "geometry": {
                    "type": "slab",
                    "outline": [{"x":0.0,"y":0.0},{"x":10.0,"y":0.0},{"x":10.0,"y":8.0},{"x":0.0,"y":8.0}],
                    "holes": [], "thickness": 0.20, "elevation": 0.0
                }
            },
            {
                "name": "wall_s",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "facade.south_wall", "scope": "shell",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 0.0, "y": 0.0}, "end": {"x": 10.0, "y": 0.0},
                    "thickness": 0.25, "height": 3.0, "reference_line": "outside"
                }
            },
            {
                "name": "wall_e",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "facade.east_wall", "scope": "shell",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 10.0, "y": 0.0}, "end": {"x": 10.0, "y": 8.0},
                    "thickness": 0.25, "height": 3.0, "reference_line": "outside"
                }
            },
            {
                "name": "wall_n",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "facade.north_wall", "scope": "shell",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 10.0, "y": 8.0}, "end": {"x": 0.0, "y": 8.0},
                    "thickness": 0.25, "height": 3.0, "reference_line": "outside"
                }
            },
            {
                "name": "wall_w",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "facade.west_wall", "scope": "shell",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 0.0, "y": 8.0}, "end": {"x": 0.0, "y": 0.0},
                    "thickness": 0.25, "height": 3.0, "reference_line": "outside"
                }
            },
            {
                "name": "door_s",
                "story": 0, "layer": 0, "material": "timber",
                "semantic_key": "facade.south_door", "scope": "shell",
                "geometry": {
                    "type": "opening",
                    "host": {"kind": "semantic_key", "value": "facade.south_wall"},
                    "opening": "door",
                    "width": 1.2, "height": 2.2, "sill": 0.0, "offset": 2.5
                }
            },
            {
                "name": "void_s",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "facade.south_void", "scope": "shell",
                "geometry": {
                    "type": "opening",
                    "host": {"kind": "semantic_key", "value": "facade.south_wall"},
                    "opening": "void",
                    "width": 4.0, "height": 1.4, "sill": 1.1, "offset": 6.8
                }
            },
            {
                "name": "glaze_s",
                "story": 0, "layer": 0, "material": "glass",
                "semantic_key": "facade.south_glaze", "scope": "shell",
                "geometry": {
                    "type": "curtain_wall",
                    "spec": {
                        "start": {"x": 4.8, "y": 0.125},
                        "end": {"x": 8.8, "y": 0.125},
                        "bottom_offset": 1.1,
                        "height": 1.4,
                        "column_count": 3,
                        "row_count": 1,
                        "boundary_frame": {"width_m": 0.06, "depth_m": 0.14},
                        "mullion": {"width_m": 0.05, "depth_m": 0.12},
                        "transom": {"width_m": 0.05, "depth_m": 0.12},
                        "panel_thickness_m": 0.01,
                        "frame_surface": "BlackIron",
                        "panel_surface": "Glass"
                    }
                }
            },
            {
                "name": "col_center",
                "story": 0, "layer": 0, "material": "concrete",
                "semantic_key": "struct.col_center", "scope": "structure",
                "geometry": {
                    "type": "column",
                    "center": {"x": 5.0, "y": 4.0},
                    "section": {"section": "circular", "diameter": 0.35},
                    "height": 3.0, "bottom_offset": 0.0, "axis_rotation_degrees": 0.0
                }
            },
            {
                "name": "part_int",
                "story": 0, "layer": 0, "material": "plaster",
                "semantic_key": "interior.partition_1", "scope": "interior",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 3.0, "y": 2.0}, "end": {"x": 3.0, "y": 6.0},
                    "thickness": 0.15, "height": 2.8, "bottom_offset": 0.0
                }
            },
            {
                "name": "roof_l0",
                "story": 0, "layer": 0, "material": "concrete",
                "semantic_key": "roof.main_slab", "scope": "shell",
                "geometry": {
                    "type": "slab",
                    "outline": [{"x":0.0,"y":0.0},{"x":10.0,"y":0.0},{"x":10.0,"y":8.0},{"x":0.0,"y":8.0}],
                    "holes": [], "thickness": 0.20, "elevation": 3.20
                }
            },
            {
                "name": "parapet_s",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "roof.parapet_s", "scope": "shell",
                "geometry": {
                    "type": "wall", "start": {"x":0.0,"y":0.0}, "end": {"x":10.0,"y":0.0},
                    "thickness": 0.25, "height": 0.90, "bottom_offset": 3.20, "reference_line": "outside"
                }
            },
            {
                "name": "parapet_e",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "roof.parapet_e", "scope": "shell",
                "geometry": {
                    "type": "wall", "start": {"x":10.0,"y":0.0}, "end": {"x":10.0,"y":8.0},
                    "thickness": 0.25, "height": 0.90, "bottom_offset": 3.20, "reference_line": "outside"
                }
            },
            {
                "name": "parapet_n",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "roof.parapet_n", "scope": "shell",
                "geometry": {
                    "type": "wall", "start": {"x":10.0,"y":8.0}, "end": {"x":0.0,"y":8.0},
                    "thickness": 0.25, "height": 0.90, "bottom_offset": 3.20, "reference_line": "outside"
                }
            },
            {
                "name": "parapet_w",
                "story": 0, "layer": 0, "material": "white_plaster",
                "semantic_key": "roof.parapet_w", "scope": "shell",
                "geometry": {
                    "type": "wall", "start": {"x":0.0,"y":8.0}, "end": {"x":0.0,"y":0.0},
                    "thickness": 0.25, "height": 0.90, "bottom_offset": 3.20, "reference_line": "outside"
                }
            },
            {
                "name": "zone_living",
                "story": 0, "layer": 0, "material": "plaster",
                "semantic_key": "zone.living", "scope": "interior",
                "geometry": {
                    "type": "zone", "space_name": "Living Room", "purpose": "living",
                    "outline": [{"x":0.5,"y":0.5},{"x":9.5,"y":0.5},{"x":9.5,"y":7.5},{"x":0.5,"y":7.5}],
                    "holes": [], "height": 2.8, "bottom_offset": 0.0
                }
            }
        ],
        "edits": []
    });
    let (target, rev) = prepare_commit(&mut transport, build_batch, "p7-accept-build");

    // Standard audit must be clean (0 error / 0 warning)
    let audit = call(
        &mut transport,
        "audit_model_geometry",
        Some(json!({"target": target, "expected_revision": rev, "profile": "standard"})),
    );
    assert_eq!(audit["result"]["summary"]["error_count"], 0, "{audit}");
    assert_eq!(audit["result"]["summary"]["warning_count"], 0, "{audit}");

    // 2. Scenario 1: <4KB Design Brief cold-start orientation
    let brief_resp = call(
        &mut transport,
        "get_design_brief",
        Some(json!({"target": target, "expected_revision": rev, "audit_profile": "standard"})),
    );
    let brief_bytes = brief_resp["result"]["bytes"].as_u64().unwrap();
    assert!(brief_bytes <= 4096, "brief exceeded 4096 B: {brief_bytes}");
    assert_eq!(
        brief_resp["result"]["brief"]["governance"]["semantic_key_count"],
        16
    );
    // Confirm read-only
    let (_, rev_after_brief) = target_and_rev(&mut transport);
    assert_eq!(rev_after_brief, rev);

    // 3. query_model semantic_keys & governance fields
    let q_resp = call(
        &mut transport,
        "query_model",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "semantic_keys": ["facade.south_wall", "interior.partition_1"],
            "fields": ["id", "name", "semantic_key", "scope", "manual_lock"],
            "limit": 10
        })),
    );
    let q_elems = q_resp["result"]["elements"].as_array().unwrap();
    assert_eq!(q_elems.len(), 2, "{q_resp}");
    let south_wall_id = q_elems
        .iter()
        .find(|e| e["semantic_key"] == "facade.south_wall")
        .unwrap()["id"]
        .as_u64()
        .unwrap();

    // Unknown semantic_key returns structured error + fix_hint
    let q_miss = call(
        &mut transport,
        "query_model",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "semantic_keys": ["missing.key"],
            "fields": ["id"],
            "limit": 10
        })),
    );
    assert_eq!(q_miss["error"]["code"], "SEMANTIC_KEY_NOT_FOUND");
    assert!(q_miss["error"]["fix_hint"].as_str().unwrap().len() > 5);

    // 4. Scenario 2: Human locks `facade.south_wall`; Agent blocked by manual_lock & allowed_scopes
    // Human locks directly on host using human_default()
    drop(transport);
    host.document
        .editor
        .set_element_governance(
            &MutationPolicy::human_default(),
            south_wall_id,
            ElementGovernanceUpdate {
                manual_lock: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    host.operations
        .borrow_mut()
        .authorize_current(&host.document.editor);

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(root.join("journal")),
            file_root: Some(project_dir.clone()),
        },
    )
    .unwrap();
    transport.bind_file(model_file.clone());
    let (target, rev) = target_and_rev(&mut transport);

    // Agent cannot toggle manual_lock even on an unlocked element
    let lock_denied = call(
        &mut transport,
        "set_element_governance",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "by_semantic_key": "interior.partition_1",
            "manual_lock": true
        })),
    );
    assert_eq!(lock_denied["error"]["code"], "LOCK_PERMISSION_DENIED");
    assert!(
        !lock_denied["error"]["fix_hint"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // Agent cannot clear manual_lock on a human-locked element either
    let unlock_denied = call(
        &mut transport,
        "set_element_governance",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "by_semantic_key": "facade.south_wall",
            "manual_lock": false
        })),
    );
    assert!(
        matches!(
            unlock_denied["error"]["code"].as_str(),
            Some("ELEMENT_MANUAL_LOCKED" | "LOCK_PERMISSION_DENIED")
        ),
        "{unlock_denied}"
    );
    assert!(
        !unlock_denied["error"]["fix_hint"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // Agent cannot move locked element addressed by semantic_key
    let move_locked = call(
        &mut transport,
        "prepare_native_change",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "change": {
                "version": 1,
                "creates": [],
                "edits": [{
                    "operation": "move",
                    "targets": [{"kind": "semantic_key", "value": "facade.south_wall"}],
                    "offset": {"x": 0.5, "y": 0.0}
                }]
            }
        })),
    );
    assert_eq!(move_locked["error"]["code"], "ELEMENT_MANUAL_LOCKED");
    assert!(
        !move_locked["error"]["fix_hint"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // Agent allowed_scopes blocks out-of-scope edit
    let scope_blocked = call(
        &mut transport,
        "prepare_native_change",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "change": {
                "version": 1,
                "allowed_scopes": ["interior"],
                "creates": [],
                "edits": [{
                    "operation": "move",
                    "targets": [{"kind": "semantic_key", "value": "struct.col_center"}],
                    "offset": {"x": 0.5, "y": 0.0}
                }]
            }
        })),
    );
    assert_eq!(scope_blocked["error"]["code"], "SCOPE_VIOLATION");
    assert!(
        !scope_blocked["error"]["fix_hint"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // Agent CAN edit within allowed_scopes ("interior") via semantic_key
    let (target, rev) = prepare_commit(
        &mut transport,
        json!({
            "version": 1,
            "allowed_scopes": ["interior"],
            "creates": [],
            "edits": [{
                "operation": "move",
                "targets": [{"kind": "semantic_key", "value": "interior.partition_1"}],
                "offset": {"x": 0.5, "y": 0.0}
            }]
        }),
        "p7-accept-interior-move",
    );

    // 5. Scenario 3: Multi-branch workflow + BRANCH_NOT_BASE save refusal + BRANCH_COMMIT_CONFLICT
    let fork_ok = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": target, "expected_revision": rev, "action": "fork", "name": "opt_a"}),
        ),
    );
    assert!(fork_ok.get("result").is_some(), "{fork_ok}");

    let switch_res = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": target, "expected_revision": rev, "action": "switch", "name": "opt_a"}),
        ),
    );
    assert_eq!(switch_res["result"]["is_on_base"], false, "{switch_res}");
    assert_eq!(switch_res["result"]["active_branch"], "opt_a");

    // Editing on branch succeeds
    let (branch_target, branch_rev) = prepare_commit(
        &mut transport,
        json!({
            "version": 1,
            "creates": [],
            "edits": [{
                "operation": "move",
                "targets": [{"kind": "semantic_key", "value": "interior.partition_1"}],
                "offset": {"x": 0.25, "y": 0.0}
            }]
        }),
        "p7-accept-branch-edit",
    );

    // Saving main file while on non-base branch MUST be refused with BRANCH_NOT_BASE
    let save_refused = call(
        &mut transport,
        "save_project",
        Some(json!({
            "target": branch_target,
            "expected_revision": branch_rev,
            "filename": "model.openarchi.json"
        })),
    );
    assert_eq!(
        save_refused["error"]["code"], "BRANCH_NOT_BASE",
        "{save_refused}"
    );
    assert!(
        !save_refused["error"]["fix_hint"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // Diff on branch shows updated element without conflict
    let diff_res = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": branch_target, "expected_revision": branch_rev, "action": "diff", "name": "opt_a"}),
        ),
    );
    assert_eq!(diff_res["result"]["would_conflict"], false, "{diff_res}");
    assert_eq!(diff_res["result"]["updated"].as_array().unwrap().len(), 1);

    // Commit branch merges cleanly to base
    let commit_branch = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": branch_target, "expected_revision": branch_rev, "action": "commit", "name": "opt_a"}),
        ),
    );
    assert_eq!(
        commit_branch["result"]["is_on_base"], true,
        "{commit_branch}"
    );
    let (target, rev) = target_and_rev(&mut transport);

    // Conflict scenario: fork opt_b, move partition on base, switch opt_b, move partition -> BRANCH_COMMIT_CONFLICT
    assert!(call(
        &mut transport,
        "manage_branches",
        Some(json!({"target": target, "expected_revision": rev, "action": "fork", "name": "opt_b"})),
    )["result"].is_object());
    let (target, rev) = prepare_commit(
        &mut transport,
        json!({
            "version": 1,
            "creates": [],
            "edits": [{
                "operation": "move",
                "targets": [{"kind": "semantic_key", "value": "interior.partition_1"}],
                "offset": {"x": 0.1, "y": 0.0}
            }]
        }),
        "p7-base-drift",
    );
    assert!(call(
        &mut transport,
        "manage_branches",
        Some(json!({"target": target, "expected_revision": rev, "action": "switch", "name": "opt_b"})),
    )["result"].is_object());
    let (_, _) = prepare_commit(
        &mut transport,
        json!({
            "version": 1,
            "creates": [],
            "edits": [{
                "operation": "move",
                "targets": [{"kind": "semantic_key", "value": "interior.partition_1"}],
                "offset": {"x": -0.2, "y": 0.0}
            }]
        }),
        "p7-opt-b-edit",
    );
    let (b_target, b_rev) = target_and_rev(&mut transport);
    let conflict = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": b_target, "expected_revision": b_rev, "action": "commit", "name": "opt_b"}),
        ),
    );
    assert_eq!(
        conflict["error"]["code"], "BRANCH_COMMIT_CONFLICT",
        "{conflict}"
    );
    assert!(!conflict["error"]["fix_hint"].as_str().unwrap().is_empty());

    // Discard conflicting branch and return cleanly to base
    let discard = call(
        &mut transport,
        "manage_branches",
        Some(
            json!({"target": b_target, "expected_revision": b_rev, "action": "discard", "name": "opt_b"}),
        ),
    );
    assert_eq!(discard["result"]["is_on_base"], true, "{discard}");
    let (target, rev) = target_and_rev(&mut transport);

    // Save on base succeeds (writes v65) & reopen preserves governance
    let save_ok = call(
        &mut transport,
        "save_project",
        Some(
            json!({"target": target, "expected_revision": rev, "filename": "model.openarchi.json"}),
        ),
    );
    assert_eq!(save_ok["result"]["status"], "saved", "{save_ok}");
    let raw_saved: Value = serde_json::from_slice(&std::fs::read(&model_file).unwrap()).unwrap();
    assert_eq!(raw_saved["schema_version"], 65);
    let reopen_ok = call(
        &mut transport,
        "reopen_project",
        Some(
            json!({"target": target, "expected_revision": rev, "filename": "model.openarchi.json"}),
        ),
    );
    assert!(reopen_ok.get("result").is_some(), "{reopen_ok}");
    let (target, rev) = target_and_rev(&mut transport);

    // 6. Scenario 4: Control Pack 4-channel export into target/acceptance-direction7-v050/control-pack/
    let cp_dir = common::repo_root().join("target/acceptance-direction7-v050/control-pack");
    if cp_dir.exists() {
        std::fs::remove_dir_all(&cp_dir).unwrap();
    }
    std::fs::create_dir_all(&cp_dir).unwrap();

    // Reject path traversal
    let bad_cp = call(
        &mut transport,
        "render_view_snapshot",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view": {"kind": "perspective_3d", "eye_m": [-9.0, -9.0, 7.5], "target_m": [5.0, 4.0, 1.5], "fov_deg": 40.0},
            "control_pack": {"output_dir": format!("{}/../escape", cp_dir.display())}
        })),
    );
    assert_eq!(bad_cp["error"]["code"], "INVALID_OUTPUT_PATH", "{bad_cp}");

    let cp_resp = call(
        &mut transport,
        "render_view_snapshot",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view": {"kind": "perspective_3d", "eye_m": [-10.0, -9.5, 7.8], "target_m": [5.0, 4.0, 1.6], "fov_deg": 40.0},
            "max_width": 960,
            "control_pack": {
                "output_dir": cp_dir.to_string_lossy(),
                "prefix": "v050_"
            }
        })),
    );
    assert!(
        cp_resp.get("result").is_some(),
        "control_pack failed: {cp_resp}"
    );
    let cp = &cp_resp["result"];
    let files = cp["files"].as_object().unwrap();
    assert_eq!(files.len(), 4);

    let shaded_path = PathBuf::from(files["shaded"].as_str().unwrap());
    let line_path = PathBuf::from(files["line"].as_str().unwrap());
    let depth_path = PathBuf::from(files["depth"].as_str().unwrap());
    let id_path = PathBuf::from(files["id_mask"].as_str().unwrap());
    let (sw, sh, _) = decode_rgba(&shaded_path);
    let (lw, lh, _) = decode_rgba(&line_path);
    let (dw, dh, depth) = decode_rgba(&depth_path);
    let (iw, ih, id_mask) = decode_rgba(&id_path);
    assert_eq!((sw, sh), (lw, lh));
    assert_eq!((sw, sh), (dw, dh));
    assert_eq!((sw, sh), (iw, ih));

    let mut both = 0usize;
    let mut depth_only = 0usize;
    let mut id_only = 0usize;
    for px in 0..(sw as usize * sh as usize) {
        let d_on = depth[px * 4] != 0;
        let i_on = id_mask[px * 4] != 0 || id_mask[px * 4 + 1] != 0 || id_mask[px * 4 + 2] != 0;
        match (d_on, i_on) {
            (true, true) => both += 1,
            (true, false) => depth_only += 1,
            (false, true) => id_only += 1,
            _ => {}
        }
    }
    assert_eq!(
        depth_only, 0,
        "depth/id_mask mismatch: depth_only={depth_only}"
    );
    assert_eq!(id_only, 0, "depth/id_mask mismatch: id_only={id_only}");
    assert!(both > 0);

    let mut legend_rgb = BTreeMap::<[u8; 3], u64>::new();
    for entry in cp["legend"].as_array().unwrap() {
        let rgb = entry["rgb"].as_array().unwrap();
        let key = [
            rgb[0].as_u64().unwrap() as u8,
            rgb[1].as_u64().unwrap() as u8,
            rgb[2].as_u64().unwrap() as u8,
        ];
        legend_rgb.insert(key, entry["element_id"].as_u64().unwrap());
    }
    let mut seen_ids = BTreeSet::new();
    for px in 0..(sw as usize * sh as usize) {
        let rgb = [id_mask[px * 4], id_mask[px * 4 + 1], id_mask[px * 4 + 2]];
        if rgb != [0, 0, 0] {
            let id = legend_rgb
                .get(&rgb)
                .unwrap_or_else(|| panic!("unknown id_mask RGB {rgb:?}"));
            seen_ids.insert(*id);
        }
    }
    assert!(!seen_ids.is_empty());

    // Record exact SHA-256 and metrics for acceptance report verification
    let mut hashes = BTreeMap::new();
    for (k, v) in files {
        let bytes = std::fs::read(v.as_str().unwrap()).unwrap();
        hashes.insert(k.clone(), format!("{:x}", Sha256::digest(&bytes)));
    }
    let evidence = json!({
        "schema_bytes": schema_bytes,
        "brief_bytes": brief_bytes,
        "control_pack_size": [sw, sh],
        "mask_overlap_pct": 100.0,
        "legend_count": legend_rgb.len(),
        "files": files,
        "sha256": hashes,
        "depth_range_m": cp["depth_range_m"],
    });
    std::fs::write(
        cp_dir.join("control-pack-evidence.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();

    let _ = std::fs::remove_dir_all(&root);
}

/// The three v0.5.0 discovery entries must publish the same `target` object the
/// IPC `Target` struct and the Python MCP `TARGET` constant accept: required
/// `instance_id`/`project_id`/`document_session_id`, no stale `document_session`.
#[test]
fn p7_v050_describe_command_target_schema_matches_ipc_and_mcp() {
    let mut host = ApplicationHost::new(Project::default());
    let mut transport =
        HeadlessTransport::attach(&mut host, None, HeadlessOptions::default()).unwrap();
    let target = call(&mut transport, "get_target", None)["result"]["target"].clone();
    for command in [
        "get_design_brief",
        "set_element_governance",
        "manage_branches",
    ] {
        let described = call(
            &mut transport,
            "describe_command",
            Some(json!({
                "instance_id": target["instance_id"],
                "project_id": target["project_id"],
                "document_session_id": target["document_session_id"],
                "command": command,
            })),
        );
        let schema = &described["result"]["input_schema"]["properties"]["target"];
        assert_eq!(
            schema["required"],
            json!(["instance_id", "project_id", "document_session_id"]),
            "{command} target required fields: {described}"
        );
        assert_eq!(
            schema["additionalProperties"],
            json!(false),
            "{command} target must reject unknown fields"
        );
        assert_eq!(schema["properties"]["instance_id"]["type"], "string");
        assert_eq!(schema["properties"]["project_id"]["type"], "string");
        assert_eq!(schema["properties"]["project_id"]["minLength"], 64);
        assert_eq!(schema["properties"]["project_id"]["maxLength"], 64);
        assert_eq!(
            schema["properties"]["document_session_id"]["type"],
            "integer"
        );
        assert_eq!(schema["properties"]["document_session_id"]["minimum"], 1);
        assert!(
            schema["properties"].get("document_session").is_none(),
            "{command} still advertises the removed document_session field: {described}"
        );
        assert!(
            schema["properties"].get("project_id").is_some()
                && schema["properties"].get("document_session_id").is_some(),
            "{command} target missing canonical ids: {described}"
        );
        // The published target is accepted by a real command, proving the
        // schema matches the transport contract rather than drifting from it.
        let round_trip = call(
            &mut transport,
            command,
            Some(json!({"target": target, "expected_revision": 0})),
        );
        assert!(
            round_trip.get("result").is_some() || round_trip.get("error").is_some(),
            "{command} ignored the advertised target: {round_trip}"
        );
        assert_ne!(
            round_trip["error"]["code"], "TARGET_MISMATCH",
            "{command} rejected its own describe_command target contract: {round_trip}"
        );
    }
}
