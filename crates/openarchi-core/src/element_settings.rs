//! Selection settings use the ordinary validated command transaction. This
//! immutable input is a dialog draft, never a second authoritative project.
use crate::{command::ModelCommand, editor::Editor, model::Element};
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct SelectionSettings {
    session: u64,
    pub original: Element,
    targets: Vec<Element>,
}

impl SelectionSettings {
    pub fn new(editor: &Editor, first: u64, ids: &[u64]) -> Result<Self, String> {
        if !ids.contains(&first) {
            return Err("Selection changed after opening settings".into());
        }
        let original = editor
            .project
            .elements
            .iter()
            .find(|e| e.id == first)
            .ok_or("Element no longer exists")?
            .clone();
        let targets = editor
            .project
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id) && same_type(e, &original))
            .cloned()
            .collect();
        Ok(Self {
            session: editor.document_session(),
            original,
            targets,
        })
    }

    pub fn count(&self) -> usize {
        self.targets.len()
    }
    pub fn ids(&self) -> Vec<u64> {
        self.targets.iter().map(|e| e.id).collect()
    }

    /// Only changed fields are shared. Positions, host IDs, contours and all
    /// other untouched fields stay with each target. Validate the whole batch
    /// before committing once, including layer/element/design locks.
    pub fn commands(&self, editor: &Editor, edited: &Element) -> Result<Vec<ModelCommand>, String> {
        if self.session != editor.document_session() {
            return Err("Settings belong to another project".into());
        }
        if edited.id != self.original.id || !same_type(edited, &self.original) {
            return Err("Settings element type or identity changed".into());
        }
        let before = value(&self.original)?;
        let after = value(edited)?;
        let mut commands = Vec::new();
        for target in &self.targets {
            if editor.project.elements.iter().find(|e| e.id == target.id) != Some(target) {
                return Err("Selection changed after opening settings".into());
            }
            let mut candidate = value(target)?;
            merge_changes(&before, &after, &mut candidate);
            // A frozen GSM definition is atomic. Merging dictionaries from two
            // different library parts would corrupt identity and dependencies.
            if let (
                crate::model::Shape::GsmObject { spec: old },
                crate::model::Shape::GsmObject { spec: new },
            ) = (&self.original.shape, &edited.shape)
            {
                if old.bundle.identity() != new.bundle.identity() {
                    candidate["shape"]["spec"]["bundle"] = after["shape"]["spec"]["bundle"].clone();
                    candidate["shape"]["spec"]["parameters"] =
                        after["shape"]["spec"]["parameters"].clone();
                    if self.original.name == old.bundle.definition().name
                        && edited.name == new.bundle.definition().name
                        && let crate::model::Shape::GsmObject { spec } = &target.shape
                    {
                        candidate["name"] =
                            serde_json::json!(if target.name == spec.bundle.definition().name {
                                new.bundle.definition().name.clone()
                            } else {
                                target.name.clone()
                            });
                    }
                }
            }
            let mut candidate: Element =
                serde_json::from_value(candidate).map_err(|e| e.to_string())?;
            if target.wall_settings.is_none()
                && candidate.wall_settings.as_ref() == Some(&crate::wall::WallSettings::default())
            {
                candidate.wall_settings = None;
            }
            if target.slab_contour.is_none()
                && candidate.slab_contour.as_ref() == Some(&crate::slab_geometry::contour(target))
            {
                candidate.slab_contour = None;
            }
            // Normalization supplies defaults only for diffing, not storage.
            if value(target)? != value(&candidate)? {
                commands.push(ModelCommand::UpdateElement { element: candidate });
            }
        }
        Ok(commands)
    }
    pub fn apply(&mut self, editor: &mut Editor, edited: &Element) -> Result<(), String> {
        let commands = self.commands(editor, edited)?;
        if !commands.is_empty() {
            let prepared = editor
                .prepare_change(editor.revision, commands)
                .map_err(|e| e.message)?;
            editor
                .commit_change(&crate::storage::new_document_identity(), &prepared)
                .map_err(|e| e.message)?;
        }
        self.original = editor
            .project
            .elements
            .iter()
            .find(|e| e.id == edited.id)
            .ok_or("Element no longer exists")?
            .clone();
        for target in &mut self.targets {
            *target = editor
                .project
                .elements
                .iter()
                .find(|e| e.id == target.id)
                .ok_or("Element no longer exists")?
                .clone();
        }
        Ok(())
    }
}

pub fn same_type(a: &Element, b: &Element) -> bool {
    a.kind() == b.kind()
        && crate::transfer::TransferType::of(a) == crate::transfer::TransferType::of(b)
}

fn value(element: &Element) -> Result<Value, String> {
    let mut element = element.clone();
    if matches!(element.shape, crate::model::Shape::Wall { .. }) {
        element.wall_settings.get_or_insert_default();
    }
    if matches!(element.shape, crate::model::Shape::Slab { .. }) {
        element.slab_contour = Some(crate::slab_geometry::contour(&element));
    }
    let mut value = serde_json::to_value(&element).map_err(|e| e.to_string())?;
    // A default column plan is omitted by serde; make it explicit so editing
    // one display property cannot overwrite another target's nondefault plan.
    if let crate::model::Shape::Column { plan, .. } = &element.shape {
        value["shape"]["plan"] = serde_json::to_value(plan).map_err(|e| e.to_string())?;
    }
    Ok(value)
}

/// Internal structural comparison of two typed Elements. Arrays and variant
/// switches are one property; object members retain independent values.
fn merge_changes(before: &Value, after: &Value, target: &mut Value) {
    if before == after {
        return;
    }
    if let (Value::Object(a), Value::Object(b), Value::Object(t)) = (before, after, &mut *target) {
        for (key, value) in b {
            if a.get(key) == Some(value) {
                continue;
            }
            if let (Some(old), Some(current)) = (a.get(key), t.get_mut(key)) {
                merge_changes(old, value, current);
            } else {
                t.insert(key.clone(), value.clone());
            }
        }
        for key in a.keys().filter(|k| !b.contains_key(*k)) {
            t.remove(key);
        }
    } else {
        *target = after.clone();
    }
}
