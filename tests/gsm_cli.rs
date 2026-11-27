#![cfg(unix)]
use atelier_bim::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    model::{Project, Shape},
    storage,
};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
#[ignore = "Requires explicit private real GSM and converter; no Archicad connection"]
fn real_gsm_cli_prepares_cancels_commits_edits_undoes_and_reopens() {
    run_gsm_cli();
}

#[test]
#[ignore = "Explicit private stock library package and local converter; standalone OA evaluation"]
fn installed_furniture_cli_transactions_and_persistence() {
    assert!(std::env::var_os("OPENARCHI_GSM_STOCK_OBJECT").is_some());
    run_gsm_cli();
}
fn run_gsm_cli() {
    let source =
        PathBuf::from(std::env::var_os("OPENARCHI_GSM_PROBE_FILE").expect("Explicit private GSM"));
    let converter = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_CONVERTER").expect("Explicit converter"),
    );
    let output = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_OUTPUT").expect("Private evidence root"),
    );
    let root = output.join(format!("native-cli-{}", storage::new_document_identity()));
    std::fs::create_dir(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let baseline = host.document.editor.project.clone();
    let socket = PathBuf::from("/tmp")
        .join(format!(
            "oa-gsm-{}",
            &storage::new_document_identity()[..12]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let hash = atelier_bim::gsm::source::file_hash(&converter, 512 * 1024 * 1024).unwrap();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/gsm_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(socket)
        .arg(&root)
        .arg(source)
        .arg(converter)
        .arg(hash)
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
        if start.elapsed() > Duration::from_secs(240) {
            child.kill().unwrap();
            panic!("CLI timeout: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "{}\n{}\n{}",
        std::fs::read_to_string(root.join("stdout.txt")).unwrap(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap(),
        root.display()
    );
    let objects = host
        .document
        .editor
        .project
        .elements
        .iter()
        .filter_map(|e| {
            if let Shape::GsmObject { spec } = &e.shape {
                Some((
                    e.id,
                    spec.snapshot(e.id, host.document.editor.project.elevation(e.story))
                        .unwrap(),
                ))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(objects.len(), 2);
    let baseline_height = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find_map(|e| {
            if let Shape::GsmObject { spec } = &e.shape {
                spec.bundle
                    .definition()
                    .parameters
                    .iter()
                    .find(|p| {
                        p.name.eq_ignore_ascii_case(
                            &std::env::var("OPENARCHI_GSM_HEIGHT_PARAMETER").unwrap_or_else(|_| {
                                (if std::env::var_os("OPENARCHI_GSM_STOCK_OBJECT").is_some() {
                                    "zzyzx"
                                } else {
                                    "height"
                                })
                                .to_owned()
                            }),
                        )
                    })
                    .and_then(|p| p.value)
            } else {
                None
            }
        })
        .unwrap();
    assert!((objects[0].1.bounds[1].z - baseline_height).abs() < 1e-10);
    assert!((objects[1].1.bounds[1].z - 1.2).abs() < 1e-10);
    let saved = root.join("参数化对象.openarchi.json");
    storage::save_document(
        &host.document.editor.project,
        &saved,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let restored = atelier_bim::editor::Editor::from_stored_document(&saved).unwrap();
    assert_eq!(restored.project, host.document.editor.project);
    assert_ne!(restored.project, baseline);
    println!("Evidence: {}", root.display());
}
