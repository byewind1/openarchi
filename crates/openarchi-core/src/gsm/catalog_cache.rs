//! Private, derived admission cache. Only explicit library inspection touches
//! disk; pointer/viewport operations never call this module. No Project lives here.
use super::{
    catalog::{Catalogue, Inspect},
    source,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
const VERSION: u32 = 1;
pub const MEMORY_CATALOG_LIMIT: usize = 8;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
static MEMORY: Mutex<VecDeque<(PathBuf, String, Arc<Catalogue>)>> = Mutex::new(VecDeque::new());
#[derive(Serialize, Deserialize)]
struct Envelope {
    version: u32,
    key: String,
    payload_sha256: String,
    catalogue: Catalogue,
}

fn installation(request: &Inspect) -> Result<(PathBuf, String), String> {
    // Location is provenance, not a file to revalidate on every application start.
    // Parser/evaluator changes require an explicit fresh import, never conversion
    // during navigation. Keep durable assets outside the disposable cache.
    let root = crate::platform::config_dir()
        .ok_or("GSM_LIBRARY_UNAVAILABLE")?
        .join("libraries/gsm/v1");
    let key = crate::automation_journal::canonical_hash(&(
        VERSION,
        super::EVALUATOR_RULE_VERSION,
        super::catalog::Registration::from(request),
    ))?;
    Ok((root, key))
}
pub(super) fn installed(
    request: &Inspect,
    cancelled: &AtomicBool,
) -> Result<Option<Catalogue>, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    let (root, key) = installation(request)?;
    if !root.join(format!("{key}.json")).exists() {
        return Ok(None);
    }
    // Do not silently replace a damaged installed asset using a possibly changed
    // source. The caller can explicitly refresh after inspecting the error.
    read(&root, &key)
        .map(Some)
        .ok_or_else(|| "GSM_INSTALLED_LIBRARY_DAMAGED: explicitly refresh this library".into())
}
pub(super) fn install(request: &Inspect, catalogue: &Catalogue) -> Result<(), String> {
    let (root, key) = installation(request)?;
    write(&root, &key, catalogue)?;
    let temp = root.join(format!(
        ".{}.pending",
        crate::storage::new_document_identity()
    ));
    let record = serde_json::to_vec(&super::catalog::Registration::from(request))
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        file.write_all(&record).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temp, root.join(format!("source-{key}.json"))).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

pub(super) fn list_installed() -> Result<Vec<super::catalog::Registration>, String> {
    let root = crate::platform::config_dir()
        .ok_or("GSM_LIBRARY_UNAVAILABLE")?
        .join("libraries/gsm/v1");
    if !root.is_dir() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for entry in std::fs::read_dir(&root).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path
            .file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("source-"))
            || path.extension().is_none_or(|e| e != "json")
        {
            continue;
        }
        let meta = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 65536 {
            return Err("GSM_LIBRARY_RECORD_INVALID".into());
        }
        let record: super::catalog::Registration =
            serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        super::catalog::validate_registrations(std::slice::from_ref(&record))?;
        let (folder, key) = installation(&record.inspect())?;
        if folder.join(format!("{key}.json")).is_file() {
            result.push(record);
        }
        if result.len() > 128 {
            return Err("GSM_LIBRARY_COUNT".into());
        }
    }
    result.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

fn fingerprint(request: &Inspect, cancelled: &AtomicBool) -> Result<String, String> {
    let mut roots = vec![request.path.canonicalize().map_err(|e| e.to_string())?];
    let mut dependencies = request
        .dependency_roots
        .iter()
        .map(|p| p.canonicalize().map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    if dependencies.len() > 32 {
        return Err("GSM_DEPENDENCY_ROOT_LIMIT".into());
    }
    dependencies.sort();
    dependencies.dedup();
    roots.extend(dependencies);
    let mut paths = Vec::new();
    for p in &roots {
        super::catalog::files(p, &mut paths, 0)?;
    }
    paths.sort();
    paths.dedup();
    if paths.len() > 4096 {
        return Err("GSM_CATALOGUE_LIMIT".into());
    }
    let mut files = Vec::new();
    for p in paths {
        if cancelled.load(Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        let hash = source::file_hash(&p, 1024 * 1024 * 1024)?;
        files.push((p, hash));
    }
    let converter = request
        .converter
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let converter_hash = source::file_hash(&converter, 512 * 1024 * 1024)?;
    if converter_hash != request.converter_sha256 {
        return Err("GSM_CONVERTER_IDENTITY_CHANGED".into());
    }
    // Parser/admission changes must bump VERSION; evaluator changes must bump
    // EVALUATOR_RULE_VERSION. A UI-only application update keeps reusable data.
    crate::automation_journal::canonical_hash(&(
        VERSION,
        super::EVALUATOR_RULE_VERSION,
        env!("CARGO_PKG_VERSION"),
        roots,
        files,
        converter,
        converter_hash,
    ))
}
fn read(root: &Path, key: &str) -> Option<Catalogue> {
    let p = root.join(format!("{key}.json"));
    let meta = std::fs::symlink_metadata(&p).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(p)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let envelope: Envelope = serde_json::from_slice(&bytes).ok()?;
    if envelope.version != VERSION
        || envelope.key != key
        || crate::automation_journal::canonical_hash(&envelope.catalogue).ok()?
            != envelope.payload_sha256
    {
        return None;
    }
    Some(envelope.catalogue)
}
fn remember_memory(root: &Path, key: &str, catalogue: Arc<Catalogue>) {
    if let Ok(mut memory) = MEMORY.lock() {
        memory.retain(|(r, k, _)| r != root || k != key);
        memory.push_back((root.to_owned(), key.to_owned(), catalogue));
        while memory.len() > MEMORY_CATALOG_LIMIT {
            memory.pop_front();
        }
    }
}

fn memory_hit(root: &Path, key: &str) -> Option<Arc<Catalogue>> {
    let mut memory = MEMORY.lock().ok()?;
    let position = memory
        .iter()
        .position(|(cached_root, cached_key, _)| cached_root == root && cached_key == key)?;
    let item = memory.remove(position)?;
    let value = item.2.clone();
    memory.push_back(item);
    Some(value)
}

/// Restoring a saved library never launches a converter, even on cache miss.
pub(super) fn cached(
    request: &Inspect,
    cancelled: &AtomicBool,
    root: Option<&Path>,
) -> Result<Option<Catalogue>, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    let Some(root) = root.filter(|p| p.is_dir()) else {
        return Ok(None);
    };
    let key = fingerprint(request, cancelled)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    if let Some(c) = memory_hit(root, &key) {
        return Ok(Some(c.as_ref().clone()));
    }
    let result = read(root, &key);
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    Ok(result)
}
fn write(root: &Path, key: &str, catalogue: &Catalogue) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let envelope = Envelope {
        version: VERSION,
        key: key.into(),
        payload_sha256: crate::automation_journal::canonical_hash(catalogue)?,
        catalogue: catalogue.clone(),
    };
    let bytes = serde_json::to_vec(&envelope).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("GSM_ADMISSION_CACHE_SIZE_LIMIT".into());
    }
    let tmp = root.join(format!(
        ".{key}-{}.pending",
        crate::storage::new_document_identity()
    ));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, root.join(format!("{key}.json"))).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
pub(super) fn inspect(
    request: &Inspect,
    cancelled: &AtomicBool,
    root: Option<&Path>,
) -> Result<Catalogue, String> {
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    let Some(root) = root else {
        return super::catalog::inspect_uncached(request, cancelled);
    };
    let key = fingerprint(request, cancelled)?;
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    if let Some(c) = memory_hit(root, &key) {
        return Ok(c.as_ref().clone());
    }
    let catalogue = match read(root, &key) {
        Some(c) => c,
        None => {
            let c = super::catalog::inspect_uncached(request, cancelled)?;
            if cancelled.load(Ordering::Acquire) {
                return Err("GSM_CANCELLED".into());
            }
            if fingerprint(request, cancelled)? != key {
                return Err("GSM_SOURCE_CHANGED_DURING_READ".into());
            }
            // A transient converter failure must never become a permanent admission.
            if c.entries.iter().all(|e| e.instance.is_some()) {
                if let Err(error) = write(root, &key, &c) {
                    eprintln!("GSM admission cache unavailable: {error}");
                }
            } else {
                return Ok(c);
            }
            c
        }
    };
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    remember_memory(root, &key, Arc::new(catalogue.clone()));
    Ok(catalogue)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    fn xml(name: &str, width: f64, auxiliary: bool) -> String {
        format!(r#"<Symbol Version="46" IsPlaceable="{}" MainGUID="10000000-0000-4000-8000-000000000091"><ParamSection><Parameters><Length Name="A"><Value>{width}</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,1]]></Script_2D></Symbol>"#,!auxiliary).replace("UnusedName",name)
    }
    #[test]
    fn admission_reuses_memory_and_disk_and_rebuilds_changed_or_corrupt_inputs() {
        let root = std::env::temp_dir().join(format!(
            "oa-admission-cache-{}",
            crate::storage::new_document_identity()
        ));
        std::fs::create_dir(&root).unwrap();
        let converter = root.join("converter");
        // Authored adapter fixture only: counts real helper subprocesses; this
        // is not an Archicad/GSM compatibility sample.
        std::fs::write(
            &converter,
            r#"#!/usr/bin/env python3
from pathlib import Path
import sys
root=Path(__file__).parent
with (root/'calls').open('a') as f:f.write(sys.argv[1]+'\n')
if (root/'fail').exists():sys.exit(7)
command,source,output=sys.argv[1:]
if command=='extractpackage':
    Path(output).mkdir()
    (Path(output)/'Box.gsm').write_text(Path(source).read_text())
elif command=='libpart2xml':Path(output).write_text(Path(source).read_text())
else:sys.exit(8)
"#,
        )
        .unwrap();
        std::fs::set_permissions(&converter, std::fs::Permissions::from_mode(0o700)).unwrap();
        let package = root.join("Objects.libpack");
        let dependency = root.join("Dependency.gsm");
        std::fs::write(&package, xml("Box", 2., false)).unwrap();
        std::fs::write(&dependency, xml("Dependency", 1., true)).unwrap();
        let mut request = Inspect {
            path: package.clone(),
            converter: converter.clone(),
            converter_sha256: source::file_hash(&converter, 1024 * 1024).unwrap(),
            dependency_roots: vec![dependency.clone()],
            offset: 0,
            limit: 20,
            include_instance: false,
            refresh: false,
        };
        let cache = root.join("cache");
        let no = AtomicBool::new(false);
        let calls = || {
            std::fs::read_to_string(root.join("calls"))
                .unwrap_or_default()
                .lines()
                .count()
        };
        let clear = || MEMORY.lock().unwrap().retain(|(r, _, _)| r != &cache);
        assert!(inspect(&request, &AtomicBool::new(true), Some(&cache)).is_err());
        assert_eq!(calls(), 0);
        assert!(!cache.exists());
        let first = inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 3);
        assert_eq!(first.entries.len(), 1);
        assert!(first.entries[0].can_insert());
        let identity = first.entries[0]
            .instance
            .as_ref()
            .unwrap()
            .bundle
            .identity()
            .to_owned();
        let reopen = root.join("reopen.json");
        std::fs::write(&reopen, serde_json::to_vec(&request).unwrap()).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "gsm::catalog_cache::tests::admission_cache_reopen_child",
            ])
            .env("OPENARCHI_GSM_CACHE_CHILD_REQUEST", &reopen)
            .env("OPENARCHI_GSM_CACHE_CHILD_ROOT", &cache)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert_eq!(calls(), 3, "fresh process must reuse persisted admission");
        request.offset = 1;
        request.limit = 1;
        request.include_instance = true;
        let second = inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 3);
        assert_eq!(
            second.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity(),
            identity
        );
        clear();
        let reopened = inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 3);
        assert_eq!(
            reopened.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity(),
            identity
        );
        std::fs::write(&package, xml("Box", 3., false)).unwrap();
        let updated = inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 6);
        assert_ne!(
            updated.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity(),
            identity
        );
        std::fs::write(&dependency, xml("Dependency", 1.5, true)).unwrap();
        inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 9);
        // A different converter never reuses an old admission.
        let mut script = std::fs::read_to_string(&converter).unwrap();
        script.push_str("\n# revised\n");
        std::fs::write(&converter, script).unwrap();
        assert!(inspect(&request, &no, Some(&cache)).is_err());
        assert_eq!(calls(), 9);
        request.converter_sha256 = source::file_hash(&converter, 1024 * 1024).unwrap();
        inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 12);
        clear();
        let key = fingerprint(&request, &no).unwrap();
        std::fs::write(cache.join(format!("{key}.json")), b"broken").unwrap();
        std::fs::write(root.join("fail"), b"fail").unwrap();
        let failed = inspect(&request, &no, Some(&cache)).unwrap();
        assert!(failed.entries.iter().all(|e| !e.can_insert()));
        assert_eq!(calls(), 14);
        assert_eq!(
            std::fs::read(cache.join(format!("{key}.json"))).unwrap(),
            b"broken"
        );
        std::fs::remove_file(root.join("fail")).unwrap();
        inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 17);
        clear();
        inspect(&request, &no, Some(&cache)).unwrap();
        assert_eq!(calls(), 17);
        clear();
        assert!(cached(&request, &no, Some(&cache)).unwrap().is_some());
        assert_eq!(calls(), 17);
        std::fs::write(&package, xml("Box", 4., false)).unwrap();
        assert!(cached(&request, &no, Some(&cache)).unwrap().is_none());
        assert_eq!(
            calls(),
            17,
            "automatic restoration must never execute helpers on a miss"
        );
        assert_eq!(
            first.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity(),
            identity
        );
        // The user-installed library is a durable local definition set. A fresh
        // process can load it even when every original input has disappeared.
        let permanent = super::super::catalog::inspect(&request, &no).unwrap();
        assert!(permanent.entries.iter().any(|e| e.can_insert()));
        std::fs::write(&reopen, serde_json::to_vec(&request).unwrap()).unwrap();
        std::fs::remove_file(&package).unwrap();
        std::fs::remove_file(&dependency).unwrap();
        std::fs::remove_file(&converter).unwrap();
        let count = calls();
        let restored = super::super::catalog::restore_cached(&request, &no)
            .unwrap()
            .unwrap();
        assert_eq!(
            restored.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity(),
            permanent.entries[0]
                .instance
                .as_ref()
                .unwrap()
                .bundle
                .identity()
        );
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "gsm::catalog_cache::tests::durable_library_reopen_child",
            ])
            .env("OPENARCHI_GSM_CACHE_CHILD_REQUEST", &reopen)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stderr)
        );
        assert_eq!(calls(), count);
        let (installed, key) = installation(&request).unwrap();
        std::fs::remove_file(installed.join(format!("{key}.json"))).unwrap();
        std::fs::remove_file(installed.join(format!("source-{key}.json"))).unwrap();
        clear();
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn memory_catalogue_cache_keeps_bounded_lru_order() {
        let root = PathBuf::from("/explicit/oa-memory-lru-test");
        MEMORY.lock().unwrap().retain(|(r, _, _)| r != &root);
        let catalogue = |name: &str| {
            Arc::new(Catalogue {
                source: PathBuf::from(format!("/explicit/{name}.libpack")),
                entries: vec![],
                resident: Default::default(),
            })
        };
        for index in 0..=MEMORY_CATALOG_LIMIT {
            let key = format!("key-{index}");
            remember_memory(&root, &key, catalogue(&key));
        }
        {
            let memory = MEMORY.lock().unwrap();
            assert_eq!(memory.len(), MEMORY_CATALOG_LIMIT);
            assert!(!memory.iter().any(|(r, k, _)| r == &root && k == "key-0"));
            assert!(
                memory
                    .iter()
                    .any(|(r, k, _)| r == &root && k == &format!("key-{MEMORY_CATALOG_LIMIT}"))
            );
        }
        let hit = memory_hit(&root, "key-1").unwrap();
        assert_eq!(hit.source, PathBuf::from("/explicit/key-1.libpack"));
        {
            let memory = MEMORY.lock().unwrap();
            assert_eq!(memory.back().unwrap().1, "key-1");
        }
        MEMORY.lock().unwrap().retain(|(r, _, _)| r != &root);
    }

    #[test]
    #[ignore = "subprocess fixture driven by admission cache test"]
    fn durable_library_reopen_child() {
        let request: Inspect = serde_json::from_slice(
            &std::fs::read(std::env::var_os("OPENARCHI_GSM_CACHE_CHILD_REQUEST").unwrap()).unwrap(),
        )
        .unwrap();
        assert!(!request.path.exists() && !request.converter.exists());
        let before = source::activity();
        assert!(
            super::super::catalog::restore_cached(&request, &AtomicBool::new(false))
                .unwrap()
                .unwrap()
                .entries
                .iter()
                .any(|e| e.can_insert())
        );
        let after = source::activity();
        assert_eq!(before.conversions_started, after.conversions_started);
        assert_eq!(before.extractions_started, after.extractions_started);
    }
    #[test]
    #[ignore = "subprocess fixture driven by admission cache test"]
    fn admission_cache_reopen_child() {
        let p = std::env::var_os("OPENARCHI_GSM_CACHE_CHILD_REQUEST").unwrap();
        let root = PathBuf::from(std::env::var_os("OPENARCHI_GSM_CACHE_CHILD_ROOT").unwrap());
        let request: Inspect = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        let result = inspect(&request, &AtomicBool::new(false), Some(&root)).unwrap();
        assert!(result.entries.iter().any(|e| e.can_insert()));
    }
}
