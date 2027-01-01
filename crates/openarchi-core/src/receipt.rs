//! Unified operation receipt shared by import channels and AI proposal landing.
//!
//! A receipt answers: what changed, which input it came from, how the same
//! input fingerprints on replay, whether an undo entry exists, and (for imports)
//! what semantic information was lost. It never stores timestamps, random IDs
//! or undo cursors in the replay fingerprint.

use crate::command::ProjectDelta;
use crate::model::{Element, Project, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptOperationKind {
    #[default]
    Import,
    ProposalApply,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptAffectedItem {
    pub id: u64,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptAffected {
    #[serde(default)]
    pub added: Vec<ReceiptAffectedItem>,
    #[serde(default)]
    pub modified: Vec<ReceiptAffectedItem>,
    #[serde(default)]
    pub removed: Vec<ReceiptAffectedItem>,
}

impl ReceiptAffected {
    pub fn counts(&self) -> (usize, usize, usize) {
        (self.added.len(), self.modified.len(), self.removed.len())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReceiptPropertyChange {
    pub element_id: u64,
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReceiptPropertyDiff {
    #[serde(default)]
    pub added: usize,
    #[serde(default)]
    pub modified: usize,
    #[serde(default)]
    pub removed: usize,
    #[serde(default)]
    pub changes: Vec<ReceiptPropertyChange>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptUndoRef {
    #[serde(default)]
    pub in_undo_stack: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision_after: Option<u64>,
}

impl ReceiptUndoRef {
    pub fn from_command(command_id: impl Into<String>, before: u64, after: u64) -> Self {
        Self {
            in_undo_stack: true,
            command_id: Some(command_id.into()),
            revision_before: Some(before),
            revision_after: Some(after),
        }
    }
    pub fn recorded_without_id(before: u64, after: u64) -> Self {
        Self {
            in_undo_stack: true,
            command_id: None,
            revision_before: Some(before),
            revision_after: Some(after),
        }
    }
}

/// Import loss semantics retained from the IFC and CAD channels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportLoss {
    /// Entities mapped with usable BIM semantics.
    #[serde(default)]
    pub semantic_usable: usize,
    /// Entities retained only as geometry (mesh/reference).
    #[serde(default)]
    pub geometry_only: usize,
    /// Entities whose required attributes/parameters were missing.
    #[serde(default)]
    pub parameter_missing: usize,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub details: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub operation_kind: ReceiptOperationKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apply_id: Option<String>,
    pub input_digest: String,
    pub affected: ReceiptAffected,
    pub property_diff: ReceiptPropertyDiff,
    pub replay_fingerprint: String,
    pub undo_ref: ReceiptUndoRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loss: Option<ImportLoss>,
}

impl Default for Receipt {
    fn default() -> Self {
        Self {
            operation_kind: ReceiptOperationKind::Import,
            apply_id: None,
            input_digest: String::new(),
            affected: ReceiptAffected::default(),
            property_diff: ReceiptPropertyDiff::default(),
            replay_fingerprint: String::new(),
            undo_ref: ReceiptUndoRef::default(),
            loss: None,
        }
    }
}

impl Receipt {
    pub fn new(
        operation_kind: ReceiptOperationKind,
        input_digest: impl Into<String>,
        replay_fingerprint: impl Into<String>,
    ) -> Self {
        Self {
            operation_kind,
            input_digest: input_digest.into(),
            replay_fingerprint: replay_fingerprint.into(),
            ..Self::default()
        }
    }
    pub fn with_apply_id(mut self, apply_id: impl Into<String>) -> Self {
        self.apply_id = Some(apply_id.into());
        self
    }
    pub fn with_undo_ref(mut self, undo_ref: ReceiptUndoRef) -> Self {
        self.undo_ref = undo_ref;
        self
    }
    pub fn with_loss(mut self, loss: ImportLoss) -> Self {
        self.loss = Some(loss);
        self
    }
    pub fn with_project_change(mut self, before: &Project, after: &Project) -> Self {
        let (affected, diff) = project_change_summary(before, after);
        self.affected = affected;
        self.property_diff = diff;
        self
    }
    pub fn with_affected_and_diff(
        mut self,
        affected: ReceiptAffected,
        property_diff: ReceiptPropertyDiff,
    ) -> Self {
        self.affected = affected;
        self.property_diff = property_diff;
        self
    }
}

/// SHA-256 over a canonical JSON encoding. Struct/map ordering is deterministic.
pub fn digest_value<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_default();
    format!("{:x}", Sha256::digest(&bytes))
}

pub fn digest_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Replay fingerprint uses ONLY semantic input and ordered operation descriptors.
pub fn replay_fingerprint(input: &Value, operations: &Value) -> String {
    digest_value(&json!({
        "input": input,
        "operations": operations,
    }))
}

fn one_line(text: &str) -> String {
    let compact = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.chars().count() > 96 {
        let mut out: String = compact.chars().take(93).collect();
        out.push_str("...");
        out
    } else {
        compact
    }
}

pub fn describe_element(element: &Element) -> String {
    let name = one_line(&element.name);
    if name.is_empty() {
        format!("{} #{}", element.kind(), element.id)
    } else {
        format!("{} #{} · {}", element.kind(), element.id, name)
    }
}

fn number_value(value: f64) -> Value {
    serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn point_value(point: crate::model::Point) -> Value {
    json!({"x": number_value(point.x), "y": number_value(point.y)})
}

/// Compact per-element property snapshot used for deterministic diffs.
pub fn element_property_snapshot(element: &Element) -> BTreeMap<String, Value> {
    let mut fields = BTreeMap::new();
    fields.insert("name".into(), json!(element.name));
    fields.insert("story".into(), json!(element.story));
    fields.insert(
        "material".into(),
        serde_json::to_value(&element.material).unwrap_or(Value::Null),
    );
    fields.insert(
        "layer".into(),
        serde_json::to_value(&element.layer).unwrap_or(Value::Null),
    );
    match &element.shape {
        Shape::Wall {
            start,
            end,
            thickness,
            height,
        } => {
            fields.insert("height_m".into(), number_value(*height));
            fields.insert("thickness_m".into(), number_value(*thickness));
            fields.insert("start".into(), point_value(*start));
            fields.insert("end".into(), point_value(*end));
        }
        Shape::Slab {
            min,
            max,
            thickness,
            ..
        } => {
            fields.insert("thickness_m".into(), number_value(*thickness));
            fields.insert("min".into(), point_value(*min));
            fields.insert("max".into(), point_value(*max));
        }
        Shape::Column {
            center,
            height,
            bottom_offset,
            ..
        } => {
            fields.insert("height_m".into(), number_value(*height));
            fields.insert("bottom_offset_m".into(), number_value(*bottom_offset));
            fields.insert("center".into(), point_value(*center));
        }
        Shape::Zone { spec } => {
            fields.insert("height_m".into(), number_value(spec.height));
            fields.insert("bottom_offset_m".into(), number_value(spec.bottom_offset));
            fields.insert("purpose".into(), json!(spec.purpose));
        }
        Shape::CurtainWall { spec } => {
            fields.insert("height_m".into(), number_value(spec.height));
            fields.insert("bottom_offset_m".into(), number_value(spec.bottom_offset));
        }
        Shape::Railing { spec } => {
            fields.insert("height_m".into(), number_value(spec.height));
            fields.insert("bottom_offset_m".into(), number_value(spec.bottom_offset));
        }
        Shape::Roof { spec } => {
            fields.insert("thickness_m".into(), number_value(spec.thickness));
        }
        Shape::Shell { spec } => {
            fields.insert("thickness_m".into(), number_value(spec.thickness_m));
        }
        Shape::Stair { spec } => {
            fields.insert("thickness_m".into(), number_value(spec.slab_thickness));
        }
        Shape::Ramp { spec } => {
            fields.insert("thickness_m".into(), number_value(spec.slab_thickness));
        }
        Shape::Morph { spec } => {
            fields.insert("vertex_count".into(), json!(spec.vertices.len()));
            fields.insert("face_count".into(), json!(spec.faces.len()));
        }
        other => {
            fields.insert(
                "shape".into(),
                serde_json::to_value(other).unwrap_or(Value::Null),
            );
        }
    }
    fields
}

pub fn project_change_summary(
    before: &Project,
    after: &Project,
) -> (ReceiptAffected, ReceiptPropertyDiff) {
    let delta = ProjectDelta::between(before, after);
    let mut affected = ReceiptAffected::default();
    let mut changes = Vec::new();
    let mut added = 0usize;
    let mut modified = 0usize;
    let mut removed = 0usize;
    let mut edits = delta.elements;
    edits.sort_by_key(|edit| edit.id);
    for edit in edits {
        match (edit.before.as_ref(), edit.after.as_ref()) {
            (None, Some(after)) => {
                added += 1;
                affected.added.push(ReceiptAffectedItem {
                    id: edit.id,
                    description: describe_element(after),
                });
            }
            (Some(before), None) => {
                removed += 1;
                affected.removed.push(ReceiptAffectedItem {
                    id: edit.id,
                    description: describe_element(before),
                });
            }
            (Some(before), Some(after)) => {
                modified += 1;
                affected.modified.push(ReceiptAffectedItem {
                    id: edit.id,
                    description: describe_element(after),
                });
                let before_fields = element_property_snapshot(before);
                let after_fields = element_property_snapshot(after);
                let keys: BTreeSet<&str> = before_fields
                    .keys()
                    .chain(after_fields.keys())
                    .map(String::as_str)
                    .collect();
                for key in keys {
                    let old = before_fields.get(key).cloned();
                    let new = after_fields.get(key).cloned();
                    if old != new {
                        changes.push(ReceiptPropertyChange {
                            element_id: edit.id,
                            field: key.to_owned(),
                            before: old,
                            after: new,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    changes.sort_by(|a, b| {
        a.element_id
            .cmp(&b.element_id)
            .then_with(|| a.field.cmp(&b.field))
    });
    let property_diff = ReceiptPropertyDiff {
        added,
        modified,
        removed,
        changes,
    };
    (affected, property_diff)
}

/// Build the proposal_apply receipt from the committed before/after model.
pub fn proposal_apply_receipt(
    before: &Project,
    after: &Project,
    apply_id: Option<String>,
    input_digest: String,
    fingerprint: String,
    undo_ref: ReceiptUndoRef,
) -> Receipt {
    let mut receipt = Receipt::new(
        ReceiptOperationKind::ProposalApply,
        input_digest,
        fingerprint,
    )
    .with_undo_ref(undo_ref)
    .with_project_change(before, after);
    if let Some(apply_id) = apply_id {
        receipt = receipt.with_apply_id(apply_id);
    }
    receipt
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Point, Shape};

    fn wall(height: f64) -> Project {
        let mut project = Project::default();
        let id = project.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(4., 0.),
                thickness: 0.2,
                height,
            },
        );
        project.elements[0].name = "wall".into();
        project.elements[0].id = id;
        project
    }

    #[test]
    fn receipt_roundtrip_and_property_diff_are_deterministic() {
        let before = wall(3.0);
        let after = wall(4.5);
        let mut receipt = Receipt::new(
            ReceiptOperationKind::ProposalApply,
            digest_value(&json!({"patch": 1})),
            replay_fingerprint(&json!({"patch": 1}), &json!(["update_element"])),
        )
        .with_apply_id("apply-1")
        .with_undo_ref(ReceiptUndoRef::from_command("cmd-1", 1, 2))
        .with_project_change(&before, &after);
        receipt.loss = Some(ImportLoss {
            semantic_usable: 1,
            geometry_only: 2,
            parameter_missing: 3,
            details: BTreeMap::from([("missing_name".into(), 3)]),
        });
        let bytes = serde_json::to_vec(&receipt).unwrap();
        let round: Receipt = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(round, receipt);
        assert_eq!(receipt.affected.modified.len(), 1);
        assert!(
            receipt
                .property_diff
                .changes
                .iter()
                .any(|c| c.field == "height_m")
        );
        assert_eq!(receipt.property_diff.added, 0);
        assert_eq!(receipt.property_diff.removed, 0);
    }

    #[test]
    fn proposal_apply_receipt_is_stable_for_same_semantic_input_and_operations() {
        let before = wall(3.0);
        let after = wall(4.2);
        let input = json!({"selector": {"kinds": ["Wall"]}, "patch": {"height_m": 4.2}});
        let operations = json!([{
            "operation": "update_element",
            "element_id": 1,
            "properties": {"height_m": 4.2}
        }]);
        let digest = digest_value(&input);
        let fingerprint = replay_fingerprint(&input, &operations);
        let first = proposal_apply_receipt(
            &before,
            &after,
            Some("apply-1".into()),
            digest.clone(),
            fingerprint.clone(),
            ReceiptUndoRef::from_command("cmd-1", 0, 1),
        );
        let second = proposal_apply_receipt(
            &before,
            &after,
            Some("apply-2".into()),
            digest.clone(),
            fingerprint.clone(),
            ReceiptUndoRef::from_command("cmd-2", 5, 6),
        );
        assert_eq!(first.operation_kind, ReceiptOperationKind::ProposalApply);
        assert_eq!(first.replay_fingerprint, second.replay_fingerprint);
        assert_eq!(first.input_digest, second.input_digest);
        assert_eq!(first.property_diff, second.property_diff);
        assert_eq!(first.affected.modified.len(), 1);
        assert_eq!(first.undo_ref.command_id.as_deref(), Some("cmd-1"));
        let round: Receipt = serde_json::from_slice(&serde_json::to_vec(&first).unwrap()).unwrap();
        assert_eq!(round, first);
    }

    #[test]
    fn fingerprint_same_inputs_match_and_excludes_revision_cursor() {
        let input = json!({"selector": {"kinds": ["wall"]}, "patch": {"height_m": 3.5}});
        let operations =
            json!([{"op": "update_element", "id": 1, "properties": {"height_m": 3.5}}]);
        let first = replay_fingerprint(&input, &operations);
        let second = replay_fingerprint(&input, &operations);
        assert_eq!(first, second);

        let _ = crate::receipt::tests::wall(3.0);
        let cursor_changed = replay_fingerprint(&input, &json!([]));
        assert_ne!(first, cursor_changed);
    }
}
