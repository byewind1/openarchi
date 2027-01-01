//! Headless `import-ifc` acceptance: external converter boundary, honest
//! receipt, dry-run and full export -> import -> audit chain.

use openarchi_core::model::{Material, Point, Project, Shape};
use openarchi_core::storage::ProjectStorage;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_openarchi-cli")
}

fn scratch(label: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "oa-ifc-test-{label}-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch directory");
    root
}

fn run_cli(
    args: &[&str],
    env: &[(&str, Option<&str>)],
) -> (std::process::ExitStatus, String, String) {
    let mut command = Command::new(binary());
    command.args(args);
    for (key, value) in env {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let output = command.output().expect("run openarchi-cli");
    (
        output.status,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn missing_converter_reports_install_guidance_without_downloading() {
    let root = scratch("missing-converter");
    let ifc = root.join("input.ifc");
    std::fs::write(&ifc, "ISO-10303-21;\n").unwrap();
    let home = root.to_str().unwrap();
    let (status, stdout, stderr) = run_cli(
        &["import-ifc", "--ifc", ifc.to_str().unwrap(), "--dry-run"],
        &[
            ("OPENARCHI_IFC_CLI", None),
            ("PATH", Some("")),
            ("HOME", Some(home)),
            ("USERPROFILE", Some(home)),
        ],
    );
    assert_eq!(status.code(), Some(2), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["error"]["code"], "IFC_CONVERTER_NOT_FOUND");
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("OPENARCHI_IFC_CLI"), "{message}");
    assert!(message.contains("PATH"), "{message}");
    assert!(
        message.contains("https://github.com/openbimrs/ifc/releases"),
        "{message}"
    );
    assert!(value["error"]["download_url"].as_str().is_some());
    assert!(!root.join("openbim-ifc").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
fn fake_converter(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("fake-openbim-ifc");
    let script = r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf 'fixture-openbim-ifc 0.0.1\n'; exit 0; fi
cmd=$1
shift
case "$cmd" in
  validate)
    if grep -q FAIL "$1"; then printf '%s: IFC4: 1 error, 0 warnings\n' "$1"; exit 1; fi
    printf '%s: IFC4: conformant: 0 errors, 0 warnings\n' "$1"; exit 0 ;;
  tree)
    printf "IFCPROJECT #1 'P'\n└─ IFCSITE #2 'S'\n   └─ IFCBUILDING #3 'B'\n      └─ IFCBUILDINGSTOREY #4 'Ground floor'\n         ├─ · IFCWALL #5 'wall_a'\n         └─ · IFCSPACE #6 'Room'\n"
    exit 0 ;;
  select)
    case "$2" in
      IfcBuildingStorey) printf '{"entities":[{"id":4,"type":"IfcBuildingStorey","global_id":"G-STOREY","name":"Ground floor","values":{"Elevation":0.0}}]}\n' ;;
      IfcWall) printf '{"entities":[{"id":5,"type":"IfcWall","global_id":"G-WALL","name":"wall_a","values":{}}]}\n' ;;
      IfcSpace) printf '{"entities":[{"id":6,"type":"IfcSpace","global_id":"G-ROOM","name":"Room","values":{}}]}\n' ;;
      *) printf '{"entities":[]}\n' ;;
    esac
    exit 0 ;;
  export)
    printf 'o G-WALL IfcWall wall_a\nusemtl colour1\nv 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 2 3 4\nf 3 1 4\n' > "$2"
    printf 'fixture: 1 products, 4 triangles\n'
    exit 0 ;;
  *) echo "unsupported command $cmd" >&2; exit 2 ;;
esac
"#;
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[cfg(unix)]
#[test]
fn dry_run_and_normal_import_use_external_process_and_write_receipt() {
    let root = scratch("fake-converter");
    let converter = fake_converter(&root);
    let ifc = root.join("input.ifc");
    std::fs::write(&ifc, "ISO-10303-21;\n").unwrap();
    let dry = root.join("dry.openarchi.json");
    let (status, stdout, stderr) = run_cli(
        &[
            "import-ifc",
            "--file",
            ifc.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--dry-run",
            "--output",
            dry.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert!(status.success(), "{stderr}\n{stdout}");
    assert!(!dry.exists(), "dry-run must not write a project");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    let receipt = &value["result"]["receipt"];
    assert_eq!(receipt["status"], "imported");
    assert_eq!(receipt["mapped_semantic_count"], 3);
    assert_eq!(receipt["mesh_proxy_count"], 1);
    assert_eq!(receipt["zone_reference_count"], 1);
    assert_eq!(receipt["tool"]["version"], "fixture-openbim-ifc 0.0.1");
    assert_eq!(receipt["steps"].as_array().unwrap().len(), 47);

    let output = root.join("out.openarchi.json");
    let (status, stdout, stderr) = run_cli(
        &[
            "import-ifc",
            "--ifc",
            ifc.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert!(status.success(), "{stderr}\n{stdout}");
    assert!(output.is_file());
    let receipt_path = root.join("out.import-receipt.json");
    assert!(receipt_path.is_file());
    let receipt_file: Value =
        serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
    assert_eq!(receipt_file["status"], "imported");
    let (project, _, _) = openarchi_core::storage::default_storage()
        .load_document(&output)
        .unwrap();
    assert_eq!(project.stories[0].name, "Ground floor");
    assert_eq!(project.elements.len(), 1);
    let element = &project.elements[0];
    assert_eq!(element.name, "wall_a");
    assert_eq!(element.semantic_key.as_deref(), Some("G-WALL"));
    assert_eq!(element.scope.as_deref(), Some("ifc_import:IfcWall"));
    assert!(matches!(element.shape, Shape::Morph { .. }));
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn validation_findings_stop_pipeline_and_keep_receipt() {
    let root = scratch("validation-fail");
    let converter = fake_converter(&root);
    let ifc = root.join("broken.ifc");
    std::fs::write(&ifc, "FAIL\n").unwrap();
    let output = root.join("out.openarchi.json");
    let (status, stdout, stderr) = run_cli(
        &[
            "import-ifc",
            "--ifc",
            ifc.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(status.code(), Some(1), "{stderr}\n{stdout}");
    assert!(!output.exists());
    let value: Value = serde_json::from_str(&stdout).unwrap();
    let receipt = &value["result"]["receipt"];
    assert_eq!(receipt["status"], "validation_failed");
    let steps = receipt["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["step"], "validate");
    assert_eq!(steps[0]["ok"], false);
    assert!(receipt["validation"]["findings"].as_array().unwrap().len() >= 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore = "requires external openbim-ifc CLI (set OPENARCHI_IFC_CLI; local probe binary is not committed)"]
fn export_ifc_then_import_ifc_then_oadp_audit_roundtrip() {
    let converter = std::env::var("OPENARCHI_IFC_CLI")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from("/tmp/oa-ifc-probe/openbim-ifc-v0.6.2-aarch64-apple-darwin/openbim-ifc")
        });
    assert!(
        converter.is_file(),
        "missing local external converter: {}",
        converter.display()
    );
    let root = scratch("full-chain");
    let model_path = root.join("source.openarchi.json");
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(6.0, 0.0),
            thickness: 0.24,
            height: 3.0,
        },
    );
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-1.0, -1.0),
            max: Point::new(7.0, 5.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(&project, &model_path, &identity)
        .unwrap();
    let exported = root.join("exported.ifc");
    let (status, stdout, stderr) = run_cli(
        &[
            "export-ifc",
            "--file",
            model_path.to_str().unwrap(),
            "--output",
            exported.to_str().unwrap(),
        ],
        &[],
    );
    assert!(status.success(), "{stderr}\n{stdout}");
    assert!(exported.is_file());
    let imported = root.join("imported.openarchi.json");
    let (status, stdout, stderr) = run_cli(
        &[
            "import-ifc",
            "--file",
            exported.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--output",
            imported.to_str().unwrap(),
            "--json",
        ],
        &[("OPENARCHI_IFC_CLI", Some(converter.to_str().unwrap()))],
    );
    assert!(status.success(), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    let receipt = &value["result"]["receipt"];
    assert_eq!(receipt["status"], "imported");
    assert!(receipt["mapped_semantic_count"].as_u64().unwrap() >= 2);
    assert!(receipt["mesh_proxy_count"].as_u64().unwrap() >= 2);
    assert!(receipt["validation"]["passed"] == true);
    assert!(imported.is_file());
    let (status, stdout, stderr) =
        run_cli(&["oadp-audit", "--file", imported.to_str().unwrap()], &[]);
    assert_eq!(status.code(), Some(0), "{stderr}\n{stdout}");
    let audit: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        audit["result"]["dimensions_checked"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert!(audit["result"]["overall_score"].as_u64().is_some());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn cli_import_ifc_emits_shared_receipt_human_and_json_snapshots() {
    let root = scratch("receipt-snapshot");
    let converter = fake_converter(&root);
    let ifc = root.join("input.ifc");
    std::fs::write(&ifc, "ISO-10303-21;\n").unwrap();

    let (status, human, stderr) = run_cli(
        &[
            "import-ifc",
            "--ifc",
            ifc.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--dry-run",
        ],
        &[],
    );
    assert!(status.success(), "{stderr}\n{human}");
    assert!(human.contains("OpenArchi IFC import receipt"), "{human}");
    assert!(human.contains("operation_kind: import"), "{human}");
    assert!(human.contains("input_digest: "), "{human}");
    assert!(human.contains("replay_fingerprint: "), "{human}");
    assert!(
        human.contains("affected: added=1 modified=0 removed=0"),
        "{human}"
    );
    assert!(human.contains("  + #1 Morph #1 · wall_a"), "{human}");
    assert!(
        human.contains("property_diff: added=1 modified=0 removed=0 changes=0"),
        "{human}"
    );
    assert!(
        human.contains("undo_ref: in_undo_stack=false command_id=-"),
        "{human}"
    );
    assert!(
        human.contains("loss: semantic_usable=3 geometry_only=0 parameter_missing=0"),
        "{human}"
    );

    let (status, json_stdout, stderr) = run_cli(
        &[
            "import-ifc",
            "--ifc",
            ifc.to_str().unwrap(),
            "--cli",
            converter.to_str().unwrap(),
            "--dry-run",
            "--json",
        ],
        &[],
    );
    assert!(status.success(), "{stderr}\n{json_stdout}");
    let value: Value = serde_json::from_str(&json_stdout).unwrap();
    let receipt = &value["result"]["receipt"];
    assert_eq!(receipt["operation_kind"], "import");
    assert!(receipt["input_digest"].as_str().is_some());
    let fingerprint = receipt["replay_fingerprint"].as_str().unwrap().to_owned();
    assert_eq!(fingerprint.len(), 64);
    assert_eq!(receipt["affected"]["added"].as_array().unwrap().len(), 1);
    assert_eq!(receipt["affected"]["added"][0]["id"], 1);
    assert_eq!(
        receipt["affected"]["added"][0]["description"],
        "Morph #1 · wall_a"
    );
    assert_eq!(receipt["affected"]["modified"], serde_json::json!([]));
    assert_eq!(receipt["affected"]["removed"], serde_json::json!([]));
    assert_eq!(receipt["property_diff"]["added"], 1);
    assert_eq!(receipt["undo_ref"]["in_undo_stack"], false);
    assert_eq!(receipt["loss"]["semantic_usable"], 3);
    assert_eq!(receipt["loss"]["geometry_only"], 0);
    assert_eq!(receipt["loss"]["parameter_missing"], 0);
    assert!(receipt["steps"].as_array().is_some());
    assert_eq!(receipt["mapped_semantic_count"], 3);
    assert!(
        human.contains(&fingerprint),
        "human output includes fingerprint"
    );
    let _ = std::fs::remove_dir_all(&root);
}
