//! Minimal SketchUp `.skp` import through the external OpenSKP converter.
//!
//! License isolation boundary: this module only spawns an external process
//! (`openskp`, MIT) and reads its stdout/files. It never links a SketchUp or
//! OpenSKP library, copies converter code into this repository, or downloads a
//! binary automatically.
//!
//! Middle format is OpenSKP's JSON export of the *native* SketchUp topology
//! (`openskp convert <in.skp> <out.json>`): original polygon faces with their
//! edge loops, inner loops as holes, vertices in inches (Z-up) and instance
//! placement matrices. Faces are never pre-triangulated: one SketchUp face
//! becomes one `PolyFace`, so quads stay quads and holed faces keep their holes.

mod pipeline;

pub use pipeline::*;

use crate::concept_mass::ConceptMassSpec;
use crate::concept_mass::surface::{PolyFace, Polyhedron};
use crate::ifc_import::{ImportReceipt, ImportStepReceipt};
use crate::model::{Point, Project, Shape, Story};
use serde::Deserialize;
use std::collections::BTreeMap;

pub const SKP_IMPORT_SCHEMA_VERSION: u32 = 1;
pub const SKP_SCOPE_PREFIX: &str = "skp_import:";
/// SketchUp stores coordinates in inches; OpenArchi stores metres.
pub const SKP_INCH_TO_METRE: f64 = 0.0254;
/// Vertex weld tolerance, aligned with `concept_mass::surface` `EPS`.
pub const SKP_WELD_TOLERANCE_M: f64 = 1e-6;
/// `Polyhedron::patches()` accepts at most 4096 vertices and 4096 faces.
pub const SKP_MAX_FACES_PER_MASS: usize = 4096;
pub const SKP_MAX_VERTICES_PER_MASS: usize = 4096;
/// `ConceptMassSpec` requires a positive envelope height of at least 1 cm.
pub const SKP_MIN_MASS_HEIGHT_M: f64 = 0.01;
/// The reference outline is a bounding rectangle; keep it above the kernel's
/// 1 cm minimum edge and 1 cm² minimum contour area.
const SKP_MIN_OUTLINE_SPAN_M: f64 = 0.05;
const MAX_INSTANCE_DEPTH: usize = 32;
const MAX_EXPANDED_INSTANCES: usize = 100_000;

#[derive(Clone, Debug, Deserialize)]
struct JsonInstance {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ref_idx: Option<i64>,
    #[serde(default)]
    matrix: Vec<f64>,
}

#[derive(Clone, Debug, Deserialize)]
struct JsonVertex {
    id: u64,
    x: f64,
    y: f64,
    z: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct JsonEdge {
    id: u64,
    v1_id: u64,
    v2_id: u64,
}

fn default_orientation() -> i32 {
    1
}

#[derive(Clone, Debug, Deserialize)]
struct JsonLoopStep {
    edge_id: u64,
    #[serde(default = "default_orientation")]
    orientation: i32,
}

#[derive(Clone, Debug, Deserialize)]
struct JsonFace {
    #[serde(default)]
    id: u64,
    #[serde(default)]
    loops: Vec<Vec<JsonLoopStep>>,
}

#[derive(Clone, Debug, Deserialize)]
struct JsonDefinition {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    vertices: Vec<JsonVertex>,
    #[serde(default)]
    edges: Vec<JsonEdge>,
    #[serde(default)]
    faces: Vec<JsonFace>,
    #[serde(default)]
    instances: Vec<JsonInstance>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum JsonDefinitions {
    Map(BTreeMap<String, JsonDefinition>),
    List(Vec<JsonDefinition>),
}

#[derive(Clone, Debug, Deserialize)]
struct JsonDocument {
    root: JsonDefinition,
    #[serde(default)]
    definitions: Option<JsonDefinitions>,
}

/// One original SketchUp face in world metres: outer loop plus hole loops.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkpFacePolygon {
    pub face_id: u64,
    pub outer: Vec<[f64; 3]>,
    pub holes: Vec<Vec<[f64; 3]>>,
}

impl SkpFacePolygon {
    pub fn max_ring_len(&self) -> usize {
        std::iter::once(self.outer.len())
            .chain(self.holes.iter().map(Vec::len))
            .max()
            .unwrap_or(0)
    }
}

/// All original faces of one placed component/group instance, world metres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkpMassSource {
    pub label: String,
    pub partition: u64,
    pub faces: Vec<SkpFacePolygon>,
}

impl SkpMassSource {
    pub fn max_face_vertices(&self) -> usize {
        self.faces
            .iter()
            .map(SkpFacePolygon::max_ring_len)
            .max()
            .unwrap_or(0)
    }
}

/// Finder-first UI path filter: accept only a regular-style `.skp` suffix
/// (case-insensitive); the converter still validates the file contents.
pub fn skp_path_allowed(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("skp"))
}

fn identity_matrix() -> [f64; 13] {
    [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1.]
}

/// SketchUp placements are a row-major 3x3 (indices 0..9), an inch translation
/// (9..12) and a folded scale factor (12).
fn fold_matrix(raw: &[f64]) -> Result<[f64; 13], String> {
    if raw.len() < 12 || raw.iter().any(|value| !value.is_finite()) {
        return Err(format!(
            "instance matrix must hold 12 finite values, got {}",
            raw.len()
        ));
    }
    let scale = raw.get(12).copied().unwrap_or(1.);
    if !scale.is_finite() || scale == 0. {
        return Err("instance matrix has a degenerate scale".into());
    }
    let mut folded = [0.; 13];
    for (index, value) in raw.iter().take(12).enumerate() {
        folded[index] = value * scale;
    }
    folded[12] = 1.;
    Ok(folded)
}

fn multiply_matrices(a: &[f64; 13], b: &[f64; 13]) -> [f64; 13] {
    let mut out = [0.; 13];
    for row in 0..3 {
        for col in 0..3 {
            out[row * 3 + col] =
                a[row * 3] * b[col] + a[row * 3 + 1] * b[3 + col] + a[row * 3 + 2] * b[6 + col];
        }
    }
    for row in 0..3 {
        out[9 + row] =
            a[row * 3] * b[9] + a[row * 3 + 1] * b[10] + a[row * 3 + 2] * b[11] + a[9 + row];
    }
    out[12] = 1.;
    out
}

fn transform_point(matrix: &[f64; 13], point: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = point;
    [
        matrix[0] * x + matrix[1] * y + matrix[2] * z + matrix[9],
        matrix[3] * x + matrix[4] * y + matrix[5] * z + matrix[10],
        matrix[6] * x + matrix[7] * y + matrix[8] * z + matrix[11],
    ]
}

fn fnv1a64(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn ordered_loop_vertices(
    loop_steps: &[JsonLoopStep],
    edges: &BTreeMap<u64, (u64, u64)>,
    face_id: u64,
) -> Result<Vec<u64>, String> {
    let mut ids: Vec<u64> = Vec::with_capacity(loop_steps.len());
    let mut expected_start: Option<u64> = None;
    for step in loop_steps {
        let Some(&(v1, v2)) = edges.get(&step.edge_id) else {
            return Err(format!(
                "face {face_id}: loop references missing edge {}",
                step.edge_id
            ));
        };
        let (start, end) = if step.orientation < 0 {
            (v2, v1)
        } else {
            (v1, v2)
        };
        if let Some(expected) = expected_start
            && expected != start
        {
            return Err(format!(
                "face {face_id}: loop is not a closed chain at edge {}",
                step.edge_id
            ));
        }
        ids.push(start);
        expected_start = Some(end);
    }
    if ids.len() < 3 {
        return Err(format!(
            "face {face_id}: loop has fewer than 3 edges ({})",
            ids.len()
        ));
    }
    if expected_start != Some(ids[0]) {
        return Err(format!("face {face_id}: loop does not close"));
    }
    Ok(ids)
}

fn world_ring(
    ids: &[u64],
    vertices: &BTreeMap<u64, [f64; 3]>,
    matrix: &[f64; 13],
    face_id: u64,
) -> Result<Vec<[f64; 3]>, String> {
    ids.iter()
        .map(|id| {
            let local = vertices
                .get(id)
                .ok_or_else(|| format!("face {face_id}: loop references missing vertex {id}"))?;
            let placed = transform_point(matrix, *local);
            Ok([
                placed[0] * SKP_INCH_TO_METRE,
                placed[1] * SKP_INCH_TO_METRE,
                placed[2] * SKP_INCH_TO_METRE,
            ])
        })
        .collect()
}

fn definition_polygons(
    definition: &JsonDefinition,
    matrix: &[f64; 13],
) -> Result<Vec<SkpFacePolygon>, String> {
    if definition.faces.is_empty() {
        return Ok(Vec::new());
    }
    let vertices: BTreeMap<u64, [f64; 3]> = definition
        .vertices
        .iter()
        .map(|vertex| (vertex.id, [vertex.x, vertex.y, vertex.z]))
        .collect();
    let edges: BTreeMap<u64, (u64, u64)> = definition
        .edges
        .iter()
        .map(|edge| (edge.id, (edge.v1_id, edge.v2_id)))
        .collect();
    let mut polygons = Vec::with_capacity(definition.faces.len());
    for face in &definition.faces {
        if face.loops.is_empty() {
            return Err(format!("face {}: has no loops", face.id));
        }
        let mut rings = Vec::with_capacity(face.loops.len());
        for loop_steps in &face.loops {
            let ids = ordered_loop_vertices(loop_steps, &edges, face.id)?;
            rings.push(world_ring(&ids, &vertices, matrix, face.id)?);
        }
        let mut rings = rings.into_iter();
        let outer = rings.next().expect("loop list is not empty");
        polygons.push(SkpFacePolygon {
            face_id: face.id,
            outer,
            holes: rings.collect(),
        });
    }
    Ok(polygons)
}

fn collect_sources(
    definition: &JsonDefinition,
    label: &str,
    path_key: &str,
    matrix: &[f64; 13],
    depth: usize,
    definitions: &BTreeMap<i64, JsonDefinition>,
    expanded: &mut usize,
    sources: &mut Vec<SkpMassSource>,
) -> Result<(), String> {
    if depth > MAX_INSTANCE_DEPTH {
        return Err("SKP component nesting exceeds the supported depth".into());
    }
    let faces = definition_polygons(definition, matrix)?;
    if !faces.is_empty() {
        sources.push(SkpMassSource {
            label: label.to_owned(),
            partition: fnv1a64(path_key),
            faces,
        });
    }
    for (index, instance) in definition.instances.iter().enumerate() {
        let Some(ref_idx) = instance.ref_idx else {
            continue;
        };
        let Some(target) = definitions.get(&ref_idx) else {
            return Err(format!(
                "instance '{}' references missing definition {ref_idx}",
                instance.name
            ));
        };
        if target.faces.is_empty() && target.instances.is_empty() {
            continue;
        }
        *expanded += 1;
        if *expanded > MAX_EXPANDED_INSTANCES {
            return Err("SKP instance expansion exceeds the supported limit".into());
        }
        let placement = fold_matrix(&instance.matrix)?;
        let next_matrix = multiply_matrices(matrix, &placement);
        let name = if instance.name.trim().is_empty() {
            if target.name.trim().is_empty() {
                format!("Component {}", target.id)
            } else {
                target.name.clone()
            }
        } else {
            instance.name.clone()
        };
        let next_label = if label.is_empty() {
            name.clone()
        } else {
            format!("{label} / {name}")
        };
        let next_key = format!("{path_key}/{index}:{}", target.id);
        collect_sources(
            target,
            &next_label,
            &next_key,
            &next_matrix,
            depth + 1,
            definitions,
            expanded,
            sources,
        )?;
    }
    Ok(())
}

/// Parse `openskp convert <in.skp> <out.json>` output into world-space native
/// face groups (metres, Z-up). Malformed topology is an error, never a silent
/// drop.
pub fn parse_skp_masses(text: &str) -> Result<Vec<SkpMassSource>, String> {
    let document: JsonDocument =
        serde_json::from_str(text).map_err(|error| format!("SKP JSON is unreadable: {error}"))?;
    let mut definitions: BTreeMap<i64, JsonDefinition> = BTreeMap::new();
    match document.definitions {
        Some(JsonDefinitions::Map(map)) => {
            for definition in map.into_values() {
                definitions.insert(definition.id, definition);
            }
        }
        Some(JsonDefinitions::List(list)) => {
            for definition in list {
                definitions.insert(definition.id, definition);
            }
        }
        None => {}
    }
    let mut sources = Vec::new();
    let mut expanded = 0usize;
    collect_sources(
        &document.root,
        "",
        "root",
        &identity_matrix(),
        0,
        &definitions,
        &mut expanded,
        &mut sources,
    )?;
    Ok(sources)
}

/// Weld coincident vertices of one mass within `SKP_WELD_TOLERANCE_M`.
struct Welder {
    vertices: Vec<[f64; 3]>,
    cells: BTreeMap<(i64, i64, i64), Vec<usize>>,
}

impl Welder {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            cells: BTreeMap::new(),
        }
    }

    fn cell(point: [f64; 3]) -> (i64, i64, i64) {
        let size = SKP_WELD_TOLERANCE_M;
        (
            (point[0] / size).floor() as i64,
            (point[1] / size).floor() as i64,
            (point[2] / size).floor() as i64,
        )
    }

    fn insert(&mut self, point: [f64; 3]) -> usize {
        let (cx, cy, cz) = Self::cell(point);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(bucket) = self.cells.get(&(cx + dx, cy + dy, cz + dz)) {
                        for &index in bucket {
                            let existing = self.vertices[index];
                            if (existing[0] - point[0]).abs() <= SKP_WELD_TOLERANCE_M
                                && (existing[1] - point[1]).abs() <= SKP_WELD_TOLERANCE_M
                                && (existing[2] - point[2]).abs() <= SKP_WELD_TOLERANCE_M
                            {
                                return index;
                            }
                        }
                    }
                }
            }
        }
        let index = self.vertices.len();
        self.vertices.push(point);
        self.cells.entry((cx, cy, cz)).or_default().push(index);
        index
    }

    fn ring(&mut self, points: &[[f64; 3]], face_id: u64) -> Result<Vec<usize>, String> {
        let mut ring: Vec<usize> = Vec::with_capacity(points.len());
        for point in points {
            let index = self.insert(*point);
            if ring.last() != Some(&index) {
                ring.push(index);
            }
        }
        while ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            return Err(format!(
                "face {face_id}: loop collapses to fewer than 3 distinct vertices"
            ));
        }
        Ok(ring)
    }
}

fn mass_spec(welder: &Welder, faces: Vec<PolyFace>) -> Result<ConceptMassSpec, String> {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for vertex in &welder.vertices {
        for axis in 0..3 {
            lo[axis] = lo[axis].min(vertex[axis]);
            hi[axis] = hi[axis].max(vertex[axis]);
        }
    }
    let height = hi[2] - lo[2];
    if !(SKP_MIN_MASS_HEIGHT_M..=100.).contains(&height) {
        return Err(format!(
            "envelope height {height:.4} m is outside the concept-mass range (0.01..=100 m)"
        ));
    }
    if !(-100. ..=100.).contains(&lo[2]) {
        return Err(format!(
            "envelope bottom {:.3} m is outside the concept-mass range (-100..=100 m)",
            lo[2]
        ));
    }
    let center_x = (lo[0] + hi[0]) * 0.5;
    let center_y = (lo[1] + hi[1]) * 0.5;
    let half_x = (hi[0] - lo[0]).max(SKP_MIN_OUTLINE_SPAN_M) * 0.5;
    let half_y = (hi[1] - lo[1]).max(SKP_MIN_OUTLINE_SPAN_M) * 0.5;
    let outline = vec![
        Point::new(center_x - half_x, center_y - half_y),
        Point::new(center_x + half_x, center_y - half_y),
        Point::new(center_x + half_x, center_y + half_y),
        Point::new(center_x - half_x, center_y + half_y),
    ];
    let polyhedron = Polyhedron {
        vertices: welder.vertices.clone(),
        faces,
    };
    let open = !polyhedron_is_closed(&polyhedron);
    Ok(ConceptMassSpec {
        outline,
        arcs: Vec::new(),
        hole_arcs: Vec::new(),
        holes: Vec::new(),
        height,
        bottom_offset: lo[2],
        deformation: Vec::new(),
        polyhedron: Some(polyhedron),
        // An open sheet is never counted as GFA/envelope; a closed group keeps
        // the ordinary solid semantics.
        exclude_from_gfa: open,
        imported_open_surface: open,
    })
}

/// Whether every welded edge has exactly two oppositely oriented face sides.
/// Open sheets, holed walls without reveals and non-manifold edges are open.
fn polyhedron_is_closed(polyhedron: &Polyhedron) -> bool {
    let mut edges: BTreeMap<(usize, usize), (usize, i64)> = BTreeMap::new();
    for face in &polyhedron.faces {
        for ring in std::iter::once(&face.outer).chain(face.holes.iter()) {
            for index in 0..ring.len() {
                let a = ring[index];
                let b = ring[(index + 1) % ring.len()];
                let key = if a < b { (a, b) } else { (b, a) };
                let entry = edges.entry(key).or_insert((0, 0));
                entry.0 += 1;
                entry.1 += if a < b { 1 } else { -1 };
            }
        }
    }
    !edges.is_empty()
        && edges
            .values()
            .all(|(count, balance)| *count == 2 && *balance == 0)
}

/// Convert one source group into concept-mass specs. Faces are chunked only
/// when the `Polyhedron` limits require it; no face is ever dropped or
/// triangulated here.
pub fn concept_mass_specs_from_source(
    source: &SkpMassSource,
) -> Result<Vec<ConceptMassSpec>, String> {
    let mut specs = Vec::new();
    let mut welder = Welder::new();
    let mut poly_faces: Vec<PolyFace> = Vec::new();
    for polygon in &source.faces {
        let mut trial = Welder {
            vertices: welder.vertices.clone(),
            cells: welder.cells.clone(),
        };
        let outer = trial.ring(&polygon.outer, polygon.face_id)?;
        let holes = polygon
            .holes
            .iter()
            .map(|hole| trial.ring(hole, polygon.face_id))
            .collect::<Result<Vec<_>, _>>()?;
        let exceeds = poly_faces.len() + 1 > SKP_MAX_FACES_PER_MASS
            || trial.vertices.len() > SKP_MAX_VERTICES_PER_MASS;
        if exceeds {
            if poly_faces.is_empty() {
                return Err(format!(
                    "face {} exceeds the concept-mass polyhedron limits",
                    polygon.face_id
                ));
            }
            specs.push(mass_spec(&welder, std::mem::take(&mut poly_faces))?);
            trial = Welder::new();
            let outer = trial.ring(&polygon.outer, polygon.face_id)?;
            let holes = polygon
                .holes
                .iter()
                .map(|hole| trial.ring(hole, polygon.face_id))
                .collect::<Result<Vec<_>, _>>()?;
            if trial.vertices.len() > SKP_MAX_VERTICES_PER_MASS {
                return Err(format!(
                    "face {} exceeds the concept-mass polyhedron limits",
                    polygon.face_id
                ));
            }
            welder = trial;
            poly_faces.push(PolyFace {
                outer,
                holes,
                partition: source.partition,
            });
        } else {
            welder = trial;
            poly_faces.push(PolyFace {
                outer,
                holes,
                partition: source.partition,
            });
        }
    }
    if !poly_faces.is_empty() {
        specs.push(mass_spec(&welder, poly_faces)?);
    }
    Ok(specs)
}

#[derive(Clone, Debug, Default)]
pub struct SkpImportBuildResult {
    pub project: Project,
    pub imported_ids: Vec<u64>,
    pub skipped: Vec<String>,
    pub mass_count: usize,
    pub open_group_count: usize,
    pub closed_group_count: usize,
    pub source_face_count: usize,
    pub max_face_vertices: usize,
    pub warnings: Vec<String>,
}

fn skp_stories(base: &Project) -> Vec<Story> {
    let mut stories: Vec<Story> = base.stories.clone();
    if stories.is_empty() {
        stories.push(Story {
            id: 0,
            name: "Ground floor".into(),
            elevation: 0.0,
        });
    }
    stories
}

/// Apply parsed source groups to a project as one batch candidate. `fresh`
/// resets stories/elements (new `.openarchi.json`); otherwise the import is
/// merged into the existing project. Elements are editable `ConceptMass`
/// envelopes; no IFC semantics are written and no `ifc_*` scope is produced.
pub fn apply_skp_masses_to_project(
    base: &Project,
    sources: &[SkpMassSource],
    fresh: bool,
) -> SkpImportBuildResult {
    let stories = skp_stories(base);
    let mut project = if fresh {
        let mut project = Project {
            name: base.name.clone(),
            stories: stories.clone(),
            elements: Vec::new(),
            next_id: 1,
            ..Project::default()
        };
        project.stories = stories.clone();
        project
    } else {
        let mut project = base.clone();
        project.stories = stories.clone();
        project
    };
    let default_story = project.stories.first().map_or(0, |story| story.id);
    let mut imported_ids = Vec::new();
    let mut skipped = Vec::new();
    let mut warnings = Vec::new();
    let mut mass_count = 0usize;
    let mut open_group_count = 0usize;
    let mut closed_group_count = 0usize;
    let mut source_face_count = 0usize;
    let mut max_face_vertices = 0usize;
    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();
    for source in sources {
        source_face_count += source.faces.len();
        max_face_vertices = max_face_vertices.max(source.max_face_vertices());
        let specs = match concept_mass_specs_from_source(source) {
            Ok(specs) => specs,
            Err(reason) => {
                skipped.push(format!("{} skipped: {reason}", source.label));
                continue;
            }
        };
        let mut group_counted = false;
        for spec in specs {
            if let Err(reason) = spec.validate() {
                skipped.push(format!("{} skipped: {reason}", source.label));
                continue;
            }
            if spec.imported_open_surface && !group_counted {
                open_group_count += 1;
                group_counted = true;
            } else if !spec.imported_open_surface && !group_counted {
                closed_group_count += 1;
                group_counted = true;
            }
            let id = project.add(
                default_story,
                crate::model::Material::Concrete,
                Shape::ConceptMass { spec },
            );
            let seen = label_counts.entry(source.label.clone()).or_insert(0);
            *seen += 1;
            let label = if *seen == 1 {
                source.label.clone()
            } else {
                format!("{} #{}", source.label, *seen)
            };
            if let Some(element) = project.elements.iter_mut().find(|element| element.id == id) {
                element.name = label;
                element.semantic_key = None;
                element.scope = Some(format!("{SKP_SCOPE_PREFIX}{}", source.label));
            }
            imported_ids.push(id);
            mass_count += 1;
        }
    }
    if imported_ids.is_empty() && !sources.is_empty() {
        warnings.push("no SKP source group could be added to the project".into());
    }
    SkpImportBuildResult {
        project,
        imported_ids,
        skipped,
        mass_count,
        open_group_count,
        closed_group_count,
        source_face_count,
        max_face_vertices,
        warnings,
    }
}

pub(super) fn push_step(
    receipt: &mut ImportReceipt,
    step: &str,
    ok: bool,
    exit_code: Option<i32>,
    timed_out: bool,
    message: String,
) {
    receipt.steps.push(ImportStepReceipt {
        step: step.into(),
        ok,
        exit_code,
        timed_out,
        message,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3 as V;
    use std::path::PathBuf;
    use std::time::Duration;

    fn box_json(matrix_translation_inches: f64) -> String {
        let vertices = [
            [0., 0., 0.],
            [10., 0., 0.],
            [10., 10., 0.],
            [0., 10., 0.],
            [0., 0., 10.],
            [10., 0., 10.],
            [10., 10., 10.],
            [0., 10., 10.],
        ];
        let vertex_json: Vec<String> = vertices
            .iter()
            .enumerate()
            .map(|(i, v)| format!(r#"{{"id":{i},"x":{},"y":{},"z":{}}}"#, v[0], v[1], v[2]))
            .collect();
        let edges = [
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 0),
            (4, 5),
            (5, 6),
            (6, 7),
            (7, 4),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let edge_json: Vec<String> = edges
            .iter()
            .enumerate()
            .map(|(i, (a, b))| format!(r#"{{"id":{i},"v1_id":{a},"v2_id":{b}}}"#))
            .collect();
        let loops: [[(u32, i32); 4]; 6] = [
            [(3, -1), (2, -1), (1, -1), (0, -1)],
            [(4, 1), (5, 1), (6, 1), (7, 1)],
            [(0, 1), (9, 1), (4, -1), (8, -1)],
            [(1, 1), (10, 1), (5, -1), (9, -1)],
            [(2, 1), (11, 1), (6, -1), (10, -1)],
            [(3, 1), (8, 1), (7, -1), (11, -1)],
        ];
        let face_json: Vec<String> = loops
            .iter()
            .enumerate()
            .map(|(i, steps)| {
                let steps: Vec<String> = steps
                    .iter()
                    .map(|(edge, orientation)| {
                        format!(r#"{{"edge_id":{edge},"orientation":{orientation}}}"#)
                    })
                    .collect();
                format!(r#"{{"id":{},"loops":[[{}]]}}"#, 100 + i, steps.join(","))
            })
            .collect();
        format!(
            r#"{{"root":{{"id":0,"name":"ROOT_MODEL","vertices":[],"edges":[],"faces":[],"instances":[{{"name":"Box","ref_idx":10,"matrix":[1,0,0,0,1,0,0,0,1,{matrix_translation_inches},0,0,1]}}]}},"definitions":{{"10":{{"id":10,"name":"Box def","vertices":[{}],"edges":[{}],"faces":[{}],"instances":[]}}}}}}"#,
            vertex_json.join(","),
            edge_json.join(","),
            face_json.join(",")
        )
    }

    #[test]
    fn native_faces_stay_polygons_and_instance_matrix_scales_inches_to_metres() {
        let sources = parse_skp_masses(&box_json(100.)).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].label, "Box");
        assert_eq!(sources[0].faces.len(), 6);
        for face in &sources[0].faces {
            assert_eq!(face.outer.len(), 4, "a quad must stay a quad");
            assert!(face.holes.is_empty());
        }
        assert_eq!(sources[0].max_face_vertices(), 4);
        // 10 in cube == 0.254 m; translated by 100 in == 2.54 m on X.
        let xs: Vec<f64> = sources[0]
            .faces
            .iter()
            .flat_map(|face| face.outer.iter().map(|p| p[0]))
            .collect();
        assert!((xs.iter().copied().fold(f64::INFINITY, f64::min) - 2.54).abs() < 1e-9);
        assert!((xs.iter().copied().fold(f64::NEG_INFINITY, f64::max) - 2.794).abs() < 1e-9);
    }

    #[test]
    fn holed_face_keeps_its_inner_loops() {
        let text = r#"{
            "root":{"id":0,"name":"ROOT_MODEL","vertices":[],"edges":[],"faces":[],"instances":[
                {"name":"Wall","ref_idx":1,"matrix":[1,0,0,0,1,0,0,0,1,0,0,0,1]}
            ]},
            "definitions":{"1":{"id":1,"name":"Wall","vertices":[
                {"id":0,"x":0,"y":0,"z":0},{"id":1,"x":100,"y":0,"z":0},
                {"id":2,"x":100,"y":0,"z":100},{"id":3,"x":0,"y":0,"z":100},
                {"id":4,"x":25,"y":0,"z":25},{"id":5,"x":25,"y":0,"z":75},
                {"id":6,"x":75,"y":0,"z":75},{"id":7,"x":75,"y":0,"z":25}],
                "edges":[
                    {"id":0,"v1_id":0,"v2_id":1},{"id":1,"v1_id":1,"v2_id":2},
                    {"id":2,"v1_id":2,"v2_id":3},{"id":3,"v1_id":3,"v2_id":0},
                    {"id":4,"v1_id":4,"v2_id":5},{"id":5,"v1_id":5,"v2_id":6},
                    {"id":6,"v1_id":6,"v2_id":7},{"id":7,"v1_id":7,"v2_id":4}],
                "faces":[{"id":9,"loops":[
                    [{"edge_id":0,"orientation":1},{"edge_id":1,"orientation":1},
                     {"edge_id":2,"orientation":1},{"edge_id":3,"orientation":1}],
                    [{"edge_id":4,"orientation":1},{"edge_id":5,"orientation":1},
                     {"edge_id":6,"orientation":1},{"edge_id":7,"orientation":1}]
                ]}],
                "instances":[]}}
        }"#;
        let sources = parse_skp_masses(text).unwrap();
        let face = &sources[0].faces[0];
        assert_eq!(face.outer.len(), 4);
        assert_eq!(face.holes.len(), 1);
        assert_eq!(face.holes[0].len(), 4);
        assert_eq!(face.max_ring_len(), 4);
    }

    #[test]
    fn open_loop_or_missing_edge_is_an_error_not_a_silent_drop() {
        let broken = box_json(0.).replace(
            r#"{"edge_id":1,"orientation":1}"#,
            r#"{"edge_id":1,"orientation":-1}"#,
        );
        let error = parse_skp_masses(&broken).unwrap_err();
        assert!(error.contains("not a closed chain"), "{error}");
    }

    #[test]
    fn welded_quad_face_becomes_one_poly_face_and_validates_as_editable_mass() {
        let sources = parse_skp_masses(&box_json(0.)).unwrap();
        let specs = concept_mass_specs_from_source(&sources[0]).unwrap();
        assert_eq!(specs.len(), 1);
        let spec = &specs[0];
        let poly = spec.polyhedron.as_ref().unwrap();
        assert_eq!(poly.faces.len(), 6, "six native faces, never triangulated");
        assert!(poly.faces.iter().all(|face| face.outer.len() == 4));
        assert_eq!(poly.vertices.len(), 8, "shared corners weld once");
        assert!((spec.height - 0.254).abs() < 1e-9);
        assert!(spec.bottom_offset.abs() < 1e-9);
        spec.validate().expect("closed box mass validates");

        let built = apply_skp_masses_to_project(&Project::default(), &sources, true);
        assert_eq!(built.imported_ids.len(), 1);
        assert!(built.skipped.is_empty(), "{:?}", built.skipped);
        built.project.validate().expect("project validates");
        let element = built
            .project
            .elements
            .iter()
            .find(|element| element.id == built.imported_ids[0])
            .unwrap();
        assert!(matches!(element.shape, Shape::ConceptMass { .. }));
        assert_eq!(element.semantic_key, None);
        let scope = element.scope.as_deref().unwrap();
        assert!(scope.starts_with(SKP_SCOPE_PREFIX), "{scope}");
        assert!(!scope.starts_with("ifc_"), "{scope}");
        assert!(!crate::ifc_import::is_imported_proxy(element));

        // Editing proof: split one native quad face along its mid-line.
        let patches = spec.polyhedron.as_ref().unwrap().patches().unwrap();
        let (index, face) = patches
            .iter()
            .enumerate()
            .find(|(_, face)| face.outer.len() == 4 && face.holes.is_empty())
            .unwrap();
        let a = (face.outer[0] + face.outer[1]) * 0.5;
        let b = (face.outer[2] + face.outer[3]) * 0.5;
        let edited = crate::concept_mass::surface::split_face(element, index, [a, b])
            .expect("native polygon face must be splittable");
        let edited_patches = crate::concept_mass::surface::promote(&edited)
            .unwrap()
            .patches()
            .unwrap();
        assert_eq!(edited_patches.len(), 7, "one quad became two faces");
    }

    #[test]
    fn concept_mass_spec_roundtrips_through_json() {
        let sources = parse_skp_masses(&box_json(0.)).unwrap();
        let spec = concept_mass_specs_from_source(&sources[0])
            .unwrap()
            .remove(0);
        let json = serde_json::to_string(&spec).unwrap();
        let back: ConceptMassSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back, spec);
    }

    #[test]
    fn flat_sheet_reports_an_explicit_reason_instead_of_silently_dropping() {
        let text = r#"{
            "root":{"id":0,"name":"ROOT_MODEL","faces":[],"instances":[
                {"name":"Sheet","ref_idx":1,"matrix":[1,0,0,0,1,0,0,0,1,0,0,0,1]}
            ]},
            "definitions":{"1":{"id":1,"name":"Sheet","vertices":[
                {"id":0,"x":0,"y":0,"z":0},{"id":1,"x":100,"y":0,"z":0},
                {"id":2,"x":100,"y":100,"z":0},{"id":3,"x":0,"y":100,"z":0}],
                "edges":[{"id":0,"v1_id":0,"v2_id":1},{"id":1,"v1_id":1,"v2_id":2},
                         {"id":2,"v1_id":2,"v2_id":3},{"id":3,"v1_id":3,"v2_id":0}],
                "faces":[{"id":5,"loops":[[{"edge_id":0,"orientation":1},
                    {"edge_id":1,"orientation":1},{"edge_id":2,"orientation":1},
                    {"edge_id":3,"orientation":1}]]}],
                "instances":[]}}
        }"#;
        let sources = parse_skp_masses(text).unwrap();
        let error = concept_mass_specs_from_source(&sources[0]).unwrap_err();
        assert!(error.contains("envelope height"), "{error}");
    }

    #[test]
    fn unmarked_open_quad_still_takes_the_closed_shell_contract() {
        let spec = ConceptMassSpec {
            outline: vec![
                Point::new(0., 0.),
                Point::new(1., 0.),
                Point::new(1., 1.),
                Point::new(0., 1.),
            ],
            arcs: Vec::new(),
            hole_arcs: Vec::new(),
            holes: Vec::new(),
            height: 1.,
            bottom_offset: 0.,
            deformation: Vec::new(),
            polyhedron: Some(Polyhedron {
                vertices: vec![[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
                faces: vec![PolyFace {
                    outer: vec![0, 1, 2, 3],
                    holes: Vec::new(),
                    partition: 1,
                }],
            }),
            exclude_from_gfa: false,
            imported_open_surface: false,
        };
        assert_eq!(
            spec.validate().unwrap_err(),
            "Invalid concept mass deformation",
            "unmarked concept masses keep the closed-shell/positive-volume contract"
        );
        let mut project = Project::default();
        let _ = project.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass { spec },
        );
        assert!(
            project.validate().is_err(),
            "project validation must still refuse an unmarked open shell"
        );
    }

    fn fixture_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/skp_probe/modern_house.skp")
    }

    fn open_quad_source() -> SkpMassSource {
        let text = r#"{
            "root":{"id":0,"name":"ROOT_MODEL","faces":[],"instances":[
                {"name":"Sheet","ref_idx":1,"matrix":[1,0,0,0,1,0,0,0,1,0,0,0,1]}
            ]},
            "definitions":{"1":{"id":1,"name":"Sheet","vertices":[
                {"id":0,"x":0,"y":0,"z":0},{"id":1,"x":100,"y":0,"z":0},
                {"id":2,"x":100,"y":100,"z":0},{"id":3,"x":0,"y":100,"z":0},
                {"id":4,"x":0,"y":0,"z":100},{"id":5,"x":100,"y":0,"z":100}],
                "edges":[{"id":0,"v1_id":0,"v2_id":1},{"id":1,"v1_id":1,"v2_id":2},
                         {"id":2,"v1_id":2,"v2_id":3},{"id":3,"v1_id":3,"v2_id":0},
                         {"id":5,"v1_id":1,"v2_id":5},{"id":6,"v1_id":5,"v2_id":4},
                         {"id":7,"v1_id":4,"v2_id":0}],
                "faces":[
                    {"id":5,"loops":[[{"edge_id":0,"orientation":1},
                        {"edge_id":1,"orientation":1},{"edge_id":2,"orientation":1},
                        {"edge_id":3,"orientation":1}]]},
                    {"id":6,"loops":[[{"edge_id":0,"orientation":1},
                        {"edge_id":5,"orientation":1},{"edge_id":6,"orientation":1},
                        {"edge_id":7,"orientation":1}]]}
                ],
                "instances":[]}}
        }"#;
        parse_skp_masses(text).unwrap().remove(0)
    }

    #[test]
    fn marked_open_surface_validates_with_zero_volume_and_is_excluded_from_mass_metrics() {
        let source = open_quad_source();
        let mut specs = concept_mass_specs_from_source(&source).unwrap();
        assert_eq!(specs.len(), 1);
        let spec = specs.remove(0);
        assert!(spec.imported_open_surface);
        assert!(spec.exclude_from_gfa);
        spec.validate().expect("marked open surface validates");
        let mut project = Project::default();
        let id = project.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass { spec: spec.clone() },
        );
        let element = project
            .elements
            .iter()
            .find(|element| element.id == id)
            .unwrap();
        let g = crate::concept_mass::derive(element, 0.).expect("open surface derive");
        assert_eq!(g.volume_m3, 0.);
        assert_eq!(
            g.volume_source,
            crate::derived_geometry::VolumeSource::OpenSurface
        );
        assert!(!g.caps.is_empty());
        let mut project = Project::default();
        let _ = project.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass { spec },
        );
        project.validate().expect("project validates");
        let metrics = crate::design_process::MassMetrics::from_elements(&project.elements).unwrap();
        assert_eq!(metrics.masses, 0, "open surfaces are not GFA masses");
        assert_eq!(metrics.envelope_volume_sum_m3, 0.);
        assert_eq!(metrics.footprint_sum_m2, 0.);
    }

    /// Real-converter check with the OpenSKP MIT sample fixture.
    #[test]
    #[ignore = "requires external openskp CLI (set OPENARCHI_SKP_CLI or install openskp)"]
    fn modern_house_fixture_imports_upright() {
        let fixture = fixture_path();
        let converter = std::env::var_os(SKP_CONVERTER_ENV).map(PathBuf::from);
        let run = import_skp_file(
            &fixture,
            converter.as_deref(),
            Duration::from_secs(120),
            None,
            true,
        )
        .expect("skp import");
        eprintln!(
            "SKP e2e: masses={} faces={} max_face_vertices={} imported={} skipped={} by_type={:?}",
            run.mass_count,
            run.source_face_count,
            run.max_face_vertices,
            run.imported_ids.len(),
            run.receipt.skipped_mesh_proxy_count,
            run.receipt.mesh_only_by_type
        );
        assert_eq!(run.receipt.status, "imported", "{:?}", run.receipt.steps);
        assert_eq!(run.receipt.skipped_mesh_proxy_count, 0);
        assert_eq!(
            run.source_face_count, 202,
            "every native face is accounted for"
        );
        assert_eq!(run.imported_ids.len(), 7, "one mass per placed group");
        assert_eq!(run.max_face_vertices, 4);
        let project = run.project.expect("project");
        project.validate().expect("project validates");
        let mut faces = 0usize;
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut open = 0usize;
        for element in &project.elements {
            let Shape::ConceptMass { spec } = &element.shape else {
                panic!("only concept masses are imported");
            };
            let poly = spec.polyhedron.as_ref().expect("polyhedron present");
            faces += poly.faces.len();
            if spec.imported_open_surface {
                open += 1;
                assert!(spec.exclude_from_gfa);
            }
            for vertex in &poly.vertices {
                lo = lo.min(vertex[2]);
                hi = hi.max(vertex[2]);
            }
            assert_eq!(element.semantic_key, None);
            let scope = element.scope.as_deref().unwrap();
            assert!(scope.starts_with(SKP_SCOPE_PREFIX), "{scope}");
            assert!(!crate::ifc_import::is_imported_proxy(element));
        }
        assert_eq!(
            faces, 202,
            "no native face was dropped or triangulated away"
        );
        assert_eq!(
            open, 5,
            "Site/Living block/Front door/Studio/Deck are open sheets"
        );
        assert!(hi - lo > 2.0, "height must exceed 2 m: {lo}..{hi}");
        assert!(lo.abs() < 0.05, "ground sits at Z ~ 0: {lo}..{hi}");

        // Editing proof on an imported open surface: a native quad (>3 vertices)
        // is a PlanarFace and can be split.
        let element = project
            .elements
            .iter()
            .find(|element| {
                matches!(&element.shape, Shape::ConceptMass { spec } if spec.imported_open_surface)
            })
            .expect("an open-surface mass exists");
        let Shape::ConceptMass { spec } = &element.shape else {
            unreachable!()
        };
        let patches = spec.polyhedron.as_ref().unwrap().patches().unwrap();
        let (index, face) = patches
            .iter()
            .enumerate()
            .find(|(_, face)| face.outer.len() > 3 && face.holes.is_empty())
            .expect("a native polygon face with more than 3 vertices exists");
        assert!(patches.iter().any(|face| face.outer.len() > 3));
        let a = (face.outer[0] + face.outer[1]) * 0.5;
        let b = (face.outer[2] + face.outer[3]) * 0.5;
        let edited = crate::concept_mass::surface::split_face(element, index, [a, b])
            .expect("imported native polygon face must be splittable");
        let edited_patches = crate::concept_mass::surface::promote(&edited)
            .unwrap()
            .patches()
            .unwrap();
        assert_eq!(edited_patches.len(), patches.len() + 1);
        assert!(
            run.receipt
                .tool
                .as_ref()
                .is_some_and(|tool| tool.license.contains("MIT")),
            "{:?}",
            run.receipt.tool
        );
    }
}
