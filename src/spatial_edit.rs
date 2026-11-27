//! Typed partial edits. Resolve against the current transaction state, never a cached template.
use crate::{
    command::ModelCommand,
    model::{Element, Project, Shape},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SpatialParameters {
    pub name: String,
    pub height_m: f64,
    pub bottom_offset_m: f64,
    pub purpose: Option<String>,
}
pub fn parameters(element: &Element) -> Option<SpatialParameters> {
    let (height_m, bottom_offset_m, purpose) = match &element.shape {
        Shape::ConceptMass { spec } => (spec.envelope_height(), spec.envelope_bottom(), None),
        Shape::Zone { spec } => (spec.height, spec.bottom_offset, Some(spec.purpose.clone())),
        _ => return None,
    };
    Some(SpatialParameters {
        name: element.name.clone(),
        height_m,
        bottom_offset_m,
        purpose,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum SpatialPatch {
    ConceptMass {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "f64")]
        height: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "f64")]
        bottom_offset: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        name: Option<String>,
    },
    Zone {
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "f64")]
        height: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "f64")]
        bottom_offset: Option<f64>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        name: Option<String>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        #[schemars(with = "String")]
        purpose: Option<String>,
    },
}
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
impl SpatialPatch {
    pub fn updated(&self, source: &Element) -> Result<Element, String> {
        let mut element = source.clone();
        let name = match (self, &mut element.shape) {
            (
                Self::ConceptMass {
                    height,
                    bottom_offset,
                    name,
                },
                Shape::ConceptMass { spec },
            ) => {
                if height.is_none() && bottom_offset.is_none() && name.is_none() {
                    return Err("Empty spatial patch".into());
                }
                if height.is_some() || bottom_offset.is_some() {
                    spec.set_envelope(
                        height.unwrap_or_else(|| spec.envelope_height()),
                        bottom_offset.unwrap_or_else(|| spec.envelope_bottom()),
                    )?;
                }
                name
            }
            (
                Self::Zone {
                    height,
                    bottom_offset,
                    name,
                    purpose,
                },
                Shape::Zone { spec },
            ) => {
                if height.is_none()
                    && bottom_offset.is_none()
                    && name.is_none()
                    && purpose.is_none()
                {
                    return Err("Empty spatial patch".into());
                }
                if let Some(value) = height {
                    spec.height = *value;
                }
                if let Some(value) = bottom_offset {
                    spec.bottom_offset = *value;
                }
                if let Some(value) = purpose {
                    spec.purpose = value.clone();
                }
                spec.validate()?;
                name
            }
            _ => return Err("Spatial patch type does not match target".into()),
        };
        if let Some(name) = name {
            if name.trim().is_empty() || name.len() > 256 {
                return Err("Invalid spatial element name".into());
            }
            element.name = name.clone();
        }
        Ok(element)
    }
    pub fn command(&self, project: &Project, id: u64) -> Result<ModelCommand, String> {
        let source = project
            .elements
            .iter()
            .find(|e| e.id == id)
            .ok_or("Spatial patch target not found")?;
        Ok(ModelCommand::UpdateElement {
            element: self.updated(source)?,
        })
    }
}

/// Explicit read-only capabilities; no permission grant or successful-validation claim.
pub fn capabilities(element: &Element) -> serde_json::Value {
    use serde_json::json;
    match &element.shape {
        Shape::ConceptMass { spec } => {
            json!({"operation":"patch_spatial","type":"concept_mass","fields":["height","bottom_offset","name"],"units":{"height":"m","bottom_offset":"m"},"height":spec.envelope_height(),"bottom_offset":spec.envelope_bottom(),"semantics":"actual authored envelope; other fields preserved; not statutory building height","geometry_replacement":false})
        }
        Shape::Zone { spec } => {
            json!({"operation":"patch_spatial","type":"zone","fields":["height","bottom_offset","name","purpose"],"units":{"height":"m","bottom_offset":"m"},"height":spec.height,"bottom_offset":spec.bottom_offset,"semantics":"authored clear height; explicit boundary; other fields preserved","geometry_replacement":false})
        }
        _ => serde_json::Value::Null,
    }
}
