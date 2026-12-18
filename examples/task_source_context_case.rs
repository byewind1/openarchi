//! Explicit protected source-read fixture. Authored images/notes are test inputs, not AI design.
use atelier_bim::{
    command::ModelCommand, drawings, editor::Editor, project_repository::Repository, storage,
};
use serde_json::json;
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("INPUT_MODEL INPUT_REPOSITORY NEW_OUTPUT required".into());
    }
    let mut editor = Editor::from_stored_document(Path::new(&args[0]))?;
    let input = editor.project.clone();
    let input_sha = drawings::digest(&std::fs::read(&args[0])?);
    let source = Repository::open(Path::new(&args[1]))?;
    if source.manifest.document_id != editor.project_identity() {
        return Err("Repository document mismatch".into());
    }
    let root = Path::new(&args[2]);
    std::fs::create_dir(root)?;
    std::fs::write(
        root.join("operation-plan.json"),
        serde_json::to_vec_pretty(
            &json!({"input":args[0],"input_sha256":input_sha,"repository":args[1],"document_id":editor.project_identity(),"target":"new owned source-read fixture only","request":"read existing multiple images, repository originals, current model/task/choice; no reupload or reconstruction","authorship":"two original unscaled test diagrams and conflicting test notes authored by fixture code; not client/AI input or image modeling acceptance","recovery":"inspect this directory and its manifest; never replay unknown writes with another output"}),
        )?,
    )?;
    let mut repo = source.copy_to(&root.join("repository"))?;
    let originals = root.join("originals");
    std::fs::create_dir(&originals)?;
    let mut document = editor.project.drawings.clone();
    let mut next = document.pages.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    for (index, name) in ["无尺寸空间草图.png", "无尺寸外观意向.png"]
        .iter()
        .enumerate()
    {
        let mut image = image::RgbaImage::from_pixel(320, 240, image::Rgba([250, 249, 245, 255]));
        let mut rectangle = |x0: u32, y0: u32, x1: u32, y1: u32, color: [u8; 4]| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let border = x < x0 + 3 || x >= x1 - 3 || y < y0 + 3 || y >= y1 - 3;
                    image.put_pixel(
                        x,
                        y,
                        image::Rgba(if border { [35, 42, 49, 255] } else { color }),
                    );
                }
            }
        };
        if index == 0 {
            rectangle(30, 35, 170, 125, [225, 188, 139, 255]);
            rectangle(170, 35, 285, 125, [165, 196, 179, 255]);
            rectangle(30, 145, 170, 215, [160, 186, 210, 255]);
            rectangle(170, 125, 285, 215, [229, 220, 203, 255]);
        } else {
            rectangle(35, 100, 190, 205, [219, 211, 193, 255]);
            rectangle(145, 45, 275, 180, [188, 204, 210, 255]);
            rectangle(155, 65, 260, 85, [70, 92, 103, 255]);
            rectangle(50, 125, 175, 145, [70, 92, 103, 255]);
        }
        let path = originals.join(name);
        image.save(&path)?;
        repo.add_source(&path)?;
        document
            .pages
            .push(drawings::import(&path, &root.join("image-cache"), next)?);
        next += 1;
    }
    let note = originals.join("declared-concept-notes.md");
    for text in [
        "Version1 test declaration: preserve existing model; prefer a lower entrance volume. No dimensions or approvals supplied.",
        "Version2 conflicting test declaration: prefer a higher entrance volume. No approval/replacement of version1 declared.",
    ] {
        std::fs::write(&note, text)?;
        repo.add_source(&note)?;
    }
    editor.apply(ModelCommand::SetDrawings { document })?;
    assert_eq!(editor.project.elements, input.elements);
    assert_eq!(editor.project.design_process, input.design_process);
    let path = root.join("context.openarchi.json");
    storage::save_document(&editor.project, &path, editor.project_identity())?;
    let reopened = Editor::from_stored_document(&path)?;
    assert_eq!(reopened.project.elements, input.elements);
    assert_eq!(reopened.project.design_process, input.design_process);
    repo.checkpoint(&editor.project, editor.project_identity(), editor.revision)?;
    std::fs::write(
        root.join("fixture-result.json"),
        serde_json::to_vec_pretty(
            &json!({"input":args[0],"input_sha256":input_sha,"output":path,"output_sha256":drawings::digest(&std::fs::read(&path)?),"document_id":editor.project_identity(),"elements":editor.project.elements.len(),"geometry_and_choices_preserved":true,"repository_sources":repo.manifest.sources.len(),"added_unscaled_images":2,"added_conflicting_note_versions":2,"AI_interpretation":"not_run","image_modeling":"not_run","feedback":"not_run"}),
        )?,
    )?;
    println!("{}", root.join("fixture-result.json").display());
    Ok(())
}
