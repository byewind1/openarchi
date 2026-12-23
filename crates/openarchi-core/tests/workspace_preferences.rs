//! WorkspaceMode preference: fresh-start defaults and backward compatibility.
use openarchi_core::workbench::{EnvironmentState, WorkMode, WorkspaceMode, preferences};

fn dir() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "oa-workspace-pref-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ))
}

#[test]
fn fresh_start_defaults_to_manual_and_simplified() {
    let directory = dir();
    let path = directory.join("work-mode.json");
    let state = preferences::load(&path).unwrap();
    assert_eq!(state.workspace_mode, WorkspaceMode::Simplified);
    assert_eq!(state.ai_collaboration, None);
    assert_eq!(state.mode, WorkMode::Architecture);
    assert!(!directory.exists());
    let _ = std::fs::remove_dir_all(&directory);
}

#[test]
fn legacy_file_without_workspace_mode_reads_simplified_and_roundtrips() {
    let directory = dir();
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("work-mode.json");
    // A v1 file written before WorkspaceMode existed.
    std::fs::write(&path, r#"{"schema_version":1,"mode":"Architecture"}"#).unwrap();
    let state = preferences::load(&path).unwrap();
    assert_eq!(state.mode, WorkMode::Architecture);
    assert_eq!(state.workspace_mode, WorkspaceMode::Simplified);
    assert_eq!(state.ai_collaboration, None);

    // Persisting Full + explicit AI collaboration round-trips, and an old field
    // set cannot silently downgrade.
    preferences::save(
        &path,
        &EnvironmentState {
            mode: WorkMode::SiteConcept,
            workspace_mode: WorkspaceMode::Full,
            ai_collaboration: Some(true),
        },
    )
    .unwrap();
    let loaded = preferences::load(&path).unwrap();
    assert_eq!(loaded.mode, WorkMode::SiteConcept);
    assert_eq!(loaded.workspace_mode, WorkspaceMode::Full);
    assert_eq!(loaded.ai_collaboration, Some(true));

    // Switching back to Simplified persists too.
    preferences::save(
        &path,
        &EnvironmentState {
            mode: WorkMode::SiteConcept,
            workspace_mode: WorkspaceMode::Simplified,
            ai_collaboration: Some(false),
        },
    )
    .unwrap();
    let loaded = preferences::load(&path).unwrap();
    assert_eq!(loaded.workspace_mode, WorkspaceMode::Simplified);
    assert_eq!(loaded.ai_collaboration, Some(false));
    let _ = std::fs::remove_dir_all(&directory);
}
