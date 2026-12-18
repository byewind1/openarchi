//! Explicit repository-metadata report command and read-only operation lookup.
use atelier_bim::project_repository::{Repository, quality::Draft};
use std::path::Path;
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 3 && args[0] == "--operation" {
        let repo = Repository::open(Path::new(&args[1]))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&repo.review_operation(&args[2])?)
                .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if args.len() != 3 {
        return Err("Usage: source_quality <repository> <draft.json> <saved-operation-id> OR --operation <repository> <id>".into());
    }
    let bytes = std::fs::read(&args[1]).map_err(|e| e.to_string())?;
    if bytes.len() > 64 * 1024 {
        return Err("Review input exceeds64 KiB".into());
    }
    let draft: Draft = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let mut repo = Repository::open(Path::new(&args[0]))?;
    let review = repo.record_source_review(&args[2], draft)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&review).map_err(|e| e.to_string())?
    );
    Ok(())
}
