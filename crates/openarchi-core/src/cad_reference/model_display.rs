//! Read-only CAD presentation shared by 3D rendering and framing. Floor-plan
//! Trace owns the selected reference; legacy documents retain explicit 3D flags.
use super::{Transform, Underlay};
use crate::{
    model::{Point, Project},
    trace::TraceSelection,
    trace_document::TraceView,
};
use serde::Serialize;

#[derive(Serialize)]
pub struct ModelReference<'a> {
    pub underlay: &'a Underlay,
    pub transform: Transform,
    pub color: [f32; 3],
}

pub fn references(project: &Project) -> Vec<ModelReference<'_>> {
    let settings = project.trace.settings(TraceView::FloorPlan);
    let trace = settings.map(|s| s.runtime());
    let worksheet = if let Some(trace) = &trace {
        if !trace.enabled || trace.reference_opacity == 0 || !trace.visibility.drawings {
            return vec![];
        }
        match trace.selection(
            project,
            project.trace.active_story.unwrap_or(0),
            project.trace.previous_story.unwrap_or(0),
        ) {
            Some(TraceSelection::Worksheet(id)) => Some(id),
            _ => return vec![],
        }
    } else {
        None
    };
    let pivot = settings
        .and_then(|s| s.pivot)
        .unwrap_or_else(|| worksheet.map_or(Point::default(), |id| worksheet_pivot(project, id)));
    project
        .drawings
        .cad_underlays
        .iter()
        .filter(|u| u.visible && worksheet.map_or(u.show_3d, |id| u.worksheet == id))
        .map(|u| {
            let base = trace
                .as_ref()
                .and_then(|t| t.reference_color)
                .map(|c| c.map(|v| f32::from(v) / 255.))
                .unwrap_or([f32::from(u.grey()) / 255.; 3]);
            let opacity = trace
                .as_ref()
                .map_or(1., |t| f32::from(t.reference_opacity) / 255.);
            // The existing RGB line pipeline fades ink toward its 3D background.
            // Depth testing remains controlled by the source's explicit X-ray flag.
            let background = [0.89, 0.90, 0.88];
            ModelReference {
                underlay: u,
                transform: trace.as_ref().map_or_else(
                    || u.transform.clone(),
                    |t| t.cad_transform(&u.transform, pivot),
                ),
                color: std::array::from_fn(|i| base[i] * opacity + background[i] * (1. - opacity)),
            }
        })
        .collect()
}

/// Fallback for older saved Trace records with no fixed pivot. Uses confirmed
/// source placements, never an in-progress UI drag or another project snapshot.
fn worksheet_pivot(project: &Project, id: u64) -> Point {
    let doc = &project.drawings;
    let pixel_scale = |id| {
        doc.regions
            .iter()
            .find(|r| r.page == id)
            .and_then(|r| r.calibration.as_ref())
            .and_then(|c| c.mm_per_pixel().ok())
            .map_or(0.01, |v| v / 1000.)
    };
    if let Some(page) = doc
        .pages
        .iter()
        .find(|p| p.id == id && p.placement.is_none())
    {
        let size = page.size_m(pixel_scale(id));
        return Point::new(size[0] / 2., -size[1] / 2.);
    }
    let mut points = vec![];
    for u in doc
        .cad_underlays
        .iter()
        .filter(|u| u.worksheet == id && u.visible)
    {
        if let Some(frame) = &u.frame {
            if let Ok(g) = frame.geometry() {
                points.extend(g.world_extrema(&u.transform));
            }
        } else if let Some(b) = doc
            .cad_sources
            .iter()
            .find(|s| s.id == u.source)
            .and_then(|s| s.report.bounds)
        {
            points.extend(
                [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
                    .map(|p| u.transform.world(p)),
            );
        }
    }
    for page in &doc.pages {
        if let Some(v) = &page.placement
            && v.worksheet == Some(id)
            && v.visible
        {
            let b = v
                .frame
                .unwrap_or([0., 0., page.pixels[0] as f64, page.pixels[1] as f64]);
            points.extend(
                [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
                    .map(|p| page.world(p, pixel_scale(page.id))),
            );
        }
    }
    for e in project.elements.iter().filter(|e| e.worksheet == Some(id)) {
        points.extend(crate::geometry::element_plan_outline(project, e));
    }
    let Some(first) = points.first().copied() else {
        return Point::default();
    };
    let (lo, hi) = points.iter().fold((first, first), |(lo, hi), p| {
        (
            Point::new(lo.x.min(p.x), lo.y.min(p.y)),
            Point::new(hi.x.max(p.x), hi.y.max(p.y)),
        )
    });
    Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.)
}
