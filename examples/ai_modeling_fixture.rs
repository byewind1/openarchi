//! Offline standard-start fixture generation only. Never credited as AI modeling.
//! Production creation/validation/serialization are reused; no geometry is built here.
use atelier_bim::{automation_registry::NativeBatch, editor::Editor, model::Project};
use serde::Deserialize;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    elevations: Vec<f64>,
    batch: NativeBatch,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(args.next().ok_or("input fixture required")?);
    let output = PathBuf::from(args.next().ok_or("new output required")?);
    let fixture: Fixture = serde_json::from_slice(&std::fs::read(input)?)?;
    let mut project = Project::default();
    // This is explicit resource setup in an EMPTY synthetic fixture, never a
    // runtime edit or workaround for the missing story-elevation command.
    project.stories.truncate(fixture.elevations.len());
    if project.stories.len() != fixture.elevations.len() || project.stories.is_empty() {
        return Err("fixture requires one or two existing template storeys".into());
    }
    for (story, elevation) in project.stories.iter_mut().zip(fixture.elevations) {
        story.elevation = elevation;
    }
    project.validate()?;
    let mut editor = Editor::new(project);
    let request = fixture.batch.lower(&editor)?;
    let preview = editor
        .prepare_batch_change(0, &request)
        .map_err(|e| e.message)?;
    editor
        .commit_change("standard-fixture-only", &preview)
        .map_err(|e| e.message)?;
    editor.project.validate()?;
    let bytes = serde_json::to_vec_pretty(&editor.project)?;
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&output)?;
    use std::io::Write;
    file.write_all(&bytes)?;
    file.sync_all()?;
    let restored = atelier_bim::storage::load(&output)?;
    if restored != editor.project {
        return Err("fixture persistence roundtrip differs".into());
    }
    let mut rows = Vec::new();
    for element in &editor.project.elements {
        let source = editor.geometry_source(element.id).map_err(|d| d.message)?;
        let bounds = source
            .source
            .display_bounds()
            .map(|[lo, hi]| serde_json::json!({"min":lo.to_array(),"max":hi.to_array()}));
        rows.push(serde_json::json!({"id":element.id,"name":element.name,"bounds":bounds,
            "quantities":{"nominal":source.source.nominal_measure(),"material_volume_m3":source.source.material_volume_m3(),"void_volume_m3":source.source.void_volume_m3()}}));
    }
    let mut derived = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output.with_extension("derived.json"))?;
    derived.write_all(&serde_json::to_vec_pretty(
        &serde_json::json!({"elements":rows}),
    )?)?;
    derived.sync_all()?;
    Ok(())
}
