#![cfg(unix)]
//! P1: compact on-demand discovery, custom surfaces, true-arc dual-material
//! curtain walls and frameless wall Void openings.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    curtain_wall,
    editor::Editor,
    model::{ModelAdapter, OpeningKind, Project, Shape, SurfaceId},
    model_audit, opening_geometry,
    schedule::{self, ScheduleDefinition},
    storage,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn repo() -> PathBuf {
    common::repo_root()
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::process::ExitStatus {
    let started = Instant::now();
    loop {
        endpoint.poll_with_host(host, None);
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("P1 scenario timed out");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn p1_modern_facade_primitives_acceptance() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-p1-acceptance-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = root.join("runtime/app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let stdout_path = root.join("stdout.txt");
    let stderr_path = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/p1_acceptance_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(600),
    );
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "P1 scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"passed\""), "{stdout}");
    let accept = repo().join("target/p1-acceptance");
    let result = json_file(&accept.join("p1-scenario-result.json"));
    assert_eq!(result["status"], "passed");
    assert!(result["schema"]["compact_bytes"].as_u64().unwrap() <= 40_000);
    assert!(result["schema"]["compact_bytes"].as_u64().unwrap() > 20_000);
    assert_eq!(result["schema"]["has_native_defs"], false);
    assert_eq!(result["schema"]["schema_mode"], "catalog");
    assert!(
        result["schema"]["raw_schema"]["schema"]
            .get("$defs")
            .is_none()
    );
    assert!(
        result["schema"]["raw_schema"]["workflow"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "describe_command")
    );

    assert_eq!(result["mcp"]["compact"]["has_defs"], false);
    assert_eq!(result["mcp"]["full"]["has_defs"], true);
    assert!(
        result["mcp"]["compact"]["description_mentions_describe"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        result["mcp"]["compact"]["bytes"].as_u64().unwrap(),
        result["mcp"]["default"]["bytes"].as_u64().unwrap()
    );
    assert!(
        result["mcp"]["compact"]["bytes"].as_u64().unwrap()
            < result["mcp"]["full"]["bytes"].as_u64().unwrap()
    );

    let cli = &result["cli_limits"];
    assert_eq!(cli["normal_70000"]["error_code"], "CLI_INPUT_ERROR");
    assert_ne!(cli["prepare_script_70000"]["error_code"], "CLI_INPUT_ERROR");
    let host_probes = &result["host_limits"];
    assert_eq!(host_probes["normal_70000"]["error_code"], "INVALID_FRAME");
    assert_eq!(
        host_probes["prepare_script_70000"]["error_code"],
        "INVALID_REQUEST"
    );
    assert_eq!(
        host_probes["prepare_script_262145"]["error_code"],
        "INVALID_FRAME"
    );

    let audit = &result["audit"];
    assert_eq!(audit["status"], "ok", "{audit}");
    assert_eq!(audit["summary"]["error_count"], 0, "{audit}");
    assert_eq!(audit["summary"]["warning_count"], 0, "{audit}");
    assert_eq!(audit["findings"].as_array().unwrap().len(), 0);

    let snapshots = result["snapshots"].as_array().unwrap();
    assert_eq!(snapshots.len(), 4);
    let files: Vec<&str> = snapshots
        .iter()
        .map(|s| s["file"].as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        vec![
            "p1-shaded-axon.png",
            "p1-shaded-south.png",
            "p1-shaded-east.png",
            "p1-plan-l0.png"
        ]
    );
    for shot in snapshots {
        let path = accept.join(shot["file"].as_str().unwrap());
        let image = image::open(&path).unwrap();
        assert!(image.width() >= 1000, "{}", path.display());
        assert!(image.height() >= 700, "{}", path.display());
        assert_eq!(
            shot["result"]["width"].as_u64().unwrap() as u32,
            image.width()
        );
        assert_eq!(
            shot["result"]["height"].as_u64().unwrap() as u32,
            image.height()
        );
        let bytes = std::fs::read(&path).unwrap();
        let digest = {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(&bytes))
        };
        assert_eq!(shot["result"]["sha256"], digest);
        assert_eq!(
            shot["result"]["bytes"].as_u64().unwrap() as usize,
            bytes.len()
        );
    }

    // Verify the actual host state (not just the scenario's own assertions).
    let project = host.document.editor.project.clone();
    let custom: Vec<_> = project
        .surfaces
        .surfaces
        .iter()
        .filter(|surface| surface.name == "savoye_dark_green")
        .collect();
    assert_eq!(custom.len(), 1);
    assert_eq!(custom[0].color, [32, 68, 42]);
    assert_eq!(custom[0].transparency, 0);
    let custom_id = custom[0].id;
    assert_eq!(result["custom_surface"]["id"], custom_id.0);

    let dark_wall = project
        .elements
        .iter()
        .find(|e| e.name == "dark_green_wall")
        .unwrap();
    assert_eq!(dark_wall.material, custom_id);
    let curtain = project
        .elements
        .iter()
        .find(|e| e.name == "true_arc_glazing")
        .unwrap();
    let Shape::CurtainWall { spec } = &curtain.shape else {
        panic!("not curtain wall")
    };
    let arc = spec.arc.expect("true arc missing");
    assert_eq!(arc.radius, 3.0);
    assert_eq!(spec.frame_surface, Some(SurfaceId::BlackIron));
    assert_eq!(spec.panel_surface, Some(SurfaceId::Glass));
    let snap = curtain_wall::snapshot(spec, 0.).unwrap();
    assert!((snap.length_m - std::f64::consts::PI * 3.).abs() < 1e-6);
    assert_eq!(snap.panel_count(), 8);
    assert!(snap.frame_count() > 0);
    assert_eq!(snap.frame_surface, Some(SurfaceId::BlackIron));
    assert_eq!(snap.panel_surface, Some(SurfaceId::Glass));
    assert_eq!(result["final_revision"], host.document.editor.revision);

    let void = project
        .elements
        .iter()
        .find(|e| e.name == "portal_void")
        .unwrap();
    assert!(matches!(
        void.shape,
        Shape::Opening {
            kind: OpeningKind::Void,
            ..
        }
    ));
    assert_eq!(void.kind(), "Void");
    assert!(void.opening_joinery.is_none());
    let derived = opening_geometry::derive(&project, void).unwrap();
    assert!(
        derived.geometry.joinery.is_empty(),
        "Void must have no frame/leaf parts"
    );
    assert!(
        derived.geometry.pane.is_none(),
        "Void must have no glass pane"
    );
    assert!(!derived.geometry.selectable_proxy.triangles.is_empty());
    let host_wall = project
        .elements
        .iter()
        .find(|e| e.id == derived.geometry.host_wall)
        .unwrap();
    assert_eq!(host_wall.name, "portal_wall");

    let door_window = ScheduleDefinition {
        name: "Door-only".into(),
        kinds: vec!["Door".into(), "Window".into()],
        stories: vec![],
    };
    assert!(schedule::matching_elements(&project, &door_window).is_empty());
    let only_void = ScheduleDefinition {
        name: "Void-only".into(),
        kinds: vec!["Void".into()],
        stories: vec![],
    };
    assert_eq!(schedule::matching_elements(&project, &only_void).len(), 1);

    let direct = model_audit::audit(
        &project,
        &model_audit::Request {
            target: host.operation_target(),
            expected_revision: host.document.editor.revision,
            story: None,
            max_findings: None,
            highlight_findings: false,
            profile: None,
        },
    )
    .unwrap();
    assert_eq!(direct["status"], "ok", "{direct}");
    assert_eq!(direct["summary"]["error_count"], 0, "{direct}");
    assert_eq!(direct["summary"]["warning_count"], 0, "{direct}");

    let saved = storage::JsonAdapter.export(&project).unwrap();
    let wire: Value = serde_json::from_slice(&saved).unwrap();
    // Script-driven outputs now carry Element.semantic_key, so the acceptance
    // document opens the governance format (v65) while remaining v62-compatible.
    assert_eq!(wire["schema_version"], 65);
    let reopened = storage::JsonAdapter.import(&saved).unwrap();
    assert_eq!(reopened, project);
    std::fs::write(accept.join("p1-modern-facade-v62.openarchi.json"), &saved).unwrap();
}

#[test]
fn p1_surface_undo_redo_v62_and_legacy_export_bytes() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let mut editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let batch: openarchi_core::automation_registry::NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [{
            "name": "custom_green_wall", "story": 0, "layer": 0,
            "material": "savoye_dark_green",
            "geometry": {"type":"wall","start":{"x":0.,"y":0.},"end":{"x":5.,"y":0.},
                         "thickness":0.25,"height":3.0}
        }],
        "edits": [{"operation":"upsert_surface","name":"savoye_dark_green",
                   "color":[32,68,42],"transparency":0}]
    }))
    .unwrap();
    let lowered = batch.lower(&editor).unwrap();
    assert_eq!(lowered.creates[0].template.element.material, SurfaceId(14));
    assert!(matches!(
        lowered.edits.as_slice(),
        [openarchi_core::model_service::ReferencedCommand::UpsertSurface { .. }]
    ));
    let prepared = editor
        .prepare_batch_change(editor.revision, &lowered)
        .unwrap();
    assert_eq!(editor.project, baseline);
    editor
        .commit_change("p1-surface-commit", &prepared)
        .unwrap();
    let after = editor.project.clone();
    assert_eq!(after.surfaces.surfaces.len(), 14);
    assert_eq!(
        after.surfaces.surface(SurfaceId(14)).unwrap().color,
        [32, 68, 42]
    );
    assert_eq!(after.elements[0].material, SurfaceId(14));
    assert_eq!(editor.undo.len(), 1);

    editor.undo();
    assert_eq!(editor.project, baseline);
    editor.redo();
    assert_eq!(editor.project, after);

    // Idempotent name lookup: the same id is updated rather than duplicated.
    let updated: openarchi_core::automation_registry::NativeBatch = serde_json::from_value(json!({
        "version": 1, "creates": [],
        "edits": [{"operation":"upsert_surface","name":"SAVOYE_DARK_GREEN",
                   "color":[24,56,36],"transparency":7}]
    }))
    .unwrap();
    let changed = updated.lower(&editor).unwrap();
    let prepared2 = editor
        .prepare_batch_change(editor.revision, &changed)
        .unwrap();
    editor
        .commit_change("p1-surface-update", &prepared2)
        .unwrap();
    assert_eq!(editor.project.surfaces.surfaces.len(), 14);
    assert_eq!(editor.project.surfaces.rgb(SurfaceId(14)), [24, 56, 36]);
    assert_eq!(editor.project.surfaces.transparency(SurfaceId(14)), 7);
    let updated_snapshot = editor.project.clone();
    editor.undo();
    assert_eq!(editor.project, after);
    editor.redo();
    assert_eq!(editor.project, updated_snapshot);

    for bad in [
        json!({"version":1,"creates":[],"edits":[{"operation":"upsert_surface","name":"  ","color":[1,2,3],"transparency":0}]}),
        json!({"version":1,"creates":[],"edits":[{"operation":"upsert_surface","name":"bad","color":[1,2,3],"transparency":96}]}),
    ] {
        let native: openarchi_core::automation_registry::NativeBatch =
            serde_json::from_value(bad).unwrap();
        assert!(native.lower(&editor).is_err());
    }

    // A surface edit alone does not change the persisted document version.
    // Now add the new CurtainWall fields and an OpeningKind::Void to create a
    // genuine v62 document and roundtrip it.
    let mut cw_spec = serde_json::to_value(curtain_wall::CurtainWallSpec::default()).unwrap();
    cw_spec["start"] = json!({"x": 0.0, "y": 5.0});
    cw_spec["end"] = json!({"x": 4.0, "y": 5.0});
    cw_spec["arc"] = json!({"radius": 2.0, "clockwise": true, "large_arc": false});
    cw_spec["frame_surface"] = json!(11);
    cw_spec["panel_surface"] = json!(6);
    let host_id = updated_snapshot.elements[0].id;
    let gated: openarchi_core::automation_registry::NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [
            {"name": "p1_arc", "story": 0, "layer": 0, "material": "glass",
             "geometry": {"type": "curtain_wall", "spec": cw_spec}},
            {"name": "p1_void", "story": 0, "layer": 0, "material": "white_plaster",
             "geometry": {"type": "opening", "host": {"kind": "existing", "value": host_id},
                          "opening": "void", "width": 1.4, "height": 1.5,
                          "sill": 0.5, "offset": 2.5}}
        ]
    }))
    .unwrap();
    let gated_change = gated.lower(&editor).unwrap();
    let gated_prepared = editor
        .prepare_batch_change(editor.revision, &gated_change)
        .unwrap();
    editor
        .commit_change("p1-v62-fields", &gated_prepared)
        .unwrap();
    let v62_project = editor.project.clone();
    let bytes = storage::JsonAdapter.export(&v62_project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 62);
    let reopened = storage::JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened, v62_project);
    assert_eq!(storage::JsonAdapter.export(&reopened).unwrap(), bytes);

    // New-format gate rejects v61 documents that contain the new persisted fields.
    let mut old_claim = wire.clone();
    old_claim["schema_version"] = json!(61);
    assert!(
        storage::JsonAdapter
            .import(&serde_json::to_vec(&old_claim).unwrap())
            .is_err()
    );

    // A default CurtainWallSpec (legacy fields only) must still serialize
    // without any optional P1 field; this is the common old v54-v61 shape.
    let legacy_spec = curtain_wall::CurtainWallSpec::default();
    let spec_json = serde_json::to_value(&legacy_spec).unwrap();
    assert!(spec_json.get("arc").is_none());
    assert!(spec_json.get("frame_surface").is_none());
    assert!(spec_json.get("panel_surface").is_none());
}

#[test]
fn p1_genuine_v59_v60_v61_fixtures_export_byte_identical() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    for (name, version) in [
        ("v59-nanting.json", 59),
        ("v60-savoye.json", 60),
        ("v61-ramp.json", 61),
    ] {
        let path = repo().join("tests/fixtures/p1_legacy").join(name);
        let original = std::fs::read(&path).unwrap();
        let value: Value = serde_json::from_slice(&original).unwrap();
        assert_eq!(value["schema_version"], version);
        let project = storage::JsonAdapter.import(&original).unwrap();
        let exported = storage::JsonAdapter.export(&project).unwrap();
        // The two `_openarchi_*` headers are save envelopes, not model state;
        // the existing import path intentionally strips them. Compare the
        // canonical bytes of the document body (everything else is exact).
        let mut canonical = value.clone();
        let map = canonical.as_object_mut().unwrap();
        assert!(map.remove("_openarchi_document_id").is_some());
        assert!(map.remove("_openarchi_save_id").is_some());
        let expected = serde_json::to_vec_pretty(&canonical).unwrap();
        if exported != expected {
            let first = expected
                .iter()
                .zip(&exported)
                .position(|(a, b)| a != b)
                .unwrap_or(expected.len().min(exported.len()));
            panic!(
                "legacy {name} body changed: expected {} bytes, exported {} bytes, first diff at {first}\nexpected: {:?}\nexported: {:?}",
                expected.len(),
                exported.len(),
                String::from_utf8_lossy(
                    &expected[first.saturating_sub(80)..expected.len().min(first + 200)]
                ),
                String::from_utf8_lossy(
                    &exported[first.saturating_sub(80)..exported.len().min(first + 200)]
                ),
            );
        }
        let reopened = storage::JsonAdapter.import(&exported).unwrap();
        assert_eq!(storage::JsonAdapter.export(&reopened).unwrap(), exported);
    }
}
