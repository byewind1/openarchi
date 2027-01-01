#![cfg(unix)]
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    automation_transport::{HeadlessOptions, HeadlessTransport},
    geometry::Camera,
    model::Project,
    viewpoint_api::capture_legacy_viewport,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn socket_call(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    socket: &std::path::Path,
    request: Value,
) -> Value {
    let path = socket.to_path_buf();
    let (tx, rx) = mpsc::channel();
    let client = thread::spawn(move || {
        let mut stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        writeln!(stream, "{}", request).unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        tx.send(line).unwrap();
    });
    let start = Instant::now();
    let line = loop {
        endpoint.poll_with_host(host, None);
        if let Ok(line) = rx.try_recv() {
            break line;
        }
        assert!(start.elapsed() < Duration::from_secs(4));
        thread::sleep(Duration::from_millis(5));
    };
    client.join().unwrap();
    serde_json::from_str(&line).unwrap()
}

#[test]
fn desktop_live_viewport_camera_query_is_read_only_and_distinct_from_saved_cameras() {
    let root = openarchi_core::runtime_temp::runtime_dir("viewport-camera");
    let socket = root.join("runtime/app.sock");
    let mut host = ApplicationHost::new(Project::demo());
    let mut endpoint = Endpoint::bind_for_host(
        socket.clone(),
        false,
        Some(root.join("journals")),
        &mut host,
    )
    .unwrap();
    let mut camera = Camera::default();
    camera.yaw = -0.75;
    camera.pitch = 0.9;
    camera.span = 31.5;
    camera.target = glam::DVec3::new(4., 2., 1.2);
    let aspect = 1.6;
    let live = capture_legacy_viewport("model_3d", &camera, aspect);
    assert!(live.available, "{live:?}");
    assert!(!live.persisted && live.read_only);
    assert_eq!(live.view_kind, "model_3d");
    assert!((live.aspect - aspect).abs() < 1e-12);
    assert_eq!(live.spec.as_ref().unwrap().target_m, [4., 2., 1.2]);
    endpoint.set_viewport_camera(live);

    let before = serde_json::to_value(&host.document.editor.project).unwrap();
    let revision = host.document.editor.revision;
    let target = socket_call(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"get_target"}),
    )["result"]["target"]
        .clone();
    let response = socket_call(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"query_viewport_camera","params":{"target":target,"expected_revision":revision}}),
    );
    let result = &response["result"];
    assert_eq!(result["available"], true, "{response}");
    assert_eq!(result["view_kind"], "model_3d");
    assert_eq!(result["persisted"], false);
    assert_eq!(result["read_only"], true);
    assert_eq!(result["spec"]["target_m"], json!([4., 2., 1.2]));
    assert!(result["snapshot"]["projection"].is_array());
    let eye = result["spec"]["eye_m"].clone();
    assert_eq!(eye.as_array().unwrap().len(), 3);

    let context = socket_call(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"get_context","params":target}),
    );
    assert_eq!(context["result"]["viewport_camera"], *result);

    let saved = socket_call(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"query_cameras","params":{"target":target,"expected_revision":revision}}),
    );
    assert_eq!(saved["result"]["cameras"], json!([]));
    assert_eq!(saved["result"]["viewport_camera"], *result);

    // Target/revision guards match every other read query.
    let stale = socket_call(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"query_viewport_camera","params":{"target":target,"expected_revision":revision+1}}),
    );
    assert_eq!(stale["error"]["code"], "REVISION_CONFLICT");

    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(
        serde_json::to_value(&host.document.editor.project).unwrap(),
        before
    );
    assert!(
        host.document
            .editor
            .project
            .drawings
            .viewpoints
            .cameras
            .is_empty(),
        "live viewport query must never save a camera"
    );
}

#[test]
fn headless_host_reports_viewport_camera_unavailable() {
    let mut host = ApplicationHost::new(Project::demo());
    let root = openarchi_core::runtime_temp::runtime_dir("viewport-camera-headless");
    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: false,
            journal_directory: None,
            file_root: Some(root),
        },
    )
    .unwrap();
    let call = |transport: &mut HeadlessTransport<'_>, method: &str, params: Value| {
        transport
            .handle_line(&serde_json::to_vec(&json!({"method": method, "params": params})).unwrap())
    };
    let target =
        transport.handle_line(b"{\"method\":\"get_target\"}\n")["result"]["target"].clone();
    let revision = call(&mut transport, "get_context", target.clone())["result"]["revision"]
        .as_u64()
        .unwrap();
    let response = call(
        &mut transport,
        "query_viewport_camera",
        json!({"target": target, "expected_revision": revision}),
    );
    assert_eq!(response["error"]["code"], "VIEWPORT_CAMERA_UNAVAILABLE");
}
