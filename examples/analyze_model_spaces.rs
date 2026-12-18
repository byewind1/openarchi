//! Read-only, typed analysis of an explicit project and request; no private data dependency.
use atelier_bim::{
    automation::{ReadService, SpaceRequest},
    editor::Editor,
    zones::analysis::AnalysisOptions,
};
use sha2::{Digest, Sha256};
use std::{fs, io::Read, path::Path};
fn sha(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: analyze_model_spaces INPUT_MODEL ANALYSIS_OPTIONS_JSON_FILE".into());
    }
    let input = Path::new(&args[0]);
    let before = sha(input)?;
    let editor = Editor::from_stored_document(input)?;
    let mut raw = vec![];
    fs::File::open(&args[1])
        .map_err(|e| e.to_string())?
        .take(65537)
        .read_to_end(&mut raw)
        .map_err(|e| e.to_string())?;
    if raw.len() > 65536 {
        return Err("Analysis request exceeds64 KiB".into());
    }
    let options: AnalysisOptions = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    let service = ReadService::new("offline-space-analysis".into());
    let result = service
        .analyze_spaces(
            &editor,
            &SpaceRequest {
                target: service.target(&editor),
                expected_revision: editor.revision,
                options,
            },
        )
        .map_err(|e| e.code.to_string())?;
    if sha(input)? != before {
        return Err("Input file changed during analysis".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"input":input,"input_sha256":before,"document_identity":editor.project_identity(),"entry":"ReadService::analyze_spaces, explicit typed options, readonly","model_changed":false,"compliance_verdict":"not_evaluated","real_ai":"not_run","result":result})).map_err(|e|e.to_string())?);
    Ok(())
}
