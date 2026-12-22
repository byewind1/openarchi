//! Compact native schema discovery budget: `get_native_schema` must stay within
//! the 40,000-byte aggregate catalog budget after the v64 ramp/wall additions.
#![cfg(unix)]

mod common;
use openarchi_core::{
    application_host::ApplicationHost, automation_ipc::Endpoint, model::Project, storage,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn call_socket(socket: &Path, value: Value) -> Value {
    let mut stream = UnixStream::connect(socket).expect("connect socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    writeln!(stream, "{value}").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).expect("valid host response")
}

#[test]
fn get_native_schema_compact_stays_within_budget() {
    let root = std::env::temp_dir().join(format!(
        "oa-native-schema-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("runtime/app.sock");
    let mut host = ApplicationHost::new(Project::default());
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();

    let socket2 = socket.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(call_socket(
            &socket2,
            json!({"method": "get_native_schema"}),
        ));
    });
    let start = Instant::now();
    let response = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Ok(value) = rx.try_recv() {
            break value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "schema call timed out"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    worker.join().unwrap();

    let result = &response["result"];
    let compact_bytes = serde_json::to_vec(result).unwrap().len();
    let out_dir = common::repo_root().join("target/p5-c-acceptance");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::write(
        out_dir.join("native-schema-compact.json"),
        serde_json::to_vec_pretty(result).unwrap(),
    )
    .unwrap();
    std::fs::write(
        out_dir.join("native-schema-bytes.txt"),
        format!("{compact_bytes}\n"),
    )
    .unwrap();
    println!("get_native_schema compact bytes = {compact_bytes}");

    assert!(
        compact_bytes <= 38_000,
        "compact native schema exceeds 38,000 bytes: {compact_bytes}"
    );
    assert_eq!(result["schema_mode"], "catalog");
    let commands = result["commands"].as_array().expect("commands catalog");
    for expected in [
        "wall",
        "stair",
        "ramp",
        "set_element_governance",
        "manage_branches",
        "get_design_brief",
    ] {
        assert!(
            commands.iter().any(|c| c == expected),
            "compact catalog missing {expected}"
        );
    }
}
