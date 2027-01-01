//! CPU-precomputed display geometry derived from the structured IFC Brep
//! semantic layer. The semantic Brep topology stays untouched; this cache only
//! holds GPU-projection triangles (or a simplified bounding box for huge parts).

use crate::ifc_semantic::{IfcBrepFace, IfcBrepGeometry, IfcSemanticLayer};
use crate::model::{Element, Project, Story};
use geo::{Coord, LineString, Polygon, TriangulateEarcut};
use glam::DVec3;
use std::collections::{BTreeMap, BTreeSet};

pub const BREP_DISPLAY_TRIANGLE_LIMIT: usize = 200_000;
const BOX_EPS: f64 = 1e-4;

#[derive(Clone, Debug, Default)]
pub struct IfcBrepDisplayCache {
    pub items: Vec<IfcBrepDisplayItem>,
    pub brep_display_count: usize,
    pub simplified_display_count: usize,
    by_global: BTreeMap<String, usize>,
    by_ifc_id: BTreeMap<u64, usize>,
}

impl PartialEq for IfcBrepDisplayCache {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items
            && self.brep_display_count == other.brep_display_count
            && self.simplified_display_count == other.simplified_display_count
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IfcBrepDisplayItem {
    pub global_id: Option<String>,
    pub ifc_id: Option<u64>,
    pub entity_type: String,
    pub name: Option<String>,
    pub story_id: Option<u32>,
    pub simplified: bool,
    /// True when the OA Morph element is only a pickable bounding-box
    /// placeholder for Brep-only IFC content (display/data keep real geometry).
    pub placeholder: bool,
    pub triangles: Vec<[[f64; 3]; 3]>,
    /// Precomputed feature edges (boundary + crease > 20 degrees); empty for
    /// simplified bounding-box placeholders.
    pub edges: Vec<[[f64; 3]; 2]>,
}

impl IfcBrepDisplayCache {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn item_for_element(&self, element: &Element) -> Option<&IfcBrepDisplayItem> {
        if let Some(global_id) = element.semantic_key.as_deref() {
            if let Some(index) = self.by_global.get(global_id) {
                return self.items.get(*index);
            }
            if let Ok(ifc_id) = global_id.parse::<u64>()
                && let Some(index) = self.by_ifc_id.get(&ifc_id)
            {
                return self.items.get(*index);
            }
        }
        None
    }

    pub fn item_by_global(&self, global_id: &str) -> Option<&IfcBrepDisplayItem> {
        self.by_global
            .get(global_id)
            .and_then(|index| self.items.get(*index))
    }

    pub fn build(semantics: &IfcSemanticLayer, stories: &[Story]) -> Self {
        if semantics.is_empty() {
            return Self::default();
        }
        use crate::ifc_semantic::IfcSpatialNode;
        fn find_spatial<'a>(nodes: &'a [IfcSpatialNode], id: u64) -> Option<&'a IfcSpatialNode> {
            for node in nodes {
                if node.ifc_id == Some(id) {
                    return Some(node);
                }
                if let Some(found) = find_spatial(&node.children, id) {
                    return Some(found);
                }
            }
            None
        }
        let story_by_name: BTreeMap<&str, u32> =
            stories.iter().map(|s| (s.name.as_str(), s.id)).collect();
        let default_story = stories.first().map(|s| s.id);
        let mut element_story: BTreeMap<u64, u32> = BTreeMap::new();
        for relation in &semantics.relationships {
            if relation.kind != "IfcRelContainedInSpatialStructure" {
                continue;
            }
            let Some(storey_id) = relation.relating_id else {
                continue;
            };
            let Some(node) = find_spatial(&semantics.spatial, storey_id) else {
                continue;
            };
            let Some(name) = node.name.as_deref() else {
                continue;
            };
            let Some(&story_id) = story_by_name.get(name) else {
                continue;
            };
            for element_id in &relation.related_ids {
                element_story.entry(*element_id).or_insert(story_id);
            }
        }
        let mut items = Vec::new();
        let mut brep_display_count = 0usize;
        let mut simplified_display_count = 0usize;
        for element in &semantics.elements {
            if element.breps.is_empty() || element.entity_type == "IfcOpeningElement" {
                continue;
            }
            let story_id = element
                .ifc_id
                .and_then(|id| element_story.get(&id).copied())
                .or(default_story);
            let estimated = estimated_triangles(&element.breps);
            let (triangles, simplified) = if estimated > BREP_DISPLAY_TRIANGLE_LIMIT {
                simplified_display_count += 1;
                (bounding_box_triangles(&element.breps), true)
            } else {
                brep_display_count += 1;
                (triangulate_breps(&element.breps), false)
            };
            if triangles.is_empty() {
                if !simplified {
                    brep_display_count = brep_display_count.saturating_sub(1);
                }
                simplified_display_count += 1;
                items.push(IfcBrepDisplayItem {
                    global_id: element.global_id.clone(),
                    ifc_id: element.ifc_id,
                    entity_type: element.entity_type.clone(),
                    name: element.name.clone(),
                    story_id,
                    simplified: true,
                    placeholder: false,
                    triangles: bounding_box_triangles(&element.breps),
                    edges: Vec::new(),
                });
                continue;
            }
            let edges = if simplified {
                Vec::new()
            } else {
                extract_feature_edges(&triangles)
            };
            items.push(IfcBrepDisplayItem {
                global_id: element.global_id.clone(),
                ifc_id: element.ifc_id,
                entity_type: element.entity_type.clone(),
                name: element.name.clone(),
                story_id,
                simplified,
                placeholder: false,
                triangles,
                edges,
            });
        }
        let mut by_global = BTreeMap::new();
        let mut by_ifc_id = BTreeMap::new();
        for (index, item) in items.iter().enumerate() {
            if let Some(global_id) = item.global_id.as_ref() {
                by_global.entry(global_id.clone()).or_insert(index);
            }
            if let Some(ifc_id) = item.ifc_id {
                by_ifc_id.entry(ifc_id).or_insert(index);
            }
        }
        Self {
            items,
            brep_display_count,
            simplified_display_count,
            by_global,
            by_ifc_id,
        }
    }
}

fn estimated_triangles(breps: &[IfcBrepGeometry]) -> usize {
    breps
        .iter()
        .flat_map(|brep| brep.faces.iter())
        .map(|face| {
            face.bounds
                .iter()
                .map(|bound| bound.vertices.len().saturating_sub(2))
                .sum::<usize>()
        })
        .sum()
}

fn bounding_box_triangles(breps: &[IfcBrepGeometry]) -> Vec<[[f64; 3]; 3]> {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for brep in breps {
        for vertex in &brep.vertices {
            let p = DVec3::from_array(*vertex);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return Vec::new();
    }
    for axis in 0..3 {
        if hi[axis] - lo[axis] < BOX_EPS {
            lo[axis] -= BOX_EPS * 0.5;
            hi[axis] += BOX_EPS * 0.5;
        }
    }
    let corners = [
        DVec3::new(lo.x, lo.y, lo.z),
        DVec3::new(hi.x, lo.y, lo.z),
        DVec3::new(hi.x, hi.y, lo.z),
        DVec3::new(lo.x, hi.y, lo.z),
        DVec3::new(lo.x, lo.y, hi.z),
        DVec3::new(hi.x, lo.y, hi.z),
        DVec3::new(hi.x, hi.y, hi.z),
        DVec3::new(lo.x, hi.y, hi.z),
    ];
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    faces
        .into_iter()
        .map(|[a, b, c]| {
            [
                [corners[a].x, corners[a].y, corners[a].z],
                [corners[b].x, corners[b].y, corners[b].z],
                [corners[c].x, corners[c].y, corners[c].z],
            ]
        })
        .collect()
}

pub const BREP_FEATURE_EDGE_ANGLE_DEGREES: f64 = 20.0;

/// O(n) feature-edge extraction from display triangles: boundary edges
/// (one adjacent triangle) plus crease edges whose adjacent face normals
/// differ by more than 20 degrees. Vertices are welded by 1 micrometre keys.
pub fn extract_feature_edges(triangles: &[[[f64; 3]; 3]]) -> Vec<[[f64; 3]; 2]> {
    let key = |p: [f64; 3]| -> [i64; 3] {
        [
            (p[0] * 1_000_000.).round() as i64,
            (p[1] * 1_000_000.).round() as i64,
            (p[2] * 1_000_000.).round() as i64,
        ]
    };
    let mut vertices: Vec<DVec3> = Vec::new();
    let mut vertex_ids: BTreeMap<[i64; 3], u32> = BTreeMap::new();
    let mut normals: Vec<Option<DVec3>> = Vec::with_capacity(triangles.len());
    let mut adjacency: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for (index, triangle) in triangles.iter().enumerate() {
        let mut ids = [0u32; 3];
        for (slot, point) in triangle.iter().enumerate() {
            let key = key(*point);
            let id = if let Some(id) = vertex_ids.get(&key) {
                *id
            } else {
                let id = vertices.len() as u32;
                vertices.push(DVec3::from_array(*point));
                vertex_ids.insert(key, id);
                id
            };
            ids[slot] = id;
        }
        let [a, b, c] = triangle.map(DVec3::from_array);
        let normal = (b - a).cross(c - a);
        normals.push((normal.length_squared() > 1e-24).then(|| normal.normalize()));
        if ids[0] == ids[1] || ids[1] == ids[2] || ids[2] == ids[0] {
            continue;
        }
        for i in 0..3 {
            let (u, v) = (ids[i], ids[(i + 1) % 3]);
            let edge_key = if u < v { (u, v) } else { (v, u) };
            adjacency.entry(edge_key).or_default().push(index);
        }
    }
    let cos_threshold = BREP_FEATURE_EDGE_ANGLE_DEGREES.to_radians().cos();
    adjacency
        .into_iter()
        .filter_map(|((a, b), adjacent)| {
            let keep = match adjacent.as_slice() {
                [face] => normals.get(*face).copied().flatten().is_some(),
                [first, second] => match (
                    normals.get(*first).copied().flatten(),
                    normals.get(*second).copied().flatten(),
                ) {
                    (Some(n1), Some(n2)) => n1.dot(n2) < cos_threshold,
                    _ => true,
                },
                _ => true,
            };
            keep.then(|| {
                [
                    vertices[a as usize].to_array(),
                    vertices[b as usize].to_array(),
                ]
            })
        })
        .collect()
}

fn triangulate_breps(breps: &[IfcBrepGeometry]) -> Vec<[[f64; 3]; 3]> {
    let mut triangles = Vec::new();
    for brep in breps {
        for face in &brep.faces {
            triangulate_face(&brep.vertices, face, &mut triangles);
        }
    }
    triangles
}

fn triangulate_face(vertices: &[[f64; 3]], face: &IfcBrepFace, out: &mut Vec<[[f64; 3]; 3]>) {
    let Some(outer_bound) = face
        .bounds
        .iter()
        .find(|bound| bound.outer)
        .or_else(|| face.bounds.first())
    else {
        return;
    };
    let collect = |bound: &crate::ifc_semantic::IfcBrepBound| -> Vec<DVec3> {
        bound
            .vertices
            .iter()
            .filter_map(|index| vertices.get(*index as usize))
            .map(|p| DVec3::from_array(*p))
            .collect()
    };
    let outer = collect(outer_bound);
    if outer.len() < 3 {
        return;
    }
    let origin = outer[0];
    let mut normal = DVec3::ZERO;
    for i in 1..outer.len() - 1 {
        let n = (outer[i] - origin).cross(outer[i + 1] - origin);
        if n.length_squared() > 1e-18 {
            normal = n.normalize();
            break;
        }
    }
    if normal == DVec3::ZERO {
        return;
    }
    let u = {
        let mut found = DVec3::ZERO;
        for i in 1..outer.len() {
            let candidate = outer[i] - origin;
            if candidate.length_squared() > 1e-18 {
                found = candidate.normalize();
                break;
            }
        }
        found
    };
    if u == DVec3::ZERO {
        return;
    }
    let v = normal.cross(u);
    let project = |p: DVec3| -> (f64, f64) {
        let d = p - origin;
        (d.dot(u), d.dot(v))
    };
    let mut known: Vec<(DVec2Like, DVec3)> = Vec::new();
    let mut outer_2d = Vec::new();
    for p in &outer {
        let q = project(*p);
        known.push((q, *p));
        outer_2d.push(q);
    }
    let mut holes_2d = Vec::new();
    for bound in &face.bounds {
        if std::ptr::eq(bound, outer_bound) {
            continue;
        }
        let hole = collect(bound);
        if hole.len() < 3 {
            continue;
        }
        let mut ring = Vec::new();
        for p in &hole {
            let q = project(*p);
            known.push((q, *p));
            ring.push(q);
        }
        holes_2d.push(ring);
    }
    let line = |ring: &[(f64, f64)]| -> LineString<f64> {
        let mut coords: Vec<Coord<f64>> =
            ring.iter().map(|(x, y)| Coord { x: *x, y: *y }).collect();
        if let Some(first) = coords.first().copied() {
            coords.push(first);
        }
        LineString(coords)
    };
    let polygon = Polygon::new(
        line(&outer_2d),
        holes_2d.iter().map(|hole| line(hole)).collect(),
    );
    for triangle in polygon.earcut_triangles() {
        let mapped: Vec<DVec3> = triangle
            .to_array()
            .into_iter()
            .map(|coord| {
                known
                    .iter()
                    .min_by(|a, b| {
                        let da = (a.0.0 - coord.x).powi(2) + (a.0.1 - coord.y).powi(2);
                        let db = (b.0.0 - coord.x).powi(2) + (b.0.1 - coord.y).powi(2);
                        da.total_cmp(&db)
                    })
                    .map_or(origin, |(_, p)| *p)
            })
            .collect();
        let [a, b, c] = [mapped[0], mapped[1], mapped[2]];
        let cross = (b - a).cross(c - a);
        if cross.length_squared() <= 1e-24 {
            continue;
        }
        let mut tri = [a, b, c];
        if cross.dot(normal) < 0. {
            tri.swap(1, 2);
        }
        out.push(tri.map(|p| [p.x, p.y, p.z]));
    }
}

type DVec2Like = (f64, f64);

/// Lightweight pickable Mesh placeholder for a Brep-only semantic element.
/// The displayed surface still comes from the Brep display cache.
pub fn bounding_box_morph_spec(
    item: &IfcBrepDisplayItem,
    story_elevation: f64,
) -> Option<crate::morph::MorphSpec> {
    let mut lo = DVec3::splat(f64::INFINITY);
    let mut hi = DVec3::splat(f64::NEG_INFINITY);
    for triangle in &item.triangles {
        for p in triangle {
            let p = DVec3::from_array(*p);
            lo = lo.min(p);
            hi = hi.max(p);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    for axis in 0..3 {
        if hi[axis] - lo[axis] < BOX_EPS {
            lo[axis] -= BOX_EPS * 0.5;
            hi[axis] += BOX_EPS * 0.5;
        }
    }
    lo.z -= story_elevation;
    hi.z -= story_elevation;
    let corners = [
        [lo.x, lo.y, lo.z],
        [hi.x, lo.y, lo.z],
        [hi.x, hi.y, lo.z],
        [lo.x, hi.y, lo.z],
        [lo.x, lo.y, hi.z],
        [hi.x, lo.y, hi.z],
        [hi.x, hi.y, hi.z],
        [lo.x, hi.y, hi.z],
    ];
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let spec = crate::morph::MorphSpec {
        vertices: corners.to_vec(),
        faces: faces.to_vec(),
    };
    spec.validate_input().ok().map(|()| spec)
}

pub fn is_placeholder_element(cache: &IfcBrepDisplayCache, element: &Element) -> bool {
    cache
        .item_for_element(element)
        .is_some_and(|item| item.placeholder)
}

impl Project {
    pub fn rebuild_ifc_brep_display_cache(&mut self) {
        let mut cache = IfcBrepDisplayCache::build(&self.ifc_semantics, &self.stories);
        // A saved/reloaded project has no transient placeholder flag; infer it
        // only for imported Morph elements whose authored geometry is exactly
        // the 8-vertex/12-face bounding box stored beside the display cache.
        for element in &self.elements {
            if !element
                .scope
                .as_deref()
                .is_some_and(|scope| scope.starts_with("ifc_"))
            {
                continue;
            }
            let crate::model::Shape::Morph { spec } = &element.shape else {
                continue;
            };
            if spec.vertices.len() != 8 || spec.faces.len() != 12 {
                continue;
            }
            let Some(global_id) = element.semantic_key.as_deref() else {
                continue;
            };
            let Some(index) = cache.by_global.get(global_id).copied() else {
                continue;
            };
            let elevation = self.elevation(element.story);
            let Some(item) = cache.items.get(index) else {
                continue;
            };
            let mut morphology_lo = [f64::INFINITY; 3];
            let mut morphology_hi = [f64::NEG_INFINITY; 3];
            for vertex in &spec.vertices {
                let p = [vertex[0], vertex[1], vertex[2] + elevation];
                for axis in 0..3 {
                    morphology_lo[axis] = morphology_lo[axis].min(p[axis]);
                    morphology_hi[axis] = morphology_hi[axis].max(p[axis]);
                }
            }
            let mut display_lo = [f64::INFINITY; 3];
            let mut display_hi = [f64::NEG_INFINITY; 3];
            for triangle in &item.triangles {
                for point in triangle {
                    for axis in 0..3 {
                        display_lo[axis] = display_lo[axis].min(point[axis]);
                        display_hi[axis] = display_hi[axis].max(point[axis]);
                    }
                }
            }
            if (0..3).all(|axis| {
                (morphology_lo[axis] - display_lo[axis]).abs() < 1e-4
                    && (morphology_hi[axis] - display_hi[axis]).abs() < 1e-4
            }) {
                cache.items[index].placeholder = true;
            }
        }
        self.ifc_brep_display = cache;
    }
}

#[allow(dead_code)]
fn _unused(_: BTreeSet<u64>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ifc_semantic::{
        IfcBrepBound, IfcBrepFace, IfcBrepGeometry, IfcSemanticElement, IfcSemanticLayer,
        IfcSemanticRelation, IfcSpatialNode,
    };
    use crate::model::Story;

    fn layer_with_face(vertices: Vec<[f64; 3]>, bounds: Vec<IfcBrepBound>) -> IfcSemanticLayer {
        IfcSemanticLayer {
            schema_version: 1,
            spatial: vec![IfcSpatialNode {
                ifc_id: Some(2),
                global_id: Some("G-STOREY".into()),
                entity_type: "IfcBuildingStorey".into(),
                name: Some("L1".into()),
                children: Vec::new(),
            }],
            elements: vec![IfcSemanticElement {
                ifc_id: Some(5),
                global_id: Some("G-1".into()),
                entity_type: "IfcDoor".into(),
                name: Some("Door".into()),
                property_sets: Vec::new(),
                breps: vec![IfcBrepGeometry {
                    entity_type: "IfcFacetedBrep".into(),
                    vertices,
                    faces: vec![IfcBrepFace { bounds }],
                }],
            }],
            relationships: vec![IfcSemanticRelation {
                kind: "IfcRelContainedInSpatialStructure".into(),
                global_id: None,
                relating_id: Some(2),
                related_ids: vec![5],
            }],
        }
    }

    fn area(triangles: &[[[f64; 3]; 3]]) -> f64 {
        triangles
            .iter()
            .map(|t| {
                let a = DVec3::from_array(t[0]);
                let b = DVec3::from_array(t[1]);
                let c = DVec3::from_array(t[2]);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum()
    }

    #[test]
    fn brep_polygon_face_triangulates_without_changing_topology() {
        let layer = layer_with_face(
            vec![[0., 0., 0.], [2., 0., 0.], [2., 2., 0.], [0., 2., 0.]],
            vec![IfcBrepBound {
                orientation: true,
                outer: true,
                vertices: vec![0, 1, 2, 3],
            }],
        );
        let cache = IfcBrepDisplayCache::build(
            &layer,
            &[Story {
                id: 0,
                name: "L1".into(),
                elevation: 0.,
            }],
        );
        assert_eq!(cache.brep_display_count, 1);
        assert_eq!(cache.simplified_display_count, 0);
        let item = cache.item_by_global("G-1").unwrap();
        assert!(!item.simplified);
        assert_eq!(item.triangles.len(), 2);
        assert!((area(&item.triangles) - 4.).abs() < 1e-9);
        assert_eq!(layer.elements[0].breps[0].vertices.len(), 4);
        assert_eq!(
            layer.elements[0].breps[0].faces[0].bounds[0].vertices,
            [0, 1, 2, 3]
        );
    }

    #[test]
    fn brep_face_with_inner_hole_triangulates_annulus_area() {
        let layer = layer_with_face(
            vec![
                [0., 0., 0.],
                [4., 0., 0.],
                [4., 4., 0.],
                [0., 4., 0.],
                [1., 1., 0.],
                [1., 3., 0.],
                [3., 3., 0.],
                [3., 1., 0.],
            ],
            vec![
                IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![0, 1, 2, 3],
                },
                IfcBrepBound {
                    orientation: false,
                    outer: false,
                    vertices: vec![4, 5, 6, 7],
                },
            ],
        );
        let cache = IfcBrepDisplayCache::build(
            &layer,
            &[Story {
                id: 0,
                name: "L1".into(),
                elevation: 3.,
            }],
        );
        let item = cache.item_by_global("G-1").unwrap();
        assert!(!item.triangles.is_empty());
        assert!((area(&item.triangles) - 12.).abs() < 1e-9);
        assert!(item.triangles.iter().flatten().all(|p| p[2].abs() < 1e-9));
        assert_eq!(layer.elements[0].breps[0].faces[0].bounds.len(), 2);
    }

    #[test]
    fn oversized_brep_display_is_a_bounding_box_while_data_keeps_all_faces() {
        let face = IfcBrepFace {
            bounds: vec![IfcBrepBound {
                orientation: true,
                outer: true,
                vertices: vec![0, 1, 2],
            }],
        };
        let faces = vec![face; BREP_DISPLAY_TRIANGLE_LIMIT + 1];
        let layer = layer_with_face(vec![[0., 0., 0.], [2., 0., 0.], [0., 2., 1.]], Vec::new());
        let mut layer = layer;
        layer.elements[0].breps[0].faces = faces;
        let cache = IfcBrepDisplayCache::build(
            &layer,
            &[Story {
                id: 0,
                name: "L1".into(),
                elevation: 0.,
            }],
        );
        assert_eq!(cache.brep_display_count, 0);
        assert_eq!(cache.simplified_display_count, 1);
        let item = cache.item_by_global("G-1").unwrap();
        assert!(item.simplified);
        assert_eq!(item.triangles.len(), 12, "bounding box has 12 triangles");
        assert_eq!(
            layer.elements[0].breps[0].faces.len(),
            BREP_DISPLAY_TRIANGLE_LIMIT + 1,
            "data layer keeps the full Brep topology"
        );
        assert_eq!(layer.elements[0].breps[0].vertices.len(), 3);
    }

    #[test]
    fn brep_box_has_twelve_feature_edges_and_simplified_placeholder_has_none() {
        let vertices = vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [1., 1., 0.],
            [0., 1., 0.],
            [0., 0., 1.],
            [1., 0., 1.],
            [1., 1., 1.],
            [0., 1., 1.],
        ];
        let faces = vec![
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![0, 3, 2, 1],
                }],
            },
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![4, 5, 6, 7],
                }],
            },
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![0, 1, 5, 4],
                }],
            },
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![1, 2, 6, 5],
                }],
            },
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![2, 3, 7, 6],
                }],
            },
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![3, 0, 4, 7],
                }],
            },
        ];
        let layer = IfcSemanticLayer {
            schema_version: 1,
            spatial: vec![IfcSpatialNode {
                ifc_id: Some(2),
                global_id: Some("G-STOREY".into()),
                entity_type: "IfcBuildingStorey".into(),
                name: Some("L1".into()),
                children: Vec::new(),
            }],
            elements: vec![IfcSemanticElement {
                ifc_id: Some(5),
                global_id: Some("G-BOX".into()),
                entity_type: "IfcWall".into(),
                name: Some("Box".into()),
                property_sets: Vec::new(),
                breps: vec![IfcBrepGeometry {
                    entity_type: "IfcFacetedBrep".into(),
                    vertices,
                    faces,
                }],
            }],
            relationships: vec![IfcSemanticRelation {
                kind: "IfcRelContainedInSpatialStructure".into(),
                global_id: None,
                relating_id: Some(2),
                related_ids: vec![5],
            }],
        };
        let cache = IfcBrepDisplayCache::build(
            &layer,
            &[Story {
                id: 0,
                name: "L1".into(),
                elevation: 0.,
            }],
        );
        let item = cache.item_by_global("G-BOX").unwrap();
        assert_eq!(item.triangles.len(), 12);
        assert_eq!(
            item.edges.len(),
            12,
            "box has 12 crease edges and no diagonals"
        );
        assert!(!item.simplified);

        let mut oversized = layer;
        oversized.elements[0].breps[0].faces = vec![
            IfcBrepFace {
                bounds: vec![IfcBrepBound {
                    orientation: true,
                    outer: true,
                    vertices: vec![0, 1, 2],
                }],
            };
            BREP_DISPLAY_TRIANGLE_LIMIT + 1
        ];
        let simplified = IfcBrepDisplayCache::build(
            &oversized,
            &[Story {
                id: 0,
                name: "L1".into(),
                elevation: 0.,
            }],
        );
        let item = simplified.item_by_global("G-BOX").unwrap();
        assert!(item.simplified);
        assert!(item.edges.is_empty());
    }
}
