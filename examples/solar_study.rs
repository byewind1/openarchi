//! Bounded developer entry for W10's read-only core, not the native W11 workflow.
//! PROJECT PARAMS NEW_OUTPUT. Existing output/intent is never replaced or replayed.
use atelier_bim::{editor::Editor, solar};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Parameters {
    blocker_ids: Vec<u64>,
    assumed_north: Option<solar::North>,
    request: Option<solar::Request>,
}
fn create(path: &Path, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("Expected PROJECT PARAMS NEW_OUTPUT".into());
    }
    let project = Path::new(&args[0]);
    let params = Path::new(&args[1]);
    let output = Path::new(&args[2]);
    let intent = output.with_extension("request-receipt.json");
    if fs::symlink_metadata(output).is_ok() || fs::symlink_metadata(&intent).is_ok() {
        return Err("Solar output or original request exists; inspect it, do not replay".into());
    }
    let mut bytes = vec![];
    fs::File::open(params)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("Solar parameters exceed1MiB".into());
    }
    let input: Parameters = serde_json::from_slice(&bytes)?;
    let editor = Editor::from_stored_document(project)?;
    for page in &editor.project.drawings.pages {
        atelier_bim::drawings::verified_bytes(page)?;
    }
    let source = editor
        .file_generation()
        .ok_or("Loaded project has no byte identity")?
        .to_owned();
    // A unique filesystem destination is the recovery handle. No model command or provider call.
    let record = serde_json::json!({"project":project,"project_sha256":source,"parameters":input,"parameters_sha256":atelier_bim::drawings::digest(&bytes),"algorithm":solar::ALGORITHM,"output":output,"model_write":false,"recovery":"Inspect original destination and this request; never replace an unknown output."});
    create(&intent, &serde_json::to_vec_pretty(&record)?)?;
    let mut missing = vec![];
    let snapshot = if editor.project.site.true_north.is_none() && input.assumed_north.is_none() {
        missing.push(
            "True north is unknown; a declaration or explicit assumption is needed".to_owned(),
        );
        None
    } else {
        Some(solar::capture(
            &editor.project,
            &input.blocker_ids,
            input.assumed_north.clone(),
        )?)
    };
    if input.request.is_none() {
        missing.push("Location, UTC interval and receivers are unknown; no site/date inferred from the project name".to_owned());
    }
    let result = match (&snapshot, &input.request) {
        (Some(s), Some(r)) => Some(solar::run(s, r)?),
        _ => None,
    };
    let current = atelier_bim::storage::FileVersion::read(project)?
        .token()
        .as_deref()
        == Some(source.as_str());
    let value = serde_json::json!({"schema_version":1,"algorithm":solar::ALGORITHM,"project_id":editor.project_identity(),"project_file_sha256":source,"status":if missing.is_empty(){"computed_declared_scenario"}else{"needs_input"},"missing":missing,"semantics":solar::SEMANTICS,"scope":"Selected opaque concept envelopes only; other BIM/terrain/materials not silently included","snapshot":snapshot,"result":result,"original_authority":"not_verified_by_kernel","compliance_verdict":"not_evaluated","entry":"developer example; native Job/Diagram integration pending","model_write":false,"project_file_still_current_at_observation":current});
    let bytes = serde_json::to_vec_pretty(&value)?;
    if bytes.len() as u64 > atelier_bim::storage::MAX_PROJECT_BYTES {
        return Err(
            "Solar result exceeds32MiB; original request retained, no artifact published".into(),
        );
    }
    create(output, &bytes)?;
    println!(
        "{}",
        serde_json::json!({"output":output,"status":value["status"],"model_write":false})
    );
    Ok(())
}
