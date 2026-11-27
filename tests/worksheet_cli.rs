#![cfg(unix)]
//! Worksheet commands through real CLI/MCP subprocesses and one application host.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    automation_ipc::Endpoint,
    drawings::Worksheet,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    storage,
};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn portable_value(project: &Project) -> serde_json::Value {
    fn normalize(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(fields) => {
                for (key, value) in fields {
                    if key == "path"
                        && let Some(path) = value.as_str()
                        && let Ok(bytes) = std::fs::read(path)
                    {
                        *value = serde_json::json!({"file_sha256": format!("{:x}", Sha256::digest(bytes))});
                        continue;
                    }
                    normalize(value);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(normalize),
            _ => {}
        }
    }
    let mut value = serde_json::to_value(project).unwrap();
    normalize(&mut value);
    value
}

fn save_and_check(host: &ApplicationHost, path: &Path) {
    storage::save_document(
        &host.document.editor.project,
        path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(
        portable_value(&host.document.editor.project),
        portable_value(&reopened.project),
        "Complete worksheet project changed on save/reopen: {}",
        path.display()
    );
}

#[test]
fn worksheet_real_cli_mcp_preserve_references_history_and_saved_parameters() {
    let root = std::env::var_os("OPENARCHI_WORKSHEET_TEST_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("worksheet-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let input = std::env::var_os("OPENARCHI_WORKSHEET_TEST_PROJECT").map(PathBuf::from);
    let input_bytes = input.as_ref().map(|path| std::fs::read(path).unwrap());
    let mut host = ApplicationHost::new(Project::default());
    if let Some(path) = &input {
        host.document.editor = Editor::from_stored_document(path).unwrap();
    }
    // Add a deletion-protection fixture to this independent in-memory host.
    // The supplied project is read-only input and is never overwritten.
    let project = &mut host.document.editor.project;
    let referenced_id = project.drawings.next_id().unwrap();
    project.drawings.worksheets.push(Worksheet {
        id: referenced_id,
        name: "引用保护测试工作表".into(),
    });
    let line = project.add(
        project.stories[0].id,
        Material::Plaster,
        Shape::Polyline {
            points: vec![Point::new(0., 0.), Point::new(2., 1.)],
            arcs: vec![],
        },
    );
    project
        .elements
        .iter_mut()
        .find(|e| e.id == line)
        .unwrap()
        .worksheet = Some(referenced_id);
    project.validate().unwrap();
    let baseline = project.clone();
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-wsheet-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/worksheet_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(repo.join("scripts/openarchi-mcp.py"))
        .arg(socket)
        .arg(&root)
        .arg(referenced_id.to_string())
        .stdout(Stdio::from(
            std::fs::File::create(root.join("stdout.txt")).unwrap(),
        ))
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr.txt")).unwrap(),
        ))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("Worksheet CLI/MCP timeout; evidence at {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "Worksheet CLI/MCP failed at {}: {}",
        root.display(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap()
    );
    let result: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("场景结果.json")).unwrap()).unwrap();
    let created_id = result["created_id"].as_u64().unwrap();
    let renamed = host.document.editor.project.clone();
    assert_eq!(renamed.elements, baseline.elements);
    assert_eq!(
        renamed.drawings.worksheets.len(),
        baseline.drawings.worksheets.len() + 1
    );
    assert_eq!(
        renamed
            .drawings
            .worksheets
            .iter()
            .find(|w| w.id == created_id)
            .unwrap()
            .name,
        result["cli_name"].as_str().unwrap()
    );
    save_and_check(&host, &root.join("CLI工作表改名.openarchi.json"));
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert_eq!(
        host.document
            .editor
            .project
            .drawings
            .worksheets
            .iter()
            .find(|w| w.id == created_id)
            .unwrap()
            .name,
        result["mcp_name"].as_str().unwrap()
    );
    save_and_check(&host, &root.join("MCP工作表改名重做.openarchi.json"));
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, renamed);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, baseline);
    if let (Some(path), Some(bytes)) = (&input, &input_bytes) {
        assert_eq!(
            &std::fs::read(path).unwrap(),
            bytes,
            "Source project was modified"
        );
    }
    std::fs::write(
        root.join("验证结果.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "status": "pass", "input": input,
            "input_sha256": input_bytes.as_ref().map(|bytes| format!("{:x}", Sha256::digest(bytes))),
            "referenced_fixture_worksheet": referenced_id,
            "created_worksheet": created_id,
            "cli": "create/prepare/cancel/rename/remove/refusal/readback/undo",
            "mcp": "stdio adapter describe/rename/refusal/readback/undo",
            "native_host": "redo/undo and two complete save/reopen comparisons",
            "desktop_ui": "not tested by this headless integration"
        }))
        .unwrap(),
    )
    .unwrap();
    eprintln!("Worksheet CLI/MCP evidence: {}", root.display());
}
