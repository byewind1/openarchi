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
    assert_eq!(raw["schema_version"], 53, "Native Lamp must use format 53");
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(
        portable_value(&host.document.editor.project),
        portable_value(&reopened.project),
        "Complete project changed on save/reopen: {}",
        path.display()
    );
}

#[test]
fn lamp_real_cli_and_mcp_share_parameters_history_and_storage() {
    let root = std::env::temp_dir().join(format!("lamp-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let baseline = host.document.editor.project.clone();
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-lamp-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/lamp_cli_scenario.py"))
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
    save_and_check(&host, &root.join("灯具创建.openarchi.json"));

    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert!(host.document.editor.project.elements.iter().any(|element| {
        matches!(&element.shape, Shape::Lamp { spec }
            if !spec.is_on && spec.luminous_flux_lm == 1800. && spec.light_rgb == [255, 200, 150])
    }));
    save_and_check(&host, &root.join("灯具MCP重做.openarchi.json"));
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, created);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, baseline);
}
