//! Explicit saved-case fixture for task association, not AI or native acceptance.
use atelier_bim::{
    automation::ReadService,
    automation_change::{ChangeService, Commit, Operation},
    command::ModelCommand,
    design_process::service,
    editor::Editor,
    model::{Point, Shape},
    storage,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path, time::Instant};

fn sha(path: &Path) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(fs::read(path).map_err(|e| e.to_string())?)
    ))
}
fn write_new(path: &Path, value: &Value) -> Result<(), String> {
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}
fn inspect(root: &Path) -> Result<Value, String> {
    let editor = Editor::from_stored_document(&root.join("committed.openarchi.json"))?;
    let mut changes = ChangeService::new("task-resume-readonly".into(), false)
        .with_journal_directory(root.join("journal"));
    let start = Instant::now();
    let checkpoint = changes.task_checkpoint(&editor);
    let cold_ms = start.elapsed().as_secs_f64() * 1000.;
    if checkpoint["total"] != 1 || checkpoint["operations"][0]["current_effect"] != "AfterImage" {
        return Err(format!(
            "Checkpoint does not match saved model: {checkpoint}"
        ));
    }
    let row = &checkpoint["operations"][0];
    let lookup = changes.operation(
        &editor,
        Operation {
            target: ReadService::new("task-resume-readonly".into()).target(&editor),
            original_target: Some(
                serde_json::from_value(row["original_target"].clone())
                    .map_err(|e| e.to_string())?,
            ),
            request_id: row["operation_identity"]["request_id"]
                .as_str()
                .ok_or("Missing original request")?
                .into(),
        },
    );
    if lookup["result"]["status"] != "committed"
        || lookup["result"]["operation_identity"] != row["operation_identity"]
    {
        return Err("Original lookup differs".into());
    }
    let start = Instant::now();
    let hot = changes.task_checkpoint(&editor);
    let hot_ms = start.elapsed().as_secs_f64() * 1000.;
    if hot != checkpoint
        || !editor.undo.is_empty()
        || editor.revision != 0
        || changes.write_authorization(&editor).is_ok()
    {
        return Err("Read-only resume changed model or granted writes".into());
    }
    Ok(
        json!({"checkpoint":checkpoint,"original_lookup":lookup,"new_process_readonly":true,"revision":editor.revision,"writes_granted":false,"checkpoint_cold_ms":cold_ms,"checkpoint_hot_ms":hot_ms}),
    )
}
fn run(input: &Path, root: &Path) -> Result<Value, String> {
    let input_sha = sha(input)?;
    let original_editor = Editor::from_stored_document(input)?;
    let original = original_editor.project.clone();
    let task = original
        .design_process
        .task()
        .ok_or("Saved case has no active task")?
        .id
        .clone();
    let option = original.plan_options.active_design_option;
    let zone = original
        .elements
        .iter()
        .find(|e| e.design_option == option && matches!(e.shape, Shape::Zone { .. }))
        .ok_or("No active candidate Zone")?
        .id;
    let request = storage::new_document_identity();
    fs::create_dir(root).map_err(|e| e.to_string())?;
    let input_copy = root.join("input-copy.openarchi.json");
    storage::save_document(&original, &input_copy, original_editor.project_identity())?;
    let mut editor = Editor::from_stored_document(&input_copy)?;
    let target = ReadService::new("task-checkpoint-case".into()).target(&editor);
    write_new(
        &root.join("operation-plan.json"),
        &json!({"input":input,"input_sha256":input_sha,"task_id":task,"target":target,"request_id":request,"zone":zone,"offset_m":[0.025,0.],"entry":"controlled library fixture; not AI or architectural approval","recovery":"inspect original journal identity; never rerun run with a replacement ID"}),
    )?;
    let mut changes = ChangeService::new("task-checkpoint-case".into(), true)
        .with_journal_directory(root.join("journal"));
    let start = Instant::now();
    let prepared = service::prepare_edit(&editor, zone, Point::new(0.025, 0.), None)?;
    let prepare_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let preview = changes.prepare_task_proposal(
        &editor,
        target.clone(),
        &task,
        "Controlled candidate translation; not adopted design",
        prepared,
    );
    let admission_ms = start.elapsed().as_secs_f64() * 1000.;
    let preview_id = preview["result"]["preview_id"]
        .as_str()
        .ok_or_else(|| preview.to_string())?
        .to_string();
    let start = Instant::now();
    let receipt = changes.commit(
        &mut editor,
        Commit {
            target: target.clone(),
            preview_id,
            request_id: request.clone(),
        },
    );
    let commit_ms = start.elapsed().as_secs_f64() * 1000.;
    if receipt["result"]["status"] != "committed" {
        return Err(receipt.to_string());
    }
    let committed = editor.project.clone();
    let committed_path = root.join("committed.openarchi.json");
    storage::save_document(&committed, &committed_path, editor.project_identity())?;
    editor.apply(ModelCommand::MoveElements {
        ids: vec![zone],
        offset: Point::new(0., 0.03),
    })?;
    let manual = editor.project.clone();
    let conflict = changes.task_checkpoint(&editor);
    let denied = changes.prepare_task_proposal(
        &editor,
        target,
        &task,
        "Do not revert inserted edit",
        service::prepare_edit(&editor, zone, Point::new(-0.025, -0.03), None)?,
    );
    if conflict["operations"][0]["phase"] != "committed"
        || conflict["operations"][0]["current_effect"] != "Conflict"
        || denied["error"]["code"] != "WRITE_AUTHORIZATION_SUSPENDED"
        || editor.project != manual
    {
        return Err(format!("User edit protection failed: {conflict} {denied}"));
    }
    let manual_path = root.join("manual-edit-preserved.openarchi.json");
    storage::save_document(&manual, &manual_path, editor.project_identity())?;
    for old in &original.elements {
        let mut expected = old.clone();
        if old.id == zone {
            expected.translate(Point::new(0.025, 0.));
            expected.translate(Point::new(0., 0.03));
        }
        if manual.elements.iter().find(|e| e.id == old.id) != Some(&expected) {
            return Err("Unrelated geometry changed".into());
        }
    }
    if manual.design_process != original.design_process
        || Editor::from_stored_document(&manual_path)?.project != manual
        || sha(input)? != input_sha
    {
        return Err("History, saved output or protected input changed".into());
    }
    drop(changes);
    let child = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("inspect")
        .arg(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !child.status.success() {
        return Err(String::from_utf8_lossy(&child.stderr).to_string());
    }
    let resume: Value = serde_json::from_slice(&child.stdout).map_err(|e| e.to_string())?;
    let report = json!({"input":input,"input_sha256":input_sha,"input_unchanged":true,"task_id":task,"request_id":request,"zone":zone,"elements":manual.elements.len(),"committed":committed_path,"committed_sha256":sha(&committed_path)?,"manual_copy":manual_path,"manual_sha256":sha(&manual_path)?,"receipt":receipt,"manual_conflict":conflict,"denied":denied,"resume":resume,"prepare_ms":prepare_ms,"durable_admission_ms":admission_ms,"durable_commit_ms":commit_ms,"unrelated_elements_and_choices_unchanged":true,"reopened_equal":true,"real_AI":"not_run","native":"not_run","full_L2":"incomplete","latest_design_promotion":false});
    write_new(&root.join("readback.json"), &report)?;
    Ok(report)
}
fn native_run(input: &Path, root: &Path) -> Result<Value, String> {
    use atelier_bim::application_host::ApplicationHost;
    use std::rc::Rc;
    let input_sha = sha(input)?;
    let original_editor = Editor::from_stored_document(input)?;
    let original = original_editor.project.clone();
    let task = original
        .design_process
        .task()
        .ok_or("No saved active task")?
        .id
        .clone();
    let option = original.plan_options.active_design_option;
    let zone = original
        .elements
        .iter()
        .find(|e| e.design_option == option && matches!(e.shape, Shape::Zone { .. }))
        .ok_or("No active candidate Zone")?
        .id;
    fs::create_dir(root).map_err(|e| e.to_string())?;
    let input_copy = root.join("input-copy.openarchi.json");
    storage::save_document(&original, &input_copy, original_editor.project_identity())?;
    let mut host = ApplicationHost::new(atelier_bim::model::Project::default());
    host.document.editor = Editor::from_stored_document(&input_copy)?;
    host.configure_operation_journal(Some(root.join("journal")))?;
    let target = host.operation_target();
    let request = storage::new_document_identity();
    write_new(
        &root.join("operation-plan.json"),
        &json!({"input":input,"input_sha256":input_sha,"task_id":task,"target":target,"request_id":request,"zone":zone,"offset_m":[0.025,0.],"entry":"controlled native ApplicationHost confirmation fixture; no AI/client approval","recover":"inspect original operation/journal; do not replay native-run with a new identity"}),
    )?;
    let start = Instant::now();
    let prepared = Rc::new(service::prepare_edit(
        &host.document.editor,
        zone,
        Point::new(0.025, 0.),
        None,
    )?);
    let prepare_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let receipt = host.confirm_task_prepared(
        host.context(),
        &request,
        "Controlled native confirmation; not adopted design",
        prepared,
    );
    let durable_commit_ms = start.elapsed().as_secs_f64() * 1000.;
    if receipt["result"]["status"] != "committed" {
        return Err(receipt.to_string());
    }
    let committed = host.document.editor.project.clone();
    let committed_path = root.join("committed.openarchi.json");
    storage::save_document(
        &committed,
        &committed_path,
        host.document.editor.project_identity(),
    )?;
    let stale_context = host.context();
    let stale = Rc::new(service::prepare_edit(
        &host.document.editor,
        zone,
        Point::new(-0.025, 0.),
        None,
    )?);
    host.document.editor.apply(ModelCommand::MoveElements {
        ids: vec![zone],
        offset: Point::new(0., 0.03),
    })?;
    let manual = host.document.editor.project.clone();
    let denied = host.confirm_task_prepared(
        stale_context,
        &storage::new_document_identity(),
        "Stale native preview must not override user edit",
        stale,
    );
    if denied["error"]["code"] != "REVISION_CONFLICT" || host.document.editor.project != manual {
        return Err(format!("Stale native preview changed user state: {denied}"));
    }
    let conflict = host.task_operations();
    if conflict["total"] != 1
        || conflict["operations"][0]["current_effect"] != "Conflict"
        || conflict["operations"][0]["native_confirmation"] != true
    {
        return Err(conflict.to_string());
    }
    let manual_path = root.join("manual-edit-preserved.openarchi.json");
    storage::save_document(
        &manual,
        &manual_path,
        host.document.editor.project_identity(),
    )?;
    for old in &original.elements {
        let mut expected = old.clone();
        if old.id == zone {
            expected.translate(Point::new(0.025, 0.));
            expected.translate(Point::new(0., 0.03));
        }
        if manual.elements.iter().find(|e| e.id == old.id) != Some(&expected) {
            return Err("Unrelated geometry changed".into());
        }
    }
    if manual.design_process != original.design_process
        || Editor::from_stored_document(&manual_path)?.project != manual
        || sha(input)? != input_sha
    {
        return Err("Protected input, choices or reopen differs".into());
    }
    drop(host);
    let child = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("inspect")
        .arg(root)
        .output()
        .map_err(|e| e.to_string())?;
    if !child.status.success() {
        return Err(String::from_utf8_lossy(&child.stderr).into());
    }
    let resume: Value = serde_json::from_slice(&child.stdout).map_err(|e| e.to_string())?;
    let report = json!({"input":input,"input_sha256":input_sha,"input_unchanged":true,"task_id":task,"request_id":request,"zone":zone,"elements":manual.elements.len(),"committed":committed_path,"committed_sha256":sha(&committed_path)?,"manual_copy":manual_path,"manual_sha256":sha(&manual_path)?,"receipt":receipt,"manual_conflict":conflict,"denied":denied,"resume":resume,"prepare_ms":prepare_ms,"durable_commit_ms":durable_commit_ms,"writer":"native ApplicationHost; no transport or remote grant required","unrelated_elements_and_choices_unchanged":true,"reopened_equal":true,"real_AI":"not_run","native_desktop":"not_run; fixture only","full_L2":"incomplete","latest_design_promotion":false});
    write_new(&root.join("readback.json"), &report)?;
    Ok(report)
}

fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let report =
        match args.as_slice() {
            [mode, root] if mode == "inspect" => inspect(Path::new(root))?,
            [mode, input, root] if mode == "run" => run(Path::new(input), Path::new(root))?,
            [mode, input, root] if mode == "native-run" => native_run(Path::new(input), Path::new(root))?,
            _ => return Err(
                "usage: design_task_checkpoint_case run|native-run INPUT NEW_DIRECTORY | inspect DIRECTORY"
                    .into(),
            ),
        };
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}
