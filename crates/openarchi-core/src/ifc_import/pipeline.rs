//! External converter orchestration for simplified IFC import.
//!
//! License isolation boundary: this module only spawns an external process and
//! reads its stdout/files. It never links an IFC library, copies converter code
//! into this repository, or downloads a binary automatically.

use super::*;
use crate::model::{Material, Project, Shape, Story};
use crate::project_repository::conversion::run_bounded;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const IFC_CONVERTER_ENV: &str = "OPENARCHI_IFC_CLI";
pub const IFC_CONVERTER_BINARY: &str = "openbim-ifc";
pub const IFC_CONVERTER_DOWNLOAD_URL: &str = "https://github.com/openbimrs/ifc/releases";

const SELECT_QUERIES: &[(&str, &[&str])] = &[
    ("IfcBuildingStorey", &["Elevation"]),
    ("IfcGrid", &[]),
    ("IfcWall", &[]),
    ("IfcSlab", &[]),
    ("IfcColumn", &[]),
    ("IfcBeam", &[]),
    ("IfcSpace", &[]),
];

const SUPPORT_SELECT_QUERIES: &[(&str, &[&str])] = &[
    ("IfcProduct", &["Representation", "ObjectPlacement"]),
    ("IfcProductDefinitionShape", &["Representations"]),
    (
        "IfcShapeRepresentation",
        &["RepresentationIdentifier", "Items"],
    ),
    ("IfcStyledItem", &["Item", "Styles"]),
    ("IfcSurfaceStyle", &["Styles"]),
    ("IfcSurfaceStyleRendering", &["SurfaceColour"]),
    ("IfcColourRgb", &["Red", "Green", "Blue"]),
    (
        "IfcExtrudedAreaSolid",
        &["Position", "SweptArea", "ExtrudedDirection", "Depth"],
    ),
    ("IfcRectangleProfileDef", &["Position", "XDim", "YDim"]),
    ("IfcArbitraryClosedProfileDef", &["OuterCurve"]),
    ("IfcPolyline", &["Points"]),
    ("IfcCartesianPoint", &["Coordinates"]),
    ("IfcDirection", &["DirectionRatios"]),
    (
        "IfcLocalPlacement",
        &["PlacementRelTo", "RelativePlacement"],
    ),
    ("IfcAxis2Placement3D", &["Location", "Axis", "RefDirection"]),
    ("IfcAxis2Placement2D", &["Location", "RefDirection"]),
    ("IfcSIUnit", &["UnitType", "Prefix", "Name"]),
    ("IfcProject", &["Name"]),
    ("IfcSite", &["Name"]),
    ("IfcBuilding", &["Name"]),
    (
        "IfcRelContainedInSpatialStructure",
        &["RelatedElements", "RelatingStructure"],
    ),
    ("IfcRelAggregates", &["RelatedObjects", "RelatingObject"]),
    (
        "IfcRelVoidsElement",
        &["RelatingBuildingElement", "RelatedOpeningElement"],
    ),
    (
        "IfcRelFillsElement",
        &["RelatingOpeningElement", "RelatedBuildingElement"],
    ),
    (
        "IfcRelDefinesByProperties",
        &["RelatedObjects", "RelatingPropertyDefinition"],
    ),
    ("IfcPropertySet", &["HasProperties", "Name"]),
    ("IfcPropertySingleValue", &["Name", "NominalValue"]),
    ("IfcFacetedBrep", &["Outer"]),
    ("IfcClosedShell", &["CfsFaces"]),
    ("IfcFace", &["Bounds"]),
    ("IfcFaceBound", &["Bound", "Orientation"]),
    ("IfcPolyLoop", &["Polygon"]),
    ("IfcMappedItem", &["MappingSource", "MappingTarget"]),
    (
        "IfcRepresentationMap",
        &["MappingOrigin", "MappedRepresentation"],
    ),
    (
        "IfcCartesianTransformationOperator3D",
        &["Axis1", "Axis2", "Axis3", "LocalOrigin", "Scale"],
    ),
    ("IfcShellBasedSurfaceModel", &["SbsmBoundary"]),
    ("IfcOpenShell", &["CfsFaces"]),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IfcPipelineError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_url: Option<String>,
}

impl std::fmt::Display for IfcPipelineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for IfcPipelineError {}

fn converter_missing_error(detail: &str) -> IfcPipelineError {
    IfcPipelineError {
        code: "IFC_CONVERTER_NOT_FOUND".into(),
        message: format!(
            "No external openbim-ifc converter was found ({detail}). Install openbim-ifc and set {IFC_CONVERTER_ENV} to its path, or put '{IFC_CONVERTER_BINARY}' on PATH. Download page: {IFC_CONVERTER_DOWNLOAD_URL}. OpenArchi never downloads executables automatically."
        ),
        download_url: Some(IFC_CONVERTER_DOWNLOAD_URL.into()),
    }
}

fn canonical_executable(path: &Path) -> Option<PathBuf> {
    let candidate = if path.is_dir() {
        path.join(IFC_CONVERTER_BINARY)
    } else {
        path.to_path_buf()
    };
    fs::canonicalize(candidate)
        .ok()
        .filter(|path| path.is_file())
}

fn converter_binary_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "openbim-ifc.exe"
    } else {
        IFC_CONVERTER_BINARY
    }
}

fn resolve_ifc_converter_with(
    explicit: Option<&Path>,
    environment: Option<&std::ffi::OsStr>,
    path_value: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
) -> Result<PathBuf, IfcPipelineError> {
    if let Some(path) = explicit.filter(|path| !path.as_os_str().is_empty()) {
        return canonical_executable(path).ok_or_else(|| IfcPipelineError {
            code: "IFC_CONVERTER_NOT_FOUND".into(),
            message: format!(
                "The provided --cli path '{}' is not a readable executable. Download page: {IFC_CONVERTER_DOWNLOAD_URL}",
                path.display()
            ),
            download_url: Some(IFC_CONVERTER_DOWNLOAD_URL.into()),
        });
    }
    if let Some(raw) = environment
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        return canonical_executable(&path).ok_or_else(|| IfcPipelineError {
            code: "IFC_CONVERTER_NOT_FOUND".into(),
            message: format!(
                "{IFC_CONVERTER_ENV} points to '{}', which is not a readable executable. Download page: {IFC_CONVERTER_DOWNLOAD_URL}",
                path.display()
            ),
            download_url: Some(IFC_CONVERTER_DOWNLOAD_URL.into()),
        });
    }
    if let Some(path) = path_value {
        for dir in std::env::split_paths(path) {
            if let Some(found) = canonical_executable(&dir.join(IFC_CONVERTER_BINARY)) {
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
        "not found at --cli, OPENARCHI_IFC_CLI, PATH or ~/.cargo/bin/openbim-ifc",
    ))
}

/// Locate the external converter in this order: explicit `--cli` override,
/// `OPENARCHI_IFC_CLI`, PATH search, then the cross-platform cargo user bin
/// (`~/.cargo/bin/openbim-ifc`, where Finder-launched GUI apps still find a
/// cargo-installed converter without shell PATH). Never downloads anything.
pub fn resolve_ifc_converter(explicit: Option<&Path>) -> Result<PathBuf, IfcPipelineError> {
    let environment = std::env::var_os(IFC_CONVERTER_ENV);
    let path_value = std::env::var_os("PATH");
    let home = crate::platform::home_dir();
    resolve_ifc_converter_with(
        explicit,
        environment.as_deref(),
        path_value.as_deref(),
        home.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        crate::runtime_temp::runtime_dir(label)
    }

    fn fake_binary(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(
            path,
            b"#!/bin/sh
",
        )
        .unwrap();
    }

    #[test]
    fn ifc_converter_fallback_finds_cargo_bin_when_path_is_empty() {
        let root = scratch("ifc-converter-home");
        let home = root.join("home");
        let cargo_binary = home.join(".cargo/bin/openbim-ifc");
        fake_binary(&cargo_binary);
        let found = resolve_ifc_converter_with(None, None, None, Some(&home)).unwrap();
        assert_eq!(found, fs::canonicalize(&cargo_binary).unwrap());
    }

    #[test]
    fn ifc_converter_path_wins_before_cargo_bin_fallback() {
        let root = scratch("ifc-converter-path");
        let home = root.join("home");
        let cargo_binary = home.join(".cargo/bin/openbim-ifc");
        fake_binary(&cargo_binary);
        let path_dir = root.join("pathbin");
        let path_binary = path_dir.join("openbim-ifc");
        fake_binary(&path_binary);
        let path_env = std::ffi::OsString::from(&path_dir);
        let found = resolve_ifc_converter_with(None, None, Some(path_env.as_os_str()), Some(&home))
            .unwrap();
        assert_eq!(found, fs::canonicalize(&path_binary).unwrap());
    }

    #[test]
    fn ifc_converter_missing_lists_cargo_bin_fallback() {
        let root = scratch("ifc-converter-missing");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let err = resolve_ifc_converter_with(None, None, None, Some(&home)).unwrap_err();
        assert_eq!(err.code, "IFC_CONVERTER_NOT_FOUND");
        assert!(
            err.message.contains("~/.cargo/bin/openbim-ifc"),
            "{}",
            err.message
        );
    }

    #[test]
    fn ifc_path_filter_accepts_only_ifc_suffix() {
        assert!(super::super::ifc_path_allowed(Path::new("/tmp/a.ifc")));
        assert!(super::super::ifc_path_allowed(Path::new("/tmp/a.IFC")));
        assert!(!super::super::ifc_path_allowed(Path::new("/tmp/a.txt")));
        assert!(!super::super::ifc_path_allowed(Path::new("/tmp/a")));
    }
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
        Some("export") => 256 * 1024,
        Some("select") => 128 * 1024 * 1024,
        _ => 4096 * 1024,
    };
    run_bounded(executable, args, cwd, timeout, limit)
}

fn probe_tool(executable: &Path, timeout: Duration) -> ToolIdentity {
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
        license: "AGPL-3.0-or-later OR Commercial; external process only, no redistribution".into(),
    }
}

fn push_step(
    receipt: &mut ImportReceipt,
    step: &str,
    ok: bool,
    exit_code: Option<i32>,
    timed_out: bool,
    message: String,
) {
    receipt.steps.push(ImportStepReceipt {
        step: step.into(),
        ok,
        exit_code,
        timed_out,
        message,
    });
}

fn run_select_query(
    executable: &Path,
    source_arg: &str,
    cwd: &Path,
    timeout: Duration,
    class: &str,
    values: &[&str],
    receipt: &mut ImportReceipt,
) -> Vec<IfcEntityInput> {
    let mut select_args = vec![
        "select".into(),
        source_arg.to_owned(),
        class.into(),
        "--format".into(),
        "json".into(),
    ];
    for value in values {
        select_args.push("--value".into());
        select_args.push((*value).into());
    }
    match run_step(executable, &select_args, cwd, timeout) {
        Ok(capture) => {
            let (out, err) = capture_text(&capture);
            let ok = capture.exit_code == Some(0) && !capture.timed_out;
            match parse_select_entities(&out) {
                Ok(items) if ok => {
                    push_step(
                        receipt,
                        &format!("select:{class}"),
                        true,
                        capture.exit_code,
                        capture.timed_out,
                        format!("{} entities", items.len()),
                    );
                    items
                }
                Ok(_) => {
                    push_step(
                        receipt,
                        &format!("select:{class}"),
                        false,
                        capture.exit_code,
                        capture.timed_out,
                        err.lines()
                            .next()
                            .unwrap_or("select exited unsuccessfully")
                            .to_owned(),
                    );
                    Vec::new()
                }
                Err(error) => {
                    push_step(
                        receipt,
                        &format!("select:{class}"),
                        false,
                        capture.exit_code,
                        capture.timed_out,
                        error,
                    );
                    Vec::new()
                }
            }
        }
        Err(error) => {
            push_step(
                receipt,
                &format!("select:{class}"),
                false,
                None,
                false,
                format!("converter failed to start: {error}"),
            );
            Vec::new()
        }
    }
}

/// Run the external converter pipeline: validate -> tree -> select classes ->
/// export mesh. Validation findings stop the pipeline; later step failures are
/// recorded in the receipt and leave a partial import instead of aborting.
pub fn run_ifc_converter_pipeline(
    source: &Path,
    executable: &Path,
    timeout: Duration,
) -> MappedImport {
    let mut receipt = ImportReceipt {
        schema_version: IFC_IMPORT_SCHEMA_VERSION,
        source_file: source.to_string_lossy().into_owned(),
        tool: Some(probe_tool(executable, timeout)),
        status: "failed".into(),
        ..Default::default()
    };
    let source_arg = source.to_string_lossy().into_owned();
    let cwd = source
        .parent()
        .filter(|p| p.is_dir())
        .unwrap_or(Path::new("."));

    let validate_args = vec!["validate".into(), source_arg.clone()];
    match run_step(executable, &validate_args, cwd, timeout) {
        Ok(capture) => {
            let (out, err) = capture_text(&capture);
            let combined = if err.trim().is_empty() {
                out
            } else {
                format!("{out}\n{err}")
            };
            let validation = parse_validation_output(&combined, capture.exit_code);
            push_step(
                &mut receipt,
                "validate",
                validation.passed && !capture.timed_out,
                capture.exit_code,
                capture.timed_out,
                if validation.passed {
                    "IFC validation passed".into()
                } else {
                    validation
                        .output
                        .lines()
                        .next()
                        .unwrap_or("IFC validation findings")
                        .to_owned()
                },
            );
            receipt.validation = Some(validation);
            if !receipt.validation.as_ref().is_some_and(|v| v.passed) {
                receipt.status = "validation_failed".into();
                return MappedImport {
                    receipt,
                    ..Default::default()
                };
            }
        }
        Err(error) => {
            push_step(
                &mut receipt,
                "validate",
                false,
                None,
                false,
                format!("converter failed to start: {error}"),
            );
            receipt.status = "validation_failed".into();
            return MappedImport {
                receipt,
                ..Default::default()
            };
        }
    }

    let mut spatial_tree = SpatialTree::default();
    let tree_args = vec!["tree".into(), source_arg.clone(), "--elements".into()];
    match run_step(executable, &tree_args, cwd, timeout) {
        Ok(capture) => {
            let (out, err) = capture_text(&capture);
            let ok = capture.exit_code == Some(0) && !capture.timed_out;
            push_step(
                &mut receipt,
                "tree",
                ok,
                capture.exit_code,
                capture.timed_out,
                if ok {
                    format!("{:.0} tree bytes", out.len() as f64)
                } else {
                    err.lines().next().unwrap_or("tree failed").to_owned()
                },
            );
            if ok {
                spatial_tree = parse_spatial_tree(&out);
            }
        }
        Err(error) => push_step(
            &mut receipt,
            "tree",
            false,
            None,
            false,
            format!("converter failed to start: {error}"),
        ),
    }

    let mut entities = Vec::new();
    for (class, values) in SELECT_QUERIES {
        entities.extend(run_select_query(
            executable,
            &source_arg,
            cwd,
            timeout,
            class,
            values,
            &mut receipt,
        ));
    }
    let mut support_entities = Vec::new();
    for (class, values) in SUPPORT_SELECT_QUERIES {
        support_entities.extend(run_select_query(
            executable,
            &source_arg,
            cwd,
            timeout,
            class,
            values,
            &mut receipt,
        ));
    }

    let mut meshes = Vec::new();
    let temp = crate::runtime_temp::runtime_dir("ifc-import");
    let export_result = fs::create_dir_all(&temp)
        .map_err(|e| e.to_string())
        .and_then(|()| {
            let output = temp.join("mesh.obj");
            let export_args = vec![
                "export".into(),
                source_arg.clone(),
                output.to_string_lossy().into_owned(),
            ];
            let capture = run_step(executable, &export_args, cwd, timeout)
                .map_err(|e| format!("converter failed to start: {e}"))?;
            let (out, err) = capture_text(&capture);
            let ok = capture.exit_code == Some(0) && !capture.timed_out;
            let parsed: Result<Vec<IfcMeshRef>, String> = if ok {
                fs::read_to_string(&output)
                    .map(|text| {
                        let mut items = parse_obj_meshes(&text);
                        let mtl_path = output.with_extension("mtl");
                        if let Ok(mtl) = fs::read_to_string(&mtl_path) {
                            let colors = parse_mtl_colors(&mtl);
                            for item in &mut items {
                                if let Some(color) = item
                                    .material
                                    .as_deref()
                                    .and_then(|name| colors.get(name).copied())
                                {
                                    item.material_color = Some(color);
                                }
                            }
                        }
                        items
                    })
                    .map_err(|e| e.to_string())
            } else {
                Ok(Vec::new())
            };
            Ok::<
                (
                    crate::project_repository::conversion::ProcessCapture,
                    bool,
                    String,
                    Result<Vec<IfcMeshRef>, String>,
                ),
                String,
            >((
                capture,
                ok,
                if out.trim().is_empty() { err } else { out },
                parsed,
            ))
        });
    let _ = fs::remove_dir_all(&temp);
    match export_result {
        Ok((capture, ok, message, parsed)) => match parsed {
            Ok(items) if ok => {
                push_step(
                    &mut receipt,
                    "export",
                    true,
                    capture.exit_code,
                    capture.timed_out,
                    message.lines().next().unwrap_or("mesh exported").to_owned(),
                );
                meshes = items;
            }
            Ok(_) => push_step(
                &mut receipt,
                "export",
                false,
                capture.exit_code,
                capture.timed_out,
                message
                    .lines()
                    .next()
                    .unwrap_or("mesh export failed")
                    .to_owned(),
            ),
            Err(error) => push_step(
                &mut receipt,
                "export",
                true,
                capture.exit_code,
                capture.timed_out,
                format!("mesh exported but unreadable: {error}"),
            ),
        },
        Err(error) => push_step(&mut receipt, "export", false, None, false, error),
    }

    let input = IfcImportInput {
        spatial: spatial_tree,
        entities,
        support_entities,
        meshes,
    };
    let mut mapped = map_import(&input);
    let all_ok = receipt.steps.iter().all(|step| step.ok);
    mapped.receipt.source_file = receipt.source_file;
    mapped.receipt.tool = receipt.tool;
    mapped.receipt.validation = receipt.validation;
    mapped.receipt.steps = receipt.steps;
    mapped.receipt.status = if all_ok { "imported" } else { "partial" }.into();
    mapped
}

fn imported_surface(
    project: &mut Project,
    color: Option<[u8; 3]>,
    cache: &mut BTreeMap<[u8; 3], Material>,
) -> Material {
    let Some(color) = color else {
        return Material::Concrete;
    };
    if let Some(material) = cache.get(&color).copied() {
        return material;
    }
    let name = format!("IFC RGB #{:02X}{:02X}{:02X}", color[0], color[1], color[2]);
    let material = project
        .surfaces
        .find_by_name(&name)
        .unwrap_or_else(|| project.surfaces.add(name, color, 0));
    cache.insert(color, material);
    material
}

#[derive(Clone, Debug, Default)]
pub struct ImportBuildResult {
    pub project: Project,
    pub imported_ids: Vec<u64>,
    pub skipped: Vec<String>,
    pub parametric_rebuild_count: usize,
    pub mesh_fallback_count: usize,
    pub parametric_rebuild_by_type: BTreeMap<String, usize>,
    pub mesh_fallback_by_type: BTreeMap<String, usize>,
    pub fallback_issues: Vec<ImportIssue>,
}

fn resolve_stories(
    base: &Project,
    mapped: &MappedImport,
    replace_stories: bool,
) -> (Vec<Story>, BTreeMap<String, u32>) {
    let mut stories: Vec<Story> = if replace_stories && !mapped.stories.is_empty() {
        mapped
            .stories
            .iter()
            .map(|story| Story {
                id: story.id,
                name: story.name.clone(),
                elevation: story.elevation,
            })
            .collect()
    } else {
        base.stories.clone()
    };
    let mut by_name: BTreeMap<String, u32> = stories
        .iter()
        .map(|story| (story.name.clone(), story.id))
        .collect();
    for mapped_story in &mapped.stories {
        if by_name.contains_key(&mapped_story.name) {
            continue;
        }
        let next_id = stories.iter().map(|s| s.id).max().map_or(0, |id| id + 1);
        stories.push(Story {
            id: next_id,
            name: mapped_story.name.clone(),
            elevation: mapped_story.elevation,
        });
        by_name.insert(mapped_story.name.clone(), next_id);
    }
    if stories.is_empty() {
        stories.push(Story {
            id: 0,
            name: "Ground floor".into(),
            elevation: 0.0,
        });
        by_name.insert("Ground floor".into(), 0);
    }
    (stories, by_name)
}

/// Apply mapped mesh proxies to a project as one batch candidate. `fresh`
/// resets stories/elements (new `.openarchi.json`); otherwise the import is
/// merged into the existing project. Elements stay Morph mesh proxies only.
pub fn apply_import_to_project(
    base: &Project,
    mapped: &MappedImport,
    fresh: bool,
) -> ImportBuildResult {
    let (stories, by_name) = resolve_stories(base, mapped, fresh);
    let mut project = if fresh {
        let mut project = Project {
            name: base.name.clone(),
            stories: stories.clone(),
            elements: Vec::new(),
            next_id: 1,
            ..Project::default()
        };
        project.stories = stories.clone();
        project
    } else {
        let mut project = base.clone();
        project.stories = stories.clone();
        project
    };
    project.ifc_semantics = mapped.semantics.clone();
    project.rebuild_ifc_brep_display_cache();
    let default_story = project.stories.first().map_or(0, |s| s.id);
    let mut imported_ids = Vec::new();
    let mut skipped = Vec::new();
    let mut imported_surfaces: BTreeMap<[u8; 3], Material> = BTreeMap::new();
    let mut parametric_rebuild_count = 0usize;
    let mut mesh_fallback_count = 0usize;
    let mut parametric_rebuild_by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut mesh_fallback_by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut fallback_issues: Vec<ImportIssue> = Vec::new();
    for (index, proxy) in mapped.mesh_proxies.iter().enumerate() {
        let entity_type = proxy
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .unwrap_or_default();
        if entity_type == "IfcOpeningElement" {
            continue;
        }
        let story_id = proxy
            .story
            .as_ref()
            .and_then(|name| by_name.get(name).copied())
            .unwrap_or(default_story);
        let story_elevation = project.elevation(story_id);
        let label = proxy.name.clone().unwrap_or_else(|| {
            format!(
                "{} {}",
                proxy.entity_type.as_deref().unwrap_or("IFC"),
                proxy
                    .global_id
                    .clone()
                    .unwrap_or_else(|| format!("{:03}", index + 1))
            )
        });
        let material = imported_surface(&mut project, proxy.color, &mut imported_surfaces);
        let parametric_type = matches!(
            entity_type.as_str(),
            "IfcWall" | "IfcSlab" | "IfcColumn" | "IfcBeam"
        );
        let mut native = None;
        let mut contour = None;
        if parametric_type {
            match crate::ifc_import::parametric::reconstruct_shape(proxy, story_elevation) {
                Ok((shape, slab_contour)) => {
                    native = Some(shape);
                    contour = slab_contour;
                }
                Err(reason) => {
                    fallback_issues.push(ImportIssue {
                        entity_type: Some(entity_type.clone()),
                        global_id: proxy.global_id.clone(),
                        name: proxy.name.clone(),
                        reason: reason.clone(),
                    });
                }
            }
        }
        let (shape, is_parametric) = if let Some(shape) = native {
            (shape, true)
        } else {
            let spec = crate::morph::MorphSpec {
                vertices: proxy
                    .vertices
                    .iter()
                    .map(|[x, y, z]| [*x, *y, z - story_elevation])
                    .collect(),
                faces: proxy.faces.clone(),
            };
            if let Err(reason) = spec.validate() {
                skipped.push(format!(
                    "mesh proxy {} skipped: {reason}",
                    proxy
                        .name
                        .clone()
                        .or(proxy.global_id.clone())
                        .unwrap_or_else(|| format!("#{}", index + 1))
                ));
                continue;
            }
            (Shape::Morph { spec }, false)
        };
        let id = project.add(story_id, material, shape);
        if let Some(element) = project.elements.iter_mut().find(|e| e.id == id) {
            element.name = label;
            element.semantic_key = proxy.global_id.clone();
            element.scope = Some(match proxy.role {
                ProxyRole::SemanticElement => format!(
                    "ifc_import:{}",
                    proxy.entity_type.as_deref().unwrap_or("IfcElement")
                ),
                ProxyRole::SpaceReference => "ifc_space_reference".into(),
                ProxyRole::MeshOnly => format!(
                    "ifc_mesh_proxy:{}",
                    proxy.entity_type.as_deref().unwrap_or("IfcElement")
                ),
            });
            if is_parametric && let Some(contour) = contour {
                element.slab_contour = Some(contour);
            }
        }
        if is_parametric {
            parametric_rebuild_count += 1;
            *parametric_rebuild_by_type.entry(entity_type).or_insert(0) += 1;
        } else {
            mesh_fallback_count += 1;
            let key = if entity_type.is_empty() {
                "Unknown".to_owned()
            } else {
                entity_type
            };
            *mesh_fallback_by_type.entry(key).or_insert(0) += 1;
        }
        imported_ids.push(id);
    }
    let existing_semantic_keys: std::collections::BTreeSet<String> = project
        .elements
        .iter()
        .filter_map(|element| element.semantic_key.clone())
        .collect();
    let story_ids: std::collections::BTreeSet<u32> =
        project.stories.iter().map(|story| story.id).collect();
    let placeholders: Vec<(
        Option<String>,
        String,
        Option<String>,
        u32,
        crate::morph::MorphSpec,
        String,
    )> = project
        .ifc_brep_display
        .items
        .iter()
        .filter_map(|item| {
            let key = item
                .global_id
                .clone()
                .or_else(|| item.ifc_id.map(|id| id.to_string()))?;
            if existing_semantic_keys.contains(&key) {
                return None;
            }
            let story = item
                .story_id
                .filter(|id| story_ids.contains(id))
                .unwrap_or(default_story);
            let spec =
                crate::ifc_brep_display::bounding_box_morph_spec(item, project.elevation(story))?;
            let scope = match item.entity_type.as_str() {
                "IfcSpace" => "ifc_space_reference".to_owned(),
                other => format!("ifc_import:{other}"),
            };
            Some((
                Some(key),
                item.entity_type.clone(),
                item.name.clone(),
                story,
                spec,
                scope,
            ))
        })
        .collect();
    for (semantic_key, entity_type, name, story, spec, scope) in placeholders {
        let label = name.unwrap_or_else(|| {
            format!(
                "{} {}",
                entity_type,
                semantic_key.as_deref().unwrap_or_default()
            )
        });
        let id = project.add(story, Material::Concrete, Shape::Morph { spec });
        if let Some(element) = project.elements.iter_mut().find(|e| e.id == id) {
            element.name = label;
            element.semantic_key = semantic_key.clone();
            element.scope = Some(scope);
        }
        if let Some(key) = semantic_key.as_deref()
            && let Some(item) = project
                .ifc_brep_display
                .items
                .iter_mut()
                .find(|item| item.global_id.as_deref() == Some(key))
        {
            item.placeholder = true;
        }
        imported_ids.push(id);
    }

    ImportBuildResult {
        project,
        imported_ids,
        skipped,
        parametric_rebuild_count,
        mesh_fallback_count,
        parametric_rebuild_by_type,
        mesh_fallback_by_type,
        fallback_issues,
    }
}

#[derive(Clone, Debug)]
pub struct IfcImportRun {
    pub mapped: MappedImport,
    pub receipt: ImportReceipt,
    pub project: Option<Project>,
    pub imported_ids: Vec<u64>,
    pub converter_path: PathBuf,
}

/// End-to-end shared import used by both CLI and desktop: resolve converter,
/// run the external pipeline, then build the project unless validation failed.
pub fn import_ifc_file(
    source: &Path,
    explicit_converter: Option<&Path>,
    timeout: Duration,
    base: Option<&Project>,
    fresh: bool,
) -> Result<IfcImportRun, IfcPipelineError> {
    let executable = resolve_ifc_converter(explicit_converter)?;
    if !source.is_file() {
        return Err(IfcPipelineError {
            code: "IFC_SOURCE_NOT_FOUND".into(),
            message: format!("IFC source is not a readable file: {}", source.display()),
            download_url: None,
        });
    }
    let mut mapped = run_ifc_converter_pipeline(source, &executable, timeout);
    let validation_failed = mapped.receipt.status == "validation_failed";
    let mut project = None;
    let mut imported_ids = Vec::new();
    if !validation_failed {
        let base_project = base.cloned().unwrap_or_else(|| Project {
            name: source
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("IFC import")
                .to_owned(),
            ..Project::default()
        });
        let before_diff = base_project.clone();
        let built = apply_import_to_project(&base_project, &mapped, fresh);
        mapped.receipt.built_mesh_proxy_count = built.mesh_fallback_count;
        mapped.receipt.skipped_mesh_proxy_count = built.skipped.len();
        mapped.receipt.parametric_rebuild_count = built.parametric_rebuild_count;
        mapped.receipt.mesh_fallback_count = built.mesh_fallback_count;
        mapped.receipt.parametric_rebuild_by_type = built.parametric_rebuild_by_type.clone();
        mapped.receipt.mesh_fallback_by_type = built.mesh_fallback_by_type.clone();
        mapped.receipt.brep_display_count = built.project.ifc_brep_display.brep_display_count;
        mapped.receipt.brep_simplified_display_count =
            built.project.ifc_brep_display.simplified_display_count;
        mapped.receipt.fallback_issues = built.fallback_issues.clone();
        for issue in &built.fallback_issues {
            mapped.receipt.warnings.push(format!(
                "{} {} degraded to mesh proxy: {}",
                issue.entity_type.as_deref().unwrap_or("IfcElement"),
                issue
                    .name
                    .clone()
                    .or_else(|| issue.global_id.clone())
                    .unwrap_or_default(),
                issue.reason
            ));
        }
        if !built.skipped.is_empty() {
            mapped.receipt.warnings.extend(built.skipped.into_iter());
        }
        imported_ids = built.imported_ids;
        mapped.receipt.finalize_unified(
            String::new(),
            String::new(),
            Some(&before_diff),
            Some(&built.project),
            crate::receipt::ReceiptUndoRef::default(),
        );
        project = Some(built.project);
    }
    let source_bytes = std::fs::read(source).unwrap_or_default();
    let input_value = serde_json::json!({
        "source_sha256": crate::receipt::digest_bytes(&source_bytes),
        "tool": mapped.receipt.tool,
    });
    let operations: Vec<serde_json::Value> = mapped
        .receipt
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
        mapped.receipt.finalize_unified(
            input_digest,
            fingerprint,
            None,
            None,
            crate::receipt::ReceiptUndoRef::default(),
        );
    } else {
        mapped.receipt.unified.input_digest = input_digest;
        mapped.receipt.unified.replay_fingerprint = fingerprint;
        mapped.receipt.unified.undo_ref = crate::receipt::ReceiptUndoRef::default();
        mapped.receipt.unified.loss = Some(mapped.receipt.loss_summary());
    }
    let receipt = mapped.receipt.clone();
    Ok(IfcImportRun {
        mapped,
        receipt,
        project,
        imported_ids,
        converter_path: executable,
    })
}
