//! OpenArchi simplified IFC import intermediate model and honest mapper.
//!
//! This module never links an IFC library. External converter output (probe
//! JSON/tree/OBJ text) is normalised into a tolerant intermediate model, then
//! mapped to OpenArchi semantics and mesh proxy references. Geometry is never
//! parametrically reconstructed here: every imported body stays a mesh proxy.

mod actions;
mod parametric;
mod pipeline;
pub use actions::*;
pub use parametric::MappedExtrusion;
pub use pipeline::*;

use crate::project_repository::conversion::ToolIdentity;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const IFC_IMPORT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpatialKind {
    Project,
    Site,
    Building,
    Storey,
    Space,
    Other(String),
}

impl SpatialKind {
    pub fn label(&self) -> String {
        match self {
            Self::Project => "IfcProject".into(),
            Self::Site => "IfcSite".into(),
            Self::Building => "IfcBuilding".into(),
            Self::Storey => "IfcBuildingStorey".into(),
            Self::Space => "IfcSpace".into(),
            Self::Other(name) => name.clone(),
        }
    }

    pub fn from_type_name(name: &str) -> Self {
        match canonical_type_name(name).as_str() {
            "IfcProject" => Self::Project,
            "IfcSite" => Self::Site,
            "IfcBuilding" => Self::Building,
            "IfcBuildingStorey" => Self::Storey,
            "IfcSpace" => Self::Space,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn is_spatial(&self) -> bool {
        !matches!(self, Self::Other(_))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialElementRef {
    pub id: Option<u64>,
    pub entity_type: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialNode {
    pub kind: SpatialKind,
    pub id: Option<u64>,
    pub name: Option<String>,
    #[serde(default)]
    pub children: Vec<SpatialNode>,
    #[serde(default)]
    pub elements: Vec<SpatialElementRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialTree {
    pub roots: Vec<SpatialNode>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcEntityInput {
    pub id: Option<u64>,
    pub entity_type: Option<String>,
    pub global_id: Option<String>,
    pub name: Option<String>,
    #[serde(default)]
    pub values: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcMeshRef {
    pub global_id: Option<String>,
    pub entity_type: Option<String>,
    pub name: Option<String>,
    pub material: Option<String>,
    #[serde(default)]
    pub material_color: Option<[u8; 3]>,
    #[serde(default)]
    pub vertices: Vec<[f64; 3]>,
    #[serde(default)]
    pub faces: Vec<[u32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcImportInput {
    #[serde(default)]
    pub spatial: SpatialTree,
    #[serde(default)]
    pub entities: Vec<IfcEntityInput>,
    #[serde(default)]
    pub support_entities: Vec<IfcEntityInput>,
    #[serde(default)]
    pub meshes: Vec<IfcMeshRef>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IfcValidationSummary {
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub conformant: bool,
    pub findings: Vec<String>,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportIssue {
    pub entity_type: Option<String>,
    pub global_id: Option<String>,
    pub name: Option<String>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MappedStory {
    pub id: u32,
    pub name: String,
    pub elevation: f64,
    pub global_id: Option<String>,
    pub degraded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedGrid {
    pub name: String,
    pub global_id: Option<String>,
    pub degraded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedSemanticElement {
    pub entity_type: String,
    pub global_id: Option<String>,
    pub name: Option<String>,
    pub story: Option<String>,
    pub mesh_index: Option<usize>,
    pub degraded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedZoneReference {
    pub global_id: Option<String>,
    pub name: Option<String>,
    pub story: Option<String>,
    pub mesh_index: Option<usize>,
    pub degraded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyRole {
    SemanticElement,
    MeshOnly,
    SpaceReference,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MappedMeshProxy {
    pub global_id: Option<String>,
    pub entity_type: Option<String>,
    pub name: Option<String>,
    pub story: Option<String>,
    pub role: ProxyRole,
    #[serde(default)]
    pub color: Option<[u8; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parametric: Option<MappedExtrusion>,
    pub vertices: Vec<[f64; 3]>,
    pub faces: Vec<[u32; 3]>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MappedImport {
    pub stories: Vec<MappedStory>,
    pub grids: Vec<MappedGrid>,
    pub semantic: Vec<MappedSemanticElement>,
    pub zone_references: Vec<MappedZoneReference>,
    pub mesh_proxies: Vec<MappedMeshProxy>,
    #[serde(default)]
    pub semantics: crate::ifc_semantic::IfcSemanticLayer,
    pub receipt: ImportReceipt,
}

/// Honest import receipt. Serialisable next to the produced project or emitted
/// directly for `--dry-run`. Missing attributes degrade an entity and are
/// reported here; they never abort the whole import.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ImportReceipt {
    #[serde(flatten)]
    pub unified: crate::receipt::Receipt,
    pub schema_version: u32,
    pub source_file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validation: Option<IfcValidationSummary>,
    pub status: String,
    pub spatial_counts: BTreeMap<String, usize>,
    pub mapped_semantic_count: usize,
    pub mesh_only_count: usize,
    pub attribute_missing_count: usize,
    pub unrecognized_count: usize,
    pub zone_reference_count: usize,
    pub mesh_object_count: usize,
    pub mesh_proxy_count: usize,
    #[serde(default)]
    pub built_mesh_proxy_count: usize,
    #[serde(default)]
    pub skipped_mesh_proxy_count: usize,
    #[serde(default)]
    pub parametric_rebuild_count: usize,
    #[serde(default)]
    pub mesh_fallback_count: usize,
    #[serde(default)]
    pub parametric_rebuild_by_type: BTreeMap<String, usize>,
    #[serde(default)]
    pub mesh_fallback_by_type: BTreeMap<String, usize>,
    #[serde(default)]
    pub fallback_issues: Vec<ImportIssue>,
    #[serde(default)]
    pub semantic_spatial_node_count: usize,
    #[serde(default)]
    pub semantic_element_count: usize,
    #[serde(default)]
    pub semantic_opening_count: usize,
    #[serde(default)]
    pub opening_element_excluded_count: usize,
    #[serde(default)]
    pub semantic_relation_count: usize,
    #[serde(default)]
    pub semantic_property_count: usize,
    #[serde(default)]
    pub brep_display_count: usize,
    #[serde(default)]
    pub brep_simplified_display_count: usize,
    pub semantic_by_type: BTreeMap<String, usize>,
    pub mesh_only_by_type: BTreeMap<String, usize>,
    pub attribute_missing: Vec<ImportIssue>,
    pub unrecognized: Vec<ImportIssue>,
    #[serde(default)]
    pub steps: Vec<ImportStepReceipt>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl ImportReceipt {
    pub fn loss_summary(&self) -> crate::receipt::ImportLoss {
        use crate::receipt::ImportLoss;
        let mut details = BTreeMap::new();
        details.insert("mapped_semantic".into(), self.mapped_semantic_count);
        details.insert("mesh_only".into(), self.mesh_only_count);
        details.insert("mesh_proxy".into(), self.mesh_proxy_count);
        details.insert("attribute_missing".into(), self.attribute_missing_count);
        details.insert("unrecognized".into(), self.unrecognized_count);
        details.insert("zone_reference".into(), self.zone_reference_count);
        details.insert("parametric_rebuild".into(), self.parametric_rebuild_count);
        details.insert("mesh_fallback".into(), self.mesh_fallback_count);
        for (entity_type, count) in &self.parametric_rebuild_by_type {
            details.insert(format!("parametric_rebuild:{entity_type}"), *count);
        }
        for (entity_type, count) in &self.mesh_fallback_by_type {
            details.insert(format!("mesh_fallback:{entity_type}"), *count);
        }
        details.insert(
            "semantic_spatial_nodes".into(),
            self.semantic_spatial_node_count,
        );
        details.insert("semantic_elements".into(), self.semantic_element_count);
        details.insert("semantic_openings".into(), self.semantic_opening_count);
        details.insert(
            "opening_element_excluded".into(),
            self.opening_element_excluded_count,
        );
        details.insert("semantic_relations".into(), self.semantic_relation_count);
        details.insert("semantic_properties".into(), self.semantic_property_count);
        details.insert("brep_display".into(), self.brep_display_count);
        details.insert(
            "brep_simplified_display".into(),
            self.brep_simplified_display_count,
        );
        ImportLoss {
            semantic_usable: self.mapped_semantic_count,
            geometry_only: self.mesh_only_count,
            parameter_missing: self.attribute_missing_count,
            details,
        }
    }

    pub fn sync_unified_loss(&mut self) {
        self.unified.loss = Some(self.loss_summary());
    }

    pub fn finalize_unified(
        &mut self,
        input_digest: String,
        replay_fingerprint: String,
        before: Option<&crate::model::Project>,
        after: Option<&crate::model::Project>,
        undo_ref: crate::receipt::ReceiptUndoRef,
    ) {
        self.unified.operation_kind = crate::receipt::ReceiptOperationKind::Import;
        self.unified.input_digest = input_digest;
        self.unified.replay_fingerprint = replay_fingerprint;
        self.unified.undo_ref = undo_ref;
        self.unified.loss = Some(self.loss_summary());
        if let (Some(before), Some(after)) = (before, after) {
            let (affected, diff) = crate::receipt::project_change_summary(before, after);
            self.unified.affected = affected;
            self.unified.property_diff = diff;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportStepReceipt {
    pub step: String,
    pub ok: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub message: String,
}

/// Finder-first UI path filter: accept only a regular-style `.ifc` suffix
/// (case-insensitive); the converter still validates the file contents.
pub fn ifc_path_allowed(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ifc"))
}

const SEMANTIC_TYPES: [&str; 4] = ["IfcWall", "IfcSlab", "IfcColumn", "IfcBeam"];

const KNOWN_PRODUCT_TYPES: [&str; 28] = [
    "IfcWall",
    "IfcWallStandardCase",
    "IfcSlab",
    "IfcColumn",
    "IfcBeam",
    "IfcDoor",
    "IfcWindow",
    "IfcRoof",
    "IfcStair",
    "IfcStairFlight",
    "IfcRamp",
    "IfcRampFlight",
    "IfcRailing",
    "IfcCurtainWall",
    "IfcBuildingElementProxy",
    "IfcOpeningElement",
    "IfcPlate",
    "IfcMember",
    "IfcFooting",
    "IfcPile",
    "IfcCovering",
    "IfcChimney",
    "IfcShadingDevice",
    "IfcFurnishingElement",
    "IfcFlowTerminal",
    "IfcTransportElement",
    "IfcElementAssembly",
    "IfcBuildingElementPart",
];

pub fn canonical_type_name(name: &str) -> String {
    let trimmed = name.trim().trim_start_matches('!');
    let lower = trimmed.to_ascii_lowercase();
    match lower.as_str() {
        "ifcproject" => "IfcProject".into(),
        "ifcsite" => "IfcSite".into(),
        "ifcbuilding" => "IfcBuilding".into(),
        "ifcbuildingstorey" => "IfcBuildingStorey".into(),
        "ifcspace" => "IfcSpace".into(),
        "ifcgrid" => "IfcGrid".into(),
        "ifcgridaxis" => "IfcGridAxis".into(),
        "ifcwall" | "ifcwallstandardcase" => "IfcWall".into(),
        "ifcslab" => "IfcSlab".into(),
        "ifccolumn" => "IfcColumn".into(),
        "ifcbeam" => "IfcBeam".into(),
        "ifcdoor" => "IfcDoor".into(),
        "ifcwindow" => "IfcWindow".into(),
        "ifcroof" => "IfcRoof".into(),
        "ifcstair" | "ifcstairflight" => "IfcStair".into(),
        "ifcramp" | "ifcrampflight" => "IfcRamp".into(),
        "ifcrailing" => "IfcRailing".into(),
        "ifccurtainwall" => "IfcCurtainWall".into(),
        "ifcbuildingelementproxy" => "IfcBuildingElementProxy".into(),
        "ifcopeningelement" => "IfcOpeningElement".into(),
        "ifcplate" => "IfcPlate".into(),
        "ifcmember" => "IfcMember".into(),
        "ifcfooting" => "IfcFooting".into(),
        "ifcpile" => "IfcPile".into(),
        "ifccovering" => "IfcCovering".into(),
        "ifcchimney" => "IfcChimney".into(),
        "ifcshadingdevice" => "IfcShadingDevice".into(),
        "ifcfurnishingelement" => "IfcFurnishingElement".into(),
        "ifcflowterminal" => "IfcFlowTerminal".into(),
        "ifctransportelement" => "IfcTransportElement".into(),
        "ifcelementassembly" => "IfcElementAssembly".into(),
        "ifcbuildingelementpart" => "IfcBuildingElementPart".into(),
        "ifcfacetedbrep" => "IfcFacetedBrep".into(),
        "ifcshellbasedsurfacemodel" => "IfcShellBasedSurfaceModel".into(),
        "ifcopenshell" => "IfcOpenShell".into(),
        "ifcclosedshell" => "IfcClosedShell".into(),
        "ifcface" => "IfcFace".into(),
        "ifcfacebound" => "IfcFaceBound".into(),
        "ifcfaceouterbound" => "IfcFaceOuterBound".into(),
        "ifcpolyloop" => "IfcPolyLoop".into(),
        "ifccartesianpoint" => "IfcCartesianPoint".into(),
        "ifcmappeditem" => "IfcMappedItem".into(),
        "ifcrepresentationmap" => "IfcRepresentationMap".into(),
        _ => trimmed.to_owned(),
    }
}

/// Parse one converter `tree --elements` text into a spatial hierarchy.
pub fn parse_spatial_tree(text: &str) -> SpatialTree {
    let mut roots: Vec<SpatialNode> = Vec::new();
    let mut stack: Vec<(usize, SpatialNode)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let (depth, rest) = split_tree_line(line);
        let rest = rest.trim();
        if rest.is_empty() {
            continue;
        }
        let is_element = rest.starts_with('·');
        let rest = rest.trim_start_matches('·').trim();
        let (entity_type, id, name) = parse_tree_item(rest);
        if entity_type.is_empty() {
            continue;
        }
        while stack.last().is_some_and(|(d, _)| *d >= depth) {
            let (_, node) = stack.pop().unwrap();
            attach_node(&mut roots, &mut stack, node);
        }
        if is_element {
            let item = SpatialElementRef {
                id,
                entity_type: canonical_type_name(&entity_type),
                name,
            };
            if let Some((_, parent)) = stack.last_mut() {
                parent.elements.push(item);
            }
        } else {
            let kind = SpatialKind::from_type_name(&entity_type);
            if kind.is_spatial() {
                stack.push((
                    depth,
                    SpatialNode {
                        kind,
                        id,
                        name,
                        children: Vec::new(),
                        elements: Vec::new(),
                    },
                ));
            } else {
                let item = SpatialElementRef {
                    id,
                    entity_type: canonical_type_name(&entity_type),
                    name,
                };
                if let Some((_, parent)) = stack.last_mut() {
                    parent.elements.push(item);
                }
            }
        }
    }
    while let Some((_, node)) = stack.pop() {
        attach_node(&mut roots, &mut stack, node);
    }
    SpatialTree { roots }
}

fn attach_node(
    roots: &mut Vec<SpatialNode>,
    stack: &mut Vec<(usize, SpatialNode)>,
    node: SpatialNode,
) {
    if let Some((_, parent)) = stack.last_mut() {
        parent.children.push(node);
    } else {
        roots.push(node);
    }
}

fn split_tree_line(line: &str) -> (usize, &str) {
    if let Some(index) = line.find('├') {
        let depth = line[..index].chars().count() / 3 + 1;
        let rest = line[index..]
            .trim_start_matches('├')
            .trim_start_matches('─');
        return (depth, rest);
    }
    if let Some(index) = line.find('└') {
        let depth = line[..index].chars().count() / 3 + 1;
        let rest = line[index..]
            .trim_start_matches('└')
            .trim_start_matches('─');
        return (depth, rest);
    }
    (0, line)
}

fn parse_tree_item(text: &str) -> (String, Option<u64>, Option<String>) {
    let mut parts = text.split_whitespace();
    let entity_type = parts.next().unwrap_or("").to_owned();
    let mut id = None;
    if let Some(token) = parts.next()
        && let Some(raw) = token.strip_prefix('#')
    {
        id = raw.parse::<u64>().ok();
    }
    let name = if let (Some(start), Some(end)) = (text.find('\''), text.rfind('\''))
        && end > start
    {
        let value = &text[start + 1..end];
        if value.is_empty() {
            None
        } else {
            Some(value.to_owned())
        }
    } else {
        None
    };
    (entity_type, id, name)
}

/// Parse tolerant `select ... --format json` output. Missing/null/garbled
/// fields become `None`/empty values instead of failing the whole import.
pub fn parse_select_entities(text: &str) -> Result<Vec<IfcEntityInput>, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("Invalid select JSON: {e}"))?;
    let Some(items) = root.get("entities").and_then(|v| v.as_array()) else {
        return Err("Select JSON is missing entities[]".into());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let id = item
            .get("id")
            .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
        let entity_type = item
            .get("type")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .filter(|v| !v.trim().is_empty());
        let global_id = item
            .get("global_id")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .filter(|v| !v.trim().is_empty());
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .filter(|v| !v.trim().is_empty());
        let mut values = BTreeMap::new();
        if let Some(map) = item.get("values").and_then(|v| v.as_object()) {
            for (key, value) in map {
                values.insert(key.clone(), value.clone());
            }
        }
        out.push(IfcEntityInput {
            id,
            entity_type,
            global_id,
            name,
            values,
        });
    }
    Ok(out)
}

/// Parse converter `export ... out.obj` output into per-object triangle meshes.
pub fn parse_obj_meshes(text: &str) -> Vec<IfcMeshRef> {
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut meshes: Vec<IfcMeshRef> = Vec::new();
    let mut current: Option<(IfcMeshRef, Vec<[u32; 3]>, BTreeMap<usize, u32>)> = None;
    fn flush(
        current: &mut Option<(IfcMeshRef, Vec<[u32; 3]>, BTreeMap<usize, u32>)>,
        meshes: &mut Vec<IfcMeshRef>,
    ) {
        if let Some((mut mesh, faces, _)) = current.take() {
            mesh.faces = faces;
            if !mesh.vertices.is_empty() && !mesh.faces.is_empty() {
                meshes.push(mesh);
            }
        }
    }
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else {
            continue;
        };
        match tag {
            "o" => {
                flush(&mut current, &mut meshes);
                let header: Vec<&str> = parts.collect();
                let global_id = header
                    .first()
                    .copied()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned);
                let entity_type = header
                    .get(1)
                    .copied()
                    .filter(|v| v.to_ascii_lowercase().starts_with("ifc"))
                    .map(canonical_type_name);
                let name_start = if entity_type.is_some() { 2 } else { 1 };
                let name = header
                    .get(name_start..)
                    .filter(|rest| !rest.is_empty())
                    .map(|rest| rest.join(" "));
                current = Some((
                    IfcMeshRef {
                        global_id,
                        entity_type,
                        name,
                        material: None,
                        material_color: None,
                        vertices: Vec::new(),
                        faces: Vec::new(),
                    },
                    Vec::new(),
                    BTreeMap::new(),
                ));
            }
            "usemtl" => {
                if let Some((mesh, _, _)) = current.as_mut() {
                    mesh.material = parts.next().map(str::to_owned);
                }
            }
            "v" => {
                let nums: Vec<f64> = parts.filter_map(|v| v.parse::<f64>().ok()).collect();
                if nums.len() >= 3 && nums[0..3].iter().all(|v| v.is_finite()) {
                    vertices.push([nums[0], nums[1], nums[2]]);
                } else {
                    vertices.push([0., 0., 0.]);
                }
            }
            "f" => {
                let Some((mesh, faces, map)) = current.as_mut() else {
                    continue;
                };
                let mut indices = Vec::new();
                for token in parts {
                    let raw = token.split('/').next().unwrap_or("");
                    let Ok(value) = raw.parse::<i64>() else {
                        continue;
                    };
                    if value == 0 {
                        continue;
                    }
                    let global = if value > 0 {
                        value - 1
                    } else {
                        vertices.len() as i64 + value
                    };
                    if global < 0 || global as usize >= vertices.len() {
                        continue;
                    }
                    let global = global as usize;
                    let local = *map.entry(global).or_insert_with(|| {
                        mesh.vertices.push(vertices[global]);
                        (mesh.vertices.len() - 1) as u32
                    });
                    indices.push(local);
                }
                if indices.len() < 3 {
                    continue;
                }
                for pair in 1..indices.len() - 1 {
                    let tri = [indices[0], indices[pair], indices[pair + 1]];
                    if tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2] {
                        faces.push(tri);
                    }
                }
            }
            _ => {}
        }
    }
    flush(&mut current, &mut meshes);
    meshes
}

/// Parse converter `.mtl` `newmtl`/`Kd` pairs into tolerant RGB colours.
pub fn parse_mtl_colors(text: &str) -> BTreeMap<String, [u8; 3]> {
    let mut colors = BTreeMap::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("newmtl") => {
                current = parts.next().map(str::to_owned);
            }
            Some("Kd") => {
                let Some(name) = current.as_ref() else {
                    continue;
                };
                let rgb: Vec<f64> = parts.filter_map(|v| v.parse::<f64>().ok()).collect();
                if rgb.len() >= 3 && rgb[0..3].iter().all(|v| v.is_finite()) {
                    let channel =
                        |v: f64| -> u8 { (v.clamp(0., 1.) * 255.).round().clamp(0., 255.) as u8 };
                    colors.insert(
                        name.clone(),
                        [channel(rgb[0]), channel(rgb[1]), channel(rgb[2])],
                    );
                }
            }
            _ => {}
        }
    }
    colors
}

/// Parse converter `validate` output (exit 0 conformant, exit 1 findings).
pub fn parse_validation_output(text: &str, exit_code: Option<i32>) -> IfcValidationSummary {
    let conformant = exit_code == Some(0) || text.contains(": conformant");
    let findings = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("error") || lower.contains("warning") || lower.contains("violation")
        })
        .map(str::to_owned)
        .collect();
    IfcValidationSummary {
        passed: exit_code == Some(0),
        exit_code,
        conformant,
        findings,
        output: text.chars().take(4096).collect(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntityBucket {
    Semantic,
    MeshOnly,
    AttributeMissing,
    Unrecognized,
}

fn lookup_number(values: &BTreeMap<String, serde_json::Value>, keys: &[&str]) -> Option<f64> {
    for (key, value) in values {
        let matches_key = keys.iter().any(|needle| {
            key == needle
                || key.ends_with(&format!(".{needle}"))
                || key.eq_ignore_ascii_case(needle)
        });
        if !matches_key {
            continue;
        }
        if let Some(number) = value.as_f64() {
            if number.is_finite() {
                return Some(number);
            }
        }
        if let Some(number) = value.as_str().and_then(|s| s.trim().parse::<f64>().ok()) {
            if number.is_finite() {
                return Some(number);
            }
        }
    }
    None
}

fn entity_missing_attributes(entity: &IfcEntityInput) -> Vec<&'static str> {
    let mut reasons = Vec::new();
    if entity
        .name
        .as_deref()
        .is_none_or(|name| name.trim().is_empty())
    {
        reasons.push("missing_name");
    }
    if entity
        .global_id
        .as_deref()
        .is_none_or(|id| id.trim().is_empty())
    {
        reasons.push("missing_global_id");
    }
    if entity.entity_type.is_none() {
        reasons.push("missing_type");
    }
    if entity
        .values
        .values()
        .any(|v| v.is_null() || v.is_object() || v.is_array())
    {
        reasons.push("invalid_values");
    }
    reasons
}

fn collect_story_names(tree: &SpatialTree) -> Vec<String> {
    fn walk(node: &SpatialNode, prefix: Option<&str>, out: &mut Vec<String>) {
        let current = if node.kind == SpatialKind::Storey {
            let name = node
                .name
                .clone()
                .unwrap_or_else(|| format!("Storey {}", out.len() + 1));
            out.push(name.clone());
            Some(name)
        } else {
            prefix.map(str::to_owned)
        };
        for child in &node.children {
            walk(child, current.as_deref(), out);
        }
    }
    let mut out = Vec::new();
    for root in &tree.roots {
        walk(root, None, &mut out);
    }
    out
}

fn collect_element_story_map(
    tree: &SpatialTree,
) -> (BTreeMap<u64, String>, BTreeMap<(String, String), String>) {
    fn walk(
        node: &SpatialNode,
        inherited: Option<&str>,
        by_id: &mut BTreeMap<u64, String>,
        by_key: &mut BTreeMap<(String, String), String>,
    ) {
        let owned = if node.kind == SpatialKind::Storey {
            Some(
                node.name
                    .clone()
                    .unwrap_or_else(|| format!("Storey {}", by_id.len() + 1)),
            )
        } else {
            inherited.map(str::to_owned)
        };
        let active = owned.as_deref();
        if node.kind == SpatialKind::Space
            && let (Some(id), Some(story)) = (node.id, active)
        {
            by_id.entry(id).or_insert_with(|| story.to_owned());
        }
        for element in &node.elements {
            if let Some(story) = active {
                if let Some(id) = element.id {
                    by_id.entry(id).or_insert_with(|| story.to_owned());
                }
                if let Some(name) = &element.name {
                    by_key
                        .entry((element.entity_type.clone(), name.clone()))
                        .or_insert_with(|| story.to_owned());
                }
            }
        }
        for child in &node.children {
            walk(child, active, by_id, by_key);
        }
    }
    let mut by_id = BTreeMap::new();
    let mut by_key = BTreeMap::new();
    for root in &tree.roots {
        walk(root, None, &mut by_id, &mut by_key);
    }
    (by_id, by_key)
}

fn is_semantic_type(entity_type: &str) -> bool {
    SEMANTIC_TYPES.contains(&entity_type)
}

fn is_known_product_type(entity_type: &str) -> bool {
    KNOWN_PRODUCT_TYPES.contains(&entity_type)
        || entity_type == "IfcSpace"
        || entity_type == "IfcGrid"
        || entity_type == "IfcBuildingStorey"
}

fn coordinates3(value: Option<&serde_json::Value>) -> Option<[f64; 3]> {
    let array = value?.as_array()?;
    let mut values = array.iter().filter_map(|v| {
        v.as_f64().filter(|n| n.is_finite()).or_else(|| {
            v.as_str()?
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
        })
    });
    let x = values.next()?;
    let y = values.next()?;
    let z = values.next().unwrap_or(0.);
    Some([x, y, z])
}

fn nominal_property_value(value: Option<&serde_json::Value>) -> String {
    match value {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Bool(flag)) => flag.to_string(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .map(|item| nominal_property_value(Some(item)))
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) => other.to_string(),
    }
}

fn build_ifc_semantics(
    input: &IfcImportInput,
    length_unit_scale: f64,
) -> crate::ifc_semantic::IfcSemanticLayer {
    use crate::ifc_semantic::{
        IFC_SEMANTIC_SCHEMA_VERSION, IfcBrepBound, IfcBrepFace, IfcBrepGeometry, IfcProperty,
        IfcPropertySetRecord, IfcSemanticElement, IfcSemanticLayer, IfcSemanticRelation,
        IfcSpatialNode,
    };
    let kind_of = |entity: &IfcEntityInput| {
        entity
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .unwrap_or_default()
    };
    let mut by_id: BTreeMap<u64, &IfcEntityInput> = BTreeMap::new();
    for entity in input.support_entities.iter().chain(input.entities.iter()) {
        if let Some(id) = entity.id {
            by_id.entry(id).or_insert(entity);
        }
    }

    let spatial = {
        fn convert(node: &SpatialNode, by_id: &BTreeMap<u64, &IfcEntityInput>) -> IfcSpatialNode {
            let entity = node.id.and_then(|id| by_id.get(&id).copied());
            IfcSpatialNode {
                ifc_id: node.id,
                global_id: entity.and_then(|e| e.global_id.clone()),
                entity_type: canonical_type_name(&node.kind.label()),
                name: node
                    .name
                    .clone()
                    .or_else(|| entity.and_then(|e| e.name.clone())),
                children: node
                    .children
                    .iter()
                    .map(|child| convert(child, by_id))
                    .collect(),
            }
        }
        input
            .spatial
            .roots
            .iter()
            .map(|node| convert(node, &by_id))
            .collect::<Vec<_>>()
    };

    let mut property_sets: BTreeMap<u64, IfcPropertySetRecord> = BTreeMap::new();
    for entity in by_id.values() {
        if kind_of(entity) != "IfcPropertySet" {
            continue;
        }
        let Some(set_id) = entity.id else {
            continue;
        };
        let name = entity
            .name
            .clone()
            .or_else(|| {
                entity
                    .values
                    .get("Name")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| format!("Pset_{set_id}"));
        let mut properties = Vec::new();
        for property_id in entity
            .values
            .get("HasProperties")
            .map(ref_ids)
            .unwrap_or_default()
        {
            let Some(property) = by_id.get(&property_id) else {
                continue;
            };
            let property_name = property
                .values
                .get("Name")
                .and_then(|v| v.as_str())
                .or(property.name.as_deref())
                .unwrap_or_default()
                .trim()
                .to_owned();
            if property_name.is_empty() {
                continue;
            }
            properties.push(IfcProperty {
                name: property_name,
                value: nominal_property_value(property.values.get("NominalValue")),
            });
        }
        property_sets.insert(set_id, IfcPropertySetRecord { name, properties });
    }
    let mut object_property_sets: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for entity in by_id.values() {
        if kind_of(entity) != "IfcRelDefinesByProperties" {
            continue;
        }
        let Some(set_id) = entity
            .values
            .get("RelatingPropertyDefinition")
            .and_then(ref_id)
        else {
            continue;
        };
        for object_id in entity
            .values
            .get("RelatedObjects")
            .map(ref_ids)
            .unwrap_or_default()
        {
            object_property_sets
                .entry(object_id)
                .or_default()
                .push(set_id);
        }
    }

    fn parse_shell_geometry(
        shell_ids: &[u64],
        by_id: &BTreeMap<u64, &IfcEntityInput>,
        length_unit_scale: f64,
        placement: glam::DMat4,
    ) -> Option<(Vec<[f64; 3]>, Vec<IfcBrepFace>)> {
        let mut vertices: Vec<[f64; 3]> = Vec::new();
        let mut vertex_index: BTreeMap<u64, u32> = BTreeMap::new();
        let mut faces: Vec<IfcBrepFace> = Vec::new();
        for shell_id in shell_ids {
            let Some(shell) = by_id.get(shell_id) else {
                continue;
            };
            let shell_kind = shell
                .entity_type
                .as_deref()
                .map(canonical_type_name)
                .unwrap_or_default();
            if shell_kind != "IfcOpenShell" && shell_kind != "IfcClosedShell" {
                continue;
            }
            for face_id in shell
                .values
                .get("CfsFaces")
                .map(ref_ids)
                .unwrap_or_default()
            {
                let Some(face) = by_id.get(&face_id) else {
                    continue;
                };
                if face
                    .entity_type
                    .as_deref()
                    .map(canonical_type_name)
                    .as_deref()
                    != Some("IfcFace")
                {
                    continue;
                }
                let mut bounds = Vec::new();
                for bound_id in face.values.get("Bounds").map(ref_ids).unwrap_or_default() {
                    let Some(bound) = by_id.get(&bound_id) else {
                        continue;
                    };
                    let bound_kind = bound
                        .entity_type
                        .as_deref()
                        .map(canonical_type_name)
                        .unwrap_or_default();
                    if bound_kind != "IfcFaceBound" && bound_kind != "IfcFaceOuterBound" {
                        continue;
                    }
                    let outer = bound_kind == "IfcFaceOuterBound";
                    let orientation = bound
                        .values
                        .get("Orientation")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true);
                    let Some(loop_id) = bound.values.get("Bound").and_then(ref_id) else {
                        continue;
                    };
                    let Some(poly_loop) = by_id.get(&loop_id) else {
                        continue;
                    };
                    if poly_loop
                        .entity_type
                        .as_deref()
                        .map(canonical_type_name)
                        .as_deref()
                        != Some("IfcPolyLoop")
                    {
                        continue;
                    }
                    let mut loop_vertices = Vec::new();
                    for point_id in poly_loop
                        .values
                        .get("Polygon")
                        .map(ref_ids)
                        .unwrap_or_default()
                    {
                        let Some(point) = by_id.get(&point_id) else {
                            continue;
                        };
                        if point
                            .entity_type
                            .as_deref()
                            .map(canonical_type_name)
                            .as_deref()
                            != Some("IfcCartesianPoint")
                        {
                            continue;
                        }
                        let Some(coords) = coordinates3(point.values.get("Coordinates")) else {
                            continue;
                        };
                        let local = glam::DVec3::new(
                            coords[0] * length_unit_scale,
                            coords[1] * length_unit_scale,
                            coords[2] * length_unit_scale,
                        );
                        let world = placement.transform_point3(local);
                        let coords = [world.x, world.y, world.z];
                        let index = if let Some(index) = vertex_index.get(&point_id) {
                            *index
                        } else {
                            let index = vertices.len() as u32;
                            vertices.push(coords);
                            vertex_index.insert(point_id, index);
                            index
                        };
                        loop_vertices.push(index);
                    }
                    if loop_vertices.len() >= 3 {
                        bounds.push(IfcBrepBound {
                            orientation,
                            outer,
                            vertices: loop_vertices,
                        });
                    }
                }
                if !bounds.is_empty() {
                    faces.push(IfcBrepFace { bounds });
                }
            }
        }
        (!vertices.is_empty() && !faces.is_empty()).then_some((vertices, faces))
    }

    fn parse_brep(
        brep_id: u64,
        by_id: &BTreeMap<u64, &IfcEntityInput>,
        length_unit_scale: f64,
        placement: glam::DMat4,
    ) -> Option<IfcBrepGeometry> {
        let brep = by_id.get(&brep_id)?;
        let brep_kind = brep
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .unwrap_or_default();
        if brep_kind != "IfcFacetedBrep" {
            return None;
        }
        let shell_id = brep.values.get("Outer").and_then(ref_id)?;
        let shell = by_id.get(&shell_id)?;
        if shell
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .as_deref()
            != Some("IfcClosedShell")
        {
            return None;
        }
        let (vertices, faces) =
            parse_shell_geometry(&[shell_id], by_id, length_unit_scale, placement)?;
        Some(IfcBrepGeometry {
            entity_type: brep_kind,
            vertices,
            faces,
        })
    }

    fn parse_surface_model(
        brep_id: u64,
        by_id: &BTreeMap<u64, &IfcEntityInput>,
        length_unit_scale: f64,
        placement: glam::DMat4,
    ) -> Option<IfcBrepGeometry> {
        let brep = by_id.get(&brep_id)?;
        let brep_kind = brep
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .unwrap_or_default();
        if brep_kind != "IfcShellBasedSurfaceModel" {
            return None;
        }
        let shell_ids = brep.values.get("SbsmBoundary").map(ref_ids)?;
        let (vertices, faces) =
            parse_shell_geometry(&shell_ids, by_id, length_unit_scale, placement)?;
        Some(IfcBrepGeometry {
            entity_type: brep_kind,
            vertices,
            faces,
        })
    }

    fn collect_brep_items(
        item_id: u64,
        placement: glam::DMat4,
        by_id: &BTreeMap<u64, &IfcEntityInput>,
        length_unit_scale: f64,
        breps: &mut Vec<IfcBrepGeometry>,
        depth: usize,
        path: &mut BTreeSet<u64>,
    ) {
        if depth >= 16 || !path.insert(item_id) {
            return;
        }
        let Some(item) = by_id.get(&item_id) else {
            path.remove(&item_id);
            return;
        };
        let kind = item
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .unwrap_or_default();
        match kind.as_str() {
            "IfcFacetedBrep" => {
                if let Some(brep) = parse_brep(item_id, by_id, length_unit_scale, placement) {
                    breps.push(brep);
                }
            }
            "IfcShellBasedSurfaceModel" => {
                if let Some(brep) =
                    parse_surface_model(item_id, by_id, length_unit_scale, placement)
                {
                    breps.push(brep);
                }
            }
            "IfcMappedItem" => {
                let Some(source_id) = item.values.get("MappingSource").and_then(ref_id) else {
                    path.remove(&item_id);
                    return;
                };
                let Some(source) = by_id.get(&source_id) else {
                    path.remove(&item_id);
                    return;
                };
                if source
                    .entity_type
                    .as_deref()
                    .map(canonical_type_name)
                    .as_deref()
                    != Some("IfcRepresentationMap")
                {
                    path.remove(&item_id);
                    return;
                }
                let Some(mapped_rep_id) =
                    source.values.get("MappedRepresentation").and_then(ref_id)
                else {
                    path.remove(&item_id);
                    return;
                };
                let Some(mapped_rep) = by_id.get(&mapped_rep_id) else {
                    path.remove(&item_id);
                    return;
                };
                if mapped_rep
                    .entity_type
                    .as_deref()
                    .map(canonical_type_name)
                    .as_deref()
                    != Some("IfcShapeRepresentation")
                {
                    path.remove(&item_id);
                    return;
                }
                let target = item
                    .values
                    .get("MappingTarget")
                    .and_then(ref_id)
                    .and_then(|id| {
                        parametric::cartesian_transformation_matrix(by_id, id, length_unit_scale)
                    })
                    .unwrap_or(glam::DMat4::IDENTITY);
                let origin =
                    if let Some(origin_id) = source.values.get("MappingOrigin").and_then(ref_id) {
                        let Some(matrix) = parametric::axis_placement_matrix_scaled(
                            by_id,
                            origin_id,
                            length_unit_scale,
                        ) else {
                            path.remove(&item_id);
                            return;
                        };
                        matrix
                    } else {
                        glam::DMat4::IDENTITY
                    };
                let inverse_origin = origin.inverse();
                if !inverse_origin.is_finite() {
                    path.remove(&item_id);
                    return;
                }
                let mapped_placement = placement * target * inverse_origin;
                for child_id in mapped_rep
                    .values
                    .get("Items")
                    .map(ref_ids)
                    .unwrap_or_default()
                {
                    collect_brep_items(
                        child_id,
                        mapped_placement,
                        by_id,
                        length_unit_scale,
                        breps,
                        depth + 1,
                        path,
                    );
                }
            }
            _ => {}
        }
        path.remove(&item_id);
    }

    let mut elements: Vec<IfcSemanticElement> = Vec::new();
    let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
    let mut seen_globals: BTreeSet<String> = BTreeSet::new();
    for entity in input.support_entities.iter().chain(input.entities.iter()) {
        let entity_type = kind_of(entity);
        if !is_known_product_type(&entity_type)
            || matches!(
                entity_type.as_str(),
                "IfcProject" | "IfcSite" | "IfcBuilding" | "IfcBuildingStorey" | "IfcSpace"
            )
        {
            continue;
        }
        if entity.id.is_some_and(|id| !seen_ids.insert(id)) {
            continue;
        }
        if entity
            .global_id
            .as_ref()
            .is_some_and(|global_id| !seen_globals.insert(global_id.clone()))
        {
            continue;
        }
        let mut breps = Vec::new();
        let product_placement =
            parametric::object_placement_matrix_scaled(&by_id, entity, length_unit_scale)
                .unwrap_or(glam::DMat4::IDENTITY);
        if let Some(representation_id) = entity.values.get("Representation").and_then(ref_id)
            && let Some(definition) = by_id.get(&representation_id)
            && definition
                .entity_type
                .as_deref()
                .map(canonical_type_name)
                .as_deref()
                == Some("IfcProductDefinitionShape")
        {
            for representation_id in definition
                .values
                .get("Representations")
                .map(ref_ids)
                .unwrap_or_default()
            {
                let Some(representation) = by_id.get(&representation_id) else {
                    continue;
                };
                if representation
                    .entity_type
                    .as_deref()
                    .map(canonical_type_name)
                    .as_deref()
                    != Some("IfcShapeRepresentation")
                {
                    continue;
                }
                for item_id in representation
                    .values
                    .get("Items")
                    .map(ref_ids)
                    .unwrap_or_default()
                {
                    collect_brep_items(
                        item_id,
                        product_placement,
                        &by_id,
                        length_unit_scale,
                        &mut breps,
                        0,
                        &mut BTreeSet::new(),
                    );
                }
            }
        }
        let property_sets = entity
            .id
            .and_then(|id| object_property_sets.get(&id))
            .map(|set_ids| {
                set_ids
                    .iter()
                    .filter_map(|set_id| property_sets.get(set_id).cloned())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        elements.push(IfcSemanticElement {
            ifc_id: entity.id,
            global_id: entity.global_id.clone(),
            entity_type,
            name: entity.name.clone(),
            property_sets,
            breps,
        });
    }

    let mut relationships = Vec::new();
    for entity in by_id.values() {
        let kind = kind_of(entity);
        let (relating_id, related_ids) = match kind.as_str() {
            "IfcRelContainedInSpatialStructure" => (
                entity.values.get("RelatingStructure").and_then(ref_id),
                entity
                    .values
                    .get("RelatedElements")
                    .map(ref_ids)
                    .unwrap_or_default(),
            ),
            "IfcRelAggregates" => (
                entity.values.get("RelatingObject").and_then(ref_id),
                entity
                    .values
                    .get("RelatedObjects")
                    .map(ref_ids)
                    .unwrap_or_default(),
            ),
            "IfcRelVoidsElement" => (
                entity
                    .values
                    .get("RelatingBuildingElement")
                    .and_then(ref_id),
                entity
                    .values
                    .get("RelatedOpeningElement")
                    .and_then(ref_id)
                    .into_iter()
                    .collect(),
            ),
            "IfcRelFillsElement" => (
                entity.values.get("RelatingOpeningElement").and_then(ref_id),
                entity
                    .values
                    .get("RelatedBuildingElement")
                    .and_then(ref_id)
                    .into_iter()
                    .collect(),
            ),
            _ => continue,
        };
        relationships.push(IfcSemanticRelation {
            kind,
            global_id: entity.global_id.clone(),
            relating_id,
            related_ids,
        });
    }

    IfcSemanticLayer {
        schema_version: IFC_SEMANTIC_SCHEMA_VERSION,
        spatial,
        elements,
        relationships,
    }
}

fn ref_id(value: &serde_json::Value) -> Option<u64> {
    value
        .get("id")
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
}

fn ref_ids(value: &serde_json::Value) -> Vec<u64> {
    if let Some(array) = value.as_array() {
        array.iter().filter_map(ref_id).collect()
    } else {
        ref_id(value).into_iter().collect()
    }
}

#[derive(Default)]
struct StyleColors {
    by_global_id: BTreeMap<String, [u8; 3]>,
    by_type_name: BTreeMap<(String, String), [u8; 3]>,
}

impl StyleColors {
    fn build(entities: &[IfcEntityInput], support: &[IfcEntityInput]) -> Self {
        let mut by_id: BTreeMap<u64, &IfcEntityInput> = BTreeMap::new();
        for entity in support.iter().chain(entities) {
            if let Some(id) = entity.id {
                by_id.entry(id).or_insert(entity);
            }
        }
        let kind_of = |entity: &IfcEntityInput| {
            entity
                .entity_type
                .as_deref()
                .map(canonical_type_name)
                .unwrap_or_default()
        };
        let mut item_profiles: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for entity in by_id.values() {
            if kind_of(entity) == "IfcProductDefinitionShape" {
                let reps = entity
                    .values
                    .get("Representations")
                    .map(ref_ids)
                    .unwrap_or_default();
                item_profiles.insert(entity.id.unwrap_or(0), reps);
            }
        }
        let mut representation_items: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for entity in by_id.values() {
            if kind_of(entity) == "IfcShapeRepresentation"
                && let Some(id) = entity.id
            {
                representation_items.insert(
                    id,
                    entity.values.get("Items").map(ref_ids).unwrap_or_default(),
                );
            }
        }
        let mut render_colors: BTreeMap<u64, [u8; 3]> = BTreeMap::new();
        for entity in by_id.values() {
            if kind_of(entity) == "IfcSurfaceStyleRendering"
                && let Some(color_id) = entity.values.get("SurfaceColour").and_then(ref_id)
                && let Some(color) = by_id.get(&color_id)
                && let (Some(r), Some(g), Some(b)) = (
                    lookup_number(&color.values, &["Red"]),
                    lookup_number(&color.values, &["Green"]),
                    lookup_number(&color.values, &["Blue"]),
                )
            {
                let channel =
                    |v: f64| -> u8 { (v.clamp(0., 1.) * 255.).round().clamp(0., 255.) as u8 };
                render_colors.insert(entity.id.unwrap_or(0), [channel(r), channel(g), channel(b)]);
            }
        }
        let mut style_colors: BTreeMap<u64, [u8; 3]> = BTreeMap::new();
        for entity in by_id.values() {
            if kind_of(entity) == "IfcSurfaceStyle"
                && let Some(id) = entity.id
            {
                let style_ids = entity.values.get("Styles").map(ref_ids).unwrap_or_default();
                if let Some(color) = style_ids.iter().find_map(|s| render_colors.get(s).copied()) {
                    style_colors.insert(id, color);
                }
            }
        }
        let mut item_colors: BTreeMap<u64, [u8; 3]> = BTreeMap::new();
        for entity in by_id.values() {
            if kind_of(entity) == "IfcStyledItem"
                && let Some(item_id) = entity.values.get("Item").and_then(ref_id)
            {
                let style_ids = entity.values.get("Styles").map(ref_ids).unwrap_or_default();
                if let Some(color) = style_ids.iter().find_map(|s| style_colors.get(s).copied()) {
                    item_colors.entry(item_id).or_insert(color);
                }
            }
        }
        let mut by_global_id = BTreeMap::new();
        let mut by_type_name = BTreeMap::new();
        for entity in support.iter().chain(entities) {
            let representation = entity.values.get("Representation").and_then(ref_id);
            let Some(representation) = representation else {
                continue;
            };
            let Some(color) = item_profiles
                .get(&representation)
                .into_iter()
                .flatten()
                .filter_map(|repr| representation_items.get(repr))
                .flatten()
                .find_map(|item| item_colors.get(item).copied())
            else {
                continue;
            };
            if let Some(global_id) = entity.global_id.as_ref().filter(|v| !v.trim().is_empty()) {
                by_global_id.entry(global_id.clone()).or_insert(color);
            }
            if let Some(name) = entity.name.as_ref().filter(|v| !v.trim().is_empty()) {
                by_type_name
                    .entry((kind_of(entity), name.clone()))
                    .or_insert(color);
            }
        }
        Self {
            by_global_id,
            by_type_name,
        }
    }

    fn color_for(&self, mesh: &IfcMeshRef) -> Option<[u8; 3]> {
        mesh.global_id
            .as_ref()
            .and_then(|id| self.by_global_id.get(id).copied())
            .or_else(|| {
                let entity_type =
                    canonical_type_name(mesh.entity_type.as_deref().unwrap_or_default());
                mesh.name
                    .as_ref()
                    .and_then(|name| self.by_type_name.get(&(entity_type, name.clone())).copied())
            })
    }
}

/// IFC project length unit scale to OpenArchi metres. Defaults to metres
/// when the converter output carries no explicit SI unit (or an unknown unit).
fn ifc_length_unit_scale(entities: &[IfcEntityInput]) -> f64 {
    for entity in entities {
        if entity
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .as_deref()
            != Some("IfcSIUnit")
        {
            continue;
        }
        let unit_type = entity
            .values
            .get("UnitType")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let name = entity
            .values
            .get("Name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !unit_type.eq_ignore_ascii_case("LENGTHUNIT") || !name.eq_ignore_ascii_case("METRE") {
            continue;
        }
        let prefix = entity
            .values
            .get("Prefix")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .trim()
            .to_ascii_uppercase();
        let scale = match prefix.as_str() {
            "EXA" => 1e18,
            "PETA" => 1e15,
            "TERA" => 1e12,
            "GIGA" => 1e9,
            "MEGA" => 1e6,
            "KILO" => 1e3,
            "HECTO" => 1e2,
            "DECA" => 1e1,
            "DECI" => 1e-1,
            "CENTI" => 1e-2,
            "MILLI" => 1e-3,
            "MICRO" => 1e-6,
            "NANO" => 1e-9,
            "PICO" => 1e-12,
            "FEMTO" => 1e-15,
            "ATTO" => 1e-18,
            "" => 1.0,
            _ => continue,
        };
        return scale;
    }
    1.0
}

/// Map the tolerant intermediate input into OpenArchi stores semantics plus
/// mesh proxies. Never panic and never fail the whole import because one
/// entity carries missing or mistyped attributes.
pub fn map_import(input: &IfcImportInput) -> MappedImport {
    let mut receipt = ImportReceipt {
        schema_version: IFC_IMPORT_SCHEMA_VERSION,
        status: "mapped".into(),
        ..Default::default()
    };
    count_spatial(&input.spatial.roots, &mut receipt.spatial_counts);
    let length_unit_scale = ifc_length_unit_scale(&input.support_entities);
    let semantics = build_ifc_semantics(input, length_unit_scale);
    receipt.semantic_spatial_node_count = semantics.spatial_node_count();
    let opening_semantic_count = semantics
        .elements
        .iter()
        .filter(|element| element.entity_type == "IfcOpeningElement")
        .count();
    receipt.semantic_opening_count = opening_semantic_count;
    receipt.opening_element_excluded_count = opening_semantic_count;
    receipt.semantic_element_count = semantics.elements.len() - opening_semantic_count;
    receipt.semantic_relation_count = semantics.relationships.len();
    receipt.semantic_property_count = semantics.property_count();
    let story_names = collect_story_names(&input.spatial);
    let (story_by_id, story_by_key) = collect_element_story_map(&input.spatial);

    let storey_entities: Vec<&IfcEntityInput> = input
        .entities
        .iter()
        .filter(|e| {
            e.entity_type.as_deref().map(canonical_type_name).as_deref()
                == Some("IfcBuildingStorey")
        })
        .collect();

    let mut stories: Vec<MappedStory> = Vec::new();
    let story_entity_by_name: BTreeMap<String, &IfcEntityInput> = storey_entities
        .iter()
        .filter_map(|e| Some((e.name.clone()?, *e)))
        .collect();
    for (index, name) in story_names.iter().enumerate() {
        let matched = story_entity_by_name.get(name).copied();
        let elevation = matched
            .and_then(|e| lookup_number(&e.values, &["Elevation", "elevation"]))
            .map_or(0.0, |value| value * length_unit_scale);
        let global_id = matched.and_then(|e| e.global_id.clone());
        let degraded =
            matched.is_none() || matched.is_some_and(|e| !entity_missing_attributes(e).is_empty());
        if degraded {
            receipt.attribute_missing.push(ImportIssue {
                entity_type: Some("IfcBuildingStorey".into()),
                global_id: global_id.clone(),
                name: Some(name.clone()),
                reason: "missing_attributes".into(),
            });
            receipt.attribute_missing_count += 1;
        } else {
            *receipt
                .semantic_by_type
                .entry("IfcBuildingStorey".into())
                .or_insert(0) += 1;
            receipt.mapped_semantic_count += 1;
        }
        let story_id = index as u32;
        stories.push(MappedStory {
            id: story_id,
            name: name.clone(),
            elevation,
            global_id,
            degraded,
        });
    }
    if stories.is_empty() && !storey_entities.is_empty() {
        for (index, entity) in storey_entities.iter().enumerate() {
            let name = entity
                .name
                .clone()
                .unwrap_or_else(|| format!("Storey {}", index + 1));
            let missing = entity_missing_attributes(entity);
            for reason in &missing {
                receipt.attribute_missing.push(ImportIssue {
                    entity_type: Some("IfcBuildingStorey".into()),
                    global_id: entity.global_id.clone(),
                    name: entity.name.clone(),
                    reason: (*reason).into(),
                });
            }
            if !missing.is_empty() {
                receipt.attribute_missing_count += 1;
            } else {
                *receipt
                    .semantic_by_type
                    .entry("IfcBuildingStorey".into())
                    .or_insert(0) += 1;
                receipt.mapped_semantic_count += 1;
            }
            stories.push(MappedStory {
                id: index as u32,
                name,
                elevation: lookup_number(&entity.values, &["Elevation", "elevation"])
                    .map_or(0.0, |value| value * length_unit_scale),
                global_id: entity.global_id.clone(),
                degraded: !missing.is_empty(),
            });
        }
    }

    let mut grids = Vec::new();
    let mut semantic = Vec::new();
    let mut zone_references = Vec::new();
    let mut semantic_by_name: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut space_by_name: BTreeMap<String, usize> = BTreeMap::new();

    for entity in &input.entities {
        let Some(raw_type) = entity.entity_type.as_deref() else {
            receipt.unrecognized.push(ImportIssue {
                entity_type: None,
                global_id: entity.global_id.clone(),
                name: entity.name.clone(),
                reason: "missing_type".into(),
            });
            receipt.unrecognized_count += 1;
            continue;
        };
        let entity_type = canonical_type_name(raw_type);
        if entity_type == "IfcBuildingStorey" {
            continue;
        }
        let missing = entity_missing_attributes(entity);
        let bucket = if !is_known_product_type(&entity_type) {
            EntityBucket::Unrecognized
        } else if entity_type == "IfcGrid"
            || is_semantic_type(&entity_type)
            || entity_type == "IfcSpace"
        {
            if missing.iter().any(|reason| *reason != "invalid_values") {
                EntityBucket::AttributeMissing
            } else {
                EntityBucket::Semantic
            }
        } else {
            EntityBucket::MeshOnly
        };
        let story = entity
            .id
            .and_then(|id| story_by_id.get(&id).cloned())
            .or_else(|| {
                entity.name.as_ref().and_then(|name| {
                    story_by_key
                        .get(&(entity_type.clone(), name.clone()))
                        .cloned()
                })
            });
        match bucket {
            EntityBucket::Unrecognized => {
                receipt.unrecognized.push(ImportIssue {
                    entity_type: Some(entity_type.clone()),
                    global_id: entity.global_id.clone(),
                    name: entity.name.clone(),
                    reason: "unsupported_type".into(),
                });
                receipt.unrecognized_count += 1;
            }
            EntityBucket::AttributeMissing => {
                for reason in &missing {
                    receipt.attribute_missing.push(ImportIssue {
                        entity_type: Some(entity_type.clone()),
                        global_id: entity.global_id.clone(),
                        name: entity.name.clone(),
                        reason: (*reason).into(),
                    });
                }
                receipt.attribute_missing_count += 1;
                if is_semantic_type(&entity_type) {
                    let index = semantic.len();
                    if let Some(name) = &entity.name {
                        semantic_by_name.insert((entity_type.clone(), name.clone()), index);
                    }
                    semantic.push(MappedSemanticElement {
                        entity_type,
                        global_id: entity.global_id.clone(),
                        name: entity.name.clone(),
                        story,
                        mesh_index: None,
                        degraded: true,
                    });
                } else if entity_type == "IfcSpace" {
                    let index = zone_references.len();
                    if let Some(name) = &entity.name {
                        space_by_name.insert(name.clone(), index);
                    }
                    zone_references.push(MappedZoneReference {
                        global_id: entity.global_id.clone(),
                        name: entity.name.clone(),
                        story,
                        mesh_index: None,
                        degraded: true,
                    });
                }
            }
            EntityBucket::Semantic => {
                *receipt
                    .semantic_by_type
                    .entry(entity_type.clone())
                    .or_insert(0) += 1;
                receipt.mapped_semantic_count += 1;
                if entity_type == "IfcGrid" {
                    grids.push(MappedGrid {
                        name: entity.name.clone().unwrap_or_else(|| "Grid".into()),
                        global_id: entity.global_id.clone(),
                        degraded: false,
                    });
                } else if entity_type == "IfcSpace" {
                    let index = zone_references.len();
                    if let Some(name) = &entity.name {
                        space_by_name.insert(name.clone(), index);
                    }
                    zone_references.push(MappedZoneReference {
                        global_id: entity.global_id.clone(),
                        name: entity.name.clone(),
                        story,
                        mesh_index: None,
                        degraded: false,
                    });
                    receipt.zone_reference_count += 1;
                } else {
                    let index = semantic.len();
                    if let Some(name) = &entity.name {
                        semantic_by_name.insert((entity_type.clone(), name.clone()), index);
                    }
                    semantic.push(MappedSemanticElement {
                        entity_type,
                        global_id: entity.global_id.clone(),
                        name: entity.name.clone(),
                        story,
                        mesh_index: None,
                        degraded: false,
                    });
                }
            }
            EntityBucket::MeshOnly => {
                *receipt.mesh_only_by_type.entry(entity_type).or_insert(0) += 1;
                receipt.mesh_only_count += 1;
            }
        }
    }

    let style_colors = StyleColors::build(&input.entities, &input.support_entities);
    let parametric = parametric::ParametricResolver::new(&input.entities, &input.support_entities);
    let mut mesh_proxies = Vec::new();
    let mut seen_mesh_keys: BTreeSet<(String, String)> = BTreeSet::new();
    let mut space_mesh_index: BTreeMap<String, usize> = BTreeMap::new();
    for mesh in &input.meshes {
        receipt.mesh_object_count += 1;
        let entity_type = mesh
            .entity_type
            .as_deref()
            .map(canonical_type_name)
            .filter(|t| !t.is_empty());
        let canonical = entity_type.clone().unwrap_or_default();
        let mut matched_semantic = None;
        if let Some(name) = &mesh.name {
            matched_semantic = semantic_by_name
                .get(&(canonical.clone(), name.clone()))
                .copied();
        }
        if matched_semantic.is_none()
            && let Some(global_id) = &mesh.global_id
        {
            matched_semantic = semantic
                .iter()
                .position(|item| item.global_id.as_deref() == Some(global_id.as_str()));
        }
        let mut matched_space = None;
        if canonical == "IfcSpace" {
            if let Some(name) = &mesh.name {
                matched_space = space_by_name.get(name).copied();
            }
            if matched_space.is_none()
                && let Some(global_id) = &mesh.global_id
            {
                matched_space = zone_references
                    .iter()
                    .position(|item| item.global_id.as_deref() == Some(global_id.as_str()));
            }
        }
        if mesh.vertices.len() > crate::morph::MAX_VERTICES
            || mesh.faces.len() > crate::morph::MAX_FACES
        {
            receipt.warnings.push(format!(
                "mesh for {} exceeds OpenArchi proxy limits; degraded and skipped",
                mesh.name
                    .clone()
                    .or(mesh.global_id.clone())
                    .unwrap_or_default()
            ));
            continue;
        }
        let role = if matched_semantic.is_some() {
            ProxyRole::SemanticElement
        } else if matched_space.is_some() {
            ProxyRole::SpaceReference
        } else {
            ProxyRole::MeshOnly
        };
        let story = mesh
            .name
            .as_ref()
            .and_then(|name| {
                story_by_key
                    .get(&(canonical.clone(), name.clone()))
                    .cloned()
            })
            .or_else(|| {
                matched_semantic
                    .and_then(|i| semantic.get(i))
                    .and_then(|s| s.story.clone())
            })
            .or_else(|| {
                matched_space
                    .and_then(|i| zone_references.get(i))
                    .and_then(|s| s.story.clone())
            });
        let proxy_index = mesh_proxies.len();
        mesh_proxies.push(MappedMeshProxy {
            global_id: mesh.global_id.clone(),
            entity_type: entity_type.clone(),
            name: mesh.name.clone(),
            story,
            role,
            color: mesh.material_color.or_else(|| style_colors.color_for(mesh)),
            parametric: parametric.resolve(mesh),
            vertices: mesh.vertices.clone(),
            faces: mesh.faces.clone(),
        });
        receipt.mesh_proxy_count += 1;
        if let Some(index) = matched_semantic {
            if let Some(item) = semantic.get_mut(index) {
                item.mesh_index = Some(proxy_index);
            }
        } else if let Some(index) = matched_space {
            if let Some(item) = zone_references.get_mut(index) {
                item.mesh_index = Some(proxy_index);
            }
            if let Some(name) = &mesh.name {
                space_mesh_index.insert(name.clone(), proxy_index);
            }
        } else if canonical.is_empty() {
            receipt
                .warnings
                .push("mesh object without entity type kept as mesh proxy".into());
        } else {
            let key = (
                canonical.clone(),
                mesh.global_id
                    .clone()
                    .or(mesh.name.clone())
                    .unwrap_or_default(),
            );
            if seen_mesh_keys.insert(key) {
                *receipt.mesh_only_by_type.entry(canonical).or_insert(0) += 1;
                receipt.mesh_only_count += 1;
            } else {
                receipt
                    .warnings
                    .push("duplicate mesh object kept as separate proxy".into());
            }
        }
    }
    let _ = space_mesh_index;

    receipt.unified = crate::receipt::Receipt::new(
        crate::receipt::ReceiptOperationKind::Import,
        crate::receipt::digest_value(input),
        crate::receipt::replay_fingerprint(
            &serde_json::to_value(input).unwrap_or_default(),
            &serde_json::json!(["ifc.map"]),
        ),
    );
    receipt.sync_unified_loss();
    MappedImport {
        stories,
        grids,
        semantic,
        zone_references,
        mesh_proxies,
        semantics,
        receipt,
    }
}

fn count_spatial(nodes: &[SpatialNode], counts: &mut BTreeMap<String, usize>) {
    for node in nodes {
        *counts.entry(node.kind.label()).or_insert(0) += 1;
        count_spatial(&node.children, counts);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;
    use crate::receipt::{
        ReceiptOperationKind, ReceiptUndoRef, digest_value, project_change_summary,
        replay_fingerprint,
    };

    fn minimal_input() -> IfcImportInput {
        IfcImportInput {
            spatial: SpatialTree {
                roots: vec![SpatialNode {
                    kind: SpatialKind::Project,
                    id: Some(1),
                    name: Some("P".into()),
                    children: vec![SpatialNode {
                        kind: SpatialKind::Storey,
                        id: Some(2),
                        name: Some("Ground floor".into()),
                        children: vec![],
                        elements: vec![SpatialElementRef {
                            id: Some(3),
                            entity_type: "IfcWall".into(),
                            name: Some("wall_a".into()),
                        }],
                    }],
                    elements: vec![],
                }],
            },
            support_entities: vec![],
            entities: vec![IfcEntityInput {
                id: Some(3),
                entity_type: Some("IfcWall".into()),
                global_id: Some("G-WALL".into()),
                name: Some("wall_a".into()),
                values: BTreeMap::new(),
            }],
            meshes: vec![IfcMeshRef {
                global_id: Some("G-WALL".into()),
                entity_type: Some("IfcWall".into()),
                name: Some("wall_a".into()),
                material: None,
                material_color: None,
                vertices: vec![[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]],
                faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
            }],
        }
    }

    #[test]
    fn ifc_import_receipt_unified_snapshot_and_roundtrip() {
        let input = minimal_input();
        let mapped = map_import(&input);
        let before = Project::default();
        let built = crate::ifc_import::pipeline::apply_import_to_project(&before, &mapped, true);
        let mut receipt = mapped.receipt.clone();
        receipt.finalize_unified(
            digest_value(&serde_json::json!({"source": "fixture"})),
            replay_fingerprint(
                &serde_json::json!({"source": "fixture"}),
                &serde_json::json!([{"step": "validate", "ok": true}]),
            ),
            Some(&before),
            Some(&built.project),
            ReceiptUndoRef::default(),
        );
        assert_eq!(receipt.unified.operation_kind, ReceiptOperationKind::Import);
        assert_eq!(
            receipt.unified.affected.added.len(),
            built.imported_ids.len()
        );
        assert_eq!(
            receipt.unified.property_diff.added,
            built.imported_ids.len()
        );
        let loss = receipt.unified.loss.as_ref().unwrap();
        assert_eq!(loss.semantic_usable, receipt.mapped_semantic_count);
        assert_eq!(loss.geometry_only, receipt.mesh_only_count);
        assert_eq!(loss.parameter_missing, receipt.attribute_missing_count);
        assert_eq!(receipt.unified.affected.added[0].id, built.imported_ids[0]);

        let json = serde_json::to_value(&receipt).unwrap();
        assert_eq!(json["operation_kind"], "import");
        assert!(json["input_digest"].as_str().is_some());
        assert!(json["replay_fingerprint"].as_str().is_some());
        assert_eq!(json["undo_ref"]["in_undo_stack"], false);
        assert_eq!(
            json["loss"]["semantic_usable"],
            receipt.mapped_semantic_count
        );
        assert_eq!(json["status"], "mapped");
        assert!(json["affected"]["added"].is_array());
        assert!(json["property_diff"]["added"].as_u64().is_some());
        let round: ImportReceipt = serde_json::from_value(json).unwrap();
        assert_eq!(round, receipt);

        let (affected, diff) = project_change_summary(&before, &built.project);
        assert_eq!(affected.added.len(), built.imported_ids.len());
        assert_eq!(diff.added, built.imported_ids.len());
    }

    fn style_input(material_color: Option<[u8; 3]>) -> IfcImportInput {
        use serde_json::json;
        let values = |value: serde_json::Value| -> BTreeMap<String, serde_json::Value> {
            serde_json::from_value(value).unwrap()
        };
        let support = vec![
            IfcEntityInput {
                id: Some(5),
                entity_type: Some("IfcWall".into()),
                global_id: Some("G-WALL".into()),
                name: Some("wall_a".into()),
                values: values(json!({"Representation": {"id": 10}})),
            },
            IfcEntityInput {
                id: Some(10),
                entity_type: Some("IfcProductDefinitionShape".into()),
                values: values(json!({"Representations": [{"id": 11}]})),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(11),
                entity_type: Some("IfcShapeRepresentation".into()),
                values: values(json!({"Items": [{"id": 12}]})),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(12),
                entity_type: Some("IfcTriangulatedFaceSet".into()),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(13),
                entity_type: Some("IfcStyledItem".into()),
                values: values(json!({"Item": {"id": 12}, "Styles": [{"id": 14}]})),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(14),
                entity_type: Some("IfcSurfaceStyle".into()),
                values: values(json!({"Styles": [{"id": 15}]})),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(15),
                entity_type: Some("IfcSurfaceStyleRendering".into()),
                values: values(json!({"SurfaceColour": {"id": 16}})),
                ..Default::default()
            },
            IfcEntityInput {
                id: Some(16),
                entity_type: Some("IfcColourRgb".into()),
                values: values(json!({"Red": 0.8, "Green": 0.2, "Blue": 0.1})),
                ..Default::default()
            },
        ];
        IfcImportInput {
            spatial: parse_spatial_tree(
                "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   └─ · IFCWALL #5 'wall_a'\n",
            ),
            entities: vec![IfcEntityInput {
                id: Some(5),
                entity_type: Some("IfcWall".into()),
                global_id: Some("G-WALL".into()),
                name: Some("wall_a".into()),
                values: BTreeMap::new(),
            }],
            support_entities: support,
            meshes: vec![IfcMeshRef {
                global_id: Some("G-WALL".into()),
                entity_type: Some("IfcWall".into()),
                name: Some("wall_a".into()),
                material: Some("colour1".into()),
                material_color,
                vertices: vec![[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]],
                faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
            }],
        }
    }

    #[test]
    fn mtl_and_select_colors_map_to_imported_surface() {
        let colors = parse_mtl_colors("# openbim-ifc\nnewmtl colour1\nKd 0.8 0.2 0.1\nd 1\n");
        assert_eq!(colors.get("colour1"), Some(&[204, 51, 26]));

        let style_only = map_import(&style_input(None));
        assert_eq!(style_only.mesh_proxies[0].color, Some([204, 51, 26]));
        let built = apply_import_to_project(&Project::default(), &style_only, true);
        let element = &built.project.elements[0];
        assert_ne!(element.material, crate::model::Material::Concrete);
        assert_eq!(built.project.surfaces.rgb(element.material), [204, 51, 26]);
        assert_eq!(
            built.project.surfaces.name(element.material),
            "IFC RGB #CC331A"
        );

        let mtl_wins = map_import(&style_input(Some([1, 2, 3])));
        assert_eq!(mtl_wins.mesh_proxies[0].color, Some([1, 2, 3]));
    }
}
