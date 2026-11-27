//! Derived whole-object preview only. The authoritative command remains the
//! existing Editor edit/reshape path. No project, history or file I/O is retained.
use crate::{
    derivation_cache::GeometrySource,
    editing::EditCommand,
    editor::Editor,
    model::{Element, Shape},
};
use glam::{DMat4, DVec3};
use std::{collections::BTreeMap, sync::Arc};
type Template = Result<(Arc<GeometrySource>, DMat4), String>;
#[derive(Default)]
pub(crate) struct ObjectEditPreview {
    templates: BTreeMap<u64, (String, Template)>,
}
pub(crate) struct Item {
    pub element: Element,
    pub source: Arc<GeometrySource>,
    pub transform: DMat4,
}
impl Item {
    pub fn edges(&self, model: bool) -> Vec<[DVec3; 2]> {
        let GeometrySource::GsmObject(g) = self.source.as_ref() else {
            return Vec::new();
        };
        if model {
            g.mesh
                .edges
                .iter()
                .map(|e| e.map(|p| self.transform.transform_point3(p)))
                .collect()
        } else {
            g.plan_lines
                .iter()
                .map(|e| e.map(|p| self.transform.transform_point3(DVec3::new(p.x, p.y, 0.))))
                .collect()
        }
    }
}
impl ObjectEditPreview {
    pub fn prepare(
        &mut self,
        editor: &Editor,
        ids: &[u64],
        command: &EditCommand,
    ) -> Result<Vec<Item>, String> {
        let elements = crate::editing::gsm_preview_elements(editor, ids, command)?;
        self.templates
            .retain(|id, _| elements.iter().any(|e| e.id == *id) || ids.contains(id));
        let mut output = Vec::with_capacity(elements.len());
        for element in elements {
            let Shape::GsmObject { spec } = &element.shape else {
                unreachable!()
            };
            let key = crate::automation_journal::canonical_hash(&(
                editor.document_session(),
                super::EVALUATOR_RULE_VERSION,
                spec.bundle.identity(),
                &spec.parameters,
                &spec.material_bindings,
                spec.random_seed,
            ))?;
            if self
                .templates
                .get(&element.id)
                .is_none_or(|(k, _)| *k != key)
            {
                let original = editor.project.elements.iter().find(|e| e.id == element.id);
                let result = if let Some(original) = original {
                    let Shape::GsmObject { spec: old } = &original.shape else {
                        return Err("GSM object changed".into());
                    };
                    if old.bundle.identity() == spec.bundle.identity()
                        && old.parameters == spec.parameters
                        && old.material_bindings == spec.material_bindings
                        && old.random_seed == spec.random_seed
                    {
                        editor
                            .geometry_source(original.id)
                            .map(|h| {
                                (
                                    h.source,
                                    old.transform(editor.project.elevation(original.story))
                                        .inverse(),
                                )
                            })
                            .map_err(|e| e.message)
                    } else {
                        local(spec, element.id)
                    }
                } else {
                    local(spec, element.id)
                };
                self.templates.insert(element.id, (key, result));
            }
            let (source, inverse) = self.templates[&element.id].1.clone()?;
            let transform = spec.transform(editor.project.elevation(element.story)) * inverse;
            let GeometrySource::GsmObject(g) = source.as_ref() else {
                return Err("GSM preview type mismatch".into());
            };
            if !transform.is_finite()
                || !crate::precision::GeometryContext::point_in_range(spec.position)
                || !spec.bottom_offset.is_finite()
                || spec.bottom_offset.abs() > 10000.
            {
                return Err("Invalid GSM placement".into());
            }
            let limit = crate::precision::LOCAL_COORDINATE_LIMIT_M;
            if g.mesh
                .triangles
                .iter()
                .flatten()
                .copied()
                .chain(g.mesh.edges.iter().flatten().copied())
                .chain(g.hotspots.iter().copied())
                .chain(
                    g.plan_lines
                        .iter()
                        .flatten()
                        .map(|p| DVec3::new(p.x, p.y, 0.)),
                )
                .map(|p| transform.transform_point3(p))
                .any(|p| !p.is_finite() || p.abs().max_element() >= limit)
            {
                return Err("GSM geometry outside project coordinate range".into());
            }
            output.push(Item {
                element,
                source,
                transform,
            });
        }
        Ok(output)
    }
}
fn local(spec: &super::instance::Instance, id: u64) -> Template {
    let mut local = spec.clone();
    local.position = Default::default();
    local.rotation_degrees = 0.;
    local.bottom_offset = 0.;
    local
        .snapshot(id, 0.)
        .map(|g| (Arc::new(GeometrySource::GsmObject(g)), DMat4::IDENTITY))
}
