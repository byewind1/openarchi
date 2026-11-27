//! Derived manipulation rectangles. Their size never limits the clipping halfspace.
use crate::{cutaway::CuttingPlane, derivation_cache::GeometryRead};
use geo::MinimumRotatedRect;
use glam::{DVec2, DVec3};
use std::cell::RefCell;

pub const FRAME_MARGIN_RATIO: f64 = 0.03;
const MIN_MARGIN_M: f64 = 0.05;

#[derive(Default)]
pub struct CutawayDisplayGeometry {
    points: Vec<DVec3>,
    bounds: Option<[DVec3; 2]>,
    pub skipped_element_ids: Vec<u64>,
    // Bounded directional supports; offsets and camera movements reuse these.
    frames: RefCell<Vec<([f64; 3], [DVec3; 4])>>,
}

impl CutawayDisplayGeometry {
    pub fn from_points(points: impl IntoIterator<Item = DVec3>) -> Self {
        let mut points: Vec<_> = points.into_iter().filter(|p| p.is_finite()).collect();
        points.sort_unstable_by(|a, b| {
            a.x.total_cmp(&b.x)
                .then(a.y.total_cmp(&b.y))
                .then(a.z.total_cmp(&b.z))
        });
        points.dedup();
        let bounds = (!points.is_empty()).then(|| {
            points.iter().fold(
                [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)],
                |[lo, hi], p| [lo.min(*p), hi.max(*p)],
            )
        });
        Self {
            points,
            bounds,
            ..Default::default()
        }
    }

    pub fn has_geometry(&self) -> bool {
        !self.points.is_empty()
    }

    pub fn bounds(&self) -> [DVec3; 2] {
        self.bounds.unwrap_or([DVec3::ZERO, DVec3::splat(10.)])
    }

    /// Project the complete source silhouette, not its world-axis bounding box
    /// or already-cut remnants. Work relative to its center for survey coordinates.
    pub fn rectangle(&self, plane: &CuttingPlane) -> [DVec3; 4] {
        let n = DVec3::from_array(plane.normal);
        let helper = if n.z.abs() > 0.9 { DVec3::X } else { DVec3::Z };
        let u = n.cross(helper).normalize();
        let v = n.cross(u).normalize();
        let [lo, hi] = self.bounds();
        let origin = (lo + hi) * 0.5;
        let existing = self
            .frames
            .borrow()
            .iter()
            .find(|(key, _)| *key == plane.normal)
            .map(|(_, frame)| *frame);
        let frame = existing.unwrap_or_else(|| {
            let mut projected = Vec::with_capacity(self.points.len().max(8));
            let mut limits = [
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
            ];
            let mut include = |p: DVec3| {
                let p = p - origin;
                let x = u.dot(p);
                let y = v.dot(p);
                projected.push(geo::Point::new(x, y));
                limits[0] = limits[0].min(x);
                limits[1] = limits[1].max(x);
                limits[2] = limits[2].min(y);
                limits[3] = limits[3].max(y);
            };
            if self.points.is_empty() {
                for i in 0..8 {
                    include(DVec3::new(
                        if i & 1 == 0 { lo.x } else { hi.x },
                        if i & 2 == 0 { lo.y } else { hi.y },
                        if i & 4 == 0 { lo.z } else { hi.z },
                    ));
                }
            } else {
                for p in &self.points {
                    include(*p);
                }
            }
            let mx = ((limits[1] - limits[0]) * FRAME_MARGIN_RATIO).max(MIN_MARGIN_M);
            let my = ((limits[3] - limits[2]) * FRAME_MARGIN_RATIO).max(MIN_MARGIN_M);
            limits[0] -= mx;
            limits[1] += mx;
            limits[2] -= my;
            limits[3] += my;
            let [a, b, c, d] = limits;
            let fallback = [u * a + v * c, u * b + v * c, u * b + v * d, u * a + v * d];
            let frame = geo::MultiPoint(projected)
                .minimum_rotated_rect()
                .and_then(|polygon| {
                    let p = &polygon.exterior().0;
                    if p.len() < 4 {
                        return None;
                    }
                    let p0 = DVec2::new(p[0].x, p[0].y);
                    let p1 = DVec2::new(p[1].x, p[1].y);
                    let p3 = DVec2::new(p[3].x, p[3].y);
                    let w = p0.distance(p1);
                    let h = p0.distance(p3);
                    if w < 1e-10 || h < 1e-10 {
                        return None;
                    }
                    let center = (p1 + p3) * 0.5;
                    let x = (p1 - p0) / w * (w * 0.5 + (w * FRAME_MARGIN_RATIO).max(MIN_MARGIN_M));
                    let y = (p3 - p0) / h * (h * 0.5 + (h * FRAME_MARGIN_RATIO).max(MIN_MARGIN_M));
                    Some(
                        [
                            center - x - y,
                            center + x - y,
                            center + x + y,
                            center - x + y,
                        ]
                        .map(|p| u * p.x + v * p.y),
                    )
                })
                .unwrap_or(fallback);
            let mut frames = self.frames.borrow_mut();
            if frames.len() == 16 {
                frames.remove(0);
            }
            frames.push((plane.normal, frame));
            frame
        });
        let anchor = origin + n * (plane.offset_m - n.dot(origin));
        frame.map(|p| anchor + p)
    }
}

/// Use existing derived 3D meshes once per document revision. Annotations and
/// 2D drawing sources have no surface mesh and cannot inflate the plane frame.
pub fn collect_geometry(read: &mut GeometryRead<'_>) -> CutawayDisplayGeometry {
    let ids: Vec<_> = read
        .project()
        .elements
        .iter()
        .filter(|e| {
            !matches!(
                e.shape,
                crate::model::Shape::Drafting { .. } | crate::model::Shape::Polyline { .. }
            )
        })
        .map(|e| e.id)
        .collect();
    let mut points = Vec::new();
    let mut skipped = Vec::new();
    for id in ids {
        match read
            .source(id)
            .and_then(|h| h.source.view_surface_mesh(None, None))
        {
            Ok(mesh) => {
                for t in mesh.triangles {
                    points.extend(t);
                }
            }
            Err(_) => skipped.push(id),
        }
    }
    if let Some(terrain) = &read.project().site.terrain {
        match terrain.geometry.mesh(None, None) {
            Ok(mesh) => {
                for triangle in mesh.triangles {
                    points.extend(triangle);
                }
            }
            Err(_) => skipped.push(0), // Same reserved terrain identity as the renderer.
        }
    }
    let mut result = CutawayDisplayGeometry::from_points(points);
    result.skipped_element_ids = skipped;
    result
}

/// Shared readback for CLI context. This is derived data, never project state.
pub fn readback(editor: &crate::editor::Editor) -> serde_json::Value {
    if editor.project.plan_options.cutaway.planes.is_empty() {
        return serde_json::json!({"mode":"model_projection","scope":"all_model_geometry","fit":"minimum_area_rectangle","coordinate_space":"project","length_unit":"m","margin_ratio":FRAME_MARGIN_RATIO,"geometry_status":"not_needed","rectangles":[]});
    }
    editor.with_geometry_read(|read| {
        let geometry=collect_geometry(read);
        let rectangles: Vec<_>=editor.project.plan_options.cutaway.planes.iter().map(|plane| {
            serde_json::json!({"plane_id":plane.id,"corners_m":geometry.rectangle(plane).map(|p|p.to_array())})
        }).collect();
        serde_json::json!({"mode":"model_projection","scope":"all_model_geometry","fit":"minimum_area_rectangle","coordinate_space":"project","length_unit":"m","margin_ratio":FRAME_MARGIN_RATIO,"has_source_geometry":geometry.has_geometry(),"skipped_element_ids":geometry.skipped_element_ids,"rectangles":rectangles})
    }).unwrap_or_else(|e|serde_json::json!({"status":"unavailable","reason":e.message}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_and_offset_reuse_bounded_direction_supports() {
        let g = CutawayDisplayGeometry::from_points([DVec3::ZERO, DVec3::new(100., 4., 2.)]);
        for offset in 0..1000 {
            g.rectangle(&CuttingPlane::new(1, [0., 0., 1.], offset as f64).unwrap());
        }
        assert_eq!(g.frames.borrow().len(), 1);
        for i in 0..100 {
            let a = i as f64 * 0.02;
            g.rectangle(&CuttingPlane::new(1, [a.cos(), a.sin(), 0.], 0.).unwrap());
        }
        assert_eq!(g.frames.borrow().len(), 16);
    }
}
