//! Independent native-file validation for the isolated M1 demo baseline.
use atelier_bim::{model::Project, storage};
fn main() -> Result<(), String> {
    let path = std::env::args().nth(1).ok_or("project path required")?;
    let project = storage::load(std::path::Path::new(&path))?;
    project.validate()?;
    let baseline = Project::demo();
    for original in &baseline.elements {
        if project.elements.iter().find(|e| e.id == original.id) != Some(original) {
            return Err(format!("original element {} changed", original.id));
        }
    }
    if project.elements.len() != baseline.elements.len() + 6 {
        return Err("expected exactly six additional elements".into());
    }
    if project.stories != baseline.stories || project.layers != baseline.layers {
        return Err("baseline stories/layers changed".into());
    }
    println!(
        "native file valid; {} original elements exact, six additional elements, stories/layers preserved",
        baseline.elements.len()
    );
    Ok(())
}
