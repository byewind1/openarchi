//! Controlled boundary workflow. Outputs are new and all source/unit choices are explicit.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    editor::Editor,
    project_repository::{
        LengthUnit, Repository,
        boundary::{BoundaryPlacement, BoundaryWidthPolicy},
    },
    site::boundary,
    storage,
};
use std::path::Path;
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if !(args.len() == 6 || (args.len() == 7 && args[6] == "--constant-width-centerline")) {
        return Err("Usage: site_boundary <input-model> <source.dxf> <handle> <metre|millimetre|centimetre|inch|foot> <new-repository> <new-output-model> [--constant-width-centerline]".into());
    }
    let output = Path::new(&args[5]);
    if std::fs::symlink_metadata(output).is_ok() {
        return Err("Output already exists".into());
    }
    let baseline = storage::FileVersion::read(output)?;
    let editor = Editor::from_stored_document(Path::new(&args[0]))?;
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut repository = Repository::create_for_editor(Path::new(&args[4]), &host.document.editor)?;
    let source = repository.add_source(Path::new(&args[1]))?;
    let unit: LengthUnit = serde_json::from_value(serde_json::Value::String(args[3].clone()))
        .map_err(|e| e.to_string())?;
    repository.confirm_unit(&source, Some(unit))?;
    let proposal = repository.preview_boundary_with_width(
        &host.document.editor.project,
        &source,
        &args[2],
        BoundaryPlacement::ModelAxes,
        "Boundary declaration; not legal approval".into(),
        0,
        1,
        if args.len() == 7 {
            BoundaryWidthPolicy::ConstantWidthCenterline
        } else {
            BoundaryWidthPolicy::RejectNonzero
        },
    )?;
    let guard = repository.guard_boundary_commit(&proposal)?;
    let receipt = host
        .dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![ModelCommand::ApplySiteBoundary { proposal }],
            },
        )?
        .ok_or("No receipt")?;
    drop(guard);
    let after = host.document.editor.project.clone();
    host.dispatch(host.context(), HostCommand::Undo)?;
    if host.document.editor.project != original {
        return Err("Undo mismatch".into());
    }
    host.dispatch(host.context(), HostCommand::Redo)?;
    if host.document.editor.project != after {
        return Err("Redo mismatch".into());
    }
    repository.checkpoint(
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
    let portable = Repository::open(Path::new(&args[4]))?.load_model()?;
    if reopened.project != after || portable.project != after {
        return Err("Reopen mismatch".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"receipt":receipt,"source":source,"boundary":after.site.boundary,"area_m2":boundary::area(&after)?,"elements_before":original.elements.len(),"elements_after":after.elements.len(),"document_id":reopened.project_identity(),"undo_redo_reopen":"pass","units_status":"explicit controlled declaration, not independent survey approval"})).map_err(|e|e.to_string())?);
    Ok(())
}
