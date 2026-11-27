#![cfg(unix)]
use atelier_bim::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    model::{Point, Project},
    storage,
};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn wall_surface_shared_cli_transactions() {
    let root = std::env::var_os("OPENARCHI_WALL_SURFACE_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!(
            "wall-surfaces-{}",
            storage::new_document_identity()
        ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    host.document
        .editor
        .place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
        .unwrap();
    let original = host.document.editor.project.clone();
    let socket = std::env::temp_dir()
        .join(format!(
            "oa-wsurf-{}",
            &storage::new_document_identity()[..10]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/wall_surface_cli_scenario.py"))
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
    let start = Instant::now();
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            panic!("CLI timeout");
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "{}",
        std::fs::read_to_string(root.join("stderr.txt")).unwrap()
    );
    assert_eq!(host.document.editor.project.elements, original.elements);
    use atelier_bim::model::ModelAdapter;
    let saved = storage::JsonAdapter
        .export(&host.document.editor.project)
        .unwrap();
    let restored = storage::JsonAdapter.import(&saved).unwrap();
    assert_eq!(restored.elements, original.elements);
}
