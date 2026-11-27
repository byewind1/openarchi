#![cfg(unix)]
use atelier_bim::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    concept_mass::ConceptMassSpec,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    storage,
};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

// Save-as deliberately relocates embedded assets. Compare every project field,
// replacing only readable file paths by independently calculated byte hashes.
fn portable_value(project: &Project) -> serde_json::Value {
    use sha2::{Digest, Sha256};
    fn normalize(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(object) => {
                for (key, child) in object {
                    if key == "path" {
                        if let Some(path) = child.as_str() {
                            if let Ok(bytes) = std::fs::read(path) {
                                *child = serde_json::json!({"verified_file_sha256": format!("{:x}", Sha256::digest(bytes))});
                                continue;
                            }
                        }
                    }
                    normalize(child);
                }
            }
            serde_json::Value::Array(array) => array.iter_mut().for_each(normalize),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(project).unwrap();
    normalize(&mut value);
    value
}
fn assert_portable_roundtrip(expected: &Project, actual: &Project, root: &std::path::Path) {
    let before = portable_value(expected);
    let after = portable_value(actual);
    if before != after {
        std::fs::write(
            root.join("roundtrip-expected.json"),
            serde_json::to_vec_pretty(&before).unwrap(),
        )
        .unwrap();
        std::fs::write(
            root.join("roundtrip-actual.json"),
            serde_json::to_vec_pretty(&after).unwrap(),
        )
        .unwrap();
        panic!(
            "Project roundtrip mismatch; private evidence: {}",
            root.display()
        );
    }
}

#[test]
fn python_script_builds_three_masses_through_shared_host_and_atomic_provenance() {
    let root = std::path::PathBuf::from("/tmp").join(format!(
        "oa-script-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&root).unwrap();
    // This integration-test executable has one test. Environment is configured
    // before Endpoint starts its worker; no user application settings are changed.
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut project = Project::default();
    project.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(8., 0.),
                    Point::new(8., 6.),
                    Point::new(0., 6.),
                ],
                height: 6.,
                ..Default::default()
            },
        },
    );
    let mut host = ApplicationHost::new(project);
    if let Some(path) = std::env::var_os("OPENARCHI_CLI_TEST_PROJECT") {
        host.document.editor = Editor::from_stored_document(std::path::Path::new(&path)).unwrap();
    }
    let baseline = host.document.editor.project.clone();
    let socket = root.join("runtime").join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = std::fs::File::create(root.join("stdout.txt")).unwrap();
    let errors = std::fs::File::create(root.join("stderr.txt")).unwrap();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/script_host_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(socket)
        .arg(&root)
        .stdout(Stdio::from(output))
        .stderr(Stdio::from(errors))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let initial_revision = host.document.editor.revision;
    let mut saved_change = false;
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if !saved_change && host.document.editor.revision == initial_revision + 1 {
            let changed = root.join("committed.openarchi.json");
            storage::save_document(
                &host.document.editor.project,
                &changed,
                host.document.editor.project_identity(),
            )
            .unwrap();
            assert_portable_roundtrip(
                &host.document.editor.project,
                &Editor::from_stored_document(&changed).unwrap().project,
                &root,
            );
            assert!(
                host.document.editor.project != baseline,
                "Commit did not change the model"
            );
            saved_change = true;
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) {
            child.kill().unwrap();
            panic!("Script scenario timed out; evidence {}", root.display());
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
    assert!(saved_change, "Committed state was not observed and saved");
    assert!(
        host.document.editor.project == baseline,
        "Shared Undo changed unrelated project state; evidence {}",
        root.display()
    );
    let saved = root.join("roundtrip.openarchi.json");
    storage::save_document(&baseline, &saved, host.document.editor.project_identity()).unwrap();
    assert_portable_roundtrip(
        &baseline,
        &Editor::from_stored_document(&saved).unwrap().project,
        &root,
    );
    println!("{stdout}\nEvidence: {}", root.display());
    drop(endpoint);
}
