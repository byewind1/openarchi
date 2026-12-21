mod common;
use openarchi_core::{
    automation::{PROJECTION_FIELDS, Query},
    automation_change::Prepare,
};
use std::{collections::BTreeSet, fs, path::PathBuf};

fn repo_root() -> PathBuf {
    common::repo_root()
}

fn strip_line_comments(input: &str) -> String {
    input
        .lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn fenced_json_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut in_json = false;
    let mut current = Vec::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !in_json && trimmed == "```json" {
            in_json = true;
            current.clear();
        } else if in_json && trimmed == "```" {
            in_json = false;
            blocks.push(current.join("\n"));
        } else if in_json {
            current.push(line);
        }
    }
    blocks
}

fn concrete_target_json() -> &'static str {
    r#"{"document_session_id":1,"instance_id":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","project_id":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}"#
}

#[test]
fn automation_skill_projection_whitelist_matches_rust_source() {
    let skill_path = repo_root().join("skills/openarchi-automation/SKILL.md");
    let text = fs::read_to_string(&skill_path).expect("read openarchi-automation SKILL.md");
    let whitelist_line = text
        .lines()
        .find(|line| line.contains("fields 白名单"))
        .expect("SKILL.md must document fields 白名单");
    let raw_list = whitelist_line
        .rsplit('`')
        .nth(1)
        .expect("fields 白名单 must be backticked");
    let doc_fields: BTreeSet<&str> = raw_list
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let code_fields: BTreeSet<&str> = PROJECTION_FIELDS.iter().copied().collect();
    assert_eq!(
        doc_fields, code_fields,
        "SKILL.md projection fields drifted from automation::PROJECTION_FIELDS"
    );
}

#[test]
fn automation_skill_json_examples_deserialize_against_strict_request_types() {
    let skill_path = repo_root().join("skills/openarchi-automation/SKILL.md");
    let text = fs::read_to_string(&skill_path).expect("read openarchi-automation SKILL.md");
    let blocks = fenced_json_blocks(&text);
    assert!(
        blocks.len() >= 2,
        "expected query_model and patch_spatial JSON blocks in SKILL.md"
    );

    let query_json = strip_line_comments(&blocks[0]).replace(
        "{\"target\":{...},\"expected_revision\":N",
        &format!(
            "{{\"target\":{},\"expected_revision\":1",
            concrete_target_json()
        ),
    );
    let query: Query = serde_json::from_str(&query_json)
        .expect("query_model example in SKILL.md must deserialize into automation::Query");
    assert!(!query.fields.is_empty());

    let prepare_json = strip_line_comments(&blocks[1]).replace(
        "{\"target\":{...},\"expected_revision\":N",
        &format!(
            "{{\"target\":{},\"expected_revision\":1",
            concrete_target_json()
        ),
    );
    let prepare: Prepare = serde_json::from_str(&prepare_json).expect(
        "patch_spatial example in SKILL.md must deserialize into automation_change::Prepare",
    );
    assert_eq!(prepare.expected_revision, 1);
    assert_eq!(prepare.change.edits.len(), 2);
}

#[test]
fn automation_skill_methods_exist_in_ipc_source() {
    let root = repo_root();
    let ipc = fs::read_to_string(root.join("crates/openarchi-core/src/automation_ipc.rs"))
        .expect("read automation_ipc.rs");
    for method in [
        "query_model",
        "query_task_updates",
        "query_design_reviews",
        "prepare_task_update",
        "query_schedule",
        "get_operation",
    ] {
        let needle = format!("\"{method}\"");
        assert!(
            ipc.contains(&needle),
            "IPC method {method} documented in SKILL.md not found in src/automation_ipc.rs"
        );
    }
}
