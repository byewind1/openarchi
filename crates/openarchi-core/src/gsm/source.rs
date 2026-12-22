//! Explicit file adapter. Call on a worker, never during mouse/viewport repaint.
//! Uses a caller-selected, hash-pinned converter; does not launch Archicad.
use super::{Definition, parse_xml};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
static CONVERSIONS_STARTED: AtomicU64 = AtomicU64::new(0);
static EXTRACTIONS_STARTED: AtomicU64 = AtomicU64::new(0);
/// In-memory process diagnostics only; never project state or a disk log.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Activity {
    pub conversions_started: u64,
    pub extractions_started: u64,
}
pub fn activity() -> Activity {
    Activity {
        conversions_started: CONVERSIONS_STARTED.load(Ordering::Relaxed),
        extractions_started: EXTRACTIONS_STARTED.load(Ordering::Relaxed),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SourceIdentity {
    pub path: PathBuf,
    pub sha256: String,
    pub converter_path: PathBuf,
    pub converter_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<ContainerIdentity>,
}
impl SourceIdentity {
    /// Container members have a stable virtual location. Extraction workspace
    /// names are never part of a library object's persistent identity.
    pub fn location(&self) -> PathBuf {
        self.container
            .as_ref()
            .map(|c| c.path.join(&c.member))
            .unwrap_or_else(|| self.path.clone())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ContainerIdentity {
    pub path: PathBuf,
    pub sha256: String,
    pub member: PathBuf,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryCandidate {
    pub path: PathBuf,
    pub kind: String,
    pub bytes: u64,
}

/// Enumerate this explicitly selected folder only. No disk-wide search, unpack,
/// source mutation or per-file content hashing takes place during discovery.
pub fn discover_folder(folder: &Path) -> Result<Vec<LibraryCandidate>, String> {
    let mut result = Vec::new();
    for (count, entry) in fs::read_dir(folder).map_err(|e| e.to_string())?.enumerate() {
        if count >= 4096 {
            return Err("GSM_CATALOGUE_LIMIT".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        if result.len() >= 4096 {
            return Err("GSM_CATALOGUE_LIMIT".into());
        }
        let ty = entry.file_type().map_err(|e| e.to_string())?;
        if !ty.is_file() {
            continue;
        }
        let path = entry.path();
        let kind = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !["gsm", "lcf", "libpack"].contains(&kind.as_str()) {
            continue;
        }
        result.push(LibraryCandidate {
            path,
            kind,
            bytes: entry.metadata().map_err(|e| e.to_string())?.len(),
        });
    }
    result.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(result)
}

/// Inspection does not grant executable permission or prove format support.
pub fn file_hash(path: &Path, max_bytes: u64) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > max_bytes {
        return Err("GSM_FILE_SIZE_LIMIT".into());
    }
    let mut h = Sha256::new();
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > max_bytes {
            return Err("GSM_FILE_SIZE_LIMIT".into());
        }
        h.update(&buffer[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

pub fn load_gsm(
    path: &Path,
    converter: &Path,
    expected_converter_sha256: &str,
    new_work_directory: &Path,
    cancelled: &AtomicBool,
) -> Result<(Definition, SourceIdentity), String> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("gsm"))
    {
        return Err("EXPECTED_GSM_FILE".into());
    }
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let converter = converter.canonicalize().map_err(|e| e.to_string())?;
    let source_hash = file_hash(&path, 64 * 1024 * 1024)?;
    let converter_hash = file_hash(&converter, 512 * 1024 * 1024)?;
    if expected_converter_sha256 != converter_hash {
        return Err("GSM_CONVERTER_IDENTITY_CHANGED".into());
    }
    if cancelled.load(Ordering::Acquire) {
        return Err("GSM_CANCELLED".into());
    }
    // Exclusive directory prevents clobbering another request or existing cache.
    fs::create_dir(new_work_directory).map_err(|e| format!("GSM_WORK_DIRECTORY_NOT_NEW: {e}"))?;
    let work = new_work_directory
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let identity = SourceIdentity {
        path: path.clone(),
        sha256: source_hash.clone(),
        converter_path: converter.clone(),
        converter_sha256: converter_hash.clone(),
        container: None,
    };
    fs::write(
        work.join("source-identity.json"),
        serde_json::to_vec_pretty(&identity).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let xml = work.join("definition.xml");
    let stdout = work.join("converter.stdout");
    let stderr = work.join("converter.stderr");
    let mut child = Command::new(&converter)
        .arg("libpart2xml")
        .arg(&path)
        .arg(&xml)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&stdout).map_err(|e| e.to_string())?)
        .stderr(fs::File::create(&stderr).map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("GSM_CONVERTER_START_FAILED: {e}"))?;
    CONVERSIONS_STARTED.fetch_add(1, Ordering::Relaxed);
    let start = Instant::now();
    let status = loop {
        let overflow = [
            (&xml, 32 * 1024 * 1024),
            (&stdout, 1024 * 1024),
            (&stderr, 1024 * 1024),
        ]
        .iter()
        .any(|(p, cap)| fs::metadata(p).is_ok_and(|m| m.len() > *cap));
        let error = if cancelled.load(Ordering::Acquire) {
            Some("GSM_CANCELLED")
        } else if start.elapsed() > Duration::from_secs(45) {
            Some("GSM_CONVERTER_TIMEOUT")
        } else if overflow {
            Some("GSM_CONVERTER_OUTPUT_LIMIT")
        } else {
            None
        };
        if let Some(error) = error {
            let _ = child.kill();
            child
                .wait()
                .map_err(|e| format!("GSM_HELPER_CLEANUP_UNKNOWN: {e}"))?;
            return Err(error.into());
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("GSM_HELPER_WAIT_FAILED: {e}"));
            }
        }
    };
    if file_hash(&path, 64 * 1024 * 1024)? != source_hash {
        return Err("GSM_SOURCE_CHANGED_DURING_READ".into());
    }
    if file_hash(&converter, 512 * 1024 * 1024)? != converter_hash {
        return Err("GSM_CONVERTER_CHANGED_DURING_READ".into());
    }
    if !status.success() {
        return Err(format!(
            "GSM_CONVERSION_FAILED: exit={:?}; inspect worker diagnostics",
            status.code()
        ));
    }
    if fs::metadata(&xml).map_err(|e| e.to_string())?.len() > 32 * 1024 * 1024 {
        return Err("GSM_XML_SIZE_LIMIT".into());
    }
    let xml = fs::read_to_string(xml).map_err(|e| e.to_string())?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("GSM_NAME_NOT_UNICODE")?;
    Ok((parse_xml(name, &xml)?, identity))
}

/// Extracts only into an exclusive, local workspace through the selected tool.
/// No Archicad launch or source writes. Keep the receipt for diagnostic recovery.
pub fn extract_package(
    path: &Path,
    converter: &Path,
    hash: &str,
    work: &Path,
    cancelled: &AtomicBool,
) -> Result<(PathBuf, String), String> {
    let kind = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let command = match kind.as_str() {
        "libpack" => "extractpackage",
        "lcf" => "extractcontainer",
        _ => return Err("UNSUPPORTED_LIBRARY_CONTAINER".into()),
    };
    if file_hash(converter, 512 * 1024 * 1024)? != hash {
        return Err("GSM_CONVERTER_IDENTITY_CHANGED".into());
    }
    let before = file_hash(path, 1024 * 1024 * 1024)?;
    fs::create_dir(work).map_err(|e| e.to_string())?;
    let output = work.join("members");
    let log = work.join("extract.log");
    let mut child = Command::new(converter)
        .arg(command)
        .arg(path)
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&log).map_err(|e| e.to_string())?)
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    EXTRACTIONS_STARTED.fetch_add(1, Ordering::Relaxed);
    let start = Instant::now();
    let status = loop {
        if cancelled.load(Ordering::Acquire)
            || start.elapsed() > Duration::from_secs(45)
            || fs::metadata(&log).is_ok_and(|m| m.len() > 1024 * 1024)
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if cancelled.load(Ordering::Acquire) {
                "GSM_CANCELLED"
            } else {
                "GSM_PACKAGE_TIMEOUT_OR_OUTPUT_LIMIT"
            }
            .into());
        }
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    if file_hash(path, 1024 * 1024 * 1024)? != before
        || file_hash(converter, 512 * 1024 * 1024)? != hash
    {
        return Err("GSM_EXTRACTION_SOURCE_CHANGED".into());
    }
    if !status.success() {
        return Err("GSM_PACKAGE_EXTRACTION_FAILED".into());
    }
    Ok((output, before))
}

// ---------------------------------------------------------------------------
// Native HSF folder reader (zero external converter, zero dependency)
// ---------------------------------------------------------------------------
//
// A standard HSF object is a plain folder:
//   paramlist.xml
//   libpartdata.xml   (optional)
//   ancestry.xml      (optional)
//   calledmacros.xml  (optional)
//   scripts/{1d,2d,3d,vl}.gdl (plus optional ui/pr)
//
// This reader strips UTF-8 BOMs, hashes the canonical file set, and builds the
// existing `Definition` so every downstream consumer (evaluation, catalogue,
// placement) is unchanged. It never launches a converter and never writes to
// the source folder.

pub const HSF_SCRIPT_FILES: [(&str, &str); 6] = [
    ("scripts/1d.gdl", "Script_1D"),
    ("scripts/2d.gdl", "Script_2D"),
    ("scripts/3d.gdl", "Script_3D"),
    ("scripts/vl.gdl", "Script_VL"),
    ("scripts/ui.gdl", "Script_UI"),
    ("scripts/pr.gdl", "Script_PR"),
];

/// One natively-read HSF object: the frozen definition, its content identity,
/// and the files it was built from (audit only; never copied into a project).
#[derive(Clone, Debug)]
pub struct HsfObject {
    pub path: PathBuf,
    pub definition: Definition,
    pub identity: SourceIdentity,
    pub assets: Vec<PathBuf>,
}

/// Strip a leading UTF-8 BOM, which the OpenBrep HSF samples carry on every
/// XML and GDL file.
pub fn strip_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// A standard HSF object folder: `paramlist.xml` plus a `scripts/` directory.
pub fn is_hsf_object_dir(path: &Path) -> bool {
    path.is_dir() && path.join("paramlist.xml").is_file() && path.join("scripts").is_dir()
}

/// Accept a single object folder or a library root whose immediate children are
/// HSF object folders. Symlinks and deeper nesting are deliberately rejected so
/// discovery stays explicit and bounded.
pub fn discover_hsf_objects(root: &Path) -> Result<Vec<PathBuf>, String> {
    if is_hsf_object_dir(root) {
        return Ok(vec![root.to_owned()]);
    }
    if !root.is_dir() {
        return Err("HSF_ROOT_NOT_A_DIRECTORY".into());
    }
    let mut objects = Vec::new();
    for (count, entry) in fs::read_dir(root).map_err(|e| e.to_string())?.enumerate() {
        if count >= 4096 || objects.len() >= 4096 {
            return Err("HSF_CATALOGUE_LIMIT".into());
        }
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if is_hsf_object_dir(&path) {
            objects.push(path);
        }
    }
    objects.sort();
    if objects.is_empty() {
        return Err("NO_HSF_OBJECTS".into());
    }
    Ok(objects)
}

fn read_text_no_bom(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > 32 * 1024 * 1024 {
        return Err("HSF_FILE_SIZE_LIMIT".into());
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("HSF_NOT_UTF8: {e}"))?;
    Ok(strip_bom(&text).to_owned())
}

/// Canonical file set used for both the content hash and the audit asset list.
fn hsf_files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut files = Vec::new();
    for name in [
        "paramlist.xml",
        "libpartdata.xml",
        "ancestry.xml",
        "calledmacros.xml",
    ] {
        let path = dir.join(name);
        if path.is_file() {
            files.push((
                name.to_string(),
                fs::read(&path).map_err(|e| e.to_string())?,
            ));
        }
    }
    let scripts = dir.join("scripts");
    if scripts.is_dir() {
        let mut names = Vec::new();
        for entry in fs::read_dir(&scripts).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.to_ascii_lowercase().ends_with(".gdl") {
                names.push(name);
            }
        }
        names.sort();
        for name in names {
            let path = scripts.join(&name);
            files.push((
                format!("scripts/{name}"),
                fs::read(&path).map_err(|e| e.to_string())?,
            ));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn hsf_content_hash(files: &[(String, Vec<u8>)]) -> String {
    let mut hasher = Sha256::new();
    for (name, bytes) in files {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(bytes);
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

fn synthetic_guid(hash: &str) -> String {
    let upper = hash.to_ascii_uppercase();
    let hex = if upper.len() >= 32 {
        &upper[..32]
    } else {
        &upper
    };
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn valid_guid(guid: &str) -> bool {
    guid.len() == 36
        && guid.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn parse_hsf_paramlist(xml: &str) -> Result<Vec<super::Parameter>, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("INVALID_HSF_PARAMLIST: {e}"))?;
    let mut parameters = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let numeric = ["Length", "Angle", "RealNum", "Integer", "Boolean"];
    for section in doc.descendants().filter(|n| n.has_tag_name("Parameters")) {
        for p in section.children().filter(|n| n.is_element()) {
            let Some(pname) = p.attribute("Name") else {
                continue;
            };
            if !names.insert(pname.to_ascii_lowercase()) {
                return Err(format!("DUPLICATE_HSF_PARAMETER: {pname}"));
            }
            let text = |tag: &str| {
                p.children()
                    .find(|n| n.has_tag_name(tag))
                    .and_then(|n| n.text())
                    .unwrap_or("")
            };
            let kind = p.tag_name().name().to_owned();
            let raw = text("Value").trim().to_owned();
            let value = if numeric.contains(&kind.as_str()) && !raw.is_empty() {
                let parsed = raw
                    .parse::<f64>()
                    .map_err(|_| format!("INVALID_HSF_PARAMETER_VALUE: {pname}"))?;
                if !parsed.is_finite() {
                    return Err(format!("NONFINITE_HSF_PARAMETER: {pname}"));
                }
                Some(parsed)
            } else {
                None
            };
            let mut flags = Vec::new();
            for child in p.children().filter(|n| n.is_element()) {
                let tag = child.tag_name().name();
                if ["Description", "Value", "ArrayValues", "Dictionary", "Fix"].contains(&tag) {
                    continue;
                }
                if ["Group", "ParGroup", "ParameterGroup"].contains(&tag) {
                    if let Some(label) = child.text() {
                        let label = label.trim().trim_matches('"');
                        if !label.is_empty() {
                            flags.push(format!("group:{label}"));
                        }
                    }
                } else {
                    flags.push(tag.to_owned());
                }
            }
            let array = p
                .children()
                .find(|n| n.has_tag_name("ArrayValues"))
                .map(|n| {
                    let first = n
                        .attribute("FirstDimension")
                        .unwrap_or("0")
                        .parse::<usize>()
                        .map_err(|_| "HSF_ARRAY_DIMENSION")?;
                    let second = n
                        .attribute("SecondDimension")
                        .unwrap_or("0")
                        .parse::<usize>()
                        .map_err(|_| "HSF_ARRAY_DIMENSION")?;
                    let dimensions = if second > 0 {
                        vec![first, second]
                    } else {
                        vec![first]
                    };
                    let cells = n
                        .children()
                        .filter(|n| n.has_tag_name("AVal"))
                        .map(|c| {
                            let row = c
                                .attribute("Row")
                                .unwrap_or("1")
                                .parse::<usize>()
                                .map_err(|_| "HSF_ARRAY_INDEX")?;
                            let col = c
                                .attribute("Column")
                                .unwrap_or("1")
                                .parse::<usize>()
                                .map_err(|_| "HSF_ARRAY_INDEX")?;
                            Ok(super::ParameterCell {
                                indices: if second > 0 {
                                    vec![row, col]
                                } else {
                                    vec![row]
                                },
                                raw_value: c.text().unwrap_or("").to_owned(),
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    Ok::<_, String>(super::ParameterArray { dimensions, cells })
                })
                .transpose()?;
            let dictionary = if kind == "Dictionary" {
                p.children()
                    .find(|n| n.has_tag_name("Value"))
                    .map(|n| super::dictionary_value(n, 0))
                    .transpose()?
            } else {
                None
            };
            parameters.push(super::Parameter {
                name: pname.to_owned(),
                kind,
                description: super::unquote(text("Description")),
                value,
                raw_value: raw,
                flags,
                fixed: p.children().any(|n| n.has_tag_name("Fix")),
                array,
                dictionary,
            });
            if parameters.len() > 4096 {
                return Err("HSF_PARAMETER_LIMIT".into());
            }
        }
    }
    Ok(parameters)
}

fn parse_hsf_meta(
    dir: &Path,
    files: &[(String, Vec<u8>)],
) -> Result<
    (
        Option<String>,
        u32,
        bool,
        Vec<String>,
        Vec<super::MacroReference>,
    ),
    String,
> {
    let find = |name: &str| {
        files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, b)| b.as_slice())
    };
    let mut main_guid = None;
    let mut version = 46u32;
    let mut placeable = true;
    let mut ancestry = Vec::new();
    if let Some(bytes) = find("libpartdata.xml") {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let doc = roxmltree::Document::parse(strip_bom(text))
            .map_err(|e| format!("INVALID_HSF_LIBPARTDATA: {e}"))?;
        let root = doc.root_element();
        if let Some(v) = root
            .attribute("Version")
            .and_then(|v| v.parse::<u32>().ok())
        {
            version = v;
        }
        if let Some(id) = root
            .children()
            .find(|n| n.has_tag_name("Identification"))
            .and_then(|n| n.children().find(|c| c.has_tag_name("MainGUID")))
            .and_then(|n| n.text())
        {
            let id = id.trim().to_ascii_uppercase();
            if valid_guid(&id) {
                main_guid = Some(id);
            }
        }
        if let Some(flag) = root
            .children()
            .find(|n| n.has_tag_name("Identification"))
            .and_then(|n| n.children().find(|c| c.has_tag_name("IsPlaceable")))
            .and_then(|n| n.text())
        {
            placeable = flag.trim().eq_ignore_ascii_case("true");
        }
        if let Some(node) = root.children().find(|n| n.has_tag_name("Ancestry")) {
            ancestry = node
                .children()
                .filter(|n| n.has_tag_name("MainGUID"))
                .filter_map(|n| n.text())
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| valid_guid(s))
                .collect();
        }
    }
    if let Some(bytes) = find("ancestry.xml") {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let doc = roxmltree::Document::parse(strip_bom(text))
            .map_err(|e| format!("INVALID_HSF_ANCESTRY: {e}"))?;
        let found = doc
            .root_element()
            .children()
            .filter(|n| n.has_tag_name("MainGUID"))
            .filter_map(|n| n.text())
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| valid_guid(s))
            .collect::<Vec<_>>();
        if !found.is_empty() {
            ancestry = found;
        }
    }
    let mut macros = Vec::new();
    if let Some(bytes) = find("calledmacros.xml") {
        let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
        let doc = roxmltree::Document::parse(strip_bom(text))
            .map_err(|e| format!("INVALID_HSF_CALLEDMACROS: {e}"))?;
        for node in doc.descendants().filter(|n| n.has_tag_name("Macro")) {
            let name = node
                .children()
                .find(|n| n.has_tag_name("MName"))
                .and_then(|n| n.text())
                .map(|s| super::unquote(s))
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            macros.push(super::MacroReference {
                name,
                main_guid: node
                    .children()
                    .find(|n| n.has_tag_name("MainGUID"))
                    .and_then(|n| n.text())
                    .map(|s| s.trim().to_ascii_uppercase()),
            });
        }
    }
    let _ = dir;
    Ok((main_guid, version, placeable, ancestry, macros))
}

/// Read one native HSF object folder into a frozen `Definition`.
pub fn load_hsf_object(dir: &Path) -> Result<HsfObject, String> {
    if !is_hsf_object_dir(dir) {
        return Err("NOT_AN_HSF_OBJECT".into());
    }
    let files = hsf_files(dir)?;
    if !files.iter().any(|(name, _)| name == "paramlist.xml") {
        return Err("HSF_PARAMLIST_MISSING".into());
    }
    let content_hash = hsf_content_hash(&files);
    let paramlist = files
        .iter()
        .find(|(name, _)| name == "paramlist.xml")
        .map(|(_, bytes)| bytes.as_slice())
        .ok_or("HSF_PARAMLIST_MISSING")?;
    let paramlist = std::str::from_utf8(paramlist).map_err(|e| e.to_string())?;
    let parameters = parse_hsf_paramlist(strip_bom(paramlist))?;
    let (libpart_guid, version, placeable, ancestry, macros) = parse_hsf_meta(dir, &files)?;
    let main_guid = libpart_guid.unwrap_or_else(|| synthetic_guid(&content_hash));
    let mut scripts = std::collections::BTreeMap::new();
    let mut assets = Vec::new();
    for (relative, key) in HSF_SCRIPT_FILES {
        let path = dir.join(relative);
        if path.is_file() {
            scripts.insert(key.to_owned(), read_text_no_bom(&path)?);
            assets.push(path);
        }
    }
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("HSF_NAME_NOT_UNICODE")?
        .to_owned();
    let definition = Definition {
        placeable,
        ancestry,
        name,
        main_guid,
        version,
        parameters,
        macros,
        scripts,
        xml_sha256: content_hash.clone(),
    };
    definition.validate()?;
    let path = dir.canonicalize().map_err(|e| e.to_string())?;
    let identity = SourceIdentity {
        path: path.clone(),
        sha256: content_hash,
        converter_path: PathBuf::from("native-hsf"),
        converter_sha256: "0".repeat(64),
        container: None,
    };
    Ok(HsfObject {
        path,
        definition,
        identity,
        assets,
    })
}

/// Read a single object folder or a library root into the existing `Library`
/// map (keyed by immutable definition identity) plus the individual objects.
pub fn load_hsf_library(root: &Path) -> Result<(super::Library, Vec<HsfObject>), String> {
    let mut library = super::Library::new();
    let mut objects = Vec::new();
    for dir in discover_hsf_objects(root)? {
        let object = load_hsf_object(&dir)?;
        library.insert(
            format!(
                "{}:{}",
                object.definition.main_guid, object.definition.xml_sha256
            ),
            object.definition.clone(),
        );
        objects.push(object);
    }
    Ok((library, objects))
}

/// Convenience: load one HSF object and evaluate it in an empty macro library.
pub fn evaluate_hsf_object(
    dir: &Path,
    overrides: &std::collections::BTreeMap<String, f64>,
) -> Result<(HsfObject, super::Evaluation), String> {
    let object = load_hsf_object(dir)?;
    let evaluation = super::evaluate(&super::Library::new(), &object.definition, overrides)?;
    Ok((object, evaluation))
}
