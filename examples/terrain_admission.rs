//! Controlled offline terrain workflow; never overwrites source or output projects.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    editor::Editor,
    project_repository::{LengthUnit, Repository, terrain::TerrainPlacement},
    site::terrain::{self, Edit},
    storage,
};
use std::path::Path;
fn main() -> Result<(), String> {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    if a.len() == 2 && a[0] == "--open" {
        let repo = Repository::open(Path::new(&a[1]))?;
        let editor = repo.load_model()?;
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"elements":editor.project.elements.len(),"terrain":terrain::summary(&editor.project.site),"mode":"read_only_reopen"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if a.len() != 6 {
        return Err("Usage: terrain_admission <input-model> <source.obj> <metre|millimetre|centimetre|inch|foot> <model_xyz|site_reference> <new-repository> <new-output-model>; or --open <repository>".into());
    }
    let out = Path::new(&a[5]);
    if std::fs::symlink_metadata(out).is_ok() {
        return Err("Output already exists".into());
    }
    let baseline = storage::FileVersion::read(out)?;
    let editor = Editor::from_stored_document(Path::new(&a[0]))?;
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut repo = Repository::create_for_editor(Path::new(&a[4]), &host.document.editor)?;
    let source = repo.add_source(Path::new(&a[1]))?;
    let unit: LengthUnit = serde_json::from_value(serde_json::Value::String(a[2].clone()))
        .map_err(|e| e.to_string())?;
    repo.confirm_unit(&source, Some(unit))?;
    let placement = match a[3].as_str() {
        "model_xyz" => TerrainPlacement::ModelXyz,
        "site_reference" => TerrainPlacement::SiteReference,
        _ => return Err("Choose explicit terrain placement".into()),
    };
    let proposal = repo.preview_terrain(
        &host.document.editor.project.site,
        &source,
        placement,
        "Terrain declaration; not survey approval".into(),
    )?;
    let guard = repo.guard_terrain_commit(&proposal)?;
    let receipt = host
        .dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![ModelCommand::Terrain {
                    edit: Edit::Import { proposal },
                }],
            },
        )?
        .ok_or("Missing receipt")?;
    drop(guard);
    let after = host.document.editor.project.clone();
    if after.elements != original.elements {
        return Err("Element geometry changed".into());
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
        out,
        &baseline,
        host.document.editor.project_identity(),
    )?;
    let reopened = Editor::from_stored_document(out)?;
    let portable = Repository::open(repo.root())?.load_model()?;
    if reopened.project != after || portable.project != after {
        return Err("Reopen mismatch".into());
    }
    let surface = after.site.terrain.as_ref().ok_or("No terrain")?;
    let samples = [[0., 0.], [3., 2.], [4., 3.], [8., 6.], [-1., 0.]]
        .into_iter()
        .map(|xy| Ok(serde_json::json!({"xy_m":xy,"height":surface.geometry.height_at(xy)?})))
        .collect::<Result<Vec<_>, String>>()?;
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"receipt":receipt,"source":source,"document_id":reopened.project_identity(),"elements":after.elements.len(),"original_elements_equal":true,"undo_redo_reopen":"pass","terrain":after.site.terrain,"summary":terrain::summary(&after.site),"samples":samples,"approval":"explicit controlled declaration only; not survey approval"})).map_err(|e|e.to_string())?);
    Ok(())
}
