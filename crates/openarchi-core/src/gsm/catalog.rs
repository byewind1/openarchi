//! Read-only library admission shared by desktop and IPC workers. It never owns
//! a project or modifies a source library. A successful parse is not compatibility.
use super::{
    instance::{Bundle, Instance},
    source,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Inspect {
    /// Explicit file or folder. Folders are searched recursively without symlinks.
    pub path: PathBuf,
    pub converter: PathBuf,
    pub converter_sha256: String,
    /// Explicit refresh replaces the installed snapshot only after a successful read.
    #[serde(default)]
    pub refresh: bool,
    /// Additional explicit files/folders used only to resolve library macros.
    #[serde(default)]
    pub dependency_roots: Vec<PathBuf>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
    /// Return the immutable model input only for a compatible entry.
    #[serde(default)]
    pub include_instance: bool,
}
fn default_limit() -> usize {
    20
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub instance: Option<Instance>,
    pub error: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub parameter_rules: BTreeMap<String, super::ParameterRule>,
}
impl Entry {
    /// Missing parse metadata remains unknown; names do not identify macros.
    pub fn placeable(&self) -> Option<bool> {
        self.instance
            .as_ref()
            .map(|i| i.bundle.definition().placeable)
    }
    pub fn is_auxiliary(&self) -> bool {
        self.placeable() == Some(false)
    }
    pub fn entry_kind(&self) -> &'static str {
        match self.placeable() {
            Some(true) => "object",
            Some(false) => "auxiliary_macro",
            None => "unknown",
        }
    }
    pub fn can_insert(&self) -> bool {
        self.placeable() == Some(true) && self.error.is_none()
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResidentHistory {
    #[serde(default)]
    pub order: Vec<PathBuf>,
    #[serde(default)]
    pub origins: BTreeMap<PathBuf, Vec<PathBuf>>,
}
impl ResidentHistory {
    pub fn is_empty(&self) -> bool {
        self.order.is_empty() && self.origins.is_empty()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Catalogue {
    pub source: PathBuf,
    pub entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "ResidentHistory::is_empty")]
    pub resident: ResidentHistory,
}
pub const RESIDENT_LIBRARY_LIMIT: usize = 8;
fn entry_origin(entry: &Entry) -> PathBuf {
    entry
        .instance
        .as_ref()
        .map(|instance| {
            let source = instance.bundle.source();
            source
                .container
                .as_ref()
                .map(|container| container.path.clone())
                .unwrap_or_else(|| source.path.clone())
        })
        .unwrap_or_else(|| entry.path.clone())
}
/// Merge one admitted library catalogue into the host's bounded resident set.
/// Oldest libraries are evicted beyond [`RESIDENT_LIBRARY_LIMIT`]; refreshing an
/// existing source moves it to the most-recent end. Entries retain honest source
/// paths and immutable bundle identities so cross-package definition_id
/// resolution works without re-reading disk or silently rebinding names.
pub fn merge_resident(
    existing: Option<Arc<Catalogue>>,
    incoming: Arc<Catalogue>,
) -> Arc<Catalogue> {
    let key = incoming.source.clone();
    let mut history = existing
        .as_ref()
        .map(|catalogue| catalogue.resident.clone())
        .unwrap_or_default();
    let mut entries = existing
        .as_ref()
        .map(|catalogue| catalogue.entries.clone())
        .unwrap_or_default();
    if let Some(old) = existing.as_ref()
        && history.order.is_empty()
        && !entries.is_empty()
    {
        let origins = entries.iter().map(entry_origin).collect::<Vec<_>>();
        history.order.push(old.source.clone());
        history.origins.insert(old.source.clone(), origins);
    }
    let incoming_origins = incoming
        .entries
        .iter()
        .map(entry_origin)
        .collect::<Vec<_>>();
    let incoming_origin_set: BTreeSet<PathBuf> = incoming_origins.iter().cloned().collect();
    if let Some(old_origins) = history.origins.remove(&key) {
        let old_set: BTreeSet<PathBuf> = old_origins.into_iter().collect();
        entries.retain(|entry| !old_set.contains(&entry_origin(entry)));
    }
    entries.retain(|entry| {
        let origin = entry_origin(entry);
        !incoming_origin_set.contains(&origin)
            && !incoming.entries.iter().any(|item| item.path == entry.path)
    });
    history.order.retain(|source| source != &key);
    history.order.push(key.clone());
    let mut stored_origins: BTreeSet<PathBuf> = incoming_origin_set;
    stored_origins.insert(key.clone());
    history
        .origins
        .insert(key.clone(), stored_origins.into_iter().collect());
    entries.extend(incoming.entries.iter().cloned());
    while history.order.len() > RESIDENT_LIBRARY_LIMIT {
        let oldest = history.order.remove(0);
        let mut removed: BTreeSet<PathBuf> = history
            .origins
            .remove(&oldest)
            .unwrap_or_default()
            .into_iter()
            .collect();
        removed.insert(oldest);
        entries.retain(|entry| !removed.contains(&entry_origin(entry)));
    }
    Arc::new(Catalogue {
        source: key,
        entries,
        resident: history,
    })
}
pub type SharedCatalogue = Arc<std::sync::Mutex<Option<Arc<Catalogue>>>>;
#[derive(Clone, Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    #[serde(default)]
    pub search: String,
    pub definition_id: Option<String>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub include_parameters: bool,
    #[serde(default)]
    pub include_instance: bool,
    #[serde(default)]
    pub parameter_offset: usize,
    #[serde(default = "parameter_limit")]
    pub parameter_limit: usize,
    /// Optional instance summary projection used with include_instance=true to
    /// avoid oversized full-bundle output. Empty preserves the legacy full instance.
    #[serde(default)]
    pub fields: Vec<String>,
}
fn parameter_limit() -> usize {
    32
}
pub const QUERY_INSTANCE_FIELDS: [&str; 13] = [
    "definition_id",
    "reference_input",
    "name",
    "main_guid",
    "version",
    "parameters",
    "material_bindings",
    "position",
    "rotation_degrees",
    "bottom_offset",
    "random_seed",
    "source",
    "source_path",
];
fn instance_summary(instance: &Instance, fields: &[String]) -> Result<serde_json::Value, String> {
    let definition = instance.bundle.definition();
    let mut summary = serde_json::Map::new();
    for field in fields {
        let value = match field.as_str() {
            "definition_id" => serde_json::json!(instance.bundle.identity()),
            "reference_input" => serde_json::json!(instance.reference_input()),
            "name" => serde_json::json!(definition.name),
            "main_guid" => serde_json::json!(definition.main_guid),
            "version" => serde_json::json!(definition.version),
            "parameters" => serde_json::json!(instance.parameters),
            "material_bindings" => serde_json::json!(instance.material_bindings),
            "position" => serde_json::json!(instance.position),
            "rotation_degrees" => serde_json::json!(instance.rotation_degrees),
            "bottom_offset" => serde_json::json!(instance.bottom_offset),
            "random_seed" => serde_json::json!(instance.random_seed),
            "source" => serde_json::json!(instance.bundle.source()),
            "source_path" => serde_json::json!(instance.bundle.source().location()),
            _ => {
                return Err(format!(
                    "INVALID_GSM_FIELDS: unknown instance field {field:?}; allowed: {}",
                    QUERY_INSTANCE_FIELDS.join(", ")
                ));
            }
        };
        summary.insert(field.clone(), value);
    }
    Ok(serde_json::Value::Object(summary))
}
pub fn query(catalogue: &Catalogue, request: &Query) -> Result<serde_json::Value, String> {
    if !(1..=50).contains(&request.limit)
        || !(1..=128).contains(&request.parameter_limit)
        || ((request.include_instance || request.include_parameters) && request.limit != 1)
    {
        return Err("INVALID_GSM_PAGE: parameters/instance require limit=1".into());
    }
    if !request.fields.is_empty() && !request.include_instance {
        return Err(
            "GSM_FIELDS_REQUIRE_INSTANCE: fields trimming requires include_instance=true".into(),
        );
    }
    for field in &request.fields {
        if !QUERY_INSTANCE_FIELDS.contains(&field.as_str()) {
            return Err(format!(
                "INVALID_GSM_FIELDS: unknown instance field {field:?}; allowed: {}",
                QUERY_INSTANCE_FIELDS.join(", ")
            ));
        }
    }
    let found = catalogue
        .entries
        .iter()
        .filter(|e| {
            e.name
                .to_lowercase()
                .contains(&request.search.to_lowercase())
                && request.definition_id.as_ref().is_none_or(|id| {
                    e.instance
                        .as_ref()
                        .is_some_and(|i| i.bundle.identity() == id)
                })
        })
        .collect::<Vec<_>>();
    if request.offset > found.len() {
        return Err("INVALID_GSM_PAGE".into());
    }
    let end = (request.offset + request.limit).min(found.len());
    let mut entries = Vec::new();
    for e in &found[request.offset..end] {
        let definition = e.instance.as_ref().map(|i| i.bundle.definition());
        let parameters = definition.map(|d| d.parameters.as_slice()).unwrap_or(&[]);
        if request.include_parameters && request.parameter_offset > parameters.len() {
            return Err("INVALID_GSM_PARAMETER_PAGE".into());
        }
        let parameter_end = request
            .parameter_offset
            .saturating_add(request.parameter_limit)
            .min(parameters.len());
        let instance = if request.include_instance && e.can_insert() {
            let value = e
                .instance
                .as_ref()
                .ok_or_else(|| "INVALID_GSM_ENTRY: instance missing".to_owned())?;
            if request.fields.is_empty() {
                Some(serde_json::to_value(value).map_err(|error| error.to_string())?)
            } else {
                Some(instance_summary(value, &request.fields)?)
            }
        } else {
            None
        };
        entries.push(serde_json::json!({"definition_id":e.instance.as_ref().map(|i|i.bundle.identity()),"name":e.name,"path":e.path,"entry_kind":e.entry_kind(),"placeable":e.placeable(),"main_guid":definition.map(|d|&d.main_guid),"compatible":e.error.is_none()&&e.warnings.is_empty(),"can_insert":e.can_insert(),"instance_ref":if e.can_insert(){e.instance.as_ref().map(|i|i.reference_input())}else{None},"warnings":e.warnings,"parameter_rules":e.parameter_rules,"error":e.error,"parameter_count":parameters.len(),"parameters":if request.include_parameters{Some(&parameters[request.parameter_offset..parameter_end])}else{None},"next_parameter_offset":(request.include_parameters&&parameter_end<parameters.len()).then_some(parameter_end),"instance":instance}));
    }
    Ok(
        serde_json::json!({"source":catalogue.source,"total":found.len(),"entries":entries,"next_offset":(end<found.len()).then_some(end)}),
    )
}
#[derive(Serialize)]
pub struct Installation {
    pub root: PathBuf,
    pub libraries: Vec<PathBuf>,
    pub converter: PathBuf,
    pub converter_sha256: String,
    pub shared_dependencies: Vec<PathBuf>,
}

pub fn response(request: &Inspect, catalogue: &Catalogue) -> Result<serde_json::Value, String> {
    if !(1..=50).contains(&request.limit) || request.offset > catalogue.entries.len() {
        return Err("INVALID_GSM_PAGE".into());
    }
    let end = (request.offset + request.limit).min(catalogue.entries.len());
    let entries=catalogue.entries[request.offset..end].iter().map(|e| {
        let definition=e.instance.as_ref().map(|i|i.bundle.definition());
        serde_json::json!({"definition_id":e.instance.as_ref().map(|i|i.bundle.identity()),"name":e.name,"path":e.path,"entry_kind":e.entry_kind(),"placeable":e.placeable(),"error":e.error,"compatible":e.error.is_none()&&e.warnings.is_empty(),"can_insert":e.can_insert(),"instance_ref":if e.can_insert(){e.instance.as_ref().map(|i|i.reference_input())}else{None},"warnings":e.warnings,"parameter_rules":e.parameter_rules,"main_guid":definition.map(|d|&d.main_guid),"parameter_count":definition.map_or(0,|d|d.parameters.len()),"parameters":if request.include_instance{definition.map(|d|&d.parameters)}else{None},"instance":if request.include_instance&&e.can_insert(){e.instance.as_ref()}else{None}})
    }).collect::<Vec<_>>();
    Ok(
        serde_json::json!({"source":catalogue.source,"total":catalogue.entries.len(),"entries":entries,"next_offset":(end<catalogue.entries.len()).then_some(end)}),
    )
}

/// Known installation locations only. Invoked by an explicit Detect action.
pub fn detect() -> Result<Vec<Installation>, String> {
    let root = Path::new("/Applications/GRAPHISOFT");
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut result = Vec::new();
    for item in std::fs::read_dir(root)
        .map_err(|e| e.to_string())?
        .take(128)
    {
        let item = item.map_err(|e| e.to_string())?;
        if !item.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if !name.starts_with("Archicad ") {
            continue;
        }
        let converter = item.path().join(format!(
            "{name}.app/Contents/MacOS/LP_XMLConverter.app/Contents/MacOS/LP_XMLConverter"
        ));
        if !converter.is_file() {
            continue;
        }
        let libraries = [
            "Archicad Library Packages",
            "Archicad Library 29",
            "Archicad Library 28",
        ]
        .into_iter()
        .map(|n| item.path().join(n))
        .filter(|p| p.is_dir())
        .collect();
        result.push(Installation {
            root: item.path(),
            libraries,
            converter_sha256: source::file_hash(&converter, 512 * 1024 * 1024)?,
            converter,
            shared_dependencies: [
                item.path().join("BuiltInLibraryParts.libpack"),
                item.path()
                    .join("Archicad Library Packages/Essential Library.libpack"),
                item.path()
                    .join("Archicad Library Packages/Object Macros.libpack"),
                item.path()
                    .join("Archicad Library Packages/Furniture Macros.libpack"),
            ]
            .into_iter()
            .filter(|p| p.is_file())
            .collect(),
        });
    }
    Ok(result)
}
pub(super) fn files(path: &Path, result: &mut Vec<PathBuf>, depth: usize) -> Result<(), String> {
    if depth > 16 {
        return Err("GSM_FOLDER_DEPTH_LIMIT".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("GSM_SOURCE_SYMLINK_UNSUPPORTED".into());
    }
    if meta.is_file() {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ["gsm", "lcf", "libpack"].contains(&ext.as_str()) {
            result.push(path.to_owned());
        }
        return Ok(());
    }
    for (n, item) in std::fs::read_dir(path)
        .map_err(|e| e.to_string())?
        .enumerate()
    {
        if n >= 4096 || result.len() >= 4096 {
            return Err("GSM_CATALOGUE_LIMIT".into());
        }
        let item = item.map_err(|e| e.to_string())?;
        if item.file_type().map_err(|e| e.to_string())?.is_symlink() {
            continue;
        }
        files(&item.path(), result, depth + 1)?;
    }
    Ok(())
}
pub fn list_installed() -> Result<Vec<Registration>, String> {
    super::catalog_cache::list_installed()
}
pub fn inspect(request: &Inspect, cancelled: &AtomicBool) -> Result<Catalogue, String> {
    if !request.refresh
        && let Some(c) = super::catalog_cache::installed(request, cancelled)?
    {
        return Ok(c);
    }
    let original = request;
    let request = normalized_request(request)?;
    let root = crate::platform::config_dir().map(|p| p.join("cache/gsm-admission-v1"));
    let catalogue = super::catalog_cache::inspect(&request, cancelled, root.as_deref())?;
    // A refresh failure must leave the last usable installed snapshot intact.
    if catalogue.entries.iter().all(|e| e.instance.is_some())
        || (catalogue.entries.iter().any(|e| e.instance.is_some())
            && super::catalog_cache::installed(original, cancelled)?.is_none())
    {
        super::catalog_cache::install(original, &catalogue)?;
    }
    Ok(catalogue)
}
pub fn restore_cached(
    request: &Inspect,
    cancelled: &AtomicBool,
) -> Result<Option<Catalogue>, String> {
    if let Some(c) = super::catalog_cache::installed(request, cancelled)? {
        return Ok(Some(c));
    }
    let request = normalized_request(request)?;
    let root = crate::platform::config_dir().map(|p| p.join("cache/gsm-admission-v1"));
    let catalogue = super::catalog_cache::cached(&request, cancelled, root.as_deref())?;
    if let Some(c) = &catalogue {
        super::catalog_cache::install(&request, c)?;
    }
    Ok(catalogue)
}
fn normalized_request(request: &Inspect) -> Result<Inspect, String> {
    if request.dependency_roots.len() > 32 {
        return Err("GSM_DEPENDENCY_ROOT_LIMIT".into());
    }
    for path in std::iter::once(&request.path).chain(request.dependency_roots.iter()) {
        if std::fs::symlink_metadata(path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("GSM_SOURCE_SYMLINK_UNSUPPORTED".into());
        }
    }
    let mut normalized = request.clone();
    normalized.path = request.path.canonicalize().map_err(|e| e.to_string())?;
    normalized.converter = request
        .converter
        .canonicalize()
        .map_err(|e| e.to_string())?;
    normalized.dependency_roots = request
        .dependency_roots
        .iter()
        .map(|p| p.canonicalize().map_err(|e| e.to_string()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(normalized)
}
pub(super) fn inspect_uncached(
    request: &Inspect,
    cancelled: &AtomicBool,
) -> Result<Catalogue, String> {
    let mut paths = Vec::new();
    files(&request.path, &mut paths, 0)?;
    let primary_paths = paths
        .iter()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    if request.dependency_roots.len() > 32 {
        return Err("GSM_DEPENDENCY_ROOT_LIMIT".into());
    }
    for dependency in &request.dependency_roots {
        files(dependency, &mut paths, 0)?;
    }
    paths.sort();
    paths.dedup();
    if paths.is_empty() {
        return Err("NO_GSM_LIBRARY_FILES".into());
    }
    let root = crate::runtime_temp::runtime_dir("gsm");
    let mut parsed = Vec::new();
    let mut entries = Vec::new();
    let mut sources = Vec::new();
    let mut queue = std::collections::VecDeque::new();
    for path in paths {
        let primary = primary_paths.contains(&path);
        queue.push_back((path, None::<source::ContainerIdentity>, 0, primary));
    }
    let mut containers = 0;
    while let Some((path, origin, depth, primary)) = queue.pop_front() {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        if path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("gsm"))
        {
            sources.push((path, origin, primary));
            continue;
        }
        if depth >= 4 || containers >= 64 {
            return Err("GSM_CONTAINER_LIMIT".into());
        }
        let work = root.join(format!("package-{containers}"));
        containers += 1;
        match source::extract_package(
            &path,
            &request.converter,
            &request.converter_sha256,
            &work,
            cancelled,
        ) {
            Ok((output, hash)) => {
                let origin = origin.unwrap_or(source::ContainerIdentity {
                    path: path.clone(),
                    sha256: hash,
                    member: PathBuf::new(),
                });
                let mut members = Vec::new();
                files(&output, &mut members, 0)?;
                for member in members {
                    let mut identity = origin.clone();
                    identity.member = identity
                        .member
                        .join(member.strip_prefix(&output).map_err(|e| e.to_string())?);
                    queue.push_back((member, Some(identity), depth + 1, primary));
                }
            }
            Err(error) => entries.push(Entry {
                name: path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path,
                instance: None,
                error: Some(error),
                warnings: Vec::new(),
                parameter_rules: BTreeMap::new(),
            }),
        }
        if sources.len() + queue.len() > 4096 {
            return Err("GSM_CATALOGUE_LIMIT".into());
        }
    }
    if sources.is_empty() && entries.is_empty() {
        return Err("NO_GSM_LIBRARY_FILES".into());
    }
    let mut output_bytes = 0u64;
    for (i, (path, container, primary)) in sources.into_iter().enumerate() {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match source::load_gsm(
            &path,
            &request.converter,
            &request.converter_sha256,
            &root.join(i.to_string()),
            cancelled,
        ) {
            Ok((d, mut s)) => {
                output_bytes += std::fs::metadata(root.join(i.to_string()).join("definition.xml"))
                    .map_err(|e| e.to_string())?
                    .len();
                if output_bytes > 512 * 1024 * 1024 {
                    return Err("GSM_LIBRARY_OUTPUT_LIMIT".into());
                }
                s.container = container;
                s.path = s.location();
                parsed.push((s.path.clone(), d, s, primary));
            }
            Err(error) => entries.push(Entry {
                path,
                name,
                instance: None,
                error: Some(error),
                warnings: Vec::new(),
                parameter_rules: BTreeMap::new(),
            }),
        }
    }
    // Keep homonyms until the caller's native identity resolves them. Equal
    // names alone never collapse two different library definitions.
    let mut macros = super::Library::new();
    for (_, d, _, _) in &parsed {
        macros
            .entry(format!("{}:{}", d.main_guid, d.xml_sha256))
            .or_insert_with(|| d.clone());
    }
    for (path, d, s, primary) in parsed {
        if !primary {
            continue;
        }
        let name = d.name.clone();
        let mut dependencies = super::Library::new();
        let mut pending = d
            .macros
            .iter()
            .map(|m| (&d, m.name.as_str()))
            .collect::<Vec<_>>();
        while let Some((caller, macro_name)) = pending.pop() {
            let candidates = match super::eval::resolve_macro(&macros, caller, macro_name) {
                Ok(child) => vec![child],
                Err(_) => macros
                    .values()
                    .filter(|c| c.name.eq_ignore_ascii_case(macro_name))
                    .collect(),
            };
            for child in candidates {
                let key = format!("{}:{}", child.main_guid, child.xml_sha256);
                if dependencies.contains_key(&key) {
                    continue;
                }
                pending.extend(child.macros.iter().map(|m| (child, m.name.as_str())));
                dependencies.insert(key, child.clone());
            }
        }
        let bundle = Arc::new(Bundle::new(d, dependencies, s)?);
        let instance = Instance {
            material_bindings: Default::default(),
            random_seed: 0,
            bundle,
            parameters: BTreeMap::new(),
            position: crate::model::Point::new(0., 0.),
            rotation_degrees: 0.,
            bottom_offset: 0.,
        };
        let (error, warnings, parameter_rules) = match instance.evaluate() {
            Ok(result) => (None, result.warnings, result.parameter_rules),
            Err(e) => (Some(e), Vec::new(), BTreeMap::new()),
        };
        entries.push(Entry {
            path,
            name,
            instance: Some(instance),
            error,
            warnings,
            parameter_rules,
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Catalogue {
        source: request.path.clone(),
        entries,
        resident: Default::default(),
    })
}

/// User-selected source locations are authored project settings. This contains
/// no copied assets, evaluated geometry, or mutable catalogue state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Registration {
    pub path: PathBuf,
    pub converter: PathBuf,
    pub converter_sha256: String,
    #[serde(default)]
    pub dependency_roots: Vec<PathBuf>,
}
pub fn validate_registrations(sources: &[Registration]) -> Result<(), String> {
    if sources.len() > 32 {
        return Err("GSM_SOURCE_LIMIT".into());
    }
    let mut seen = std::collections::BTreeSet::new();
    for s in sources {
        if !s.path.is_absolute()
            || !s.converter.is_absolute()
            || s.path.as_os_str().len() > 4096
            || s.converter.as_os_str().len() > 4096
            || s.converter_sha256.len() != 64
            || !s.converter_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || s.dependency_roots.len() > 32
            || s.dependency_roots
                .iter()
                .any(|p| !p.is_absolute() || p.as_os_str().len() > 4096)
            || !seen.insert(&s.path)
        {
            return Err("GSM_INVALID_SOURCE_REGISTRATION".into());
        }
    }
    Ok(())
}
impl From<&Inspect> for Registration {
    fn from(s: &Inspect) -> Self {
        Self {
            path: s.path.clone(),
            converter: s.converter.clone(),
            converter_sha256: s.converter_sha256.clone(),
            dependency_roots: s.dependency_roots.clone(),
        }
    }
}
impl Registration {
    pub fn inspect(&self) -> Inspect {
        Inspect {
            path: self.path.clone(),
            converter: self.converter.clone(),
            converter_sha256: self.converter_sha256.clone(),
            dependency_roots: self.dependency_roots.clone(),
            offset: 0,
            limit: 20,
            include_instance: false,
            refresh: false,
        }
    }
}

/// Restore immutable local definitions only; never inspect source packages.
/// A damaged library is reported while other valid libraries remain usable.
pub fn restore_installed(cancelled: &AtomicBool) -> Result<(Catalogue, Vec<String>), String> {
    let mut catalogue = Catalogue {
        source: PathBuf::from("OA installed libraries"),
        entries: Vec::new(),
        resident: Default::default(),
    };
    let mut errors = Vec::new();
    for source in list_installed()? {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        match super::catalog_cache::installed(&source.inspect(), cancelled) {
            Ok(Some(value)) => catalogue.entries.extend(value.entries),
            Ok(None) => errors.push(format!(
                "{}: GSM_INSTALLED_LIBRARY_MISSING",
                source.path.display()
            )),
            Err(e) => errors.push(format!("{}: {e}", source.path.display())),
        }
    }
    Ok((catalogue, errors))
}

// ---------------------------------------------------------------------------
// Native HSF catalogue (no converter, no Archicad installation required)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HsfInspect {
    /// A single HSF object folder or a library root of HSF object folders.
    pub path: PathBuf,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
    #[serde(default)]
    pub include_instance: bool,
}

/// Build a read-only catalogue directly from native HSF folders. This mirrors
/// `inspect_uncached` entry semantics without any converter or extraction step.
pub fn inspect_hsf(request: &HsfInspect, cancelled: &AtomicBool) -> Result<Catalogue, String> {
    if !(1..=50).contains(&request.limit) || request.offset > 4096 {
        return Err("INVALID_GSM_PAGE".into());
    }
    let objects = source::discover_hsf_objects(&request.path)?;
    let mut entries = Vec::new();
    for dir in objects {
        if cancelled.load(std::sync::atomic::Ordering::Acquire) {
            return Err("GSM_CANCELLED".into());
        }
        let name = dir
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match source::load_hsf_object(&dir) {
            Ok(object) => {
                let mut instance = None;
                let mut error = None;
                let mut warnings = Vec::new();
                let mut parameter_rules = BTreeMap::new();
                match Bundle::new(
                    object.definition.clone(),
                    super::Library::new(),
                    object.identity.clone(),
                ) {
                    Ok(bundle) => {
                        let candidate = Instance {
                            bundle: Arc::new(bundle),
                            material_bindings: Default::default(),
                            random_seed: 0,
                            parameters: BTreeMap::new(),
                            position: crate::model::Point::new(0., 0.),
                            rotation_degrees: 0.,
                            bottom_offset: 0.,
                        };
                        match candidate.evaluate() {
                            Ok(result) => {
                                warnings = result.warnings;
                                parameter_rules = result.parameter_rules;
                            }
                            Err(e) => error = Some(e),
                        }
                        instance = Some(candidate);
                    }
                    Err(e) => error = Some(e),
                }
                entries.push(Entry {
                    path: object.path,
                    name,
                    instance,
                    error,
                    warnings,
                    parameter_rules,
                });
            }
            Err(error) => entries.push(Entry {
                path: dir,
                name,
                instance: None,
                error: Some(error),
                warnings: Vec::new(),
                parameter_rules: BTreeMap::new(),
            }),
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Catalogue {
        source: request.path.clone(),
        entries,
        resident: Default::default(),
    })
}
