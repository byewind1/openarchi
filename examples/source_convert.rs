//! Offline explicit conversion into an existing project, retaining original operation receipt.
use atelier_bim::project_repository::Repository;
use std::{path::Path, time::Duration};
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err(
            "Usage: source_convert <project-folder> <stored-source-hash> <dwg2dxf-executable>"
                .into(),
        );
    }
    let mut repo = Repository::open(Path::new(&args[0]))?;
    let receipt = repo.convert_dwg(&args[1], Path::new(&args[2]), Duration::from_secs(300))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())?
    );
    if receipt.status == "failed" {
        return Err(format!(
            "Conversion failed; original receipt jobs/{}/receipt.json",
            receipt.operation_id
        ));
    }
    Ok(())
}
