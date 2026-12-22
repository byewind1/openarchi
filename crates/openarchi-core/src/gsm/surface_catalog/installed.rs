//! Durable, local asset definitions, not a second project. Only explicit library
//! operations read/write here; GPU, placement and pointer updates never do.
use super::*;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub name: String,
    pub source_path: PathBuf,
    pub total: usize,
    pub available: usize,
    pub failed: usize,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    summary: Summary,
    source_sha256: String,
    converter_sha256: String,
    entries: BTreeMap<PathBuf, Result<String, String>>,
}
fn root() -> Result<PathBuf, String> {
    Ok(crate::platform::config_dir()
        .ok_or("SURFACE_LIBRARY_UNAVAILABLE")?
        .join("libraries/surfaces/v1"))
}
fn valid_id(id: &str) -> Result<(), String> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("SURFACE_LIBRARY_ID".into());
    }
    Ok(())
}
fn read<T: serde::de::DeserializeOwned>(path: &Path, max: u64) -> Result<T, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > max {
        return Err("SURFACE_LIBRARY_FILE_INVALID".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > max {
        return Err("SURFACE_LIBRARY_SIZE".into());
    }
    serde_json::from_slice(&bytes).map_err(|e| format!("SURFACE_LIBRARY_DAMAGED: {e}"))
}
fn write<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let parent = path.parent().ok_or("SURFACE_LIBRARY_PATH")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let temp = parent.join(format!(
        ".{}.pending",
        crate::storage::new_document_identity()
    ));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|e| e.to_string())?;
        let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
        f.write_all(&bytes).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}
pub(super) fn publish(
    path: &Path,
    source: &str,
    converter: &str,
    entries: BTreeMap<PathBuf, Result<Candidate, String>>,
    cancelled: &AtomicBool,
) -> Result<String, String> {
    let id = crate::automation_journal::canonical_hash(&(source, converter, 1u32))?;
    let root = root()?;
    let mut saved = BTreeMap::new();
    for (member, result) in entries {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        let result = match result {
            Ok(candidate) => {
                let key = super::admit(&candidate)?;
                write(
                    &root.join("members").join(format!("{key}.json")),
                    &candidate,
                )?;
                Ok(key)
            }
            Err(e) => Err(e.chars().take(2048).collect()),
        };
        saved.insert(member, result);
    }
    let total = saved.len();
    let available = saved.values().filter(|v| v.is_ok()).count();
    let manifest = Manifest {
        version: 1,
        summary: Summary {
            id: id.clone(),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            source_path: path.into(),
            total,
            available,
            failed: total - available,
        },
        source_sha256: source.into(),
        converter_sha256: converter.into(),
        entries: saved,
    };
    if cancelled.load(std::sync::atomic::Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    write(&root.join(format!("{id}.json")), &manifest)?;
    Ok(id)
}
pub(super) fn exists(id: &str) -> Result<bool, String> {
    valid_id(id)?;
    Ok(root()?.join(format!("{id}.json")).is_file())
}
pub(super) fn candidate(id: &str) -> Result<Candidate, String> {
    valid_id(id)?;
    let value: Candidate = read(
        &root()?.join("members").join(format!("{id}.json")),
        3 * 1024 * 1024,
    )?;
    if crate::automation_journal::canonical_hash(&value)? != id {
        return Err("SURFACE_LIBRARY_MEMBER_DAMAGED".into());
    }
    Ok(value)
}
fn empty() -> ResultSet {
    ResultSet {
        members: Vec::new(),
        total: 0,
        next_offset: None,
        selected: None,
        source_sha256: String::new(),
        cache_reused: true,
        installed_id: None,
        libraries: Vec::new(),
        member_error: None,
    }
}
pub(super) fn list(_: &Inspect) -> Result<ResultSet, String> {
    let mut result = empty();
    let root = root()?;
    if !root.exists() {
        return Ok(result);
    }
    for entry in std::fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "json") {
            let m: Manifest = read(&path, 8 * 1024 * 1024)?;
            if m.version != 1 {
                return Err("SURFACE_LIBRARY_VERSION".into());
            }
            result.libraries.push(m.summary);
            if result.libraries.len() > 128 {
                return Err("SURFACE_LIBRARY_COUNT".into());
            }
        }
    }
    result
        .libraries
        .sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(result)
}
pub(super) fn query(p: &Inspect, id: &str) -> Result<ResultSet, String> {
    valid_id(id)?;
    let m: Manifest = read(&root()?.join(format!("{id}.json")), 8 * 1024 * 1024)?;
    if m.version != 1
        || m.summary.id != id
        || crate::automation_journal::canonical_hash(&(
            &m.source_sha256,
            &m.converter_sha256,
            1u32,
        ))? != id
    {
        return Err("SURFACE_LIBRARY_MANIFEST_DAMAGED".into());
    }
    let mut result = empty();
    let q = p.query.to_lowercase();
    let members = m
        .entries
        .keys()
        .filter(|member| member.to_string_lossy().to_lowercase().contains(&q))
        .cloned()
        .collect::<Vec<_>>();
    result.total = members.len();
    if p.offset > members.len() {
        return Err("SURFACE_QUERY_OFFSET".into());
    }
    let end = (p.offset + p.limit).min(members.len());
    result.members = members[p.offset..end].to_vec();
    result.next_offset = (end < members.len()).then_some(end);
    if let Some(member) = &p.member {
        match m.entries.get(member).ok_or("SURFACE_MEMBER_NOT_FOUND")? {
            Ok(key) => result.selected = Some(candidate(key)?),
            Err(e) => result.member_error = Some(e.clone()),
        }
    }
    result.source_sha256 = m.source_sha256;
    result.installed_id = Some(id.into());
    result.libraries.push(m.summary);
    Ok(result)
}

/// Browse every installed library without source access or decoding images.
/// Prefix members with immutable library identity so identical names stay distinct.
pub(super) fn query_all(p: &Inspect) -> Result<ResultSet, String> {
    let mut result = list(p)?;
    let mut members = Vec::new();
    for library in &result.libraries {
        let m: Manifest = read(
            &root()?.join(format!("{}.json", library.id)),
            8 * 1024 * 1024,
        )?;
        for (member, value) in m.entries {
            if value.is_ok()
                && member
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(&p.query.to_lowercase())
            {
                members.push(PathBuf::from(&library.id).join(member));
            }
        }
    }
    result.total = members.len();
    if p.offset > members.len() {
        return Err("SURFACE_QUERY_OFFSET".into());
    }
    let end = (p.offset + p.limit).min(members.len());
    result.members = members[p.offset..end].to_vec();
    result.next_offset = (end < members.len()).then_some(end);
    if let Some(member) = &p.member {
        let mut parts = member.components();
        let id = parts
            .next()
            .and_then(|c| c.as_os_str().to_str())
            .ok_or("SURFACE_LIBRARY_ID")?;
        let mut selected = p.clone();
        selected.member = Some(parts.as_path().into());
        selected.offset = 0;
        let value = query(&selected, id)?;
        result.selected = value.selected;
        result.member_error = value.member_error;
    }
    Ok(result)
}
