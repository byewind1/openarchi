//! Offline controlled functional-source workflow; all output paths must be new.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    editor::Editor,
    program::{Mapping, ProgramEdit, workbook},
    project_repository::Repository,
    storage,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::Read, path::Path};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    id: String,
    name: String,
    mapping: Mapping,
}
fn main() -> Result<(), String> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a.len() == 2 && a[0] == "--open" {
        let repository = Repository::open(Path::new(&a[1]))?;
        let editor = repository.load_model()?;
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"elements":editor.project.elements.len(),"model_sha256":repository.manifest.model.sha256,"program":editor.project.program,"summary":editor.project.program.summary(),"repository_revision":repository.manifest.revision,"mode":"read_only_reopen"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if a.len() == 2 && a[0] == "--inspect" {
        let path = Path::new(&a[1]);
        let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = vec![];
        f.take(atelier_bim::storage::MAX_PROJECT_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        let book = workbook::inspect(
            &bytes,
            path.extension().and_then(|s| s.to_str()).unwrap_or(""),
        )?;
        let sheets=book.sheets.iter().map(|s|serde_json::json!({"sheet":s.name,"last_row":s.last_row,"cells":s.cells.iter().map(|((row,column),c)|serde_json::json!({"row":row,"column":column,"address":workbook::address(*row,*column),"value":c.value,"formula":c.formula,"numeric_allowed":c.numeric_allowed})).collect::<Vec<_>>()})).collect::<Vec<_>>();
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"source_sha256":format!("{:x}",Sha256::digest(&bytes)),"sheets":sheets,"document":book.document,"approval":"unverified"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if a.len() != 5 {
        return Err("Usage: program_admission [--inspect <source>] OR <input-model> <source> <mapping.json> <new-repository> <new-output-model>".into());
    }
    let output = Path::new(&a[4]);
    if std::fs::symlink_metadata(output).is_ok() {
        return Err("Output already exists".into());
    }
    let baseline = storage::FileVersion::read(output)?;
    let config_bytes = std::fs::read(&a[2]).map_err(|e| e.to_string())?;
    if config_bytes.len() > 64 * 1024 {
        return Err("Mapping exceeds 64 KiB".into());
    }
    let config: Config = serde_json::from_slice(&config_bytes).map_err(|e| e.to_string())?;
    let editor = Editor::from_stored_document(Path::new(&a[0]))?;
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut repo = Repository::create_for_editor(Path::new(&a[3]), &host.document.editor)?;
    let source = repo.add_source(Path::new(&a[1]))?;
    let proposal = repo.preview_program(&source, config.id, config.name, config.mapping, None)?;
    let guard = repo.guard_program_commit(&proposal)?;
    let receipt = host
        .dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![ModelCommand::Program {
                    edit: ProgramEdit::Import { proposal },
                }],
            },
        )?
        .ok_or("Missing receipt")?;
    drop(guard);
    let after = host.document.editor.project.clone();
    if original.elements != after.elements {
        return Err("Geometry changed".into());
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
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"source":source,"receipt":receipt,"elements_unchanged":true,"summary":after.program.summary(),"program":after.program,"document_id":reopened.project_identity(),"undo_redo_reopen":"pass","approval":"unverified source mapping; not client-approved demand or statutory area"})).map_err(|e|e.to_string())?);
    Ok(())
}
