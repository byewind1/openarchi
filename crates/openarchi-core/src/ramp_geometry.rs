//! Shared finite straight-ramp body and display-line representation.
use crate::{
    derived_geometry::{self, GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Project, Shape},
    ramp::{self, RampGeometry, RampKind, RampSpec},
};
use glam::DVec3;

pub const RAMP_DERIVATION_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct RampSnapshot {
    parameters: RampSpec,
    pub base: f64,
    pub source: RampGeometry,
    pub bounds: [DVec3; 2],
    pub display_bounds: [DVec3; 2],
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub plan_area_m2: f64,
    pub material_volume_m3: f64,
    pub sampled_volume_m3: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClippedRamp {
    pub mesh: SurfaceMesh,
    pub normalization: crate::column_clip::ClipNormalization,
}

impl RampSnapshot {
    pub fn parameters(&self) -> &RampSpec {
        &self.parameters
    }
    /// Clip the closed ramp solid by a marquee prism and/or a Z range. Reuses
    /// the shared half-space solid clipper (concave marquees are partitioned
    /// into convex triangle regions) and never invents a second model.
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
    ) -> Result<ClippedRamp, String> {
        crate::geometry_validation::validate_clip_context(polygon, range)?;
        if polygon.is_some_and(|p| p.len() < 3 || p.iter().any(|p| !p.finite()))
            || range.is_some_and(|(a, b)| !a.is_finite() || !b.is_finite())
        {
            return Err("Invalid ramp clipping context".into());
        }
        let source = SurfaceMesh {
            triangles: self.source.triangles.clone(),
            edges: self.source.edges.clone(),
        };
        let mut planes = Vec::new();
        if let Some(ring) = polygon {
            let sign = crate::geometry::polygon_area(ring).signum();
            if sign == 0. {
                return Err("Ramp clipping polygon has zero area".into());
            }
            for i in 0..ring.len() {
                let a = ring[i];
                let b = ring[(i + 1) % ring.len()];
                let c = ring[(i + 2) % ring.len()];
                if ((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)) * sign < -1e-10 {
                    return Err("Concave Ramp marquee clipping is unsupported".into());
                }
                let normal = DVec3::new((b.y - a.y) * sign, -(b.x - a.x) * sign, 0.);
                planes.push(crate::cutaway::CuttingPlane::new(
                    i as u64 + 1,
                    normal.to_array(),
                    normal.dot(DVec3::new(a.x, a.y, 0.)),
                )?);
            }
        }
        if let Some((a, b)) = range {
            let (a, b) = (a.min(b), a.max(b));
            let id = planes.len() as u64 + 1;
            planes.push(crate::cutaway::CuttingPlane::new(id, [0., 0., -1.], -a)?);
            planes.push(crate::cutaway::CuttingPlane::new(id + 1, [0., 0., 1.], b)?);
        }
        let clipped = crate::cutaway_geometry::clip_mesh(&source, &planes, true)?;
        let mesh = clipped.surface_mesh();
        let normalization = crate::column_clip::ClipNormalization {
            algorithm_version: crate::column_clip::CLIP_ALGORITHM_VERSION,
            input_triangles: source.triangles.len(),
            output_triangles: mesh.triangles.len(),
            ..Default::default()
        };
        Ok(ClippedRamp {
            mesh,
            normalization,
        })
    }
}

pub fn snapshot(spec: &RampSpec, base: f64) -> Result<RampSnapshot, String> {
    let source = ramp::generate_source(spec, base).map_err(|message| message.to_owned())?;
    let metrics = derived_geometry::inspect_closed_surface(&source.triangles)?;
    let material_volume_m3 = spec.material_volume_m3();
    if !crate::precision::TolerancePolicy::default()
        .volume_m3
        .accepts(metrics.signed_volume_m3, material_volume_m3)
    {
        return Err("Ramp surface volume differs from parameter section".into());
    }
    let plan_triangles = if spec.kind == RampKind::Straight {
        let p = source.footprint;
        vec![[p[0], p[1], p[2]], [p[0], p[2], p[3]]]
    } else {
        crate::geometry::triangulate_polygon(&source.plan_outline)
    };
    Ok(RampSnapshot {
        parameters: spec.clone(),
        base,
        plan_paths: source.plan_paths.clone(),
        source,
        bounds: metrics.bounds,
        display_bounds: metrics.bounds,
        plan_triangles,
        plan_area_m2: spec.plan_area_m2(),
        material_volume_m3,
        sampled_volume_m3: metrics.signed_volume_m3,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedRamp {
    pub identity: GeometryIdentity,
    pub geometry: RampSnapshot,
}

impl DerivedRamp {
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
    ) -> Result<ClippedRamp, GeometryDiagnostic> {
        self.geometry.clipped(polygon, range).map_err(|m| {
            GeometryDiagnostic::error(self.identity.element_id, "RAMP_CLIP_FAILED", "clipping", m)
        })
    }
}

pub fn derive(project: &Project, element: &Element) -> Result<DerivedRamp, GeometryDiagnostic> {
    let fail = |message: String| {
        GeometryDiagnostic::error(element.id, "INVALID_RAMP_GEOMETRY", "body", message)
    };
    let Shape::Ramp { spec } = &element.shape else {
        return Err(fail("Element is not a ramp".into()));
    };
    let base = project
        .stories
        .iter()
        .find(|story| story.id == element.story)
        .ok_or_else(|| fail("Ramp story does not exist".into()))?
        .elevation;
    let geometry = snapshot(spec, base).map_err(fail)?;
    let identity = derived_geometry::identity(element.id, spec, base, RAMP_DERIVATION_VERSION)
        .map_err(fail)?;
    Ok(DerivedRamp { identity, geometry })
}
