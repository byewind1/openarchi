//! Explicit offline assembly of a portable controlled project using existing source/model APIs.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    drawings::{self, Calibration, DrawingPlacement, Worksheet},
    editor::Editor,
    program::{Mapping, ProgramEdit},
    project_repository::{
        LengthUnit, Repository,
        boundary::{BoundaryPlacement, BoundaryWidthPolicy},
        quality::Draft,
    },
    storage,
};
use serde::Deserialize;
use std::path::{Path, PathBuf};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgramInput {
    source_id: String,
    id: String,
    name: String,
    mapping: Mapping,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    source_repository: PathBuf,
    input_model: PathBuf,
    destination: PathBuf,
    output_model: PathBuf,
    sources: Vec<PathBuf>,
    reviews: Vec<Draft>,
    programs: Vec<ProgramInput>,
    pages: Vec<PathBuf>,
    boundary_source: Option<String>,
    boundary_handle: Option<String>,
    boundary_assumption_name: Option<String>,
}
fn apply(host: &mut ApplicationHost, command: ModelCommand) -> Result<(), String> {
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: storage::new_document_identity(),
            commands: vec![command],
        },
    )?;
    Ok(())
}
fn same_model_with_portable_pages(
    a: &atelier_bim::model::Project,
    b: &atelier_bim::model::Project,
) -> Result<bool, String> {
    if a.drawings.pages.len() != b.drawings.pages.len() {
        return Ok(false);
    }
    let mut normalized = b.clone();
    for (page, other) in a.drawings.pages.iter().zip(&mut normalized.drawings.pages) {
        if drawings::verified_bytes(page)? != drawings::verified_bytes(other)? {
            return Ok(false);
        }
        other.path = page.path.clone();
    }
    Ok(a == &normalized)
}
fn main() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() == 2 && args[0] == "--open" {
        let repo = Repository::open(Path::new(&args[1]))?;
        let editor = repo.load_model()?;
        println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":editor.project_identity(),"manifest":repo.manifest,"reviews":repo.source_reviews(None)?,"project":editor.project,"terrain_quality":atelier_bim::site::terrain::summary(&editor.project.site),"mode":"read_only_reopen"})).map_err(|e|e.to_string())?);
        return Ok(());
    }
    if args.len() != 1 {
        return Err(
            "Usage: combined_project_repository <config.json> OR --open <repository>".into(),
        );
    }
    let bytes = std::fs::read(&args[0]).map_err(|e| e.to_string())?;
    if bytes.len() > 1024 * 1024 {
        return Err("Configuration exceeds1 MiB".into());
    }
    let config: Config = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if config.output_model.exists() {
        return Err("Output model already exists".into());
    }
    let baseline = storage::FileVersion::read(&config.output_model)?;
    let source = Repository::open(&config.source_repository)?;
    let source_model = source.load_model()?;
    let editor = Editor::from_stored_document(&config.input_model)?;
    if editor.project_identity() != source.manifest.document_id {
        return Err("Input model and repository have different project identities".into());
    }
    let original = editor.project.clone();
    let mut host = ApplicationHost::new(original.clone());
    host.document.editor = editor;
    let mut repo = source.copy_to(&config.destination)?;
    let mut admitted = vec![];
    for path in &config.sources {
        admitted.push(repo.add_source(path)?);
    }
    for draft in config.reviews {
        repo.record_source_review(&storage::new_document_identity(), draft)?;
    }
    for p in config.programs {
        let proposal = repo.preview_program(&p.source_id, p.id, p.name, p.mapping, None)?;
        let guard = repo.guard_program_commit(&proposal)?;
        apply(
            &mut host,
            ModelCommand::Program {
                edit: ProgramEdit::Import { proposal },
            },
        )?;
        drop(guard);
    }
    if !config.pages.is_empty() {
        let mut document = host.document.editor.project.drawings.clone();
        let cache = config.destination.join("paper-cache");
        for (index, path) in config.pages.iter().enumerate() {
            let worksheet = document.next_id()?;
            document.worksheets.push(Worksheet {
                id: worksheet,
                name: format!("Taskbook V1 paper {} — not site survey", index + 1),
            });
            let mut page = drawings::import(path, &cache, document.next_id()?)?;
            let id = page.id;
            let width = page.pixels[0];
            let height = page.pixels[1];
            page.placement = Some(DrawingPlacement {
                worksheet: Some(worksheet),
                story: host.document.editor.story,
                origin: Default::default(),
                angle: 0.,
                visible: true,
                opacity: 255,
                frame: None,
            });
            document.pages.push(page);
            let region = document.add_region(
                id,
                host.document.editor.story,
                [0., 0., width as f64, height as f64],
            )?;
            // Explicit physical paper scale from the independently rendered110dpi raster; never a site/model survey scale.
            document
                .regions
                .iter_mut()
                .find(|r| r.id == region)
                .ok_or("Missing paper region")?
                .calibrate(Calibration {
                    points: [[0., 0.], [width as f64, 0.]],
                    distance_mm: width as f64 * 25.4 / 110.,
                })?;
        }
        apply(&mut host, ModelCommand::SetDrawings { document })?;
    }
    if let Some(source_id) = config.boundary_source {
        repo.confirm_unit(&source_id, Some(LengthUnit::Metre))?; // Config chooses this labeled controlled assumption, not source approval.
        let layer = host
            .document
            .editor
            .project
            .layers
            .layers
            .iter()
            .find(|l| !host.document.editor.project.layers.is_locked(l.id))
            .ok_or("No unlocked layer")?
            .id;
        let proposal = repo.preview_boundary_with_width(
            &host.document.editor.project,
            &source_id,
            config
                .boundary_handle
                .as_deref()
                .ok_or("Missing boundary handle")?,
            BoundaryPlacement::ModelAxes,
            config
                .boundary_assumption_name
                .ok_or("Boundary assumption must be named explicitly")?,
            host.document.editor.story,
            layer,
            BoundaryWidthPolicy::ConstantWidthCenterline,
        )?;
        let guard = repo.guard_boundary_commit(&proposal)?;
        apply(&mut host, ModelCommand::ApplySiteBoundary { proposal })?;
        drop(guard);
    }
    let after = host.document.editor.project.clone();
    let steps = host.document.editor.undo.len();
    for _ in 0..steps {
        host.dispatch(host.context(), HostCommand::Undo)?;
    }
    if host.document.editor.project != original {
        return Err("Combined undo mismatch".into());
    }
    for _ in 0..steps {
        host.dispatch(host.context(), HostCommand::Redo)?;
    }
    if host.document.editor.project != after {
        return Err("Combined redo mismatch".into());
    }
    repo.checkpoint(
        &after,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    storage::save_document_if_unchanged(
        &after,
        &config.output_model,
        &baseline,
        host.document.editor.project_identity(),
    )?;
    let reopened = Repository::open(repo.root())?.load_model()?;
    let direct = Editor::from_stored_document(&config.output_model)?;
    if !same_model_with_portable_pages(&after, &reopened.project)?
        || !same_model_with_portable_pages(&after, &direct.project)?
    {
        return Err("Combined reopen mismatch".into());
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"document_id":reopened.project_identity(),"source_snapshot_elements":source_model.project.elements.len(),"input_elements":original.elements.len(),"output_elements":after.elements.len(),"admitted_source_ids":admitted,"manifest":repo.manifest,"project":after,"reviews":repo.source_reviews(None)?,"undo_redo_steps":steps,"undo_redo_reopen":"pass","site_truth":"unit/boundary are explicit controlled assumptions; true north/datum/terrain/neighbor survey remain unknown; no approval","paper_scale":"110dpi physical paper only; not architectural site scale"})).map_err(|e|e.to_string())?);
    Ok(())
}
