//! Persist a source exclusion with its factual reason, keeping every original artifact.
use atelier_bim::project_repository::Repository;
use std::path::Path;
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("Usage: source_reject <project-folder> <source-hash> <reason>".into());
    }
    let mut repo = Repository::open(Path::new(&args[0]))?;
    repo.reject_source(&args[1], &args[2])?;
    println!(
        "{}",
        serde_json::to_string_pretty(&repo.manifest).map_err(|e| e.to_string())?
    );
    Ok(())
}
