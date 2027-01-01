//! External converter orchestration for minimal SKP import.
//!
//! License isolation boundary: this module only spawns an external process and
//! reads its stdout/files. It never links an OpenSKP library, copies converter
//! code into this repository, or downloads a binary automatically.

use super::*;
use crate::project_repository::conversion::ToolIdentity;
use crate::project_repository::conversion::run_bounded;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SKP_CONVERTER_ENV: &str = "OPENARCHI_SKP_CLI";
pub const SKP_CONVERTER_BINARY: &str = "openskp";
pub const SKP_CONVERTER_REPOSITORY: &str = "https://github.com/iamahsanmehmood/openskp";
/// OpenSKP is MIT-licensed; it runs as a separate process and is never bundled.
pub const SKP_TOOL_LICENSE: &str = "MIT; external process only, no redistribution";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkpPipelineError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
}

impl std::fmt::Display for SkpPipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SkpPipelineError {}

fn converter_missing_error(detail: &str) -> SkpPipelineError {
    SkpPipelineError {
        code: "SKP_CONVERTER_NOT_FOUND".into(),
        message: format!(
            "No external openskp converter was found ({detail}). Install openskp (`cargo install openskp`, MIT) and set {SKP_CONVERTER_ENV} to its path, or put '{SKP_CONVERTER_BINARY}' on PATH. Project page: {SKP_CONVERTER_REPOSITORY}. OpenArchi never downloads executables automatically."
        ),
        download_url: Some(SKP_CONVERTER_REPOSITORY.into()),
    }
}

fn canonical_executable(path: &Path) -> Option<PathBuf> {
    let candidate = if path.is_dir() {
        path.join(SKP_CONVERTER_BINARY)
    } else {
        path.to_path_buf()
    };
    fs::canonicalize(candidate)
        .ok()
        .filter(|path| path.is_file())
}

fn converter_binary_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "openskp.exe"
    } else {
        SKP_CONVERTER_BINARY
    }
}

/// Locate the external converter in this order: explicit `--cli` override,
/// `OPENARCHI_SKP_CLI`, PATH search, then the cross-platform cargo user bin
/// (`~/.cargo/bin/openskp`, where Finder-launched GUI apps still find a
/// cargo-installed converter without shell PATH). Never downloads anything.
pub fn resolve_skp_converter(explicit: Option<&Path>) -> Result<PathBuf, SkpPipelineError> {
    let environment = std::env::var_os(SKP_CONVERTER_ENV);
    let path_value = std::env::var_os("PATH");
    let home = crate::platform::home_dir();
    resolve_skp_converter_with(
        explicit,
        environment.as_deref(),
        path_value.as_deref(),
        home.as_deref(),
    )
}

fn resolve_skp_converter_with(
    explicit: Option<&Path>,
    environment: Option<&std::ffi::OsStr>,
    path_value: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
) -> Result<PathBuf, SkpPipelineError> {
    if let Some(path) = explicit.filter(|path| !path.as_os_str().is_empty()) {
        return canonical_executable(path).ok_or_else(|| SkpPipelineError {
            code: "SKP_CONVERTER_NOT_FOUND".into(),
            message: format!(
                "The provided --cli path '{}' is not a readable executable. Project page: {SKP_CONVERTER_REPOSITORY}",
                path.display()
            ),
            download_url: Some(SKP_CONVERTER_REPOSITORY.into()),
        });
    }
    if let Some(raw) = environment
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        return canonical_executable(&path).ok_or_else(|| SkpPipelineError {
            code: "SKP_CONVERTER_NOT_FOUND".into(),
            message: format!(
                "{SKP_CONVERTER_ENV} points to '{}', which is not a readable executable. Project page: {SKP_CONVERTER_REPOSITORY}",
                path.display()
            ),
            download_url: Some(SKP_CONVERTER_REPOSITORY.into()),
        });
    }
    if let Some(path) = path_value {
        for dir in std::env::split_paths(path) {
            if let Some(found) = canonical_executable(&dir.join(SKP_CONVERTER_BINARY)) {
                return Ok(found);
            }
        }
    }
    if let Some(home) = home {
        let cargo_bin = home
            .join(".cargo")
            .join("bin")
            .join(converter_binary_name());
        if let Some(found) = canonical_executable(&cargo_bin) {
            return Ok(found);
        }
    }
    Err(converter_missing_error(
        "not found at --cli, OPENARCHI_SKP_CLI, PATH or ~/.cargo/bin/openskp; try `cargo install openskp`",
    ))
}

fn capture_text(
    capture: &crate::project_repository::conversion::ProcessCapture,
) -> (String, String) {
    (
        String::from_utf8_lossy(&capture.stdout.bytes).into_owned(),
        String::from_utf8_lossy(&capture.stderr.bytes).into_owned(),
    )
}

fn run_step(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<crate::project_repository::conversion::ProcessCapture, String> {
    let limit = match args.first().map(String::as_str) {
        Some("info") => 256 * 1024,
        Some("convert") => 64 * 1024,
        _ => 4 * 1024 * 1024,
    };
    run_bounded(executable, args, cwd, timeout, limit)
}

fn probe_skp_tool(executable: &Path, timeout: Duration) -> ToolIdentity {
    let bytes = fs::read(executable).unwrap_or_default();
    let sha256 = format!("{:x}", Sha256::digest(&bytes));
    let version = run_bounded(
        executable,
        &["--version".into()],
        Path::new("."),
        timeout.min(Duration::from_secs(5)),
        64 * 1024,
    )
    .ok()
    .map(|capture| {
        let (out, err) = capture_text(&capture);
        if out.trim().is_empty() {
            err.trim().to_owned()
        } else {
            out.trim().to_owned()
        }
    })
    .filter(|value| !value.is_empty())
    .unwrap_or_else(|| "unknown".into());
    ToolIdentity {
        executable: executable.to_string_lossy().into_owned(),
        sha256,
        version,
        license: SKP_TOOL_LICENSE.into(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct SkpPipeline {
    pub sources: Vec<SkpMassSource>,
    pub receipt: ImportReceipt,
}

/// Run the external converter pipeline: `info --json` (reported, never
/// blocking) then `convert <src> <tmp>/model.json` (native polygon faces).
/// A failed convert or unreadable topology yields status `failed`.
pub fn run_skp_converter_pipeline(
    source: &Path,
    executable: &Path,
    timeout: Duration,
) -> SkpPipeline {
    let mut receipt = ImportReceipt {
        schema_version: SKP_IMPORT_SCHEMA_VERSION,
        source_file: source.to_string_lossy().into_owned(),
        tool: Some(probe_skp_tool(executable, timeout)),
        status: "failed".into(),
        ..Default::default()
    };
    let source_arg = source.to_string_lossy().into_owned();
    let cwd = source
        .parent()
        .filter(|path| path.is_dir())
        .unwrap_or(Path::new("."));

    let info_args = vec!["info".into(), source_arg.clone(), "--json".into()];
    match run_step(executable, &info_args, cwd, timeout) {
        Ok(capture) => {
            let (out, err) = capture_text(&capture);
            let ok = capture.exit_code == Some(0) && !capture.timed_out;
            push_step(
                &mut receipt,
                "info",
                ok,
                capture.exit_code,
                capture.timed_out,
                if ok {
                    format!("{} info bytes", out.len())
                } else {
                    err.lines().next().unwrap_or("info failed").to_owned()
                },
            );
        }
        Err(error) => push_step(
            &mut receipt,
            "info",
            false,
            None,
            false,
            format!("converter failed to start: {error}"),
        ),
    }

    let temp = crate::runtime_temp::runtime_dir("skp-import");
    let output = temp.join("model.json");
    let convert_args = vec![
        "convert".into(),
        source_arg.clone(),
        output.to_string_lossy().into_owned(),
    ];
    let mut sources: Vec<SkpMassSource> = Vec::new();
    let mut converted = false;
    match run_step(executable, &convert_args, cwd, timeout) {
        Ok(capture) => {
            let (out, err) = capture_text(&capture);
            let ok = capture.exit_code == Some(0) && !capture.timed_out;
            converted = ok;
            push_step(
                &mut receipt,
                "convert",
                ok,
                capture.exit_code,
                capture.timed_out,
                if ok {
                    out.lines()
                        .next()
                        .map(str::to_owned)
                        .unwrap_or_else(|| "model converted".into())
                } else {
                    err.lines().next().unwrap_or("convert failed").to_owned()
                },
            );
            if ok {
                match fs::read_to_string(&output) {
                    Ok(text) => match parse_skp_masses(&text) {
                        Ok(parsed) => sources = parsed,
                        Err(reason) => {
                            converted = false;
                            push_step(&mut receipt, "parse", false, None, false, reason);
                        }
                    },
                    Err(error) => {
                        converted = false;
                        push_step(
                            &mut receipt,
                            "parse",
                            false,
                            None,
                            false,
                            format!("converted JSON is unreadable: {error}"),
                        );
                    }
                }
            }
        }
        Err(error) => push_step(
            &mut receipt,
            "convert",
            false,
            None,
            false,
            format!("converter failed to start: {error}"),
        ),
    }
    let _ = fs::remove_dir_all(&temp);

    let source_face_count: usize = sources.iter().map(|source| source.faces.len()).sum();
    receipt.mesh_object_count = sources.len();
    receipt.mesh_proxy_count = source_face_count;
    let all_ok = receipt.steps.iter().all(|step| step.ok) && converted;
    receipt.status = if !converted {
        "failed".into()
    } else if all_ok {
        "imported".into()
    } else {
        "partial".into()
    };
    SkpPipeline { sources, receipt }
}

#[derive(Clone, Debug)]
pub struct SkpImportRun {
    pub receipt: ImportReceipt,
    pub project: Option<Project>,
    pub imported_ids: Vec<u64>,
    pub converter_path: PathBuf,
    pub mass_count: usize,
    pub source_face_count: usize,
    pub max_face_vertices: usize,
}

/// End-to-end shared import used by both CLI and desktop: resolve converter,
/// run the external pipeline, then build editable concept masses unless
/// conversion failed. No IFC semantics are written and no `ifc_*` scope is
/// produced.
pub fn import_skp_file(
    source: &Path,
    explicit_converter: Option<&Path>,
    timeout: Duration,
    base: Option<&Project>,
    fresh: bool,
) -> Result<SkpImportRun, SkpPipelineError> {
    let executable = resolve_skp_converter(explicit_converter)?;
    if !source.is_file() {
        return Err(SkpPipelineError {
            code: "SKP_SOURCE_NOT_FOUND".into(),
            message: format!("SKP source is not a readable file: {}", source.display()),
            download_url: None,
        });
    }
    let pipeline = run_skp_converter_pipeline(source, &executable, timeout);
    let mut receipt = pipeline.receipt;
    let mut project = None;
    let mut imported_ids = Vec::new();
    let mut mass_count = 0usize;
    let mut max_face_vertices = 0usize;
    if receipt.status != "failed" {
        let base_project = base.cloned().unwrap_or_else(|| Project {
            name: source
                .file_stem()
                .and_then(|stem| stem.to_str())
                .filter(|stem| !stem.is_empty())
                .unwrap_or("SKP import")
                .to_owned(),
            ..Project::default()
        });
        let before = base_project.clone();
        let built = apply_skp_masses_to_project(&base_project, &pipeline.sources, fresh);
        receipt.built_mesh_proxy_count = built.imported_ids.len();
        receipt.skipped_mesh_proxy_count = built.skipped.len();
        receipt.mesh_proxy_count = built.source_face_count;
        receipt.mesh_only_count = built.mass_count;
        receipt
            .mesh_only_by_type
            .insert("open_surface".into(), built.open_group_count);
        receipt
            .mesh_only_by_type
            .insert("closed_solid".into(), built.closed_group_count);
        max_face_vertices = built.max_face_vertices;
        mass_count = built.mass_count;
        for warning in &built.warnings {
            receipt.warnings.push(warning.clone());
        }
        for skipped in &built.skipped {
            receipt.warnings.push(skipped.clone());
        }
        imported_ids = built.imported_ids;
        receipt.finalize_unified(
            String::new(),
            String::new(),
            Some(&before),
            Some(&built.project),
            crate::receipt::ReceiptUndoRef::default(),
        );
        project = Some(built.project);
    }
    let source_bytes = fs::read(source).unwrap_or_default();
    let input_value = serde_json::json!({
        "source_sha256": crate::receipt::digest_bytes(&source_bytes),
        "tool": receipt.tool,
    });
    let operations: Vec<serde_json::Value> = receipt
        .steps
        .iter()
        .map(|step| serde_json::json!({"step": step.step, "ok": step.ok}))
        .collect();
    let input_digest = crate::receipt::digest_value(&input_value);
    let fingerprint = crate::receipt::replay_fingerprint(
        &input_value,
        &serde_json::to_value(operations).unwrap_or_default(),
    );
    if project.is_none() {
        receipt.finalize_unified(
            input_digest,
            fingerprint,
            None,
            None,
            crate::receipt::ReceiptUndoRef::default(),
        );
    } else {
        receipt.unified.input_digest = input_digest;
        receipt.unified.replay_fingerprint = fingerprint;
        receipt.unified.undo_ref = crate::receipt::ReceiptUndoRef::default();
        receipt.unified.loss = Some(receipt.loss_summary());
    }
    Ok(SkpImportRun {
        receipt,
        project,
        imported_ids,
        converter_path: executable,
        mass_count,
        source_face_count: pipeline
            .sources
            .iter()
            .map(|source| source.faces.len())
            .sum(),
        max_face_vertices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skp_import::skp_path_allowed;

    fn scratch(label: &str) -> PathBuf {
        crate::runtime_temp::runtime_dir(label)
    }

    fn fake_binary(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, b"#!/bin/sh\n").unwrap();
    }

    #[test]
    fn skp_converter_fallback_finds_cargo_bin_when_path_is_empty() {
        let root = scratch("skp-converter-home");
        let home = root.join("home");
        let cargo_binary = home.join(".cargo/bin/openskp");
        fake_binary(&cargo_binary);
        let found = resolve_skp_converter_with(None, None, None, Some(&home)).unwrap();
        assert_eq!(found, fs::canonicalize(&cargo_binary).unwrap());
    }

    #[test]
    fn skp_converter_path_wins_before_cargo_bin_fallback() {
        let root = scratch("skp-converter-path");
        let home = root.join("home");
        let cargo_binary = home.join(".cargo/bin/openskp");
        fake_binary(&cargo_binary);
        let path_dir = root.join("pathbin");
        let path_binary = path_dir.join("openskp");
        fake_binary(&path_binary);
        let path_env = std::ffi::OsString::from(&path_dir);
        let found = resolve_skp_converter_with(None, None, Some(path_env.as_os_str()), Some(&home))
            .unwrap();
        assert_eq!(found, fs::canonicalize(&path_binary).unwrap());
    }

    #[test]
    fn skp_converter_missing_reports_install_guidance() {
        let root = scratch("skp-converter-missing");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let err = resolve_skp_converter_with(None, None, None, Some(&home)).unwrap_err();
        assert_eq!(err.code, "SKP_CONVERTER_NOT_FOUND");
        assert!(err.message.contains("OPENARCHI_SKP_CLI"), "{}", err.message);
        assert!(err.message.contains("PATH"), "{}", err.message);
        assert!(
            err.message.contains("cargo install openskp"),
            "{}",
            err.message
        );
        assert!(
            err.message
                .contains("https://github.com/iamahsanmehmood/openskp"),
            "{}",
            err.message
        );
        assert!(err.message.contains("never downloads"), "{}", err.message);
        assert_eq!(err.download_url.as_deref(), Some(SKP_CONVERTER_REPOSITORY));
    }

    #[test]
    fn skp_path_filter_accepts_only_skp_suffix() {
        assert!(skp_path_allowed(Path::new("/tmp/a.skp")));
        assert!(skp_path_allowed(Path::new("/tmp/a.SKP")));
        assert!(!skp_path_allowed(Path::new("/tmp/a.ifc")));
        assert!(!skp_path_allowed(Path::new("/tmp/a")));
    }
}
