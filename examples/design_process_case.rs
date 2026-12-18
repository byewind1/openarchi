//! Explicit controlled L1 exercise on a new portable copy; never overwrites inputs.
//! Manual typed fixture input, not AI generation or client approval.
use atelier_bim::{
    application_host::ApplicationHost,
    design_process::{Entry, Statement, StatementKind, service},
    editor::Editor,
    model::{Point, Shape},
    project_repository::Repository,
    storage,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Instant};
fn sha(path: &Path) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(fs::read(path).map_err(|e| e.to_string())?)
    ))
}
fn json_file(path: &Path, value: &impl serde::Serialize) -> Result<(), String> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    file.write_all(&bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if (args.len() == 2 || args.len() == 3) && args[0] == "--open" {
        let editor = Editor::from_stored_document(Path::new(&args[1]))?;
        let repository = args
            .get(2)
            .map(|path| Repository::open(Path::new(path)))
            .transpose()?;
        let updates =
            atelier_bim::design_process::update::query(&editor.project, repository.as_ref(), 0, 4)?;
        let service = atelier_bim::automation::ReadService::new("offline-reopened-design".into());
        let context = service
            .context(&editor, &service.target(&editor))
            .map_err(|e| e.code.to_string())?;
        let comparison = editor
            .project
            .design_process
            .task()
            .map(|t| t.compare(&editor.project))
            .transpose()?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"context":context,"comparison":comparison,"task_updates":updates,"read_only":true})
            )
            .map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if args.len() != 3 {
        return Err(
            "usage: design_process_case INPUT_MODEL SOURCE_REPOSITORY NEW_OUTPUT_DIRECTORY".into(),
        );
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[2]);
    let input_sha = sha(input)?;
    let editor = Editor::from_stored_document(input)?;
    let source = Repository::open(Path::new(&args[1]))?;
    if source.manifest.document_id != editor.project_identity() {
        return Err("Model/repository identity mismatch".into());
    }
    let original = editor.project.clone();
    let source_ids = original
        .elements
        .iter()
        .filter(|e| {
            e.story == 0
                && e.design_option.is_none()
                && e.worksheet.is_none()
                && matches!(e.shape, Shape::Zone { .. })
        })
        .map(|e| e.id)
        .collect::<Vec<_>>();
    let ids = (0..4)
        .map(|_| storage::new_document_identity())
        .collect::<Vec<_>>();
    fs::create_dir(output).map_err(|e| e.to_string())?;
    // Durable original identities before any shared-model or repository mutation.
    json_file(
        &output.join("operation-plan.json"),
        &json!({"input":input,"input_sha256":input_sha,"document":editor.project_identity(),"requests":ids,"target":"new output copy only","entry":"controlled manual typed fixture; not AI, not client approval","on_interruption":"inspect this directory and original request IDs; do not rerun this write with a new output identity"}),
    )?;
    let mut repo = source.copy_to(&output.join("repository"))?;
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut timings = vec![];
    let start = Instant::now();
    let p = service::prepare_create(
        &host.document.editor,
        &ids[0],
        service::Draft {
            name: "南庭之家：空间净高探索（受控）".into(),
            question: "在保留原边界与空间数量的前提下，比较原净高与客厅净高增加 0.15 m 的方向"
                .into(),
            statements: vec![
                Statement {
                    kind: StatementKind::Requirement,
                    text: "本次探索保留既有空间边界和数量；这是试验要求，未作规范判定".into(),
                },
                Statement {
                    kind: StatementKind::Preference,
                    text: "暂优先保留原方案，净高变化保留供讨论".into(),
                },
                Statement {
                    kind: StatementKind::Assumption,
                    text: "仅将一个空间净高增加0.15m；设计试算，非现场测绘或客户核准".into(),
                },
                Statement {
                    kind: StatementKind::Unknown,
                    text: "用途、审批、法规适用性及独立日照/风/通风结论未核准".into(),
                },
            ],
            candidate_names: ["A · 保留净高".into(), "B · 客厅净高试算".into()],
            source_ids,
            entry: Entry::ManualInterface,
        },
    )?;
    timings.push(json!({"boundary":"prepare_create (full snapshot, CPU)","ms":start.elapsed().as_secs_f64()*1000.}));
    let start = Instant::now();
    let create = host.commit_prepared(host.context(), &ids[0], &p)?;
    timings
        .push(json!({"boundary":"commit_create (CPU)","ms":start.elapsed().as_secs_f64()*1000.}));
    let task = host
        .document
        .editor
        .project
        .design_process
        .task()
        .ok_or("No task")?
        .clone();
    let a = task.candidates[0].option;
    let b = task.candidates[1].option;
    let p = service::prepare_activate(&host.document.editor, Some(b))?;
    host.commit_prepared(host.context(), &ids[1], &p)?;
    let target = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| {
            e.design_option == Some(b)
                && matches!(&e.shape,Shape::Zone{spec} if spec.purpose == "living")
        })
        .ok_or("No B space")?;
    let space = target.id;
    let old_height = if let Shape::Zone { spec } = &target.shape {
        spec.height
    } else {
        return Err("Not Zone".into());
    };
    let start = Instant::now();
    let p = service::prepare_edit(
        &host.document.editor,
        space,
        Point::new(0., 0.),
        Some(old_height + 0.15),
    )?;
    timings.push(json!({"boundary":"prepare_edit (full snapshot, CPU)","ms":start.elapsed().as_secs_f64()*1000.}));
    let start = Instant::now();
    let edited = host.commit_prepared(host.context(), &ids[2], &p)?;
    timings.push(json!({"boundary":"commit_edit (CPU)","ms":start.elapsed().as_secs_f64()*1000.}));
    let start = Instant::now();
    let comparison = task.compare(&host.document.editor.project)?;
    timings.push(json!({"boundary":"compare both candidates (CPU; first call, prior preparation may warm geometry)","ms":start.elapsed().as_secs_f64()*1000.}));
    if !comparison.basis_current || !comparison.different {
        return Err("Candidate comparison invalid".into());
    }
    let start = Instant::now();
    let warm = task.compare(&host.document.editor.project)?;
    timings.push(json!({"boundary":"repeat compare (CPU; same live project)","ms":start.elapsed().as_secs_f64()*1000.}));
    if warm != comparison {
        return Err("Repeated comparison differs".into());
    }
    let p = service::prepare_choose(
        &host.document.editor,
        &ids[3],
        &task.id,
        a,
        "受控人工选择：暂保留原净高；B仅用于净高/体积讨论，尚无结构、能耗或合规判定".into(),
        comparison.fingerprint.clone(),
        Entry::ManualInterface,
        "Controlled manual fixture; not client approval".into(),
    )?;
    let choice = host.commit_prepared(host.context(), &ids[3], &p)?;
    for old in &original.elements {
        let mut expected = old.clone();
        if task.source_zone_ids.contains(&old.id) {
            expected.design_option = Some(task.baseline_option);
        }
        if host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == old.id)
            != Some(&expected)
        {
            return Err("Original model changed beyond declared membership".into());
        }
    }
    repo.checkpoint(
        &host.document.editor.project,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    let model = output.join("南庭之家-L1空间净高候选.openarchi.json");
    storage::save_document(
        &host.document.editor.project,
        &model,
        host.document.editor.project_identity(),
    )?;
    let reopened = Editor::from_stored_document(&model)?;
    let repo_reopen = Repository::open(repo.root())?.load_model()?;
    if reopened.project != host.document.editor.project
        || repo_reopen.project != host.document.editor.project
        || reopened.project_identity() != host.document.editor.project_identity()
    {
        return Err("Saved/repository reopen differs".into());
    }
    if sha(input)? != input_sha {
        return Err("Protected input changed".into());
    }
    let report = json!({"input":input,"input_sha256":input_sha,"output":model,"output_sha256":sha(&model)?,"document_id":reopened.project_identity(),"task":task,"comparison":comparison,"choice":reopened.project.design_process.decisions.last(),"input_elements":original.elements.len(),"output_elements":reopened.project.elements.len(),"edited_space":space,"old_height_m":old_height,"new_height_m":old_height+0.15,"receipts":[create,edited,choice],"timings":timings,"saved_reopen_equal":true,"repository_reopen_equal":true,"original_geometry_unchanged":true,"formal_case_promoted":false,"real_ai":"not_run","native_package":"not_run","compliance":"not_evaluated","sidecar_portability":"repository copy verified by existing Repository::copy_to; no power-loss or cross-file atomicity claim"});
    json_file(&output.join("readback.json"), &report)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}
