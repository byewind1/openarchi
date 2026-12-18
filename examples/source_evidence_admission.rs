//! Offline source-note workflow on explicit input/output copies; never overwrites a model.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    editor::Editor,
    evidence::{Draft, EvidenceEdit, Kind, Quote, Target},
    project_repository::Repository,
    source_document, storage,
};
use serde::Deserialize;
use std::path::Path;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    notes: Vec<Input>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    id: String,
    title: String,
    kind: Kind,
    locator: String,
    annotation: String,
    targets: Vec<Target>,
}
fn main() -> Result<(), String> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a.len() == 2 && a[0] == "--open" {
        let repo = Repository::open(Path::new(&a[1]))?;
        let editor = repo.load_model()?;
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"evidence":editor.project.evidence,"status":editor.project.evidence.status(&editor.project),"mode":"read_only_reopen"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if a.len() != 5 {
        return Err("Usage: source_evidence_admission <input-model> <source.docx> <config.json> <new-repository> <new-output-model> OR --open <repository>".into());
    }
    let output = Path::new(&a[4]);
    if std::fs::symlink_metadata(output).is_ok() {
        return Err("Output exists".into());
    }
    let baseline = storage::FileVersion::read(output)?;
    let config_bytes = std::fs::read(&a[2]).map_err(|e| e.to_string())?;
    if config_bytes.len() > 1024 * 1024 {
        return Err("Configuration exceeds1 MiB".into());
    }
    let config: Config = serde_json::from_slice(&config_bytes).map_err(|e| e.to_string())?;
    let editor = Editor::from_stored_document(Path::new(&a[0]))?;
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut repo = Repository::create_for_editor(Path::new(&a[3]), &host.document.editor)?;
    let source = repo.add_source(Path::new(&a[1]))?;
    // Repository inspection verifies the immutable blob; guard rechecks it before dispatch.
    let book = repo.inspect_program(&source)?;
    let document: source_document::SourceDocument =
        book.document.ok_or("Source is not a supported DOCX")?;
    let mut commands = vec![];
    let mut quotes = vec![];
    for input in config.notes {
        let text = document
            .quote(&input.locator)
            .ok_or("Quote locator is not present")?
            .to_owned();
        let quote = Quote {
            source_sha256: source.clone(),
            locator: input.locator,
            text,
        };
        quotes.push(quote.clone());
        commands.push(ModelCommand::Evidence {
            edit: EvidenceEdit::Put {
                draft: Draft {
                    id: input.id,
                    title: input.title,
                    kind: input.kind,
                    quote,
                    annotation: input.annotation,
                    targets: input.targets,
                    refresh_links: false,
                },
                expected_previous: None,
            },
        });
    }
    let guard = repo.guard_evidence_quotes(&quotes)?;
    let receipt = host
        .dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands,
            },
        )?
        .ok_or("No receipt")?;
    drop(guard);
    let after = host.document.editor.project.clone();
    if after.elements != original.elements
        || after.program != original.program
        || after.site != original.site
    {
        return Err("Unrelated model input changed".into());
    }
    host.dispatch(host.context(), HostCommand::Undo)?;
    if host.document.editor.project != original {
        return Err("Undo mismatch".into());
    }
    host.dispatch(host.context(), HostCommand::Redo)?;
    if host.document.editor.project != after {
        return Err("Redo mismatch".into());
    }
    repo.checkpoint(
        &after,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    storage::save_document_if_unchanged(
        &after,
        output,
        &baseline,
        host.document.editor.project_identity(),
    )?;
    let reopened = Editor::from_stored_document(output)?;
    let portable = Repository::open(Path::new(&a[3]))?.load_model()?;
    if reopened.project != after || portable.project != after {
        return Err("Reopen mismatch".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"source":source,"receipt":receipt,"document_id":reopened.project_identity(),"evidence":after.evidence,"status":after.evidence.status(&after),"elements_program_site_unchanged":true,"undo_redo_reopen":"pass","source_check":"all quotes matched stored original under one lock; approval/truth unverified"})).map_err(|e|e.to_string())?);
    Ok(())
}
