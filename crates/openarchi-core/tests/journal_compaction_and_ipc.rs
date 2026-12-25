use openarchi_core::{
    application_host::ApplicationHost,
    automation_change::{ChangeService, Commit, Operation},
    automation_journal::{Journal, JournalPolicy, OperationIdentity, Phase},
    model::{Material, Point, Project, Shape},
};
use serde_json::json;
use std::{fs, path::PathBuf};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "oa-jcompact-{tag}-{}-{}",
        std::process::id(),
        openarchi_core::storage::new_document_identity()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn identity(index: usize) -> OperationIdentity {
    OperationIdentity {
        caller_id: "stress-agent".into(),
        project_id: "stress-proj".into(),
        document_session: "sess-1".into(),
        request_id: format!("req-{index:04}"),
    }
}

fn project_with_wall_and_payload(index: usize, pad_bytes: usize) -> Project {
    let mut project = Project::default();
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0.0, index as f64 * 0.25),
            end: Point::new(6.0, index as f64 * 0.25),
            thickness: 0.2,
            height: 3.0,
        },
    );
    let pad = "G".repeat(pad_bytes);
    if let Some(el) = project.elements.iter_mut().find(|e| e.id == id) {
        el.name = format!("GSM_Item_{index:03}_{pad}");
    }
    project
}

#[test]
fn eighty_consecutive_large_payload_commits_compact_without_size_or_capacity_errors() {
    let dir = temp_dir("stress80");
    let path = dir.join("stress.json");
    // Deliberately tight policy so compaction and archive rotation fire repeatedly
    // over 80 realistic commits carrying large element payloads (~16 KiB each).
    let policy = JournalPolicy {
        max_bytes: 512 * 1024,
        compact_threshold_bytes: 320 * 1024,
        max_full_records: 12,
        max_archived_records: 32,
    };
    let mut journal = Journal::open_with_policy(path.clone(), policy).unwrap();
    let mut prev = Project::default();

    for i in 0..80usize {
        let next = project_with_wall_and_payload(i, 12 * 1024);
        let id = identity(i);
        journal
            .begin(id.clone(), format!("payload-{i:04}"), &prev, &next)
            .unwrap_or_else(|e| panic!("commit {i} begin failed: {e}"));
        journal
            .transition(&id, Phase::Committed, Some(json!({"ok": true, "seq": i})))
            .unwrap_or_else(|e| panic!("commit {i} transition failed: {e}"));
        prev = next;
    }

    let stats = journal.stats();
    assert!(
        stats.records <= policy.max_full_records,
        "active full records should be bounded by compaction policy: {}",
        stats.records
    );
    assert!(
        stats.file_bytes <= policy.max_bytes as u64,
        "journal file bytes should stay within max_bytes: {}",
        stats.file_bytes
    );
    assert!(
        journal.archived_record_count() > 0,
        "older settled records should have been compacted into archived_records"
    );

    // Recent rollback chain remains intact and latest record matches final state.
    let latest_id = identity(79);
    let latest = journal.get(&latest_id).unwrap().unwrap();
    assert_eq!(latest.phase, Phase::Committed);
    assert_eq!(latest.after_image, prev);
    assert_eq!(
        journal.reconcile(&latest_id, "stress-proj", &prev).unwrap(),
        openarchi_core::automation_journal::RecoveryMatch::AfterImage
    );

    // Older compacted record is still traceable via archived_get (or flushed jsonl).
    let mid_id = identity(55);
    assert!(
        journal.get(&mid_id).unwrap().is_none(),
        "old settled record should be compacted out of full snapshots"
    );
    let archived = journal.archived_get(&mid_id).unwrap().unwrap();
    assert_eq!(archived.phase, Phase::Committed);
    assert_eq!(archived.receipt, Some(json!({"ok": true, "seq": 55})));

    // Reopening from disk succeeds cleanly.
    drop(journal);
    let mut reopened = Journal::open_with_policy(path.clone(), policy).unwrap();
    assert_eq!(reopened.get(&latest_id).unwrap().unwrap().after_image, prev);

    // Manual prune reclaims bytes and clears archived summaries.
    let prune = reopened.prune_expired(4).unwrap();
    assert!(prune.remaining_records <= 4);
    assert!(prune.bytes_after <= prune.bytes_before);
    assert_eq!(reopened.archived_record_count(), 0);

    drop(reopened);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn oversize_single_snapshot_returns_steering_error() {
    let dir = temp_dir("oversize");
    let path = dir.join("tiny.json");
    let policy = JournalPolicy {
        max_bytes: 8 * 1024,
        compact_threshold_bytes: 6 * 1024,
        max_full_records: 4,
        max_archived_records: 16,
    };
    let mut journal = Journal::open_with_policy(path, policy).unwrap();
    let before = Project::default();
    let after = project_with_wall_and_payload(0, 20 * 1024);
    let err = journal
        .begin(identity(0), "huge".into(), &before, &after)
        .unwrap_err();
    assert!(err.contains("JOURNAL_SIZE_LIMIT"), "{err}");
    assert!(err.contains("MiB"), "{err}");
    assert!(err.contains("OPENARCHI_JOURNAL_MAX_BYTES"), "{err}");
    drop(journal);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn archived_operation_is_still_queryable_via_change_service_get_operation() {
    let dir = temp_dir("service-archived");
    let journal_dir = dir.join("journal");
    fs::create_dir_all(&journal_dir).unwrap();
    let mut host = ApplicationHost::new(Project::default());
    let mut service = ChangeService::new("inst".into(), true).with_journal_directory(journal_dir);
    let target = service.current_target(&host.document.editor);

    for i in 0..45usize {
        let rev = host.document.editor.revision;
        let prep = service.prepare_native(
            &host.document.editor,
            openarchi_core::automation_change::PrepareNative {
                target: target.clone(),
                expected_revision: rev,
                expected_context_revision: None,
                change: serde_json::from_value(json!({
                    "version": 1,
                    "creates": [{
                        "name": format!("w{i}"),
                        "story": 0,
                        "layer": 0,
                        "material": "concrete",
                        "geometry": {
                            "type": "wall",
                            "start": {"x": 0.0, "y": i as f64},
                            "end": {"x": 3.0, "y": i as f64},
                            "thickness": 0.2,
                            "height": 3.0
                        }
                    }],
                    "edits": []
                }))
                .unwrap(),
            },
        );
        let preview_id = prep["result"]["preview_id"].as_str().unwrap().to_owned();
        let req = format!("commit-{i:03}");
        let committed = service.commit(
            &mut host.document.editor,
            Commit {
                target: target.clone(),
                preview_id,
                request_id: req,
            },
        );
        assert_eq!(committed["result"]["status"], "committed", "{committed}");
    }

    // Oldest commit (commit-000) was auto-compacted past default max_full_records=40
    // but must still be readable via get_operation with archived=true.
    let old_op = service.operation(
        &host.document.editor,
        Operation {
            target: target.clone(),
            request_id: "commit-000".into(),
            original_target: None,
        },
    );
    assert_eq!(old_op["result"]["status"], "committed", "{old_op}");
    assert_eq!(old_op["result"]["archived"], true, "{old_op}");

    // Latest commit (commit-044) can still be safely undone.
    let undo_ok = service.undo(
        &mut host.document.editor,
        Operation {
            target,
            request_id: "commit-044".into(),
            original_target: None,
        },
    );
    assert_eq!(undo_ok["result"]["status"], "undone", "{undo_ok}");
    assert_eq!(host.document.editor.project.elements.len(), 44);

    let _ = fs::remove_dir_all(dir);
}

#[test]
#[cfg(unix)]
fn stalled_commit_ipc_returns_structured_in_progress_steering_error() {
    use openarchi_core::automation_ipc::Endpoint;
    use std::{
        io::{BufRead, BufReader, Write},
        os::unix::net::UnixStream,
        time::Duration,
    };
    // Configure a short commit timeout for this test only.
    unsafe {
        std::env::set_var("OPENARCHI_IPC_COMMIT_TIMEOUT_MS", "120");
    }
    let dir = PathBuf::from(format!(
        "/tmp/oa-ipc-to-{}",
        &openarchi_core::storage::new_document_identity()[..10]
    ));
    fs::create_dir_all(&dir).unwrap();
    let socket = dir.join("ipc/app.sock");
    let mut host = ApplicationHost::new(Project::default());
    let mut endpoint =
        Endpoint::bind_for_host(socket.clone(), true, Some(dir.join("journal")), &mut host)
            .unwrap();
    let target = endpoint.changes().current_target(&host.document.editor);

    // Deliberately do NOT poll `endpoint`, simulating a busy host during commit.
    let mut stream = UnixStream::connect(&socket).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req = json!({
        "method": "commit_change",
        "params": {
            "target": target,
            "preview_id": "preview-slow-1",
            "request_id": "req-slow-gsm-99"
        }
    });
    stream.write_all(format!("{req}\n").as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut buf = String::new();
    BufReader::new(stream).read_line(&mut buf).unwrap();
    let resp: serde_json::Value = serde_json::from_str(&buf).unwrap();

    unsafe {
        std::env::remove_var("OPENARCHI_IPC_COMMIT_TIMEOUT_MS");
    }
    drop(endpoint);
    let _ = fs::remove_dir_all(dir);

    assert_eq!(resp["error"]["code"], "OPERATION_OUTCOME_UNKNOWN", "{resp}");
    assert_eq!(resp["error"]["status"], "in_progress", "{resp}");
    assert_eq!(resp["error"]["operation_id"], "req-slow-gsm-99", "{resp}");
    assert_eq!(resp["error"]["read_tool"], "get_operation", "{resp}");
    assert!(
        resp["error"]["fix_hint"]
            .as_str()
            .is_some_and(|s| s.contains("get_operation")),
        "{resp}"
    );
}
