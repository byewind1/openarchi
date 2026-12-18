//! Local, offline source admission utility. All paths are supplied explicitly.
use atelier_bim::{editor::Editor, model::Project, project_repository::Repository};
use std::path::Path;
fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let first = args
        .next()
        .ok_or("Usage: project_sources [--open] <project-folder> <source>...")?;
    if first == "--copy" {
        let source = args.next().ok_or("Missing source project folder")?;
        let destination = args.next().ok_or("Missing new copy folder")?;
        let copy = Repository::open(Path::new(&source))?.copy_to(Path::new(&destination))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&copy.manifest).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let (root, existing) = if first == "--open" {
        (args.next().ok_or("Missing project folder")?, true)
    } else {
        (first, false)
    };
    let mut repository = if existing {
        Repository::open(Path::new(&root))?
    } else {
        Repository::create_for_editor(Path::new(&root), &Editor::new(Project::default()))?
    };
    let before = repository.load_model()?;
    for source in args {
        repository.add_source(Path::new(&source))?;
    }
    let reopened = Repository::open(Path::new(&root))?;
    let model = reopened.load_model()?;
    if model.project != before.project || model.project_identity() != before.project_identity() {
        return Err("Model roundtrip mismatch".into());
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&reopened.manifest).map_err(|e| e.to_string())?
    );
    Ok(())
}
