//! Drawing-domain stacking edits use the same saved document and transaction as other drawing edits.
use super::DrawingDocument;
use crate::model::Project;

pub const DEFAULT_EXTERNAL_LEVEL: u8 = 10;
pub fn external_level(document: &DrawingDocument, id: u64) -> u8 {
    document
        .external_display_order
        .get(&id)
        .copied()
        .unwrap_or(DEFAULT_EXTERNAL_LEVEL)
}
pub fn reorder_external(
    project: &Project,
    id: u64,
    direction: i8,
) -> Result<DrawingDocument, String> {
    if !(-2..=2).contains(&direction) {
        return Err("Invalid edit parameters".into());
    }
    let document = &project.drawings;
    let cad = document.cad_underlays.iter().find(|u| u.id == id);
    let image = document
        .pages
        .iter()
        .find(|p| p.id == id && p.placement.is_some());
    if cad.is_none() && image.is_none() {
        return Err("Drawing placement no longer exists".into());
    }
    if cad.is_some_and(|u| u.locked) {
        return Err("CAD placement is locked".into());
    }
    let mut result = document.clone();
    if direction == 0 {
        result.external_display_order.remove(&id);
        return Ok(result);
    }
    let levels: Vec<_> = project
        .elements
        .iter()
        .flat_map(|e| {
            std::iter::once(crate::display_order::level(project, e)).chain(
                matches!(e.shape, crate::model::Shape::Zone { .. })
                    .then(|| crate::display_order::zone_label_level(project, e)),
            )
        })
        .chain(
            document
                .cad_underlays
                .iter()
                .filter(|u| u.id != id)
                .map(|u| external_level(document, u.id)),
        )
        .chain(
            document
                .pages
                .iter()
                .filter(|p| p.id != id && p.placement.is_some())
                .map(|p| external_level(document, p.id)),
        )
        .collect();
    let current = external_level(document, id);
    let level = match direction {
        1 => current.saturating_sub(1).max(1),
        -1 => (current + 1).min(14),
        2 => levels
            .iter()
            .min()
            .copied()
            .unwrap_or(current)
            .saturating_sub(1)
            .max(1),
        -2 => (levels.iter().max().copied().unwrap_or(current) + 1).min(14),
        _ => unreachable!(),
    };
    result.external_display_order.insert(id, level);
    if direction == 2 {
        result.cad_underlays.sort_by_key(|u| u.id == id);
        result.pages.sort_by_key(|p| p.id == id);
    } else if direction == -2 {
        result.cad_underlays.sort_by_key(|u| u.id != id);
        result.pages.sort_by_key(|p| p.id != id);
    }
    Ok(result)
}
