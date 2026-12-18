//! Headless reproducible call boundary; this does not claim a connected MCP client.
use atelier_bim::{
    editor::Editor,
    model::{OpeningKind, Point, Project, SlabContour},
    model_service::{BatchChange, ElementReference, ElementTemplate, NamedElement},
};
fn main() -> Result<(), String> {
    let mut editor = Editor::new(Project::default());
    let p = Point::new;
    let mut batch = editor.wall_creation_candidates(vec![
        (p(0., 0.), p(8., 0.)),
        (p(8., 0.), p(8., 6.)),
        (p(8., 6.), p(0., 6.)),
        (p(0., 6.), p(0., 0.)),
    ])?;
    let door = editor.opening_in_batch_candidate(
        &batch,
        OpeningKind::Door,
        batch[0].id,
        2.,
        OpeningKind::Door.defaults(),
    )?;
    batch.push(door);
    let mut slab = editor.slab_creation_candidate(SlabContour {
        points: vec![p(0., 0.), p(8., 0.), p(8., 6.), p(0., 6.)],
        ..Default::default()
    })?;
    slab.id = batch.iter().map(|e| e.id).max().unwrap() + 1;
    batch.push(slab);
    let names = [
        "south-wall",
        "east-wall",
        "north-wall",
        "west-wall",
        "door",
        "floor",
    ];
    let mut creates: Vec<_> = batch
        .into_iter()
        .zip(names)
        .map(|(mut element, name)| {
            element.id = 0;
            let host =
                if let atelier_bim::model::Shape::Opening { host_wall, .. } = &mut element.shape {
                    *host_wall = 0;
                    Some(ElementReference::Temporary("south-wall".into()))
                } else {
                    None
                };
            NamedElement {
                name: name.into(),
                template: ElementTemplate { element, host },
            }
        })
        .collect();
    // The door deliberately precedes its new host; no live IDs are reserved.
    let door = creates.remove(4);
    creates.insert(0, door);
    let request = BatchChange {
        creates,
        ..Default::default()
    };
    let prepared = editor
        .prepare_batch_change(editor.revision, &request)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    let receipt = editor
        .commit_change("example-house-1", &prepared)
        .map_err(|e| format!("{}: {}", e.code, e.message))?;
    assert_eq!(editor.project.elements.len(), 6);
    editor.project.validate()?;
    assert_eq!(editor.change_receipt("example-house-1"), Some(&receipt));
    assert_eq!(receipt.resolved_references.len(), 6);
    assert_eq!(
        editor.commit_change("example-house-1", &prepared).unwrap(),
        receipt
    );
    editor.undo();
    assert!(editor.project.elements.is_empty());
    editor.redo();
    assert_eq!(editor.project.elements.len(), 6);
    println!(
        "{receipt:?}; named four walls, slab, forward-referenced hosted door; retry/Undo/Redo passed"
    );
    Ok(())
}
