//! Original single-segment railing parameters and derived component surfaces.
//! Components are not project elements. Overlapping rails/posts are not a
//! boolean union, so this module deliberately reports no net material volume.
use crate::{
    beam::BeamGeometry,
    beam_geometry::BeamSnapshot,
    column::{ColumnSection, ColumnSolid},
    column_geometry::{ColumnSnapshot, ColumnSource},
    derived_geometry::SurfaceMesh,
    model::Point,
};
use glam::DVec3;
use serde::{Deserialize, Serialize};

pub const RAILING_DERIVATION_VERSION: u32 = 1;
pub const MAX_COMPONENTS: usize = 1024;
pub const MAX_INTERMEDIATE_RAILS: usize = 32;
const WORLD_LIMIT: f64 = 100_000.;

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedRailing {
    pub identity: crate::derived_geometry::GeometryIdentity,
    pub geometry: RailingSnapshot,
}
pub fn derive(
    project: &crate::model::Project,
    element: &crate::model::Element,
) -> Result<DerivedRailing, crate::derived_geometry::GeometryDiagnostic> {
    use crate::derived_geometry::{self, GeometryDiagnostic};
    let crate::model::Shape::Railing { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_RAILING",
            "element",
            "Element is not a railing",
        ));
    };
    let elevation = project.elevation(element.story);
    let geometry = snapshot(spec, elevation).map_err(|message| {
        GeometryDiagnostic::error(element.id, "INVALID_RAILING", "parameters", message)
    })?;
    let identity = derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        RAILING_DERIVATION_VERSION,
    )
    .map_err(|message| {
        GeometryDiagnostic::error(element.id, "RAILING_INPUT_IDENTITY", "parameters", message)
    })?;
    Ok(DerivedRailing { identity, geometry })
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct RailingPoint {
    x: f64,
    y: f64,
}
fn point<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Point, D::Error> {
    let p = RailingPoint::deserialize(d)?;
    Ok(Point::new(p.x, p.y))
}

/// All lengths are metres. Heights are relative to the baseline bottom;
/// bottom_offset is relative to the owning story elevation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RailingSpec {
    #[serde(deserialize_with = "point")]
    #[schemars(with = "RailingPoint")]
    pub start: Point,
    #[serde(deserialize_with = "point")]
    #[schemars(with = "RailingPoint")]
    pub end: Point,
    pub bottom_offset: f64,
    /// Upper face of the automatic top rail.
    pub height: f64,
    /// Maximum centre spacing; equal intervals include both endpoint posts.
    pub post_spacing: f64,
    /// Across the baseline.
    pub post_width: f64,
    /// Along the baseline.
    pub post_depth: f64,
    /// Across the baseline.
    pub rail_width: f64,
    /// Vertical section height, also used for the automatic top rail.
    pub rail_height: f64,
    /// Upper faces of optional intermediate rails, excluding the top rail.
    #[serde(default)]
    pub rail_top_heights: Vec<f64>,
}
impl Default for RailingSpec {
    fn default() -> Self {
        Self {
            start: Point::new(0., 0.),
            end: Point::new(3., 0.),
            bottom_offset: 0.,
            height: 1.1,
            post_spacing: 1.,
            post_width: 0.06,
            post_depth: 0.06,
            rail_width: 0.06,
            rail_height: 0.05,
            rail_top_heights: vec![],
        }
    }
}
impl RailingSpec {
    pub fn length_m(&self) -> f64 {
        self.start.distance(self.end)
    }

    /// Validate before any allocation or float-to-integer count conversion.
    pub fn validate(&self) -> Result<(), String> {
        if !self.start.finite()
            || !self.end.finite()
            || !self.bottom_offset.is_finite()
            || self.bottom_offset.abs() >= WORLD_LIMIT
        {
            return Err(
                "Railing positions must be finite and inside the model coordinate range".into(),
            );
        }
        let dimensions = [
            self.height,
            self.post_spacing,
            self.post_width,
            self.post_depth,
            self.rail_width,
            self.rail_height,
        ];
        if dimensions
            .iter()
            .any(|v| !v.is_finite() || !(0.01..=100.).contains(v))
        {
            return Err("Railing dimensions must be between 0.01 and 100 metres".into());
        }
        if self.height - self.rail_height < 0.01 {
            return Err("Railing posts must extend at least 0.01 metres below the top rail".into());
        }
        let margin = self.post_width.hypot(self.post_depth).max(self.rail_width) * 0.5;
        if [self.start, self.end]
            .iter()
            .any(|p| p.x.abs() + margin >= WORLD_LIMIT || p.y.abs() + margin >= WORLD_LIMIT)
        {
            return Err("Railing component footprint exceeds the model coordinate range".into());
        }
        let length = self.length_m();
        if !length.is_finite() || length < 0.01 {
            return Err("Railing baseline must be at least 0.01 metres long".into());
        }
        if self.rail_top_heights.len() > MAX_INTERMEDIATE_RAILS {
            return Err("Railing exceeds 32 intermediate rails".into());
        }
        for (index, &top) in self.rail_top_heights.iter().enumerate() {
            if !top.is_finite()
                || top < self.rail_height
                || top >= self.height
                || self.rail_top_heights[..index]
                    .iter()
                    .any(|v| (v - top).abs() < 1e-9)
            {
                return Err("Intermediate rail upper heights must be distinct, above their section height and below the top rail".into());
            }
        }
        let intervals = (length / self.post_spacing).ceil();
        if intervals + 2. + self.rail_top_heights.len() as f64 > MAX_COMPONENTS as f64 {
            return Err("Railing exceeds 1024 derived components; increase post spacing".into());
        }
        Ok(())
    }

    /// Validate world placement without deriving or allocating component meshes.
    pub fn validate_at_elevation(&self, story_elevation: f64) -> Result<(), String> {
        self.validate()?;
        let bottom = story_elevation + self.bottom_offset;
        let top = bottom + self.height;
        if !story_elevation.is_finite()
            || !bottom.is_finite()
            || !top.is_finite()
            || bottom.abs() >= WORLD_LIMIT
            || top.abs() >= WORLD_LIMIT
        {
            return Err("Railing world heights exceed the finite model coordinate range".into());
        }
        Ok(())
    }

    /// Transaction-friendly translation: invalid output leaves the source intact.
    pub fn translated(&self, offset: Point) -> Result<Self, String> {
        if !offset.finite() {
            return Err("Railing translation must be finite".into());
        }
        let mut result = self.clone();
        result.start = Point::new(self.start.x + offset.x, self.start.y + offset.y);
        result.end = Point::new(self.end.x + offset.x, self.end.y + offset.y);
        result.validate()?;
        Ok(result)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailingComponentKind {
    Post { index: usize },
    TopRail,
    Rail { index: usize },
}
#[derive(Clone, Debug, PartialEq)]
pub enum RailingComponentGeometry {
    Post(ColumnSnapshot),
    Rail(BeamSnapshot),
}
#[derive(Clone, Debug, PartialEq)]
pub struct RailingComponent {
    pub kind: RailingComponentKind,
    pub geometry: RailingComponentGeometry,
}
impl RailingComponent {
    pub fn mesh(&self) -> &SurfaceMesh {
        match &self.geometry {
            RailingComponentGeometry::Post(g) => &g.mesh,
            RailingComponentGeometry::Rail(g) => &g.mesh,
        }
    }
    pub fn bounds(&self) -> [DVec3; 2] {
        match &self.geometry {
            RailingComponentGeometry::Post(g) => g.bounds,
            RailingComponentGeometry::Rail(g) => g.bounds,
        }
    }
    pub fn plan_path(&self) -> Result<Vec<Point>, String> {
        match &self.geometry {
            RailingComponentGeometry::Post(g) => g.source().column().outline(),
            RailingComponentGeometry::Rail(g) => Ok(g.plan_path.clone()),
        }
    }
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        match &self.geometry {
            RailingComponentGeometry::Post(g) => g.clipped(polygon, z_range),
            RailingComponentGeometry::Rail(g) => g.clipped(polygon, z_range),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailingSnapshot {
    pub components: Vec<RailingComponent>,
    /// Concatenated component surfaces; not a watertight boolean union.
    pub mesh: SurfaceMesh,
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub bounds: [DVec3; 2],
    pub length_m: f64,
    /// No overlap subtraction is implemented. Never present a component sum as net volume.
    pub material_volume_m3: Option<f64>,
}
impl RailingSnapshot {
    pub fn post_count(&self) -> usize {
        self.components
            .iter()
            .filter(|c| matches!(c.kind, RailingComponentKind::Post { .. }))
            .count()
    }
    /// Includes the automatic top rail.
    pub fn rail_count(&self) -> usize {
        self.components.len() - self.post_count()
    }

    /// Uses actual rectangular surfaces, never the whole railing bounding box.
    pub fn ray_hit(&self, origin: DVec3, direction: DVec3) -> Option<f64> {
        if !origin.is_finite() || !direction.is_finite() || direction.length_squared() == 0. {
            return None;
        }
        self.mesh
            .triangles
            .iter()
            .filter_map(|t| crate::geometry::ray_triangle(origin, direction, t[0], t[1], t[2]))
            .min_by(f64::total_cmp)
    }

    /// Each solid is clipped separately, preserving genuine openings and caps.
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        crate::geometry_validation::validate_clip_context(polygon, z_range)?;
        let mut mesh = SurfaceMesh::default();
        for component in &self.components {
            append_mesh(&mut mesh, component.clipped(polygon, z_range)?);
        }
        Ok(mesh)
    }
}
fn append_mesh(result: &mut SurfaceMesh, mesh: SurfaceMesh) {
    result.triangles.extend(mesh.triangles);
    result.edges.extend(mesh.edges);
}

pub fn snapshot(spec: &RailingSpec, story_elevation: f64) -> Result<RailingSnapshot, String> {
    spec.validate_at_elevation(story_elevation)?;
    let bottom = story_elevation + spec.bottom_offset;
    let length_m = spec.length_m();
    let intervals = (length_m / spec.post_spacing).ceil() as usize;
    let angle = (spec.end.y - spec.start.y)
        .atan2(spec.end.x - spec.start.x)
        .to_degrees();
    let mut components = Vec::with_capacity(intervals + 2 + spec.rail_top_heights.len());
    for index in 0..=intervals {
        let t = index as f64 / intervals as f64;
        let center = Point::new(
            spec.start.x + (spec.end.x - spec.start.x) * t,
            spec.start.y + (spec.end.y - spec.start.y) * t,
        );
        let geometry = crate::column_geometry::snapshot(ColumnSource::Vertical(ColumnSolid {
            // Column local width lies along its X axis. The railing's depth is
            // along the baseline; its width is across it, so swap these names.
            section: ColumnSection::Rectangular {
                width: spec.post_depth,
                depth: spec.post_width,
            },
            center,
            bottom,
            height: spec.height - spec.rail_height,
            angle_degrees: angle,
        }))?;
        components.push(RailingComponent {
            kind: RailingComponentKind::Post { index },
            geometry: RailingComponentGeometry::Post(geometry),
        });
    }
    for (kind, relative_top) in std::iter::once((RailingComponentKind::TopRail, spec.height)).chain(
        spec.rail_top_heights
            .iter()
            .enumerate()
            .map(|(index, &height)| (RailingComponentKind::Rail { index }, height)),
    ) {
        let geometry = crate::beam_geometry::snapshot(BeamGeometry {
            start: spec.start,
            end: spec.end,
            start_top: bottom + relative_top,
            width: spec.rail_width,
            height: spec.rail_height,
            slant_angle: 0.,
            arc: None,
        })?;
        components.push(RailingComponent {
            kind,
            geometry: RailingComponentGeometry::Rail(geometry),
        });
    }
    let mut mesh = SurfaceMesh::default();
    let mut bounds = [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)];
    let mut plan_paths = Vec::with_capacity(components.len());
    let mut plan_triangles = Vec::with_capacity(components.len() * 2);
    for component in &components {
        let b = component.bounds();
        bounds[0] = bounds[0].min(b[0]);
        bounds[1] = bounds[1].max(b[1]);
        let path = component.plan_path()?;
        // Every v1 component has a genuine rectangular, four-corner footprint.
        if path.len() != 4 {
            return Err("Unexpected railing component footprint".into());
        }
        plan_triangles.push([path[0], path[1], path[2]]);
        plan_triangles.push([path[0], path[2], path[3]]);
        plan_paths.push(path);
        append_mesh(&mut mesh, component.mesh().clone());
    }
    Ok(RailingSnapshot {
        components,
        mesh,
        plan_paths,
        plan_triangles,
        bounds,
        length_m,
        material_volume_m3: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }

    #[test]
    fn railing_uses_equal_intervals_endpoint_posts_and_explicit_top_faces() {
        let spec = RailingSpec {
            end: Point::new(2.5, 0.),
            bottom_offset: 0.2,
            rail_top_heights: vec![0.5, 0.8],
            ..Default::default()
        };
        let g = snapshot(&spec, 3.).unwrap();
        assert_eq!(g.post_count(), 4);
        assert_eq!(g.rail_count(), 3);
        assert_eq!(g.plan_paths.len(), 7);
        assert_eq!(g.plan_triangles.len(), 14);
        assert_eq!(g.material_volume_m3, None);
        near(g.length_m, 2.5);
        near(g.bounds[0].z, 3.2);
        near(g.bounds[1].z, 4.3);
        for (index, component) in g.components[..4].iter().enumerate() {
            let RailingComponentGeometry::Post(post) = &component.geometry else {
                panic!()
            };
            near(post.source().column().center.x, index as f64 * 2.5 / 3.);
            near(post.bounds[1].z, 4.25);
        }
        for (component, relative_top) in g.components[4..].iter().zip([1.1, 0.5, 0.8]) {
            near(component.bounds()[1].z, 3.2 + relative_top);
        }
    }

    #[test]
    fn railing_rotation_and_translation_keep_depth_along_the_baseline() {
        let spec = RailingSpec {
            start: Point::new(4., 5.),
            end: Point::new(4., 8.),
            post_width: 0.08,
            post_depth: 0.2,
            ..Default::default()
        };
        let g = snapshot(&spec, 0.).unwrap();
        let first = g.components[0].bounds();
        near(first[0].x, 3.96);
        near(first[1].x, 4.04);
        near(first[0].y, 4.9);
        near(first[1].y, 5.1);
        let moved = snapshot(&spec.translated(Point::new(-7., 2.)).unwrap(), 0.).unwrap();
        near(moved.bounds[0].x, g.bounds[0].x - 7.);
        near(moved.bounds[1].y, g.bounds[1].y + 2.);
        assert_eq!(moved.post_count(), g.post_count());
    }

    #[test]
    fn railing_ray_does_not_fill_openings_and_clipping_keeps_separate_solids() {
        let spec = RailingSpec::default();
        let g = snapshot(&spec, 0.).unwrap();
        assert!(g.ray_hit(DVec3::new(0.5, -1., 0.5), DVec3::Y).is_none());
        assert!(g.ray_hit(DVec3::new(0., -1., 0.5), DVec3::Y).is_some());
        assert!(g.ray_hit(DVec3::new(0.5, -1., 1.08), DVec3::Y).is_some());
        assert!(g.ray_hit(DVec3::new(0.5, 0.2, 4.), -DVec3::Z).is_none());
        let clipped = g.clipped(None, Some((0.2, 0.8))).unwrap();
        assert!(!clipped.triangles.is_empty());
        assert!(
            clipped
                .triangles
                .iter()
                .flatten()
                .all(|v| v.z >= 0.2 - 1e-9 && v.z <= 0.8 + 1e-9)
        );
        assert!(clipped.triangles.iter().all(|t| {
            crate::geometry::ray_triangle(DVec3::new(0.5, -1., 0.5), DVec3::Y, t[0], t[1], t[2])
                .is_none()
        }));
        assert!(
            g.clipped(None, Some((2., 3.)))
                .unwrap()
                .triangles
                .is_empty()
        );
    }

    #[test]
    fn railing_rejects_invalid_geometry_before_component_allocation() {
        let valid = RailingSpec::default();
        for invalid in [
            RailingSpec {
                height: f64::NAN,
                ..valid.clone()
            },
            RailingSpec {
                end: valid.start,
                ..valid.clone()
            },
            RailingSpec {
                post_spacing: 0.,
                ..valid.clone()
            },
            RailingSpec {
                height: 0.04,
                ..valid.clone()
            },
            RailingSpec {
                rail_top_heights: vec![0.5, 0.5],
                ..valid.clone()
            },
            RailingSpec {
                rail_top_heights: vec![1.1],
                ..valid.clone()
            },
            RailingSpec {
                rail_top_heights: vec![0.001],
                ..valid.clone()
            },
            RailingSpec {
                end: Point::new(1000., 0.),
                post_spacing: 0.01,
                ..valid.clone()
            },
            RailingSpec {
                rail_top_heights: vec![0.5; MAX_INTERMEDIATE_RAILS + 1],
                ..valid.clone()
            },
        ] {
            assert!(invalid.validate().is_err());
        }
        assert!(snapshot(&valid, f64::INFINITY).is_err());
        assert!(valid.translated(Point::new(f64::NAN, 0.)).is_err());
        let at_limit = RailingSpec {
            end: Point::new(1022., 0.),
            ..valid
        };
        assert!(at_limit.validate().is_ok());
        let over = RailingSpec {
            end: Point::new(1023., 0.),
            ..at_limit
        };
        assert!(over.validate().is_err());
    }
}
