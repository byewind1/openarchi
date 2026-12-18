//! Explicit offline copies for cited lifecycle and condition needs; no legal verdict.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    project_repository::Repository,
    rules::*,
    storage,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceInput {
    path: PathBuf,
    metadata: RuleSource,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    sources: Vec<SourceInput>,
    lifecycle: Vec<LifecycleRecord>,
    conditions: Vec<ConditionNeed>,
}
fn same_model(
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
fn edit(
    host: &mut ApplicationHost,
    repo: &Repository,
    edit: RuleEdit,
) -> Result<atelier_bim::model_service::ChangeReceipt, String> {
    let guard = repo.guard_rule_edit(&host.document.editor.project.rules, &edit)?;
    host.apply_rule_edit(
        host.context(),
        &storage::new_document_identity(),
        edit,
        guard,
    )
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 2 && args[0] == "--open" {
        let repo = Repository::open(Path::new(&args[1]))?;
        let editor = repo.load_model()?;
        let book = &editor.project.rules;
        for source in &book.sources {
            repo.inspect_rule_original(&source.original_sha256)?;
        }
        for r in &book.requirements {
            repo.verify_rule_citation(book, &r.citation)?;
        }
        for r in &book.lifecycle {
            repo.verify_rule_citation(book, &r.citation)?;
            for c in &r.corroboration {
                repo.verify_rule_citation(book, c)?;
            }
        }
        for r in &book.conditions {
            if let Some(c) = &r.citation {
                repo.verify_rule_citation(book, c)?;
            }
        }
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"rules":book,"report":book.report(&editor.project),"registered_originals_and_quotes_reverified":true,"elements":editor.project.elements.len(),"mode":"fresh_process_read_only"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if args.len() != 3 {
        return Err("Usage: rule_registers <input-repository> <config.json> <new-output-directory> OR --open <repository>".into());
    }
    let output = Path::new(&args[2]);
    if std::fs::symlink_metadata(output).is_ok() {
        return Err("Output exists; inspect the original run instead of replaying".into());
    }
    let config_bytes = std::fs::read(&args[1]).map_err(|e| e.to_string())?;
    if config_bytes.len() > 4 * 1024 * 1024 {
        return Err("Configuration exceeds4 MiB".into());
    }
    let config: Config = serde_json::from_slice(&config_bytes).map_err(|e| e.to_string())?;
    if config.sources.len() > 10 || config.lifecycle.len() > 20 || config.conditions.len() > 100 {
        return Err("Controlled run exceeds source/register limits".into());
    }
    std::fs::create_dir(output).map_err(|e| e.to_string())?;
    let mut repo = Repository::open(Path::new(&args[0]))?.copy_to(&output.join("repository"))?;
    let editor = repo.load_model()?;
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut receipts = vec![];
    for input in config.sources {
        let path = if input.path.is_absolute() {
            input.path
        } else {
            Path::new(&args[1])
                .parent()
                .unwrap_or(Path::new("."))
                .join(input.path)
        };
        let sha = repo.add_source(&path)?;
        if sha != input.metadata.original_sha256 {
            return Err("Configured original SHA differs".into());
        }
        receipts.push(edit(
            &mut host,
            &repo,
            RuleEdit::AddSource {
                source: input.metadata,
            },
        )?);
    }
    for record in config.lifecycle {
        receipts.push(edit(
            &mut host,
            &repo,
            RuleEdit::PutLifecycle {
                expected: None,
                record,
            },
        )?);
    }
    for mut condition in config.conditions {
        condition.basis_sha256 = host
            .document
            .editor
            .project
            .rules
            .condition_basis(&condition)?;
        receipts.push(edit(
            &mut host,
            &repo,
            RuleEdit::PutCondition {
                expected: None,
                condition,
            },
        )?);
    }
    let after = host.document.editor.project.clone();
    let mut unchanged = after.clone();
    unchanged.rules = original.rules.clone();
    if unchanged != original {
        return Err("Non-rule model changed".into());
    }
    if after.rules.requirements != original.rules.requirements {
        return Err("Existing cited requirements changed".into());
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
    let path = output.join("register-case.openarchi.json");
    storage::save_document(&after, &path, host.document.editor.project_identity())?;
    repo.checkpoint(
        &after,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    let moved = repo.copy_to(&output.join("relocated-repository"))?;
    let reopened = moved.load_model()?;
    if !same_model(&after, &reopened.project)? {
        return Err("Portable reopen mismatch".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":reopened.project_identity(),"receipts":receipts,"report":after.rules.report(&after),"non_rule_model_and_prior_requirements_unchanged":true,"undo_redo_save_reopen_relocation":"pass","scope":"Agent-authored declarations, no actual applicability or legal pass"})).map_err(|e|e.to_string())?);
    Ok(())
}
