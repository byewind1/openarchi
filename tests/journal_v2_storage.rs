//! D2-S1 acceptance: Journal v2 content-addressed storage vs legacy v1, lossless
//! migration and corruption rejection. Uses the public 南庭之家 example model.
use atelier_bim::{
    automation_journal::{Journal, OperationIdentity, Phase, RecoveryMatch},
    command::ModelCommand,
    editor::Editor,
    model::{Point, Project, Shape},
    storage,
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn temp_dir(tag: &str) -> PathBuf {
    for _ in 0..16 {
        let p = std::env::temp_dir().join(format!(
            "oa-journal-v2-{tag}-{}-{}",
            std::process::id(),
            atelier_bim::storage::new_document_identity()
        ));
        match fs::create_dir(&p) {
            Ok(()) => return p,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("cannot create journal fixture: {e}"),
        }
    }
    panic!("cannot allocate a unique journal fixture directory")
}

fn identity(index: usize) -> OperationIdentity {
    OperationIdentity {
        caller_id: "d2-s1".into(),
        project_id: "nanting-villa".into(),
        document_session: "d2-s1-session".into(),
        request_id: format!("op-{index}"),
    }
}

fn report_dir() -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.push("target/d2-s1-acceptance");
    fs::create_dir_all(&path).unwrap();
    path
}

fn v1_wire(journal: &Journal, path: &Path) -> serde_json::Value {
    let on_disk: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let keys: Vec<String> = on_disk["records"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let records = journal.records().unwrap();
    assert_eq!(keys.len(), records.len());
    let mut wire = serde_json::Map::new();
    for (stored_key, record) in keys.iter().zip(records) {
        wire.insert(stored_key.clone(), serde_json::to_value(record).unwrap());
    }
    serde_json::json!({"version": 1, "records": wire})
}

fn expect_error(path: &Path, code: &str) {
    let before = fs::read(path).unwrap();
    match Journal::open(path.to_path_buf()) {
        Ok(_) => panic!("expected {code}, journal opened"),
        Err(error) => assert_eq!(error, code),
    }
    assert_eq!(
        fs::read(path).unwrap(),
        before,
        "rejected open must not rewrite the journal"
    );
}

fn write_wire(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

fn small_models() -> (Project, Project) {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let wall = editor
        .wall_creation_candidates(vec![(Point::new(0., 0.), Point::new(6., 0.))])
        .unwrap()
        .remove(0);
    editor
        .apply(ModelCommand::AddElement { element: wall })
        .unwrap();
    (before, editor.project)
}

fn small_journal(tag: &str) -> (PathBuf, PathBuf, serde_json::Value) {
    let dir = temp_dir(tag);
    let path = dir.join("operations.json");
    let (before, after) = small_models();
    let mut journal = Journal::open(path.clone()).unwrap();
    journal
        .begin(identity(0), "payload-0".into(), &before, &after)
        .unwrap();
    journal
        .transition(
            &identity(0),
            Phase::Committed,
            Some(serde_json::json!({"ok": true})),
        )
        .unwrap();
    let wire: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(wire["version"], serde_json::json!(2));
    drop(journal);
    (dir, path, wire)
}

#[test]
fn nanting_100_local_edits_v2_is_compact_and_roundtrips() {
    let dir = temp_dir("nanting-100");
    let path = dir.join("operations.json");
    let base = storage::startup_example();
    assert_eq!(base.elements.len(), 130);
    let hosts: BTreeSet<u64> = base
        .elements
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Opening { host_wall, .. } => Some(*host_wall),
            _ => None,
        })
        .collect();
    let wall = base
        .elements
        .iter()
        .find(|e| matches!(e.shape, Shape::Wall { .. }) && !hosts.contains(&e.id))
        .expect("public model contains an unhosted wall");
    let wall_id = wall.id;
    let base_height = match &wall.shape {
        Shape::Wall { height, .. } => *height,
        _ => unreachable!(),
    };

    let mut editor = Editor::new(base);
    let mut journal = Journal::open(path.clone()).unwrap();
    let mut originals: Vec<(Project, Project)> = Vec::with_capacity(100);
    let mut writes: Vec<Duration> = Vec::with_capacity(100);
    for index in 0..100 {
        let before = editor.project.clone();
        let mut element = editor
            .project
            .elements
            .iter()
            .find(|e| e.id == wall_id)
            .unwrap()
            .clone();
        if let Shape::Wall { height, .. } = &mut element.shape {
            *height = base_height + (index as f64 + 1.0) * 0.01;
        } else {
            unreachable!();
        }
        editor
            .apply(ModelCommand::UpdateElement { element })
            .unwrap();
        let after = editor.project.clone();
        let start = Instant::now();
        journal
            .begin(identity(index), format!("payload-{index}"), &before, &after)
            .unwrap();
        writes.push(start.elapsed());
        originals.push((before, after));
    }

    let v2_bytes = fs::metadata(&path).unwrap().len();
    let stats = journal.stats();
    assert_eq!(stats.version, 2);
    assert_eq!(stats.records, 100);
    assert_eq!(stats.file_bytes, v2_bytes);
    assert!(stats.element_blobs >= 130);
    assert!(stats.state_roots >= 100);

    let baseline = v1_wire(&journal, &path);
    let v1_bytes = serde_json::to_vec(&baseline).unwrap().len() as u64;
    assert!(
        v2_bytes * 10 <= v1_bytes,
        "v2 {v2_bytes} bytes must shrink at least 10x from v1 {v1_bytes}"
    );
    assert!(v2_bytes < 10 * 1024 * 1024);
    assert!(v2_bytes < 64 * 1024 * 1024);

    drop(journal);
    let open_start = Instant::now();
    let reopened = Journal::open(path.clone()).unwrap();
    let open_elapsed = open_start.elapsed();
    assert_eq!(reopened.stats().version, 2);
    assert_eq!(reopened.stats().records, 100);
    for (index, (before, after)) in originals.iter().enumerate() {
        let record = reopened.get(&identity(index)).unwrap().unwrap();
        assert_eq!(record.before_image.as_ref(), Some(before));
        assert_eq!(&record.after_image, after);
        assert_eq!(
            reopened
                .reconcile(&identity(index), "nanting-villa", before)
                .unwrap(),
            RecoveryMatch::BeforeImage
        );
        assert_eq!(
            reopened
                .reconcile(&identity(index), "nanting-villa", after)
                .unwrap(),
            RecoveryMatch::AfterImage
        );
    }
    drop(reopened);

    let mut migrated = Journal::open(path.clone()).unwrap();
    migrated
        .transition(
            &identity(99),
            Phase::Committed,
            Some(serde_json::json!({"ok": true})),
        )
        .unwrap();
    migrated.begin_undo(&identity(99), None).unwrap();
    let (before, _) = &originals[99];
    assert_eq!(
        migrated
            .reconcile(&identity(99), "nanting-villa", before)
            .unwrap(),
        RecoveryMatch::BeforeImage
    );
    drop(migrated);

    let average_write: Duration = writes.iter().copied().sum::<Duration>() / writes.len() as u32;
    let max_write = writes.iter().copied().max().unwrap();
    let report = serde_json::json!({
        "model": "assets/examples/nanting-villa.openarchi.json",
        "elements": 130,
        "operations": 100,
        "v1_bytes": v1_bytes,
        "v2_bytes": v2_bytes,
        "compression_ratio": v1_bytes as f64 / v2_bytes as f64,
        "open_ms": open_elapsed.as_secs_f64() * 1000.0,
        "average_write_ms": average_write.as_secs_f64() * 1000.0,
        "max_write_ms": max_write.as_secs_f64() * 1000.0,
        "stats": {
            "version": stats.version,
            "records": stats.records,
            "file_bytes": stats.file_bytes,
            "element_blobs": stats.element_blobs,
            "section_blobs": stats.section_blobs,
            "state_roots": stats.state_roots,
        }
    });
    fs::write(
        report_dir().join("journal-v2-stats.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();
    println!("{report}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_v1_journal_reads_without_rewrite_and_migrates_losslessly() {
    let dir = temp_dir("migrate");
    let path = dir.join("operations.json");
    let (before, after) = small_models();
    let mut journal = Journal::open(path.clone()).unwrap();
    journal
        .begin(identity(0), "payload-0".into(), &before, &after)
        .unwrap();
    journal
        .transition(
            &identity(0),
            Phase::Committed,
            Some(serde_json::json!({"operation": "first"})),
        )
        .unwrap();
    let legacy = v1_wire(&journal, &path);
    drop(journal);
    write_wire(&path, &legacy);
    let legacy_bytes = fs::read(&path).unwrap();

    let journal = Journal::open(path.clone()).unwrap();
    assert_eq!(journal.stats().version, 1);
    assert_eq!(journal.stats().records, 1);
    assert_eq!(journal.stats().file_bytes, legacy_bytes.len() as u64);
    assert_eq!(fs::read(&path).unwrap(), legacy_bytes);
    let record = journal.get(&identity(0)).unwrap().unwrap();
    assert_eq!(record.before_image.as_ref(), Some(&before));
    assert_eq!(record.after_image, after);
    assert_eq!(record.phase, Phase::Committed);
    assert_eq!(
        journal
            .reconcile(&identity(0), "nanting-villa", &before)
            .unwrap(),
        RecoveryMatch::BeforeImage
    );
    assert_eq!(fs::read(&path).unwrap(), legacy_bytes);
    drop(journal);

    let mut journal = Journal::open(path.clone()).unwrap();
    let before_two = after.clone();
    let mut editor = Editor::new(before_two.clone());
    let wall = editor
        .wall_creation_candidates(vec![(Point::new(0., 8.), Point::new(6., 8.))])
        .unwrap()
        .remove(0);
    editor
        .apply(ModelCommand::AddElement { element: wall })
        .unwrap();
    let after_two = editor.project.clone();
    journal
        .begin(identity(1), "payload-1".into(), &before_two, &after_two)
        .unwrap();
    let upgraded: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(upgraded["version"], serde_json::json!(2));
    assert_eq!(journal.stats().version, 2);
    assert_eq!(journal.stats().records, 2);
    drop(journal);

    let reopened = Journal::open(path.clone()).unwrap();
    assert_eq!(reopened.stats().version, 2);
    assert_eq!(reopened.stats().records, 2);
    let first = reopened.get(&identity(0)).unwrap().unwrap();
    assert_eq!(first.before_image.as_ref(), Some(&before));
    assert_eq!(first.after_image, after);
    assert_eq!(first.phase, Phase::Committed);
    assert_eq!(
        first.receipt,
        Some(serde_json::json!({"operation": "first"}))
    );
    let second = reopened.get(&identity(1)).unwrap().unwrap();
    assert_eq!(second.before_image.as_ref(), Some(&before_two));
    assert_eq!(second.after_image, after_two);
    assert_eq!(
        reopened
            .reconcile(&identity(0), "nanting-villa", &before)
            .unwrap(),
        RecoveryMatch::BeforeImage
    );
    assert_eq!(
        reopened
            .reconcile(&identity(1), "nanting-villa", &after_two)
            .unwrap(),
        RecoveryMatch::AfterImage
    );
    drop(reopened);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn v2_rejects_missing_blobs_tampering_and_bad_versions() {
    let (dir, path, wire) = small_journal("rejects");
    assert_eq!(wire["version"], serde_json::json!(2));

    let mut missing_element = wire.clone();
    let element_key = missing_element["element_blobs"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    missing_element["element_blobs"]
        .as_object_mut()
        .unwrap()
        .remove(&element_key);
    write_wire(&path, &missing_element);
    expect_error(&path, "JOURNAL_CORRUPT");

    let mut tampered_section = wire.clone();
    let section_key = tampered_section["section_blobs"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    tampered_section["section_blobs"][section_key.as_str()] = serde_json::json!({"tampered": true});
    write_wire(&path, &tampered_section);
    expect_error(&path, "JOURNAL_CORRUPT");

    let mut tampered_root = wire.clone();
    let root_key = tampered_root["state_roots"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap()
        .clone();
    let root_value = tampered_root["state_roots"]
        .as_object_mut()
        .unwrap()
        .remove(&root_key)
        .unwrap();
    tampered_root["state_roots"]
        .as_object_mut()
        .unwrap()
        .insert("0".repeat(64), root_value);
    write_wire(&path, &tampered_root);
    expect_error(&path, "JOURNAL_CORRUPT");

    let mut tampered_record = wire.clone();
    let record = tampered_record["records"]
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    record["after_hash"] = serde_json::json!("0".repeat(64));
    write_wire(&path, &tampered_record);
    expect_error(&path, "JOURNAL_CORRUPT");

    let mut bad_version = wire.clone();
    bad_version["version"] = serde_json::json!(99);
    write_wire(&path, &bad_version);
    expect_error(&path, "JOURNAL_VERSION");

    let mut missing_version = wire.clone();
    missing_version.as_object_mut().unwrap().remove("version");
    write_wire(&path, &missing_version);
    expect_error(&path, "JOURNAL_CORRUPT");

    fs::remove_dir_all(dir).unwrap();
}

#[cfg(unix)]
#[test]
fn v2_rejects_symlinked_journal_path() {
    let dir = temp_dir("symlink");
    let real = dir.join("real.json");
    let link = dir.join("operations.json");
    let (before, after) = small_models();
    let mut journal = Journal::open(real.clone()).unwrap();
    journal
        .begin(identity(0), "payload-0".into(), &before, &after)
        .unwrap();
    drop(journal);
    std::os::unix::fs::symlink(&real, &link).unwrap();
    match Journal::open(link) {
        Ok(_) => panic!("symlinked journal must be rejected"),
        Err(error) => assert_eq!(error, "JOURNAL_SYMLINK"),
    }
    fs::remove_dir_all(dir).unwrap();
}
