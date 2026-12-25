//! Durable operation evidence, not a second model or an automatic replay engine.
use crate::model::{Element, Project};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);
const DEFAULT_JOURNAL_SIZE_LIMIT: usize = 64 * 1024 * 1024;
const DEFAULT_COMPACT_THRESHOLD_RATIO: usize = 75;
const DEFAULT_MAX_FULL_RECORDS: usize = 40;
const DEFAULT_MAX_ARCHIVED_RECORDS: usize = 4096;

fn is_zero(v: &u64) -> bool {
    *v == 0
}

fn is_settled(phase: Phase) -> bool {
    matches!(phase, Phase::Committed | Phase::Undone | Phase::Cancelled)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalPolicy {
    pub max_bytes: usize,
    pub compact_threshold_bytes: usize,
    pub max_full_records: usize,
    pub max_archived_records: usize,
}

impl Default for JournalPolicy {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_JOURNAL_SIZE_LIMIT,
            compact_threshold_bytes: DEFAULT_JOURNAL_SIZE_LIMIT * DEFAULT_COMPACT_THRESHOLD_RATIO
                / 100,
            max_full_records: DEFAULT_MAX_FULL_RECORDS,
            max_archived_records: DEFAULT_MAX_ARCHIVED_RECORDS,
        }
    }
}

impl JournalPolicy {
    pub fn from_env() -> Self {
        let mut policy = Self::default();
        if let Ok(raw) = std::env::var("OPENARCHI_JOURNAL_MAX_BYTES")
            && let Ok(bytes) = raw.trim().parse::<usize>()
            && bytes >= 4096
        {
            policy.max_bytes = bytes;
            policy.compact_threshold_bytes =
                bytes.saturating_mul(DEFAULT_COMPACT_THRESHOLD_RATIO) / 100;
        }
        if let Ok(raw) = std::env::var("OPENARCHI_JOURNAL_KEEP_RECENT")
            && let Ok(count) = raw.trim().parse::<usize>()
        {
            policy.max_full_records = count.max(1);
        }
        policy
    }

    fn read_ceiling(&self) -> usize {
        self.max_bytes.saturating_mul(4).max(256 * 1024 * 1024)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchivedRecordSummary {
    pub stored_key: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sequence: u64,
    pub identity: OperationIdentity,
    pub payload_hash: String,
    pub before_hash: String,
    pub after_hash: String,
    pub phase: Phase,
    pub receipt: Option<serde_json::Value>,
    #[serde(default)]
    pub origin_generation: Option<String>,
    #[serde(default)]
    pub undo_generation: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native_confirmation: bool,
}

impl ArchivedRecordSummary {
    fn from_record(stored_key: &str, record: &Record) -> Self {
        Self {
            stored_key: stored_key.to_owned(),
            sequence: record.sequence,
            identity: record.identity.clone(),
            payload_hash: record.payload_hash.clone(),
            before_hash: record.before_hash.clone(),
            after_hash: record.after_hash.clone(),
            phase: record.phase,
            receipt: record.receipt.clone(),
            origin_generation: record.origin_generation.clone(),
            undo_generation: record.undo_generation.clone(),
            native_confirmation: record.native_confirmation,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalPruneReport {
    pub compacted_records: usize,
    pub cleared_archived_records: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub remaining_records: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationIdentity {
    pub caller_id: String,
    pub project_id: String,
    pub document_session: String,
    pub request_id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Intent,
    Committed,
    UndoIntent,
    Undone,
    Cancelled,
    Unknown,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub identity: OperationIdentity,
    pub payload_hash: String,
    pub before_hash: String,
    pub after_hash: String,
    pub after_image: Project,
    pub phase: Phase,
    pub receipt: Option<serde_json::Value>,
    #[serde(default)]
    pub planned_receipt: Option<serde_json::Value>,
    #[serde(default)]
    pub before_image: Option<Project>,
    #[serde(default)]
    pub batch: Option<crate::model_service::BatchChange>,
    #[serde(default)]
    pub origin_generation: Option<String>,
    #[serde(default)]
    pub undo_generation: Option<String>,
    #[serde(default)]
    pub intent_payload: Option<serde_json::Value>,
    #[serde(default)]
    pub payload_hash_algorithm: Option<String>,
    #[serde(default)]
    pub execution_hash: Option<String>,
    /// Explicit marker makes older deny-unknown-field readers reject rather
    /// than recover an Undo image that would erase immutable design history.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo_preserves_design_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native_confirmation: bool,
    /// Older strict readers must not restore a model whose linked figure
    /// dependency semantics they cannot maintain.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mass_space_figure_sources: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sequence: u64,
}
impl Record {
    pub fn undo_image(&self) -> Option<Project> {
        let mut before = self.before_image.clone()?;
        if self.undo_preserves_design_history {
            before.design_process = crate::design_process::Journal::restore_with_history(
                &before.design_process,
                &self.after_image.design_process,
            );
        }
        Some(before)
    }
}
/// Complete in-memory materialization. Public accessors keep returning
/// `Record` values with their `Project` images so callers are unaffected by the
/// on-disk content-addressed v2 layout.
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    records: BTreeMap<String, Record>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    archived_records: BTreeMap<String, ArchivedRecordSummary>,
}

/// Journal v2 record metadata: no inline `Project` clones, only hashes into
/// the content-addressed blob tables.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordV2 {
    identity: OperationIdentity,
    payload_hash: String,
    before_hash: String,
    after_hash: String,
    phase: Phase,
    receipt: Option<serde_json::Value>,
    #[serde(default)]
    planned_receipt: Option<serde_json::Value>,
    has_before_image: bool,
    #[serde(default)]
    batch: Option<crate::model_service::BatchChange>,
    #[serde(default)]
    origin_generation: Option<String>,
    #[serde(default)]
    undo_generation: Option<String>,
    #[serde(default)]
    intent_payload: Option<serde_json::Value>,
    #[serde(default)]
    payload_hash_algorithm: Option<String>,
    #[serde(default)]
    execution_hash: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undo_preserves_design_history: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    native_confirmation: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    mass_space_figure_sources: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    sequence: u64,
}
impl RecordV2 {
    fn from_record(record: &Record) -> Self {
        Self {
            identity: record.identity.clone(),
            payload_hash: record.payload_hash.clone(),
            before_hash: record.before_hash.clone(),
            after_hash: record.after_hash.clone(),
            phase: record.phase,
            receipt: record.receipt.clone(),
            planned_receipt: record.planned_receipt.clone(),
            has_before_image: record.before_image.is_some(),
            batch: record.batch.clone(),
            origin_generation: record.origin_generation.clone(),
            undo_generation: record.undo_generation.clone(),
            intent_payload: record.intent_payload.clone(),
            payload_hash_algorithm: record.payload_hash_algorithm.clone(),
            execution_hash: record.execution_hash.clone(),
            undo_preserves_design_history: record.undo_preserves_design_history,
            native_confirmation: record.native_confirmation,
            mass_space_figure_sources: record.mass_space_figure_sources,
            sequence: record.sequence,
        }
    }
    fn into_record(self, after_image: Project, before_image: Option<Project>) -> Record {
        Record {
            identity: self.identity,
            payload_hash: self.payload_hash,
            before_hash: self.before_hash,
            after_hash: self.after_hash,
            after_image,
            phase: self.phase,
            receipt: self.receipt,
            planned_receipt: self.planned_receipt,
            before_image,
            batch: self.batch,
            origin_generation: self.origin_generation,
            undo_generation: self.undo_generation,
            intent_payload: self.intent_payload,
            payload_hash_algorithm: self.payload_hash_algorithm,
            execution_hash: self.execution_hash,
            undo_preserves_design_history: self.undo_preserves_design_history,
            native_confirmation: self.native_confirmation,
            mass_space_figure_sources: self.mass_space_figure_sources,
            sequence: self.sequence,
        }
    }
}

/// Content-addressed index of one exact project state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateRoot {
    element_hashes: Vec<String>,
    header_hashes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateV2 {
    version: u32,
    element_blobs: BTreeMap<String, Element>,
    section_blobs: BTreeMap<String, serde_json::Value>,
    state_roots: BTreeMap<String, StateRoot>,
    records: BTreeMap<String, RecordV2>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    archived_records: BTreeMap<String, ArchivedRecordSummary>,
}

/// Split of one project into deduplicated blobs, cached across writes so a
/// continuous session only hashes each state once.
struct CachedRoot {
    root: StateRoot,
    elements: BTreeMap<String, Element>,
    sections: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryMatch {
    BeforeImage,
    AfterImage,
    Conflict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalStats {
    /// Format version currently on disk (1 for a legacy file not yet rewritten).
    pub version: u32,
    pub records: usize,
    pub file_bytes: u64,
    pub element_blobs: usize,
    pub section_blobs: usize,
    pub state_roots: usize,
}
impl JournalStats {
    pub fn deduplicated_blobs(&self) -> usize {
        self.element_blobs + self.section_blobs + self.state_roots
    }
}

pub fn canonical_hash(value: &impl Serialize) -> Result<String, String> {
    let mut value = serde_json::to_value(value).map_err(|e| e.to_string())?;
    value.sort_all_objects();
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&value).map_err(|e| e.to_string())?)
    ))
}
pub fn project_hash(project: &Project) -> Result<String, String> {
    canonical_hash(project)
}

fn key(identity: &OperationIdentity) -> Result<String, String> {
    if [
        &identity.caller_id,
        &identity.project_id,
        &identity.document_session,
        &identity.request_id,
    ]
    .iter()
    .any(|s| s.is_empty() || s.len() > 256)
    {
        return Err("INVALID_OPERATION_IDENTITY".into());
    }
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(identity).map_err(|e| e.to_string())?)
    ))
}

fn split_project(project: &Project) -> Result<CachedRoot, String> {
    let mut value = serde_json::to_value(project).map_err(|e| e.to_string())?;
    let object = value.as_object_mut().ok_or("JOURNAL_CORRUPT")?;
    let elements_value = object.remove("elements").ok_or("JOURNAL_CORRUPT")?;
    let elements: Vec<Element> =
        serde_json::from_value(elements_value).map_err(|_| "JOURNAL_CORRUPT".to_string())?;
    let mut element_hashes = Vec::with_capacity(elements.len());
    let mut element_blobs: BTreeMap<String, Element> = BTreeMap::new();
    for element in elements {
        let hash = canonical_hash(&element)?;
        element_hashes.push(hash.clone());
        element_blobs.entry(hash).or_insert(element);
    }
    let mut header_hashes = BTreeMap::new();
    let mut sections: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for (name, section) in object.iter() {
        let hash = canonical_hash(section)?;
        header_hashes.insert(name.clone(), hash.clone());
        sections.entry(hash).or_insert_with(|| section.clone());
    }
    Ok(CachedRoot {
        root: StateRoot {
            element_hashes,
            header_hashes,
        },
        elements: element_blobs,
        sections,
    })
}

/// Rebuild one exact project from the content-addressed tables and verify it
/// against the requested state-root hash.
fn materialize(state: &StateV2, root_hash: &str) -> Result<(Project, CachedRoot), String> {
    let root = state
        .state_roots
        .get(root_hash)
        .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
    let mut object = serde_json::Map::new();
    let mut sections: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    for (name, hash) in &root.header_hashes {
        let value = state
            .section_blobs
            .get(hash)
            .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
        object.insert(name.clone(), value.clone());
        sections.insert(hash.clone(), value.clone());
    }
    let mut ordered = Vec::with_capacity(root.element_hashes.len());
    let mut elements: BTreeMap<String, Element> = BTreeMap::new();
    for hash in &root.element_hashes {
        let element = state
            .element_blobs
            .get(hash)
            .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
        ordered.push(element.clone());
        elements.insert(hash.clone(), element.clone());
    }
    object.insert(
        "elements".into(),
        serde_json::to_value(ordered).map_err(|e| e.to_string())?,
    );
    let project: Project = serde_json::from_value(serde_json::Value::Object(object))
        .map_err(|_| "JOURNAL_CORRUPT".to_string())?;
    if project_hash(&project)? != root_hash {
        return Err("JOURNAL_CORRUPT".into());
    }
    Ok((
        project,
        CachedRoot {
            root: root.clone(),
            elements,
            sections,
        },
    ))
}

fn validate_record(stored_key: &str, record: &Record) -> Result<(), String> {
    if record.native_confirmation
        != record
            .intent_payload
            .as_ref()
            .is_some_and(|intent| intent["native_confirmation"] == true)
    {
        return Err("JOURNAL_CORRUPT".into());
    }
    if record.undo_preserves_design_history
        && record
            .before_image
            .as_ref()
            .is_none_or(|before| before.design_process == record.after_image.design_process)
    {
        return Err("JOURNAL_CORRUPT".into());
    }
    if let Some(algorithm) = &record.payload_hash_algorithm {
        if algorithm != "sha256-canonical-json" {
            return Err("JOURNAL_HASH_VERSION".into());
        }
        if record.intent_payload.as_ref().is_none_or(|value| {
            canonical_hash(value).ok().as_deref() != Some(record.payload_hash.as_str())
        }) {
            return Err("JOURNAL_CORRUPT".into());
        }
    }
    if let Some(hash) = &record.execution_hash {
        if record
            .batch
            .as_ref()
            .is_none_or(|batch| canonical_hash(batch).ok().as_deref() != Some(hash.as_str()))
        {
            return Err("JOURNAL_CORRUPT".into());
        }
    }

    let needs_space_sources = crate::diagrams::needs_mass_space_figure_format(&record.after_image)
        || record
            .before_image
            .as_ref()
            .is_some_and(crate::diagrams::needs_mass_space_figure_format);
    if record.mass_space_figure_sources != needs_space_sources {
        return Err("JOURNAL_UNSUPPORTED_MODEL_FEATURE".into());
    }
    if key(&record.identity)? != *stored_key
        || project_hash(&record.after_image)? != record.after_hash
        || record
            .after_image
            .job_archive
            .check_project(&record.identity.project_id)
            .is_err()
        || record.before_image.as_ref().is_some_and(|before| {
            project_hash(before).ok().as_deref() != Some(record.before_hash.as_str())
                || before
                    .job_archive
                    .check_project(&record.identity.project_id)
                    .is_err()
        })
    {
        return Err("JOURNAL_CORRUPT".into());
    }
    Ok(())
}

pub struct Journal {
    path: PathBuf,
    _lock: File,
    state: State,
    poisoned: bool,
    disk_version: u32,
    file_bytes: u64,
    element_blob_count: usize,
    section_blob_count: usize,
    state_root_count: usize,
    roots: BTreeMap<String, CachedRoot>,
    policy: JournalPolicy,
    next_sequence: u64,
}
impl Journal {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        Self::open_with_policy(path, JournalPolicy::from_env())
    }
    pub fn open_with_policy(path: PathBuf, policy: JournalPolicy) -> Result<Self, String> {
        for p in [&path, path.with_extension("lock").as_path()] {
            if fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("JOURNAL_SYMLINK".into());
            }
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.with_extension("lock"))
            .map_err(|e| e.to_string())?;
        lock.try_lock().map_err(|_| "JOURNAL_BUSY".to_string())?;
        let mut file_bytes = 0u64;
        let read_ceiling = policy.read_ceiling();
        let (state, disk_version, element_blob_count, section_blob_count, state_root_count, roots) =
            match fs::read(&path) {
                Ok(bytes) => {
                    if bytes.len() > read_ceiling {
                        return Err(format!(
                            "JOURNAL_SIZE_LIMIT: existing journal is {:.2} MiB (read ceiling {:.2} MiB). Back up and clean expired automation logs in MCP Settings, or set OPENARCHI_JOURNAL_MAX_BYTES to a higher limit.",
                            bytes.len() as f64 / (1024.0 * 1024.0),
                            read_ceiling as f64 / (1024.0 * 1024.0)
                        ));
                    }
                    file_bytes = bytes.len() as u64;
                    let wire: serde_json::Value = serde_json::from_slice(&bytes)
                        .map_err(|_| "JOURNAL_CORRUPT".to_string())?;
                    let version = wire
                        .get("version")
                        .and_then(serde_json::Value::as_u64)
                        .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
                    match version {
                        1 => {
                            let state: State = serde_json::from_value(wire)
                                .map_err(|_| "JOURNAL_CORRUPT".to_string())?;
                            (state, 1, 0, 0, 0, BTreeMap::new())
                        }
                        2 => {
                            let v2: StateV2 = serde_json::from_value(wire)
                                .map_err(|_| "JOURNAL_CORRUPT".to_string())?;
                            for (hash, element) in &v2.element_blobs {
                                if canonical_hash(element)? != *hash {
                                    return Err("JOURNAL_CORRUPT".into());
                                }
                            }
                            for (hash, value) in &v2.section_blobs {
                                if canonical_hash(value)? != *hash {
                                    return Err("JOURNAL_CORRUPT".into());
                                }
                            }
                            let referenced: BTreeSet<String> = v2
                                .records
                                .values()
                                .flat_map(|record| {
                                    std::iter::once(record.after_hash.clone()).chain(
                                        record.has_before_image.then(|| record.before_hash.clone()),
                                    )
                                })
                                .collect();
                            let mut roots = BTreeMap::new();
                            let mut projects: BTreeMap<String, Project> = BTreeMap::new();
                            for root_hash in &referenced {
                                let (project, cached) = materialize(&v2, root_hash)?;
                                projects.insert(root_hash.clone(), project);
                                roots.insert(root_hash.clone(), cached);
                            }
                            let mut records = BTreeMap::new();
                            for (stored_key, record) in v2.records {
                                let after_image = projects
                                    .get(&record.after_hash)
                                    .cloned()
                                    .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
                                let before_image = if record.has_before_image {
                                    Some(
                                        projects
                                            .get(&record.before_hash)
                                            .cloned()
                                            .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?,
                                    )
                                } else {
                                    None
                                };
                                records.insert(
                                    stored_key,
                                    record.into_record(after_image, before_image),
                                );
                            }
                            (
                                State {
                                    version: 2,
                                    records,
                                    archived_records: v2.archived_records,
                                },
                                2,
                                v2.element_blobs.len(),
                                v2.section_blobs.len(),
                                v2.state_roots.len(),
                                roots,
                            )
                        }
                        _ => return Err("JOURNAL_VERSION".into()),
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
                    State {
                        version: 2,
                        ..Default::default()
                    },
                    2,
                    0,
                    0,
                    0,
                    BTreeMap::new(),
                ),
                Err(e) => return Err(e.to_string()),
            };
        for (stored_key, record) in &state.records {
            validate_record(stored_key, record)?;
        }
        let max_record_seq = state
            .records
            .values()
            .map(|r| r.sequence)
            .max()
            .unwrap_or(0);
        let max_archived_seq = state
            .archived_records
            .values()
            .map(|r| r.sequence)
            .max()
            .unwrap_or(0);
        let next_sequence = max_record_seq.max(max_archived_seq).saturating_add(1);
        Ok(Self {
            path,
            _lock: lock,
            state,
            poisoned: false,
            disk_version,
            file_bytes,
            element_blob_count,
            section_blob_count,
            state_root_count,
            roots,
            policy,
            next_sequence,
        })
    }
    fn archive_path(&self) -> PathBuf {
        let stem = self
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("journal");
        self.path.with_file_name(format!("{stem}.archive.jsonl"))
    }
    fn flush_archived_overflow(
        &self,
        archived: &mut BTreeMap<String, ArchivedRecordSummary>,
    ) -> Result<(), String> {
        if archived.len() <= self.policy.max_archived_records {
            return Ok(());
        }
        let overflow_count = archived.len() - self.policy.max_archived_records;
        let mut keys: Vec<(u64, String)> = archived
            .iter()
            .map(|(k, v)| (v.sequence, k.clone()))
            .collect();
        keys.sort();
        let archive_path = self.archive_path();
        if fs::symlink_metadata(&archive_path).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("JOURNAL_SYMLINK".into());
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&archive_path).map_err(|e| e.to_string())?;
        for (_, k) in keys.into_iter().take(overflow_count) {
            if let Some(summary) = archived.remove(&k) {
                let mut line = serde_json::to_vec(&summary).map_err(|e| e.to_string())?;
                line.push(b'\n');
                file.write_all(&line).map_err(|e| e.to_string())?;
            }
        }
        let _ = file.sync_all();
        Ok(())
    }
    fn settled_oldest_keys(records: &BTreeMap<String, Record>) -> Vec<String> {
        let mut settled: Vec<(u64, String)> = records
            .iter()
            .filter(|(_, record)| is_settled(record.phase))
            .map(|(k, record)| (record.sequence, k.clone()))
            .collect();
        settled.sort();
        settled.into_iter().map(|(_, k)| k).collect()
    }
    fn compact_one_oldest(next: &mut State, min_keep_settled: usize) -> bool {
        let settled = Self::settled_oldest_keys(&next.records);
        if settled.len() <= min_keep_settled {
            return false;
        }
        let oldest_key = &settled[0];
        if let Some(record) = next.records.remove(oldest_key) {
            let summary = ArchivedRecordSummary::from_record(oldest_key, &record);
            next.archived_records.insert(oldest_key.clone(), summary);
            return true;
        }
        false
    }
    fn ensure_root(&mut self, project: &Project, expected_hash: &str) -> Result<(), String> {
        if self.roots.contains_key(expected_hash) {
            return Ok(());
        }
        if project_hash(project)? != expected_hash {
            return Err("JOURNAL_CORRUPT".into());
        }
        let cached = split_project(project)?;
        self.roots.insert(expected_hash.to_owned(), cached);
        Ok(())
    }
    fn build_v2(
        &self,
        records: &BTreeMap<String, Record>,
        archived_records: &BTreeMap<String, ArchivedRecordSummary>,
    ) -> Result<StateV2, String> {
        let mut reachable = BTreeSet::new();
        let mut v2 = StateV2 {
            version: 2,
            element_blobs: BTreeMap::new(),
            section_blobs: BTreeMap::new(),
            state_roots: BTreeMap::new(),
            records: BTreeMap::new(),
            archived_records: archived_records.clone(),
        };
        for (stored_key, record) in records {
            reachable.insert(record.after_hash.clone());
            if record.before_image.is_some() {
                reachable.insert(record.before_hash.clone());
            }
            v2.records
                .insert(stored_key.clone(), RecordV2::from_record(record));
        }
        for hash in &reachable {
            let cached = self
                .roots
                .get(hash)
                .ok_or_else(|| "JOURNAL_CORRUPT".to_string())?;
            v2.state_roots.insert(hash.clone(), cached.root.clone());
            for (blob_hash, element) in &cached.elements {
                v2.element_blobs
                    .entry(blob_hash.clone())
                    .or_insert_with(|| element.clone());
            }
            for (blob_hash, section) in &cached.sections {
                v2.section_blobs
                    .entry(blob_hash.clone())
                    .or_insert_with(|| section.clone());
            }
        }
        Ok(v2)
    }
    fn persist(&mut self, mut next: State) -> Result<(), String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        // Pass 1: count-driven compaction of oldest settled records only.
        // Unsettled records (Intent, UndoIntent, Unknown) are never evicted.
        while Self::compact_one_oldest(&mut next, self.policy.max_full_records) {}
        self.flush_archived_overflow(&mut next.archived_records)?;

        for record in next.records.values() {
            self.ensure_root(&record.after_image, &record.after_hash)?;
            if let Some(before) = &record.before_image {
                self.ensure_root(before, &record.before_hash)?;
            }
        }
        let mut v2 = self.build_v2(&next.records, &next.archived_records)?;
        v2.version = 2;
        let mut bytes = serde_json::to_vec(&v2).map_err(|e| e.to_string())?;
        // Pass 2: size-driven compaction when approaching the rolling threshold.
        while bytes.len() > self.policy.compact_threshold_bytes {
            if !Self::compact_one_oldest(&mut next, 1) {
                break;
            }
            self.flush_archived_overflow(&mut next.archived_records)?;
            v2 = self.build_v2(&next.records, &next.archived_records)?;
            v2.version = 2;
            bytes = serde_json::to_vec(&v2).map_err(|e| e.to_string())?;
        }
        if bytes.len() > self.policy.max_bytes {
            // Final attempt: allow keeping only unsettled records + latest if
            // single snapshot still pressures the hard ceiling.
            while bytes.len() > self.policy.max_bytes && Self::compact_one_oldest(&mut next, 0) {
                self.flush_archived_overflow(&mut next.archived_records)?;
                v2 = self.build_v2(&next.records, &next.archived_records)?;
                v2.version = 2;
                bytes = serde_json::to_vec(&v2).map_err(|e| e.to_string())?;
            }
        }
        if bytes.len() > self.policy.max_bytes {
            return Err(format!(
                "JOURNAL_SIZE_LIMIT: compacted journal is {:.2} MiB ({} active records, {} archived), exceeding limit {:.2} MiB. Split large commits into smaller batches, clean expired automation logs in MCP Settings, or increase OPENARCHI_JOURNAL_MAX_BYTES.",
                bytes.len() as f64 / (1024.0 * 1024.0),
                next.records.len(),
                next.archived_records.len(),
                self.policy.max_bytes as f64 / (1024.0 * 1024.0)
            ));
        }
        let parent = self.path.parent().ok_or("JOURNAL_PATH")?;
        let temporary = parent.join(format!(
            ".oa-journal-{}-{}.tmp",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let write = (|| -> std::io::Result<()> {
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&temporary, &self.path)?;
            // Directory fsync is Unix-only: on Windows a directory cannot be
            // opened as a file, so `File::open(parent)` returns ERROR_ACCESS_DENIED.
            #[cfg(unix)]
            File::open(parent)?.sync_all()?;
            Ok(())
        })();
        if let Err(error) = write {
            self.poisoned = true;
            return Err(format!("JOURNAL_OUTCOME_UNKNOWN: {error}"));
        }
        let mut next = next;
        next.version = 2;
        self.roots
            .retain(|hash, _| v2.state_roots.contains_key(hash));
        self.element_blob_count = v2.element_blobs.len();
        self.section_blob_count = v2.section_blobs.len();
        self.state_root_count = v2.state_roots.len();
        self.file_bytes = bytes.len() as u64;
        self.disk_version = 2;
        self.state = next;
        Ok(())
    }
    pub fn begin(
        &mut self,
        identity: OperationIdentity,
        payload_hash: String,
        before: &Project,
        after: &Project,
    ) -> Result<Record, String> {
        self.begin_model(
            identity,
            payload_hash,
            before,
            after,
            None,
            None,
            None,
            None,
        )
    }
    pub fn begin_model(
        &mut self,
        identity: OperationIdentity,
        payload_hash: String,
        before: &Project,
        after: &Project,
        batch: Option<crate::model_service::BatchChange>,
        generation: Option<String>,
        planned_receipt: Option<serde_json::Value>,
        intent_payload: Option<serde_json::Value>,
    ) -> Result<Record, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        let k = key(&identity)?;
        before.job_archive.check_project(&identity.project_id)?;
        after.job_archive.check_project(&identity.project_id)?;
        let before_hash = project_hash(before)?;
        let after_hash = project_hash(after)?;
        if before_hash == after_hash {
            return Err("NO_CHANGE".into());
        }
        if let Some(record) = self.state.records.get(&k) {
            if record.payload_hash != payload_hash
                || record.before_hash != before_hash
                || record.after_hash != after_hash
            {
                return Err("REQUEST_ID_CONFLICT".into());
            }
            return Ok(record.clone());
        }
        if let Some(archived) = self.state.archived_records.get(&k) {
            if archived.payload_hash != payload_hash
                || archived.before_hash != before_hash
                || archived.after_hash != after_hash
            {
                return Err("REQUEST_ID_CONFLICT".into());
            }
            return Err(format!(
                "REQUEST_ID_CONFLICT: request {:?} was already settled and archived as {:?}. Query get_operation to inspect its receipt or use a new request_id for a new edit.",
                archived.identity.request_id, archived.phase
            ));
        }
        let seq = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        after
            .validate()
            .map_err(|e| format!("INVALID_AFTER_IMAGE: {e}"))?;
        if intent_payload.as_ref().is_some_and(|value| {
            canonical_hash(value).ok().as_deref() != Some(payload_hash.as_str())
        }) {
            return Err("INVALID_INPUT_FINGERPRINT".into());
        }
        let execution_hash = batch.as_ref().map(canonical_hash).transpose()?;
        let payload_hash_algorithm = intent_payload
            .as_ref()
            .map(|_| "sha256-canonical-json".to_owned());
        let native_confirmation = intent_payload
            .as_ref()
            .is_some_and(|intent| intent["native_confirmation"] == true);
        let record = Record {
            mass_space_figure_sources: crate::diagrams::needs_mass_space_figure_format(before)
                || crate::diagrams::needs_mass_space_figure_format(after),
            identity,
            payload_hash,
            before_hash,
            after_hash,
            after_image: after.clone(),
            phase: Phase::Intent,
            receipt: None,
            planned_receipt,
            before_image: Some(before.clone()),
            batch,
            origin_generation: generation,
            undo_generation: None,
            intent_payload,
            payload_hash_algorithm,
            execution_hash,
            undo_preserves_design_history: before.design_process != after.design_process,
            native_confirmation,
            sequence: seq,
        };
        let mut next = self.state.clone();
        next.records.insert(k, record.clone());
        self.persist(next)?;
        Ok(record)
    }
    pub fn transition(
        &mut self,
        identity: &OperationIdentity,
        phase: Phase,
        receipt: Option<serde_json::Value>,
    ) -> Result<Record, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        let k = key(identity)?;
        let original = self.state.records.get(&k).ok_or("OPERATION_NOT_FOUND")?;
        if original.phase == phase && original.receipt == receipt {
            return Ok(original.clone());
        }
        let valid = matches!(
            (original.phase, phase),
            (
                Phase::Intent,
                Phase::Committed | Phase::Cancelled | Phase::Unknown
            ) | (
                Phase::Committed,
                Phase::UndoIntent | Phase::Undone | Phase::Unknown
            ) | (Phase::UndoIntent, Phase::Undone | Phase::Unknown)
        );
        if !valid {
            return Err("INVALID_OPERATION_TRANSITION".into());
        }
        if phase == Phase::Committed && receipt.is_none() {
            return Err("COMMIT_RECEIPT_REQUIRED".into());
        }
        let mut record = original.clone();
        record.phase = phase;
        record.receipt = receipt;
        let mut next = self.state.clone();
        next.records.insert(k, record.clone());
        self.persist(next)?;
        Ok(record)
    }
    pub fn begin_undo(
        &mut self,
        identity: &OperationIdentity,
        generation: Option<String>,
    ) -> Result<Record, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        let k = key(identity)?;
        let mut record = self
            .state
            .records
            .get(&k)
            .ok_or("OPERATION_NOT_FOUND")?
            .clone();
        if record.phase != Phase::Committed {
            return Err("INVALID_OPERATION_TRANSITION".into());
        }
        record.phase = Phase::UndoIntent;
        record.undo_generation = generation;
        let mut next = self.state.clone();
        next.records.insert(k, record.clone());
        self.persist(next)?;
        Ok(record)
    }
    pub fn records(&self) -> Result<Vec<&Record>, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        Ok(self.state.records.values().collect())
    }
    pub fn get(&self, identity: &OperationIdentity) -> Result<Option<&Record>, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        Ok(self.state.records.get(&key(identity)?))
    }
    pub fn archived_get(
        &self,
        identity: &OperationIdentity,
    ) -> Result<Option<&ArchivedRecordSummary>, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        Ok(self.state.archived_records.get(&key(identity)?))
    }
    pub fn archived_record_count(&self) -> usize {
        self.state.archived_records.len()
    }
    pub fn prune_expired(&mut self, keep_recent: usize) -> Result<JournalPruneReport, String> {
        if self.poisoned {
            return Err("JOURNAL_OUTCOME_UNKNOWN".into());
        }
        let bytes_before = self.file_bytes;
        let mut next = self.state.clone();
        let mut compacted_records = 0usize;
        while Self::compact_one_oldest(&mut next, keep_recent.max(1)) {
            compacted_records += 1;
        }
        let cleared_archived_records = next.archived_records.len();
        next.archived_records.clear();
        self.persist(next)?;
        let archive_path = self.archive_path();
        if archive_path.is_file() {
            let _ = fs::remove_file(&archive_path);
        }
        Ok(JournalPruneReport {
            compacted_records,
            cleared_archived_records,
            bytes_before,
            bytes_after: self.file_bytes,
            remaining_records: self.state.records.len(),
        })
    }
    pub fn stats(&self) -> JournalStats {
        JournalStats {
            version: self.disk_version,
            records: self.state.records.len(),
            file_bytes: self.file_bytes,
            element_blobs: self.element_blob_count,
            section_blobs: self.section_blob_count,
            state_roots: self.state_root_count,
        }
    }
    pub fn reconcile(
        &self,
        identity: &OperationIdentity,
        bound_project_id: &str,
        current: &Project,
    ) -> Result<RecoveryMatch, String> {
        if identity.project_id != bound_project_id {
            return Err("PROJECT_MISMATCH".into());
        }
        let record = self.get(identity)?.ok_or("OPERATION_NOT_FOUND")?;
        // get()/load validation still verifies the complete persisted hashes.
        // A saved read-only receipt does not change this operation's model effect.
        Ok(if current.same_model_state(&record.after_image) {
            RecoveryMatch::AfterImage
        } else if (if matches!(record.phase, Phase::UndoIntent | Phase::Undone) {
            record.undo_image()
        } else {
            record.before_image.clone()
        })
        .is_some_and(|before| current.same_model_state(&before))
            || (record.before_image.is_none()
                && !record.undo_preserves_design_history
                && project_hash(current)? == record.before_hash)
        {
            RecoveryMatch::BeforeImage
        } else {
            RecoveryMatch::Conflict
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
}
