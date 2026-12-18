//! Explicit protected-copy save/clone/validation measurement; never dispatches a job.
use atelier_bim::{editor::Editor, storage};
use std::{path::PathBuf, time::Instant};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let input = PathBuf::from(args.first().ok_or("input project required")?);
    let output = PathBuf::from(args.get(1).ok_or("NEW output directory required")?);
    std::fs::create_dir(&output)?;
    let before = std::fs::read(&input)?;
    let begin = Instant::now();
    let e = Editor::from_stored_document(&input)?;
    let load_ms = begin.elapsed().as_secs_f64() * 1000.;
    let begin = Instant::now();
    let plan = if let Some(root) = args.get(2) {
        let mut host = atelier_bim::application_host::ApplicationHost::new(e.project.clone());
        host.document
            .editor
            .adopt_document_identity(e.project_identity().to_owned())?;
        host.jobs = Some(atelier_bim::plugins::jobs::Jobs::new(PathBuf::from(root)));
        Some(host.project_snapshot_for_save())
    } else {
        None
    };
    let plan_prepare_ms = begin.elapsed().as_secs_f64() * 1000.;
    let begin = Instant::now();
    let project = if let Some(plan) = plan {
        plan.collect()?
    } else {
        e.project.clone()
    };
    let collect_ms = begin.elapsed().as_secs_f64() * 1000.;
    let begin = Instant::now();
    for _ in 0..1000 {
        std::hint::black_box(project.clone());
    }
    let clone_1000_ms = begin.elapsed().as_secs_f64() * 1000.;
    let begin = Instant::now();
    for _ in 0..100 {
        project.validate()?;
    }
    let validate_100_ms = begin.elapsed().as_secs_f64() * 1000.;
    let model_edit_undo_10_ms = if let Some(id) = project
        .elements
        .iter()
        .find(|v| {
            v.story == e.story
                && v.design_option == project.plan_options.active_design_option
                && matches!(
                    v.shape,
                    atelier_bim::model::Shape::Zone { .. }
                        | atelier_bim::model::Shape::ConceptMass { .. }
                )
        })
        .map(|v| v.id)
    {
        let mut probe = Editor::new(project.clone());
        probe.adopt_document_identity(e.project_identity().to_owned())?;
        let begin = Instant::now();
        for _ in 0..10 {
            probe.apply(atelier_bim::command::ModelCommand::MoveElements {
                ids: vec![id],
                offset: atelier_bim::model::Point::new(0.001, 0.),
            })?;
            probe.undo();
        }
        assert_eq!(probe.project, project);
        Some(begin.elapsed().as_secs_f64() * 1000.)
    } else {
        None
    };
    let saved = output.join("saved.openarchi.json");
    let begin = Instant::now();
    storage::save_document(&project, &saved, e.project_identity())?;
    let save_ms = begin.elapsed().as_secs_f64() * 1000.;
    let reopened = Editor::from_stored_document(&saved)?;
    assert_eq!(reopened.project.elements, e.project.elements);
    assert_eq!(std::fs::read(&input)?, before);
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "input":input,"output":saved,"input_sha256":atelier_bim::drawings::digest(&before),
            "project_id":e.project_identity(),"elements":e.project.elements.len(),
            "load_ms":load_ms,"clone_1000_ms":clone_1000_ms,"validate_100_ms":validate_100_ms,
            "save_ms":save_ms,"saved_bytes":std::fs::metadata(saved)?.len(),
            "scope":"CPU+filesystem current project load, clone, validate and native save including verified images; no GPU, AI, maximum-scale or cold-cache claim",
            "plan_prepare_ms":plan_prepare_ms,"collect_ms":collect_ms,"model_edit_undo_10_ms":model_edit_undo_10_ms,"saved_jobs":project.job_archive.records().len(),"model_elements_equal":true,"input_unchanged":true
        }))?
    );
    Ok(())
}
