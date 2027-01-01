//! Immutable CAD assets and one explicit drawing-to-model transform. No BIM elements.
use crate::{
    drawings::{self, DrawingDocument},
    model::Point,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
#[path = "cad_import_preferences.rs"]
pub mod import_preferences;
pub mod model_display;

pub const PARSER_VERSION: u32 = 4;
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blob {
    pub path: PathBuf,
    pub sha256: String,
}
/// One persisted CAD layer mapping: DWG/DXF source layer -> OpenArchi target.
/// Provenance reuses the existing frozen CAS source hashes and converter ToolIdentity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayerMapping {
    pub target: LayerMappingTarget,
    pub entity_count: usize,
    pub source_sha256: String,
    #[serde(default)]
    pub dxf_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<crate::project_repository::conversion::ToolIdentity>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayerMappingTarget {
    ReferenceLayer {
        name: String,
    },
    ObjectLayer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u32>,
        name: String,
    },
}
impl LayerMappingTarget {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::ReferenceLayer { .. } => "Reference layer",
            Self::ObjectLayer { .. } => "Object layer",
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::ReferenceLayer { name } => name,
            Self::ObjectLayer { name, .. } => name,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CadDiffKind {
    Added,
    Unchanged,
    Conflict,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CadDiffEntry {
    /// Stable source anchor derived from the frozen DXF entity path/handle.
    pub anchor: String,
    pub layer: String,
    pub kind: CadDiffKind,
    pub reason: String,
    /// Existing native Drafting annotations/modifications anchored to this source identity.
    pub native_element_ids: Vec<u64>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CadSourceDiff {
    pub source_id: u64,
    pub old_sha256: String,
    pub new_sha256: String,
    pub added: usize,
    pub unchanged: usize,
    pub conflict: usize,
    pub entries: Vec<CadDiffEntry>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Source {
    pub id: u64,
    pub name: String,
    pub original: Blob,
    pub dxf: Blob,
    pub parsed: Blob,
    pub linked_path: PathBuf,
    pub report: Report,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layer_mapping: BTreeMap<String, LayerMapping>,
    #[serde(skip)]
    pub data: Option<Arc<Data>>,
    #[serde(skip)]
    pub load_error: Option<String>,
}
impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.original == other.original
            && self.dxf == other.dxf
            && self.parsed == other.parsed
            && self.linked_path == other.linked_path
            && self.report == other.report
            && self.layer_mapping == other.layer_mapping
    }
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub entities: BTreeMap<String, usize>,
    pub omitted: BTreeMap<String, usize>,
    pub warnings: BTreeSet<String>,
    pub units: Option<i32>,
    #[serde(default)]
    pub text_encoding: Option<String>,
    pub bounds: Option<[f64; 4]>,
    pub rendered_entities: usize,
    pub parse_ms: f64,
    pub conversion_ms: f64,
    pub converter: Option<crate::project_repository::conversion::ToolIdentity>,
    pub diagnostics: String,
}
// Tool identity is provenance, compared via its serializable fields.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub anchor: [f64; 2],
    pub metres_per_unit: f64,
    pub xy: Point,
    pub angle: f64,
    pub elevation: f64,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            anchor: [0.; 2],
            metres_per_unit: 1.,
            xy: Point::default(),
            angle: 0.,
            elevation: 0.,
        }
    }
}
impl Transform {
    /// Two-point alignment: map source segment A->B onto target segment A->B.
    /// Reuse one anchor/scale/angle transform for IFC import and CAD underlays.
    pub fn from_two_points(
        source_a: [f64; 2],
        source_b: [f64; 2],
        target_a: Point,
        target_b: Point,
        elevation: f64,
    ) -> Result<Self, String> {
        if source_a
            .iter()
            .chain(source_b.iter())
            .any(|v| !v.is_finite())
            || !target_a.finite()
            || !target_b.finite()
            || !elevation.is_finite()
        {
            return Err("Alignment points must be finite".into());
        }
        let source_dx = source_b[0] - source_a[0];
        let source_dy = source_b[1] - source_a[1];
        let target_dx = target_b.x - target_a.x;
        let target_dy = target_b.y - target_a.y;
        let source_len = source_dx.hypot(source_dy);
        let target_len = target_dx.hypot(target_dy);
        if source_len < 1e-9 || target_len < 1e-9 {
            return Err("Alignment points must be distinct at both ends".into());
        }
        let metres_per_unit = target_len / source_len;
        let angle =
            target_dy.atan2(target_dx).to_degrees() - source_dy.atan2(source_dx).to_degrees();
        let transform = Self {
            anchor: source_a,
            metres_per_unit,
            xy: target_a,
            angle,
            elevation,
        };
        transform.validate()?;
        Ok(transform)
    }

    pub fn with_elevation(mut self, elevation: f64) -> Result<Self, String> {
        if !elevation.is_finite() {
            return Err("Elevation offset must be finite".into());
        }
        self.elevation = elevation;
        self.validate()?;
        Ok(self)
    }

    pub fn world(&self, p: [f64; 2]) -> Point {
        let (s, c) = self.angle.to_radians().sin_cos();
        let x = (p[0] - self.anchor[0]) * self.metres_per_unit;
        let y = (p[1] - self.anchor[1]) * self.metres_per_unit;
        Point::new(self.xy.x + x * c - y * s, self.xy.y + x * s + y * c)
    }
    pub fn native(&self, p: Point) -> [f64; 2] {
        let (s, c) = self.angle.to_radians().sin_cos();
        let x = p.x - self.xy.x;
        let y = p.y - self.xy.y;
        [
            self.anchor[0] + (x * c + y * s) / self.metres_per_unit,
            self.anchor[1] + (-x * s + y * c) / self.metres_per_unit,
        ]
    }
    pub fn validate(&self) -> Result<(), String> {
        if !self.xy.finite()
            || self.anchor.iter().any(|v| !v.is_finite())
            || !self.angle.is_finite()
            || !self.elevation.is_finite()
            || !self.metres_per_unit.is_finite()
            || !(1e-9..=1e6).contains(&self.metres_per_unit)
        {
            Err("Invalid CAD transform".into())
        } else {
            Ok(())
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Underlay {
    pub id: u64,
    pub worksheet: u64,
    pub source: u64,
    pub transform: Transform,
    /// Optional exact visibility boundary in immutable source coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<crate::cad_frame::CadFrame>,
    pub visible: bool,
    pub show_3d: bool,
    #[serde(default)]
    pub show_plan: bool,
    pub locked: bool,
    pub fade: u8,
    #[serde(default)]
    pub xray: bool,
    pub hidden_layers: BTreeSet<String>,
    pub partial_accepted: bool,
}
impl Underlay {
    /// The exact line segments displayed in 3D. Text/report extents are not geometry.
    pub fn model_segments<'a>(
        &'a self,
        data: &'a Data,
    ) -> impl Iterator<Item = [glam::DVec3; 2]> + 'a {
        self.model_segments_at(data, &self.transform)
    }
    /// Render a derived Trace placement without mutating the source placement.
    pub fn model_segments_at<'a>(
        &'a self,
        data: &'a Data,
        transform: &'a Transform,
    ) -> impl Iterator<Item = [glam::DVec3; 2]> + 'a {
        let frame = self.frame.as_ref().map(|frame| frame.geometry());
        data.primitives
            .iter()
            .filter(|p| p.text.is_none() && !self.hidden_layers.contains(&p.layer))
            .flat_map(|p| p.points.windows(2))
            .flat_map(move |pair| {
                let a = Point::new(pair[0][0], pair[0][1]);
                let b = Point::new(pair[1][0], pair[1][1]);
                let pieces = match &frame {
                    None => SegmentPieces::Whole(Some([a, b])),
                    Some(Ok(geometry)) => {
                        SegmentPieces::Clipped(geometry.clip_segment(a, b).into_iter())
                    }
                    Some(Err(_)) => SegmentPieces::Whole(None),
                };
                pieces.map(move |pair| {
                    pair.map(|p| {
                        let p = transform.world([p.x, p.y]);
                        glam::DVec3::new(p.x, p.y, transform.elevation)
                    })
                })
            })
    }
    /// A frame may include blank source area; do not intersect its bounds with
    /// the original report extents or the user's chosen frame would disappear.
    pub fn visible_native_bounds(&self, source_bounds: Option<[f64; 4]>) -> Option<[f64; 4]> {
        match &self.frame {
            Some(frame) => frame.geometry().ok().map(|g| g.bounds),
            None => source_bounds,
        }
    }
    pub fn grey(&self) -> u8 {
        40u8.saturating_add(self.fade)
    }
    pub fn visible_in_plan(&self, worksheet: Option<u64>) -> bool {
        self.visible
            && match worksheet {
                Some(w) => self.worksheet == w,
                None => self.show_plan,
            }
    }
}
enum SegmentPieces {
    Whole(Option<[Point; 2]>),
    Clipped(std::vec::IntoIter<[Point; 2]>),
}
impl Iterator for SegmentPieces {
    type Item = [Point; 2];
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Whole(pair) => pair.take(),
            Self::Clipped(parts) => parts.next(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Primitive {
    pub identity: String,
    pub layer: String,
    pub points: Vec<[f64; 2]>,
    pub endpoints: Vec<[f64; 2]>,
    pub text: Option<Text>,
    pub fill: bool,
    #[serde(skip)]
    pub display_levels: Vec<DisplayLevel>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayLevel {
    error: f64,
    indices: Vec<usize>,
}
impl Primitive {
    pub fn display_points(&self, max_error: f64) -> impl ExactSizeIterator<Item = [f64; 2]> + '_ {
        let level = self
            .display_levels
            .iter()
            .rev()
            .find(|l| l.error <= max_error);
        let count = level.map_or(self.points.len(), |l| l.indices.len());
        (0..count).map(move |i| self.points[level.map_or(i, |l| l.indices[i])])
    }
    fn prepare_display(&mut self) {
        if self.text.is_some()
            || !(9..=4096).contains(&self.points.len())
            || !self.display_levels.is_empty()
        {
            return;
        }
        use geo::SimplifyIdx;
        let line: geo::LineString<f64> = self.points.iter().map(|p| (p[0], p[1])).collect();
        let mut previous = self.points.len();
        for error in [0.01, 0.1, 1., 10., 100., 1000., 10000., 100000.] {
            let indices = line.simplify_idx(error);
            if indices.len() < previous {
                previous = indices.len();
                self.display_levels.push(DisplayLevel { error, indices });
            }
            if previous <= 2 {
                break;
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub value: String,
    pub height: f64,
    pub angle: f64,
}
/// Exact editable source geometry. Display samples remain independent derived data.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExactPrimitive {
    pub identity: String,
    pub layer: String,
    pub spec: crate::drafting::DraftingSpec,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Data {
    pub version: u32,
    #[serde(default)]
    pub source_sha256: String,
    pub primitives: Vec<Primitive>,
    #[serde(default)]
    pub exact_primitives: Vec<ExactPrimitive>,
    /// True only when the original entity stream was examined for exact conversion.
    #[serde(default)]
    pub exact_complete: bool,
    #[serde(default)]
    pub exact_losses: BTreeMap<String, usize>,
    #[serde(default)]
    pub exact_warnings: BTreeSet<String>,
    pub report: Report,
    #[serde(skip)]
    pub index: rstar::RTree<Indexed>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Indexed {
    pub bounds: rstar::AABB<[f64; 2]>,
    pub primitive: usize,
}
impl rstar::RTreeObject for Indexed {
    type Envelope = rstar::AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.bounds
    }
}
impl PartialEq for Data {
    fn eq(&self, other: &Self) -> bool {
        self.version == other.version
            && self.source_sha256 == other.source_sha256
            && self.primitives == other.primitives
            && self.exact_primitives == other.exact_primitives
            && self.exact_complete == other.exact_complete
            && self.exact_losses == other.exact_losses
            && self.exact_warnings == other.exact_warnings
            && self.report == other.report
    }
}
impl Data {
    pub fn rebuild_index(&mut self) {
        for p in &mut self.primitives {
            p.prepare_display();
        }
        self.index = rstar::RTree::bulk_load(
            self.primitives
                .iter()
                .enumerate()
                .filter_map(|(primitive, p)| {
                    primitive_bounds(p).map(|b| Indexed {
                        bounds: rstar::AABB::from_corners([b[0], b[1]], [b[2], b[3]]),
                        primitive,
                    })
                })
                .collect(),
        );
    }
    pub fn visible(&self, b: [f64; 4]) -> impl Iterator<Item = &Primitive> {
        self.index
            .locate_in_envelope_intersecting(&rstar::AABB::from_corners([b[0], b[1]], [b[2], b[3]]))
            .map(|i| &self.primitives[i.primitive])
    }
}
/// Conservative display bounds include substituted, rotated multiline text.
fn primitive_bounds(p: &Primitive) -> Option<[f64; 4]> {
    let mut b = bounds(&p.points)?;
    if let Some(text) = &p.text {
        let anchor = p.points[0];
        let rows: Vec<_> = text.value.lines().collect();
        let width =
            rows.iter().map(|l| l.chars().count()).max().unwrap_or(1) as f64 * text.height * 1.25;
        let depth = rows.len().max(1) as f64 * text.height * 2.;
        let (s, c) = text.angle.to_radians().sin_cos();
        for x in [0., width] {
            for y in [-depth, text.height * 2.] {
                let q = [anchor[0] + x * c - y * s, anchor[1] + x * s + y * c];
                b[0] = b[0].min(q[0]);
                b[1] = b[1].min(q[1]);
                b[2] = b[2].max(q[0]);
                b[3] = b[3].max(q[1]);
            }
        }
    }
    Some(b)
}
/// Rebuildable overview bitmap only. It never supplies geometry or snap points.
pub fn thumbnail(data: &Data, width: u32, height: u32) -> image::RgbaImage {
    let width = width.clamp(32, 2048);
    let height = height.clamp(32, 2048);
    let mut image = image::RgbaImage::from_pixel(width, height, image::Rgba([248, 248, 248, 255]));
    let Some(b) = data.report.bounds else {
        return image;
    };
    let scale = ((width as f64 - 16.) / (b[2] - b[0]).max(1e-9))
        .min((height as f64 - 16.) / (b[3] - b[1]).max(1e-9));
    let pixel = |p: [f64; 2]| {
        (
            (8. + (p[0] - b[0]) * scale)
                .round()
                .clamp(0., width as f64 - 1.) as i32,
            (height as f64 - 9. - (p[1] - b[1]) * scale)
                .round()
                .clamp(0., height as f64 - 1.) as i32,
        )
    };
    for p in data.primitives.iter().filter(|p| p.text.is_none()) {
        for pair in p.points.windows(2) {
            let (mut x, mut y) = pixel(pair[0]);
            let (end_x, end_y) = pixel(pair[1]);
            let dx = (end_x - x).abs();
            let dy = -(end_y - y).abs();
            let sx = if x < end_x { 1 } else { -1 };
            let sy = if y < end_y { 1 } else { -1 };
            let mut error = dx + dy;
            loop {
                image.put_pixel(x as u32, y as u32, image::Rgba([50, 50, 50, 255]));
                if x == end_x && y == end_y {
                    break;
                }
                let twice = 2 * error;
                if twice >= dy {
                    error += dy;
                    x += sx;
                }
                if twice <= dx {
                    error += dx;
                    y += sy;
                }
            }
        }
    }
    image
}
pub fn bounds(points: &[[f64; 2]]) -> Option<[f64; 4]> {
    let p = points.first()?;
    let mut b = [p[0], p[1], p[0], p[1]];
    for p in points {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    Some(b)
}
pub fn unit_scale(unit: Option<i32>) -> Option<f64> {
    Some(match unit? {
        1 => 0.0254,
        2 => 0.3048,
        4 => 0.001,
        5 => 0.01,
        6 => 1.,
        _ => return None,
    })
}
pub fn read(path: &Path) -> Result<Vec<u8>, String> {
    let mut b = vec![];
    std::fs::File::open(path)
        .map_err(|e| e.to_string())?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.len() as u64 > MAX_BYTES {
        return Err("CAD asset exceeds 256 MiB".into());
    }
    Ok(b)
}
impl Blob {
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let b = read(&self.path)?;
        if drawings::digest(&b) != self.sha256 {
            return Err("CAD asset content hash mismatch".into());
        }
        Ok(b)
    }
}
pub fn store(bytes: &[u8], directory: &Path, extension: &str) -> Result<Blob, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("CAD asset exceeds 256 MiB".into());
    }
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let sha256 = drawings::digest(bytes);
    let path = directory.join(format!("{sha256}.{extension}"));
    if path.exists() {
        let blob = Blob { path, sha256 };
        blob.bytes()?;
        return Ok(blob);
    }
    let temp = directory.join(format!(
        ".cad-{}.tmp",
        crate::storage::new_document_identity()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::hard_link(&temp, &path)
            .or_else(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(e)
                }
            })
            .map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_file(temp);
    result?;
    let blob = Blob { path, sha256 };
    blob.bytes()?;
    Ok(blob)
}
fn cached_data(blob: &Blob, dxf_hash: &str, allow_previous: bool) -> Result<Data, String> {
    let bytes = blob.bytes()?;
    let data: Data = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if (data.version != PARSER_VERSION && !(allow_previous && matches!(data.version, 2 | 3)))
        || data.source_sha256 != dxf_hash
    {
        return Err("CAD cache does not match its source".into());
    }
    validate_data(&data)?;
    Ok(data)
}
impl Source {
    /// Rebuild the persisted source-layer -> OA target table from frozen data.
    /// Default imported references map to an explicit OA reference layer; future
    /// explode/native mapping may replace an entry with an ObjectLayer target.
    pub fn sync_layer_mapping(&mut self) {
        let mapping = self
            .data
            .as_ref()
            .map(|data| {
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                for primitive in &data.primitives {
                    *counts.entry(primitive.layer.clone()).or_default() += 1;
                }
                if counts.is_empty() {
                    for primitive in &data.exact_primitives {
                        *counts.entry(primitive.layer.clone()).or_default() += 1;
                    }
                }
                (data.source_sha256.clone(), counts)
            })
            .filter(|(_, counts)| !counts.is_empty());
        let Some((data_sha, counts)) = mapping else {
            self.layer_mapping.clear();
            return;
        };
        let dxf_sha = if self.dxf.sha256.is_empty() {
            data_sha
        } else {
            self.dxf.sha256.clone()
        };
        self.layer_mapping = counts
            .into_iter()
            .map(|(layer, entity_count)| {
                let target = LayerMappingTarget::ReferenceLayer {
                    name: format!("CAD · {} · {}", self.name, layer),
                };
                (
                    layer,
                    LayerMapping {
                        target,
                        entity_count,
                        source_sha256: self.original.sha256.clone(),
                        dxf_sha256: dxf_sha.clone(),
                        tool: self.report.converter.clone(),
                    },
                )
            })
            .collect();
    }
    pub fn mapped_layer(&self, cad_layer: &str) -> Option<&LayerMapping> {
        self.layer_mapping.get(cad_layer)
    }
    pub fn load(&mut self) -> Result<(), String> {
        self.data = None;
        self.load_error = None;
        let result: Result<(), String> = (|| {
            self.original.bytes()?;
            let dxf = self.dxf.bytes()?;
            let mut data = cached_data(&self.parsed, &self.dxf.sha256, true).or_else(
                |_| -> Result<Data, String> {
                    let data = crate::dxf::reference::parse(&dxf)?;
                    if data.report.text_encoding.as_deref() != Some("UTF-8")
                        && data.report.text_encoding != self.report.text_encoding
                    {
                        return Err(
                            "CAD text interpretation changed; update the source to review layers"
                                .into(),
                        );
                    }
                    Ok(data)
                },
            )?;
            if !data.exact_complete {
                // Rebuild only from the frozen, hash-checked DXF, never from sampled paths.
                data = crate::dxf::reference::parse(&dxf)?;
                if data.report.text_encoding.as_deref() != Some("UTF-8")
                    && data.report.text_encoding != self.report.text_encoding
                {
                    return Err(
                        "CAD text interpretation changed; update the source to review layers"
                            .into(),
                    );
                }
            }
            data.rebuild_index();
            self.data = Some(Arc::new(data));
            Ok(())
        })();
        if let Err(error) = &result {
            self.load_error = Some(error.clone());
        }
        result
    }
}
fn exact_valid(p: &ExactPrimitive) -> bool {
    use crate::drafting::DraftingGeometry;
    let point = |p: &Point| p.finite() && p.x.abs() <= 1e12 && p.y.abs() <= 1e12;
    let geometry = match &p.spec.geometry {
        DraftingGeometry::Annotation { .. }
        | DraftingGeometry::Spline { .. }
        | DraftingGeometry::GridElement { .. } => false,
        DraftingGeometry::Path { points, arcs } => {
            points.iter().all(point)
                && arcs
                    .iter()
                    .flatten()
                    .all(|a| a.radius.is_finite() && a.radius > 0.)
        }
        DraftingGeometry::Fill { rings } => rings.iter().flatten().all(point),
        DraftingGeometry::Point { position } => point(position),
        DraftingGeometry::Text {
            position,
            height,
            angle_degrees,
            width_factor,
            ..
        } => {
            point(position)
                && height.is_finite()
                && *height > 0.
                && angle_degrees.is_finite()
                && width_factor.is_finite()
        }
    };
    geometry && p.spec.style.line_width_mm.is_finite() && p.spec.style.line_width_mm >= 0.
}
fn exact_points(p: &ExactPrimitive) -> usize {
    use crate::drafting::DraftingGeometry;
    match &p.spec.geometry {
        DraftingGeometry::Path { points, .. } => points.len(),
        DraftingGeometry::Fill { rings } => rings.iter().map(Vec::len).sum(),
        _ => 1,
    }
}
pub fn validate_data(data: &Data) -> Result<(), String> {
    if data
        .report
        .bounds
        .is_some_and(|b| b.iter().any(|v| !v.is_finite()) || b[0] > b[2] || b[1] > b[3])
        || (!data.primitives.is_empty() && data.report.bounds.is_none())
        || !data.report.parse_ms.is_finite()
        || !data.report.conversion_ms.is_finite()
        || data.source_sha256.len() != 64
        || !data
            .source_sha256
            .bytes()
            .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
        || data.exact_primitives.len() > 1_000_000
        || data.exact_primitives.iter().any(|p| !exact_valid(p))
        || data
            .exact_primitives
            .iter()
            .map(exact_points)
            .sum::<usize>()
            > 4_000_000
        || data.primitives.len() > 1_000_000
        || data
            .primitives
            .iter()
            .map(|p| p.points.len())
            .sum::<usize>()
            > 4_000_000
        || data.primitives.iter().any(|p| {
            p.points.is_empty()
                || (p.text.is_none() && p.points.len() < 2)
                || p.points
                    .iter()
                    .chain(&p.endpoints)
                    .flatten()
                    .any(|v| !v.is_finite() || v.abs() > 1e12)
                || p.text.as_ref().is_some_and(|t| {
                    !t.height.is_finite() || t.height <= 0. || !t.angle.is_finite()
                })
        })
    {
        return Err("Invalid or oversized CAD geometry".into());
    }
    Ok(())
}
pub fn needs_extended_format(doc: &DrawingDocument) -> bool {
    doc.cad_underlays.iter().any(|u| u.show_plan)
        || doc.cad_sources.iter().any(|s| {
            s.report
                .text_encoding
                .as_deref()
                .is_some_and(|e| e != "UTF-8")
        })
}
pub fn validate(doc: &DrawingDocument) -> Result<(), String> {
    let mut ids: std::collections::HashSet<_> = doc
        .pages
        .iter()
        .map(|p| p.id)
        .chain(doc.worksheets.iter().map(|w| w.id))
        .chain(doc.regions.iter().map(|r| r.id))
        .chain(doc.reference_sources.iter().map(|s| s.id))
        .chain(doc.reference_instances.iter().map(|s| s.id))
        .chain(doc.diagrams.iter().map(|s| s.id))
        .chain(doc.reports.iter().map(|s| s.id))
        .collect();
    if doc.cad_sources.len() > 100 || doc.cad_underlays.len() > 1000 {
        return Err("Too many CAD references".into());
    }
    for s in &doc.cad_sources {
        if s.layer_mapping.iter().any(|(layer, mapping)| {
            layer.trim().is_empty()
                || mapping.target.name().trim().is_empty()
                || mapping.entity_count == 0
                || mapping.source_sha256.len() != 64
                || !mapping
                    .source_sha256
                    .bytes()
                    .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
        }) {
            return Err("Invalid CAD layer mapping".into());
        }
        if s.id == 0
            || s.report.bounds.is_some_and(|b| {
                b.iter().any(|v| !v.is_finite() || v.abs() > 1e12) || b[0] > b[2] || b[1] > b[3]
            })
            || !s.report.parse_ms.is_finite()
            || !s.report.conversion_ms.is_finite()
            || !ids.insert(s.id)
            || [&s.original, &s.dxf, &s.parsed].iter().any(|b| {
                b.path.as_os_str().is_empty()
                    || b.sha256.len() != 64
                    || !b
                        .sha256
                        .bytes()
                        .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
            })
        {
            return Err("Invalid CAD source".into());
        }
    }
    for u in &doc.cad_underlays {
        u.transform.validate()?;
        if let Some(frame) = &u.frame {
            frame.validate()?;
        }
        if u.id == 0
            || !ids.insert(u.id)
            || !doc.worksheet_exists(u.worksheet)
            || !doc.cad_sources.iter().any(|s| s.id == u.source)
            || u.fade > 220
            || !u.partial_accepted
        {
            return Err("Invalid or unconfirmed CAD underlay".into());
        }
    }
    Ok(())
}
/// Shared endpoint query, independent of placement lock and building object picking.
pub fn snap(
    doc: &DrawingDocument,
    worksheet: Option<u64>,
    p: Point,
    tolerance: f64,
) -> Option<Point> {
    let mut best = None;
    let mut distance = tolerance;
    for u in &doc.cad_underlays {
        if !u.visible_in_plan(worksheet) {
            continue;
        }
        let Some(data) = doc
            .cad_sources
            .iter()
            .find(|s| s.id == u.source)
            .and_then(|s| s.data.as_ref())
        else {
            continue;
        };
        if let Some(w) = snap_underlay(data, u, &u.transform, p, distance) {
            distance = p.distance(w);
            best = Some(w);
        }
    }
    best
}

/// Query existing read-only endpoint data using the caller's displayed placement.
/// This does not alter source coordinates, layers or the project's saved placement.
pub fn snap_underlay(
    data: &Data,
    underlay: &Underlay,
    transform: &Transform,
    point: Point,
    tolerance: f64,
) -> Option<Point> {
    let frame = underlay
        .frame
        .as_ref()
        .map(|frame| frame.geometry())
        .transpose()
        .ok()?;
    let q = transform.native(point);
    let radius = tolerance / transform.metres_per_unit;
    let mut best = None;
    let mut distance = tolerance;
    for primitive in data.visible([q[0] - radius, q[1] - radius, q[0] + radius, q[1] + radius]) {
        if underlay.hidden_layers.contains(&primitive.layer) {
            continue;
        }
        for &endpoint in &primitive.endpoints {
            if frame
                .as_ref()
                .is_some_and(|g| !g.contains(Point::new(endpoint[0], endpoint[1]), 0.))
            {
                continue;
            }
            let world = transform.world(endpoint);
            let d = world.distance(point);
            if d < distance {
                distance = d;
                best = Some(world);
            }
        }
    }
    best
}

/// Worker entry: all filesystem/conversion/parse work completes before project mutation.
pub fn prepare(path: &Path, converter: Option<&Path>, cache: &Path) -> Result<Source, String> {
    let original_bytes = read(path)?;
    let original_hash = drawings::digest(&original_bytes);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(ext.as_str(), "dwg" | "dxf") {
        return Err("Choose DWG or ASCII DXF".into());
    }
    let original = store(&original_bytes, cache, &ext)?;
    let mut tool = None;
    let mut diagnostics = String::new();
    let mut conversion_ms = 0.;
    let dxf_bytes = if ext == "dwg" {
        let exe = converter.ok_or(
            "DWG converter unavailable. Configure it in Work Environment > DWG / DXF import settings.",
        )?;
        let exe = exe
            .canonicalize()
            .map_err(|e| format!("Converter unavailable: {e}"))?;
        let version = read(&exe).map(|b| drawings::digest(&b))?;
        let identity = crate::project_repository::conversion::run_bounded(
            &exe,
            &["--version".into()],
            cache,
            std::time::Duration::from_secs(5),
            64 * 1024,
        )?;
        if identity.exit_code != Some(0)
            || identity.timed_out
            || !String::from_utf8_lossy(&identity.stdout.bytes)
                .to_ascii_lowercase()
                .contains("dwg2dxf")
        {
            return Err("Incompatible converter protocol: choose LibreDWG dwg2dxf; ODA File Converter needs a separate adapter".into());
        }
        let job = cache.join(format!("dwg-{original_hash}-{version}"));
        let mut repo = if job.join("project.json").exists() {
            crate::project_repository::Repository::open(&job)?
        } else {
            crate::project_repository::Repository::create(
                &job,
                &crate::model::Project::default(),
                &crate::storage::new_document_identity(),
                0,
            )?
        };
        let id = repo.add_source(path)?;
        if id != original_hash {
            return Err("DWG source changed during import; preview again".into());
        }
        let begin = std::time::Instant::now();
        let receipt = match repo.latest_conversion()? {
            Some(r)
                if r.source_id == id
                    && r.tool.sha256 == version
                    && r.derived_source_id.is_some() =>
            {
                r
            }
            _ => repo.convert_dwg(&id, &exe, std::time::Duration::from_secs(120))?,
        };
        conversion_ms = begin.elapsed().as_secs_f64() * 1000.;
        if !receipt
            .tool
            .version
            .to_ascii_lowercase()
            .contains("dwg2dxf")
        {
            return Err("Incompatible converter protocol: this entry requires LibreDWG dwg2dxf, not ODA File Converter".into());
        }
        tool = Some(receipt.tool.clone());
        if let Some(c) = receipt.capture {
            diagnostics = String::from_utf8_lossy(&c.stderr.bytes).into_owned();
            if c.stderr.truncated() {
                diagnostics.push_str(
                    "\n[diagnostics truncated; full byte count retained in conversion receipt]",
                );
            }
        }
        let derived = receipt
            .derived_source_id
            .ok_or_else(|| receipt.error.unwrap_or("DWG conversion failed".into()))?;
        repo.read_original(&derived, MAX_BYTES as usize)?
    } else {
        original_bytes
    };
    let dxf = store(&dxf_bytes, cache, "dxf")?;
    let key = cache.join(format!("{}-v{}.cache", dxf.sha256, PARSER_VERSION));
    let cached = read(&key)
        .and_then(|bytes| serde_json::from_slice::<Blob>(&bytes).map_err(|e| e.to_string()))
        .and_then(|blob| cached_data(&blob, &dxf.sha256, false));
    let mut data = match cached {
        Ok(data) => data,
        Err(_) => crate::dxf::reference::parse(&dxf_bytes)?,
    };
    data.report.conversion_ms = conversion_ms;
    data.report.converter = tool;
    data.report.diagnostics = diagnostics;
    if ext == "dwg" {
        data.report.warnings.insert("DWG provider may omit proxy objects, fonts or external references; conversion diagnostics require review".into());
    }
    let parsed = store(
        &serde_json::to_vec(&data).map_err(|e| e.to_string())?,
        cache,
        "cad.json",
    )?;
    // Cache publication is derived, never the authority for source/placement identities.
    let _ = std::fs::write(
        &key,
        serde_json::to_vec(&parsed).map_err(|e| e.to_string())?,
    );
    data.rebuild_index();
    let report = data.report.clone();
    let mut source = Source {
        id: 0,
        name: path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
        original,
        dxf,
        parsed,
        linked_path: path.canonicalize().map_err(|e| e.to_string())?,
        report,
        layer_mapping: BTreeMap::new(),
        data: Some(Arc::new(data)),
        load_error: None,
    };
    source.sync_layer_mapping();
    Ok(source)
}
pub fn portable(
    doc: &mut DrawingDocument,
    directory: &Path,
    relative: &Path,
) -> Result<(), String> {
    for s in &mut doc.cad_sources {
        for (b, ext) in [
            (&mut s.original, "source"),
            (&mut s.dxf, "dxf"),
            (&mut s.parsed, "cad.json"),
        ] {
            let bytes = match b.bytes() {
                Ok(b) => b,
                Err(error) => {
                    if ext == "cad.json" {
                        serde_json::to_vec(s.data.as_deref().ok_or(error)?)
                            .map_err(|e| e.to_string())?
                    } else {
                        return Err(error);
                    }
                }
            };
            let stored = store(&bytes, directory, ext)?;
            b.sha256 = stored.sha256;
            b.path = relative.join(stored.path.file_name().ok_or("Invalid CAD asset path")?);
        }
    }
    Ok(())
}
pub fn restore(doc: &mut DrawingDocument, parent: &Path) {
    for s in &mut doc.cad_sources {
        for b in [&mut s.original, &mut s.dxf, &mut s.parsed] {
            if b.path.is_relative() {
                b.path = parent.join(&b.path);
            }
        }
        if let Err(error) = s.load() {
            s.load_error = Some(error);
        }
    }
}

/// Application service used by UI and typed host commands; no UI-owned CAD model creation.
pub fn attach(
    doc: &DrawingDocument,
    mut source: Source,
    worksheet: Option<u64>,
    transform: Transform,
    accepted: bool,
) -> Result<(DrawingDocument, u64, u64), String> {
    transform.validate()?;
    if !accepted || source.data.as_ref().is_none_or(|d| d.primitives.is_empty()) {
        return Err("Review and accept a nonempty CAD preview first".into());
    }
    source.sync_layer_mapping();
    let mut doc = doc.clone();
    let worksheet = if let Some(w) = worksheet {
        if !doc.worksheet_exists(w) {
            return Err("Worksheet no longer exists".into());
        }
        w
    } else {
        let id = doc.next_id()?;
        doc.worksheets.push(crate::drawings::Worksheet {
            id,
            name: source.name.clone(),
        });
        id
    };
    if let Some(old) = doc
        .cad_sources
        .iter()
        .find(|s| s.original.sha256 == source.original.sha256 && s.dxf.sha256 == source.dxf.sha256)
    {
        if old.data.as_ref().map(|d| d.version) != source.data.as_ref().map(|d| d.version) {
            return Err(
                "CAD parser changed; update the existing source before placing it again".into(),
            );
        }
        source.id = old.id;
    } else {
        source.id = doc.next_id()?;
        doc.cad_sources.push(source.clone());
    }
    let id = doc.next_id()?;
    doc.cad_underlays.push(Underlay {
        id,
        worksheet,
        source: source.id,
        transform,
        frame: None,
        visible: true,
        show_3d: false,
        show_plan: false,
        locked: false,
        fade: 60,
        xray: false,
        hidden_layers: BTreeSet::new(),
        partial_accepted: true,
    });
    validate(&doc)?;
    Ok((doc, worksheet, id))
}

fn primitive_geometry_equal(a: &Primitive, b: &Primitive) -> bool {
    a.points == b.points && a.endpoints == b.endpoints && a.text == b.text && a.fill == b.fill
}
fn anchored_native_elements(elements: &[crate::model::Element]) -> BTreeMap<String, Vec<u64>> {
    let mut anchored: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for element in elements {
        if let crate::model::Shape::Drafting { spec } = &element.shape
            && let Some(anchor) = &spec.source_identity
        {
            anchored.entry(anchor.clone()).or_default().push(element.id);
        }
    }
    for ids in anchored.values_mut() {
        ids.sort_unstable();
        ids.dedup();
    }
    anchored
}
/// Classify source changes by source anchor only: added / unchanged / conflict.
/// Existing native annotations or modifications anchored to a changed/removed
/// source identity remain listed in the conflict entry; this is a review aid,
/// never an automatic whole-package merge or overwrite.
pub fn diff_sources(
    old: &Source,
    replacement: &Source,
    elements: &[crate::model::Element],
    source_id: u64,
) -> Result<CadSourceDiff, String> {
    let old_data = old
        .data
        .as_ref()
        .ok_or("Existing CAD source geometry is unavailable")?;
    let new_data = replacement
        .data
        .as_ref()
        .ok_or("Replacement CAD source geometry is unavailable")?;
    let old_map: BTreeMap<&str, &Primitive> = old_data
        .primitives
        .iter()
        .map(|primitive| (primitive.identity.as_str(), primitive))
        .collect();
    let new_map: BTreeMap<&str, &Primitive> = new_data
        .primitives
        .iter()
        .map(|primitive| (primitive.identity.as_str(), primitive))
        .collect();
    let anchored = anchored_native_elements(elements);
    let mut entries = Vec::new();
    for (anchor, new_primitive) in &new_map {
        let native_ids = anchored.get(*anchor).cloned().unwrap_or_default();
        let (kind, reason) = match old_map.get(anchor) {
            None => (CadDiffKind::Added, "new_in_replacement".to_owned()),
            Some(old_primitive) => {
                let geometry_changed = !primitive_geometry_equal(old_primitive, new_primitive);
                let layer_changed = old_primitive.layer != new_primitive.layer;
                match (geometry_changed, layer_changed) {
                    (true, true) => (
                        CadDiffKind::Conflict,
                        "changed_geometry_and_layer".to_owned(),
                    ),
                    (true, false) => (CadDiffKind::Conflict, "changed_geometry".to_owned()),
                    (false, true) => (CadDiffKind::Conflict, "changed_layer".to_owned()),
                    (false, false) => (CadDiffKind::Unchanged, "unchanged".to_owned()),
                }
            }
        };
        entries.push(CadDiffEntry {
            anchor: (*anchor).to_owned(),
            layer: new_primitive.layer.clone(),
            kind,
            reason,
            native_element_ids: native_ids,
        });
    }
    for (anchor, old_primitive) in &old_map {
        if new_map.contains_key(anchor) {
            continue;
        }
        entries.push(CadDiffEntry {
            anchor: (*anchor).to_owned(),
            layer: old_primitive.layer.clone(),
            kind: CadDiffKind::Conflict,
            reason: "removed_in_replacement".to_owned(),
            native_element_ids: anchored.get(*anchor).cloned().unwrap_or_default(),
        });
    }
    entries.sort_by(|a, b| a.anchor.cmp(&b.anchor));
    let added = entries
        .iter()
        .filter(|entry| entry.kind == CadDiffKind::Added)
        .count();
    let unchanged = entries
        .iter()
        .filter(|entry| entry.kind == CadDiffKind::Unchanged)
        .count();
    let conflict = entries
        .iter()
        .filter(|entry| entry.kind == CadDiffKind::Conflict)
        .count();
    Ok(CadSourceDiff {
        source_id,
        old_sha256: old.original.sha256.clone(),
        new_sha256: replacement.original.sha256.clone(),
        added,
        unchanged,
        conflict,
        entries,
    })
}
/// Replacement plus its anchor-based review diff; identity and placements are preserved.
pub fn replace_source_with_diff(
    doc: &DrawingDocument,
    id: u64,
    replacement: Source,
    alignment_reviewed: bool,
    elements: &[crate::model::Element],
) -> Result<(DrawingDocument, CadSourceDiff), String> {
    let old = doc
        .cad_sources
        .iter()
        .find(|source| source.id == id)
        .ok_or("CAD source no longer exists")?
        .clone();
    let diff = diff_sources(&old, &replacement, elements, id)?;
    let updated = replace_source(doc, id, replacement, alignment_reviewed)?;
    Ok((updated, diff))
}

/// Explicit replacement retains worksheet/underlay/source identity and every placement.
/// Bounds or declared-unit changes require the same acknowledgement even for a seemingly compatible source.
pub fn replace_source(
    doc: &DrawingDocument,
    id: u64,
    mut replacement: Source,
    alignment_reviewed: bool,
) -> Result<DrawingDocument, String> {
    if !alignment_reviewed
        || replacement
            .data
            .as_ref()
            .is_none_or(|d| d.primitives.is_empty())
    {
        return Err("Review source alignment changes before updating".into());
    }
    let mut next = doc.clone();
    let source = next
        .cad_sources
        .iter_mut()
        .find(|s| s.id == id)
        .ok_or("CAD source no longer exists")?;
    // If only decoding changed, raw entity identity still maps prior hidden layers.
    let mut layer_map: std::collections::BTreeMap<String, BTreeSet<String>> = Default::default();
    if source.original.sha256 == replacement.original.sha256 {
        if let (Some(old), Some(new)) = (&source.data, &replacement.data) {
            let identities: std::collections::HashMap<_, _> = new
                .primitives
                .iter()
                .map(|p| (p.identity.as_str(), p.layer.as_str()))
                .collect();
            for p in &old.primitives {
                if let Some(new_layer) = identities.get(p.identity.as_str()) {
                    layer_map
                        .entry(p.layer.clone())
                        .or_default()
                        .insert((*new_layer).into());
                }
            }
        }
    }
    replacement.id = id;
    replacement.sync_layer_mapping();
    *source = replacement;
    for u in next.cad_underlays.iter_mut().filter(|u| u.source == id) {
        let previous = u.hidden_layers.clone();
        for layer in previous {
            if let Some(mapped) = layer_map.get(&layer) {
                u.hidden_layers.extend(mapped.iter().cloned());
            }
        }
    }
    validate(&next)?;
    Ok(next)
}

/// Build the unified import receipt for attach or replace_source.
/// Affected items identify the CAD reference/underlay, loss keeps geometry-only
/// reference semantics, and fingerprints exclude timing/random/cursor data.
pub fn import_receipt(
    operation: &str,
    before: &DrawingDocument,
    after: &DrawingDocument,
    source: &Source,
    underlay_id: u64,
    undo_ref: crate::receipt::ReceiptUndoRef,
) -> crate::receipt::Receipt {
    use crate::receipt::{
        ImportLoss, Receipt, ReceiptAffected, ReceiptAffectedItem, ReceiptOperationKind,
        ReceiptPropertyChange, ReceiptPropertyDiff, digest_value, replay_fingerprint,
    };
    let after_underlay = after.cad_underlays.iter().find(|u| u.id == underlay_id);
    let before_underlay = before.cad_underlays.iter().find(|u| u.id == underlay_id);
    let old_source =
        before_underlay.and_then(|u| before.cad_sources.iter().find(|s| s.id == u.source));
    let input = serde_json::json!({
        "operation": operation,
        "source_sha256": source.original.sha256,
        "dxf_sha256": source.dxf.sha256,
        "name": source.name,
        "transform": after_underlay.map(|u| serde_json::to_value(&u.transform).unwrap_or_default()),
        "worksheet": after_underlay.map(|u| u.worksheet),
    });
    let input_digest = digest_value(&input);
    let fingerprint = replay_fingerprint(&input, &serde_json::json!([operation]));
    let description = format!(
        "CAD reference #{} · {} · {} entities",
        underlay_id, source.name, source.report.rendered_entities
    );
    let mut affected = ReceiptAffected::default();
    if before_underlay.is_some() {
        affected.modified.push(ReceiptAffectedItem {
            id: underlay_id,
            description,
        });
    } else {
        affected.added.push(ReceiptAffectedItem {
            id: underlay_id,
            description,
        });
    }
    let mut before_fields = BTreeMap::new();
    let mut after_fields = BTreeMap::new();
    let fill = |fields: &mut BTreeMap<String, serde_json::Value>,
                source: Option<&Source>,
                underlay: Option<&Underlay>| {
        if let Some(source) = source {
            fields.insert(
                "source_sha256".into(),
                serde_json::json!(source.original.sha256),
            );
            fields.insert("dxf_sha256".into(), serde_json::json!(source.dxf.sha256));
            fields.insert(
                "rendered_entities".into(),
                serde_json::json!(source.report.rendered_entities),
            );
            fields.insert(
                "units".into(),
                serde_json::to_value(source.report.units).unwrap_or_default(),
            );
            fields.insert(
                "omitted".into(),
                serde_json::to_value(&source.report.omitted).unwrap_or_default(),
            );
            fields.insert(
                "warnings".into(),
                serde_json::json!(source.report.warnings.iter().cloned().collect::<Vec<_>>()),
            );
        }
        if let Some(underlay) = underlay {
            fields.insert(
                "transform".into(),
                serde_json::to_value(&underlay.transform).unwrap_or_default(),
            );
            fields.insert("worksheet".into(), serde_json::json!(underlay.worksheet));
            fields.insert(
                "partial_accepted".into(),
                serde_json::json!(underlay.partial_accepted),
            );
        }
    };
    fill(&mut before_fields, old_source, before_underlay);
    fill(&mut after_fields, Some(source), after_underlay);
    let keys: BTreeSet<String> = before_fields
        .keys()
        .chain(after_fields.keys())
        .cloned()
        .collect();
    let mut changes = Vec::new();
    for field in keys {
        let old = before_fields.get(&field).cloned();
        let new = after_fields.get(&field).cloned();
        if old != new {
            changes.push(ReceiptPropertyChange {
                element_id: underlay_id,
                field,
                before: old,
                after: new,
            });
        }
    }
    let added = usize::from(before_underlay.is_none());
    let modified = usize::from(before_underlay.is_some());
    let omitted_total: usize = source.report.omitted.values().sum();
    let mut details = BTreeMap::new();
    details.insert("rendered_entities".into(), source.report.rendered_entities);
    details.insert("omitted_entities".into(), omitted_total);
    details.insert("warnings".into(), source.report.warnings.len());
    let loss = ImportLoss {
        semantic_usable: 0,
        geometry_only: source.report.rendered_entities,
        parameter_missing: omitted_total,
        details,
    };
    Receipt::new(ReceiptOperationKind::Import, input_digest, fingerprint)
        .with_undo_ref(undo_ref)
        .with_loss(loss)
        .with_affected_and_diff(
            affected,
            ReceiptPropertyDiff {
                added,
                modified,
                removed: 0,
                changes,
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_dxf() -> &'static str {
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n5\nA\n8\nOutline\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n"
    }

    fn prepared_source(name: &str) -> Source {
        let root = crate::runtime_temp::runtime_dir("cad-receipt");
        let path = root.join(name);
        let body = if name.contains("new") {
            sample_dxf().replace("11\n10\n21\n0", "11\n12\n21\n0")
        } else {
            sample_dxf().to_owned()
        };
        std::fs::write(&path, body).unwrap();
        prepare(&path, None, &root.join("cache")).unwrap()
    }

    #[test]
    fn cad_reference_import_receipt_snapshot_and_roundtrip() {
        let source = prepared_source("drawing.dxf");
        let before = DrawingDocument::default();
        let (after, _worksheet, underlay_id) =
            attach(&before, source.clone(), None, Transform::default(), true).unwrap();
        let undo = crate::receipt::ReceiptUndoRef::from_command("cad-request-1", 0, 1);
        let receipt = import_receipt("cad.attach", &before, &after, &source, underlay_id, undo);
        assert_eq!(
            receipt.operation_kind,
            crate::receipt::ReceiptOperationKind::Import
        );
        assert_eq!(receipt.affected.added.len(), 1);
        assert_eq!(receipt.affected.added[0].id, underlay_id);
        assert!(
            receipt.affected.added[0]
                .description
                .contains("drawing.dxf")
        );
        assert_eq!(receipt.property_diff.added, 1);
        assert_eq!(receipt.property_diff.modified, 0);
        assert!(
            receipt
                .loss
                .as_ref()
                .is_some_and(|loss| loss.semantic_usable == 0)
        );
        assert_eq!(
            receipt.undo_ref.command_id.as_deref(),
            Some("cad-request-1")
        );
        assert!(!receipt.input_digest.is_empty());
        assert!(!receipt.replay_fingerprint.is_empty());

        let json = serde_json::to_value(&receipt).unwrap();
        assert_eq!(json["operation_kind"], "import");
        assert_eq!(json["affected"]["added"][0]["id"], underlay_id);
        assert!(json["property_diff"]["changes"].as_array().is_some());
        assert!(json["loss"]["geometry_only"].as_u64().is_some());
        let round: crate::receipt::Receipt = serde_json::from_value(json).unwrap();
        assert_eq!(round, receipt);

        let again = import_receipt(
            "cad.attach",
            &before,
            &after,
            &source,
            underlay_id,
            crate::receipt::ReceiptUndoRef::from_command("cad-request-2", 0, 1),
        );
        assert_eq!(again.replay_fingerprint, receipt.replay_fingerprint);
        assert_eq!(again.input_digest, receipt.input_digest);

        let mut moved = Transform::default();
        moved.xy = Point::new(2., 3.);
        let (moved_after, _, moved_id) =
            attach(&before, source.clone(), None, moved, true).unwrap();
        let moved_receipt = import_receipt(
            "cad.attach",
            &before,
            &moved_after,
            &source,
            moved_id,
            crate::receipt::ReceiptUndoRef::default(),
        );
        assert_ne!(moved_receipt.replay_fingerprint, receipt.replay_fingerprint);
    }

    #[test]
    fn cad_reference_source_update_receipt_marks_modified_underlay() {
        let old = prepared_source("old.dxf");
        let before = DrawingDocument::default();
        let (doc, _worksheet, underlay_id) =
            attach(&before, old.clone(), None, Transform::default(), true).unwrap();
        let source_id = doc.cad_sources[0].id;
        let new_source = prepared_source("new.dxf");
        let updated = replace_source(&doc, source_id, new_source.clone(), true).unwrap();
        let receipt = import_receipt(
            "cad.replace_source",
            &doc,
            &updated,
            &new_source,
            underlay_id,
            crate::receipt::ReceiptUndoRef::recorded_without_id(1, 2),
        );
        assert_eq!(receipt.affected.modified.len(), 1);
        assert_eq!(receipt.affected.added.len(), 0);
        assert_eq!(receipt.property_diff.modified, 1);
        let json = serde_json::to_value(&receipt).unwrap();
        assert_eq!(json["undo_ref"]["in_undo_stack"], true);
        assert!(
            json["property_diff"]["changes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["field"] == "source_sha256")
        );
    }
}
