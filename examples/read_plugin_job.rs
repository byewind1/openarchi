//! Read portable/plugin job evidence without loading a provider or dispatching work.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let bundle =
        match args.as_slice() {
            [mode, path] if mode == "read" => {
                atelier_bim::plugins::jobs::Bundle::read_export(std::path::Path::new(path))?
            }
            [mode, root, project, request] if mode == "query" => {
                atelier_bim::plugins::jobs::Jobs::new(root.into()).query(project, request)?
            }
            _ => return Err(
                "read <job.json> | query <job-root> <original-project-id> <original-request-id>"
                    .into(),
            ),
        };
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"write":"none","phase":bundle.phase(),"job":bundle})
        )?
    );
    Ok(())
}
