#![cfg(unix)]
//! AX-S2 acceptance: real CLI/MCP read-only view snapshots plus the Savoye
//! controlled-copy review images.
use atelier_bim::{
    application_host::ApplicationHost, automation_ipc::Endpoint, model::Project, storage,
};
use serde_json::{Value, json};
use sha2::Digest as _;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// bind_application resolves its read-only journal path from process env. Hold
/// this lock (and the env) for each test so the two tests in this binary never
/// observe each other's temporary directory.
fn read_only_environment(root: &Path) -> std::sync::MutexGuard<'static, ()> {
    let guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    unsafe {
        std::env::remove_var("OPENARCHI_AUTOMATION_WRITE");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    guard
}

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        endpoint.poll_with_host(host, None);
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("snapshot CLI/MCP scenario timed out");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn render_view_snapshot_real_cli_and_mcp_are_read_only() {
    let root = std::env::temp_dir().join(format!(
        "oa-view-snapshot-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let _env = read_only_environment(&root);
    let socket_root =
        std::env::temp_dir().join(format!("oa-vs-{}", &storage::new_document_identity()[..12]));
    std::fs::create_dir_all(&socket_root).unwrap();
    let socket = socket_root.join("ipc/app.sock");
    let mut host = ApplicationHost::new(Project::demo());
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let project = host.document.editor.project.clone();
    let revision = host.document.editor.revision;
    let dirty = host.document.editor.dirty();
    let session = host.document.editor.document_session();
    let undo = host.document.editor.undo.len();
    let redo = host.document.editor.redo.len();
    let stdout = std::fs::File::create(root.join("stdout.txt")).unwrap();
    let stderr = std::fs::File::create(root.join("stderr.txt")).unwrap();
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/render_view_snapshot_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(repo().join("scripts/openarchi-mcp.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(300),
    );
    assert!(
        status.success(),
        "CLI/MCP snapshot scenario failed: {}\n{}",
        std::fs::read_to_string(root.join("stdout.txt")).unwrap_or_default(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap_or_default()
    );
    assert_eq!(
        host.document.editor.project, project,
        "model must be untouched"
    );
    assert_eq!(
        host.document.editor.revision, revision,
        "revision must be untouched"
    );
    assert_eq!(
        host.document.editor.dirty(),
        dirty,
        "dirty flag must be untouched"
    );
    assert_eq!(host.document.editor.document_session(), session);
    assert_eq!(
        host.document.editor.undo.len(),
        undo,
        "undo stack must be untouched"
    );
    assert_eq!(
        host.document.editor.redo.len(),
        redo,
        "redo stack must be untouched"
    );
    for name in [
        "cli-plan.png",
        "cli-axon_3d.png",
        "cli-elevation.png",
        "cli-section.png",
        "mcp-plan-story1.png",
    ] {
        let bytes = std::fs::read(root.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name} is not a PNG");
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        let painted = decoded
            .pixels()
            .filter(|pixel| pixel[0] < 245 || pixel[1] < 245 || pixel[2] < 245)
            .count();
        assert!(painted > 200, "{name} appears blank");
        if name == "cli-section.png" {
            let cut_fill = decoded
                .pixels()
                .filter(|pixel| pixel[0] == 214 && pixel[1] == 214 && pixel[2] == 214)
                .count();
            assert!(cut_fill > 200, "section lacks closed cut fills");
        }
    }
    let log: Value =
        serde_json::from_slice(&std::fs::read(root.join("scenario.json")).unwrap()).unwrap();
    assert!(
        log.as_array()
            .is_some_and(|items| items.iter().any(|item| item.get("mcp").is_some())),
        "scenario must include real MCP stdio exchanges"
    );
    drop(endpoint);
    drop(host);
    std::fs::remove_dir_all(root).unwrap();
    let _ = std::fs::remove_dir_all(socket_root);
}

fn cli_snapshot(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    socket: &Path,
    params: Value,
) -> Value {
    let socket = socket.to_path_buf();
    let cli = repo().join("scripts/openarchi-cli.py");
    let handle = std::thread::spawn(move || {
        let mut child = Command::new("python3")
            .arg(cli)
            .arg("--socket")
            .arg(&socket)
            .args(["--timeout", "120", "call", "render_view_snapshot"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&params).unwrap().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    });
    let start = Instant::now();
    while !handle.is_finished() {
        endpoint.poll_with_host(host, None);
        if start.elapsed() > Duration::from_secs(180) {
            panic!("snapshot CLI call timed out");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let (success, stdout, stderr) = handle.join().unwrap();
    let value: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("invalid CLI JSON: {error}\n{stdout}\n{stderr}"));
    assert!(
        success && value.get("error").is_none(),
        "CLI snapshot failed: {value}\n{stderr}"
    );
    value
}

/// Run only for the local controlled Savoye acceptance with:
/// `OPENARCHI_SAVOYE_SOURCE=/.../villa-savoye.json cargo test --test render_view_snapshot savoye -- --nocapture`
/// Ordinary CI skips the private review source; the public demo scenario above
/// covers the same four snapshot paths without depending on private assets.
#[test]
fn savoye_controlled_copy_renders_four_review_pngs() {
    let Some(source) = std::env::var_os("OPENARCHI_SAVOYE_SOURCE").map(PathBuf::from) else {
        eprintln!("OPENARCHI_SAVOYE_SOURCE not set; skipping local Savoye review render");
        return;
    };
    let acceptance = repo().join("target/ax-s2-acceptance");
    std::fs::create_dir_all(&acceptance).unwrap();
    let original_bytes = std::fs::read(&source).unwrap();
    let original_sha = format!("{:x}", sha2::Sha256::digest(&original_bytes));
    let copy = acceptance.join("savoye-controlled.openarchi.json");
    std::fs::write(&copy, &original_bytes).unwrap();
    let project = storage::load(&copy).unwrap();
    let socket_root = std::env::temp_dir().join(format!(
        "oa-savo-{}",
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&socket_root).unwrap();
    let socket = socket_root.join("ipc/app.sock");
    let _env = read_only_environment(&acceptance);
    let mut host = ApplicationHost::new(project);
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let before = host.document.editor.project.clone();
    let revision = host.document.editor.revision;
    let undo = host.document.editor.undo.len();
    let target = serde_json::to_value(host.operation_target()).unwrap();
    let views = [
        (
            "savoye-plan-l0.png",
            json!({"kind":"plan","story":0,"crop_m":null,"scale":null}),
        ),
        (
            "savoye-plan-l1.png",
            json!({"kind":"plan","story":1,"crop_m":null,"scale":null}),
        ),
        (
            "savoye-elevation-south.png",
            json!({"kind":"elevation","side":"south","scale":null}),
        ),
        (
            "savoye-axon-3d.png",
            json!({"kind":"axon_3d","origin_m":null,"view_direction":null,"crop_m":null,"scale":null}),
        ),
    ];
    let mut receipt = Vec::new();
    for (name, view) in views {
        let path = acceptance.join(name);
        let value = cli_snapshot(
            &mut endpoint,
            &mut host,
            &socket,
            json!({
                "target": target,
                "expected_revision": revision,
                "view": view,
                "output_path": path.to_string_lossy(),
                "max_width": 1400
            }),
        );
        let result = value
            .get("result")
            .unwrap_or_else(|| panic!("{name}: {value}"));
        assert_eq!(result["status"], "rendered", "{name}: {result}");
        assert_eq!(result["view_kind"], view["kind"], "{name}: {result}");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name} is not a PNG");
        assert_eq!(bytes.len() as u64, result["bytes"].as_u64().unwrap());
        receipt.push(json!({"file": name, "result": result}));
    }
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(host.document.editor.undo.len(), undo);
    assert!(!host.document.editor.dirty());
    let after_bytes = std::fs::read(&source).unwrap();
    assert_eq!(
        format!("{:x}", sha2::Sha256::digest(&after_bytes)),
        original_sha,
        "the Savoye source must remain byte-for-byte untouched"
    );
    std::fs::write(
        acceptance.join("savoye-snapshot-results.json"),
        serde_json::to_vec_pretty(&json!({
            "source_sha256": original_sha,
            "controlled_copy": copy.to_string_lossy(),
            "revision_before": revision,
            "revision_after": host.document.editor.revision,
            "dirty_after": host.document.editor.dirty(),
            "undo_before": undo,
            "undo_after": host.document.editor.undo.len(),
            "snapshots": receipt,
        }))
        .unwrap(),
    )
    .unwrap();
    drop(endpoint);
    drop(host);
    let _ = std::fs::remove_dir_all(socket_root);
}
