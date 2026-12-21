//! Independent GSM definition/strict GDL kernel. No Archicad IPC or process use.
//! XML is an explicit adapter boundary; a parsed definition is not compatibility.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod boolean;
pub mod catalog;
mod catalog_cache;
pub mod edit_preview;
mod eval;
mod expr;
pub mod instance;
mod polygon;
mod program;
pub mod query;
pub mod source;
pub mod surface_catalog;
mod tessellation;
pub mod tool;
#[cfg(any(test, feature = "test-support"))]
pub use eval::evaluation_calls;
pub use eval::{Evaluation, Library, ParameterRule, evaluate, evaluate_with_seed};
/// Version of independent evaluation semantics; external consumers bind this
/// alongside the host build identity and immutable definition/input identity.
pub const EVALUATOR_RULE_VERSION: u32 = 3;
/// Additive explicit binding contract; legacy unbound geometry/admission remains rule 3.
pub const MATERIAL_BINDING_RULE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Parameter {
    pub name: String,
    pub kind: String,
    pub description: String,
    pub value: Option<f64>,
    pub raw_value: String,
    pub flags: Vec<String>,
    /// Native Fix marks the fixed-parameter set, not permission to edit.
    pub fixed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub array: Option<ParameterArray>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dictionary: Option<serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ParameterArray {
    pub dimensions: Vec<usize>,
    pub cells: Vec<ParameterCell>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ParameterCell {
    pub indices: Vec<usize>,
    pub raw_value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct MacroReference {
    pub name: String,
    pub main_guid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Definition {
    #[serde(default = "default_placeable")]
    pub placeable: bool,
    #[serde(default)]
    pub ancestry: Vec<String>,
    pub name: String,
    pub main_guid: String,
    pub version: u32,
    pub parameters: Vec<Parameter>,
    pub macros: Vec<MacroReference>,
    pub scripts: BTreeMap<String, String>,
    pub xml_sha256: String,
}

fn default_placeable() -> bool {
    true
}

impl Definition {
    pub fn validate(&self) -> Result<(), String> {
        if self.main_guid.len() != 36
            || self.main_guid.bytes().enumerate().any(|(i, b)| {
                if [8, 13, 18, 23].contains(&i) {
                    b != b'-'
                } else {
                    !b.is_ascii_hexdigit()
                }
            })
        {
            return Err("INVALID_GSM_IDENTITY".into());
        }
        if self.parameters.len() > 4096
            || self.macros.len() > 4096
            || self.scripts.values().map(String::len).sum::<usize>() > 32 * 1024 * 1024
        {
            return Err("GSM_DEFINITION_SIZE_LIMIT".into());
        }
        let mut names = std::collections::BTreeSet::new();
        for p in &self.parameters {
            if let Some(a) = &p.array {
                if a.dimensions.is_empty()
                    || a.dimensions.len() > 2
                    || a.dimensions.iter().any(|n| *n == 0 || *n > 65536)
                    || a.dimensions.iter().product::<usize>() > 65536
                    || a.cells.len() > 65536
                    || a.cells.iter().any(|c| {
                        c.indices.len() != a.dimensions.len()
                            || c.indices
                                .iter()
                                .zip(&a.dimensions)
                                .any(|(i, n)| *i == 0 || i > n)
                            || c.raw_value.len() > 65536
                    })
                {
                    return Err("GDL_ARRAY_BUDGET".into());
                }
            }
            if p.name.is_empty() || !names.insert(p.name.to_ascii_lowercase()) {
                return Err("INVALID_OR_DUPLICATE_GSM_PARAMETER".into());
            }
            if let Some(v) = p.value {
                if !v.is_finite()
                    || !["Length", "Angle", "RealNum", "Integer", "Boolean"]
                        .contains(&p.kind.as_str())
                {
                    return Err(format!("INVALID_NUMERIC_GSM_PARAMETER: {}", p.name));
                }
                if (p.kind == "Integer" && v.fract() != 0.)
                    || (p.kind == "Boolean" && v != 0. && v != 1.)
                {
                    return Err(format!("INVALID_TYPED_GSM_DEFAULT: {}", p.name));
                }
            }
        }
        Ok(())
    }
}

pub fn parse_xml(name: &str, xml: &str) -> Result<Definition, String> {
    use sha2::{Digest, Sha256};
    if xml.len() > 32 * 1024 * 1024 {
        return Err("GSM_XML_SIZE_LIMIT".into());
    }
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("INVALID_GSM_XML: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("Symbol") {
        return Err("GSM_XML_EXPECTED_SYMBOL".into());
    }
    let main_guid = root.attribute("MainGUID").ok_or("GSM_IDENTITY_MISSING")?;
    if main_guid.len() != 36
        || main_guid.bytes().enumerate().any(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b != b'-'
            } else {
                !b.is_ascii_hexdigit()
            }
        })
    {
        return Err("INVALID_GSM_IDENTITY".into());
    }
    let mut parameters = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    for p in root
        .children()
        .filter(|n| n.has_tag_name("ParamSection"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("Parameters"))
        .flat_map(|n| n.children())
        .filter(|n| n.is_element())
    {
        let pname = p.attribute("Name").ok_or("GSM_PARAMETER_NAME_MISSING")?;
        if !names.insert(pname.to_ascii_lowercase()) {
            return Err(format!("DUPLICATE_GSM_PARAMETER: {pname}"));
        }
        let text = |tag| {
            p.children()
                .find(|n| n.has_tag_name(tag))
                .and_then(|n| n.text())
                .unwrap_or("")
        };
        let kind = p.tag_name().name();
        let raw = text("Value");
        let value = match kind {
            // XML/GDL angle values are decimal degrees. SDK bridge evidence
            // uses radians and is explicitly converted only in comparison tools.
            "Length" | "Angle" | "RealNum" | "Integer" | "Boolean" => {
                // Arrays deliberately remain unsupported; never invent a scalar zero.
                if raw.is_empty() {
                    None
                } else {
                    let v = raw
                        .parse::<f64>()
                        .map_err(|_| format!("INVALID_PARAMETER_VALUE: {pname}"))?;
                    if !v.is_finite() {
                        return Err(format!("NONFINITE_PARAMETER: {pname}"));
                    }
                    Some(v)
                }
            }
            _ => None,
        };
        parameters.push(Parameter {
            name: pname.to_owned(),
            kind: kind.to_owned(),
            value,
            raw_value: raw.to_owned(),
            description: unquote(text("Description")),
            flags: p
                .children()
                .filter(|n| n.has_tag_name("Flags"))
                .flat_map(|n| n.children())
                .filter(|n| n.is_element())
                .map(|n| n.tag_name().name().to_owned())
                .collect(),
            fixed: p.children().any(|n| n.has_tag_name("Fix")),
            array: p
                .children()
                .find(|n| n.has_tag_name("ArrayValues"))
                .map(|n| {
                    let first = n
                        .attribute("FirstDimension")
                        .unwrap_or("0")
                        .parse::<usize>()
                        .map_err(|_| "GSM_ARRAY_DIMENSION")?;
                    let second = n
                        .attribute("SecondDimension")
                        .unwrap_or("0")
                        .parse::<usize>()
                        .map_err(|_| "GSM_ARRAY_DIMENSION")?;
                    let dimensions = if second > 0 {
                        vec![first, second]
                    } else {
                        vec![first]
                    };
                    let cells = n
                        .children()
                        .filter(|n| n.has_tag_name("AVal"))
                        .map(|c| {
                            let row = c
                                .attribute("Row")
                                .unwrap_or("1")
                                .parse::<usize>()
                                .map_err(|_| "GSM_ARRAY_INDEX")?;
                            let col = c
                                .attribute("Column")
                                .unwrap_or("1")
                                .parse::<usize>()
                                .map_err(|_| "GSM_ARRAY_INDEX")?;
                            Ok(ParameterCell {
                                indices: if second > 0 {
                                    vec![row, col]
                                } else {
                                    vec![row]
                                },
                                raw_value: c.text().unwrap_or("").to_owned(),
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    Ok::<_, String>(ParameterArray { dimensions, cells })
                })
                .transpose()?,
            dictionary: if kind == "Dictionary" {
                p.children()
                    .find(|n| n.has_tag_name("Value"))
                    .map(|n| dictionary_value(n, 0))
                    .transpose()?
            } else {
                None
            },
        });
        if parameters.len() > 4096 {
            return Err("GSM_PARAMETER_LIMIT".into());
        }
    }
    let macros = root
        .children()
        .filter(|n| n.has_tag_name("CalledMacros"))
        .flat_map(|n| n.children())
        .filter(|n| n.has_tag_name("Macro"))
        .map(|n| MacroReference {
            name: unquote(
                n.children()
                    .find(|n| n.has_tag_name("MName"))
                    .and_then(|n| n.text())
                    .unwrap_or(""),
            ),
            main_guid: n
                .children()
                .find(|n| n.has_tag_name("MainGUID"))
                .and_then(|n| n.text())
                .map(str::to_owned),
        })
        .collect();
    let mut scripts = BTreeMap::new();
    for n in root
        .children()
        .filter(|n| n.is_element() && n.tag_name().name().starts_with("Script_"))
    {
        let key = n.tag_name().name().to_owned();
        if scripts.contains_key(&key) {
            return Err(format!("DUPLICATE_GSM_SCRIPT: {key}"));
        }
        if n.children().any(|c| c.is_element()) {
            return Err("INVALID_GSM_SCRIPT_CONTENT".into());
        }
        scripts.insert(
            key,
            n.children()
                .filter(|c| c.is_text())
                .filter_map(|c| c.text())
                .collect(),
        );
    }
    let definition = Definition {
        placeable: root.attribute("IsPlaceable").is_none_or(|s| s == "true"),
        ancestry: root
            .children()
            .filter(|n| n.has_tag_name("Ancestry"))
            .flat_map(|n| n.children())
            .filter(|n| n.has_tag_name("MainGUID"))
            .filter_map(|n| n.text())
            .map(|s| s.to_ascii_uppercase())
            .collect(),
        name: name.to_owned(),
        main_guid: main_guid.to_ascii_uppercase(),
        version: root
            .attribute("Version")
            .ok_or("GSM_VERSION_MISSING")?
            .parse()
            .map_err(|_| "INVALID_GSM_VERSION")?,
        parameters,
        macros,
        scripts,
        xml_sha256: format!("{:x}", Sha256::digest(xml.as_bytes())),
    };
    definition.validate()?;
    Ok(definition)
}

fn unquote(value: &str) -> String {
    let t = value.trim();
    t.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(t)
        .to_owned()
}

fn dictionary_value(
    node: roxmltree::Node<'_, '_>,
    depth: usize,
) -> Result<serde_json::Value, String> {
    if depth > 32 {
        return Err("GSM_DICTIONARY_DEPTH".into());
    }
    let tag = node.tag_name().name();
    if tag == "Value" || tag == "Dictionary" {
        let mut result = serde_json::Map::new();
        for c in node.children().filter(|c| c.is_element()) {
            let key = c.attribute("Name").ok_or("GSM_DICTIONARY_KEY")?.to_owned();
            if result.len() >= 16384
                || result
                    .insert(key, dictionary_value(c, depth + 1)?)
                    .is_some()
            {
                return Err("GSM_DICTIONARY_KEYS".into());
            }
        }
        Ok(serde_json::Value::Object(result))
    } else if tag == "Array" {
        let mut result = Vec::new();
        for c in node.children().filter(|c| c.is_element()) {
            let i = c
                .attribute("Index")
                .unwrap_or("0")
                .parse::<usize>()
                .map_err(|_| "GSM_DICTIONARY_INDEX")?;
            if i == 0 || i > 65536 {
                return Err("GSM_DICTIONARY_INDEX".into());
            }
            result.resize(result.len().max(i), serde_json::Value::Null);
            result[i - 1] = dictionary_value(c, depth + 1)?;
        }
        Ok(serde_json::Value::Array(result))
    } else if tag == "String" {
        Ok(serde_json::json!(unquote(node.text().unwrap_or(""))))
    } else if ["Integer", "Real", "RealNum", "Boolean", "Length", "Angle"].contains(&tag) {
        let n = node
            .text()
            .unwrap_or("")
            .parse::<f64>()
            .map_err(|_| "GSM_DICTIONARY_NUMBER")?;
        if !n.is_finite() {
            return Err("GSM_DICTIONARY_NUMBER".into());
        }
        Ok(serde_json::json!(n))
    } else {
        Err(format!("GSM_DICTIONARY_TYPE: {tag}"))
    }
}
