//! IFC semantic reading layer: spatial hierarchy, element records, property
//! sets, relationships and structured Brep topology stored with the project.

use serde::{Deserialize, Serialize};

pub const IFC_SEMANTIC_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcSemanticLayer {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spatial: Vec<IfcSpatialNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<IfcSemanticElement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relationships: Vec<IfcSemanticRelation>,
}

impl IfcSemanticLayer {
    pub fn is_empty(&self) -> bool {
        self.spatial.is_empty() && self.elements.is_empty() && self.relationships.is_empty()
    }

    pub fn validate(&self) -> Result<(), String> {
        fn walk(nodes: &[IfcSpatialNode]) -> Result<usize, String> {
            let mut count = 0usize;
            for node in nodes {
                if node.entity_type.trim().is_empty() {
                    return Err("IFC spatial node is missing entity type".into());
                }
                count += 1 + walk(&node.children)?;
            }
            Ok(count)
        }
        let count = walk(&self.spatial)?;
        if count > 100_000 || self.elements.len() > 500_000 || self.relationships.len() > 1_000_000
        {
            return Err("IFC semantic layer exceeds supported size".into());
        }
        let mut property_count = 0usize;
        for element in &self.elements {
            if element.entity_type.trim().is_empty() {
                return Err("IFC semantic element is missing entity type".into());
            }
            for set in &element.property_sets {
                property_count += set.properties.len();
            }
            for brep in &element.breps {
                if brep.vertices.len() > 1_000_000 || brep.faces.len() > 1_000_000 {
                    return Err("IFC Brep topology exceeds supported size".into());
                }
                for vertex in &brep.vertices {
                    if vertex.iter().any(|v| !v.is_finite() || v.abs() >= 100_000.) {
                        return Err("IFC Brep vertex is not finite model coordinates".into());
                    }
                }
                for face in &brep.faces {
                    if face.bounds.is_empty() {
                        return Err("IFC Brep face has no bounds".into());
                    }
                    for bound in &face.bounds {
                        if bound.vertices.len() < 3
                            || bound
                                .vertices
                                .iter()
                                .any(|index| *index as usize >= brep.vertices.len())
                        {
                            return Err("IFC Brep bound polygon index is out of range".into());
                        }
                    }
                }
            }
        }
        if property_count > 5_000_000 {
            return Err("IFC semantic property count exceeds supported size".into());
        }
        for relation in &self.relationships {
            if relation.kind.trim().is_empty() {
                return Err("IFC semantic relation is missing kind".into());
            }
        }
        Ok(())
    }

    pub fn property_count(&self) -> usize {
        self.elements
            .iter()
            .flat_map(|element| element.property_sets.iter())
            .map(|set| set.properties.len())
            .sum()
    }

    pub fn spatial_node_count(&self) -> usize {
        fn walk(nodes: &[IfcSpatialNode]) -> usize {
            nodes.iter().map(|node| 1 + walk(&node.children)).sum()
        }
        walk(&self.spatial)
    }

    pub fn element_by_global_id(&self, global_id: &str) -> Option<&IfcSemanticElement> {
        self.elements
            .iter()
            .find(|element| element.global_id.as_deref() == Some(global_id))
    }

    pub fn element_by_ifc_id(&self, ifc_id: u64) -> Option<&IfcSemanticElement> {
        self.elements
            .iter()
            .find(|element| element.ifc_id == Some(ifc_id))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcSpatialNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ifc_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<String>,
    pub entity_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<IfcSpatialNode>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcProperty {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcPropertySetRecord {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<IfcProperty>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcBrepBound {
    #[serde(default)]
    pub orientation: bool,
    #[serde(default)]
    pub outer: bool,
    pub vertices: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcBrepFace {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<IfcBrepBound>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcBrepGeometry {
    pub entity_type: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub vertices: Vec<[f64; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub faces: Vec<IfcBrepFace>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcSemanticElement {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ifc_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<String>,
    pub entity_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_sets: Vec<IfcPropertySetRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breps: Vec<IfcBrepGeometry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IfcSemanticRelation {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relating_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_ids: Vec<u64>,
}
