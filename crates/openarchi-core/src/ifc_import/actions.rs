//! Reversible desktop actions over imported mesh proxies: align to anchor,
//! convert a proxy/Space reference to a Zone, and lock imported skeletons.

use crate::cad_reference::Transform;
use crate::model::{Element, Point, Project, Shape};
use crate::zones::ZoneSpec;

/// Apply an anchor+scale+angle+elevation transform to imported Morph proxies
/// and Zones. Every changed element remains undoable through the shared
/// atomic project commit used by the desktop.
pub fn apply_transform_to_elements(
    project: &mut Project,
    ids: &[u64],
    transform: &Transform,
) -> Result<usize, String> {
    transform.validate()?;
    let mut changed = 0usize;
    for id in ids {
        let Some(element) = project.elements.iter_mut().find(|e| e.id == *id) else {
            continue;
        };
        match &mut element.shape {
            Shape::Morph { spec } => {
                for vertex in &mut spec.vertices {
                    let world = transform.world([vertex[0], vertex[1]]);
                    vertex[0] = world.x;
                    vertex[1] = world.y;
                    vertex[2] += transform.elevation;
                }
                spec.validate()?;
                changed += 1;
            }
            Shape::Zone { spec } => {
                spec.transform(|p| transform.world([p.x, p.y]));
                spec.bottom_offset += transform.elevation;
                spec.validate()?;
                changed += 1;
            }
            Shape::ConceptMass { spec } => {
                spec.transform(|p| transform.world([p.x, p.y]));
                spec.bottom_offset += transform.elevation;
                spec.validate()?;
                changed += 1;
            }
            _ => {
                return Err(format!(
                    "Element {id} is not an imported mesh proxy or Zone and cannot be aligned as one"
                ));
            }
        }
    }
    Ok(changed)
}

fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut unique: Vec<Point> = Vec::new();
    for point in points {
        if point.finite() && !unique.iter().any(|p| p.distance(*point) < 1e-9) {
            unique.push(*point);
        }
    }
    unique.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    if unique.len() <= 2 {
        return unique;
    }
    let cross =
        |o: Point, a: Point, b: Point| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut lower: Vec<Point> = Vec::new();
    for point in &unique {
        while lower.len() >= 2
            && cross(lower[lower.len() - 2], lower[lower.len() - 1], *point) <= 1e-9
        {
            lower.pop();
        }
        lower.push(*point);
    }
    let mut upper: Vec<Point> = Vec::new();
    for point in unique.iter().rev() {
        while upper.len() >= 2
            && cross(upper[upper.len() - 2], upper[upper.len() - 1], *point) <= 1e-9
        {
            upper.pop();
        }
        upper.push(*point);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// Convert one imported mesh proxy (including a read-only Space reference) to
/// an editable Zone using its projected convex-hull footprint. The element id
/// stays stable so selection and undo keep working.
pub fn convert_proxy_to_zone(project: &mut Project, id: u64) -> Result<u64, String> {
    let story_elevation = project.elevation(
        project
            .elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.story)
            .unwrap_or(0),
    );
    let Some(element) = project.elements.iter_mut().find(|e| e.id == id) else {
        return Err(format!("Element {id} no longer exists"));
    };
    let Shape::Morph { spec } = &element.shape else {
        return Err("Select an imported mesh proxy or Space reference first".into());
    };
    let footprint = convex_hull(
        &spec
            .vertices
            .iter()
            .map(|v| Point::new(v[0], v[1]))
            .collect::<Vec<_>>(),
    );
    if footprint.len() < 3 {
        return Err("Imported mesh proxy footprint is degenerate".into());
    }
    let z_min = spec
        .vertices
        .iter()
        .map(|v| v[2])
        .fold(f64::INFINITY, f64::min);
    let z_max = spec
        .vertices
        .iter()
        .map(|v| v[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let height = (z_max - z_min).clamp(0.01, 100.0);
    let bottom_offset = (z_min - story_elevation).clamp(-100.0, 100.0);
    let purpose = if element.name.trim().is_empty() {
        "Imported IFC space".to_owned()
    } else {
        element.name.chars().take(256).collect()
    };
    let zone = ZoneSpec {
        surface: Default::default(),
        purpose,
        outline: footprint,
        holes: Vec::new(),
        height,
        bottom_offset,
        label_position: None,
    };
    zone.validate()?;
    element.shape = Shape::Zone { spec: zone };
    element.scope = Some("ifc_import:zone".into());
    Ok(id)
}

/// Lock selected imported proxies as a skeleton (manual_lock); undoable through
/// the surrounding atomic project transaction.
pub fn lock_imported_skeleton(project: &mut Project, ids: &[u64]) -> Result<usize, String> {
    let mut changed = 0usize;
    for id in ids {
        if let Some(element) = project.elements.iter_mut().find(|e| e.id == *id)
            && element
                .scope
                .as_deref()
                .is_some_and(|scope| scope.starts_with("ifc_"))
        {
            element.manual_lock = true;
            changed += 1;
        }
    }
    if changed == 0 {
        return Err("Select at least one imported proxy or Space reference first".into());
    }
    Ok(changed)
}

pub fn is_imported_proxy(element: &Element) -> bool {
    element.scope.as_deref().is_some_and(|scope| {
        scope.starts_with("ifc_import:")
            || scope == "ifc_space_reference"
            || scope.starts_with("ifc_mesh_proxy:")
    }) && matches!(element.shape, Shape::Morph { .. })
}

pub fn imported_proxy_bounds(project: &Project, ids: &[u64]) -> Option<[[f64; 2]; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut found = false;
    for element in project.elements.iter().filter(|e| ids.contains(&e.id)) {
        if let Shape::Morph { spec } = &element.shape {
            for vertex in &spec.vertices {
                lo[0] = lo[0].min(vertex[0]);
                lo[1] = lo[1].min(vertex[1]);
                hi[0] = hi[0].max(vertex[0]);
                hi[1] = hi[1].max(vertex[1]);
                found = true;
            }
        }
    }
    found.then_some([lo, hi])
}
