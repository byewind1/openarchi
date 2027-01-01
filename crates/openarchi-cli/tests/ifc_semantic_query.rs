use openarchi_core::ifc_semantic::{
    IfcBrepBound, IfcBrepFace, IfcBrepGeometry, IfcProperty, IfcPropertySetRecord,
    IfcSemanticElement, IfcSemanticLayer, IfcSemanticRelation, IfcSpatialNode,
};
use openarchi_core::model::Project;
use openarchi_core::storage::ProjectStorage;
use serde_json::Value;
use std::path::PathBuf;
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
        "oa-ifc-sem-query-{label}-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch directory");
    root
}

fn run_cli(args: &[&str]) -> (std::process::ExitStatus, String, String) {
    let output = Command::new(binary())
        .args(args)
        .output()
        .expect("run openarchi-cli");
    (
        output.status,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn semantic_project_file(root: &PathBuf) -> PathBuf {
    let mut project = Project::default();
    let wall = project.add(
        0,
        openarchi_core::model::Material::Concrete,
        openarchi_core::model::Shape::Wall {
            start: openarchi_core::model::Point::new(0., 0.),
            end: openarchi_core::model::Point::new(4., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    project.elements[0].semantic_key = Some("G-WALL".into());
    let _ = wall;
    project.ifc_semantics = IfcSemanticLayer {
        schema_version: 1,
        spatial: vec![IfcSpatialNode {
            ifc_id: Some(1),
            global_id: Some("G-PROJECT".into()),
            entity_type: "IfcProject".into(),
            name: Some("Probe".into()),
            children: vec![IfcSpatialNode {
                ifc_id: Some(2),
                global_id: Some("G-STOREY".into()),
                entity_type: "IfcBuildingStorey".into(),
                name: Some("L1".into()),
                children: Vec::new(),
            }],
        }],
        elements: vec![
            IfcSemanticElement {
                ifc_id: Some(5),
                global_id: Some("G-WALL".into()),
                entity_type: "IfcWall".into(),
                name: Some("SW - 769".into()),
                property_sets: vec![IfcPropertySetRecord {
                    name: "Pset_WallCommon".into(),
                    properties: vec![IfcProperty {
                        name: "IsExternal".into(),
                        value: "true".into(),
                    }],
                }],
                breps: vec![IfcBrepGeometry {
                    entity_type: "IfcFacetedBrep".into(),
                    vertices: vec![[0., 0., 0.], [4., 0., 0.], [4., 1., 0.], [0., 1., 0.]],
                    faces: vec![IfcBrepFace {
                        bounds: vec![IfcBrepBound {
                            orientation: true,
                            outer: true,
                            vertices: vec![0, 1, 2, 3],
                        }],
                    }],
                }],
            },
            IfcSemanticElement {
                ifc_id: Some(6),
                global_id: Some("G-DOOR".into()),
                entity_type: "IfcDoor".into(),
                name: Some("Door 1".into()),
                property_sets: Vec::new(),
                breps: Vec::new(),
            },
        ],
        relationships: vec![
            IfcSemanticRelation {
                kind: "IfcRelContainedInSpatialStructure".into(),
                global_id: Some("REL-C".into()),
                relating_id: Some(2),
                related_ids: vec![5],
            },
            IfcSemanticRelation {
                kind: "IfcRelFillsElement".into(),
                global_id: Some("REL-F".into()),
                relating_id: Some(6),
                related_ids: vec![5],
            },
        ],
    };
    let path = root.join("semantic.openarchi.json");
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(&project, &path, &identity)
        .expect("save semantic project");
    path
}

#[test]
fn cli_read_only_ifc_semantic_queries_list_tree_elements_and_properties() {
    let root = scratch("queries");
    let file = semantic_project_file(&root);
    let file_arg = file.to_string_lossy().into_owned();

    let (status, stdout, stderr) = run_cli(&["ifc-tree", "--file", &file_arg, "--json"]);
    assert!(status.success(), "{stderr}\n{stdout}");
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["result"]["spatial_node_count"], 2);
    assert_eq!(json["result"]["spatial"][0]["entity_type"], "IfcProject");
    assert_eq!(json["result"]["spatial"][0]["children"][0]["name"], "L1");

    let (status, stdout, stderr) = run_cli(&["ifc-tree", "--file", &file_arg]);
    assert!(status.success(), "{stderr}\n{stdout}");
    assert!(stdout.contains("IfcProject #1 Probe"));
    assert!(stdout.contains("IfcBuildingStorey #2 L1"));

    let (status, stdout, stderr) = run_cli(&[
        "ifc-elements",
        "--file",
        &file_arg,
        "--type",
        "IfcWall",
        "--json",
    ]);
    assert!(status.success(), "{stderr}\n{stdout}");
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["result"]["count"], 1);
    assert_eq!(json["result"]["elements"][0]["global_id"], "G-WALL");
    assert_eq!(json["result"]["elements"][0]["brep_face_count"], 1);

    let (status, stdout, stderr) = run_cli(&[
        "ifc-properties",
        "--file",
        &file_arg,
        "--global-id",
        "G-WALL",
        "--json",
    ]);
    assert!(status.success(), "{stderr}\n{stdout}");
    let json: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(json["result"]["entity_type"], "IfcWall");
    assert_eq!(
        json["result"]["property_sets"][0]["properties"][0]["name"],
        "IsExternal"
    );
    assert_eq!(
        json["result"]["property_sets"][0]["properties"][0]["value"],
        "true"
    );
    assert!(
        json["result"]["relations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|relation| relation["kind"] == "IfcRelContainedInSpatialStructure")
    );

    let (status, stdout, stderr) =
        run_cli(&["ifc-properties", "--file", &file_arg, "--name", "Door 1"]);
    assert!(status.success(), "{stderr}\n{stdout}");
    assert!(stdout.contains("IfcDoor"));
    assert!(stdout.contains("IfcRelFillsElement"));

    let before = std::fs::read(&file).unwrap();
    let _ = run_cli(&["ifc-tree", "--file", &file_arg]);
    let _ = run_cli(&["ifc-elements", "--file", &file_arg, "--type", "IfcWall"]);
    let _ = run_cli(&[
        "ifc-properties",
        "--file",
        &file_arg,
        "--global-id",
        "G-WALL",
    ]);
    assert_eq!(
        before,
        std::fs::read(&file).unwrap(),
        "queries are read-only"
    );
    let _ = std::fs::remove_dir_all(&root);
}
