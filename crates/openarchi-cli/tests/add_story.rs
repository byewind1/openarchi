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
    let root = std::env::temp_dir().join(format!("oa-cli-add-story-{label}-{stamp}"));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn run(args: &[&str]) -> (std::process::ExitStatus, String, String) {
    let output = Command::new(binary()).args(args).output().unwrap();
    (
        output.status,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn cli_add_story_supports_negative_valley_and_roof_only_elevations() {
    let root = scratch("negative");
    let model = root.join("model.openarchi.json");
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(&Project::default(), &model, &identity)
        .unwrap();
    let output = root.join("with-valley.openarchi.json");
    let (status, stdout, stderr) = run(&[
        "add-story",
        "--file",
        model.to_str().unwrap(),
        "--name",
        "Valley level",
        "--elevation",
        "-3.6",
        "--output",
        output.to_str().unwrap(),
    ]);
    assert!(status.success(), "{stderr}\n{stdout}");
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["result"]["story"]["name"], "Valley level");
    assert_eq!(value["result"]["story"]["elevation"], -3.6);
    let (project, _, _) = openarchi_core::storage::default_storage()
        .load_document(&output)
        .unwrap();
    assert_eq!(project.stories.last().unwrap().name, "Valley level");
    assert_eq!(project.stories.last().unwrap().elevation, -3.6);

    let (status, stdout, stderr) = run(&[
        "add-story",
        "--file",
        output.to_str().unwrap(),
        "--name",
        "Roof only",
        "--elevation",
        "12.4",
    ]);
    assert!(status.success(), "{stderr}\n{stdout}");
    let (project, _, _) = openarchi_core::storage::default_storage()
        .load_document(&output)
        .unwrap();
    assert_eq!(project.stories.len(), 5);
    assert_eq!(project.stories.last().unwrap().name, "Roof only");
    assert_eq!(project.stories.last().unwrap().elevation, 12.4);

    let (status, stdout, _) = run(&[
        "add-story",
        "--file",
        output.to_str().unwrap(),
        "--name",
        "Too low",
        "--elevation",
        "-20000",
    ]);
    assert_eq!(status.code(), Some(2));
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["error"]["code"], "CLI_INPUT_ERROR");
    let _ = std::fs::remove_dir_all(root);
}
