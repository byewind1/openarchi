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
