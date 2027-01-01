//! Pure, read-only IFC4 (STEP-21) export for the OpenArchi project model.
//!
//! The exporter never mutates the project: it derives display geometry through
//! the same `DerivationCache` the viewport and automation use, maps every
//! OpenArchi element to its closest IFC4 architectural entity, and emits a
//! deterministic, round-trip-checkable STEP-21 file.
//!
//! Determinism: entity order follows `project.elements`, surface styles are
//! emitted in first-use order over a sorted surface library, and every
//! `GlobalId` is derived from a stable SHA-256 hash of the project seed plus the
//! element identity. Exporting the same project twice is byte-for-byte equal.
//!
//! Scope: this stage ships the export engine and its own structural validator.
//! CLI/MCP wiring is intentionally left to the integration stage.

use crate::derivation_cache::{DerivationCache, GeometrySource};
use crate::derived_geometry::SurfaceMesh;
use crate::gsm::instance::{CUSTOM_SURFACE_BASE, CustomMaterial};
use crate::model::{Element, Project, Shape};
use crate::surfaces::SurfaceId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Component, Path, PathBuf};

/// Tuning for one export. All fields have deterministic defaults so repeated
/// exports of the same project are stable without extra configuration.
#[derive(Clone, Debug)]
pub struct IfcExportOptions {
    /// Value stored in FILE_NAME's name slot. Defaults to `openarchi-export.ifc`.
    pub file_name: Option<String>,
    /// Value stored in FILE_NAME's time_stamp slot. Defaults to a fixed epoch.
    pub timestamp: Option<String>,
    pub author: String,
    pub organization: String,
    pub application: String,
    pub description: String,
    /// Emit tessellated body geometry. Turning this off keeps the spatial
    /// structure and semantics but leaves every product without a shape.
    pub include_geometry: bool,
}

impl Default for IfcExportOptions {
    fn default() -> Self {
        Self {
            file_name: None,
            timestamp: None,
            author: "OpenArchi".into(),
            organization: "OpenArchi".into(),
            application: "OpenArchi IFC4 Exporter".into(),
            description: "OpenArchi IFC4 export".into(),
            include_geometry: true,
        }
    }
}

impl IfcExportOptions {
    fn resolved_file_name(&self) -> String {
        self.file_name
            .clone()
            .unwrap_or_else(|| "openarchi-export.ifc".into())
    }

    fn resolved_timestamp(&self) -> String {
        self.timestamp
            .clone()
            .unwrap_or_else(|| "1970-01-01T00:00:00".into())
    }
}

pub const IFC_HANDOFF_NOTICE: &str = "Design handoff reference model only (IFC4); not a statutory construction drawing or code-approved deliverable.";

/// Honest, auditable export receipt. Serialisable so an acceptance run can
/// persist it next to the exported `.ifc` file.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct IfcExportReceipt {
    pub file_name: String,
    pub total_entities: usize,
    /// Entity count keyed by uppercase IFC type name (e.g. `IFCWALL`).
    #[serde(rename = "type_counts")]
    pub type_counts: BTreeMap<String, usize>,
    pub storey_count: usize,
    pub space_count: usize,
    pub surface_style_count: usize,
    /// Read-only architectural audit summary at export time.
    pub audit_score: u32,
    pub error_count: usize,
    pub warning_count: usize,
    /// Explicit notice stating this export is a reference handoff model only.
    pub handoff_notice: String,
    /// Whether the built-in validator accepted the emitted text.
    #[serde(rename = "validation_passed")]
    pub validation_passed: bool,
    pub warnings: Vec<String>,
    pub bytes_written: usize,
}

/// Successful export result before anything is written to disk.
#[derive(Clone, Debug)]
pub struct IfcExportOutput {
    pub text: String,
    pub receipt: IfcExportReceipt,
}

/// Structural validation summary returned by [`validate_ifc4_text`].
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct IfcValidationReport {
    pub total_entities: usize,
    pub type_counts: BTreeMap<String, usize>,
    pub project_count: usize,
    pub building_count: usize,
    pub storey_count: usize,
    pub triangulated_face_set_count: usize,
    pub rel_voids_count: usize,
    pub rel_fills_count: usize,
    pub triangle_count: usize,
    pub vertex_count: usize,
    pub max_id: u64,
}

/// Export failures. Never a silent panic and never a partially written file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IfcExportError {
    Io(String),
    Geometry(String),
    InvalidProject(String),
    ValidationFailed(Vec<String>),
}

impl fmt::Display for IfcExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(f, "IFC export I/O error: {message}"),
            Self::Geometry(message) => write!(f, "IFC export geometry error: {message}"),
            Self::InvalidProject(message) => write!(f, "IFC export rejected project: {message}"),
            Self::ValidationFailed(errors) => {
                write!(f, "IFC export failed validation: {}", errors.join("; "))
            }
        }
    }
}

impl std::error::Error for IfcExportError {}

/// Export a project to an IFC4 STEP-21 document in memory.
pub fn export_project_to_ifc4(
    project: &Project,
    options: &IfcExportOptions,
) -> Result<IfcExportOutput, IfcExportError> {
    let mut exporter = Exporter::new(project, options)?;
    let text = exporter.run()?;
    let type_counts = count_entities(&exporter.step.entities);
    let surface_style_count = exporter.style_cache.len();
    let space_count = *type_counts.get("IFCSPACE").unwrap_or(&0);
    let story_count = *type_counts.get("IFCBUILDINGSTOREY").unwrap_or(&0);
    let validation = validate_ifc4_text(&text).map_err(IfcExportError::ValidationFailed)?;
    let audit_params = crate::oadp::audit::AuditArchitectureParams {
        target: crate::automation::Target {
            instance_id: "ifc_export".into(),
            project_id: "ifc_export".into(),
            document_session_id: 0,
        },
        expected_revision: 0,
        story: None,
        dimensions: None,
        rule_pack: None,
        max_issues: Some(200),
    };
    let (audit_score, error_count, warning_count) =
        match crate::oadp::audit::audit_architecture(project, 0, &audit_params) {
            Ok(report) => (
                report["overall_score"].as_u64().unwrap_or(0) as u32,
                report
                    .pointer("/summary/error_count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize,
                report
                    .pointer("/summary/warning_count")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize,
            ),
            Err(_) => (0, 0, 0),
        };
    let receipt = IfcExportReceipt {
        file_name: options.resolved_file_name(),
        total_entities: exporter.step.entities.len(),
        type_counts,
        storey_count: story_count,
        space_count,
        surface_style_count,
        audit_score,
        error_count,
        warning_count,
        handoff_notice: IFC_HANDOFF_NOTICE.into(),
        validation_passed: true,
        warnings: exporter.warnings,
        bytes_written: text.len(),
    };
    let _ = validation;
    Ok(IfcExportOutput { text, receipt })
}

/// Export a project straight to disk. The file is written only after the text
/// is produced in memory, so a failure never leaves a partial document.
pub fn export_project_to_ifc4_file(
    project: &Project,
    path: &Path,
    options: &IfcExportOptions,
) -> Result<IfcExportReceipt, IfcExportError> {
    let output = export_project_to_ifc4(project, options)?;
    std::fs::write(path, output.text.as_bytes())
        .map_err(|e| IfcExportError::Io(format!("write {}: {e}", path.display())))?;
    Ok(output.receipt)
}

/// Pure read-only transport payload for the `export_ifc` command. It never
/// mutates the project, so no write authorization is required.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    /// Absolute existing directory, or an absolute `.ifc` destination file.
    pub output_path: PathBuf,
    /// Optional plain file name when `output_path` is a directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// Optional deterministic FILE_NAME time stamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// Emit tessellated body geometry; defaults to true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_geometry: Option<bool>,
}

/// Auditable result of one read-only file export.
#[derive(Clone, Debug, Serialize)]
pub struct ExportFileResult {
    pub path: PathBuf,
    pub read_only: bool,
    pub revision: u64,
    pub receipt: IfcExportReceipt,
    pub validation: IfcValidationReport,
}

impl ExportRequest {
    pub fn options(&self) -> IfcExportOptions {
        IfcExportOptions {
            file_name: self.file_name.clone(),
            timestamp: self.timestamp.clone(),
            include_geometry: self.include_geometry.unwrap_or(true),
            ..IfcExportOptions::default()
        }
    }
}

/// Validate a plain file name with no directory separators or traversal.
pub fn validate_export_file_name(name: &str) -> Result<(), IfcExportError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.len() > 255
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(IfcExportError::Io(
            "file_name must be a plain file name without separators or traversal".into(),
        ));
    }
    Ok(())
}

/// Resolve and validate an export destination without path traversal or
/// symlinked writes. Accepts an existing directory (joined with `file_name`)
/// or an absolute `.ifc` destination whose parent already exists.
pub fn resolve_export_path(request: &ExportRequest) -> Result<PathBuf, IfcExportError> {
    let raw = &request.output_path;
    if raw.as_os_str().is_empty() {
        return Err(IfcExportError::Io("output_path must not be empty".into()));
    }
    if !raw.is_absolute() {
        return Err(IfcExportError::Io(
            "output_path must be an absolute path".into(),
        ));
    }
    if raw
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(IfcExportError::Io(
            "output_path must not contain parent-directory traversal (..)".into(),
        ));
    }
    let destination = if raw.is_dir() {
        let name = request
            .file_name
            .clone()
            .unwrap_or_else(|| "openarchi-export.ifc".into());
        validate_export_file_name(&name)?;
        raw.join(name)
    } else if raw.extension().and_then(|ext| ext.to_str()) == Some("ifc") {
        if let Some(name) = raw.file_name().and_then(|name| name.to_str()) {
            validate_export_file_name(name)?;
        }
        raw.clone()
    } else {
        return Err(IfcExportError::Io(
            "output_path must be an existing directory or an absolute .ifc file".into(),
        ));
    };
    if destination.extension().and_then(|ext| ext.to_str()) != Some("ifc") {
        return Err(IfcExportError::Io(
            "export destination must end with the lowercase .ifc extension".into(),
        ));
    }
    let parent = destination
        .parent()
        .ok_or_else(|| IfcExportError::Io("export destination has no parent directory".into()))?;
    let metadata = std::fs::symlink_metadata(parent).map_err(|e| {
        IfcExportError::Io(format!("output_path parent directory is unavailable: {e}"))
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(IfcExportError::Io(
            "output_path parent must be an existing ordinary directory, not a symlink or file"
                .into(),
        ));
    }
    let canonical_parent = parent
        .canonicalize()
        .map_err(|e| IfcExportError::Io(format!("output_path parent cannot be resolved: {e}")))?;
    let file_name = destination
        .file_name()
        .ok_or_else(|| IfcExportError::Io("export destination must include a file name".into()))?;
    let resolved = canonical_parent.join(file_name);
    if let Ok(meta) = std::fs::symlink_metadata(&resolved) {
        if meta.file_type().is_symlink() {
            return Err(IfcExportError::Io(
                "export destination must not be a symbolic link".into(),
            ));
        }
        if !meta.is_file() {
            return Err(IfcExportError::Io(
                "export destination must name a regular file".into(),
            ));
        }
    }
    Ok(resolved)
}

/// Export through the shared read-only path: validate the destination, render
/// in memory, then atomically install the file so a failure never leaves a
/// partial document.
pub fn export_project_to_ifc4_destination(
    project: &Project,
    request: &ExportRequest,
) -> Result<ExportFileResult, IfcExportError> {
    let destination = resolve_export_path(request)?;
    let options = request.options();
    let output = export_project_to_ifc4(project, &options)?;
    let validation = validate_ifc4_text(&output.text).map_err(IfcExportError::ValidationFailed)?;
    atomic_write_ifc(&destination, output.text.as_bytes())?;
    let mut receipt = output.receipt;
    receipt.bytes_written = output.text.len();
    Ok(ExportFileResult {
        path: destination,
        read_only: true,
        revision: 0,
        receipt,
        validation,
    })
}

fn atomic_write_ifc(destination: &Path, bytes: &[u8]) -> Result<(), IfcExportError> {
    let parent = destination
        .parent()
        .ok_or_else(|| IfcExportError::Io("export destination has no parent directory".into()))?;
    let nonce = crate::storage::new_document_identity();
    let key = format!(
        "{:x}",
        Sha256::digest(format!("{}|{nonce}", destination.display()).as_bytes())
    );
    let temporary = parent.join(format!(".oa-ifc-{}.tmp", &key[..12]));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|e| IfcExportError::Io(format!("create temporary export: {e}")))?;
    let result = (|| -> std::io::Result<()> {
        use std::io::Write as _;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, destination)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&temporary);
        return Err(IfcExportError::Io(format!(
            "write {}: {error}",
            destination.display()
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// STEP-21 writer
// ---------------------------------------------------------------------------

struct StepFile {
    /// `entities[i]` holds entity `#(i+1)` without the trailing semicolon.
    entities: Vec<String>,
}

impl StepFile {
    fn new() -> Self {
        Self {
            entities: Vec::new(),
        }
    }

    fn add(&mut self, body: String) -> u64 {
        self.entities.push(body);
        self.entities.len() as u64
    }
}

fn count_entities(entities: &[String]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for body in entities {
        let ty = entity_type(body);
        *counts.entry(ty.to_string()).or_insert(0) += 1;
    }
    counts
}

fn entity_type(body: &str) -> &str {
    match body.find('(') {
        Some(index) => body[..index].trim(),
        None => body.trim(),
    }
}

/// STEP-21 literal strings: escape quotes/backslashes and encode any non-ASCII
/// character as UTF-16 code units inside `\X2\...\X0\`, keeping the file pure
/// ASCII so any STEP parser can read it.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => out.push_str("''"),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\X2\\000A\\X0\\"),
            '\r' => out.push_str("\\X2\\000D\\X0\\"),
            '\t' => out.push_str("\\X2\\0009\\X0\\"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\X2\\{:04X}\\X0\\", c as u32));
            }
            c if (c as u32) < 0x80 => out.push(c),
            c => {
                // Batch a run of consecutive non-ASCII characters into one
                // `\X2\...\X0\` block, as expected by STEP-21 consumers.
                out.push_str("\\X2\\");
                push_utf16(&mut out, c);
                while let Some(&next) = chars.peek() {
                    if (next as u32) >= 0x80 {
                        chars.next();
                        push_utf16(&mut out, next);
                    } else {
                        break;
                    }
                }
                out.push_str("\\X0\\");
            }
        }
    }
    out.push('\'');
    out
}

fn push_utf16(out: &mut String, ch: char) {
    let mut units = [0u16; 2];
    for unit in ch.encode_utf16(&mut units) {
        out.push_str(&format!("{unit:04X}"));
    }
}

/// Deterministic STEP real literal. Always carries exactly one decimal point
/// and never emits `-0.`, a double decimal point, or a NaN/Infinity.
fn num(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0.".into();
    }
    let formatted = format!("{value:.6}");
    let trimmed = formatted.trim_end_matches('0');
    if trimmed.is_empty() || trimmed == "-0" || trimmed == "-0." || trimmed == "." {
        "0.".into()
    } else if trimmed.contains('.') {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    }
}

fn list(items: &[String]) -> String {
    format!("({})", items.join(","))
}

fn refs(ids: &[u64]) -> String {
    let items: Vec<String> = ids.iter().map(|id| format!("#{id}")).collect();
    list(&items)
}

const IFC_ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";

/// Stable 22-character IFC GlobalId derived from the project seed and identity.
///
/// The first character encodes the most significant 2 bits of the 128-bit
/// value (only `0`..`3`), and the remaining 21 characters encode the other
/// 126 bits in 6-bit groups, as required by IfcGloballyUniqueId.
fn global_id(seed: &str, kind: &str, id: u64) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(b"|");
    hasher.update(kind.as_bytes());
    hasher.update(b"|");
    hasher.update(id.to_le_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    let mut value = u128::from_be_bytes(bytes);
    let mut out = [0u8; 22];
    for slot in (1..22).rev() {
        out[slot] = IFC_ALPHABET[(value & 0x3f) as usize];
        value >>= 6;
    }
    out[0] = IFC_ALPHABET[(value & 0x03) as usize];
    String::from_utf8(out.to_vec()).expect("IFC alphabet is ASCII")
}

/// True when two 2D direction vectors are parallel (or anti-parallel).
fn are_parallel(a: (f64, f64), b: (f64, f64)) -> bool {
    let cross = a.0 * b.1 - a.1 * b.0;
    let len_a = (a.0 * a.0 + a.1 * a.1).sqrt();
    let len_b = (b.0 * b.0 + b.1 * b.1).sqrt();
    cross.abs() <= 1e-6 * len_a * len_b
}

/// True when two 2D direction vectors are perpendicular.
fn are_orthogonal(a: (f64, f64), b: (f64, f64)) -> bool {
    let dot = a.0 * b.0 + a.1 * b.1;
    let len_a = (a.0 * a.0 + a.1 * a.1).sqrt();
    let len_b = (b.0 * b.0 + b.1 * b.1).sqrt();
    dot.abs() <= 1e-6 * len_a * len_b
}

fn quantize(value: f64) -> i64 {
    (value * 1_000_000.0).round() as i64
}

// ---------------------------------------------------------------------------
// Exporter
// ---------------------------------------------------------------------------

struct Exporter<'a> {
    project: &'a Project,
    options: &'a IfcExportOptions,
    step: StepFile,
    warnings: Vec<String>,
    seed: String,
    style_cache: HashMap<u32, u64>,
    custom_style_cache: HashMap<String, u64>,
    product_by_element: BTreeMap<u64, u64>,
    geom_context: u64,
    element_place: u64,
    units: u64,
    site_place: u64,
    building_place: u64,
    axis_cache: u64,
}

impl<'a> Exporter<'a> {
    fn new(project: &'a Project, options: &'a IfcExportOptions) -> Result<Self, IfcExportError> {
        if project.stories.is_empty() {
            return Err(IfcExportError::InvalidProject(
                "project has no stories to anchor a spatial hierarchy".into(),
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for story in &project.stories {
            if !story.elevation.is_finite() {
                return Err(IfcExportError::InvalidProject(format!(
                    "story {} has a non-finite elevation",
                    story.id
                )));
            }
            if !seen.insert(story.id) {
                return Err(IfcExportError::InvalidProject(format!(
                    "duplicate story id {}",
                    story.id
                )));
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for element in &project.elements {
            if !ids.insert(element.id) {
                return Err(IfcExportError::InvalidProject(format!(
                    "duplicate element id {}",
                    element.id
                )));
            }
        }
        let seed = format!("{}|schema{}", project.name, project.schema_version);
        let mut exporter = Self {
            project,
            options,
            step: StepFile::new(),
            warnings: Vec::new(),
            seed,
            style_cache: HashMap::new(),
            custom_style_cache: HashMap::new(),
            product_by_element: BTreeMap::new(),
            geom_context: 0,
            element_place: 0,
            units: 0,
            site_place: 0,
            building_place: 0,
            axis_cache: 0,
        };
        exporter.init_frame();
        Ok(exporter)
    }

    fn init_frame(&mut self) {
        self.units = self.emit_units();
        self.geom_context = self.emit_geometric_context();
        let origin = self.step.add(format!(
            "IFCCARTESIANPOINT(({},{},{}))",
            num(0.),
            num(0.),
            num(0.)
        ));
        let axis = self.step.add(format!("IFCAXIS2PLACEMENT3D(#{origin},$,$)"));
        let site_place = self.step.add(format!("IFCLOCALPLACEMENT($,#{axis})"));
        let building_place = self
            .step
            .add(format!("IFCLOCALPLACEMENT(#{site_place},#{axis})"));
        self.element_place = self
            .step
            .add(format!("IFCLOCALPLACEMENT(#{building_place},#{axis})"));
        self.site_place = site_place;
        self.building_place = building_place;
        self.axis_cache = axis;
    }

    fn emit_units(&mut self) -> u64 {
        let metre = self
            .step
            .add("IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.)".to_string());
        let square_metre = self
            .step
            .add("IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.)".to_string());
        let cubic_metre = self
            .step
            .add("IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.)".to_string());
        let radian = self
            .step
            .add("IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.)".to_string());
        self.step.add(format!(
            "IFCUNITASSIGNMENT((#{metre},#{square_metre},#{cubic_metre},#{radian}))"
        ))
    }

    fn emit_geometric_context(&mut self) -> u64 {
        let origin = self.step.add(format!(
            "IFCCARTESIANPOINT(({},{},{}))",
            num(0.),
            num(0.),
            num(0.)
        ));
        let axis = self.step.add(format!("IFCAXIS2PLACEMENT3D(#{origin},$,$)"));
        self.step.add(format!(
            "IFCGEOMETRICREPRESENTATIONCONTEXT($,'Model',3,1.0E-5,#{axis},$)"
        ))
    }

    fn run(&mut self) -> Result<String, IfcExportError> {
        let project = self.project;
        let project_id = self.emit_project();
        let site_id = self.emit_site();
        let building_id = self.emit_building();

        let mut storey_ids: Vec<(u32, u64)> = Vec::new();
        for story in &project.stories {
            let storey_place = self.step.add(format!(
                "IFCLOCALPLACEMENT(#{},#{})",
                self.building_place, self.axis_cache
            ));
            let guid = format!(
                "'{}'",
                global_id(&self.seed, "IFCBUILDINGSTOREY", u64::from(story.id))
            );
            let name = escape(&story.name);
            let storey = self.step.add(format!(
                "IFCBUILDINGSTOREY({guid},$,{name},$,$,#{storey_place},$,$,.ELEMENT.,{})",
                num(story.elevation)
            ));
            storey_ids.push((story.id, storey));
        }

        // Spatial aggregation: Project -> Site -> Building -> Storeys.
        let project_guid = format!("'{}'", global_id(&self.seed, "REL_PROJECT_SITE", 0));
        self.step.add(format!(
            "IFCRELAGGREGATES({project_guid},$,$,$,#{project_id},(#{site_id}))"
        ));
        let site_guid = format!("'{}'", global_id(&self.seed, "REL_SITE_BUILDING", 1));
        self.step.add(format!(
            "IFCRELAGGREGATES({site_guid},$,$,$,#{site_id},(#{building_id}))"
        ));
        let building_guid = format!("'{}'", global_id(&self.seed, "REL_BUILDING_STOREYS", 2));
        let storey_list = refs(&storey_ids.iter().map(|(_, id)| *id).collect::<Vec<_>>());
        self.step.add(format!(
            "IFCRELAGGREGATES({building_guid},$,$,$,#{building_id},{storey_list})"
        ));

        let visuals = collect_visuals(project);
        let mut contained: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
        let mut spaces: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
        let mut deferred_openings: Vec<Element> = Vec::new();
        let mut grids: BTreeMap<u32, Vec<(u64, crate::grid_element::GridElementSpec)>> =
            BTreeMap::new();

        for element in &project.elements {
            if element.worksheet.is_some() {
                self.warnings.push(format!(
                    "skipped worksheet element {} ({})",
                    element.id, element.name
                ));
                continue;
            }
            if !project.stories.iter().any(|s| s.id == element.story) {
                self.warnings.push(format!(
                    "skipped element {} on missing story {}",
                    element.id, element.story
                ));
                continue;
            }
            match &element.shape {
                Shape::Opening { .. } => deferred_openings.push(element.clone()),
                Shape::Drafting { spec } => match &spec.geometry {
                    crate::drafting::DraftingGeometry::GridElement { spec } => {
                        grids
                            .entry(element.story)
                            .or_default()
                            .push((element.id, spec.clone()));
                    }
                    _ => self.warnings.push(format!(
                        "skipped drafting element {} ({}): no solid geometry",
                        element.id, element.name
                    )),
                },
                Shape::Polyline { .. } => self.warnings.push(format!(
                    "skipped polyline element {} ({}): no solid geometry",
                    element.id, element.name
                )),
                _ => {
                    let visual = visuals.get(&element.id);
                    let ifc_type = ifc_type_for_element(element);
                    let extra = extra_attributes(ifc_type);
                    let product = self.emit_product(element, ifc_type, visual, extra);
                    self.product_by_element.insert(element.id, product);
                    if matches!(element.shape, Shape::Zone { .. }) {
                        spaces.entry(element.story).or_default().push(product);
                    } else {
                        contained.entry(element.story).or_default().push(product);
                    }
                    if visual.is_none()
                        || visual.is_some_and(|visual| visual.mesh.triangles.is_empty())
                    {
                        self.warnings.push(format!(
                            "element {} ({}) exported without body geometry",
                            element.id, element.name
                        ));
                    }
                }
            }
        }

        for opening in &deferred_openings {
            self.emit_opening(opening, &mut contained);
        }

        self.emit_grids(&grids, &mut contained);

        // Containment per storey for building elements.
        for (story, products) in &contained {
            if products.is_empty() {
                continue;
            }
            let Some(storey) = storey_ids
                .iter()
                .find(|(id, _)| id == story)
                .map(|(_, id)| *id)
            else {
                continue;
            };
            let guid = format!(
                "'{}'",
                global_id(&self.seed, "REL_CONTAINED", u64::from(*story))
            );
            self.step.add(format!(
                "IFCRELCONTAINEDINSPATIALSTRUCTURE({guid},$,$,$,{},#{storey})",
                refs(products)
            ));
        }

        // Spaces aggregate under their storey.
        for (story, products) in &spaces {
            if products.is_empty() {
                continue;
            }
            let Some(storey) = storey_ids
                .iter()
                .find(|(id, _)| id == story)
                .map(|(_, id)| *id)
            else {
                continue;
            };
            let guid = format!(
                "'{}'",
                global_id(&self.seed, "REL_STOREY_SPACES", u64::from(*story))
            );
            self.step.add(format!(
                "IFCRELAGGREGATES({guid},$,$,$,#{storey},{})",
                refs(products)
            ));
        }

        Ok(self.render())
    }

    fn emit_project(&mut self) -> u64 {
        let guid = format!("'{}'", global_id(&self.seed, "IFCPROJECT", 0));
        let name = escape(&self.project.name);
        self.step.add(format!(
            "IFCPROJECT({guid},$,{name},$,$,$,$,(#{context}),#{units})",
            context = self.geom_context,
            units = self.units
        ))
    }

    fn emit_site(&mut self) -> u64 {
        let guid = format!("'{}'", global_id(&self.seed, "IFCSITE", 0));
        let name = escape("Site");
        self.step.add(format!(
            "IFCSITE({guid},$,{name},$,$,#{place},$,$,.ELEMENT.,$,$,$,$,$)",
            place = self.site_place
        ))
    }

    fn emit_building(&mut self) -> u64 {
        let guid = format!("'{}'", global_id(&self.seed, "IFCBUILDING", 0));
        let name = escape(&self.project.name);
        self.step.add(format!(
            "IFCBUILDING({guid},$,{name},$,$,#{place},$,$,.ELEMENT.,$,$,$)",
            place = self.building_place
        ))
    }

    fn emit_product(
        &mut self,
        element: &Element,
        ifc_type: &str,
        visual: Option<&ElementVisual>,
        extra: &str,
    ) -> u64 {
        let shape = if self.options.include_geometry {
            visual.and_then(|visual| {
                let fallback;
                let styles = if visual.styles.is_empty() {
                    fallback = [ResolvedStyle::Project(element.material)];
                    &fallback[..]
                } else {
                    &visual.styles[..]
                };
                self.emit_shape(&visual.mesh, styles)
            })
        } else {
            None
        };
        let guid = format!("'{}'", global_id(&self.seed, ifc_type, element.id));
        let name = escape(&element.name);
        let rep = shape.map_or_else(|| "$".to_string(), |id| format!("#{id}"));
        let product_id = self.step.add(format!(
            "{ifc_type}({guid},$,{name},$,$,#{place},{rep},{extra})",
            place = self.element_place
        ));
        self.emit_element_property_sets(element, product_id);
        product_id
    }

    fn wall_is_external(&self, element: &Element) -> bool {
        if let Some(sk) = element.semantic_key.as_deref() {
            if sk.starts_with("cmp.ext.") {
                return true;
            }
            if sk.starts_with("cmp.int.") {
                return false;
            }
        }
        if let Some(cf) = &element.compiled_from {
            if cf.edge_id.starts_with("ext:") {
                return true;
            }
            if cf.edge_id.starts_with("int:") {
                return false;
            }
        }
        let Shape::Wall { start, end, .. } = element.shape else {
            return false;
        };
        let slabs: Vec<&Element> = self
            .project
            .elements
            .iter()
            .filter(|e| {
                e.story == element.story
                    && e.worksheet.is_none()
                    && e.scope.as_deref() != Some("site")
                    && matches!(e.shape, Shape::Slab { .. })
            })
            .collect();
        if slabs.is_empty() {
            return true;
        }
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= 1e-6 {
            return true;
        }
        let mx = 0.5 * (start.x + end.x);
        let my = 0.5 * (start.y + end.y);
        let nx = -dy / len;
        let ny = dx / len;
        let in_slab = |pt: [f64; 2]| -> bool {
            slabs.iter().any(|s| {
                let poly: Vec<[f64; 2]> = match (&s.shape, &s.slab_contour) {
                    (Shape::Slab { .. }, Some(contour)) => {
                        contour.points.iter().map(|p| [p.x, p.y]).collect()
                    }
                    (Shape::Slab { min, max, .. }, None) => vec![
                        [min.x, min.y],
                        [max.x, min.y],
                        [max.x, max.y],
                        [min.x, max.y],
                    ],
                    _ => return false,
                };
                crate::site::point_inside_or_on_polygon(pt, &poly, 1e-6)
            })
        };
        !(in_slab([mx + nx * 0.4, my + ny * 0.4]) && in_slab([mx - nx * 0.4, my - ny * 0.4]))
    }

    fn emit_element_property_sets(&mut self, element: &Element, product_id: u64) {
        // Standard Pset_WallCommon for walls
        if let Shape::Wall { thickness, .. } = element.shape {
            let is_external = self.wall_is_external(element);
            let load_bearing = element.material == crate::model::Material::Concrete
                || thickness >= 0.20
                || element.scope.as_deref() == Some("structure");
            let ext_val = if is_external { ".T." } else { ".F." };
            let lb_val = if load_bearing { ".T." } else { ".F." };
            let p_ext = self.step.add(format!(
                "IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN({ext_val}),$)"
            ));
            let p_lb = self.step.add(format!(
                "IFCPROPERTYSINGLEVALUE('LoadBearing',$,IFCBOOLEAN({lb_val}),$)"
            ));
            let pset_guid = format!(
                "'{}'",
                global_id(&self.seed, "PSET_WALL_COMMON", element.id)
            );
            let pset_id = self.step.add(format!(
                "IFCPROPERTYSET({pset_guid},$,'Pset_WallCommon',$,(#{p_ext},#{p_lb}))"
            ));
            let rel_guid = format!(
                "'{}'",
                global_id(&self.seed, "REL_PSET_WALL_COMMON", element.id)
            );
            self.step.add(format!(
                "IFCRELDEFINESBYPROPERTIES({rel_guid},$,$,$,(#{product_id}),#{pset_id})"
            ));
        }

        // OpenArchi_DesignIntent for elements carrying semantic_key / scope / compiled_from
        let mut intent_props: Vec<u64> = Vec::new();
        if let Some(sk) = &element.semantic_key {
            intent_props.push(self.step.add(format!(
                "IFCPROPERTYSINGLEVALUE('semantic_key',$,IFCLABEL({}),$)",
                escape(sk)
            )));
        }
        if let Some(scope) = &element.scope {
            intent_props.push(self.step.add(format!(
                "IFCPROPERTYSINGLEVALUE('scope',$,IFCLABEL({}),$)",
                escape(scope)
            )));
        }
        if let Some(cf) = &element.compiled_from {
            let val = format!("{}:{}", cf.zone_keys.join("+"), cf.edge_id);
            intent_props.push(self.step.add(format!(
                "IFCPROPERTYSINGLEVALUE('compiled_from',$,IFCLABEL({}),$)",
                escape(&val)
            )));
        }
        if !intent_props.is_empty() {
            let pset_guid = format!(
                "'{}'",
                global_id(&self.seed, "PSET_DESIGN_INTENT", element.id)
            );
            let prop_refs = refs(&intent_props);
            let pset_id = self.step.add(format!(
                "IFCPROPERTYSET({pset_guid},$,'OpenArchi_DesignIntent',$,{prop_refs})"
            ));
            let rel_guid = format!(
                "'{}'",
                global_id(&self.seed, "REL_PSET_DESIGN_INTENT", element.id)
            );
            self.step.add(format!(
                "IFCRELDEFINESBYPROPERTIES({rel_guid},$,$,$,(#{product_id}),#{pset_id})"
            ));
        }
    }

    fn emit_opening(&mut self, opening: &Element, contained: &mut BTreeMap<u32, Vec<u64>>) {
        let Shape::Opening {
            host_wall,
            kind,
            width,
            height,
            ..
        } = &opening.shape
        else {
            return;
        };
        let derived = crate::opening_geometry::derive(self.project, opening);
        let mesh = match &derived {
            Ok(d) => Some(&d.geometry.selectable_proxy),
            Err(error) => {
                self.warnings.push(format!(
                    "opening {} has no void geometry: {}",
                    opening.id, error.message
                ));
                None
            }
        };
        let opening_guid = format!(
            "'{}'",
            global_id(&self.seed, "IFCOPENINGELEMENT", opening.id)
        );
        let opening_name = escape(&opening.name);
        let opening_shape = if self.options.include_geometry {
            mesh.and_then(|m| self.emit_shape(m, &[ResolvedStyle::Project(opening.material)]))
        } else {
            None
        };
        let opening_rep = opening_shape.map_or_else(|| "$".to_string(), |id| format!("#{id}"));
        let opening_id = self.step.add(format!(
            "IFCOPENINGELEMENT({opening_guid},$,{opening_name},$,$,#{place},{opening_rep},$,$)",
            place = self.element_place
        ));

        let (ifc_type, predefined) = match kind {
            crate::model::OpeningKind::Door => ("IFCDOOR", ".DOOR."),
            crate::model::OpeningKind::Window => ("IFCWINDOW", ".WINDOW."),
            crate::model::OpeningKind::Void => {
                if let Some(host_product) = self.product_by_element.get(host_wall).copied() {
                    let voids_guid = format!(
                        "'{}'",
                        global_id(&self.seed, "IFCRELVOIDSELEMENT", opening.id)
                    );
                    self.step.add(format!(
                        "IFCRELVOIDSELEMENT({voids_guid},$,$,$,#{host_product},#{opening_id})"
                    ));
                } else {
                    self.warnings.push(format!(
                        "opening {} skipped host relation: missing wall {}",
                        opening.id, host_wall
                    ));
                }
                return;
            }
        };
        let element_guid = format!("'{}'", global_id(&self.seed, ifc_type, opening.id));
        let element_name = escape(&opening.name);
        let element_shape = if self.options.include_geometry {
            mesh.and_then(|m| self.emit_shape(m, &[ResolvedStyle::Project(opening.material)]))
        } else {
            None
        };
        let element_rep = element_shape.map_or_else(|| "$".to_string(), |id| format!("#{id}"));
        let element_id = self.step.add(format!(
            "{ifc_type}({element_guid},$,{element_name},$,$,#{place},{element_rep},$,{height},{width},{predefined},.NOTDEFINED.,$)",
            place = self.element_place,
            height = num(*height),
            width = num(*width)
        ));
        self.emit_element_property_sets(opening, element_id);

        if let Some(host_product) = self.product_by_element.get(host_wall).copied() {
            let voids_guid = format!(
                "'{}'",
                global_id(&self.seed, "IFCRELVOIDSELEMENT", opening.id)
            );
            self.step.add(format!(
                "IFCRELVOIDSELEMENT({voids_guid},$,$,$,#{host_product},#{opening_id})"
            ));
            let fills_guid = format!(
                "'{}'",
                global_id(&self.seed, "IFCRELFILLSELEMENT", opening.id)
            );
            self.step.add(format!(
                "IFCRELFILLSELEMENT({fills_guid},$,$,$,#{opening_id},#{element_id})"
            ));
        } else {
            self.warnings.push(format!(
                "opening {} skipped host relation: missing wall {}",
                opening.id, host_wall
            ));
        }
        contained.entry(opening.story).or_default().push(element_id);
    }

    /// Group grid axes per storey into a single IFC4 `IFCGRID` whose `UAxes`
    /// (attribute 8) and `VAxes` (attribute 9) are both required non-empty
    /// lists. A storey with axes in only one direction cannot form a legal
    /// grid, so it is reported as a warning instead of emitting `VAxes = $`.
    fn emit_grids(
        &mut self,
        grids: &BTreeMap<u32, Vec<(u64, crate::grid_element::GridElementSpec)>>,
        contained: &mut BTreeMap<u32, Vec<u64>>,
    ) {
        for (story, specs) in grids {
            if specs.is_empty() {
                continue;
            }
            let Some(story_data) = self.project.stories.iter().find(|s| s.id == *story) else {
                continue;
            };
            let elevation = self.project.elevation(*story);
            let mut u_specs: Vec<&crate::grid_element::GridElementSpec> = Vec::new();
            let mut v_specs: Vec<&crate::grid_element::GridElementSpec> = Vec::new();
            let mut first_axis: Option<(f64, f64)> = None;
            for (element_id, spec) in specs {
                let dx = spec.end.x - spec.start.x;
                let dy = spec.end.y - spec.start.y;
                if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 1e-9 && dy.abs() < 1e-9) {
                    self.warnings.push(format!(
                        "grid element {element_id} on story {story} has a degenerate axis; skipped"
                    ));
                    continue;
                }
                let reference = *first_axis.get_or_insert((dx, dy));
                // U axes run parallel to the first axis on this storey; V axes
                // are the axes that cross it at an angle. When the first axis
                // is horizontal this is simply "along X" vs "along Y", and it
                // also copes with a rotated grid.
                if are_parallel((dx, dy), reference) {
                    u_specs.push(spec);
                } else if are_orthogonal((dx, dy), reference) {
                    v_specs.push(spec);
                } else {
                    self.warnings.push(format!(
                        "grid element {element_id} on story {story} is neither parallel nor orthogonal to the first axis; skipped"
                    ));
                }
            }
            if u_specs.is_empty() || v_specs.is_empty() {
                self.warnings.push(format!(
                    "story {} grid skipped: requires both U and V axes (found {} U, {} V)",
                    story,
                    u_specs.len(),
                    v_specs.len()
                ));
                continue;
            }
            let mut u_refs = Vec::new();
            for spec in u_specs {
                u_refs.push(self.emit_grid_axis(spec, elevation));
            }
            let mut v_refs = Vec::new();
            for spec in v_specs {
                v_refs.push(self.emit_grid_axis(spec, elevation));
            }
            let guid = format!("'{}'", global_id(&self.seed, "IFCGRID", u64::from(*story)));
            let name = escape(&format!("{} 轴网", story_data.name));
            let grid_place = self.step.add(format!(
                "IFCLOCALPLACEMENT(#{},#{})",
                self.building_place, self.axis_cache
            ));
            let grid_id = self.step.add(format!(
                "IFCGRID({guid},$,{name},$,$,#{grid_place},$,{u_list},{v_list},$,$)",
                u_list = refs(&u_refs),
                v_list = refs(&v_refs)
            ));
            contained.entry(*story).or_default().push(grid_id);
        }
    }

    fn emit_grid_axis(
        &mut self,
        spec: &crate::grid_element::GridElementSpec,
        elevation: f64,
    ) -> u64 {
        let start = self.step.add(format!(
            "IFCCARTESIANPOINT(({},{},{}))",
            num(spec.start.x),
            num(spec.start.y),
            num(elevation)
        ));
        let end = self.step.add(format!(
            "IFCCARTESIANPOINT(({},{},{}))",
            num(spec.end.x),
            num(spec.end.y),
            num(elevation)
        ));
        let polyline = self.step.add(format!("IFCPOLYLINE((#{start},#{end}))"));
        let label = escape(&spec.label);
        self.step
            .add(format!("IFCGRIDAXIS({label},#{polyline},.T.)"))
    }

    fn emit_shape(&mut self, mesh: &SurfaceMesh, styles: &[ResolvedStyle]) -> Option<u64> {
        let face = self.emit_face_set(mesh)?;
        let style_ids: Vec<u64> = if styles.is_empty() {
            vec![]
        } else {
            styles.iter().map(|style| self.emit_style(style)).collect()
        };
        let style_list = if style_ids.is_empty() {
            // A styled face set without a style is still legal; keep a stable
            // fallback so every exported solid has auditable colour.
            let fallback = ResolvedStyle::Project(SurfaceId(0));
            format!("#{}", self.emit_style(&fallback))
        } else {
            style_ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        self.step
            .add(format!("IFCSTYLEDITEM(#{face},({style_list}),$)"));
        let rep = self.step.add(format!(
            "IFCSHAPEREPRESENTATION(#{context},'Body','Tessellation',(#{face}))",
            context = self.geom_context
        ));
        Some(
            self.step
                .add(format!("IFCPRODUCTDEFINITIONSHAPE($,$,(#{rep}))")),
        )
    }

    fn emit_face_set(&mut self, mesh: &SurfaceMesh) -> Option<u64> {
        let mut vertices: Vec<[f64; 3]> = Vec::new();
        let mut index: HashMap<[i64; 3], usize> = HashMap::new();
        let mut triangles: Vec<[usize; 3]> = Vec::new();
        for triangle in &mesh.triangles {
            if triangle.iter().any(|p| !p.is_finite()) {
                continue;
            }
            let mut local = [0usize; 3];
            for (slot, point) in triangle.iter().enumerate() {
                let key = [quantize(point.x), quantize(point.y), quantize(point.z)];
                let next = vertices.len();
                let id = *index.entry(key).or_insert_with(|| {
                    vertices.push([point.x, point.y, point.z]);
                    next
                });
                local[slot] = id;
            }
            if local[0] == local[1] || local[1] == local[2] || local[0] == local[2] {
                continue;
            }
            triangles.push(local);
        }
        if triangles.is_empty() {
            return None;
        }
        let coordinate_items: Vec<String> = vertices
            .iter()
            .map(|v| format!("({},{},{})", num(v[0]), num(v[1]), num(v[2])))
            .collect();
        let coordinates = list(&coordinate_items);
        let point_list = self
            .step
            .add(format!("IFCCARTESIANPOINTLIST3D({coordinates})"));
        let coord_index: Vec<String> = triangles
            .iter()
            .map(|t| format!("({},{},{})", t[0] + 1, t[1] + 1, t[2] + 1))
            .collect();
        let coord_index = list(&coord_index);
        Some(self.step.add(format!(
            "IFCTRIANGULATEDFACESET(#{point_list},$,$,{coord_index},$)"
        )))
    }

    fn emit_style(&mut self, style: &ResolvedStyle) -> u64 {
        match style {
            ResolvedStyle::Project(surface) => self.emit_project_style(*surface),
            ResolvedStyle::Custom {
                key,
                name,
                color,
                transparency,
            } => {
                if let Some(id) = self.custom_style_cache.get(key).copied() {
                    return id;
                }
                let rgb = self.step.add(format!(
                    "IFCCOLOURRGB($,{}, {}, {})",
                    num(f64::from(color[0]) / 255.0),
                    num(f64::from(color[1]) / 255.0),
                    num(f64::from(color[2]) / 255.0)
                ));
                let rendering = self.step.add(format!(
                    "IFCSURFACESTYLERENDERING(#{rgb},{},$,$,$,$,$,$,.NOTDEFINED.)",
                    num(*transparency)
                ));
                let style_id = self.step.add(format!(
                    "IFCSURFACESTYLE({},.BOTH.,(#{rendering}))",
                    escape(name)
                ));
                self.custom_style_cache.insert(key.clone(), style_id);
                style_id
            }
        }
    }

    fn emit_project_style(&mut self, surface: SurfaceId) -> u64 {
        if let Some(id) = self.style_cache.get(&surface.0).copied() {
            return id;
        }
        let (name, color, transparency) = match self.project.surfaces.surface(surface) {
            Some(s) => (s.name.clone(), s.color, s.transparency),
            None => (format!("Surface {}", surface.0), [128u8, 128u8, 128u8], 0),
        };
        let red = num(f64::from(color[0]) / 255.0);
        let green = num(f64::from(color[1]) / 255.0);
        let blue = num(f64::from(color[2]) / 255.0);
        let transparency = num(f64::from(transparency) / 100.0);
        let rgb = self
            .step
            .add(format!("IFCCOLOURRGB($,{red},{green},{blue})"));
        let rendering = self.step.add(format!(
            "IFCSURFACESTYLERENDERING(#{rgb},{transparency},$,$,$,$,$,$,.NOTDEFINED.)"
        ));
        let style = self.step.add(format!(
            "IFCSURFACESTYLE({},.BOTH.,(#{rendering}))",
            escape(&name)
        ));
        self.style_cache.insert(surface.0, style);
        style
    }

    fn render(&self) -> String {
        let options = self.options;
        let mut out = String::with_capacity(256 + self.step.entities.len() * 160);
        out.push_str("ISO-10303-21;\n");
        out.push_str("HEADER;\n");
        out.push_str(&format!(
            "FILE_DESCRIPTION(({}),'2;1');\n",
            escape(&options.description)
        ));
        out.push_str(&format!(
            "FILE_NAME({},{},({}),({}),{},{},'');\n",
            escape(&options.resolved_file_name()),
            escape(&options.resolved_timestamp()),
            escape(&options.author),
            escape(&options.organization),
            escape(&options.application),
            escape("OpenArchi")
        ));
        out.push_str("FILE_SCHEMA(('IFC4'));\n");
        out.push_str("ENDSEC;\n");
        out.push_str("DATA;\n");
        for (index, body) in self.step.entities.iter().enumerate() {
            out.push('#');
            out.push_str(&(index + 1).to_string());
            out.push('=');
            out.push_str(body);
            out.push_str(";\n");
        }
        out.push_str("ENDSEC;\n");
        out.push_str("END-ISO-10303-21;\n");
        out
    }
}

/// A resolved surface style used by one exported body. Project styles keep
/// their historic SurfaceId cache; GSM `DEFINE MATERIAL` entries carry their
/// real evaluation-local RGB and transparency.
#[derive(Clone, Debug)]
enum ResolvedStyle {
    Project(SurfaceId),
    Custom {
        key: String,
        name: String,
        color: [u8; 3],
        transparency: f64,
    },
}

/// Mesh plus the auditable style palette that belongs to one element.
#[derive(Clone, Debug)]
struct ElementVisual {
    mesh: SurfaceMesh,
    styles: Vec<ResolvedStyle>,
}

/// Map an OpenArchi element to its primary IFC4 entity. GSM objects whose
/// object or frozen definition name identifies a stair/spiral are exported as
/// `IFCSTAIR`; every other GSM object stays a building element proxy.
fn ifc_type_for_element(element: &Element) -> &'static str {
    if let Shape::GsmObject { spec } = &element.shape
        && gsm_is_stair(&element.name, &spec.bundle.definition().name)
    {
        return "IFCSTAIR";
    }
    ifc_type_for(&element.shape)
}

fn gsm_is_stair(object_name: &str, definition_name: &str) -> bool {
    [object_name, definition_name].iter().any(|name| {
        let lower = name.to_lowercase();
        lower.contains("stair") || lower.contains("spiral") || name.contains("楼梯")
    })
}

/// Map an OpenArchi shape to its primary IFC4 entity.
fn ifc_type_for(shape: &Shape) -> &'static str {
    match shape {
        Shape::Wall { .. } => "IFCWALL",
        Shape::Slab { .. } => "IFCSLAB",
        Shape::Column { .. } => "IFCCOLUMN",
        Shape::Beam { .. } => "IFCBEAM",
        Shape::Ramp { .. } => "IFCRAMP",
        Shape::Stair { .. } => "IFCSTAIR",
        Shape::Roof { .. } => "IFCROOF",
        Shape::CurtainWall { .. } => "IFCCURTAINWALL",
        Shape::Railing { .. } => "IFCRAILING",
        Shape::Zone { .. } => "IFCSPACE",
        _ => "IFCBUILDINGELEMENTPROXY",
    }
}

/// Attributes that follow the representation for each primary entity type.
fn extra_attributes(ifc_type: &str) -> &'static str {
    match ifc_type {
        "IFCSPACE" => "$,.ELEMENT.,.NOTDEFINED.,$",
        "IFCBUILDINGELEMENTPROXY" => "$,$",
        _ => "$,.NOTDEFINED.",
    }
}

/// Derive tessellated body meshes and their style palettes for every solid
/// element, reusing the shared viewport/automation derivation pipeline so IFC
/// geometry matches the model.
fn collect_visuals(project: &Project) -> HashMap<u64, ElementVisual> {
    let mut visuals = HashMap::new();
    let mut cache = DerivationCache::default();
    let Ok(mut read) = cache.read(project, 0, 0) else {
        return visuals;
    };
    for element in &project.elements {
        if element.worksheet.is_some() {
            continue;
        }
        if matches!(
            element.shape,
            Shape::Opening { .. } | Shape::Drafting { .. } | Shape::Polyline { .. }
        ) {
            continue;
        }
        if let Ok(handle) = read.source(element.id) {
            let source = handle.source.as_ref();
            let mesh = crate::viewpoint_projections::source_surface_mesh(source);
            let styles = match source {
                GeometrySource::GsmObject(derived) => gsm_styles(derived),
                _ => Vec::new(),
            };
            if let Some(mesh) = mesh
                && !mesh.triangles.is_empty()
            {
                visuals.insert(element.id, ElementVisual { mesh, styles });
            }
        }
    }
    visuals
}

/// Collect the real GSM `DEFINE MATERIAL` surfaces used by an object, in first
/// deterministic triangle order. Project-bound material bindings are kept too.
fn gsm_styles(derived: &crate::gsm::instance::Derived) -> Vec<ResolvedStyle> {
    let mut palette: HashMap<u32, &CustomMaterial> = HashMap::new();
    for material in &derived.custom_materials {
        palette.insert(material.surface.0, material);
    }
    let mut seen = BTreeSet::new();
    let mut styles = Vec::new();
    for material in &derived.triangle_materials {
        let Some(surface) = material else {
            continue;
        };
        if !seen.insert(surface.0) {
            continue;
        }
        if surface.0 >= CUSTOM_SURFACE_BASE {
            if let Some(custom) = palette.get(&surface.0) {
                styles.push(ResolvedStyle::Custom {
                    key: custom_style_key(custom),
                    name: custom.name.clone(),
                    color: custom_rgb(custom.color),
                    transparency: custom.transparency.clamp(0., 1.),
                });
            }
        } else {
            styles.push(ResolvedStyle::Project(*surface));
        }
    }
    styles
}

fn custom_rgb(color: [f64; 3]) -> [u8; 3] {
    color.map(|value| (value.clamp(0., 1.) * 255.0).round() as u8)
}

fn custom_style_key(material: &CustomMaterial) -> String {
    format!(
        "gsm:{}:{:?}:{:.6}",
        material.name,
        custom_rgb(material.color),
        material.transparency
    )
}

// ---------------------------------------------------------------------------
// STEP-21 / IFC4 structural validator
// ---------------------------------------------------------------------------

struct ParsedEntity {
    id: u64,
    ty: String,
    args: String,
    refs: Vec<u64>,
}

/// Parse and structurally validate a generated IFC4 STEP-21 document.
pub fn validate_ifc4_text(step: &str) -> Result<IfcValidationReport, Vec<String>> {
    let mut errors = Vec::new();
    if !step.starts_with("ISO-10303-21;") {
        errors.push("missing ISO-10303-21 file opener".to_string());
    }
    if !step.trim_end().ends_with("END-ISO-10303-21;") {
        errors.push("missing END-ISO-10303-21 terminator".to_string());
    }
    if !step.contains("FILE_SCHEMA(('IFC4'))") {
        errors.push("missing FILE_SCHEMA(('IFC4')) declaration".to_string());
    }

    let mut parsed: Vec<ParsedEntity> = Vec::new();
    let mut defined: BTreeMap<u64, bool> = BTreeMap::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut max_id = 0u64;

    let mut in_data = false;
    for raw in step.lines() {
        let line = raw.trim();
        if line == "DATA;" {
            in_data = true;
            continue;
        }
        if !in_data {
            continue;
        }
        if line == "ENDSEC;" || line == "END-ISO-10303-21;" {
            in_data = false;
            continue;
        }
        if !line.starts_with('#') {
            continue;
        }
        let Some((id, ty, args)) = parse_entity_line(line) else {
            errors.push(format!("malformed entity line: {line}"));
            continue;
        };
        if id == 0 {
            errors.push(format!("entity id must be a positive integer: {line}"));
        }
        if defined.insert(id, true).is_some() {
            errors.push(format!("duplicate entity id #{id}"));
        }
        max_id = max_id.max(id);
        *counts.entry(ty.clone()).or_insert(0) += 1;
        let refs = collect_refs(&args);
        parsed.push(ParsedEntity { id, ty, args, refs });
    }

    for entity in &parsed {
        for reference in &entity.refs {
            if !defined.contains_key(reference) {
                errors.push(format!(
                    "undefined reference #{reference} used by #{} {}",
                    entity.id, entity.ty
                ));
            }
        }
    }

    let project_count = *counts.get("IFCPROJECT").unwrap_or(&0);
    let building_count = *counts.get("IFCBUILDING").unwrap_or(&0);
    let storey_count = *counts.get("IFCBUILDINGSTOREY").unwrap_or(&0);
    let triangulated_face_set_count = *counts.get("IFCTRIANGULATEDFACESET").unwrap_or(&0);
    let rel_voids_count = *counts.get("IFCRELVOIDSELEMENT").unwrap_or(&0);
    let rel_fills_count = *counts.get("IFCRELFILLSELEMENT").unwrap_or(&0);
    if project_count != 1 {
        errors.push(format!(
            "expected exactly one IfcProject, found {project_count}"
        ));
    }
    if building_count < 1 {
        errors.push("expected at least one IfcBuilding".to_string());
    }
    if storey_count < 1 {
        errors.push("expected at least one IfcBuildingStorey".to_string());
    }

    // Vertex counts for point lists, used to bound triangulated face indices.
    let mut vertex_counts: BTreeMap<u64, usize> = BTreeMap::new();
    let mut vertex_count = 0usize;
    for entity in &parsed {
        if entity.ty == "IFCCARTESIANPOINTLIST3D" {
            let args = split_top_level(&entity.args);
            if args.len() != 1 {
                errors.push(format!(
                    "IfcCartesianPointList3D #{} must have exactly 1 attribute in IFC4, found {}",
                    entity.id,
                    args.len()
                ));
            }
            if let Some(first) = args.first() {
                let count = count_coord_tuples(first);
                vertex_counts.insert(entity.id, count);
                vertex_count += count;
            }
        }
    }

    let type_by_id: BTreeMap<u64, String> = parsed
        .iter()
        .map(|entity| (entity.id, entity.ty.clone()))
        .collect();
    let mut triangle_count = 0usize;
    let mut grid_ids: BTreeSet<u64> = BTreeSet::new();
    let mut contained_products: BTreeSet<u64> = BTreeSet::new();

    for entity in &parsed {
        let args = split_top_level(&entity.args);

        // (a) STEP string literal lexical validity.
        if let Err(message) = check_step_strings(&entity.args) {
            errors.push(format!(
                "{} #{} has a malformed string literal: {message}",
                entity.ty, entity.id
            ));
        }
        // (b) STEP numeric and enumeration literal lexical validity.
        if let Err(message) = check_step_literals(&entity.args) {
            errors.push(format!(
                "{} #{} has a malformed literal: {message}",
                entity.ty, entity.id
            ));
        }
        // (c) Every root entity that owns a GlobalId must carry a 22-character
        // IfcGloballyUniqueId whose first character encodes only 2 bits.
        if entity_has_global_id(&entity.ty) {
            match args.first() {
                Some(value) => {
                    if let Err(message) = check_global_id(value) {
                        errors.push(format!("{} #{}: {message}", entity.ty, entity.id));
                    }
                }
                None => errors.push(format!(
                    "{} #{} is missing its GlobalId attribute",
                    entity.ty, entity.id
                )),
            }
        }

        match entity.ty.as_str() {
            "IFCGRID" => {
                grid_ids.insert(entity.id);
                if args.len() != 11 {
                    errors.push(format!(
                        "IfcGrid #{} must have exactly 11 attributes in IFC4 (UAxes is attribute 8, VAxes attribute 9), found {}",
                        entity.id,
                        args.len()
                    ));
                }
                if args.len() >= 9 {
                    for (label, slot) in [("UAxes", 7usize), ("VAxes", 8usize)] {
                        match parse_ref_list(&args[slot]) {
                            Some(axis_ids) => {
                                for axis_id in axis_ids {
                                    if let Some(ty) = type_by_id.get(&axis_id)
                                        && ty != "IFCGRIDAXIS"
                                    {
                                        errors.push(format!(
                                            "IfcGrid #{} {label} references #{axis_id} which is {ty}, expected IFCGRIDAXIS",
                                            entity.id
                                        ));
                                    }
                                }
                            }
                            None => errors.push(format!(
                                "IfcGrid #{} {label} must be a non-empty list of IfcGridAxis references",
                                entity.id
                            )),
                        }
                    }
                }
            }
            "IFCRELCONTAINEDINSPATIALSTRUCTURE" => {
                if let Some(related) = args.get(4) {
                    for id in collect_refs(related) {
                        contained_products.insert(id);
                    }
                }
            }
            "IFCRELVOIDSELEMENT" => {
                if args.len() < 6 {
                    errors.push(format!(
                        "IfcRelVoidsElement #{} must carry RelatingBuildingElement (5) and RelatedOpeningElement (6)",
                        entity.id
                    ));
                } else {
                    check_element_reference(
                        &mut errors,
                        "IfcRelVoidsElement",
                        entity.id,
                        "RelatingBuildingElement",
                        &args[4],
                        &type_by_id,
                        ReferenceRole::BuildingElement,
                    );
                    check_element_reference(
                        &mut errors,
                        "IfcRelVoidsElement",
                        entity.id,
                        "RelatedOpeningElement",
                        &args[5],
                        &type_by_id,
                        ReferenceRole::Opening,
                    );
                }
            }
            "IFCRELFILLSELEMENT" => {
                if args.len() < 6 {
                    errors.push(format!(
                        "IfcRelFillsElement #{} must carry RelatingOpeningElement (5) and RelatedBuildingElement (6)",
                        entity.id
                    ));
                } else {
                    check_element_reference(
                        &mut errors,
                        "IfcRelFillsElement",
                        entity.id,
                        "RelatingOpeningElement",
                        &args[4],
                        &type_by_id,
                        ReferenceRole::Opening,
                    );
                    check_element_reference(
                        &mut errors,
                        "IfcRelFillsElement",
                        entity.id,
                        "RelatedBuildingElement",
                        &args[5],
                        &type_by_id,
                        ReferenceRole::BuildingElement,
                    );
                }
            }
            "IFCTRIANGULATEDFACESET" => {
                if args.len() < 4 {
                    errors.push(format!(
                        "IfcTriangulatedFaceSet #{} has too few attributes",
                        entity.id
                    ));
                } else {
                    let coordinate_ref = parse_ref_token(&args[0]);
                    let bound = coordinate_ref.and_then(|id| vertex_counts.get(&id).copied());
                    match bound {
                        Some(count) if count > 0 => {
                            let indices = parse_integers(&args[3]);
                            triangle_count += indices.len() / 3;
                            for value in indices {
                                if value < 1 || value as usize > count {
                                    errors.push(format!(
                                        "IfcTriangulatedFaceSet #{} index {value} out of range 1..={count}",
                                        entity.id
                                    ));
                                    break;
                                }
                            }
                        }
                        _ => errors.push(format!(
                            "IfcTriangulatedFaceSet #{} does not reference a valid point list",
                            entity.id
                        )),
                    }
                }
            }
            _ => {}
        }
    }

    // (e) Every IfcGrid must be contained in a storey, never free-floating.
    for grid_id in &grid_ids {
        if !contained_products.contains(grid_id) {
            errors.push(format!(
                "IfcGrid #{grid_id} is not referenced by any IFCRELCONTAINEDINSPATIALSTRUCTURE"
            ));
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(IfcValidationReport {
        total_entities: parsed.len(),
        type_counts: counts,
        project_count,
        building_count,
        storey_count,
        triangulated_face_set_count,
        rel_voids_count,
        rel_fills_count,
        triangle_count,
        vertex_count,
        max_id,
    })
}

/// Parse a bare STEP reference token such as `#12`.
fn parse_ref_token(token: &str) -> Option<u64> {
    let token = token.trim();
    let rest = token.strip_prefix('#')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse::<u64>().ok()
}

/// Parse a parenthesised, non-empty list of references such as `(#3,#4)`.
fn parse_ref_list(token: &str) -> Option<Vec<u64>> {
    let trimmed = token.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('(') || !trimmed.ends_with(')') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut out = Vec::new();
    for item in split_top_level(inner) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        out.push(parse_ref_token(item)?);
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Lexical check for STEP string literals: quotes must pair up with `''` as
/// the only escape, and a closing quote may only be followed by a separator.
/// This rejects double-wrapped names such as `''Site''`.
fn check_step_strings(args: &str) -> Result<(), String> {
    let chars: Vec<char> = args.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '\'' {
            i += 1;
            continue;
        }
        i += 1;
        let mut closed = false;
        while i < chars.len() {
            if chars[i] == '\'' {
                if i + 1 < chars.len() && chars[i + 1] == '\'' {
                    i += 2;
                    continue;
                }
                i += 1;
                closed = true;
                break;
            }
            if chars[i] == '\n' || chars[i] == '\r' {
                return Err("raw newline inside a string literal".to_string());
            }
            i += 1;
        }
        if !closed {
            return Err("unterminated string literal".to_string());
        }
        if i < chars.len() {
            let next = chars[i];
            if next != ',' && next != ')' && !next.is_whitespace() {
                return Err(format!("unexpected character `{next}` after closing quote"));
            }
        }
    }
    Ok(())
}

/// Lexical check for STEP numeric and enumeration literals outside strings.
fn check_step_literals(args: &str) -> Result<(), String> {
    let chars: Vec<char> = args.chars().collect();
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\'' {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if i + 1 < chars.len() && chars[i + 1] == '\'' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if ch == '(' {
            if !current.is_empty() {
                // Allow STEP typed-value wrappers such as IFCBOOLEAN(.T.) or IFCLABEL('...').
                if current.starts_with("IFC")
                    && current.len() >= 4
                    && current
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                {
                    current.clear();
                } else {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            i += 1;
            continue;
        }
        if ch == ')' || ch == ',' || ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            i += 1;
            continue;
        }
        current.push(ch);
        i += 1;
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    for token in &tokens {
        validate_literal_token(token)?;
    }
    Ok(())
}

fn validate_literal_token(token: &str) -> Result<(), String> {
    if token == "$" || token == "*" {
        return Ok(());
    }
    if token.starts_with('#') {
        return if parse_ref_token(token).is_some() {
            Ok(())
        } else {
            Err(format!("malformed reference `{token}`"))
        };
    }
    if token.starts_with('.') {
        if token.len() >= 3
            && token.ends_with('.')
            && token[1..token.len() - 1]
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return Ok(());
        }
        if is_step_real(token) {
            return Ok(());
        }
        return Err(format!("malformed enumeration literal `{token}`"));
    }
    if token.chars().all(|c| c.is_ascii_digit()) {
        return Ok(());
    }
    if token
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'E' | 'e'))
    {
        if is_step_real(token) {
            return Ok(());
        }
        return Err(format!("malformed numeric literal `{token}`"));
    }
    if token.eq_ignore_ascii_case("nan")
        || token.eq_ignore_ascii_case("inf")
        || token.eq_ignore_ascii_case("infinity")
    {
        return Err(format!("non-finite numeric literal `{token}`"));
    }
    Err(format!("unexpected literal `{token}`"))
}

/// True when `token` is a well-formed STEP real literal with exactly one
/// decimal point, e.g. `0.`, `3.2`, `-0.1`, `1.0E-5`. `3.2.` is rejected.
fn is_step_real(token: &str) -> bool {
    let bytes = token.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut digits_before = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits_before += 1;
    }
    if i >= bytes.len() || bytes[i] != b'.' {
        return false;
    }
    i += 1;
    let mut digits_after = 0usize;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        digits_after += 1;
    }
    if digits_before == 0 && digits_after == 0 {
        return false;
    }
    if i < bytes.len() && (bytes[i] == b'E' || bytes[i] == b'e') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut exponent_digits = 0usize;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            exponent_digits += 1;
        }
        if exponent_digits == 0 {
            return false;
        }
    }
    i == bytes.len()
}

fn entity_has_global_id(ty: &str) -> bool {
    matches!(
        ty,
        "IFCPROJECT"
            | "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCWALL"
            | "IFCSLAB"
            | "IFCCOLUMN"
            | "IFCBEAM"
            | "IFCRAMP"
            | "IFCSTAIR"
            | "IFCROOF"
            | "IFCCURTAINWALL"
            | "IFCRAILING"
            | "IFCDOOR"
            | "IFCWINDOW"
            | "IFCOPENINGELEMENT"
            | "IFCSPACE"
            | "IFCBUILDINGELEMENTPROXY"
            | "IFCGRID"
            | "IFCPROPERTYSET"
    ) || ty.starts_with("IFCREL")
}

fn is_building_element_type(ty: &str) -> bool {
    matches!(
        ty,
        "IFCWALL"
            | "IFCWALLSTANDARDCASE"
            | "IFCSLAB"
            | "IFCCOLUMN"
            | "IFCBEAM"
            | "IFCRAMP"
            | "IFCSTAIR"
            | "IFCROOF"
            | "IFCCURTAINWALL"
            | "IFCRAILING"
            | "IFCDOOR"
            | "IFCWINDOW"
            | "IFCSPACE"
            | "IFCBUILDINGELEMENTPROXY"
    )
}

/// Validate a 22-character IfcGloballyUniqueId string literal.
fn check_global_id(value: &str) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('\'') || !trimmed.ends_with('\'') {
        return Err(format!("GlobalId is not a string literal: `{trimmed}`"));
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    if inner.len() != 22 {
        return Err(format!(
            "GlobalId `{inner}` must be 22 characters, found {}",
            inner.len()
        ));
    }
    if let Some(bad) = inner
        .chars()
        .find(|c| !c.is_ascii() || !IFC_ALPHABET.contains(&(*c as u8)))
    {
        return Err(format!(
            "GlobalId `{inner}` contains illegal character `{bad}`"
        ));
    }
    let first = inner.chars().next().unwrap_or('?');
    if !('0'..='3').contains(&first) {
        return Err(format!(
            "GlobalId `{inner}` must start with '0'..'3', found `{first}`"
        ));
    }
    Ok(())
}

enum ReferenceRole {
    BuildingElement,
    Opening,
}

fn check_element_reference(
    errors: &mut Vec<String>,
    rel_type: &str,
    rel_id: u64,
    slot_name: &str,
    token: &str,
    type_by_id: &BTreeMap<u64, String>,
    role: ReferenceRole,
) {
    let Some(target_id) = parse_ref_token(token) else {
        errors.push(format!(
            "{rel_type} #{rel_id} {slot_name} must be an entity reference, found `{}`",
            token.trim()
        ));
        return;
    };
    let Some(target_type) = type_by_id.get(&target_id) else {
        return;
    };
    let valid = match role {
        ReferenceRole::Opening => target_type == "IFCOPENINGELEMENT",
        ReferenceRole::BuildingElement => is_building_element_type(target_type),
    };
    if !valid {
        let expected = match role {
            ReferenceRole::Opening => "IFCOPENINGELEMENT",
            ReferenceRole::BuildingElement => "a building element",
        };
        errors.push(format!(
            "{rel_type} #{rel_id} {slot_name} #{target_id} is {target_type}, expected {expected}"
        ));
    }
}

fn parse_entity_line(line: &str) -> Option<(u64, String, String)> {
    let line = line.trim_end_matches(';').trim();
    let eq = line.find('=')?;
    let id = line[1..eq].trim().parse::<u64>().ok()?;
    let body = line[eq + 1..].trim();
    let open = body.find('(')?;
    let close = body.rfind(')')?;
    if close <= open {
        return None;
    }
    let ty = body[..open].trim().to_ascii_uppercase();
    let args = body[open + 1..close].to_string();
    Some((id, ty, args))
}

/// Split top-level comma-separated STEP attributes, respecting parentheses and
/// single-quoted strings (with `''` escapes).
fn split_top_level(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_string {
            current.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    current.push(chars.next().unwrap());
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => {
                in_string = true;
                current.push(ch);
            }
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                out.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    if !current.trim().is_empty() || !out.is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

/// Collect every `#id` reference in an argument list, skipping quoted strings.
fn collect_refs(input: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let ch = bytes[i];
        if in_string {
            if ch == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_string = false;
            }
            i += 1;
            continue;
        }
        if ch == b'\'' {
            in_string = true;
            i += 1;
            continue;
        }
        if ch == b'#' {
            let mut j = i + 1;
            let mut value = 0u64;
            let mut any = false;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                any = true;
                value = value * 10 + u64::from(bytes[j] - b'0');
                j += 1;
            }
            if any {
                out.push(value);
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// Count coordinate tuples in an IfcCartesianPointList3D coordinate argument.
fn count_coord_tuples(coordinates: &str) -> usize {
    let mut depth = 0i32;
    let mut count = 0usize;
    let mut in_string = false;
    for ch in coordinates.chars() {
        if in_string {
            if ch == '\'' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '\'' => in_string = true,
            '(' => {
                depth += 1;
                if depth == 2 {
                    count += 1;
                }
            }
            ')' => depth -= 1,
            _ => {}
        }
    }
    count
}

fn parse_integers(input: &str) -> Vec<i64> {
    let mut out = Vec::new();
    let mut current = String::new();
    for ch in input.chars() {
        if ch.is_ascii_digit() || (ch == '-' && current.is_empty()) {
            current.push(ch);
        } else {
            if !current.is_empty() {
                if let Ok(value) = current.parse::<i64>() {
                    out.push(value);
                }
                current.clear();
            }
        }
    }
    if !current.is_empty()
        && let Ok(value) = current.parse::<i64>()
    {
        out.push(value);
    }
    out
}
