//! Persistent Section, Elevation, Interior Elevation, Detail and 3D Document viewpoints
//! with real derived 2D orthographic projections over the authoritative project geometry.
//!
//! Section cut planes produce real clipped caps: closed `cut_fills` plus `Cut`
//! outline edges. Background geometry passes through exact analytic orthographic
//! hidden-line removal (HLR, see `hlr`) whenever the clipped triangle count
//! fits `hlr::MAX_HLR_TRIANGLES`; over-budget derivations honestly keep
//! `hidden_line_removal = false`, set `truncated` and explain themselves in
//! `warnings` instead of silently degrading.
pub mod hlr;

use crate::{
    cutaway::CuttingPlane,
    cutaway_geometry::{self, SurfaceOrigin},
    derivation_cache::GeometrySource,
    derived_geometry::SurfaceMesh,
    model::{Point, Project},
};
use glam::DVec3 as V;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const VIEWPOINT_PROJECTION_VERSION: u32 = 1;
pub const MAX_VIEWPOINTS_PER_KIND: usize = 128;
pub const MAX_IE_MARKERS_PER_GROUP: usize = 32;
pub const MAX_PROJECTED_EDGES: usize = 32_768;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LookSide {
    #[default]
    Left,
    Right,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionSpec {
    #[schemars(with = "crate::automation_registry::XY")]
    pub start: Point,
    #[schemars(with = "crate::automation_registry::XY")]
    pub end: Point,
    #[serde(default)]
    pub look_side: LookSide,
    /// Horizontal depth along the look direction in metres (> 0).
    pub depth_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
    /// Architectural denominator, e.g. 100.0 for 1:100.
    pub scale: f64,
}

impl Default for SectionSpec {
    fn default() -> Self {
        Self {
            start: Point::new(-5., 0.),
            end: Point::new(5., 0.),
            look_side: LookSide::Left,
            depth_m: 10.,
            z_min_m: -1.,
            z_max_m: 12.,
            scale: 100.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionViewpoint {
    pub id: u64,
    pub name: String,
    pub spec: SectionSpec,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ElevationSpec {
    #[schemars(with = "crate::automation_registry::XY")]
    pub start: Point,
    #[schemars(with = "crate::automation_registry::XY")]
    pub end: Point,
    #[serde(default)]
    pub look_side: LookSide,
    pub depth_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
    pub scale: f64,
}

impl Default for ElevationSpec {
    fn default() -> Self {
        Self {
            start: Point::new(-6., -4.),
            end: Point::new(6., -4.),
            look_side: LookSide::Left,
            depth_m: 20.,
            z_min_m: -1.,
            z_max_m: 12.,
            scale: 100.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ElevationViewpoint {
    pub id: u64,
    pub name: String,
    pub spec: ElevationSpec,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteriorElevationMarkerSpec {
    pub name: String,
    #[schemars(with = "crate::automation_registry::XY")]
    pub start: Point,
    #[schemars(with = "crate::automation_registry::XY")]
    pub end: Point,
    #[serde(default)]
    pub look_side: LookSide,
    pub depth_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteriorElevationMarker {
    pub id: u64,
    pub name: String,
    #[schemars(with = "crate::automation_registry::XY")]
    pub start: Point,
    #[schemars(with = "crate::automation_registry::XY")]
    pub end: Point,
    #[serde(default)]
    pub look_side: LookSide,
    pub depth_m: f64,
    pub z_min_m: f64,
    pub z_max_m: f64,
    pub scale: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteriorElevationGroupSpec {
    pub markers: Vec<InteriorElevationMarkerSpec>,
}

impl Default for InteriorElevationGroupSpec {
    fn default() -> Self {
        Self {
            markers: vec![
                InteriorElevationMarkerSpec {
                    name: "North".into(),
                    start: Point::new(-2., -2.),
                    end: Point::new(2., -2.),
                    look_side: LookSide::Left,
                    depth_m: 4.,
                    z_min_m: 0.,
                    z_max_m: 3.5,
                    scale: 50.,
                },
                InteriorElevationMarkerSpec {
                    name: "East".into(),
                    start: Point::new(2., -2.),
                    end: Point::new(2., 2.),
                    look_side: LookSide::Left,
                    depth_m: 4.,
                    z_min_m: 0.,
                    z_max_m: 3.5,
                    scale: 50.,
                },
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InteriorElevationGroup {
    pub id: u64,
    pub name: String,
    pub markers: Vec<InteriorElevationMarker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum DetailMode {
    Independent {
        scale: f64,
    },
    DerivedPlan {
        source_story: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_worksheet: Option<u64>,
        /// [min_x, min_y, max_x, max_y] in project metres.
        crop_m: [f64; 4],
        scale: f64,
    },
}

impl Default for DetailMode {
    fn default() -> Self {
        Self::DerivedPlan {
            source_story: 0,
            source_worksheet: None,
            crop_m: [-2., -2., 2., 2.],
            scale: 20.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetailViewpoint {
    pub id: u64,
    pub name: String,
    pub mode: DetailMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Document3dSpec {
    pub origin_m: [f64; 3],
    pub view_direction: [f64; 3],
    pub up: [f64; 3],
    pub vertical_span_m: f64,
    /// Optional 2D crop rectangle [min_u, min_v, max_u, max_v] in projected metres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_m: Option<[f64; 4]>,
    pub scale: f64,
}

impl Default for Document3dSpec {
    fn default() -> Self {
        Self {
            origin_m: [0., 0., 0.],
            view_direction: [-1., -1., -0.8],
            up: [0., 0., 1.],
            vertical_span_m: 15.,
            crop_m: None,
            scale: 100.,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Document3dViewpoint {
    pub id: u64,
    pub name: String,
    pub spec: Document3dSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectedEdgeRole {
    Cut,
    Background,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ProjectedEdge2D {
    pub start: [f64; 2],
    pub end: [f64; 2],
    pub role: ProjectedEdgeRole,
    pub element_id: u64,
}

/// Closed cut-plane fill for one element: projected 2D rings (already clipped
/// to the drawing rectangle) triangulated from the real `SurfaceOrigin::Cap`
/// slice, never a guessed convex hull.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProjectedFill2D {
    pub rings: Vec<Vec<[f64; 2]>>,
    pub element_id: u64,
}

/// Honest record of one hidden-line-removal pass for diagnostics and tests.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct HlrStats {
    pub occluder_triangles: usize,
    pub edges_before: usize,
    pub edges_after: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DerivedProjection2D {
    pub derivation_version: u32,
    pub hidden_line_removal: bool,
    pub source_hash: String,
    pub bounds_2d: Option<[[f64; 2]; 2]>,
    pub cut_edge_count: usize,
    pub background_edge_count: usize,
    pub edges: Vec<ProjectedEdge2D>,
    pub truncated: bool,
    /// Closed section cut-plane fills; absent for non-section derivations.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cut_fills: Vec<ProjectedFill2D>,
    /// Honest per-derivation notices (degraded open meshes, skipped HLR, ...).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Present exactly when hidden-line removal ran to completion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hlr: Option<HlrStats>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DerivedDetailSnapshot {
    pub derivation_version: u32,
    pub source_hash: String,
    pub mode: String,
    pub path_count: usize,
    pub paths: Vec<Vec<[f64; 2]>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum ViewpointEdit {
    CreateSection {
        name: String,
        spec: SectionSpec,
    },
    UpdateSection {
        id: u64,
        expected_name: String,
        name: String,
        spec: SectionSpec,
    },
    RemoveSection {
        id: u64,
        expected_name: String,
    },
    CreateElevation {
        name: String,
        spec: ElevationSpec,
    },
    UpdateElevation {
        id: u64,
        expected_name: String,
        name: String,
        spec: ElevationSpec,
    },
    RemoveElevation {
        id: u64,
        expected_name: String,
    },
    CreateInteriorElevation {
        name: String,
        spec: InteriorElevationGroupSpec,
    },
    UpdateInteriorElevation {
        id: u64,
        expected_name: String,
        name: String,
        spec: InteriorElevationGroupSpec,
    },
    RemoveInteriorElevation {
        id: u64,
        expected_name: String,
    },
    CreateDetail {
        name: String,
        mode: DetailMode,
    },
    UpdateDetail {
        id: u64,
        expected_name: String,
        name: String,
        mode: DetailMode,
    },
    RemoveDetail {
        id: u64,
        expected_name: String,
    },
    CreateDocument3d {
        name: String,
        spec: Document3dSpec,
    },
    UpdateDocument3d {
        id: u64,
        expected_name: String,
        name: String,
        spec: Document3dSpec,
    },
    RemoveDocument3d {
        id: u64,
        expected_name: String,
    },
}

fn validate_name(name: &str, kind: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || trimmed.chars().any(char::is_control) {
        return Err(format!("{kind} name must be 1..120 non-control characters"));
    }
    Ok(trimmed.to_owned())
}

fn validate_scale(scale: f64) -> Result<(), String> {
    if !scale.is_finite() || !(1.0..=10_000.0).contains(&scale) {
        return Err("Viewpoint scale denominator must be in 1..10000".into());
    }
    Ok(())
}

fn validate_line_frame(
    start: Point,
    end: Point,
    depth_m: f64,
    z_min_m: f64,
    z_max_m: f64,
    scale: f64,
    kind: &str,
) -> Result<(V, V, V, f64), String> {
    if !start.finite()
        || !end.finite()
        || start.x.abs() >= WORLD_LIMIT_M
        || start.y.abs() >= WORLD_LIMIT_M
        || end.x.abs() >= WORLD_LIMIT_M
        || end.y.abs() >= WORLD_LIMIT_M
    {
        return Err(format!(
            "{kind} endpoints must be finite within model limits"
        ));
    }
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let len = dx.hypot(dy);
    if !len.is_finite() || len < 0.05 {
        return Err(format!("{kind} baseline length must be at least 0.05m"));
    }
    if !depth_m.is_finite() || !(0.05..=10_000.).contains(&depth_m) {
        return Err(format!("{kind} depth_m must be in 0.05..10000m"));
    }
    if !z_min_m.is_finite()
        || !z_max_m.is_finite()
        || z_max_m - z_min_m < 0.1
        || z_min_m.abs() >= WORLD_LIMIT_M
        || z_max_m.abs() >= WORLD_LIMIT_M
    {
        return Err(format!(
            "{kind} vertical range z_min_m..z_max_m must span at least 0.1m"
        ));
    }
    validate_scale(scale)?;
    let ux = V::new(dx / len, dy / len, 0.);
    let origin = V::new(start.x, start.y, 0.);
    let left_normal = V::new(-dy / len, dx / len, 0.);
    Ok((origin, ux, left_normal, len))
}

impl SectionSpec {
    pub fn validate(&self) -> Result<(), String> {
        validate_line_frame(
            self.start,
            self.end,
            self.depth_m,
            self.z_min_m,
            self.z_max_m,
            self.scale,
            "Section",
        )
        .map(|_| ())
    }
}

impl ElevationSpec {
    pub fn validate(&self) -> Result<(), String> {
        validate_line_frame(
            self.start,
            self.end,
            self.depth_m,
            self.z_min_m,
            self.z_max_m,
            self.scale,
            "Elevation",
        )
        .map(|_| ())
    }
}

impl InteriorElevationMarkerSpec {
    pub fn validate(&self) -> Result<String, String> {
        let name = validate_name(&self.name, "Interior Elevation marker")?;
        validate_line_frame(
            self.start,
            self.end,
            self.depth_m,
            self.z_min_m,
            self.z_max_m,
            self.scale,
            "Interior Elevation marker",
        )?;
        Ok(name)
    }
}

impl InteriorElevationGroupSpec {
    pub fn validate(&self) -> Result<(), String> {
        if self.markers.is_empty() || self.markers.len() > MAX_IE_MARKERS_PER_GROUP {
            return Err(format!(
                "Interior Elevation group requires 1..{MAX_IE_MARKERS_PER_GROUP} markers"
            ));
        }
        for marker in &self.markers {
            marker.validate()?;
        }
        Ok(())
    }
}

impl DetailMode {
    pub fn validate(&self, project: &Project) -> Result<(), String> {
        match *self {
            Self::Independent { scale } => validate_scale(scale),
            Self::DerivedPlan {
                source_story,
                source_worksheet,
                crop_m,
                scale,
            } => {
                validate_scale(scale)?;
                if !project.stories.iter().any(|s| s.id == source_story) {
                    return Err("Detail source_story does not exist".into());
                }
                if let Some(ws) = source_worksheet
                    && !project.drawings.worksheets.iter().any(|w| w.id == ws)
                {
                    return Err("Detail source_worksheet does not exist".into());
                }
                if crop_m
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
                    || crop_m[2] - crop_m[0] < 0.05
                    || crop_m[3] - crop_m[1] < 0.05
                {
                    return Err("Detail crop_m must be finite [min_x, min_y, max_x, max_y] with >= 0.05m span".into());
                }
                Ok(())
            }
        }
    }
}

impl Document3dSpec {
    pub fn frame(&self) -> Result<(V, V, V, V), String> {
        if self
            .origin_m
            .iter()
            .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
            || self.view_direction.iter().any(|v| !v.is_finite())
            || self.up.iter().any(|v| !v.is_finite())
        {
            return Err("3D Document vectors must be finite within model limits".into());
        }
        let dir = V::from_array(self.view_direction);
        let dir_len = dir.length();
        if dir_len < 1e-6 {
            return Err("3D Document view_direction must be non-zero".into());
        }
        let forward = dir / dir_len;
        let up_hint = V::from_array(self.up);
        let up_len = up_hint.length();
        if up_len < 1e-6 {
            return Err("3D Document up vector must be non-zero".into());
        }
        let right = forward.cross(up_hint / up_len);
        if right.length() < 1e-6 {
            return Err("3D Document up must not be parallel to view_direction".into());
        }
        let right = right.normalize();
        let up = right.cross(forward).normalize();
        if !self.vertical_span_m.is_finite() || !(0.1..=10_000.).contains(&self.vertical_span_m) {
            return Err("3D Document vertical_span_m must be in 0.1..10000m".into());
        }
        if let Some(c) = self.crop_m {
            if c.iter().any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
                || c[2] - c[0] < 0.05
                || c[3] - c[1] < 0.05
            {
                return Err("3D Document crop_m must have >= 0.05m width and height".into());
            }
        }
        validate_scale(self.scale)?;
        Ok((V::from_array(self.origin_m), right, up, forward))
    }

    pub fn validate(&self) -> Result<(), String> {
        self.frame().map(|_| ())
    }
}

fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Extract surface mesh from any supported architectural GeometrySource.
pub fn source_surface_mesh(source: &GeometrySource) -> Option<SurfaceMesh> {
    match source {
        GeometrySource::Wall(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Slab(g) | GeometrySource::Zone(g) | GeometrySource::ConceptMass(g) => {
            Some(SurfaceMesh {
                triangles: g.triangles().collect(),
                edges: g.edges.clone(),
            })
        }
        GeometrySource::Roof(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Beam(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Column(g) => g.clipped(None, None).ok().map(|c| c.mesh),
        GeometrySource::Stair(g) => Some(SurfaceMesh {
            triangles: g.geometry.source.triangles.clone(),
            edges: g.geometry.source.edges.clone(),
        }),
        GeometrySource::Ramp(g) => Some(SurfaceMesh {
            triangles: g.geometry.source.triangles.clone(),
            edges: g.geometry.source.edges.clone(),
        }),
        GeometrySource::Railing(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Morph(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Lamp(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::CurtainWall(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::VoidOpening(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::WallEnd(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::CornerWindow(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Skylight(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Mesh(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::Shell(g) => Some(g.geometry.mesh.clone()),
        GeometrySource::GsmObject(g) => Some(g.mesh.clone()),
        GeometrySource::Opening(_) | GeometrySource::Polyline(_) | GeometrySource::Drafting(_) => {
            None
        }
    }
}

/// Collect visible architectural meshes from the project along with a deterministic source hash.
///
/// Keeps the historic public/PDF behaviour of including Zone volumes by
/// delegating to the filtered helper with `include_zones = true`.
fn collect_model_meshes(project: &Project) -> (Vec<(u64, SurfaceMesh)>, String) {
    collect_model_meshes_filtered(project, true)
}

/// Route to the historic (Zone-inclusive) collector when `include_zones` is
/// true, otherwise to the Zone-filtered collector. Keeps
/// `collect_model_meshes(project)` as the single Zone-inclusive entry point.
fn collect_visible_meshes(
    project: &Project,
    include_zones: bool,
) -> (Vec<(u64, SurfaceMesh)>, String) {
    if include_zones {
        collect_model_meshes(project)
    } else {
        collect_model_meshes_filtered(project, false)
    }
}

/// Collect visible architectural meshes, optionally excluding Zone room volumes.
/// `include_zones = false` drops `Shape::Zone` solids so a 3D/elevation/section
/// read-out shows the interior instead of the room block. Plan capture never
/// uses this path, so Zone tints and labels are unaffected there.
fn collect_model_meshes_filtered(
    project: &Project,
    include_zones: bool,
) -> (Vec<(u64, SurfaceMesh)>, String) {
    let mut cache = crate::derivation_cache::DerivationCache::default();
    let mut meshes = Vec::new();
    let mut hasher = Sha256::new();
    if let Ok(mut read) = cache.read(project, 0, 0) {
        for elem in &project.elements {
            if elem.worksheet.is_some() {
                continue;
            }
            if !include_zones && matches!(elem.shape, crate::model::Shape::Zone { .. }) {
                continue;
            }
            if !project.plan_options.element_visible(elem, &project.layers) {
                continue;
            }
            if let Ok(handle) = read.source(elem.id)
                && let Some(mesh) = source_surface_mesh(handle.source.as_ref())
            {
                hasher.update(elem.id.to_le_bytes());
                hasher.update(handle.source.identity().input_fingerprint);
                meshes.push((elem.id, mesh));
            }
        }
    }
    (meshes, format!("{:x}", hasher.finalize()))
}

/// Intersect a single triangle with plane `n . p = d` and return the cut segment if any.
fn triangle_plane_segment(tri: [V; 3], n: V, d: f64) -> Option<[V; 2]> {
    let dist = [n.dot(tri[0]) - d, n.dot(tri[1]) - d, n.dot(tri[2]) - d];
    let mut pts = Vec::with_capacity(3);
    for i in 0..3 {
        let j = (i + 1) % 3;
        let di = dist[i];
        let dj = dist[j];
        if di.abs() <= 1e-9 {
            pts.push(tri[i]);
        } else if (di < 0. && dj > 0.) || (di > 0. && dj < 0.) {
            let t = di / (di - dj);
            pts.push(tri[i] + (tri[j] - tri[i]) * t);
        }
    }
    if pts.len() < 2 {
        return None;
    }
    let a = pts[0];
    let b = pts.into_iter().skip(1).find(|p| p.distance(a) > 1e-6)?;
    Some([a, b])
}

/// Clip a 2D segment against an axis-aligned rectangle `[u0, v0, u1, v1]` (Liang-Barsky).
fn clip_segment_2d(a: [f64; 2], b: [f64; 2], rect: [f64; 4]) -> Option<[[f64; 2]; 2]> {
    let [xmin, ymin, xmax, ymax] = rect;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;
    let checks = [
        (-dx, a[0] - xmin),
        (dx, xmax - a[0]),
        (-dy, a[1] - ymin),
        (dy, ymax - a[1]),
    ];
    for (p, q) in checks {
        if p.abs() < 1e-12 {
            if q < 0. {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0. {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    let p0 = [a[0] + t0 * dx, a[1] + t0 * dy];
    let p1 = [a[0] + t1 * dx, a[1] + t1 * dy];
    if (p1[0] - p0[0]).hypot(p1[1] - p0[1]) < 1e-6 {
        return None;
    }
    Some([p0, p1])
}

/// Clip a 2D polygon against an axis-aligned rectangle (Sutherland-Hodgman).
/// Returns `None` when the intersection is empty or degenerate.
fn clip_polygon_rect(mut poly: Vec<[f64; 2]>, rect: [f64; 4]) -> Option<Vec<[f64; 2]>> {
    let [xmin, ymin, xmax, ymax] = rect;
    let halfplanes = [
        (1., 0., xmin),
        (-1., 0., -xmax),
        (0., 1., ymin),
        (0., -1., -ymax),
    ];
    for (a, b, c) in halfplanes {
        if poly.len() < 3 {
            return None;
        }
        let side = |p: [f64; 2]| a * p[0] + b * p[1] - c;
        let mut next = Vec::with_capacity(poly.len() + 1);
        for i in 0..poly.len() {
            let cur = poly[i];
            let prev = poly[(i + poly.len() - 1) % poly.len()];
            let sc = side(cur);
            let sp = side(prev);
            let crossing = || {
                let t = sp / (sp - sc);
                [
                    prev[0] + (cur[0] - prev[0]) * t,
                    prev[1] + (cur[1] - prev[1]) * t,
                ]
            };
            if sc >= 0. {
                if sp < 0. {
                    next.push(crossing());
                }
                next.push(cur);
            } else if sp >= 0. {
                next.push(crossing());
            }
        }
        poly = next;
    }
    if poly.len() < 3 {
        return None;
    }
    let double_area: f64 = (0..poly.len())
        .map(|i| {
            let a = poly[i];
            let b = poly[(i + 1) % poly.len()];
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    (double_area.abs() > 1e-10).then_some(poly)
}

/// Endpoint quantization used for deterministic undirected edge dedup.
const EDGE_DEDUP_QUANTUM_M: f64 = 1e-5;

fn quantized_edge_key(a: [f64; 2], b: [f64; 2]) -> [i64; 4] {
    let q = |v: f64| (v / EDGE_DEDUP_QUANTUM_M).round() as i64;
    let ka = [q(a[0]), q(a[1])];
    let kb = [q(b[0]), q(b[1])];
    if (ka[0], ka[1]) <= (kb[0], kb[1]) {
        [ka[0], ka[1], kb[0], kb[1]]
    } else {
        [kb[0], kb[1], ka[0], ka[1]]
    }
}

fn edge_key_3d(a: V, b: V) -> ([i64; 3], [i64; 3]) {
    let quantize = |p: V| {
        [
            (p.x / hlr::SILHOUETTE_QUANTUM_M).round() as i64,
            (p.y / hlr::SILHOUETTE_QUANTUM_M).round() as i64,
            (p.z / hlr::SILHOUETTE_QUANTUM_M).round() as i64,
        ]
    };
    let (ka, kb) = (quantize(a), quantize(b));
    if ka <= kb { (ka, kb) } else { (kb, ka) }
}

/// Silhouette candidates that are not already present in the mesh edge list
/// (hard box edges, ring edges) and that are unique among themselves. Filtering
/// here keeps those duplicate candidates from consuming the shared
/// `MAX_PROJECTED_EDGES` budget before real silhouette edges are reached.
fn additional_silhouette_edges(
    existing_edges: &[[V; 2]],
    triangles: impl IntoIterator<Item = [V; 3]>,
    look: V,
) -> Vec<[V; 2]> {
    let mut seen: BTreeSet<([i64; 3], [i64; 3])> = existing_edges
        .iter()
        .map(|[a, b]| edge_key_3d(*a, *b))
        .collect();
    hlr::silhouette_edges(triangles, look)
        .into_iter()
        .filter(|[a, b]| seen.insert(edge_key_3d(*a, *b)))
        .collect()
}

/// Push one projected segment as a candidate output edge: bounded by
/// `MAX_PROJECTED_EDGES` and clipped to the drawing rectangle `rect`.
fn push_candidate(
    a: [f64; 2],
    b: [f64; 2],
    role: ProjectedEdgeRole,
    element_id: u64,
    rect: [f64; 4],
    candidates: &mut Vec<ProjectedEdge2D>,
    truncated: &mut bool,
) {
    if candidates.len() >= MAX_PROJECTED_EDGES {
        *truncated = true;
        return;
    }
    if let Some([p0, p1]) = clip_segment_2d(a, b, rect) {
        candidates.push(ProjectedEdge2D {
            start: p0,
            end: p1,
            role,
            element_id,
        });
    }
}

/// Deterministic undirected dedup of candidate edges: endpoints quantized to
/// `EDGE_DEDUP_QUANTUM_M`, first edge per key wins and a coincident `Cut`
/// edge always supersedes an earlier duplicate `Background` edge.
fn dedupe_candidates(candidates: Vec<ProjectedEdge2D>) -> Vec<ProjectedEdge2D> {
    let mut seen: BTreeMap<[i64; 4], usize> = BTreeMap::new();
    let mut edges: Vec<ProjectedEdge2D> = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        let key = quantized_edge_key(candidate.start, candidate.end);
        match seen.get(&key) {
            Some(&i) => {
                if candidate.role == ProjectedEdgeRole::Cut
                    && edges[i].role == ProjectedEdgeRole::Background
                {
                    edges[i] = candidate;
                }
            }
            None => {
                seen.insert(key, edges.len());
                edges.push(candidate);
            }
        }
    }
    edges
}

fn edge_role_counts_and_bounds(edges: &[ProjectedEdge2D]) -> (usize, usize, Option<[[f64; 2]; 2]>) {
    let mut cut_edge_count = 0usize;
    let mut background_edge_count = 0usize;
    let mut bmin = [f64::INFINITY; 2];
    let mut bmax = [f64::NEG_INFINITY; 2];
    for edge in edges {
        match edge.role {
            ProjectedEdgeRole::Cut => cut_edge_count += 1,
            ProjectedEdgeRole::Background => background_edge_count += 1,
        }
        for p in [edge.start, edge.end] {
            bmin[0] = bmin[0].min(p[0]);
            bmin[1] = bmin[1].min(p[1]);
            bmax[0] = bmax[0].max(p[0]);
            bmax[1] = bmax[1].max(p[1]);
        }
    }
    let bounds_2d = (!edges.is_empty()).then_some([bmin, bmax]);
    (cut_edge_count, background_edge_count, bounds_2d)
}

fn derive_vertical_projection(
    project: &Project,
    start: Point,
    end: Point,
    look_side: LookSide,
    depth_m: f64,
    z_min_m: f64,
    z_max_m: f64,
    scale: f64,
    with_cut_plane: bool,
    include_zones: bool,
    kind: &str,
) -> Result<DerivedProjection2D, String> {
    let (origin, ux, left_normal, len) =
        validate_line_frame(start, end, depth_m, z_min_m, z_max_m, scale, kind)?;
    let look = match look_side {
        LookSide::Left => left_normal,
        LookSide::Right => -left_normal,
    };
    let (meshes, model_hash) = collect_visible_meshes(project, include_zones);
    let mut hash_input = model_hash.into_bytes();
    hash_input.extend_from_slice(
        &serde_json::to_vec(&(
            start,
            end,
            look_side,
            depth_m,
            z_min_m,
            z_max_m,
            with_cut_plane,
        ))
        .unwrap_or_default(),
    );
    hash_input.extend_from_slice(&hlr::HLR_VERSION.to_le_bytes());
    let source_hash = hash_bytes(&hash_input);

    // Build clipping halfspaces for the viewing box:
    // keep u in [0, len], w (along look) in [0, depth_m], z in [z_min_m, z_max_m].
    // CuttingPlane keeps n . p <= d (so plane normal points outward from kept volume).
    let planes = vec![
        CuttingPlane::new(1, (-ux).to_array(), (-ux).dot(origin))?,
        CuttingPlane::new(2, ux.to_array(), ux.dot(origin) + len)?,
        CuttingPlane::new(3, (-look).to_array(), (-look).dot(origin))?,
        CuttingPlane::new(4, look.to_array(), look.dot(origin) + depth_m)?,
        CuttingPlane::new(5, [0., 0., -1.], -z_min_m)?,
        CuttingPlane::new(6, [0., 0., 1.], z_max_m)?,
    ];
    let cut_d = look.dot(origin);
    let rect_2d = [0., z_min_m, len, z_max_m];

    let mut cut_fills: Vec<ProjectedFill2D> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut occluders: Vec<hlr::Occluder2D> = Vec::new();
    let mut clipped_triangles: usize = 0;
    let mut fill_rings: usize = 0;
    // Cut segments live on the cut plane (w = 0), ahead of every background
    // occluder, so they never participate in occlusion.
    let mut cut_segments: Vec<([f64; 2], [f64; 2], u64)> = Vec::new();
    let mut background_segments: Vec<([f64; 2], [f64; 2], f64, f64, u64)> = Vec::new();
    let mut truncated = false;
    let mut fill_truncation_warned = false;

    for (elem_id, mesh) in &meshes {
        let (clipped, degraded) = if with_cut_plane {
            match cutaway_geometry::clip_mesh(mesh, &planes, true) {
                Ok(capped) => {
                    let mut rings: Vec<Vec<[f64; 2]>> = Vec::new();
                    for tri in &capped.triangles {
                        if tri.source != SurfaceOrigin::Cap(3) {
                            continue;
                        }
                        if fill_rings + rings.len() >= MAX_PROJECTED_EDGES {
                            truncated = true;
                            break;
                        }
                        let pts = tri.points.map(|p| [(p - origin).dot(ux), p.z]);
                        if let Some(ring) = clip_polygon_rect(pts.to_vec(), rect_2d) {
                            rings.push(ring);
                        }
                    }
                    fill_rings += rings.len();
                    if !rings.is_empty() {
                        cut_fills.push(ProjectedFill2D {
                            rings,
                            element_id: *elem_id,
                        });
                    }
                    if fill_rings >= MAX_PROJECTED_EDGES && !fill_truncation_warned {
                        fill_truncation_warned = true;
                        warnings.push(format!(
                            "section cut fills truncated at {MAX_PROJECTED_EDGES} rings"
                        ));
                    }
                    (capped, false)
                }
                Err(_) => {
                    // Open or non-watertight single element (e.g. some GDL
                    // objects): degrade only this element to an uncapped clip
                    // plus explicit cut-plane outline edges, never guess a
                    // fill, and never fail the whole section for it.
                    warnings.push(format!(
                        "element {elem_id}: open or non-watertight mesh; cut fill degraded to cut outline edges without fill"
                    ));
                    match cutaway_geometry::clip_mesh(mesh, &planes, false) {
                        Ok(c) => (c, true),
                        Err(_) => continue,
                    }
                }
            }
        } else {
            match cutaway_geometry::clip_mesh(mesh, &planes, false) {
                Ok(c) => (c, false),
                Err(_) => continue,
            }
        };
        if degraded {
            for tri in &clipped.triangles {
                if let Some([a, b]) = triangle_plane_segment(tri.points, look, cut_d) {
                    cut_segments.push((
                        [(a - origin).dot(ux), a.z],
                        [(b - origin).dot(ux), b.z],
                        *elem_id,
                    ));
                }
            }
        }
        for tri in &clipped.triangles {
            clipped_triangles += 1;
            let p2 = tri.points.map(|p| [(p - origin).dot(ux), p.z]);
            let w = tri.points.map(|p| (p - origin).dot(look));
            if let Some(occluder) = hlr::Occluder2D::from_triangle(p2, w) {
                occluders.push(occluder);
            }
        }
        for (edge, source) in clipped.edges.iter().zip(&clipped.edge_sources) {
            let [a, b] = *edge;
            let pa = [(a - origin).dot(ux), a.z];
            let pb = [(b - origin).dot(ux), b.z];
            match *source {
                SurfaceOrigin::Cap(3) if with_cut_plane => {
                    cut_segments.push((pa, pb, *elem_id));
                }
                SurfaceOrigin::Input(_) => {
                    background_segments.push((
                        pa,
                        pb,
                        (a - origin).dot(look),
                        (b - origin).dot(look),
                        *elem_id,
                    ));
                }
                _ => {}
            }
        }
        for [a, b] in additional_silhouette_edges(
            &clipped.edges,
            clipped.triangles.iter().map(|t| t.points),
            look,
        ) {
            background_segments.push((
                [(a - origin).dot(ux), a.z],
                [(b - origin).dot(ux), b.z],
                (a - origin).dot(look),
                (b - origin).dot(look),
                *elem_id,
            ));
        }
    }

    let hlr_enabled = clipped_triangles <= hlr::MAX_HLR_TRIANGLES;
    if !hlr_enabled {
        truncated = true;
        warnings.push(format!(
            "hidden-line removal skipped: {clipped_triangles} clipped triangles exceed the {} triangle budget",
            hlr::MAX_HLR_TRIANGLES
        ));
    }
    let edges_before_hlr = background_segments.len();
    let index = hlr_enabled.then(|| hlr::OccluderIndex::build(occluders));

    let mut candidates: Vec<ProjectedEdge2D> = Vec::new();
    for (pa, pb, elem) in cut_segments {
        push_candidate(
            pa,
            pb,
            ProjectedEdgeRole::Cut,
            elem,
            rect_2d,
            &mut candidates,
            &mut truncated,
        );
    }
    for (pa, pb, wa, wb, elem) in background_segments {
        if let Some(index) = &index {
            for (s, e) in index.visible_intervals(pa, wa, pb, wb) {
                let q0 = [pa[0] + (pb[0] - pa[0]) * s, pa[1] + (pb[1] - pa[1]) * s];
                let q1 = [pa[0] + (pb[0] - pa[0]) * e, pa[1] + (pb[1] - pa[1]) * e];
                push_candidate(
                    q0,
                    q1,
                    ProjectedEdgeRole::Background,
                    elem,
                    rect_2d,
                    &mut candidates,
                    &mut truncated,
                );
            }
        } else {
            push_candidate(
                pa,
                pb,
                ProjectedEdgeRole::Background,
                elem,
                rect_2d,
                &mut candidates,
                &mut truncated,
            );
        }
    }

    let edges = dedupe_candidates(candidates);
    let (cut_edge_count, background_edge_count, bounds_2d) = edge_role_counts_and_bounds(&edges);
    Ok(DerivedProjection2D {
        derivation_version: VIEWPOINT_PROJECTION_VERSION,
        hidden_line_removal: hlr_enabled,
        source_hash,
        bounds_2d,
        cut_edge_count,
        background_edge_count,
        edges,
        truncated,
        cut_fills,
        warnings,
        hlr: hlr_enabled.then_some(HlrStats {
            occluder_triangles: clipped_triangles,
            edges_before: edges_before_hlr,
            edges_after: background_edge_count,
        }),
    })
}

pub fn derive_section(
    project: &Project,
    vp: &SectionViewpoint,
) -> Result<DerivedProjection2D, String> {
    derive_section_with_zones(project, vp, true)
}

/// Section derivation that optionally excludes Zone room volumes. The historic
/// `derive_section` keeps `include_zones = true`, so publication PDFs are
/// byte-for-byte unchanged.
pub fn derive_section_with_zones(
    project: &Project,
    vp: &SectionViewpoint,
    include_zones: bool,
) -> Result<DerivedProjection2D, String> {
    derive_vertical_projection(
        project,
        vp.spec.start,
        vp.spec.end,
        vp.spec.look_side,
        vp.spec.depth_m,
        vp.spec.z_min_m,
        vp.spec.z_max_m,
        vp.spec.scale,
        true,
        include_zones,
        "Section",
    )
}

pub fn derive_elevation(
    project: &Project,
    vp: &ElevationViewpoint,
) -> Result<DerivedProjection2D, String> {
    derive_elevation_with_zones(project, vp, true)
}

/// Elevation derivation that optionally excludes Zone room volumes.
pub fn derive_elevation_with_zones(
    project: &Project,
    vp: &ElevationViewpoint,
    include_zones: bool,
) -> Result<DerivedProjection2D, String> {
    derive_vertical_projection(
        project,
        vp.spec.start,
        vp.spec.end,
        vp.spec.look_side,
        vp.spec.depth_m,
        vp.spec.z_min_m,
        vp.spec.z_max_m,
        vp.spec.scale,
        false,
        include_zones,
        "Elevation",
    )
}

pub fn derive_interior_elevation_marker(
    project: &Project,
    marker: &InteriorElevationMarker,
) -> Result<DerivedProjection2D, String> {
    derive_vertical_projection(
        project,
        marker.start,
        marker.end,
        marker.look_side,
        marker.depth_m,
        marker.z_min_m,
        marker.z_max_m,
        marker.scale,
        false,
        true,
        "Interior Elevation marker",
    )
}

pub fn derive_detail(
    project: &Project,
    vp: &DetailViewpoint,
) -> Result<DerivedDetailSnapshot, String> {
    vp.mode.validate(project)?;
    match &vp.mode {
        DetailMode::Independent { scale } => {
            let source_hash =
                hash_bytes(&serde_json::to_vec(&("independent", vp.id, scale)).unwrap_or_default());
            Ok(DerivedDetailSnapshot {
                derivation_version: VIEWPOINT_PROJECTION_VERSION,
                source_hash,
                mode: "independent".into(),
                path_count: 0,
                paths: Vec::new(),
            })
        }
        DetailMode::DerivedPlan {
            source_story,
            source_worksheet,
            crop_m,
            scale,
        } => {
            let mut hasher = Sha256::new();
            hasher.update(
                serde_json::to_vec(&(source_story, source_worksheet, crop_m, scale))
                    .unwrap_or_default(),
            );
            let mut paths = Vec::new();
            for elem in &project.elements {
                if elem.story != *source_story || elem.worksheet != *source_worksheet {
                    continue;
                }
                if !project.plan_options.element_visible(elem, &project.layers) {
                    continue;
                }
                let plan_paths = crate::geometry::element_plan_paths(project, elem);
                for path in plan_paths {
                    if path.len() < 2 {
                        continue;
                    }
                    let mut clipped_segments = Vec::new();
                    for i in 0..path.len() {
                        let a = path[i];
                        let b = path[(i + 1) % path.len()];
                        if let Some([p0, p1]) = clip_segment_2d([a.x, a.y], [b.x, b.y], *crop_m) {
                            clipped_segments.push(p0);
                            clipped_segments.push(p1);
                        }
                    }
                    if !clipped_segments.is_empty() {
                        hasher.update(elem.id.to_le_bytes());
                        hasher.update(serde_json::to_vec(&clipped_segments).unwrap_or_default());
                        paths.push(clipped_segments);
                    }
                }
            }
            Ok(DerivedDetailSnapshot {
                derivation_version: VIEWPOINT_PROJECTION_VERSION,
                source_hash: format!("{:x}", hasher.finalize()),
                mode: "derived_plan".into(),
                path_count: paths.len(),
                paths,
            })
        }
    }
}

pub fn derive_document_3d(
    project: &Project,
    vp: &Document3dViewpoint,
) -> Result<DerivedProjection2D, String> {
    derive_document_3d_with_zones(project, vp, true)
}

/// 3D Document derivation that optionally excludes Zone room volumes. The
/// historic `derive_document_3d` keeps `include_zones = true`.
pub fn derive_document_3d_with_zones(
    project: &Project,
    vp: &Document3dViewpoint,
    include_zones: bool,
) -> Result<DerivedProjection2D, String> {
    let (origin, right, up, forward) = vp.spec.frame()?;
    let (meshes, model_hash) = collect_visible_meshes(project, include_zones);
    let mut hash_input = model_hash.into_bytes();
    hash_input.extend_from_slice(&serde_json::to_vec(&vp.spec).unwrap_or_default());
    hash_input.extend_from_slice(&hlr::HLR_VERSION.to_le_bytes());
    let source_hash = hash_bytes(&hash_input);

    // Occluders: every non-degenerate projected triangle of the model with
    // depth `w` along the (inverted) view direction.
    let mut occluders: Vec<hlr::Occluder2D> = Vec::new();
    let mut clipped_triangles: usize = 0;
    for (_elem_id, mesh) in &meshes {
        for &tri in &mesh.triangles {
            clipped_triangles += 1;
            let p2 = tri.map(|p| {
                let d = p - origin;
                [d.dot(right), d.dot(up)]
            });
            let w = tri.map(|p| (p - origin).dot(forward));
            if let Some(occluder) = hlr::Occluder2D::from_triangle(p2, w) {
                occluders.push(occluder);
            }
        }
    }
    let mut warnings: Vec<String> = Vec::new();
    let mut truncated = false;
    let hlr_enabled = clipped_triangles <= hlr::MAX_HLR_TRIANGLES;
    if !hlr_enabled {
        truncated = true;
        warnings.push(format!(
            "hidden-line removal skipped: {clipped_triangles} projected triangles exceed the {} triangle budget",
            hlr::MAX_HLR_TRIANGLES
        ));
    }
    let mut edges_before_hlr: usize = 0;
    let index = hlr_enabled.then(|| hlr::OccluderIndex::build(occluders));
    // Without an explicit crop every finite projected segment is drawable.
    let rect = vp.spec.crop_m.unwrap_or([-1e12, -1e12, 1e12, 1e12]);

    let mut candidates: Vec<ProjectedEdge2D> = Vec::new();
    for (elem_id, mesh) in &meshes {
        let silhouettes =
            additional_silhouette_edges(&mesh.edges, mesh.triangles.iter().copied(), forward);
        edges_before_hlr += mesh.edges.len() + silhouettes.len();
        for [a, b] in mesh.edges.iter().copied().chain(silhouettes) {
            let da = a - origin;
            let db = b - origin;
            let pa = [da.dot(right), da.dot(up)];
            let pb = [db.dot(right), db.dot(up)];
            let wa = da.dot(forward);
            let wb = db.dot(forward);
            if let Some(index) = &index {
                for (s, e) in index.visible_intervals(pa, wa, pb, wb) {
                    let q0 = [pa[0] + (pb[0] - pa[0]) * s, pa[1] + (pb[1] - pa[1]) * s];
                    let q1 = [pa[0] + (pb[0] - pa[0]) * e, pa[1] + (pb[1] - pa[1]) * e];
                    push_candidate(
                        q0,
                        q1,
                        ProjectedEdgeRole::Background,
                        *elem_id,
                        rect,
                        &mut candidates,
                        &mut truncated,
                    );
                }
            } else {
                push_candidate(
                    pa,
                    pb,
                    ProjectedEdgeRole::Background,
                    *elem_id,
                    rect,
                    &mut candidates,
                    &mut truncated,
                );
            }
        }
    }

    let edges = dedupe_candidates(candidates);
    let (cut_edge_count, background_edge_count, bounds_2d) = edge_role_counts_and_bounds(&edges);
    Ok(DerivedProjection2D {
        derivation_version: VIEWPOINT_PROJECTION_VERSION,
        hidden_line_removal: hlr_enabled,
        source_hash,
        bounds_2d,
        cut_edge_count,
        background_edge_count,
        edges,
        truncated,
        cut_fills: Vec::new(),
        warnings,
        hlr: hlr_enabled.then_some(HlrStats {
            occluder_triangles: clipped_triangles,
            edges_before: edges_before_hlr,
            edges_after: background_edge_count,
        }),
    })
}

fn next_viewpoint_id(project: &Project) -> u64 {
    let vp = &project.drawings.viewpoints;
    let mut max_id = 0u64;
    for c in &vp.cameras {
        max_id = max_id.max(c.id);
    }
    for s in &vp.sections {
        max_id = max_id.max(s.id);
    }
    for e in &vp.elevations {
        max_id = max_id.max(e.id);
    }
    for g in &vp.interior_elevations {
        max_id = max_id.max(g.id);
        for m in &g.markers {
            max_id = max_id.max(m.id);
        }
    }
    for d in &vp.details {
        max_id = max_id.max(d.id);
    }
    for d3 in &vp.documents_3d {
        max_id = max_id.max(d3.id);
    }
    max_id + 1
}

/// Refuse to delete or restructure a viewpoint still referenced by a
/// publication layout source; the layout must be removed first.
fn publication_layout_reference(
    project: &Project,
    kind: crate::publication::LayoutViewpointKind,
    id: u64,
    marker_id: Option<u64>,
) -> Result<(), String> {
    for layout in &project.drawings.publication.layouts {
        let Some(crate::publication::LayoutSource::Viewpoint {
            viewpoint_kind,
            id: source_id,
            marker_id: source_marker,
            ..
        }) = &layout.source
        else {
            continue;
        };
        if *viewpoint_kind == kind
            && *source_id == id
            && (marker_id.is_none() || *source_marker == marker_id)
        {
            return Err(format!(
                "{kind:?} viewpoint is referenced by publication layout '{}'; remove the layout first",
                layout.name
            ));
        }
    }
    Ok(())
}

/// Apply one typed extended-viewpoint edit against `project`, returning the updated
/// `ViewpointDocument` and the affected viewpoint ID.
pub fn apply(
    project: &Project,
    edit: &ViewpointEdit,
) -> Result<(crate::viewpoints::ViewpointDocument, Option<u64>), String> {
    let mut doc = project.drawings.viewpoints.clone();
    match edit {
        ViewpointEdit::CreateSection { name, spec } => {
            if doc.sections.len() >= MAX_VIEWPOINTS_PER_KIND {
                return Err(format!(
                    "At most {MAX_VIEWPOINTS_PER_KIND} sections are supported"
                ));
            }
            let name = validate_name(name, "Section")?;
            spec.validate()?;
            let id = next_viewpoint_id(project);
            doc.sections.push(SectionViewpoint {
                id,
                name,
                spec: spec.clone(),
            });
            Ok((doc, Some(id)))
        }
        ViewpointEdit::UpdateSection {
            id,
            expected_name,
            name,
            spec,
        } => {
            let name = validate_name(name, "Section")?;
            spec.validate()?;
            let item = doc
                .sections
                .iter_mut()
                .find(|s| s.id == *id)
                .ok_or("Section not found")?;
            if item.name != *expected_name {
                return Err("Section expected_name mismatch".into());
            }
            item.name = name;
            item.spec = spec.clone();
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::RemoveSection { id, expected_name } => {
            let idx = doc
                .sections
                .iter()
                .position(|s| s.id == *id)
                .ok_or("Section not found")?;
            if doc.sections[idx].name != *expected_name {
                return Err("Section expected_name mismatch".into());
            }
            publication_layout_reference(
                project,
                crate::publication::LayoutViewpointKind::Section,
                *id,
                None,
            )?;
            doc.sections.remove(idx);
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::CreateElevation { name, spec } => {
            if doc.elevations.len() >= MAX_VIEWPOINTS_PER_KIND {
                return Err(format!(
                    "At most {MAX_VIEWPOINTS_PER_KIND} elevations are supported"
                ));
            }
            let name = validate_name(name, "Elevation")?;
            spec.validate()?;
            let id = next_viewpoint_id(project);
            doc.elevations.push(ElevationViewpoint {
                id,
                name,
                spec: spec.clone(),
            });
            Ok((doc, Some(id)))
        }
        ViewpointEdit::UpdateElevation {
            id,
            expected_name,
            name,
            spec,
        } => {
            let name = validate_name(name, "Elevation")?;
            spec.validate()?;
            let item = doc
                .elevations
                .iter_mut()
                .find(|s| s.id == *id)
                .ok_or("Elevation not found")?;
            if item.name != *expected_name {
                return Err("Elevation expected_name mismatch".into());
            }
            item.name = name;
            item.spec = spec.clone();
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::RemoveElevation { id, expected_name } => {
            let idx = doc
                .elevations
                .iter()
                .position(|s| s.id == *id)
                .ok_or("Elevation not found")?;
            if doc.elevations[idx].name != *expected_name {
                return Err("Elevation expected_name mismatch".into());
            }
            publication_layout_reference(
                project,
                crate::publication::LayoutViewpointKind::Elevation,
                *id,
                None,
            )?;
            doc.elevations.remove(idx);
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::CreateInteriorElevation { name, spec } => {
            if doc.interior_elevations.len() >= MAX_VIEWPOINTS_PER_KIND {
                return Err(format!(
                    "At most {MAX_VIEWPOINTS_PER_KIND} interior elevation groups are supported"
                ));
            }
            let name = validate_name(name, "Interior Elevation")?;
            spec.validate()?;
            let mut next_id = next_viewpoint_id(project);
            let group_id = next_id;
            next_id += 1;
            let mut markers = Vec::with_capacity(spec.markers.len());
            for m in &spec.markers {
                let mname = m.validate()?;
                markers.push(InteriorElevationMarker {
                    id: next_id,
                    name: mname,
                    start: m.start,
                    end: m.end,
                    look_side: m.look_side,
                    depth_m: m.depth_m,
                    z_min_m: m.z_min_m,
                    z_max_m: m.z_max_m,
                    scale: m.scale,
                });
                next_id += 1;
            }
            doc.interior_elevations.push(InteriorElevationGroup {
                id: group_id,
                name,
                markers,
            });
            Ok((doc, Some(group_id)))
        }
        ViewpointEdit::UpdateInteriorElevation {
            id,
            expected_name,
            name,
            spec,
        } => {
            let name = validate_name(name, "Interior Elevation")?;
            spec.validate()?;
            let mut next_id = next_viewpoint_id(project);
            let group = doc
                .interior_elevations
                .iter_mut()
                .find(|g| g.id == *id)
                .ok_or("Interior Elevation group not found")?;
            if group.name != *expected_name {
                return Err("Interior Elevation expected_name mismatch".into());
            }
            let existing_ids: Vec<u64> = group.markers.iter().map(|m| m.id).collect();
            let mut markers = Vec::with_capacity(spec.markers.len());
            for (idx, m) in spec.markers.iter().enumerate() {
                let mname = m.validate()?;
                let mid = existing_ids.get(idx).copied().unwrap_or_else(|| {
                    let allocated = next_id;
                    next_id += 1;
                    allocated
                });
                markers.push(InteriorElevationMarker {
                    id: mid,
                    name: mname,
                    start: m.start,
                    end: m.end,
                    look_side: m.look_side,
                    depth_m: m.depth_m,
                    z_min_m: m.z_min_m,
                    z_max_m: m.z_max_m,
                    scale: m.scale,
                });
            }
            group.name = name;
            let retained: Vec<u64> = markers.iter().map(|m| m.id).collect();
            for old_id in &existing_ids {
                if !retained.contains(old_id) {
                    publication_layout_reference(
                        project,
                        crate::publication::LayoutViewpointKind::InteriorElevation,
                        *id,
                        Some(*old_id),
                    )?;
                }
            }
            group.markers = markers;
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::RemoveInteriorElevation { id, expected_name } => {
            let idx = doc
                .interior_elevations
                .iter()
                .position(|g| g.id == *id)
                .ok_or("Interior Elevation group not found")?;
            if doc.interior_elevations[idx].name != *expected_name {
                return Err("Interior Elevation expected_name mismatch".into());
            }
            publication_layout_reference(
                project,
                crate::publication::LayoutViewpointKind::InteriorElevation,
                *id,
                None,
            )?;
            doc.interior_elevations.remove(idx);
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::CreateDetail { name, mode } => {
            if doc.details.len() >= MAX_VIEWPOINTS_PER_KIND {
                return Err(format!(
                    "At most {MAX_VIEWPOINTS_PER_KIND} details are supported"
                ));
            }
            let name = validate_name(name, "Detail")?;
            mode.validate(project)?;
            let id = next_viewpoint_id(project);
            doc.details.push(DetailViewpoint {
                id,
                name,
                mode: mode.clone(),
            });
            Ok((doc, Some(id)))
        }
        ViewpointEdit::UpdateDetail {
            id,
            expected_name,
            name,
            mode,
        } => {
            let name = validate_name(name, "Detail")?;
            mode.validate(project)?;
            let item = doc
                .details
                .iter_mut()
                .find(|d| d.id == *id)
                .ok_or("Detail not found")?;
            if item.name != *expected_name {
                return Err("Detail expected_name mismatch".into());
            }
            item.name = name;
            item.mode = mode.clone();
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::RemoveDetail { id, expected_name } => {
            let idx = doc
                .details
                .iter()
                .position(|d| d.id == *id)
                .ok_or("Detail not found")?;
            if doc.details[idx].name != *expected_name {
                return Err("Detail expected_name mismatch".into());
            }
            publication_layout_reference(
                project,
                crate::publication::LayoutViewpointKind::Detail,
                *id,
                None,
            )?;
            doc.details.remove(idx);
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::CreateDocument3d { name, spec } => {
            if doc.documents_3d.len() >= MAX_VIEWPOINTS_PER_KIND {
                return Err(format!(
                    "At most {MAX_VIEWPOINTS_PER_KIND} 3D Documents are supported"
                ));
            }
            let name = validate_name(name, "3D Document")?;
            spec.validate()?;
            let id = next_viewpoint_id(project);
            doc.documents_3d.push(Document3dViewpoint {
                id,
                name,
                spec: spec.clone(),
            });
            Ok((doc, Some(id)))
        }
        ViewpointEdit::UpdateDocument3d {
            id,
            expected_name,
            name,
            spec,
        } => {
            let name = validate_name(name, "3D Document")?;
            spec.validate()?;
            let item = doc
                .documents_3d
                .iter_mut()
                .find(|d| d.id == *id)
                .ok_or("3D Document not found")?;
            if item.name != *expected_name {
                return Err("3D Document expected_name mismatch".into());
            }
            item.name = name;
            item.spec = spec.clone();
            Ok((doc, Some(*id)))
        }
        ViewpointEdit::RemoveDocument3d { id, expected_name } => {
            let idx = doc
                .documents_3d
                .iter()
                .position(|d| d.id == *id)
                .ok_or("3D Document not found")?;
            if doc.documents_3d[idx].name != *expected_name {
                return Err("3D Document expected_name mismatch".into());
            }
            publication_layout_reference(
                project,
                crate::publication::LayoutViewpointKind::Document3d,
                *id,
                None,
            )?;
            doc.documents_3d.remove(idx);
            Ok((doc, Some(*id)))
        }
    }
}

pub fn query_all(
    project: &Project,
    include_projections: bool,
) -> Result<serde_json::Value, String> {
    let vp = &project.drawings.viewpoints;
    let sections: Vec<serde_json::Value> = vp
        .sections
        .iter()
        .map(|s| {
            let mut obj = serde_json::json!({ "id": s.id, "name": s.name, "spec": s.spec });
            if include_projections {
                if let Ok(proj) = derive_section(project, s) {
                    obj["derived"] = serde_json::to_value(proj).unwrap_or_default();
                }
            }
            obj
        })
        .collect();
    let elevations: Vec<serde_json::Value> = vp
        .elevations
        .iter()
        .map(|e| {
            let mut obj = serde_json::json!({ "id": e.id, "name": e.name, "spec": e.spec });
            if include_projections {
                if let Ok(proj) = derive_elevation(project, e) {
                    obj["derived"] = serde_json::to_value(proj).unwrap_or_default();
                }
            }
            obj
        })
        .collect();
    let interior_elevations: Vec<serde_json::Value> = vp
        .interior_elevations
        .iter()
        .map(|g| {
            let markers: Vec<serde_json::Value> = g
                .markers
                .iter()
                .map(|m| {
                    let mut mobj = serde_json::to_value(m).unwrap_or_default();
                    if include_projections {
                        if let Ok(proj) = derive_interior_elevation_marker(project, m) {
                            mobj["derived"] = serde_json::to_value(proj).unwrap_or_default();
                        }
                    }
                    mobj
                })
                .collect();
            serde_json::json!({ "id": g.id, "name": g.name, "markers": markers })
        })
        .collect();
    let details: Vec<serde_json::Value> = vp
        .details
        .iter()
        .map(|d| {
            let mut obj = serde_json::json!({ "id": d.id, "name": d.name, "mode": d.mode });
            if include_projections {
                if let Ok(snap) = derive_detail(project, d) {
                    obj["derived"] = serde_json::to_value(snap).unwrap_or_default();
                }
            }
            obj
        })
        .collect();
    let documents_3d: Vec<serde_json::Value> = vp
        .documents_3d
        .iter()
        .map(|d3| {
            let mut obj = serde_json::json!({ "id": d3.id, "name": d3.name, "spec": d3.spec });
            if include_projections {
                if let Ok(proj) = derive_document_3d(project, d3) {
                    obj["derived"] = serde_json::to_value(proj).unwrap_or_default();
                }
            }
            obj
        })
        .collect();
    Ok(serde_json::json!({
        "sections": sections,
        "elevations": elevations,
        "interior_elevations": interior_elevations,
        "details": details,
        "documents_3d": documents_3d,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Shape};

    #[test]
    fn section_and_elevation_derive_real_world_z_cut_and_background_edges() {
        let mut p = Project::default();
        p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(6., 0.),
                thickness: 0.3,
                height: 3.2,
            },
        );
        // Section slicing across the wall at x=3, looking +X (baseline (3,-2)->(3,2), right side = +X)
        let sec = SectionViewpoint {
            id: 1,
            name: "S-01".into(),
            spec: SectionSpec {
                start: Point::new(3., -2.),
                end: Point::new(3., 2.),
                look_side: LookSide::Right,
                depth_m: 5.,
                z_min_m: -0.5,
                z_max_m: 5.,
                scale: 100.,
            },
        };
        let sproj = derive_section(&p, &sec).unwrap();
        assert!(sproj.hidden_line_removal);
        assert!(
            sproj.cut_edge_count > 0,
            "Section must produce real cut edges"
        );
        assert!(
            !sproj.cut_fills.is_empty(),
            "Section must produce closed cut fills from the real cap"
        );
        let bounds = sproj.bounds_2d.unwrap();
        assert!((bounds[0][1] - 0.0).abs() < 1e-4, "Z min should be ~0");
        assert!((bounds[1][1] - 3.2).abs() < 1e-4, "Z max should be ~3.2");

        // Elevation viewing the wall from south (y=-3, looking +Y)
        let elev = ElevationViewpoint {
            id: 2,
            name: "E-South".into(),
            spec: ElevationSpec {
                start: Point::new(-1., -3.),
                end: Point::new(7., -3.),
                look_side: LookSide::Left,
                depth_m: 10.,
                z_min_m: -0.5,
                z_max_m: 5.,
                scale: 100.,
            },
        };
        let eproj = derive_elevation(&p, &elev).unwrap();
        assert_eq!(eproj.cut_edge_count, 0);
        assert!(eproj.background_edge_count > 0);
        let ebounds = eproj.bounds_2d.unwrap();
        assert!((ebounds[1][1] - 3.2).abs() < 1e-4);

        // 3D Document orthographic projection
        let doc3d = Document3dViewpoint {
            id: 3,
            name: "3D-Iso".into(),
            spec: Document3dSpec::default(),
        };
        let d3proj = derive_document_3d(&p, &doc3d).unwrap();
        assert!(d3proj.background_edge_count > 0);
    }
}
