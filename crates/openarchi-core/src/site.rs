//! Declared site reference. Mathematical consistency is separate from source approval.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteEvidence {
    pub source_sha256: String,
    pub locator: String,
    pub note: String,
}
impl SiteEvidence {
    pub fn validate(&self) -> Result<(), String> {
        if !crate::storage::valid_document_identity(&self.source_sha256)
            || self.locator.trim().is_empty()
            || self.locator.len() > 1024
            || self.note.len() > 4096
        {
            return Err("Site values require a source SHA256 and locator; locator/note limits are 1024/4096 bytes".into());
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HorizontalReference {
    pub crs: String,
    pub origin_east_north_m: [f64; 2],
    /// Counterclockwise rotation of model XY into projected east/north axes.
    pub model_to_grid_ccw_deg: f64,
    pub evidence: SiteEvidence,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TrueNorth {
    pub clockwise_from_model_y_deg: f64,
    pub evidence: SiteEvidence,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerticalReference {
    pub datum: String,
    pub model_zero_elevation_m: f64,
    pub evidence: SiteEvidence,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CoordinateControl {
    pub model_xy_m: [f64; 2],
    pub reference_east_north_m: [f64; 2],
    pub evidence: SiteEvidence,
}
fn version() -> u32 {
    1
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terrain: Option<terrain::Terrain>,
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<boundary::SiteBoundary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_region: Option<boundary::SiteBoundary>,
    pub horizontal: Option<HorizontalReference>,
    pub true_north: Option<TrueNorth>,
    pub vertical: Option<VerticalReference>,
    pub controls: Vec<CoordinateControl>,
    pub control_tolerance_m: Option<f64>,
}
impl Default for SiteContext {
    fn default() -> Self {
        Self {
            schema_version: version(),
            terrain: None,
            boundary: None,
            control_region: None,
            horizontal: None,
            true_north: None,
            vertical: None,
            controls: vec![],
            control_tolerance_m: None,
        }
    }
}
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ControlCheck {
    Insufficient {
        reason: String,
    },
    Measured {
        residuals_m: Vec<f64>,
        max_residual_m: f64,
        tolerance_m: f64,
        consistent: bool,
    },
}
fn finite(values: &[f64], limit: f64) -> bool {
    values.iter().all(|v| v.is_finite() && v.abs() <= limit)
}
fn projected_xy(h: &HorizontalReference, model: [f64; 2]) -> Result<[f64; 2], String> {
    let (s, c) = h.model_to_grid_ccw_deg.to_radians().sin_cos();
    let result = [
        h.origin_east_north_m[0] + c * model[0] - s * model[1],
        h.origin_east_north_m[1] + s * model[0] + c * model[1],
    ];
    if !finite(&result, 1e9) {
        return Err("Invalid projected coordinates".into());
    }
    Ok(result)
}
impl SiteContext {
    pub fn is_unknown(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != 1 {
            return Err("Unsupported site context schema".into());
        }
        if let Some(terrain) = &self.terrain {
            terrain.validate()?;
        }
        if let Some(boundary) = &self.boundary {
            boundary.validate()?;
        }
        if let Some(region) = &self.control_region {
            region.validate()?;
            if self
                .boundary
                .as_ref()
                .is_some_and(|b| b.element_id == region.element_id)
            {
                return Err("Site and control references must use distinct polylines".into());
            }
        }
        if self.controls.len() > 1000 {
            return Err("Site control count exceeds 1000".into());
        }
        if let Some(h) = &self.horizontal {
            h.evidence.validate()?;
            if h.crs.trim().is_empty()
                || h.crs.len() > 256
                || !finite(&h.origin_east_north_m, 1e9)
                || !finite(&[h.model_to_grid_ccw_deg], 360.)
            {
                return Err(
                    "Invalid projected reference; metres and an explicit CRS are required".into(),
                );
            }
        }
        if let Some(n) = &self.true_north {
            n.evidence.validate()?;
            if !finite(&[n.clockwise_from_model_y_deg], 360.) {
                return Err("Invalid true north angle".into());
            }
        }
        if let Some(v) = &self.vertical {
            v.evidence.validate()?;
            if v.datum.trim().is_empty()
                || v.datum.len() > 256
                || !finite(&[v.model_zero_elevation_m], 1e5)
            {
                return Err("Invalid vertical datum or elevation".into());
            }
        }
        if self
            .control_tolerance_m
            .is_some_and(|t| !t.is_finite() || t <= 0. || t > 1000.)
        {
            return Err("Control tolerance must be positive and within 1000 metres".into());
        }
        for (i, c) in self.controls.iter().enumerate() {
            c.evidence.validate()?;
            if !finite(&c.model_xy_m, 1e6) || !finite(&c.reference_east_north_m, 1e9) {
                return Err("Invalid site control coordinates".into());
            }
            if self.controls[..i]
                .iter()
                .any(|p| p.model_xy_m == c.model_xy_m)
            {
                return Err("Duplicate model control point".into());
            }
        }
        Ok(())
    }
    pub fn to_reference_xy(&self, model: [f64; 2]) -> Result<[f64; 2], String> {
        self.validate()?;
        if !finite(&model, 1e6) {
            return Err("Invalid model coordinates".into());
        }
        let h = self
            .horizontal
            .as_ref()
            .ok_or("Projected reference is unknown")?;
        projected_xy(h, model)
    }
    pub fn from_reference_xy(&self, reference: [f64; 2]) -> Result<[f64; 2], String> {
        self.validate()?;
        if !finite(&reference, 1e9) {
            return Err("Invalid projected coordinates".into());
        }
        let h = self
            .horizontal
            .as_ref()
            .ok_or("Projected reference is unknown")?;
        let (s, c) = h.model_to_grid_ccw_deg.to_radians().sin_cos();
        let x = reference[0] - h.origin_east_north_m[0];
        let y = reference[1] - h.origin_east_north_m[1];
        let result = [c * x + s * y, -s * x + c * y];
        if !finite(&result, 1e6) {
            return Err("Projected point exceeds model coordinate range".into());
        }
        Ok(result)
    }
    pub fn reference_elevation(&self, model_z_m: f64) -> Result<f64, String> {
        self.validate()?;
        if !finite(&[model_z_m], 1e5) {
            return Err("Invalid model elevation".into());
        }
        Ok(self
            .vertical
            .as_ref()
            .ok_or("Vertical reference is unknown")?
            .model_zero_elevation_m
            + model_z_m)
    }
    pub fn true_north_vector(&self) -> Result<[f64; 2], String> {
        self.validate()?;
        let n = self.true_north.as_ref().ok_or("True north is unknown")?;
        let (s, c) = n.clockwise_from_model_y_deg.to_radians().sin_cos();
        Ok([s, c])
    }
    pub fn control_check(&self) -> Result<ControlCheck, String> {
        self.validate()?;
        if self.horizontal.is_none()
            || self.controls.len() < 2
            || self.control_tolerance_m.is_none()
        {
            return Ok(ControlCheck::Insufficient {
                reason:
                    "Provide a projected reference, two distinct controls and an explicit tolerance"
                        .into(),
            });
        }
        let residuals = self
            .controls
            .iter()
            .map(|p| {
                let h = self.horizontal.as_ref().unwrap();
                let actual = projected_xy(h, p.model_xy_m)?;
                Ok((actual[0] - p.reference_east_north_m[0])
                    .hypot(actual[1] - p.reference_east_north_m[1]))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let max = residuals.iter().copied().fold(0f64, f64::max);
        let tolerance = self.control_tolerance_m.unwrap();
        Ok(ControlCheck::Measured {
            residuals_m: residuals,
            max_residual_m: max,
            tolerance_m: tolerance,
            consistent: max <= tolerance,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LengthUnit {
    Inch,
    Foot,
    Millimetre,
    Centimetre,
    Metre,
}
impl LengthUnit {
    pub const ALL: [Self; 5] = [
        Self::Inch,
        Self::Foot,
        Self::Millimetre,
        Self::Centimetre,
        Self::Metre,
    ];
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Inch => "in",
            Self::Foot => "ft",
            Self::Millimetre => "mm",
            Self::Centimetre => "cm",
            Self::Metre => "m",
        }
    }
    pub fn metres(self) -> f64 {
        match self {
            Self::Inch => 0.0254,
            Self::Foot => 0.3048,
            Self::Millimetre => 0.001,
            Self::Centimetre => 0.01,
            Self::Metre => 1.0,
        }
    }
}

pub mod boundary;
pub mod terrain;

// ---------------------------------------------------------------------------
// Lightweight declarative site constraints contract (v0.6.0 / DesignIntent).
// ---------------------------------------------------------------------------

pub const SITE_CONSTRAINTS_NON_APPROVAL_NOTICE: &str = "Declared site constraints and derived buildable envelopes are design inputs, not a statutory survey or legal approval verdict.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceCredibility {
    VerifiedSurvey,
    CitedRegulation,
    DesignAssumption,
    #[default]
    Unknown,
}

impl SourceCredibility {
    pub fn label(self) -> &'static str {
        match self {
            Self::VerifiedSurvey => "verified_survey",
            Self::CitedRegulation => "cited_regulation",
            Self::DesignAssumption => "design_assumption",
            Self::Unknown => "unknown",
        }
    }

    pub fn is_unverified(self) -> bool {
        matches!(self, Self::DesignAssumption | Self::Unknown)
    }

    fn rank(self) -> u8 {
        match self {
            Self::VerifiedSurvey => 0,
            Self::CitedRegulation => 1,
            Self::DesignAssumption => 2,
            Self::Unknown => 3,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintSource {
    #[serde(default)]
    pub credibility: SourceCredibility,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl ConstraintSource {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(r) = &self.source_ref
            && (r.len() > 512 || r.contains('\0'))
        {
            return Err("Constraint source_ref exceeds 512 bytes or contains NUL".into());
        }
        if let Some(n) = &self.note
            && (n.len() > 2048 || n.contains('\0'))
        {
            return Err("Constraint note exceeds 2048 bytes or contains NUL".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EdgeRole {
    Road,
    Landscape,
    Neighbor,
    Greenbelt,
    Alley,
    #[default]
    General,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EdgeSetback {
    pub edge_index: usize,
    pub distance_m: f64,
    #[serde(default)]
    pub role: EdgeRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ConstraintSource>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteZoningLimits {
    pub max_height_m: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_far: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_coverage: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ConstraintSource>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SiteConstraints {
    pub plot_polygon: Vec<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub north_angle_deg: Option<f64>,
    #[serde(default)]
    pub setbacks: Vec<EdgeSetback>,
    pub zoning_limits: SiteZoningLimits,
    pub source: ConstraintSource,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SiteCredibilitySummary {
    pub overall: SourceCredibility,
    pub verified_count: usize,
    pub cited_count: usize,
    pub assumption_count: usize,
    pub unknown_count: usize,
    pub contains_unverified_assumptions: bool,
    pub notice: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BuildableEnvelope {
    pub plot_area_m2: f64,
    pub buildable_footprint: Vec<[f64; 2]>,
    pub buildable_area_m2: f64,
    pub plot_width_m: f64,
    pub plot_depth_m: f64,
    pub effective_setbacks_m: Vec<f64>,
    pub credibility_summary: SiteCredibilitySummary,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SiteConstraintError {
    pub code: &'static str,
    pub message: String,
    pub constraint: String,
    pub measured: Option<String>,
    pub limit: Option<String>,
    pub suggested_fix: String,
}

fn round3_site(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn signed_area_2d(ring: &[[f64; 2]]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[(i + 1) % ring.len()];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

fn plot_bbox(ring: &[[f64; 2]]) -> [f64; 4] {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in ring {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    [min_x, min_y, max_x, max_y]
}

fn is_convex_ring(ring: &[[f64; 2]], winding: f64) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let prev = ring[(i + n - 1) % n];
        let curr = ring[i];
        let next = ring[(i + 1) % n];
        let ax = curr[0] - prev[0];
        let ay = curr[1] - prev[1];
        let bx = next[0] - curr[0];
        let by = next[1] - curr[1];
        let cross = (ax * by - ay * bx) * winding;
        if cross < -1e-9 {
            return false;
        }
    }
    true
}

fn clip_polygon_half_plane(
    poly: &[[f64; 2]],
    origin: [f64; 2],
    inward_normal: [f64; 2],
) -> Vec<[f64; 2]> {
    if poly.is_empty() {
        return Vec::new();
    }
    let eps = -1e-9;
    let dist =
        |p: [f64; 2]| (p[0] - origin[0]) * inward_normal[0] + (p[1] - origin[1]) * inward_normal[1];
    let mut out = Vec::with_capacity(poly.len() + 1);
    let n = poly.len();
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let da = dist(a);
        let db = dist(b);
        let a_in = da >= eps;
        let b_in = db >= eps;
        if a_in {
            out.push(a);
        }
        if a_in != b_in {
            let denom = da - db;
            if denom.abs() > 1e-12 {
                let t = (da / denom).clamp(0.0, 1.0);
                out.push([a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])]);
            }
        }
    }
    // Deduplicate consecutive near-identical vertices
    let mut cleaned: Vec<[f64; 2]> = Vec::with_capacity(out.len());
    for p in out {
        if cleaned
            .last()
            .is_none_or(|prev| (p[0] - prev[0]).hypot(p[1] - prev[1]) > 1e-7)
        {
            cleaned.push(p);
        }
    }
    if cleaned.len() >= 2 {
        let first = cleaned[0];
        let last = *cleaned.last().unwrap();
        if (first[0] - last[0]).hypot(first[1] - last[1]) <= 1e-7 {
            cleaned.pop();
        }
    }
    cleaned
}

fn intersect_lines(p1: [f64; 2], d1: [f64; 2], p2: [f64; 2], d2: [f64; 2]) -> Option<[f64; 2]> {
    let cross = d1[0] * d2[1] - d1[1] * d2[0];
    if cross.abs() <= 1e-12 {
        return None;
    }
    let dx = p2[0] - p1[0];
    let dy = p2[1] - p1[1];
    let t = (dx * d2[1] - dy * d2[0]) / cross;
    let pt = [p1[0] + t * d1[0], p1[1] + t * d1[1]];
    (pt[0].is_finite() && pt[1].is_finite()).then_some(pt)
}

fn point_to_segment_dist_2d(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let vx = b[0] - a[0];
    let vy = b[1] - a[1];
    let len2 = vx * vx + vy * vy;
    if len2 <= 1e-12 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * vx + (p[1] - a[1]) * vy) / len2).clamp(0.0, 1.0);
    (p[0] - (a[0] + t * vx)).hypot(p[1] - (a[1] + t * vy))
}

fn point_to_polygon_edge_dist(pt: [f64; 2], poly: &[[f64; 2]]) -> f64 {
    let mut best = f64::INFINITY;
    for i in 0..poly.len() {
        best = best.min(point_to_segment_dist_2d(
            pt,
            poly[i],
            poly[(i + 1) % poly.len()],
        ));
    }
    best
}

/// Ray-casting point-in-polygon check with boundary distance tolerance `tol`.
pub fn point_inside_or_on_polygon(pt: [f64; 2], poly: &[[f64; 2]], tol: f64) -> bool {
    if poly.len() < 3 || !pt[0].is_finite() || !pt[1].is_finite() {
        return false;
    }
    if point_to_polygon_edge_dist(pt, poly) <= tol {
        return true;
    }
    let mut inside = false;
    let n = poly.len();
    let mut j = n - 1;
    for i in 0..n {
        let xi = poly[i][0];
        let yi = poly[i][1];
        let xj = poly[j][0];
        let yj = poly[j][1];
        let intersects =
            ((yi > pt[1]) != (yj > pt[1])) && (pt[0] < (xj - xi) * (pt[1] - yi) / (yj - yi) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Maximum Euclidean distance of any point strictly outside `poly`.
/// Returns `0.0` when every point lies inside or within `1e-9` of the boundary.
pub fn max_outside_distance(points: &[[f64; 2]], poly: &[[f64; 2]]) -> f64 {
    if poly.len() < 3 {
        return f64::INFINITY;
    }
    let mut max_d = 0.0_f64;
    for &p in points {
        if !point_inside_or_on_polygon(p, poly, 1e-9) {
            max_d = max_d.max(point_to_polygon_edge_dist(p, poly));
        }
    }
    max_d
}

impl SiteConstraints {
    /// Returns the plot vertices without a duplicate closing point.
    pub fn normalized_plot_ring(&self) -> Result<Vec<[f64; 2]>, SiteConstraintError> {
        let mut ring = self.plot_polygon.clone();
        if ring.len() >= 2 {
            let first = ring[0];
            let last = *ring.last().unwrap();
            if (first[0] - last[0]).hypot(first[1] - last[1]) <= 1e-9 {
                ring.pop();
            }
        }
        if ring.len() < 3 || ring.len() > 256 {
            return Err(SiteConstraintError {
                code: "SITE_PLOT_INVALID",
                message: format!(
                    "plot_polygon must have 3..=256 unique vertices (got {})",
                    ring.len()
                ),
                constraint: "3 <= plot_polygon.len() <= 256".into(),
                measured: Some(ring.len().to_string()),
                limit: Some("3..=256".into()),
                suggested_fix: "Provide a closed simple 2D polygon with at least 3 vertices".into(),
            });
        }
        if ring.iter().any(|p| !finite(p, 1e6)) {
            return Err(SiteConstraintError {
                code: "SITE_PLOT_INVALID",
                message: "plot_polygon contains non-finite or out-of-range coordinates".into(),
                constraint: "finite coordinates within [-1e6, 1e6] m".into(),
                measured: None,
                limit: Some("abs(coord) <= 1e6".into()),
                suggested_fix: "Check plot_polygon coordinates in metres".into(),
            });
        }
        let pts: Vec<crate::model::Point> = ring
            .iter()
            .map(|p| crate::model::Point::new(p[0], p[1]))
            .collect();
        crate::slab_geometry::validate(&pts).map_err(|e| SiteConstraintError {
            code: "SITE_PLOT_INVALID",
            message: format!("Invalid plot_polygon: {e}"),
            constraint: "simple non-self-intersecting 2D polygon".into(),
            measured: None,
            limit: None,
            suggested_fix:
                "Order vertices sequentially around the perimeter with no crossing edges".into(),
        })?;
        let area = signed_area_2d(&ring).abs();
        if !area.is_finite() || area <= 1e-4 {
            return Err(SiteConstraintError {
                code: "SITE_PLOT_INVALID",
                message: format!("plot_polygon area {area:.4}m2 must be > 0"),
                constraint: "plot_area_m2 > 1e-4".into(),
                measured: Some(format!("{area:.4}m2")),
                limit: Some("> 0.0001m2".into()),
                suggested_fix:
                    "Ensure plot_polygon vertices are non-collinear and enclose positive area"
                        .into(),
            });
        }
        Ok(ring)
    }

    pub fn plot_area_m2(&self) -> f64 {
        self.normalized_plot_ring()
            .map(|ring| signed_area_2d(&ring).abs())
            .unwrap_or(0.0)
    }

    pub fn credibility_summary(&self) -> SiteCredibilitySummary {
        let mut verified_count = 0usize;
        let mut cited_count = 0usize;
        let mut assumption_count = 0usize;
        let mut unknown_count = 0usize;
        let mut overall = self.source.credibility;
        let mut tally = |c: SourceCredibility| {
            match c {
                SourceCredibility::VerifiedSurvey => verified_count += 1,
                SourceCredibility::CitedRegulation => cited_count += 1,
                SourceCredibility::DesignAssumption => assumption_count += 1,
                SourceCredibility::Unknown => unknown_count += 1,
            }
            if c.rank() > overall.rank() {
                overall = c;
            }
        };
        tally(self.source.credibility);
        if let Some(src) = &self.zoning_limits.source {
            tally(src.credibility);
        }
        for sb in &self.setbacks {
            if let Some(src) = &sb.source {
                tally(src.credibility);
            }
        }
        SiteCredibilitySummary {
            overall,
            verified_count,
            cited_count,
            assumption_count,
            unknown_count,
            contains_unverified_assumptions: assumption_count > 0 || unknown_count > 0,
            notice: SITE_CONSTRAINTS_NON_APPROVAL_NOTICE.to_owned(),
        }
    }

    /// Derive the buildable footprint polygon analytically by inward edge offsetting.
    pub fn derive_buildable_envelope(&self) -> Result<BuildableEnvelope, SiteConstraintError> {
        let ring = self.normalized_plot_ring()?;
        let n = ring.len();

        self.source.validate().map_err(|e| SiteConstraintError {
            code: "SITE_SOURCE_INVALID",
            message: e,
            constraint: "valid ConstraintSource".into(),
            measured: None,
            limit: None,
            suggested_fix: "Keep source_ref <= 512 bytes and note <= 2048 bytes".into(),
        })?;
        if let Some(src) = &self.zoning_limits.source {
            src.validate().map_err(|e| SiteConstraintError {
                code: "SITE_SOURCE_INVALID",
                message: e,
                constraint: "valid zoning_limits.source".into(),
                measured: None,
                limit: None,
                suggested_fix: "Keep source_ref <= 512 bytes and note <= 2048 bytes".into(),
            })?;
        }
        if let Some(angle) = self.north_angle_deg
            && (!angle.is_finite() || !(-360.0..=360.0).contains(&angle))
        {
            return Err(SiteConstraintError {
                code: "SITE_NORTH_ANGLE_INVALID",
                message: format!("north_angle_deg={angle} must be within -360..=360"),
                constraint: "-360 <= north_angle_deg <= 360".into(),
                measured: Some(format!("{angle}deg")),
                limit: Some("-360..=360deg".into()),
                suggested_fix: "Provide a finite north angle in degrees".into(),
            });
        }
        let max_h = self.zoning_limits.max_height_m;
        if !max_h.is_finite() || max_h <= 0.0 || max_h > 2000.0 {
            return Err(SiteConstraintError {
                code: "SITE_ZONING_INVALID",
                message: format!("max_height_m={max_h} must be in (0, 2000]"),
                constraint: "0 < max_height_m <= 2000".into(),
                measured: Some(format!("{max_h}m")),
                limit: Some("(0, 2000]m".into()),
                suggested_fix: "Provide a positive finite max_height_m in metres".into(),
            });
        }
        if let Some(far) = self.zoning_limits.max_far
            && (!far.is_finite() || far <= 0.0 || far > 100.0)
        {
            return Err(SiteConstraintError {
                code: "SITE_ZONING_INVALID",
                message: format!("max_far={far} must be in (0, 100]"),
                constraint: "0 < max_far <= 100".into(),
                measured: Some(format!("{far}")),
                limit: Some("(0, 100]".into()),
                suggested_fix: "Provide a positive finite max_far".into(),
            });
        }
        if let Some(cov) = self.zoning_limits.max_coverage
            && (!cov.is_finite() || cov <= 0.0 || cov > 1.0)
        {
            return Err(SiteConstraintError {
                code: "SITE_ZONING_INVALID",
                message: format!("max_coverage={cov} must be in (0, 1]"),
                constraint: "0 < max_coverage <= 1".into(),
                measured: Some(format!("{cov}")),
                limit: Some("(0, 1]".into()),
                suggested_fix: "Provide max_coverage as a ratio in (0, 1] (e.g. 0.70)".into(),
            });
        }

        let mut effective_setbacks_m = vec![0.0_f64; n];
        let mut seen_edges = std::collections::BTreeSet::new();
        for sb in &self.setbacks {
            if let Some(src) = &sb.source {
                src.validate().map_err(|e| SiteConstraintError {
                    code: "SITE_SOURCE_INVALID",
                    message: e,
                    constraint: "valid setback.source".into(),
                    measured: None,
                    limit: None,
                    suggested_fix: "Keep source_ref <= 512 bytes and note <= 2048 bytes".into(),
                })?;
            }
            if sb.edge_index >= n {
                return Err(SiteConstraintError {
                    code: "SITE_SETBACK_EDGE_INVALID",
                    message: format!(
                        "setback edge_index={} out of range for {n}-edge plot",
                        sb.edge_index
                    ),
                    constraint: format!("0 <= edge_index < {n}"),
                    measured: Some(sb.edge_index.to_string()),
                    limit: Some(format!("0..{}", n - 1)),
                    suggested_fix: format!("Use an edge_index in 0..={}", n - 1),
                });
            }
            if !seen_edges.insert(sb.edge_index) {
                return Err(SiteConstraintError {
                    code: "SITE_SETBACK_DUPLICATE_EDGE",
                    message: format!("Duplicate setback for edge_index={}", sb.edge_index),
                    constraint: "unique edge_index per setback".into(),
                    measured: Some(sb.edge_index.to_string()),
                    limit: Some("at most one setback per edge".into()),
                    suggested_fix: "Merge duplicate entries for the same edge_index".into(),
                });
            }
            if !sb.distance_m.is_finite() || sb.distance_m < 0.0 || sb.distance_m > 1e4 {
                return Err(SiteConstraintError {
                    code: "SITE_SETBACK_INVALID",
                    message: format!(
                        "setback distance_m={} on edge {} must be in [0, 10000]",
                        sb.distance_m, sb.edge_index
                    ),
                    constraint: "0 <= distance_m <= 10000".into(),
                    measured: Some(format!("{}m", sb.distance_m)),
                    limit: Some("[0, 10000]m".into()),
                    suggested_fix: "Provide a non-negative setback distance in metres".into(),
                });
            }
            effective_setbacks_m[sb.edge_index] = sb.distance_m;
        }

        let signed = signed_area_2d(&ring);
        let winding = if signed >= 0.0 { 1.0 } else { -1.0 };
        let plot_area_m2 = signed.abs();
        let bbox = plot_bbox(&ring);
        let plot_width_m = (bbox[2] - bbox[0]).max(0.0);
        let plot_depth_m = (bbox[3] - bbox[1]).max(0.0);

        let mut dirs: Vec<[f64; 2]> = Vec::with_capacity(n);
        let mut normals: Vec<[f64; 2]> = Vec::with_capacity(n);
        let mut shifted_origins: Vec<[f64; 2]> = Vec::with_capacity(n);
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            let vx = b[0] - a[0];
            let vy = b[1] - a[1];
            let len = vx.hypot(vy);
            if len <= 1e-9 {
                return Err(SiteConstraintError {
                    code: "SITE_PLOT_INVALID",
                    message: format!("plot_polygon edge {i} has zero length"),
                    constraint: "edge length > 1e-9 m".into(),
                    measured: Some(format!("{len:.6}m")),
                    limit: Some("> 0m".into()),
                    suggested_fix: "Remove duplicate adjacent vertices from plot_polygon".into(),
                });
            }
            let d = [vx / len, vy / len];
            let normal = [-d[1] * winding, d[0] * winding];
            let dist = effective_setbacks_m[i];
            dirs.push(d);
            normals.push(normal);
            shifted_origins.push([a[0] + normal[0] * dist, a[1] + normal[1] * dist]);
        }

        let overlap_err = |reason: &str| {
            let sb_list = effective_setbacks_m
                .iter()
                .enumerate()
                .map(|(idx, d)| format!("e{idx}={d:.2}m"))
                .collect::<Vec<_>>()
                .join(", ");
            SiteConstraintError {
                code: "SITE_SETBACK_OVERLAP",
                message: format!(
                    "Setbacks ({sb_list}) collapse or self-intersect the {plot_width_m:.2}m x {plot_depth_m:.2}m plot: {reason}"
                ),
                constraint: "buildable_area_m2 > 0 without self-intersection".into(),
                measured: Some(format!(
                    "plot={plot_width_m:.2}m x {plot_depth_m:.2}m, setbacks=[{sb_list}]"
                )),
                limit: Some("buildable_area_m2 > 0".into()),
                suggested_fix: format!(
                    "Reduce opposing edge setbacks below the plot span ({:.2}m min span) so the buildable footprint has positive area",
                    plot_width_m.min(plot_depth_m)
                ),
            }
        };

        let footprint = if is_convex_ring(&ring, winding) {
            let mut poly = ring.clone();
            for i in 0..n {
                poly = clip_polygon_half_plane(&poly, shifted_origins[i], normals[i]);
                if poly.len() < 3 {
                    return Err(overlap_err("half-plane clipping yielded empty footprint"));
                }
            }
            poly
        } else {
            // Non-convex (e.g. orthogonal L/U-shape): intersect consecutive offset lines.
            let mut poly = Vec::with_capacity(n);
            for i in 0..n {
                let prev = (i + n - 1) % n;
                let pt = match intersect_lines(
                    shifted_origins[prev],
                    dirs[prev],
                    shifted_origins[i],
                    dirs[i],
                ) {
                    Some(p) => p,
                    None => {
                        // Collinear consecutive edges: pick the deeper shifted origin projected.
                        shifted_origins[i]
                    }
                };
                if !point_inside_or_on_polygon(pt, &ring, 1e-6) {
                    return Err(overlap_err("offset vertex escaped plot boundary"));
                }
                poly.push(pt);
            }
            for i in 0..n {
                let a = poly[i];
                let b = poly[(i + 1) % n];
                let dot = (b[0] - a[0]) * dirs[i][0] + (b[1] - a[1]) * dirs[i][1];
                if dot <= 1e-6 {
                    return Err(overlap_err(&format!(
                        "edge {i} reversed or collapsed under setback"
                    )));
                }
            }
            let pts: Vec<crate::model::Point> = poly
                .iter()
                .map(|p| crate::model::Point::new(p[0], p[1]))
                .collect();
            crate::slab_geometry::validate(&pts)
                .map_err(|_| overlap_err("offset polygon self-intersects"))?;
            poly
        };

        let buildable_area_m2 = signed_area_2d(&footprint).abs();
        if footprint.len() < 3 || !buildable_area_m2.is_finite() || buildable_area_m2 <= 1e-4 {
            return Err(overlap_err(&format!(
                "buildable_area_m2={buildable_area_m2:.4} <= 0"
            )));
        }

        let buildable_footprint: Vec<[f64; 2]> = footprint
            .into_iter()
            .map(|p| [round3_site(p[0]), round3_site(p[1])])
            .collect();
        let buildable_area_m2 = round3_site(signed_area_2d(&buildable_footprint).abs());

        Ok(BuildableEnvelope {
            plot_area_m2: round3_site(plot_area_m2),
            buildable_footprint,
            buildable_area_m2,
            plot_width_m: round3_site(plot_width_m),
            plot_depth_m: round3_site(plot_depth_m),
            effective_setbacks_m,
            credibility_summary: self.credibility_summary(),
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        self.derive_buildable_envelope()
            .map(|_| ())
            .map_err(|e| e.message)
    }
}

#[cfg(test)]
mod site_constraints_tests {
    use super::*;

    fn rect_constraints(w: f64, h: f64, setbacks: Vec<EdgeSetback>) -> SiteConstraints {
        SiteConstraints {
            plot_polygon: vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]],
            north_angle_deg: Some(0.0),
            setbacks,
            zoning_limits: SiteZoningLimits {
                max_height_m: 10.0,
                max_far: Some(1.5),
                max_coverage: Some(0.6),
                source: None,
            },
            source: ConstraintSource {
                credibility: SourceCredibility::VerifiedSurvey,
                source_ref: Some("survey-2026".into()),
                note: None,
            },
        }
    }

    #[test]
    fn convex_setbacks_derive_exact_buildable_envelope() {
        let sc = rect_constraints(
            15.0,
            20.0,
            vec![
                EdgeSetback {
                    edge_index: 0,
                    distance_m: 4.0,
                    role: EdgeRole::Road,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 1,
                    distance_m: 2.0,
                    role: EdgeRole::Neighbor,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 2,
                    distance_m: 2.0,
                    role: EdgeRole::Landscape,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 3,
                    distance_m: 2.0,
                    role: EdgeRole::Neighbor,
                    source: None,
                },
            ],
        );
        let env = sc.derive_buildable_envelope().unwrap();
        assert!((env.plot_area_m2 - 300.0).abs() < 1e-6);
        assert!((env.buildable_area_m2 - 154.0).abs() < 1e-6);
        assert_eq!(env.plot_width_m, 15.0);
        assert_eq!(env.plot_depth_m, 20.0);
        assert!(!env.credibility_summary.contains_unverified_assumptions);
        assert!(env.credibility_summary.notice.contains("not a statutory"));
    }

    #[test]
    fn orthogonal_l_shape_setback_derives_valid_footprint() {
        // L-shape 20x20 missing top-right 10x10 quadrant; inset 1m all around.
        let sc = SiteConstraints {
            plot_polygon: vec![
                [0.0, 0.0],
                [20.0, 0.0],
                [20.0, 10.0],
                [10.0, 10.0],
                [10.0, 20.0],
                [0.0, 20.0],
            ],
            north_angle_deg: None,
            setbacks: (0..6)
                .map(|edge_index| EdgeSetback {
                    edge_index,
                    distance_m: 1.0,
                    role: EdgeRole::General,
                    source: None,
                })
                .collect(),
            zoning_limits: SiteZoningLimits {
                max_height_m: 9.0,
                max_far: None,
                max_coverage: None,
                source: None,
            },
            source: ConstraintSource {
                credibility: SourceCredibility::DesignAssumption,
                source_ref: None,
                note: Some("concept test".into()),
            },
        };
        let env = sc.derive_buildable_envelope().unwrap();
        // Original area 300; inset L-shape has bottom 18x8=144 + top 8x10=80 = 224.
        assert!((env.plot_area_m2 - 300.0).abs() < 1e-6);
        assert!((env.buildable_area_m2 - 224.0).abs() < 1e-6);
        assert!(env.credibility_summary.contains_unverified_assumptions);
    }

    #[test]
    fn collapsed_setbacks_return_steering_error_with_measured_values() {
        let sc = rect_constraints(
            10.0,
            10.0,
            vec![
                EdgeSetback {
                    edge_index: 0,
                    distance_m: 6.0,
                    role: EdgeRole::Road,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 2,
                    distance_m: 5.0,
                    role: EdgeRole::Landscape,
                    source: None,
                },
            ],
        );
        let err = sc.derive_buildable_envelope().unwrap_err();
        assert_eq!(err.code, "SITE_SETBACK_OVERLAP");
        let measured = err.measured.unwrap();
        assert!(measured.contains("10.00m x 10.00m"), "{measured}");
        assert!(measured.contains("e0=6.00m"), "{measured}");
        assert!(measured.contains("e2=5.00m"), "{measured}");
        assert!(!err.suggested_fix.is_empty());
    }
}
