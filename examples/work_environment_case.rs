//! Offline configuration roundtrip against an explicitly provided protected model copy.
//! No native UI/AI/geometry/analysis or portability claim; no private input dependency.
use atelier_bim::{
    editor::Editor,
    storage,
    workbench::{
        WorkMode,
        environment::{EnvironmentService, Profile},
    },
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
fn sha(path: &Path) -> Result<String, String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(fs::read(path).map_err(|e| e.to_string())?)
    ))
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        return Err("usage: work_environment_case INPUT_MODEL NEW_OUTPUT_DIRECTORY".into());
    }
    let input = Path::new(&args[0]);
    let output = Path::new(&args[1]);
    let input_sha = sha(input)?;
    let mut editor = Editor::from_stored_document(input)?;
    let id = editor
        .project
        .elements
        .iter()
        .find(|e| matches!(e.shape, atelier_bim::model::Shape::Zone { .. }))
        .map(|e| e.id)
        .ok_or("Case has no authored Zone")?;
    editor.set_selection(vec![id]);
    let before = editor.project.clone();
    let identity = editor.project_identity().to_string();
    let state = (
        editor.revision,
        editor.dirty(),
        editor.selection_ids(),
        editor.undo.len(),
        editor.redo.len(),
    );
    fs::create_dir(output).map_err(|e| e.to_string())?;
    let settings = output.join("work-environment.json");
    let mut service = EnvironmentService::open(&settings, WorkMode::Architecture)?;
    let mut profile = Profile::builtin(WorkMode::SiteConcept);
    profile.id = "user.project-spaces".into();
    profile.name = "项目空间工作台".into();
    profile.builtin_name = false;
    profile.commands = vec![
        "project.sources",
        "project.program",
        "tool.zone",
        "query.spaces",
        "view.plan",
        "view.model",
        "file.save",
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    // One low-noise real group in the exported personal mode; no model mutation.
    profile.workspace.group_with(
        atelier_bim::workbench::workspace::TOOLBOX,
        atelier_bim::workbench::workspace::NAVIGATOR,
    )?;
    let group = profile.workspace.groups[0].id.clone();
    profile
        .workspace
        .place(&group, atelier_bim::workbench::workspace::Placement::Left)?;
    profile.panels.navigator = true;
    let mut draft = service.configuration.clone();
    draft.put(profile.layer());
    draft.active = profile.id.clone();
    service.save(draft)?;
    let export = output.join("personal-mode.export.json");
    service.export(&export)?;
    let mut imported = EnvironmentService::open(
        &output.join("imported-environment.json"),
        WorkMode::Architecture,
    )?;
    imported.import(&export)?;
    let reopened = EnvironmentService::open(&settings, WorkMode::Architecture)?;
    if imported.configuration.resolve(&profile.id)?
        != reopened.configuration.resolve(&profile.id)?
    {
        return Err("Configuration import/reopen differs".into());
    }
    if editor.project != before
        || state
            != (
                editor.revision,
                editor.dirty(),
                editor.selection_ids(),
                editor.undo.len(),
                editor.redo.len(),
            )
    {
        return Err("Configuration modified model session".into());
    }
    let model = output.join("unchanged-case.openarchi.json");
    storage::save_document(&editor.project, &model, editor.project_identity())?;
    let independent = Editor::from_stored_document(&model)?;
    if independent.project != before || independent.project_identity() != identity {
        return Err("Independent saved model differs".into());
    }
    if sha(input)? != input_sha {
        return Err("Protected input changed".into());
    }
    let report = serde_json::json!({"entry":"offline EnvironmentService; GUI covered separately","input":input,"input_sha256":input_sha,"output":model,"output_sha256":sha(&model)?,"document_identity":identity,"elements":before.elements.len(),"zones":before.elements.iter().filter(|e|matches!(e.shape,atelier_bim::model::Shape::Zone{..})).count(),"model_changed":false,"independent_reopen_equal":true,"configuration":settings,"configuration_sha256":sha(&settings)?,"export":export,"export_sha256":sha(&export)?,"profile":profile.id,"analysis_created":false,"option_created":false,"linked_figure_created":false,"real_ai":"not_run","native_package":"not_run"});
    fs::write(
        output.join("readback.json"),
        serde_json::to_vec_pretty(&report).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}
