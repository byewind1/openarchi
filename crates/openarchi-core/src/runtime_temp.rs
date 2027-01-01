//! Unified runtime temporary directory registry, exit cleanup and conservative
//! stale sweep. Only session-scoped scratch directories may use this module;
//! persistent user data and build caches are out of scope.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread::ThreadId;
use std::time::{Duration, SystemTime};

pub const RUNTIME_TEMP_PREFIX: &str = "oa-rt-";
pub const LEGACY_RUNTIME_PREFIXES: [&str; 11] = [
    "oa-task-",
    "oa-pv-",
    "oa-jr-",
    "oa-env-unsaved-",
    "oa-param-ipc-",
    "oa-param-api-state-",
    "oa-cli-",
    "oa-cutaway-cli-",
    "oa-script-",
    "oa-m3-audit-",
    "oa-publication-",
];
pub const NEW_PREFIX_MAX_AGE_DAYS: u64 = 2;
pub const LEGACY_PREFIX_MAX_AGE_DAYS: u64 = 14;

static REGISTRY: OnceLock<Mutex<BTreeMap<PathBuf, ThreadId>>> = OnceLock::new();

fn registry() -> &'static Mutex<BTreeMap<PathBuf, ThreadId>> {
    REGISTRY.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn runtime_base() -> PathBuf {
    #[cfg(unix)]
    {
        PathBuf::from("/tmp")
    }
    #[cfg(not(unix))]
    {
        std::env::temp_dir()
    }
}

pub fn sanitize_kind(kind: &str) -> String {
    let cleaned: String = kind
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('-');
    if cleaned.is_empty() {
        "tmp".into()
    } else {
        cleaned.chars().take(32).collect()
    }
}

fn create_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(path)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path)
    }
}

/// Generate and register one unique runtime directory under `/tmp/oa-rt-<kind>-<id>`.
/// The call creates the private directory and is idempotent per returned path;
/// repeated calls allocate distinct directories.
pub fn runtime_dir(kind: &str) -> PathBuf {
    let kind = sanitize_kind(kind);
    let id = crate::storage::new_document_identity();
    let path = runtime_base().join(format!("{RUNTIME_TEMP_PREFIX}{kind}-{}", &id[..16]));
    if create_private_dir(&path).is_err() {
        let _ = fs::create_dir_all(&path);
    }
    if let Ok(mut guard) = registry().lock() {
        guard.insert(path.clone(), std::thread::current().id());
    }
    path
}

/// Remove every runtime directory registered by this process. Missing paths
/// are skipped and errors are tolerated; the registry is drained so a second
/// call is a no-op.
pub fn cleanup_session() {
    let current = std::thread::current().id();
    let paths: Vec<PathBuf> = registry()
        .lock()
        .map(|mut guard| {
            if cfg!(test) {
                let owned: Vec<PathBuf> = guard
                    .iter()
                    .filter(|(_, thread)| **thread == current)
                    .map(|(path, _)| path.clone())
                    .collect();
                for path in &owned {
                    guard.remove(path);
                }
                owned
            } else {
                std::mem::take(&mut *guard)
                    .into_iter()
                    .map(|(path, _)| path)
                    .collect()
            }
        })
        .unwrap_or_default();
    for path in paths {
        if path.exists() {
            let _ = fs::remove_dir_all(&path);
        }
    }
}

#[cfg(test)]
pub fn registered_count() -> usize {
    let current = std::thread::current().id();
    registry()
        .lock()
        .map(|guard| {
            guard
                .iter()
                .filter(|(_, thread)| **thread == current)
                .count()
        })
        .unwrap_or(0)
}

/// Conservative stale sweep: remove directories directly under the runtime
/// base whose name starts with one of `prefixes` and whose mtime is older than
/// `max_age_days`. Active session directories are excluded through the current
/// registry; symlinks and non-directories are never touched.
pub fn sweep_stale(max_age_days: u64, prefixes: &[&str]) -> usize {
    sweep_stale_older_than(
        Duration::from_secs(max_age_days.saturating_mul(24 * 60 * 60)),
        prefixes,
    )
}

pub fn sweep_stale_older_than(max_age: Duration, prefixes: &[&str]) -> usize {
    if prefixes.is_empty() {
        return 0;
    }
    let base = runtime_base();
    let Ok(entries) = fs::read_dir(&base) else {
        return 0;
    };
    let active: BTreeSet<PathBuf> = registry()
        .lock()
        .map(|guard| guard.keys().cloned().collect())
        .unwrap_or_default();
    let now = SystemTime::now();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if active.contains(&path) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let Ok(age) = now.duration_since(modified) else {
            continue;
        };
        if age <= max_age {
            continue;
        }
        if fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Startup sweep with conservative double thresholds and one structured log
/// line. Failures are tolerated per directory.
pub fn sweep_runtime_temp_on_startup(origin: &str) -> (usize, usize) {
    let new_removed = sweep_stale(NEW_PREFIX_MAX_AGE_DAYS, &[RUNTIME_TEMP_PREFIX]);
    let legacy_removed = sweep_stale(LEGACY_PREFIX_MAX_AGE_DAYS, &LEGACY_RUNTIME_PREFIXES);
    eprintln!(
        "openarchi_temp_sweep: origin={origin} new_removed={new_removed} legacy_removed={legacy_removed} total_removed={}",
        new_removed + legacy_removed
    );
    (new_removed, legacy_removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn runtime_dirs_register_uniquely_and_cleanup_is_idempotent() {
        let _guard = TEST_LOCK.lock().unwrap();
        cleanup_session();
        let first = runtime_dir("unit test");
        let second = runtime_dir("unit test");
        assert_ne!(first, second);
        assert!(first.is_dir());
        assert!(second.is_dir());
        assert!(
            first
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("oa-rt-unit-test-")
        );
        std::fs::write(first.join("payload.txt"), b"ok").unwrap();
        assert!(registered_count() >= 2);
        cleanup_session();
        assert!(!first.exists());
        assert!(!second.exists());
        assert_eq!(registered_count(), 0);
        cleanup_session();
        assert_eq!(registered_count(), 0);
    }

    #[test]
    fn sweep_removes_only_old_matching_prefix_directories() {
        let _guard = TEST_LOCK.lock().unwrap();
        cleanup_session();
        let base = runtime_base();
        let tag = &crate::storage::new_document_identity()[..12];
        let prefix = format!("oa-rt-sweeptest-{tag}-");
        let old = base.join(format!("{prefix}old"));
        let fresh = base.join(format!("{prefix}fresh"));
        let other = base.join(format!("oa-rt-other-{tag}-old"));
        for dir in [&old, &fresh, &other] {
            fs::create_dir(dir).unwrap();
        }
        let month_ago = SystemTime::now() - Duration::from_secs(30 * 24 * 60 * 60);
        for dir in [&old, &other] {
            fs::File::open(dir)
                .unwrap()
                .set_modified(month_ago)
                .unwrap();
        }
        let removed = sweep_stale(2, &[&prefix]);
        assert_eq!(removed, 1);
        assert!(!old.exists());
        assert!(fresh.exists(), "fresh directory must be kept");
        assert!(other.exists(), "other prefixes must not be touched");
        let _ = fs::remove_dir_all(&fresh);
        let _ = fs::remove_dir_all(&other);
        cleanup_session();
    }
}
