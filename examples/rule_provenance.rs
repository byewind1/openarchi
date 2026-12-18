//! Offline original-bound rule workflow on explicit copies. No legal verdict.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    editor::Editor,
    project_repository::Repository,
    rules::*,
    storage,
};
use serde::Deserialize;
use std::path::Path;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    source: RuleSource,
    clauses: Vec<Clause>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clause {
    id: String,
    title: String,
    topic: Topic,
    locator: String,
    text: String,
    interpretation: String,
    missing: String,
}
// Same relocation check as combined_project_repository: verify bytes, then
// normalize only storage-owned asset paths; every model/placement field remains exact.
fn same_stored_project(
    a: &atelier_bim::model::Project,
    b: &atelier_bim::model::Project,
) -> Result<bool, String> {
    if a.drawings.pages.len() != b.drawings.pages.len() {
        return Ok(false);
    }
    let mut normalized = b.clone();
    for (page, other) in a.drawings.pages.iter().zip(&mut normalized.drawings.pages) {
        if atelier_bim::drawings::verified_bytes(page)?
            != atelier_bim::drawings::verified_bytes(other)?
        {
            return Ok(false);
        }
        other.path = page.path.clone();
    }
    Ok(a == &normalized)
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 2 && args[0] == "--inspect-pdf" {
        let bytes = std::fs::read(&args[1]).map_err(|e| e.to_string())?;
        let (document, evidence) = atelier_bim::project_repository::rules::pdf::inspect(&bytes)?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({"document":document,"evidence":evidence})
            )
            .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if args.len() == 2 && args[0] == "--inspect" {
        let path = Path::new(&args[1]);
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let document = atelier_bim::project_repository::rules::inspect(
            &bytes,
            path.extension().and_then(|s| s.to_str()).unwrap_or(""),
        )?;
        println!(
            "{}",
            serde_json::to_string_pretty(&document).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if args.len() == 2 && args[0] == "--open" {
        let repo = Repository::open(Path::new(&args[1]))?;
        let editor = repo.load_model()?;
        for r in &editor.project.rules.requirements {
            repo.verify_rule_citation(&editor.project.rules, &r.citation)?;
        }
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"rules":editor.project.rules,"report":editor.project.rules.report(&editor.project),"all_original_quotes_rechecked":true,"elements":editor.project.elements.len(),"mode":"read_only_fresh_process"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if args.len() != 4 {
        return Err("Usage: rule_provenance <input-model-or-repository> <original> <config.json> <new-output-directory> OR --inspect <original> OR --open <repository>".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[3]);
    if std::fs::symlink_metadata(output).is_ok() {
        return Err("Output exists".into());
    }
    let config_bytes = std::fs::read(&args[2]).map_err(|e| e.to_string())?;
    if config_bytes.len() > 1024 * 1024 {
        return Err("Configuration exceeds1 MiB".into());
    }
    let config: Config = serde_json::from_slice(&config_bytes).map_err(|e| e.to_string())?;
    if config.clauses.is_empty() || config.clauses.len() > 10 {
        return Err("Choose1–10 exact original clauses".into());
    }
    std::fs::create_dir(output).map_err(|e| e.to_string())?;
    let (editor, mut repo) = if input.is_dir() {
        let copied = Repository::open(input)?.copy_to(&output.join("repository"))?;
        (copied.load_model()?, copied)
    } else {
        let editor = Editor::from_stored_document(input)?;
        let repo = Repository::create_for_editor(&output.join("repository"), &editor)?;
        (editor, repo)
    };
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let sha = repo.add_source(Path::new(&args[1]))?;
    if sha != config.source.original_sha256 {
        return Err("Original differs from configured SHA-256".into());
    }
    let mut receipts = vec![];
    let edit = RuleEdit::AddSource {
        source: config.source.clone(),
    };
    let guard = repo.guard_rule_edit(&host.document.editor.project.rules, &edit)?;
    receipts.push(host.apply_rule_edit(
        host.context(),
        &storage::new_document_identity(),
        edit,
        guard,
    )?);
    for clause in config.clauses {
        let row = Requirement {
            id: clause.id,
            title: clause.title,
            topic: clause.topic,
            citation: Citation {
                source_id: config.source.id.clone(),
                locator: clause.locator,
                text: clause.text,
            },
            interpretation: clause.interpretation,
            decision: Decision {
                applicability: Applicability::Unknown,
                adoption: Adoption::Pending,
                rationale: String::new(),
                missing: clause.missing,
                basis_sha256: host
                    .document
                    .editor
                    .project
                    .rules
                    .basis(&config.source.id)?,
            },
            links: vec![],
        };
        let edit = RuleEdit::PutRequirement {
            expected: None,
            requirement: row,
        };
        let guard = repo.guard_rule_edit(&host.document.editor.project.rules, &edit)?;
        receipts.push(host.apply_rule_edit(
            host.context(),
            &storage::new_document_identity(),
            edit,
            guard,
        )?);
    }
    let after = host.document.editor.project.clone();
    let mut unchanged = after.clone();
    unchanged.rules = original.rules.clone();
    if unchanged != original {
        return Err("Non-rule model inputs changed".into());
    }
    for _ in &receipts {
        host.dispatch(host.context(), HostCommand::Undo)?;
    }
    if host.document.editor.project != original {
        return Err("Undo mismatch".into());
    }
    for _ in &receipts {
        host.dispatch(host.context(), HostCommand::Redo)?;
    }
    if host.document.editor.project != after {
        return Err("Redo mismatch".into());
    }
    let model = output.join("rule-case.openarchi.json");
    storage::save_document(&after, &model, host.document.editor.project_identity())?;
    repo.checkpoint(
        &after,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    let moved = repo.copy_to(&output.join("relocated-repository"))?;
    let reopened = moved.load_model()?;
    if !same_stored_project(&after, &reopened.project)?
        || !same_stored_project(&after, &Editor::from_stored_document(&model)?.project)?
    {
        return Err("Reopen mismatch".into());
    }
    for row in &after.rules.requirements {
        moved.verify_rule_citation(&after.rules, &row.citation)?;
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":reopened.project_identity(),"source":sha,"receipts":receipts,"report":after.rules.report(&after),"non_rule_inputs_unchanged":true,"undo_redo_save_reopen_relocation":"pass","note":"Agent authored source declarations, no project applicability or legal approval"})).map_err(|e|e.to_string())?);
    Ok(())
}
