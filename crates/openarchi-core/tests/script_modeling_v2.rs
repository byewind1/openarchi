#![cfg(unix)]
//! D2-S2 acceptance: real Python SDK v2, controlled re-run, v60 roundtrip.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    editor::Editor,
    model::{Material, ModelAdapter, Point, Project, Shape},
    scripting,
    storage::{self, JsonAdapter},
};
use serde_json::json;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn sha256_hex(value: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

#[test]
fn sdk_v2_pavilion_parameter_rerun_protects_user_modified_and_rejects_by_default() {
    let root = std::path::PathBuf::from("/tmp").join(format!(
        "oa-script-v2-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = root.join("runtime").join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = common::repo_root();
    let output = std::fs::File::create(root.join("stdout.txt")).unwrap();
    let errors = std::fs::File::create(root.join("stderr.txt")).unwrap();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/script_modeling_v2_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(socket)
        .arg(&root)
        .stdout(Stdio::from(output))
        .stderr(Stdio::from(errors))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let initial_revision = host.document.editor.revision;
    let mut saved = false;
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if !saved && host.document.editor.revision > initial_revision {
            let path = root.join("pavilion-v60.openarchi.json");
            storage::save_document(
                &host.document.editor.project,
                &path,
                host.document.editor.project_identity(),
            )
            .unwrap();
            let raw: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            assert_eq!(
                raw["schema_version"],
                json!(65),
                "v2 script outputs carry semantic keys and require v65"
            );
            assert_eq!(
                Editor::from_stored_document(&path).unwrap().project,
                host.document.editor.project,
                "v60 document must roundtrip exactly"
            );
            saved = true;
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(180) {
            child.kill().unwrap();
            panic!("Script v2 scenario timed out; evidence {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = std::fs::read_to_string(root.join("stdout.txt")).unwrap();
    let stderr = std::fs::read_to_string(root.join("stderr.txt")).unwrap();
    assert!(
        status.success(),
        "{stdout}\n{stderr}\nEvidence: {}",
        root.display()
    );
    assert!(saved, "no committed v2 script revision observed");
    assert!(stdout.contains("\"status\": \"pass\""), "{stdout}");

    let committed = host.document.editor.project.clone();
    let v60 = root.join("pavilion-final.openarchi.json");
    storage::save_document(&committed, &v60, host.document.editor.project_identity()).unwrap();
    let reopened = Editor::from_stored_document(&v60).unwrap().project;
    assert_eq!(
        reopened, committed,
        "final v60 undo/redo state must roundtrip"
    );
    assert_eq!(committed.script_records.len(), 3);
    let last = committed.script_records.last().unwrap();
    assert_eq!(last.source.version, 2);
    assert_eq!(last.skipped_user_modified, vec!["l0_outer_1".to_string()]);
    assert!(last.source.base_run_id.is_some());

    host.document.editor.undo();
    assert_ne!(host.document.editor.project, committed);
    host.document.editor.redo();
    assert_eq!(host.document.editor.project, committed);
    println!("{stdout}\nEvidence: {}", root.display());
    drop(endpoint);
}

#[test]
fn v2_script_records_gate_v60_without_changing_v44_bytes_or_fields() {
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(6., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    let element = project.elements.iter().find(|e| e.id == id).unwrap();
    let fingerprint = openarchi_core::automation_journal::canonical_hash(element).unwrap();
    let source = scripting::Source {
        version: 1,
        run_id: "1".repeat(64),
        source: "x".into(),
        source_sha256: sha256_hex("x"),
        parameters: json!({}),
        input_sha256: "a".repeat(64),
        assumptions: vec![],
        base_run_id: None,
        update_policy: None,
    };
    let mut outputs = std::collections::BTreeMap::new();
    outputs.insert("wall".to_string(), id);
    let mut fingerprints = std::collections::BTreeMap::new();
    fingerprints.insert("wall".to_string(), fingerprint);
    project.script_records.push(scripting::Record {
        source,
        outputs,
        fingerprints,
        skipped_user_modified: vec![],
        removed_keys: vec![],
    });
    let v1_bytes = JsonAdapter.export(&project).unwrap();
    let v1_raw: serde_json::Value = serde_json::from_slice(&v1_bytes).unwrap();
    assert_eq!(v1_raw["schema_version"], json!(44));
    let text = String::from_utf8(v1_bytes.clone()).unwrap();
    for field in [
        "base_run_id",
        "update_policy",
        "skipped_user_modified",
        "removed_keys",
    ] {
        assert!(!text.contains(field), "v1 wire must not gain {field}");
    }
    assert_eq!(JsonAdapter.import(&v1_bytes).unwrap(), project);

    let mut v2 = project.clone();
    let mut source = v2.script_records[0].source.clone();
    source.version = 2;
    source.run_id = "2".repeat(64);
    v2.script_records.push(scripting::Record {
        source,
        outputs: v2.script_records[0].outputs.clone(),
        fingerprints: v2.script_records[0].fingerprints.clone(),
        skipped_user_modified: vec!["wall".into()],
        removed_keys: vec![],
    });
    let v2_bytes = JsonAdapter.export(&v2).unwrap();
    let v2_raw: serde_json::Value = serde_json::from_slice(&v2_bytes).unwrap();
    assert_eq!(v2_raw["schema_version"], json!(60));
    assert_eq!(JsonAdapter.import(&v2_bytes).unwrap(), v2);

    v2.script_records.pop();
    assert_eq!(
        JsonAdapter.export(&v2).unwrap(),
        v1_bytes,
        "removing v2 records must restore byte-identical v44 output"
    );
}
