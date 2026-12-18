#![cfg(unix)]
//! Real CLI and stdio MCP subprocesses for Batch 3 Viewpoints (Section, Elevation,
//! Interior Elevation, Detail, 3D Document) and Document Placed Drawing against ApplicationHost.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    automation_ipc::Endpoint,
    editor::Editor,
    model::Project,
    storage,
};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn save_and_check_format57(host: &ApplicationHost, path: &Path) {
    storage::save_document(
        &host.document.editor.project,
        path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        raw["schema_version"], 57,
        "Batch 3 Viewpoints / Placed Drawings must use format 57"
    );
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(reopened.project, host.document.editor.project);

    // Reject forged schema_version 56 when format 57 content is present
    let mut forged = raw;
    forged["schema_version"] = serde_json::json!(56);
    let forged_path = path.with_extension("forged.json");
    std::fs::write(&forged_path, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(Editor::from_stored_document(&forged_path).is_err());
    let _ = std::fs::remove_file(&forged_path);
}

#[test]
fn batch3_viewpoints_and_drawing_real_cli_and_mcp_share_projections_history_and_format57() {
    let root = std::env::temp_dir().join(format!(
        "viewpoints-batch3-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = std::env::temp_dir()
        .join(format!("oa-b3-{}", &storage::new_document_identity()[..10]))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/viewpoints_batch3_cli_scenario.py"))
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

    let vp = &host.document.editor.project.drawings.viewpoints;
    assert_eq!(vp.sections.len(), 1);
    assert_eq!(vp.elevations.len(), 1);
    assert_eq!(vp.interior_elevations.len(), 1);
    assert_eq!(vp.interior_elevations[0].markers.len(), 2);
    assert_eq!(vp.details.len(), 1);
    assert_eq!(vp.documents_3d.len(), 1);
    assert_eq!(vp.placed_drawings.len(), 1);
    save_and_check_format57(&host, &root.join("第3批视点与图纸.openarchi.json"));

    // Undo happened in CLI at the end of scenario (undoing Drawing Refresh); Redo restores it
    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    let q = atelier_bim::drawing_instance::query_all(&host.document.editor.project);
    assert_eq!(q["drawings"][0]["stale"], false);
    save_and_check_format57(&host, &root.join("第3批重做刷新.openarchi.json"));
}
