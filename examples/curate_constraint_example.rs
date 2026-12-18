//! Explicit offline regeneration from an already reviewed public seed.
//! No private model path, provenance or source asset is a build dependency.
use atelier_bim::{
    command::ModelCommand,
    constraints::Basis,
    diagrams::{Definition, Domain, Edit, Presentation},
    editor::Editor,
    model::ModelAdapter,
    storage::{JsonAdapter, MAX_PROJECT_BYTES},
};
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    path::Path,
};
fn run(input: &Path, output: &Path) -> Result<(), String> {
    let mut bytes = vec![];
    std::fs::File::open(input)
        .map_err(|e| e.to_string())?
        .take(MAX_PROJECT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let raw: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    for key in [
        "_openarchi_document_id",
        "_openarchi_save_id",
        "design_process",
        "job_archive",
    ] {
        if raw.get(key).is_some() {
            return Err("Use the reviewed source-free public seed".into());
        }
    }
    let p = JsonAdapter.import(&bytes)?;
    if !p.design_process.is_empty()
        || !p.job_archive.is_empty()
        || !p.drawings.pages.is_empty()
        || !p.drawings.diagrams.is_empty()
        || !p.drawings.reports.is_empty()
        || !p.site.is_unknown()
        || !p.program.is_empty()
        || !p.evidence.is_empty()
        || !p.rules.sources.is_empty()
        || !p.rules.requirements.is_empty()
        || p.rules.checks.is_empty()
        || p.rules.checks.iter().any(|c| {
            !matches!(c.definition.basis, Basis::DesignAssumption { .. })
                || c.report.as_ref().is_some_and(|r| {
                    !matches!(r.input_definition.basis, Basis::DesignAssumption { .. })
                })
        })
    {
        return Err(
            "Seed contains unreviewed sources/history or lacks explicit assumptions".into(),
        );
    }
    let option = p.plan_options.active_design_option;
    let mut editor = Editor::new(p);
    let prepared = editor
        .prepare_change(
            0,
            vec![ModelCommand::Diagram {
                edit: Edit::Create {
                    name: "南庭之家 · 概念条件检查（设计假设）".into(),
                    definition: Definition {
                        story: 0,
                        option,
                        domain: Domain::Site,
                        presentation: Presentation::ConstraintOverlay,
                    },
                },
            }],
        )
        .map_err(|e| e.message)?;
    editor
        .commit_change("public-example-constraint-figure", &prepared)
        .map_err(|e| e.message)?;
    let bytes = JsonAdapter.export(&editor.project)?;
    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    for marker in [
        concat!("/Us", "ers/"),
        concat!("/ho", "me/"),
        "file://",
        "Bearer ",
        "OPENAI_API_KEY",
        "ANTHROPIC_API_KEY",
    ] {
        if text.contains(marker) {
            return Err("Possible private path or credential requires review".into());
        }
    }
    // This is a curation output, never a save over a user's current project.
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(output)
        .and_then(|mut f| f.write_all(&bytes))
        .map_err(|e| e.to_string())?;
    Ok(())
}
fn main() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.len() != 2 {
        eprintln!("usage: curate_constraint_example REVIEWED_PUBLIC_INPUT NEW_OUTPUT");
        std::process::exit(2);
    }
    if let Err(e) = run(Path::new(&args[0]), Path::new(&args[1])) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
