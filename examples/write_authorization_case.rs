//! Controlled session-grant exercise on an explicit saved case, never an AI execution claim.
use atelier_bim::{
    automation::ReadService,
    automation_change::{ChangeService, Commit, Operation, PrepareNative},
    command::ModelCommand,
    editor::Editor,
    model::{Point, Shape},
    storage,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
fn sha(p: &Path) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(fs::read(p).map_err(|e| e.to_string())?)
    ))
}
fn write_new(p: &Path, v: &Value) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: write_authorization_case INPUT_MODEL NEW_OUTPUT_DIRECTORY".into());
    }
    let input = Path::new(&args[0]);
    let out = Path::new(&args[1]);
    let input_sha = sha(input)?;
    let mut editor = Editor::from_stored_document(input)?;
    let original = editor.project.clone();
    let option = original.plan_options.active_design_option;
    let id = original
        .elements
        .iter()
        .find(|e| {
            e.design_option == option && e.story == 0 && matches!(e.shape, Shape::Zone { .. })
        })
        .map(|e| e.id)
        .ok_or("Current case has no active candidate Zone")?;
    let ids = (0..3)
        .map(|_| storage::new_document_identity())
        .collect::<Vec<_>>();
    fs::create_dir(out).map_err(|e| e.to_string())?;
    write_new(
        &out.join("operation-plan.json"),
        &json!({"input":input,"input_sha256":input_sha,"document":editor.project_identity(),"requests":ids,"space":id,"output":out,"entry":"controlled typed fixture; no AI or user/client approval","recover":"inspect original journal/IDs and output on interruption; do not replay writes with new identities"}),
    )?;
    // Bind journal/file recovery to our owned working copy, never the protected input path.
    let input_copy = out.join("input-copy.openarchi.json");
    storage::save_document(&original, &input_copy, editor.project_identity())?;
    editor = Editor::from_stored_document(&input_copy)?;
    if editor.project != original {
        return Err("Protected working copy differs".into());
    }
    let read = ReadService::new("controlled-session-grant".into());
    let target = read.target(&editor);
    let mut service = ChangeService::new("controlled-session-grant".into(), true)
        .with_journal_directory(out.join("journal"));
    service.observe_document(&editor);
    let mut receipts = vec![];
    for request in &ids[..2] {
        let p:PrepareNative=serde_json::from_value(json!({"target":target,"expected_revision":editor.revision,"expected_context_revision":read.context_revision(&editor),"change":{"version":1,"edits":[{"operation":"move","targets":[{"kind":"existing","value":id}],"offset":{"x":0.01,"y":0.0}}]}})).map_err(|e|e.to_string())?;
        let preview = service.prepare_native(&editor, p);
        let preview_id = preview["result"]["preview_id"]
            .as_str()
            .ok_or_else(|| format!("prepare failed: {preview}"))?;
        let result = service.commit(
            &mut editor,
            Commit {
                target: target.clone(),
                preview_id: preview_id.into(),
                request_id: request.clone(),
            },
        );
        if result["result"]["status"] != "committed" {
            return Err(result.to_string());
        }
        receipts.push(result);
    }
    editor.apply(ModelCommand::MoveElements {
        ids: vec![id],
        offset: Point::new(0., 0.03),
    })?;
    let user_inserted = editor.project.clone();
    let history = editor.undo.len();
    let context = read
        .context(&editor, &target)
        .map_err(|e| e.code.to_string())?;
    let p:PrepareNative=serde_json::from_value(json!({"target":target,"expected_revision":editor.revision,"expected_context_revision":context["context_revision"],"change":{"version":1,"edits":[{"operation":"move","targets":[{"kind":"existing","value":id}],"offset":{"x":-0.02,"y":-0.03}}]}})).map_err(|e|e.to_string())?;
    let denied = service.prepare_native(&editor, p);
    if denied["error"]["code"] != "WRITE_AUTHORIZATION_SUSPENDED" {
        return Err(format!("manual edit fence failed: {denied}"));
    }
    let lookup = service.operation(
        &editor,
        Operation {
            target: target.clone(),
            request_id: ids[1].clone(),
            original_target: None,
        },
    );
    if lookup["result"]["status"] != "committed" {
        return Err("Original operation lookup failed".into());
    }
    if editor.project != user_inserted || editor.undo.len() != history {
        return Err("Unauthorized continuation changed user state".into());
    }
    for e in &original.elements {
        let mut expected = e.clone();
        if e.id == id {
            expected.translate(Point::new(0.01, 0.));
            expected.translate(Point::new(0.01, 0.));
            expected.translate(Point::new(0., 0.03));
        }
        if editor.project.elements.iter().find(|x| x.id == e.id) != Some(&expected) {
            return Err("Unrelated geometry changed".into());
        }
    }
    if editor.project.design_process != original.design_process {
        return Err("Stored task/choice history changed".into());
    }
    let model = out.join("manual-edit-preserved.openarchi.json");
    storage::save_document(&editor.project, &model, editor.project_identity())?;
    let reopened = Editor::from_stored_document(&model)?;
    if reopened.project != user_inserted {
        return Err("Saved probe differs".into());
    }
    if sha(input)? != input_sha {
        return Err("Protected input changed".into());
    }
    let report = json!({"input":input,"input_sha256":input_sha,"output":model,"output_sha256":sha(&model)?,"document_id":editor.project_identity(),"elements":editor.project.elements.len(),"edited_id":id,"owned_moves_m":[[0.01,0.],[0.01,0.]],"manual_move_m":[0.,0.03],"receipts":receipts,"denied":denied,"original_lookup":lookup,"authorization":service.authorization_status(&editor),"manual_insert_preserved":true,"unrelated_elements_unchanged":true,"stored_choices_unchanged":true,"reopened_equal":true,"save_entry":"manual fixture snapshot, not unauthorized remote save","real_AI":"not_run","native_UI":"not_run","full_L2":"incomplete"});
    write_new(&out.join("readback.json"), &report)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}
