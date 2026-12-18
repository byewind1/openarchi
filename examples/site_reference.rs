//! Controlled site-reference edit via the same host command as the native dialog.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    editor::Editor,
    site::SiteContext,
    storage,
};
use std::path::Path;
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err(
            "Usage: site_reference <input-project> <site-context.json> <new-output-project>".into(),
        );
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[2]);
    let baseline = storage::FileVersion::read(output)?;
    if baseline.token().is_some() {
        return Err("Output already exists; refusing to replace it".into());
    }
    let editor = Editor::from_stored_document(input)?;
    let mut host = ApplicationHost::new(editor.project.clone());
    host.document.editor = editor;
    let bytes = std::fs::read(&args[1]).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("Site context input exceeds 1 MiB".into());
    }
    let context: SiteContext = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let before = host.document.editor.project.elements.clone();
    let receipt = host
        .dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![ModelCommand::SetSiteContext { context }],
            },
        )?
        .ok_or("No receipt")?;
    storage::save_document_if_unchanged(
        &host.document.editor.project,
        output,
        &baseline,
        host.document.editor.project_identity(),
    )?;
    let reopened = Editor::from_stored_document(output)?;
    if reopened.project != host.document.editor.project || reopened.project.elements != before {
        return Err("Independent reopen mismatch".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"receipt":receipt,"document_id":reopened.project_identity(),"elements":reopened.project.elements.len(),"site":reopened.project.site,"controls":reopened.project.site.control_check()?,"geometry_unchanged":true})).map_err(|e|e.to_string())?);
    Ok(())
}
