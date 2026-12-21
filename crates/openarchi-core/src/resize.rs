//! Plan-only typed adapters for the existing Resize reshape command.
//! Generic rotation/reflection restrictions remain in editing::transform.
use crate::{
    editing,
    model::{Point, Project, Shape},
};

pub(super) fn apply(
    project: &mut Project,
    affected: &[u64],
    selected: &[u64],
    origin: Point,
    scale: f64,
    thickness: bool,
    resize_text: bool,
) -> Result<(), String> {
    if !origin.finite() || !scale.is_finite() || scale <= 0. {
        return Err("Invalid edit parameters".into());
    }
    if project.elements.iter().any(|element| {
        affected.contains(&element.id)
            && matches!(element.shape, Shape::Opening { host_wall, .. } if !affected.contains(&host_wall))
    }) {
        return Err("Select the host wall with its openings".into());
    }
    if scale == 1. {
        return Ok(());
    }
    let f = |point: Point| {
        Point::new(
            origin.x + (point.x - origin.x) * scale,
            origin.y + (point.y - origin.y) * scale,
        )
    };
    for element in project
        .elements
        .iter_mut()
        .filter(|e| affected.contains(&e.id))
    {
        match &mut element.shape {
            Shape::Drafting { spec } if !resize_text => {
                if let crate::drafting::DraftingGeometry::Text { position, .. } = &mut spec.geometry
                {
                    *position = f(*position);
                } else {
                    spec.transform(origin, 0., scale, false, Point::default())?;
                }
            }
            Shape::Roof { spec } => {
                spec.pivot_start = f(spec.pivot_start);
                spec.pivot_end = f(spec.pivot_end);
                if let Some(contour) = &mut spec.contour {
                    for point in contour
                        .outer
                        .iter_mut()
                        .chain(contour.holes.iter_mut().flatten())
                    {
                        *point = f(*point);
                    }
                    (spec.min, spec.max) = contour.bounds().ok_or("Invalid roof contour bounds")?;
                } else {
                    spec.min = f(spec.min);
                    spec.max = f(spec.max);
                }
                // Pitch, pivot elevation and roof thickness retain their authored values.
            }
            Shape::Beam {
                start,
                end,
                width,
                height,
                arc,
                ..
            } => {
                *start = f(*start);
                *end = f(*end);
                if let Some(arc) = arc {
                    arc.radius *= scale;
                }
                if thickness {
                    *width *= scale;
                    *height *= scale;
                }
            }
            Shape::Column {
                center, section, ..
            } => {
                *center = f(*center);
                if thickness {
                    match section {
                        crate::column::ColumnSection::Rectangular { width, depth } => {
                            *width *= scale;
                            *depth *= scale;
                        }
                        crate::column::ColumnSection::Circular { diameter } => *diameter *= scale,
                    }
                }
            }
            _ => editing::transform(element, origin, 0., scale, false, Point::default())?,
        }
        if thickness
            && selected.contains(&element.id)
            && let Shape::Wall {
                thickness, height, ..
            } = &mut element.shape
        {
            // Keep this command's established wall-height option semantics.
            *thickness *= scale;
            *height *= scale;
        }
    }
    Ok(())
}
