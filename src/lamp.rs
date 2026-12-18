//! Original pendant fixtures. One authoritative LampSpec generates a bounded
//! assembly, never GSM/library objects or several independently editable columns.
//! Light settings are stored intent only: this module performs no lighting solve.
use crate::{
    column::{ColumnSection, ColumnSolid},
    column_geometry::{ColumnSnapshot, ColumnSource},
    derived_geometry::SurfaceMesh,
    model::Point,
};
use glam::DVec3;
use serde::{Deserialize, Serialize};

pub const LAMP_DERIVATION_VERSION: u32 = 1;
pub const MAX_COMPONENTS: usize = 5;
pub const MAX_DERIVED_TRIANGLES: usize = 8192;
pub const MAX_LUMINOUS_FLUX_LM: f64 = 10_000_000.;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Debug, PartialEq)]
pub struct DerivedLamp {
    pub identity: crate::derived_geometry::GeometryIdentity,
    pub geometry: LampSnapshot,
}
pub fn derive(
    project: &crate::model::Project,
    element: &crate::model::Element,
) -> Result<DerivedLamp, crate::derived_geometry::GeometryDiagnostic> {
    use crate::derived_geometry::{self, GeometryDiagnostic};
    let crate::model::Shape::Lamp { spec } = &element.shape else {
        return Err(GeometryDiagnostic::error(
            element.id,
            "NOT_LAMP",
            "element",
            "Element is not a lamp",
        ));
    };
    let elevation = project.elevation(element.story);
    let geometry = snapshot(spec, elevation).map_err(|message| {
        GeometryDiagnostic::error(element.id, "INVALID_LAMP", "parameters", message)
    })?;
    let identity = derived_geometry::identity(
        element.id,
        &element.shape,
        elevation,
        LAMP_DERIVATION_VERSION,
    )
    .map_err(|message| {
        GeometryDiagnostic::error(element.id, "LAMP_INPUT_IDENTITY", "parameters", message)
    })?;
    Ok(DerivedLamp { identity, geometry })
}

/// Fixture body bottom-centre. Z is relative to its owning story elevation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LampPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Dimensions describe the modeled outer solids, not a recovered proprietary
/// library part or a material shell thickness. All dimensions are metres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LampFixture {
    RoundPendant {
        diameter_m: f64,
        body_height_m: f64,
        suspension_m: f64,
        stem_diameter_m: f64,
        canopy_diameter_m: f64,
        canopy_height_m: f64,
    },
    LinearPendant {
        length_m: f64,
        width_m: f64,
        body_height_m: f64,
        suspension_m: f64,
        stem_diameter_m: f64,
        canopy_diameter_m: f64,
        canopy_height_m: f64,
    },
}
impl Default for LampFixture {
    fn default() -> Self {
        Self::RoundPendant {
            diameter_m: 0.4,
            body_height_m: 0.2,
            suspension_m: 0.6,
            stem_diameter_m: 0.02,
            canopy_diameter_m: 0.12,
            canopy_height_m: 0.03,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LampSpec {
    pub position: LampPosition,
    /// Degrees about the vertical axis. Circular fixtures remain axisymmetric.
    pub rotation_degrees: f64,
    pub fixture: LampFixture,
    /// Authored light colour in sRGB, one unsigned 8-bit value per RGB channel.
    pub light_rgb: [u8; 3],
    /// Authored luminous flux in lumens; not illuminance or calculated output.
    pub luminous_flux_lm: f64,
    pub is_on: bool,
}
impl Default for LampSpec {
    fn default() -> Self {
        Self {
            position: LampPosition {
                x: 0.,
                y: 0.,
                z: 2.2,
            },
            rotation_degrees: 0.,
            fixture: LampFixture::default(),
            light_rgb: [255, 244, 229],
            luminous_flux_lm: 800.,
            is_on: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LampComponentKind {
    Body,
    Suspension { index: usize },
    Canopy { index: usize },
}
#[derive(Clone, Debug, PartialEq)]
pub struct LampComponent {
    pub kind: LampComponentKind,
    pub geometry: ColumnSnapshot,
}
impl LampComponent {
    pub fn mesh(&self) -> &SurfaceMesh {
        &self.geometry.mesh
    }
    pub fn bounds(&self) -> [DVec3; 2] {
        self.geometry.bounds
    }
    pub fn plan_path(&self) -> Result<Vec<Point>, String> {
        self.geometry.source().column().outline()
    }
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        self.geometry.clipped(polygon, z_range)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LampSnapshot {
    pub components: Vec<LampComponent>,
    /// Component surfaces, not a boolean-unioned watertight whole assembly.
    pub mesh: SurfaceMesh,
    /// Separate closed component footprints, never one invented overall hull.
    pub plan_paths: Vec<Vec<Point>>,
    pub plan_triangles: Vec<[Point; 3]>,
    pub bounds: [DVec3; 2],
    /// Outer fixture solids do not determine actual material wall thickness.
    pub material_volume_m3: Option<f64>,
    /// Explicitly false even when is_on=true and a nonzero flux is authored.
    pub lighting_calculated: bool,
}
impl LampSnapshot {
    pub fn ray_hit(&self, origin: DVec3, direction: DVec3) -> Option<f64> {
        let length = direction.length_squared();
        if !origin.is_finite() || !direction.is_finite() || !length.is_finite() || length <= 0. {
            return None;
        }
        self.mesh
            .triangles
            .iter()
            .filter_map(|t| crate::geometry::ray_triangle(origin, direction, t[0], t[1], t[2]))
            .min_by(f64::total_cmp)
    }
    /// Preserve the real void between the body and ceiling. Clipping a single
    /// combined assembly as one convex/boolean solid would invent material.
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        z_range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, String> {
        crate::geometry_validation::validate_clip_context(polygon, z_range)?;
        let mut mesh = SurfaceMesh::default();
        for component in &self.components {
            append(&mut mesh, component.clipped(polygon, z_range)?);
        }
        Ok(mesh)
    }
}

fn dimension(value: f64) -> bool {
    value.is_finite() && (0.01..=20.).contains(&value)
}
impl LampFixture {
    fn dimensions(&self) -> Vec<f64> {
        match *self {
            Self::RoundPendant {
                diameter_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => vec![
                diameter_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            ],
            Self::LinearPendant {
                length_m,
                width_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => vec![
                length_m,
                width_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            ],
        }
    }
    fn scale(&mut self, factor: f64) {
        match self {
            Self::RoundPendant {
                diameter_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                for d in [
                    diameter_m,
                    body_height_m,
                    suspension_m,
                    stem_diameter_m,
                    canopy_diameter_m,
                    canopy_height_m,
                ] {
                    *d *= factor;
                }
            }
            Self::LinearPendant {
                length_m,
                width_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                for d in [
                    length_m,
                    width_m,
                    body_height_m,
                    suspension_m,
                    stem_diameter_m,
                    canopy_diameter_m,
                    canopy_height_m,
                ] {
                    *d *= factor;
                }
            }
        }
    }
}
impl LampSpec {
    pub fn validate(&self) -> Result<(), String> {
        self.solids(0.).map(|_| ())
    }
    pub fn validate_at_elevation(&self, story_elevation: f64) -> Result<(), String> {
        self.solids(story_elevation).map(|_| ())
    }
    pub fn snapshot(&self, story_elevation: f64) -> Result<LampSnapshot, String> {
        snapshot(self, story_elevation)
    }

    fn solids(
        &self,
        story_elevation: f64,
    ) -> Result<Vec<(LampComponentKind, ColumnSolid)>, String> {
        if [
            self.position.x,
            self.position.y,
            self.position.z,
            story_elevation,
        ]
        .iter()
        .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
            || !self.rotation_degrees.is_finite()
            || self.rotation_degrees.abs() > 360_000.
        {
            return Err("Lamp placement must be finite inside the model range; rotation is in degrees within ±360000".into());
        }
        if !self.luminous_flux_lm.is_finite()
            || !(0. ..=MAX_LUMINOUS_FLUX_LM).contains(&self.luminous_flux_lm)
        {
            return Err("Lamp luminous flux must be within 0..10000000 lumens".into());
        }
        if self.fixture.dimensions().into_iter().any(|v| !dimension(v)) {
            return Err("Lamp dimensions must be within 0.01..20 metres".into());
        }
        let (section, height, suspension, stem, canopy, canopy_height, offsets) = match self.fixture
        {
            LampFixture::RoundPendant {
                diameter_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                if stem_diameter_m * 2. > diameter_m || canopy_diameter_m < stem_diameter_m {
                    return Err("Round lamp body must be at least twice its stem diameter; canopy must cover the stem".into());
                }
                (
                    ColumnSection::Circular {
                        diameter: diameter_m,
                    },
                    body_height_m,
                    suspension_m,
                    stem_diameter_m,
                    canopy_diameter_m,
                    canopy_height_m,
                    vec![0.],
                )
            }
            LampFixture::LinearPendant {
                length_m,
                width_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                // Supports sit at ±0.3L, leaving 0.2L from each centre to
                // the body end. Width alone cannot constrain that overhang.
                let end_limit = 0.5 * length_m;
                let stem_end = 0.3 * length_m + 0.5 * stem_diameter_m;
                let end_roundoff = 16. * f64::EPSILON * length_m.max(stem_diameter_m).max(1.);
                if length_m < 2. * width_m
                    || stem_diameter_m > width_m
                    || stem_diameter_m > 0.4 * length_m
                    || stem_end > end_limit + end_roundoff
                    || canopy_diameter_m < stem_diameter_m
                {
                    return Err("Linear lamp length must be at least twice its width; stem diameter must fit the width and be at most 0.4 times the length; canopies cover the stems".into());
                }
                (
                    ColumnSection::Rectangular {
                        width: length_m,
                        depth: width_m,
                    },
                    body_height_m,
                    suspension_m,
                    stem_diameter_m,
                    canopy_diameter_m,
                    canopy_height_m,
                    vec![-0.3 * length_m, 0.3 * length_m],
                )
            }
        };
        let bottom = story_elevation + self.position.z;
        let center = Point::new(self.position.x, self.position.y);
        let mut parts = vec![(
            LampComponentKind::Body,
            ColumnSolid {
                section,
                center,
                bottom,
                height,
                angle_degrees: self.rotation_degrees,
            },
        )];
        let (sin, cos) = self
            .rotation_degrees
            .rem_euclid(360.)
            .to_radians()
            .sin_cos();
        for (index, offset) in offsets.into_iter().enumerate() {
            let center = Point::new(center.x + offset * cos, center.y + offset * sin);
            parts.push((
                LampComponentKind::Suspension { index },
                ColumnSolid {
                    section: ColumnSection::Circular { diameter: stem },
                    center,
                    bottom: bottom + height,
                    height: suspension,
                    angle_degrees: 0.,
                },
            ));
            parts.push((
                LampComponentKind::Canopy { index },
                ColumnSolid {
                    section: ColumnSection::Circular { diameter: canopy },
                    center,
                    bottom: bottom + height + suspension,
                    height: canopy_height,
                    angle_degrees: 0.,
                },
            ));
        }
        if parts.len() > MAX_COMPONENTS {
            return Err("Lamp exceeds its component budget".into());
        }
        for (_, solid) in &parts {
            solid.validate()?;
            if solid
                .bounds()?
                .iter()
                .any(|p| !p.is_finite() || p.abs().max_element() >= WORLD_LIMIT_M)
            {
                return Err(
                    "Lamp component bounds exceed the finite model coordinate range".into(),
                );
            }
        }
        Ok(parts)
    }

    /// Legacy XY adapter: enclosing typed transaction validation rejects any
    /// invalid result. Z remains the explicit relative story elevation.
    pub fn translate_unchecked(&mut self, offset: Point) {
        self.position.x += offset.x;
        self.position.y += offset.y;
    }
    pub fn translated(&self, offset: DVec3) -> Result<Self, String> {
        if !offset.is_finite() {
            return Err("Lamp translation must be finite".into());
        }
        let mut next = self.clone();
        next.position.x += offset.x;
        next.position.y += offset.y;
        next.position.z += offset.z;
        next.validate()?;
        Ok(next)
    }
    /// Similarity about an XY origin and the home-story plane. Uniform resize
    /// scales fixture dimensions and relative Z, never light colour/flux/switch.
    pub fn transform(
        &mut self,
        origin: Point,
        angle_degrees: f64,
        scale: f64,
        mirror: bool,
        offset: Point,
    ) -> Result<(), String> {
        if !origin.finite()
            || !offset.finite()
            || !angle_degrees.is_finite()
            || angle_degrees.abs() > 360_000.
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("Invalid lamp similarity transform".into());
        }
        let (sin, cos) = angle_degrees.rem_euclid(360.).to_radians().sin_cos();
        let x = (self.position.x - origin.x) * scale * if mirror { -1. } else { 1. };
        let y = (self.position.y - origin.y) * scale;
        let mut next = self.clone();
        next.position = LampPosition {
            x: origin.x + x * cos - y * sin + offset.x,
            y: origin.y + x * sin + y * cos + offset.y,
            z: self.position.z * scale,
        };
        next.rotation_degrees = (if mirror {
            180. - self.rotation_degrees
        } else {
            self.rotation_degrees
        } + angle_degrees)
            .rem_euclid(360.);
        next.fixture.scale(scale);
        next.validate()?;
        *self = next;
        Ok(())
    }
}

fn append(target: &mut SurfaceMesh, source: SurfaceMesh) {
    target.triangles.extend(source.triangles);
    target.edges.extend(source.edges);
}
pub fn snapshot(spec: &LampSpec, story_elevation: f64) -> Result<LampSnapshot, String> {
    let solids = spec.solids(story_elevation)?;
    let mut result = LampSnapshot {
        components: Vec::with_capacity(solids.len()),
        mesh: SurfaceMesh::default(),
        plan_paths: vec![],
        plan_triangles: vec![],
        bounds: [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)],
        material_volume_m3: None,
        lighting_calculated: false,
    };
    for (kind, solid) in solids {
        let geometry = crate::column_geometry::snapshot(ColumnSource::Vertical(solid))?;
        if result.mesh.triangles.len() + geometry.mesh.triangles.len() > MAX_DERIVED_TRIANGLES {
            return Err("Lamp exceeds its derived triangle budget".into());
        }
        let path = solid.outline()?;
        result
            .plan_triangles
            .extend(crate::geometry::triangulate_polygon(&path));
        result.plan_paths.push(path);
        result.bounds[0] = result.bounds[0].min(geometry.bounds[0]);
        result.bounds[1] = result.bounds[1].max(geometry.bounds[1]);
        append(&mut result.mesh, geometry.mesh.clone());
        result.components.push(LampComponent { kind, geometry });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn linear() -> LampSpec {
        LampSpec {
            position: LampPosition {
                x: 0.,
                y: 0.,
                z: 1.,
            },
            fixture: LampFixture::LinearPendant {
                length_m: 2.,
                width_m: 0.3,
                body_height_m: 0.2,
                suspension_m: 1.,
                stem_diameter_m: 0.02,
                canopy_diameter_m: 0.12,
                canopy_height_m: 0.04,
            },
            ..Default::default()
        }
    }
    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }
    #[test]
    fn round_fixture_has_actual_three_part_geometry_and_story_relative_height() {
        let spec = LampSpec::default();
        let g = spec.snapshot(3.).unwrap();
        assert_eq!(g.components.len(), 3);
        assert_eq!(g.plan_paths.len(), 3);
        assert!(g.mesh.triangles.len() > 20 && g.mesh.triangles.len() <= MAX_DERIVED_TRIANGLES);
        near(g.bounds[0].x, -0.2);
        near(g.bounds[1].x, 0.2);
        near(g.bounds[0].z, 5.2);
        near(g.bounds[1].z, 6.03);
        for part in &g.components {
            crate::derived_geometry::inspect_closed_surface(&part.mesh().triangles).unwrap();
        }
        assert_eq!(g.material_volume_m3, None);
        assert!(!g.lighting_calculated);
    }
    #[test]
    fn linear_fixture_has_two_real_suspensions_rotated_with_the_body() {
        let mut spec = linear();
        spec.rotation_degrees = 90.;
        let g = spec.snapshot(0.).unwrap();
        assert_eq!(g.components.len(), 5);
        near(g.bounds[0].x, -0.15);
        near(g.bounds[1].x, 0.15);
        near(g.bounds[0].y, -1.);
        near(g.bounds[1].y, 1.);
        near(g.bounds[0].z, 1.);
        near(g.bounds[1].z, 2.24);
        let suspension = g
            .components
            .iter()
            .find(|p| p.kind == LampComponentKind::Suspension { index: 0 })
            .unwrap();
        near(suspension.geometry.source().column().center.x, 0.);
        near(suspension.geometry.source().column().center.y, -0.6);
    }
    #[test]
    fn ray_and_component_clip_keep_the_real_suspension_gap() {
        let g = linear().snapshot(0.).unwrap();
        assert!(g.ray_hit(DVec3::new(0., -2., 1.7), DVec3::Y).is_none());
        near(
            g.ray_hit(DVec3::new(-0.6, -2., 1.7), DVec3::Y).unwrap(),
            1.99,
        );
        near(g.ray_hit(DVec3::new(0., -2., 1.1), DVec3::Y).unwrap(), 1.85);
        let clipped = g.clipped(None, Some((1.3, 2.))).unwrap();
        assert!(!clipped.triangles.is_empty());
        let (min_z, max_z) = clipped
            .triangles
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p.z), hi.max(p.z))
            });
        assert!(
            clipped
                .triangles
                .iter()
                .flatten()
                .all(|p| p.z >= 1.3 && p.z <= 2.),
            "Lamp clip actual z min={min_z:.17e} max={max_z:.17e}; expected [1.3,2.0]; deltas min={:.17e} max={:.17e}",
            min_z - 1.3,
            max_z - 2.,
        );
        assert!(clipped.triangles.iter().all(|t| {
            crate::geometry::ray_triangle(DVec3::new(0., -2., 1.7), DVec3::Y, t[0], t[1], t[2])
                .is_none()
        }));
        assert!(g.ray_hit(DVec3::ZERO, DVec3::ZERO).is_none());
        assert!(g.clipped(Some(&[Point::default()]), None).is_err());
    }
    #[test]
    fn light_intent_roundtrips_but_does_not_fabricate_a_lighting_solution() {
        let first = linear();
        let a = first.snapshot(0.).unwrap();
        let mut next = first.clone();
        next.light_rgb = [15, 80, 255];
        next.luminous_flux_lm = 2300.;
        next.is_on = false;
        let encoded = serde_json::to_value(&next).unwrap();
        assert_eq!(serde_json::from_value::<LampSpec>(encoded).unwrap(), next);
        let b = next.snapshot(0.).unwrap();
        assert_eq!(a.mesh, b.mesh);
        assert_eq!(a.bounds, b.bounds);
        assert!(!a.lighting_calculated && !b.lighting_calculated);
        assert_ne!(first, next);
    }
    #[test]
    fn parameter_transform_is_transactional_and_keeps_light_settings() {
        let mut spec = linear();
        spec.position.x = 2.;
        spec.position.y = 1.;
        let light = (spec.light_rgb, spec.luminous_flux_lm, spec.is_on);
        spec.transform(Point::default(), 90., 2., true, Point::new(3., 4.))
            .unwrap();
        near(spec.position.x, 1.);
        near(spec.position.y, 0.);
        near(spec.position.z, 2.);
        near(spec.rotation_degrees, 270.);
        assert_eq!((spec.light_rgb, spec.luminous_flux_lm, spec.is_on), light);
        let before = spec.clone();
        assert!(
            spec.transform(Point::default(), 0., -1., false, Point::default())
                .is_err()
        );
        assert_eq!(spec, before);
        let moved = before.translated(DVec3::new(1., 2., 3.)).unwrap();
        near(moved.position.z, 5.);
        assert_eq!(before.position.z, 2.);
    }
    #[test]
    fn invalid_values_schema_conflicts_and_world_overflow_refuse() {
        for value in [-1., f64::INFINITY, f64::NAN, MAX_LUMINOUS_FLUX_LM + 1.] {
            let mut s = linear();
            s.luminous_flux_lm = value;
            assert!(s.validate().is_err());
        }
        let mut s = linear();
        s.position.x = WORLD_LIMIT_M - 0.5;
        assert!(s.validate().is_err());
        let mut s = linear();
        s.position.z = WORLD_LIMIT_M - 1.;
        assert!(s.validate_at_elevation(2.).is_err());
        let mut s = linear();
        s.rotation_degrees = f64::NAN;
        assert!(s.validate().is_err());
        let mut value = serde_json::to_value(linear()).unwrap();
        value["illuminance_lux"] = 500.into();
        assert!(serde_json::from_value::<LampSpec>(value).is_err());
        let mut value = serde_json::to_value(linear()).unwrap();
        value["fixture"]["kind"] = "round_pendant".into();
        assert!(serde_json::from_value::<LampSpec>(value).is_err());
        let mut value = serde_json::to_value(linear()).unwrap();
        value["light_rgb"][0] = 256.into();
        assert!(serde_json::from_value::<LampSpec>(value).is_err());
        let mut value = serde_json::to_value(linear()).unwrap();
        value["fixture"]["suspension_m"] = 0.into();
        assert!(
            serde_json::from_value::<LampSpec>(value)
                .unwrap()
                .validate()
                .is_err()
        );
    }

    #[test]
    fn linear_support_diameter_is_limited_by_body_ends_as_well_as_width() {
        let mut spec = linear();
        spec.fixture = LampFixture::LinearPendant {
            length_m: 1.,
            width_m: 0.5,
            body_height_m: 0.2,
            suspension_m: 1.,
            stem_diameter_m: 0.5,
            canopy_diameter_m: 0.5,
            canopy_height_m: 0.04,
        };
        assert!(
            spec.validate().is_err(),
            "A 0.5m stem at ±0.3m extends beyond a 1m body"
        );
        if let LampFixture::LinearPendant {
            stem_diameter_m, ..
        } = &mut spec.fixture
        {
            *stem_diameter_m = 0.4_f64.next_up();
        }
        assert!(
            spec.snapshot(0.).is_err(),
            "Do not silently clamp a diameter above the nominal limit"
        );
        if let LampFixture::LinearPendant {
            stem_diameter_m, ..
        } = &mut spec.fixture
        {
            *stem_diameter_m = 0.4;
        }
        for angle in [0_f64, 37., 90., 180.] {
            spec.rotation_degrees = angle;
            let g = spec.snapshot(0.).unwrap();
            let (sin, cos) = angle.to_radians().sin_cos();
            for part in g
                .components
                .iter()
                .filter(|p| matches!(p.kind, LampComponentKind::Suspension { .. }))
            {
                for point in part.plan_path().unwrap() {
                    let along = point.x * cos + point.y * sin;
                    assert!(along.abs() <= 0.5 + 32. * f64::EPSILON);
                }
            }
        }
    }
}
