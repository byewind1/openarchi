//! Read-only native document inspection; no operation is replayed or project saved.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("native project path required")?;
    let editor = atelier_bim::editor::Editor::from_stored_document(std::path::Path::new(&path))?;
    for source in &editor.project.drawings.pages {
        atelier_bim::drawings::verified_bytes(source)?;
    }
    // Optional QA export writes new vector artifacts, never the input project.
    // An existing directory is a recovery checkpoint, not permission to replay.
    let mut svg_exports = Vec::new();
    if let Some(directory) = std::env::args().nth(2) {
        use std::io::Write;
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir(&directory)?;
        for figure in &editor.project.drawings.diagrams {
            let svg = figure.svg(&editor.project)?;
            let path = directory.join(format!("figure-{}-v{}.svg", figure.id, figure.generation));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)?;
            file.write_all(svg.as_bytes())?;
            file.sync_all()?;
            svg_exports.push(serde_json::json!({"id":figure.id,"path":path,"sha256":atelier_bim::drawings::digest(svg.as_bytes())}));
        }
    }
    let mut pages = Vec::new();
    let mut offset = 0;
    loop {
        let page = atelier_bim::diagrams::query(&editor.project, offset, 4)?;
        let next = page["next_offset"].as_u64();
        pages.push(page);
        match next {
            Some(n) => offset = n as usize,
            None => break,
        }
    }
    let start = std::time::Instant::now();
    for _ in 0..100 {
        for figure in &editor.project.drawings.diagrams {
            std::hint::black_box(figure.status(&editor.project));
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"project_id":editor.project_identity(),"elements":editor.project.elements.len(),"original_images":"verified bytes","figures":pages,"warm_status_100_iterations_ms":start.elapsed().as_secs_f64()*1000.,"measurement":"CPU source capture/validation/fingerprint; excludes cold file loading, GPU and AI","svg_exports":svg_exports,"write":if svg_exports.is_empty(){"none"}else{"new SVG artifacts only; project read-only"}})
        )?
    );
    Ok(())
}
