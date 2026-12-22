#![cfg(unix)]
//! Real CLI and stdio MCP subprocesses against the same isolated ApplicationHost.
mod common;
use openarchi_core::{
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
        raw["schema_version"], 51,
        "Native GridElement must use format 51"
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
fn grid_elements_real_cli_mcp_share_parameters_scope_history_and_storage() {
    let root = std::env::var_os("OPENARCHI_GRID_ELEMENT_TEST_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("grid_element-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    // This integration executable contains only this test; setup precedes workers.
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let input = std::env::var_os("OPENARCHI_GRID_ELEMENT_TEST_PROJECT").map(PathBuf::from);
    let input_bytes = input.as_ref().map(|p| std::fs::read(p).unwrap());
    let mut host = ApplicationHost::new(Project::default());
    if let Some(path) = &input {
        host.document.editor = Editor::from_stored_document(path).unwrap();
    }
    let original_scope = host.document.editor.project.plan_options.active_worksheet;
    let worksheet = host.document.editor.project.drawings.next_id().unwrap();
    host.document
        .editor
        .project
        .drawings
        .worksheets
        .push(openarchi_core::drawings::Worksheet {
            id: worksheet,
            name: "轴网CLI隔离工作表".into(),
        });
    let navigate = openarchi_core::application_host::worksheet_navigation::NavigateWorksheet {
        worksheet: Some(worksheet),
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.navigate_worksheet(host.context(), &navigate).unwrap();
    let baseline = host.document.editor.project.clone();
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-grid-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = common::repo_root();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/grid_element_cli_scenario.py"))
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
        if start.elapsed() > Duration::from_secs(240) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("GridElement CLI/MCP timeout: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "GridElement CLI/MCP failed at {}: {}",
        root.display(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap()
    );
    let result: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("场景结果.json")).unwrap()).unwrap();
    let created = host.document.editor.project.clone();
    assert_eq!(created.elements.len(), baseline.elements.len() + 4);
    assert_eq!(
        &created.elements[..baseline.elements.len()],
        &baseline.elements
    );
    assert!(
        created.elements[baseline.elements.len()..]
            .iter()
            .all(|e| e.worksheet == Some(worksheet))
    );
    assert_eq!(
        host.document.editor.project.grid_settings,
        baseline.grid_settings
    );
    save_and_check(&host, &root.join("轴网创建.openarchi.json"));
    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    for element in &host.document.editor.project.elements[baseline.elements.len()..] {
        let Shape::Drafting { spec } = &element.shape else {
            panic!("not Drafting")
        };
        let openarchi_core::drafting::DraftingGeometry::GridElement { spec } = &spec.geometry
        else {
            panic!("not GridElement")
        };
        let name = result["ids"]
            .as_object()
            .unwrap()
            .iter()
            .find(|(_, id)| id.as_u64() == Some(element.id))
            .unwrap()
            .0;
        let expected: openarchi_core::grid_element::GridElementSpec =
            serde_json::from_value(result["mcp_specs"][name].clone()).unwrap();
        assert_eq!(*spec, expected);
    }
    assert_eq!(
        host.document.editor.project.grid_settings,
        baseline.grid_settings
    );
    save_and_check(&host, &root.join("MCP轴网改参重做.openarchi.json"));
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, created);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, baseline);
    if let (Some(path), Some(bytes)) = (&input, &input_bytes) {
        assert_eq!(
            &std::fs::read(path).unwrap(),
            bytes,
            "Original project changed"
        );
    }
    std::fs::write(root.join("验证结果.json"),serde_json::to_vec_pretty(&serde_json::json!({
        "status":"pass","input":input,
        "input_sha256":input_bytes.as_ref().map(|b|format!("{:x}",Sha256::digest(b))),
        "input_worksheet_scope":original_scope,"fixture_worksheet":worksheet,
        "original_elements":baseline.elements.len(),"created_grid_elements":4,
        "cli":"create/cancel/duplicate labels/marker modes/independent inset geometry/label centres/scope/stale and invalid refusal",
        "mcp":"real stdio discovery/invalid update/full parameters/independent shape and derived axis readback/undo",
        "host":"native redo/undo and two format51 full-project save/reopen comparisons",
        "desktop_ui":"not tested by this headless integration"
    })).unwrap()).unwrap();
    eprintln!("GridElement CLI/MCP evidence: {}", root.display());
}
