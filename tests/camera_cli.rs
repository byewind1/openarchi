#![cfg(unix)]
//! Real CLI and stdio MCP subprocesses for persistent Camera viewpoints.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    automation_ipc::Endpoint,
    editor::Editor,
    model::Project,
    storage,
    viewpoints::Projection,
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn save_and_check(host: &ApplicationHost, path: &Path) {
    storage::save_document(
        &host.document.editor.project,
        path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        raw["schema_version"], 55,
        "Persistent Camera viewpoints must use format 55"
    );
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(
        host.document.editor.project.drawings.viewpoints,
        reopened.project.drawings.viewpoints
    );
}

#[test]
fn camera_real_cli_and_mcp_share_parameters_history_and_storage() {
    let root = std::env::temp_dir().join(format!("camera-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-cam-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/camera_cli_scenario.py"))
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
    assert_eq!(
        host.document
            .editor
            .project
            .drawings
            .viewpoints
            .cameras
            .len(),
        1
    );
    save_and_check(&host, &root.join("相机创建.openarchi.json"));

    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert!(matches!(
        host.document.editor.project.drawings.viewpoints.cameras[0]
            .spec
            .projection,
        Projection::Orthographic {
            vertical_span_m
        } if (vertical_span_m - 24.).abs() < 1e-9
    ));
    save_and_check(&host, &root.join("相机MCP重做.openarchi.json"));
}
