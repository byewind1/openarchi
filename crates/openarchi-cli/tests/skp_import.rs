//! Headless `import-skp` acceptance: external converter boundary, honest
//! receipt, dry-run and full import of native SketchUp faces as concept masses.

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
        "oa-skp-test-{label}-{}-{stamp}",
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
fn missing_skp_converter_reports_install_guidance_without_downloading() {
    let root = scratch("missing-converter");
    let skp = root.join("input.skp");
    std::fs::write(&skp, "fake skp").unwrap();
    let home = root.to_str().unwrap();
    let (status, stdout, stderr) = run_cli(
        &["import-skp", "--file", skp.to_str().unwrap(), "--dry-run"],
        &[
            ("OPENARCHI_SKP_CLI", None),
            ("PATH", Some("")),
            ("HOME", Some(home)),
            ("USERPROFILE", Some(home)),
        ],
    );
    assert_eq!(status.code(), Some(2), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["error"]["code"], "SKP_CONVERTER_NOT_FOUND");
    let message = value["error"]["message"].as_str().unwrap();
    assert!(message.contains("OPENARCHI_SKP_CLI"), "{message}");
    assert!(message.contains("PATH"), "{message}");
    assert!(message.contains("cargo install openskp"), "{message}");
    assert!(
        message.contains("https://github.com/iamahsanmehmood/openskp"),
        "{message}"
    );
    assert!(message.contains("never downloads"), "{message}");
    assert!(value["error"]["download_url"].as_str().is_some());
    assert!(!root.join("openskp").exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
fn fake_converter(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = root.join("fake-openskp");
    let script = r#"#!/bin/sh
if [ "$1" = "--version" ]; then printf 'openskp 0.0.1\n'; exit 0; fi
cmd=$1
shift
case "$cmd" in
  info)
    printf '{"version":"fixture","faces":2}\n'
    exit 0 ;;
  convert)
    cat > "$2" <<'JSON'
{
  "root":{"id":0,"name":"ROOT_MODEL","vertices":[],"edges":[],"faces":[],"instances":[
    {"name":"Sheet","ref_idx":1,"matrix":[1,0,0,0,1,0,0,0,1,0,0,0,1]}
  ]},
  "definitions":{"1":{"id":1,"name":"Sheet","vertices":[
      {"id":0,"x":0,"y":0,"z":0},{"id":1,"x":100,"y":0,"z":0},
      {"id":2,"x":100,"y":100,"z":0},{"id":3,"x":0,"y":100,"z":0},
      {"id":4,"x":0,"y":0,"z":100},{"id":5,"x":100,"y":0,"z":100}],
      "edges":[{"id":0,"v1_id":0,"v2_id":1},{"id":1,"v1_id":1,"v2_id":2},
               {"id":2,"v1_id":2,"v2_id":3},{"id":3,"v1_id":3,"v2_id":0},
               {"id":5,"v1_id":1,"v2_id":5},{"id":6,"v1_id":5,"v2_id":4},
               {"id":7,"v1_id":4,"v2_id":0}],
      "faces":[
        {"id":5,"loops":[[{"edge_id":0,"orientation":1},
          {"edge_id":1,"orientation":1},{"edge_id":2,"orientation":1},
          {"edge_id":3,"orientation":1}]]},
        {"id":6,"loops":[[{"edge_id":0,"orientation":1},
          {"edge_id":5,"orientation":1},{"edge_id":6,"orientation":1},
          {"edge_id":7,"orientation":1}]]}
      ],
      "instances":[]}}
}
JSON
    printf 'Converted input.skp -> %s\n' "$2"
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
    let skp = root.join("input.skp");
    std::fs::write(&skp, "fake skp").unwrap();
    let converter_env = converter.to_str().unwrap();

    let (status, stdout, stderr) = run_cli(
        &[
            "import-skp",
            "--file",
            skp.to_str().unwrap(),
            "--cli",
            converter_env,
            "--dry-run",
            "--json",
        ],
        &[("OPENARCHI_SKP_CLI", None)],
    );
    assert_eq!(status.code(), Some(0), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    let receipt = &value["result"]["receipt"];
    assert_eq!(receipt["status"], "imported");
    assert_eq!(receipt["mesh_only_count"], 1);
    assert_eq!(receipt["mesh_proxy_count"], 2);
    assert_eq!(receipt["skipped_mesh_proxy_count"], 0);
    assert_eq!(receipt["mesh_only_by_type"]["open_surface"], 1);
    assert_eq!(receipt["mesh_only_by_type"]["closed_solid"], 0);
    assert_eq!(
        receipt["tool"]["license"],
        "MIT; external process only, no redistribution"
    );
    let tool_version = receipt["tool"]["version"].as_str().unwrap();
    assert!(tool_version.contains("openskp"), "{tool_version}");
    assert!(
        !root.join("input.openarchi.json").exists(),
        "dry-run writes no project"
    );

    let (status, stdout, stderr) = run_cli(
        &[
            "import-skp",
            "--file",
            skp.to_str().unwrap(),
            "--cli",
            converter_env,
            "--json",
        ],
        &[("OPENARCHI_SKP_CLI", None)],
    );
    assert_eq!(status.code(), Some(0), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    let output = PathBuf::from(value["result"]["output"].as_str().unwrap());
    let receipt_path = PathBuf::from(value["result"]["receipt_path"].as_str().unwrap());
    assert!(output.is_file(), "project JSON must be written");
    assert!(receipt_path.is_file(), "receipt JSON must be written");
    assert_eq!(value["result"]["imported_ids"].as_array().unwrap().len(), 1);
    assert_eq!(value["result"]["mass_count"], 1);
    assert_eq!(value["result"]["source_face_count"], 2);
    assert_eq!(value["result"]["max_face_vertices"], 4);
    let receipt_file: Value =
        serde_json::from_slice(&std::fs::read(&receipt_path).unwrap()).unwrap();
    assert_eq!(receipt_file["status"], "imported");
    let (project, _, _) = openarchi_core::storage::default_storage()
        .load_document(&output)
        .unwrap();
    assert_eq!(project.elements.len(), 1);
    let element = &project.elements[0];
    assert_eq!(element.name, "Sheet");
    assert!(element.semantic_key.is_none());
    assert_eq!(element.scope.as_deref(), Some("skp_import:Sheet"));
    let openarchi_core::model::Shape::ConceptMass { spec } = &element.shape else {
        panic!("SKP faces must import as editable concept masses");
    };
    assert!(
        spec.imported_open_surface,
        "the open sheet keeps its explicit mark"
    );
    assert!(spec.exclude_from_gfa);
    let polyhedron = spec.polyhedron.as_ref().unwrap();
    assert_eq!(polyhedron.faces.len(), 2);
    assert!(polyhedron.faces.iter().all(|face| face.outer.len() == 4));
    let _ = std::fs::remove_dir_all(&root);
}
