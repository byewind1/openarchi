//! P0 save integrity: never share or truncate another writer's temporary file.
use openarchi_core::{model::Project, storage};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TestDirectory(PathBuf);
impl TestDirectory {
    fn new() -> Self {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "openarchi-storage-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn save_preserves_existing_temporary_file_and_rejects_invalid_project() {
    let dir = TestDirectory::new();
    let path = dir.0.join("project.json");
    let old_tmp = path.with_extension("json.tmp");
    std::fs::write(&old_tmp, b"another writer's candidate").unwrap();
    let project = Project::default();
    storage::save(&project, &path).unwrap();
    assert_eq!(storage::load(&path).unwrap(), project);
    assert_eq!(
        std::fs::read(&old_tmp).unwrap(),
        b"another writer's candidate"
    );
    let original = std::fs::read(&path).unwrap();
    let mut invalid = project;
    invalid.stories.clear();
    assert!(storage::save(&invalid, &path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn failed_rename_cleans_only_owned_temporary_file() {
    let dir = TestDirectory::new();
    let target = dir.0.join("existing-directory.json");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("keep"), b"original").unwrap();
    assert!(storage::save(&Project::default(), &target).is_err());
    assert_eq!(std::fs::read(target.join("keep")).unwrap(), b"original");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn concurrent_saves_publish_complete_candidates() {
    let dir = TestDirectory::new();
    let path = dir.0.join("project.json");
    let projects: Vec<_> = (0..16)
        .map(|index| {
            let mut project = Project::default();
            project.stories[0].name = format!("writer-{index}");
            project
        })
        .collect();
    let barrier = std::sync::Barrier::new(projects.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = projects
            .iter()
            .map(|project| {
                let path = &path;
                let barrier = &barrier;
                scope.spawn(move || {
                    barrier.wait();
                    storage::save(project, path)
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap().unwrap();
        }
    });
    assert!(projects.contains(&storage::load(&path).unwrap()));
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn save_does_not_follow_old_temporary_symlink() {
    let dir = TestDirectory::new();
    let victim = dir.0.join("keep.json");
    std::fs::write(&victim, b"keep original bytes").unwrap();
    let path = dir.0.join("project.json");
    let old_tmp = path.with_extension("json.tmp");
    std::os::unix::fs::symlink(&victim, &old_tmp).unwrap();
    storage::save(&Project::default(), &path).unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep original bytes");
    assert!(old_tmp.is_symlink());
    assert_eq!(storage::load(&path).unwrap(), Project::default());
}

#[test]
fn conditional_save_rejects_changed_created_and_deleted_files() {
    let dir = TestDirectory::new();
    let path = dir.0.join("conditional.json");
    let absent = storage::FileVersion::read(&path).unwrap();
    let project = Project::default();
    let saved = storage::save_if_unchanged(&project, &path, &absent).unwrap();
    assert!(storage::save_if_unchanged(&project, &path, &absent).is_err());
    let bytes = std::fs::read(&path).unwrap();
    let mut changed = bytes.clone();
    let i = changed.iter().position(|byte| *byte == b'\n').unwrap();
    changed[i] = b' ';
    std::fs::write(&path, &changed).unwrap();
    assert!(storage::save_if_unchanged(&project, &path, &saved).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), changed);
    std::fs::remove_file(&path).unwrap();
    assert!(storage::save_if_unchanged(&project, &path, &saved).is_err());
    assert!(!path.exists());
}

#[test]
fn conditional_save_failure_preserves_baseline_and_can_retry() {
    let dir = TestDirectory::new();
    let path = dir.0.join("retry.json");
    let project = Project::default();
    storage::save(&project, &path).unwrap();
    let version = storage::FileVersion::read(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let mut invalid = project.clone();
    invalid.stories.clear();
    assert!(storage::save_if_unchanged(&invalid, &path, &version).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(storage::FileVersion::read(&path).unwrap(), version);
    assert_eq!(
        storage::save_if_unchanged(&project, &path, &version).unwrap(),
        version
    );
}

#[test]
fn conditional_save_process_worker() {
    let Some(directory) = std::env::var_os("OPENARCHI_SAVE_TEST_DIRECTORY") else {
        return;
    };
    let directory = PathBuf::from(directory);
    let identity = std::env::var("OPENARCHI_SAVE_TEST_ID").unwrap();
    let path = directory.join("shared.json");
    let baseline = storage::FileVersion::read(&path).unwrap();
    std::fs::write(directory.join(format!("ready-{identity}")), b"ready").unwrap();
    let start = std::time::Instant::now();
    while !directory.join("go").exists() {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let project = Project {
        name: identity.clone(),
        ..Project::default()
    };
    let result = storage::save_if_unchanged(&project, &path, &baseline);
    std::fs::write(
        directory.join(format!("result-{identity}")),
        if result.is_ok() { "saved" } else { "conflict" },
    )
    .unwrap();
}

#[test]
fn conditional_save_serializes_two_processes_from_same_baseline() {
    let dir = TestDirectory::new();
    let path = dir.0.join("shared.json");
    storage::save(&Project::default(), &path).unwrap();
    let mut children = ["one", "two"].map(|id| {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "conditional_save_process_worker"])
            .env("OPENARCHI_SAVE_TEST_DIRECTORY", &dir.0)
            .env("OPENARCHI_SAVE_TEST_ID", id)
            .spawn()
            .unwrap()
    });
    let start = std::time::Instant::now();
    while !(dir.0.join("ready-one").exists() && dir.0.join("ready-two").exists()) {
        assert!(start.elapsed().as_secs() < 10);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::write(dir.0.join("go"), b"go").unwrap();
    for child in &mut children {
        assert!(child.wait().unwrap().success());
    }
    let outcomes = ["one", "two"]
        .map(|id| std::fs::read_to_string(dir.0.join(format!("result-{id}"))).unwrap());
    assert_eq!(outcomes.iter().filter(|s| s.as_str() == "saved").count(), 1);
    assert_eq!(
        outcomes.iter().filter(|s| s.as_str() == "conflict").count(),
        1
    );
    let winner = if outcomes[0] == "saved" { "one" } else { "two" };
    assert_eq!(storage::load(&path).unwrap().name, winner);
}

fn write_padded_file(path: &std::path::Path, head: &[u8], total: u64) {
    use std::io::Write;
    let mut file = std::fs::File::create(path).unwrap();
    file.write_all(head).unwrap();
    let chunk = [b' '; 64 * 1024];
    let mut remaining = total.saturating_sub(head.len() as u64);
    while remaining > 0 {
        let take = remaining.min(chunk.len() as u64) as usize;
        file.write_all(&chunk[..take]).unwrap();
        remaining -= take as u64;
    }
}

#[test]
fn project_load_accepts_exact_limit_and_rejects_one_extra_byte() {
    let dir = TestDirectory::new();
    let path = dir.0.join("boundary.json");
    let project = Project::default();
    let head = serde_json::to_vec(&project).unwrap();
    write_padded_file(&path, &head, storage::MAX_PROJECT_BYTES);
    assert_eq!(storage::load(&path).unwrap(), project);
    write_padded_file(&path, &head, storage::MAX_PROJECT_BYTES + 1);
    assert_eq!(
        storage::load(&path).unwrap_err(),
        "Project exceeds 1 GB limit"
    );
}

#[cfg(unix)]
#[test]
fn project_load_bounds_stream_even_when_metadata_reports_zero_length() {
    use std::io::Write;
    let dir = TestDirectory::new();
    let path = dir.0.join("stream.json");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
    let project = Project::default();
    let head = serde_json::to_vec(&project).unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut stream = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            let mut write_all = |data: &[u8]| -> bool {
                match stream.write_all(data) {
                    Ok(()) => true,
                    Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => false,
                    Err(error) => panic!("fifo writer failed: {error}"),
                }
            };
            if !write_all(&head) {
                return;
            }
            let chunk = [b' '; 64 * 1024];
            let mut remaining = storage::MAX_PROJECT_BYTES + 1 - head.len() as u64;
            while remaining > 0 {
                let take = remaining.min(chunk.len() as u64) as usize;
                if !write_all(&chunk[..take]) {
                    break;
                }
                remaining -= take as u64;
            }
        });
        let result = storage::load(&path);
        writer.join().unwrap();
        assert_eq!(result.unwrap_err(), "Project exceeds 1 GB limit");
    });
}

#[test]
fn oversized_save_is_rejected_before_primary_replacement_with_reader_bound_unchanged() {
    use openarchi_core::model::ModelAdapter;
    let dir = TestDirectory::new();
    let path = dir.0.join("protected.json");
    let project = Project::default();
    storage::save_document(&project, &path, &storage::new_document_identity()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let oversized_path = dir.0.join("oversized-sparse.json");
    let sparse = std::fs::File::create(&oversized_path).unwrap();
    sparse.set_len(storage::MAX_PROJECT_BYTES + 1).unwrap();
    assert_eq!(
        storage::load(&oversized_path).unwrap_err(),
        "Project exceeds 1 GB limit"
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(storage::load(&path).unwrap(), project);
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn project_storage_trait_object_contract_and_conditional_save_conflicts() {
    use openarchi_core::storage::{ProjectStorage, StoragePartition};

    let dir = TestDirectory::new();
    let backend = storage::default_storage();
    let store: &dyn ProjectStorage = &backend;

    assert_eq!(store.format_name(), "OpenArchi JSON");
    assert!(store.supports_partition(StoragePartition::Manifest));
    assert!(store.supports_partition(StoragePartition::EntitiesEcs));
    assert!(store.supports_partition(StoragePartition::DesignIntent));
    assert!(!store.supports_partition(StoragePartition::BranchesAndDeltas));

    let path = dir.0.join("trait.openarchi.json");
    let identity = storage::new_document_identity();
    let mut project = Project::default();
    project.name = "Trait Contract".into();

    let absent = store.file_version(&path).unwrap();
    store.save_document(&project, &path, &identity).unwrap();
    let v1 = store.file_version(&path).unwrap();
    assert_ne!(v1, absent);

    let state = store.load_document_state(&path).unwrap();
    assert_eq!(state.project, project);
    assert_eq!(state.version, v1);
    assert_eq!(state.identity.as_deref(), Some(identity.as_str()));
    assert_eq!(state.recovery_base, None);

    // Conditional save with matching baseline succeeds and rotates version.
    let mut updated = project.clone();
    updated.name = "Trait Contract v2".into();
    let v2 = store
        .save_document_if_unchanged(&updated, &path, &v1, &identity)
        .unwrap();
    assert_ne!(v2, v1);

    // Stale baseline is rejected without clobbering disk bytes.
    let disk_after_v2 = std::fs::read(&path).unwrap();
    assert!(
        store
            .save_document_if_unchanged(&project, &path, &v1, &identity)
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), disk_after_v2);

    // Invalid project leaves disk bytes and version intact; retry succeeds.
    let mut invalid = updated.clone();
    invalid.stories.clear();
    assert!(
        store
            .save_document_if_unchanged(&invalid, &path, &v2, &identity)
            .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), disk_after_v2);
    assert_eq!(store.file_version(&path).unwrap(), v2);
    let v3 = store
        .save_document_if_unchanged(&updated, &path, &v2, &identity)
        .unwrap();
    assert_eq!(store.file_version(&path).unwrap(), v3);

    // External modification and deletion both reject conditional save.
    let mut tampered = std::fs::read(&path).unwrap();
    if let Some(pos) = tampered.iter().position(|b| *b == b'\n') {
        tampered[pos] = b' ';
    }
    std::fs::write(&path, &tampered).unwrap();
    assert!(
        store
            .save_document_if_unchanged(&updated, &path, &v3, &identity)
            .is_err()
    );
    std::fs::remove_file(&path).unwrap();
    assert!(
        store
            .save_document_if_unchanged(&updated, &path, &v3, &identity)
            .is_err()
    );
    assert!(!path.exists());

    // Recovery save preserves recovery_base metadata through load_document_state.
    let recovery_path = dir.0.join("recovery.openarchi.json");
    store
        .save_recovery_document(&updated, &recovery_path, &identity, v2.token().as_deref())
        .unwrap();
    let rec = store.load_document_state(&recovery_path).unwrap();
    assert_eq!(rec.project, updated);
    assert_eq!(rec.identity.as_deref(), Some(identity.as_str()));
    assert_eq!(rec.recovery_base, v2.token());
}
