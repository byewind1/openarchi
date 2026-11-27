#![cfg(unix)]
use atelier_bim::{
    application_host::ApplicationHost, automation_ipc::Endpoint, editor::Editor, storage,
};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn cutaway_real_cli_preview_cancel_commit_readback_undo_and_refusal() {
    let root = std::path::PathBuf::from("/tmp").join(format!(
        "oa-cutaway-cli-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&root).unwrap();
    // This executable has one test; configure before the Endpoint starts its worker.
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(storage::startup_example());
    if let Some(path) = std::env::var_os("OPENARCHI_CLI_TEST_PROJECT") {
        host.document.editor = Editor::from_stored_document(std::path::Path::new(&path)).unwrap();
    }
    let baseline = host.document.editor.project.clone();
    let socket = root.join("runtime").join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/cutaway_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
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
    let initial_revision = host.document.editor.revision;
    let start = Instant::now();
    let mut saved = false;
    let mut paused = false;
    let status = loop {
        if !paused && root.join("pause-requested").exists() {
            host.pause_remote_writes(true);
            std::fs::write(root.join("pause-ready"), b"paused").unwrap();
            paused = true;
        }
        endpoint.poll_with_host(&mut host, None);
        if !saved && host.document.editor.revision == initial_revision + 1 {
            let path = root.join("confirmed.openarchi.json");
            storage::save_document(
                &host.document.editor.project,
                &path,
                host.document.editor.project_identity(),
            )
            .unwrap();
            let read = Editor::from_stored_document(&path).unwrap();
            assert_eq!(
                read.project.plan_options.cutaway,
                host.document.editor.project.plan_options.cutaway
            );
            assert_eq!(
                read.project.elements, baseline.elements,
                "View cutting changed source elements"
            );
            assert!(read.project.plan_options.cutaway.enabled);
            assert_eq!(read.project.plan_options.cutaway.planes.len(), 1);
            assert_eq!(host.document.editor.undo.len(), 1);
            saved = true;
        }
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) {
            child.kill().unwrap();
            panic!("Cutaway CLI timed out; evidence {}", root.display());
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
    assert!(saved && paused);
    assert_eq!(
        host.document.editor.project, baseline,
        "Undo changed unrelated project state"
    );
    assert!(host.document.editor.undo.is_empty());
    println!("{stdout}\nEvidence: {}", root.display());
}
