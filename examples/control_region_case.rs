//! Explicit, source-guarded import into a protected copy. No converter/provider or live GUI.
//! Args: repository model-file source-id entity-handle NEW-output-directory.
use atelier_bim::{
    application_host::{ApplicationHost, HostCommand},
    command::ModelCommand,
    diagrams,
    editor::Editor,
    model::Project,
    project_repository::{
        Repository,
        boundary::{BoundaryPlacement, BoundaryWidthPolicy},
    },
    site::boundary::Role,
    storage,
};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::PathBuf};
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn assert_portable_equal(
    expected: &Project,
    actual: &Project,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut normalized = actual.clone();
    for page in &mut normalized.drawings.pages {
        let old = expected
            .drawings
            .pages
            .iter()
            .find(|p| p.id == page.id)
            .ok_or("Unexpected image page")?;
        assert_eq!(page.sha256, old.sha256);
        // Save-as must bind to the new sidecar, while preserving actual bytes.
        assert_eq!(
            atelier_bim::drawings::verified_bytes(page)?,
            atelier_bim::drawings::verified_bytes(old)?
        );
        page.path = old.path.clone();
    }
    assert_eq!(&normalized, expected);
    Ok(())
}
fn inspect_existing(output: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    // Recovery reads the original saved outcome; it never imports or dispatches again.
    let intent: serde_json::Value =
        serde_json::from_slice(&fs::read(output.with_extension("intent.json"))?)?;
    let input = PathBuf::from(intent["input"].as_str().ok_or("Missing original input")?);
    let root = PathBuf::from(
        intent["repository"]
            .as_str()
            .ok_or("Missing original repository")?,
    );
    assert_eq!(hash(&fs::read(&input)?), intent["input_sha256"]);
    assert_eq!(
        hash(&fs::read(root.join("project.json"))?),
        intent["manifest_sha256"]
    );
    let before = Editor::from_stored_document(&input)?;
    let path = output.join("control-reference.internal.json");
    let actual = Editor::from_stored_document(&path)?;
    assert_eq!(before.project_identity(), actual.project_identity());
    let prepared: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("prepared-import.json"))?)?;
    assert_eq!(prepared["request_id"], intent["request_id"]);
    let proposal: atelier_bim::site::boundary::BoundaryProposal =
        serde_json::from_value(prepared["command"]["proposal"].clone())?;
    let reference = actual
        .project
        .site
        .control_region
        .as_ref()
        .ok_or("Missing saved control")?;
    assert_eq!(reference.origin, proposal.origin);
    assert_eq!(
        atelier_bim::site::boundary::outline_for(&actual.project, Role::ControlRegion)?
            .ok_or("Missing outline")?,
        proposal.outline_m
    );
    let figure = actual
        .project
        .drawings
        .diagrams
        .last()
        .ok_or("Missing saved figure")?;
    assert_eq!(figure.status(&actual.project), diagrams::Status::Current);
    let mut old_fields = actual.project.clone();
    old_fields.site.control_region = before.project.site.control_region.clone();
    let removed = old_fields.elements.pop().ok_or("Missing new Polyline")?;
    assert_eq!(removed.id, reference.element_id);
    old_fields.drawings.diagrams.pop();
    old_fields.next_id = before.project.next_id;
    assert_portable_equal(&before.project, &old_fields)?;
    let svg = figure.svg(&actual.project)?;
    let svg_path = output.join("control-reference.svg");
    if svg_path.exists() {
        assert_eq!(fs::read(&svg_path)?, svg.as_bytes());
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&svg_path)?
            .write_all(svg.as_bytes())?;
    }
    let result = serde_json::json!({"request_id":intent["request_id"],"figure_request_id":intent["figure_request_id"],"recovery":"read original saved outcome, no model operation replay","entry":"backend stored-document reader, not GUI/real AI","path":path,"sha256":hash(&fs::read(&path)?),"native_format":24,"control_vertices":proposal.outline_m.len(),"elements":actual.project.elements.len(),"old_model_and_asset_bytes_preserved":true,"native_file_reopen":"pass","figure":"current, both declared source outlines","repository_checkpoint":"not_run after first inspection failed on expected save-as sidecar path rebinding","approval_and_current_project_applicability":"unknown","candidate_generation":"not_run"});
    let receipt = output.join("recovered-result.json");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(receipt)?
        .write_all(&serde_json::to_vec_pretty(&result)?)?;
    println!("inspected original saved result without replay");
    Ok(())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "--inspect-existing" {
        return inspect_existing(PathBuf::from(&args[1]));
    }
    if args.len() != 5 {
        return Err("repository model source-id handle NEW-output-directory required".into());
    }
    let root = PathBuf::from(&args[0]);
    let input = PathBuf::from(&args[1]);
    let output = PathBuf::from(&args[4]);
    if !output.is_absolute() || output.exists() {
        return Err(
            "Choose an absolute new output directory; never overwrite/replay an existing operation"
                .into(),
        );
    }
    let input_bytes = fs::read(&input)?;
    let manifest_bytes = fs::read(root.join("project.json"))?;
    let request = storage::new_document_identity();
    let figure_request = storage::new_document_identity();
    let intent = output.with_extension("intent.json");
    let mut intent_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&intent)?;
    serde_json::to_writer_pretty(
        &mut intent_file,
        &serde_json::json!({"request_id":request,"figure_request_id":figure_request,"input":input,"input_sha256":hash(&input_bytes),"repository":root,"manifest_sha256":hash(&manifest_bytes),"source":args[2],"entity":args[3],"output":output,"scope":"protected source/control-reference software inspection, not design approval","on_unknown":"inspect this intent and original outputs; never repeat with another identity"}),
    )?;
    intent_file.flush()?;
    intent_file.sync_all()?;
    fs::create_dir(&output)?;
    let original = Repository::open(&root)?;
    let mut repository = original.copy_to(&output.join("repository"))?;
    let mut host = ApplicationHost::new(Default::default());
    host.document.editor = Editor::from_stored_document(&input)?;
    if host.document.editor.project_identity() != repository.manifest.document_id {
        return Err("Model/repository document identity mismatch".into());
    }
    let before = host.document.editor.project.clone();
    let proposal = repository.preview_reference_region(
        &before,
        &args[2],
        &args[3],
        BoundaryPlacement::ModelAxes,
        "候选控制范围：图注关联为推断，适用与核准未知".into(),
        0,
        1,
        BoundaryWidthPolicy::RejectNonzero,
        Role::ControlRegion,
    )?;
    let command = ModelCommand::ApplySiteControlRegion {
        proposal: proposal.clone(),
    };
    fs::write(
        output.join("prepared-import.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"request_id":request,"document_id":host.document.editor.project_identity(),"revision":host.document.editor.revision,"before_project_sha256":hash(&serde_json::to_vec(&before)?),"command":{"type":"ApplySiteControlRegion","proposal":proposal}}),
        )?,
    )?;
    {
        let _guard = atelier_bim::project_repository::conditions::guard_conditions(
            Some(&repository),
            host.document.editor.project_identity(),
            &before,
            &[command.clone()],
        )?;
        host.dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: request.clone(),
                commands: vec![command],
            },
        )?;
    }
    let after = host.document.editor.project.clone();
    assert_eq!(after.site.boundary, before.site.boundary);
    assert_eq!(&after.elements[..before.elements.len()], &before.elements);
    host.dispatch(host.context(), HostCommand::Undo)?;
    assert_eq!(host.document.editor.project, before);
    host.dispatch(host.context(), HostCommand::Redo)?;
    assert_eq!(host.document.editor.project, after);
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: figure_request,
            commands: vec![ModelCommand::Diagram {
                edit: diagrams::Edit::Create {
                    name: "用地与候选控制范围：适用及核准未知".into(),
                    definition: diagrams::Definition {
                        story: 0,
                        option: None,
                        domain: diagrams::Domain::Site,
                        presentation: diagrams::Presentation::SiteLocation,
                    },
                },
            }],
        },
    )?;
    let p = &host.document.editor.project;
    let path = output.join("control-reference.internal.json");
    storage::save_document(p, &path, host.document.editor.project_identity())?;
    let reopened = Editor::from_stored_document(&path)?;
    assert_portable_equal(p, &reopened.project)?;
    let figure = p
        .drawings
        .diagrams
        .last()
        .ok_or("Missing source-linked plan")?;
    let svg = figure.svg(p)?;
    fs::write(output.join("control-reference.svg"), &svg)?;
    repository.checkpoint(
        p,
        host.document.editor.project_identity(),
        host.document.editor.revision,
    )?;
    assert_portable_equal(p, &repository.load_model()?.project)?;
    assert_eq!(fs::read(&input)?, input_bytes);
    assert_eq!(fs::read(root.join("project.json"))?, manifest_bytes);
    let bytes = fs::read(&path)?;
    let result = serde_json::json!({"request_id":request,"entry":"shared source repository validator and ApplicationHost::dispatch; backend inspection, not default GUI/real AI acceptance","path":path,"sha256":hash(&bytes),"native_format":serde_json::from_slice::<serde_json::Value>(&bytes)?["schema_version"],"source_sha256":proposal.origin.source_sha256,"entity_handle":proposal.origin.entity_handle,"record_sha256":proposal.origin.record_sha256,"units":"existing explicit metre declaration; not measured-unit certification","control_vertices":proposal.outline_m.len(),"elements":p.elements.len(),"old_elements_and_site_reference_exact":true,"old_figures_preserved":p.drawings.diagrams[..before.drawings.diagrams.len()]==before.drawings.diagrams,"new_figure_id":figure.id,"new_figure_source":figure.source_sha256,"new_figure_generation":figure.generation,"svg_sha256":hash(svg.as_bytes()),"undo_redo":"pass","independent_document_and_repository_reopen":"pass","original_input_and_repository_manifest_unchanged":true,"approval_and_current_project_applicability":"unknown","candidate_generation":"not_run"});
    fs::write(
        output.join("result.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    println!(
        "source control reference imported into protected copy: {}",
        path.display()
    );
    Ok(())
}
