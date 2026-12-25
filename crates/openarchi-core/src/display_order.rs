//! Persistent two-dimensional stacking shared by editing, rendering and picking.
//! The project owns explicit levels; sorted references are disposable view data.
use crate::model::{Element, Project, Shape};

pub fn default_level(element: &Element) -> u8 {
    match &element.shape {
        Shape::Drafting { spec } => match spec.geometry {
            crate::drafting::DraftingGeometry::Text { .. }
            | crate::drafting::DraftingGeometry::Annotation { .. } => 5,
            crate::drafting::DraftingGeometry::Fill { .. } => 9,
            _ => 6,
        },
        Shape::Polyline { .. } => 6,
        Shape::Stair { .. } => 7,
        Shape::Zone { .. } => 9,
        Shape::Slab { .. } | Shape::Roof { .. } => 10,
        _ => 8,
    }
}
pub fn level(project: &Project, element: &Element) -> u8 {
    project
        .edit_state
        .display_order
        .get(&element.id)
        .copied()
        .unwrap_or_else(|| default_level(element))
        .clamp(1, 14)
}
/// Zone stamps are annotation components four levels ahead of the zone fill.
/// An explicit whole-zone adjustment shifts both, clamped at the display limits.
pub fn zone_label_level(project: &Project, element: &Element) -> u8 {
    (i16::from(level(project, element)) - 4).clamp(1, 14) as u8
}
/// Back to front; stable ties retain creation/explicit ordering.
pub fn elements(project: &Project) -> Vec<&Element> {
    let mut result: Vec<_> = project.elements.iter().collect();
    result.sort_by_key(|e| {
        (
            std::cmp::Reverse(level(project, e)),
            std::cmp::Reverse(default_level(e)),
        )
    });
    result
}
pub fn apply(project: &mut Project, ids: &[u64], order: i8) -> Result<(), String> {
    if !(-2..=2).contains(&order) {
        return Err("Invalid edit parameters".into());
    }
    if order == 0 {
        project
            .edit_state
            .display_order
            .retain(|id, _| !ids.contains(id));
        return Ok(());
    }
    let others: Vec<_> = project
        .elements
        .iter()
        .filter(|e| !ids.contains(&e.id))
        .flat_map(|e| {
            std::iter::once(level(project, e))
                .chain(matches!(e.shape, Shape::Zone { .. }).then(|| zone_label_level(project, e)))
        })
        .chain(
            project
                .drawings
                .cad_underlays
                .iter()
                .map(|u| crate::drawings::external_level(&project.drawings, u.id)),
        )
        .chain(
            project
                .drawings
                .pages
                .iter()
                .filter(|p| p.placement.is_some())
                .map(|p| crate::drawings::external_level(&project.drawings, p.id)),
        )
        .collect();
    let front = others
        .iter()
        .min()
        .copied()
        .unwrap_or(8)
        .saturating_sub(1)
        .max(1);
    let back = (others.iter().max().copied().unwrap_or(8) + 1).min(14);
    let changes: Vec<_> = project
        .elements
        .iter()
        .filter(|e| ids.contains(&e.id))
        .map(|e| {
            (
                e.id,
                match order {
                    2 => front,
                    -2 => back,
                    1 => level(project, e).saturating_sub(1).max(1),
                    -1 => (level(project, e) + 1).min(14),
                    _ => unreachable!(),
                },
            )
        })
        .collect();
    project.edit_state.display_order.extend(changes);
    Ok(())
}
