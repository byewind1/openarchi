#![cfg(unix)]
//! Real CLI and stdio MCP subprocesses against the same isolated ApplicationHost.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    automation_ipc::Endpoint,
    editor::Editor,
    model::{Project, Shape},
    storage,
};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

// Save-as relocates linked assets. Compare their bytes, not their relocated path.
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
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        raw["schema_version"], 48,
        "Native Railing must use format 48"
    );
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(
        portable_value(&host.document.editor.project),
        portable_value(&reopened.project),
        "Complete project changed on save/reopen: {}",
        path.display()
    );
}

#[test]
fn railing_real_cli_and_mcp_share_parameters_history_and_storage() {
    let root = std::env::var_os("OPENARCHI_RAILING_TEST_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("railing-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    // This integration executable contains only this test; setup precedes workers.
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let input = std::env::var_os("OPENARCHI_RAILING_TEST_PROJECT").map(PathBuf::from);
    let input_bytes = input.as_ref().map(|p| std::fs::read(p).unwrap());
    let mut host = ApplicationHost::new(Project::default());
    if let Some(path) = &input {
        host.document.editor = Editor::from_stored_document(path).unwrap();
    }
    let original_scope = host.document.editor.project.plan_options.active_worksheet;
    if original_scope.is_some() {
        let request = atelier_bim::application_host::worksheet_navigation::NavigateWorksheet {
            worksheet: None,
            expected_context_revision: host.worksheet_context_revision(),
        };
        host.navigate_worksheet(host.context(), &request).unwrap();
    }
    let baseline = host.document.editor.project.clone();
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-rail-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/railing_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(repo.join("scripts/openarchi-mcp.py"))
        .arg(socket)
        .arg(&root)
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
            panic!("CLI/MCP timeout; evidence at {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "CLI/MCP failed at {}: {}",
        root.display(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap()
    );
    let created = host.document.editor.project.clone();
    assert_eq!(created.elements.len(), baseline.elements.len() + 1);
    assert_eq!(
        &created.elements[..baseline.elements.len()],
        &baseline.elements
    );
    save_and_check(&host, &root.join("栏杆创建.openarchi.json"));

    // The last MCP update was undone through its original operation receipt.
    // Native Redo must restore the same parameters, then native Undo removes
    // that edit and the original batch without affecting preexisting elements.
    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert!(host.document.editor.project.elements.iter().any(|element| {
        matches!(&element.shape, Shape::Railing { spec }
            if spec.height == 1.8 && spec.post_spacing == 0.6
                && spec.rail_top_heights == vec![0.6, 1.2])
    }));
    save_and_check(&host, &root.join("MCP参数修改重做.openarchi.json"));
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, created);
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
            "input_sha256": input_bytes.as_ref().map(|b| format!("{:x}", Sha256::digest(b))),
            "original_elements": baseline.elements.len(), "created_elements": 1, "input_worksheet_scope": original_scope,
            "cli": "railing create/preview/cancel/parameters/invalid dimensions/count/type/revision/context/refusal/readback/undo",
            "mcp": "stdio adapter discovery/update/refusal/readback/undo",
            "native_host": "redo/undo and two full save/reopen comparisons",
            "desktop_ui": "not tested by this headless integration"
        }))
        .unwrap(),
    )
    .unwrap();
    eprintln!("Railing CLI/MCP evidence: {}", root.display());
}
