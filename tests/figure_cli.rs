#![cfg(unix)]
//! Real CLI and stdio MCP subprocesses for placed raster Figures with trusted byte admission.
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

fn save_and_check(host: &ApplicationHost, path: &Path) {
    storage::save_document(
        &host.document.editor.project,
        path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let reopened = Editor::from_stored_document(path).unwrap();
    assert_eq!(
        host.document.editor.project.drawings.pages.len(),
        reopened.project.drawings.pages.len()
    );
    for (a, b) in host
        .document
        .editor
        .project
        .drawings
        .pages
        .iter()
        .zip(&reopened.project.drawings.pages)
    {
        assert_eq!(a.id, b.id);
        assert_eq!(a.name, b.name);
        assert_eq!(a.sha256, b.sha256);
        assert_eq!(a.pixels, b.pixels);
        assert_eq!(a.placement, b.placement);
    }
}

#[test]
fn figure_real_cli_and_mcp_admit_bytes_plan_update_undo_and_reopen() {
    let root = std::env::temp_dir().join(format!("figure-{}", storage::new_document_identity()));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
        std::env::set_var("OPENARCHI_DRAWING_ASSETS_DIR", root.join("drawing-assets"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-fig-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/figure_cli_scenario.py"))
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
    assert_eq!(host.document.editor.project.drawings.pages.len(), 1);
    save_and_check(&host, &root.join("图片创建.openarchi.json"));

    assert!(!host.document.editor.redo.is_empty());
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    let updated = &host.document.editor.project.drawings.pages[0];
    assert_eq!(updated.name, "更新后总图");
    assert_eq!(updated.placement.as_ref().unwrap().angle, 30.);
    save_and_check(&host, &root.join("图片MCP重做.openarchi.json"));
}
