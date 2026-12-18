//! Frozen review records over committed scoped updates. Read-only history with
//! no execution permission; the live model stays exclusively in Project.elements.
use super::{Entry, Journal, Task, hash, text};
use crate::model::{Element, Project, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub const MAX_REVIEWS: usize = 64;
pub const MAX_FEEDBACKS: usize = 128;
pub const MAX_SNAPSHOTS: usize = 64;
const SNAPSHOT_BYTES: usize = 512 * 1024;
/// The pool serializes inside the design journal, whose own 4 MiB cap stays
/// authoritative; 2 MiB leaves room for records and feedbacks in the worst case.
const SNAPSHOT_POOL_BYTES: usize = 2 * 1024 * 1024;
const MAX_SNAPSHOT_ELEMENTS: usize = 64;
const BRIEF_BYTES: usize = 8 * 1024;
const FEEDBACK_TEXT_BYTES: usize = 4 * 1024;
const RECORD_BYTES: usize = 16 * 1024;

/// What the user is asked to judge this round. A declaration, never a host verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brief {
    pub question: String,
    pub strategy: String,
    pub expected_effect: String,
    pub tradeoffs: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
    pub ask: String,
}
impl Brief {
    fn validate(&self) -> Result<(), String> {
        let ok = |s: &str, n: usize, required: bool| text(s, n, required);
        if !ok(&self.question, 1024, true)
            || !ok(&self.strategy, 2048, true)
            || !ok(&self.expected_effect, 1024, false)
            || !ok(&self.tradeoffs, 1024, false)
            || self.pending.len() > 16
            || self.pending.iter().any(|s| !ok(s, 512, true))
            || !ok(&self.ask, 512, true)
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > BRIEF_BYTES
        {
            return Err("Invalid review brief".into());
        }
        Ok(())
    }
    pub fn view(&self) -> Value {
        json!(self)
    }
}

/// Frozen read-only copy of one review side. Same content is stored once, by hash.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub elements: Vec<Element>,
    pub story: u32,
    /// Captured story base elevation in metres; frozen rendering never reads live stories.
    pub base_z: f64,
    /// Fingerprint of captured display context (materials); display style stays live.
    pub context_sha256: String,
}
impl Snapshot {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.elements.is_empty()
            || self.elements.len() > MAX_SNAPSHOT_ELEMENTS
            || !self.elements.windows(2).all(|w| w[0].id < w[1].id)
            || self.elements.iter().any(|e| e.id == 0)
            || !self.base_z.is_finite()
            || !crate::storage::valid_document_identity(&self.context_sha256)
            || serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > SNAPSHOT_BYTES
        {
            return Err("Invalid review snapshot".into());
        }
        Ok(())
    }
    pub fn key(&self) -> Result<String, String> {
        self.validate()?;
        hash(self)
    }
    pub fn material_ids(&self) -> BTreeSet<u32> {
        self.elements.iter().map(|e| e.material.0).collect()
    }
}

/// The host-captured facts of one committed scoped change. Clients cannot submit
/// geometry: snapshots are captured from the project at registration time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub task_id: String,
    pub option: u32,
    /// The committed scoped update this review freezes. `None` reviews the
    /// captured current state without an operation reference.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_id: Option<String>,
    /// Optional provenance link to a committed script run; architectural
    /// reviews do not require a design-process update record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_run_id: Option<String>,
    /// Snapshot pool key of the pre-change state. Absent only for late
    /// registration after the fact; before-dependent facts stay Unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_sha256: Option<String>,
    pub after_sha256: String,
    pub brief: Brief,
    pub entry: Entry,
    pub operator_label: String,
    pub created_unix: u64,
}
impl Record {
    pub fn validate(&self) -> Result<(), String> {
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > RECORD_BYTES
            || !crate::storage::valid_document_identity(&self.id)
            || self
                .parent_id
                .as_ref()
                .is_some_and(|id| !crate::storage::valid_document_identity(id))
            || !crate::storage::valid_document_identity(&self.after_sha256)
            || self
                .script_run_id
                .as_ref()
                .is_some_and(|id| !crate::storage::valid_document_identity(id))
            || self
                .before_sha256
                .as_ref()
                .is_some_and(|k| !crate::storage::valid_document_identity(k))
            || !text(&self.operator_label, 256, true)
            || self.created_unix == 0
        {
            return Err("Invalid review record".into());
        }
        self.brief.validate()
    }
    /// The exact content a feedback binds to. Snapshot keys, not payloads, so the
    /// hash stays stable while the pool stores each side once.
    pub fn content_sha256(&self) -> Result<String, String> {
        hash(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Record the direction and start a follow-up task; reuses still-valid authority.
    ContinueDirection,
    /// Request one bounded local change to the bound objects.
    LocalPatch,
    /// Park for later verification; keeps the candidate in place.
    DeferReview,
    /// Do not carry this result forward; the candidate stays for the record.
    Supersede,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::ContinueDirection => "Continue in this direction",
            Self::LocalPatch => "Local change",
            Self::DeferReview => "Defer for verification",
            Self::Supersede => "Do not carry forward",
        }
    }
}

/// One appended human/Agent response. History is immutable; a new response is a
/// new record. Saving a response never restores or extends write authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub id: String,
    pub review_id: String,
    /// Exact review content hash at feedback time; stale hashes reject.
    pub review_sha256: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub object_ids: Vec<u64>,
    pub text: String,
    pub entry: Entry,
    pub operator_label: String,
    pub created_unix: u64,
    /// Follow-up exchange or assignment identity; a pointer, never authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor: Option<String>,
}
impl Feedback {
    pub fn validate(&self) -> Result<(), String> {
        if serde_json::to_vec(self).map_err(|e| e.to_string())?.len() > 8 * 1024
            || !crate::storage::valid_document_identity(&self.id)
            || !crate::storage::valid_document_identity(&self.review_id)
            || !crate::storage::valid_document_identity(&self.review_sha256)
            || self.object_ids.len() > 16
            || self.object_ids.iter().any(|id| *id == 0)
            || self.object_ids.windows(2).any(|w| w[0] >= w[1])
            || !text(&self.text, FEEDBACK_TEXT_BYTES, false)
            || !text(&self.operator_label, 256, true)
            || self.created_unix == 0
            || self
                .successor
                .as_ref()
                .is_some_and(|id| !crate::storage::valid_document_identity(id))
        {
            return Err("Invalid review feedback".into());
        }
        Ok(())
    }
}

/// Architectural elements that can be frozen in a review alongside the
/// original concept-mass / Zone domain.
pub fn is_architecture_shape(shape: &Shape) -> bool {
    matches!(
        shape,
        Shape::Wall { .. }
            | Shape::Slab { .. }
            | Shape::Opening { .. }
            | Shape::Column { .. }
            | Shape::Beam { .. }
            | Shape::Roof { .. }
            | Shape::CurtainWall { .. }
            | Shape::Stair { .. }
    )
}
pub fn is_review_shape(shape: &Shape) -> bool {
    is_architecture_shape(shape) || matches!(shape, Shape::ConceptMass { .. } | Shape::Zone { .. })
}
pub fn snapshot_has_architecture(snapshot: &Snapshot) -> bool {
    snapshot
        .elements
        .iter()
        .any(|element| is_architecture_shape(&element.shape))
}

/// Host-side capture over any supported review shape. No task or design option
/// is required, so script-produced architecture can be frozen directly.
pub fn capture_elements_snapshot(
    p: &Project,
    story: u32,
    base_z: f64,
    ids: &[u64],
) -> Result<Snapshot, String> {
    if ids.is_empty() || ids.len() > MAX_SNAPSHOT_ELEMENTS || ids.windows(2).any(|w| w[0] >= w[1]) {
        return Err("Review capture needs 1–64 unique ascending object IDs".into());
    }
    let mut elements = Vec::with_capacity(ids.len());
    for id in ids {
        let e = p
            .elements
            .iter()
            .find(|e| e.id == *id)
            .ok_or("Review capture element is missing")?;
        if e.story != story || e.worksheet.is_some() || !is_review_shape(&e.shape) {
            return Err("Review capture is outside the review domain".into());
        }
        elements.push(e.clone());
    }
    let snapshot = Snapshot {
        context_sha256: hash(&elements.iter().map(|e| e.material).collect::<Vec<_>>())?,
        story,
        base_z,
        elements,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

/// Host-side snapshot capture. Fails closed on missing elements or invalid shapes.
pub(crate) fn capture_snapshot(
    p: &Project,
    task: &Task,
    ids: &[u64],
    base_z: f64,
) -> Result<Snapshot, String> {
    if ids.is_empty() || ids.len() > MAX_SNAPSHOT_ELEMENTS || ids.windows(2).any(|w| w[0] >= w[1]) {
        return Err("Review capture needs 1–64 unique ascending object IDs".into());
    }
    let mut elements = Vec::with_capacity(ids.len());
    for id in ids {
        let e = p
            .elements
            .iter()
            .find(|e| e.id == *id)
            .ok_or("Review capture element is missing")?;
        if e.story != task.story
            || e.worksheet.is_some()
            || !(task.accepts_shape(&e.shape) || is_architecture_shape(&e.shape))
            || !is_review_shape(&e.shape)
        {
            return Err("Review capture is outside the task domain".into());
        }
        elements.push(e.clone());
    }
    let snapshot = Snapshot {
        context_sha256: hash(&elements.iter().map(|e| e.material).collect::<Vec<_>>())?,
        story: task.story,
        base_z,
        elements,
    };
    snapshot.validate()?;
    Ok(snapshot)
}

fn scope_status(p: &Project, record: &Record) -> &'static str {
    let Some(update_id) = &record.update_id else {
        if record.script_run_id.is_some() {
            let matches = p
                .design_process
                .review_snapshots
                .get(&record.after_sha256)
                .is_some_and(|snapshot| {
                    snapshot.elements.iter().all(|frozen| {
                        p.elements
                            .iter()
                            .find(|live| live.id == frozen.id)
                            .is_some_and(|live| live == frozen)
                    })
                });
            return if matches {
                "Review matches the current script result"
            } else {
                "Reviewed script result changed or is missing"
            };
        }
        return "Review has no model operation reference";
    };
    let Some(update) = p.design_process.updates.iter().find(|r| &r.id == update_id) else {
        return "Reviewed model operation is missing";
    };
    match super::update::scope_hash(p, &update.affected_ids) {
        Ok(current) if current == update.after_sha256 => {
            if record.before_sha256.is_some() {
                "Review matches the current result"
            } else {
                "Review matches the current result; pre-change facts were not captured"
            }
        }
        Ok(current) if current == update.before_sha256 => "Reviewed result is not applied",
        _ => "Reviewed result changed or is missing",
    }
}

/// Frozen per-element and envelope differences plus freshness status. Geometry
/// always comes from snapshots, never the live model, so history never drifts.
pub fn diff(p: &Project, record_id: &str) -> Result<Value, String> {
    let journal = &p.design_process;
    let record = journal
        .reviews
        .iter()
        .find(|r| r.id == record_id)
        .ok_or("Review is missing")?;
    let after = journal
        .review_snapshots
        .get(&record.after_sha256)
        .ok_or("Review result snapshot is missing")?;
    let before = record
        .before_sha256
        .as_ref()
        .and_then(|k| journal.review_snapshots.get(k));

    fn number(fields: &mut Vec<Value>, field: &str, before: f64, after: f64) {
        if before != after && before.is_finite() && after.is_finite() {
            fields.push(json!({"field":field,"before_m":before,"after_m":after}));
        }
    }
    fn integer(fields: &mut Vec<Value>, field: &str, before: u64, after: u64) {
        if before != after {
            fields.push(json!({"field":field,"before":before,"after":after}));
        }
    }
    fn text(fields: &mut Vec<Value>, field: &str, before: &str, after: &str) {
        if before != after {
            fields.push(json!({"field":field,"before":before,"after":after}));
        }
    }
    fn point(
        fields: &mut Vec<Value>,
        field: &str,
        before: crate::model::Point,
        after: crate::model::Point,
    ) {
        if before != after {
            fields.push(json!({"field":field,
                "before":{"x":before.x,"y":before.y},"after":{"x":after.x,"y":after.y},
                "before_text":format!("{:.3}, {:.3}",before.x,before.y),
                "after_text":format!("{:.3}, {:.3}",after.x,after.y)}));
        }
    }
    fn boolean(fields: &mut Vec<Value>, field: &str, before: bool, after: bool) {
        if before != after {
            fields.push(json!({"field":field,"before":before,"after":after}));
        }
    }
    fn counts(fields: &mut Vec<Value>, field: &str, before: usize, after: usize) {
        if before != after {
            fields.push(json!({"field":field,"before_points":before,"after_points":after}));
        }
    }
    let paired = |b: &Element, a: &Element| -> Value {
        let mut fields = Vec::new();
        if std::mem::discriminant(&b.shape) != std::mem::discriminant(&a.shape) {
            fields.push(json!({"field":"type","before":b.kind(),"after":a.kind()}));
        }
        match (&b.shape, &a.shape) {
            (Shape::ConceptMass { spec: b }, Shape::ConceptMass { spec: a }) => {
                number(&mut fields, "height", b.height, a.height);
                number(
                    &mut fields,
                    "bottom_offset",
                    b.bottom_offset,
                    a.bottom_offset,
                );
                if b.outline != a.outline {
                    fields.push(json!({"field":"outline","before_points":b.outline.len(),"after_points":a.outline.len()}));
                }
                counts(&mut fields, "holes", b.holes.len(), a.holes.len());
            }
            (Shape::Zone { spec: b }, Shape::Zone { spec: a }) => {
                number(&mut fields, "height", b.height, a.height);
                number(
                    &mut fields,
                    "bottom_offset",
                    b.bottom_offset,
                    a.bottom_offset,
                );
                if b.outline != a.outline {
                    fields.push(json!({"field":"outline","before_points":b.outline.len(),"after_points":a.outline.len()}));
                }
                counts(&mut fields, "holes", b.holes.len(), a.holes.len());
            }
            (
                Shape::Wall {
                    start: bs,
                    end: be,
                    thickness: bt,
                    height: bh,
                },
                Shape::Wall {
                    start: as_,
                    end: ae,
                    thickness: at,
                    height: ah,
                },
            ) => {
                point(&mut fields, "start", *bs, *as_);
                point(&mut fields, "end", *be, *ae);
                number(&mut fields, "thickness", *bt, *at);
                number(&mut fields, "height", *bh, *ah);
            }
            (Shape::Slab { thickness: bt, .. }, Shape::Slab { thickness: at, .. }) => {
                number(&mut fields, "thickness", *bt, *at);
                number(
                    &mut fields,
                    "elevation",
                    b.slab_contour.as_ref().map_or(0., |c| c.elevation),
                    a.slab_contour.as_ref().map_or(0., |c| c.elevation),
                );
                number(
                    &mut fields,
                    "area",
                    crate::slab_geometry::actual_area(b),
                    crate::slab_geometry::actual_area(a),
                );
                counts(
                    &mut fields,
                    "outline",
                    crate::slab_geometry::outline(b).len(),
                    crate::slab_geometry::outline(a).len(),
                );
            }
            (
                Shape::Opening {
                    host_wall: bh,
                    kind: bk,
                    width: bw,
                    height: bhei,
                    sill: bs,
                    offset: bo,
                },
                Shape::Opening {
                    host_wall: ah,
                    kind: ak,
                    width: aw,
                    height: ahei,
                    sill: as_,
                    offset: ao,
                },
            ) => {
                integer(&mut fields, "host_wall", *bh, *ah);
                text(&mut fields, "opening_kind", bk.name(), ak.name());
                number(&mut fields, "width", *bw, *aw);
                number(&mut fields, "height", *bhei, *ahei);
                number(&mut fields, "sill", *bs, *as_);
                number(&mut fields, "offset", *bo, *ao);
            }
            (
                Shape::Column {
                    center: bc,
                    section: bsec,
                    height: bh,
                    bottom_offset: bb,
                    axis_rotation: br,
                    ..
                },
                Shape::Column {
                    center: ac,
                    section: asec,
                    height: ah,
                    bottom_offset: ab,
                    axis_rotation: ar,
                    ..
                },
            ) => {
                point(&mut fields, "center", *bc, *ac);
                if bsec != asec {
                    fields.push(json!({"field":"section",
                        "before":serde_json::to_value(bsec).unwrap_or_default(),
                        "after":serde_json::to_value(asec).unwrap_or_default()}));
                }
                number(&mut fields, "height", *bh, *ah);
                number(&mut fields, "bottom_offset", *bb, *ab);
                number(&mut fields, "axis_rotation", *br, *ar);
            }
            (
                Shape::Beam {
                    start: bs,
                    end: be,
                    width: bw,
                    height: bh,
                    top_offset: bt,
                    slant_angle: ba,
                    ..
                },
                Shape::Beam {
                    start: as_,
                    end: ae,
                    width: aw,
                    height: ah,
                    top_offset: at,
                    slant_angle: aa,
                    ..
                },
            ) => {
                point(&mut fields, "start", *bs, *as_);
                point(&mut fields, "end", *be, *ae);
                number(&mut fields, "width", *bw, *aw);
                number(&mut fields, "height", *bh, *ah);
                number(&mut fields, "top_offset", *bt, *at);
                number(&mut fields, "slant_angle", *ba, *aa);
            }
            (Shape::Roof { spec: b }, Shape::Roof { spec: a }) => {
                number(&mut fields, "pitch", b.pitch, a.pitch);
                number(&mut fields, "thickness", b.thickness, a.thickness);
                number(&mut fields, "pivot_offset", b.pivot_offset, a.pivot_offset);
                boolean(&mut fields, "rise_left", b.rise_left, a.rise_left);
                point(&mut fields, "pivot_start", b.pivot_start, a.pivot_start);
                point(&mut fields, "pivot_end", b.pivot_end, a.pivot_end);
                counts(
                    &mut fields,
                    "outline",
                    b.contour.as_ref().map_or(0, |c| c.outer.len()),
                    a.contour.as_ref().map_or(0, |c| c.outer.len()),
                );
            }
            (Shape::CurtainWall { spec: b }, Shape::CurtainWall { spec: a }) => {
                point(&mut fields, "start", b.start, a.start);
                point(&mut fields, "end", b.end, a.end);
                number(&mut fields, "height", b.height, a.height);
                number(
                    &mut fields,
                    "bottom_offset",
                    b.bottom_offset,
                    a.bottom_offset,
                );
                integer(
                    &mut fields,
                    "column_count",
                    b.column_count as u64,
                    a.column_count as u64,
                );
                integer(
                    &mut fields,
                    "row_count",
                    b.row_count as u64,
                    a.row_count as u64,
                );
                number(
                    &mut fields,
                    "panel_thickness",
                    b.panel_thickness_m,
                    a.panel_thickness_m,
                );
            }
            (Shape::Stair { spec: b }, Shape::Stair { spec: a }) => {
                point(&mut fields, "start", b.start, a.start);
                point(&mut fields, "end", b.end, a.end);
                number(&mut fields, "width", b.width, a.width);
                number(&mut fields, "total_rise", b.total_rise, a.total_rise);
                integer(&mut fields, "risers", b.risers as u64, a.risers as u64);
                number(
                    &mut fields,
                    "slab_thickness",
                    b.slab_thickness,
                    a.slab_thickness,
                );
                number(
                    &mut fields,
                    "handrail_height",
                    b.handrail_height,
                    a.handrail_height,
                );
            }
            _ => {
                counts(
                    &mut fields,
                    "outline",
                    crate::geometry::footprint(b).len(),
                    crate::geometry::footprint(a).len(),
                );
            }
        }
        let change = if fields.is_empty() {
            "unchanged"
        } else {
            "modified"
        };
        json!({"element":a.id,"kind":a.kind(),"name":a.name.as_str(),"change":change,
            "modified":change=="modified","fields":fields})
    };
    let mut element_diffs = Vec::new();
    let mut summary = json!({"added":0usize,"removed":0usize,"modified":0usize,"unchanged":0usize});
    let bump = |summary: &mut Value, key: &str| {
        let value = summary[key].as_u64().unwrap_or(0);
        summary[key] = json!(value + 1);
    };
    if let Some(before) = before {
        for a in &after.elements {
            match before.elements.iter().find(|b| b.id == a.id) {
                Some(b) => {
                    let row = paired(b, a);
                    match row["change"].as_str() {
                        Some("unchanged") => bump(&mut summary, "unchanged"),
                        _ => bump(&mut summary, "modified"),
                    }
                    element_diffs.push(row);
                }
                None => {
                    bump(&mut summary, "added");
                    element_diffs.push(
                        json!({"element":a.id,"kind":a.kind(),"name":a.name.as_str(),
                        "change":"added","added":true,"fields":[]}),
                    );
                }
            }
        }
        for b in &before.elements {
            if !after.elements.iter().any(|a| a.id == b.id) {
                bump(&mut summary, "removed");
                element_diffs.push(
                    json!({"element":b.id,"kind":b.kind(),"name":b.name.as_str(),
                    "change":"removed","removed":true,"fields":[]}),
                );
            }
        }
    } else {
        for a in &after.elements {
            bump(&mut summary, "unchanged");
            element_diffs.push(
                json!({"element":a.id,"kind":a.kind(),"name":a.name.as_str(),
                "change":"unchanged","fields":[]}),
            );
        }
    }
    let metrics = |s: &Snapshot| -> Value {
        let (mut footprint, mut volume) = (0., 0.);
        for e in &s.elements {
            match &e.shape {
                Shape::ConceptMass { spec } => {
                    footprint += spec.area();
                    volume += spec.volume();
                }
                Shape::Zone { spec } => {
                    footprint += spec.area();
                    volume += spec.area() * spec.height;
                }
                Shape::Wall {
                    start,
                    end,
                    thickness,
                    height,
                } => {
                    let area = start.distance(*end) * *thickness;
                    footprint += area;
                    volume += area * *height;
                }
                Shape::Slab { thickness, .. } => {
                    let area = crate::slab_geometry::actual_area(e);
                    footprint += area;
                    volume += area * thickness;
                }
                _ => {}
            }
        }
        json!({"elements":s.elements.len(),"footprint_sum_m2":footprint,"envelope_volume_sum_m3":volume})
    };
    let record_sha = record.content_sha256()?;
    Ok(json!({
        "review_id": record.id,
        "task_id": record.task_id,
        "option": record.option,
        "parent_id": record.parent_id,
        "update_id": record.update_id,
        "script_run_id": record.script_run_id,
        "status": scope_status(p, record),
        "record_sha256": record_sha,
        "before_available": before.is_some(),
        "summary": summary,
        "elements": element_diffs,
        "before_metrics": before.as_ref().map(|s| metrics(s)),
        "after_metrics": metrics(after),
        "feedbacks": journal
            .review_feedbacks
            .iter()
            .filter(|f| f.review_id == record.id)
            .map(|f| json!({"id":f.id,"action":f.action,"objects":f.object_ids,"text":f.text,"operator":f.operator_label,"entry":f.entry,"created_unix":f.created_unix}))
            .collect::<Vec<_>>(),
        "quantity_basis": "authored snapshot geometry; not statutory area or compliance",
        "read_tool": "query_design_reviews",
    }))
}

/// Plan paths (metres) for any supported frozen element. Openings use their
/// frozen host wall; all other shapes use the shared geometry footprint.
pub fn snapshot_element_plan_paths(
    element: &Element,
    elements: &[Element],
) -> Vec<Vec<crate::model::Point>> {
    let finite = |p: &crate::model::Point| p.x.is_finite() && p.y.is_finite();
    let mut paths: Vec<Vec<crate::model::Point>> = match &element.shape {
        Shape::ConceptMass { spec } => std::iter::once(spec.outline.clone())
            .chain(spec.holes.iter().cloned())
            .collect(),
        Shape::Zone { spec } => std::iter::once(spec.outline.clone())
            .chain(spec.holes.iter().cloned())
            .collect(),
        Shape::Roof { spec } => spec
            .contour
            .as_ref()
            .map(|c| {
                std::iter::once(c.outer.clone())
                    .chain(c.holes.iter().cloned())
                    .collect()
            })
            .unwrap_or_else(|| vec![spec.outline().to_vec()]),
        Shape::Slab { .. } => crate::slab_geometry::outlines(element),
        Shape::Opening {
            host_wall,
            width,
            offset,
            ..
        } => elements
            .iter()
            .find(|host| host.id == *host_wall)
            .and_then(|host| {
                let Shape::Wall { start, end, .. } = host.shape else {
                    return None;
                };
                let length = start.distance(end);
                if length <= 1e-9 {
                    return None;
                }
                let unit = crate::model::Point::new(
                    (end.x - start.x) / length,
                    (end.y - start.y) / length,
                );
                Some(vec![vec![
                    crate::model::Point::new(start.x + unit.x * offset, start.y + unit.y * offset),
                    crate::model::Point::new(
                        start.x + unit.x * (offset + width),
                        start.y + unit.y * (offset + width),
                    ),
                ]])
            })
            .unwrap_or_default(),
        _ => vec![crate::geometry::footprint(element).to_vec()],
    };
    paths.retain(|ring| ring.len() >= 2 && ring.iter().all(finite));
    paths
}

/// Distance used by 2D frozen picking; polygons count as filled regions.
pub fn plan_hit_distance(paths: &[Vec<crate::model::Point>], point: crate::model::Point) -> f64 {
    let mut best = f64::INFINITY;
    for ring in paths {
        if ring.len() >= 3 && crate::geometry::point_in_polygon(point, ring) {
            return 0.;
        }
        for pair in ring.windows(2) {
            best = best.min(crate::geometry::segment_distance(point, pair[0], pair[1]));
        }
        if ring.len() >= 3 {
            best = best.min(crate::geometry::segment_distance(
                point,
                ring[ring.len() - 1],
                ring[0],
            ));
        }
    }
    best
}

/// Nearest frozen object under a plan point. Used by both side-by-side and
/// overlay picking; never touches the live model.
pub fn hit_test_elements(
    elements: &[Element],
    point: crate::model::Point,
    tolerance_m: f64,
) -> Option<u64> {
    let mut best: Option<(f64, u64)> = None;
    for element in elements {
        let paths = snapshot_element_plan_paths(element, elements);
        let distance = plan_hit_distance(&paths, point);
        if distance <= tolerance_m && best.is_none_or(|(d, _)| distance < d) {
            best = Some((distance, element.id));
        }
    }
    best.map(|(_, id)| id)
}

/// (added, modified, removed, unchanged) counts from the frozen pair.
pub fn snapshot_counts(
    before: Option<&Snapshot>,
    after: &Snapshot,
) -> (usize, usize, usize, usize) {
    let Some(before) = before else {
        return (0, 0, 0, after.elements.len());
    };
    let mut added = 0;
    let mut modified = 0;
    let mut unchanged = 0;
    for element in &after.elements {
        match before.elements.iter().find(|old| old.id == element.id) {
            None => added += 1,
            Some(old) if old == element => unchanged += 1,
            Some(_) => modified += 1,
        }
    }
    let removed = before
        .elements
        .iter()
        .filter(|old| !after.elements.iter().any(|new| new.id == old.id))
        .count();
    (added, modified, removed, unchanged)
}

const OVERLAY_ADDED: (u8, u8, u8) = (46, 160, 67);
const OVERLAY_REMOVED: (u8, u8, u8) = (218, 54, 51);
const OVERLAY_MODIFIED: (u8, u8, u8) = (210, 130, 20);
const OVERLAY_UNCHANGED: (u8, u8, u8) = (155, 158, 152);

fn svg_ring(
    ring: &[crate::model::Point],
    map: &impl Fn(crate::model::Point) -> (f64, f64),
) -> String {
    ring.iter()
        .map(|p| {
            let (x, y) = map(*p);
            format!("{x:.2},{y:.2}")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Pure SVG of one frozen overlay diff, sharing the same classifications as the
/// UI. Includes a Chinese legend so a rendered PNG is self-explanatory.
pub fn overlay_svg(p: &Project, review_id: &str) -> Result<String, String> {
    let journal = &p.design_process;
    let record = journal
        .reviews
        .iter()
        .find(|r| r.id == review_id)
        .ok_or("Review is missing")?;
    let after = journal
        .review_snapshots
        .get(&record.after_sha256)
        .ok_or("Review result snapshot is missing")?;
    let before = record
        .before_sha256
        .as_ref()
        .and_then(|key| journal.review_snapshots.get(key));
    let diff = diff(p, review_id)?;
    let mut status = std::collections::BTreeMap::new();
    if let Some(rows) = diff["elements"].as_array() {
        for row in rows {
            if let (Some(id), Some(change)) = (row["element"].as_u64(), row["change"].as_str()) {
                status.insert(id, change.to_string());
            }
        }
    }
    let paths = |snapshot: &Snapshot, id: u64| {
        snapshot
            .elements
            .iter()
            .find(|e| e.id == id)
            .map(|e| snapshot_element_plan_paths(e, &snapshot.elements))
            .unwrap_or_default()
    };
    let mut bounds: Option<(f64, f64, f64, f64)> = None;
    let mut add_point = |x: f64, y: f64| {
        bounds = Some(match bounds {
            None => (x, y, x, y),
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
        });
    };
    for snapshot in before.into_iter().chain(std::iter::once(after)) {
        for element in &snapshot.elements {
            for ring in snapshot_element_plan_paths(element, &snapshot.elements) {
                for point in ring {
                    add_point(point.x, point.y);
                }
            }
        }
    }
    let (x0, y0, x1, y1) = bounds.unwrap_or((0., 0., 1., 1.));
    let w = 1100.;
    const TOP_PAD: f64 = 56.;
    let plot_h = ((w - 80.) * (y1 - y0).max(1e-6) / (x1 - x0).max(1e-6)).clamp(300., 900.);
    let h = TOP_PAD + plot_h + 120.;
    let scale = ((w - 80.) / (x1 - x0).max(1e-6)).min((plot_h - 20.) / (y1 - y0).max(1e-6));
    let map = |point: crate::model::Point| -> (f64, f64) {
        (
            40. + (point.x - x0) * scale,
            TOP_PAD + (y1 - point.y) * scale,
        )
    };
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"><rect width="100%" height="100%" fill="white"/><text x="40" y="28" font-family="Noto Sans SC" font-size="16" fill="rgb(40,44,42)">叠合着色差异 · 审阅 {}</text>"#,
        &record.id[..12.min(record.id.len())]
    );
    let draw = |svg: &mut String,
                ring: &[crate::model::Point],
                color: (u8, u8, u8),
                dash: bool,
                width: f64,
                fill: bool| {
        let points = svg_ring(ring, &map);
        let (r, g, b) = color;
        if ring.len() >= 3 {
            svg.push_str(&format!(
                r#"<polygon points="{points}" fill="rgb({r},{g},{b})" fill-opacity="{}" stroke="rgb({r},{g},{b})" stroke-width="{width}"{}/>"#,
                if fill { "0.18" } else { "0" },
                if dash { r#" stroke-dasharray="8 6""# } else { "" }
            ));
        } else {
            svg.push_str(&format!(
                r#"<polyline points="{points}" fill="none" stroke="rgb({r},{g},{b})" stroke-width="{width}"{}/>"#,
                if dash { r#" stroke-dasharray="8 6""# } else { "" }
            ));
        }
    };
    // Removed and old modified outlines come from the frozen before side.
    if let Some(before) = before {
        for element in &before.elements {
            let change = status
                .get(&element.id)
                .map(String::as_str)
                .unwrap_or("unchanged");
            for ring in paths(before, element.id) {
                match change {
                    "removed" => draw(&mut svg, &ring, OVERLAY_REMOVED, true, 2.5, true),
                    "modified" => draw(&mut svg, &ring, OVERLAY_UNCHANGED, true, 1.5, false),
                    _ => {}
                }
            }
        }
    }
    for element in &after.elements {
        let change = status
            .get(&element.id)
            .map(String::as_str)
            .unwrap_or("unchanged");
        for ring in paths(after, element.id) {
            match change {
                "added" => draw(&mut svg, &ring, OVERLAY_ADDED, false, 2.5, true),
                "modified" => draw(&mut svg, &ring, OVERLAY_MODIFIED, false, 3., true),
                "unchanged" => draw(&mut svg, &ring, OVERLAY_UNCHANGED, false, 1., false),
                _ => {}
            }
        }
    }
    let legend = [
        ("新增", OVERLAY_ADDED, false),
        ("移除", OVERLAY_REMOVED, true),
        ("修改（旧轮廓）", OVERLAY_UNCHANGED, true),
        ("修改（新轮廓）", OVERLAY_MODIFIED, false),
        ("未变", OVERLAY_UNCHANGED, false),
    ];
    for (index, (label, (r, g, b), dash)) in legend.into_iter().enumerate() {
        let x = 40. + index as f64 * 205.;
        let y = h - 62.;
        if dash {
            // Hollow dashed swatch, distinct from the solid "unchanged" grey.
            svg.push_str(&format!(
                r#"<rect x="{x}" y="{y}" width="22" height="14" fill="none" stroke="rgb({r},{g},{b})" stroke-width="2" stroke-dasharray="5 4"/>"#
            ));
        } else {
            svg.push_str(&format!(
                r#"<rect x="{x}" y="{y}" width="22" height="14" fill="rgb({r},{g},{b})"/>"#
            ));
        }
        svg.push_str(&format!(
            r#"<text x="{}" y="{}" font-family="Noto Sans SC" font-size="14" fill="rgb(40,44,42)">{label}</text>"#,
            x + 30.,
            y + 12.
        ));
    }
    let summary = &diff["summary"];
    svg.push_str(&format!(
        r#"<text x="40" y="{}" font-family="Noto Sans SC" font-size="14" fill="rgb(70,74,72)">+{} 新增 / ~{} 修改 / -{} 移除 / ={} 未变</text></svg>"#,
        h - 16.,
        summary["added"].as_u64().unwrap_or(0),
        summary["modified"].as_u64().unwrap_or(0),
        summary["removed"].as_u64().unwrap_or(0),
        summary["unchanged"].as_u64().unwrap_or(0)
    ));
    Ok(svg)
}

fn overlay_font_options() -> svg2pdf::usvg::Options<'static> {
    let mut options = svg2pdf::usvg::Options {
        font_family: "Noto Sans SC".into(),
        ..Default::default()
    };
    options
        .fontdb_mut()
        .load_font_data(crate::fonts::BUNDLED_CJK_FONT.to_vec());
    options
}

/// Render the same overlay SVG to deterministic PNG bytes for visual review.
pub fn overlay_png(p: &Project, review_id: &str, width: u32) -> Result<Vec<u8>, String> {
    if !(256..=4096).contains(&width) {
        return Err("Overlay PNG width must be 256–4096 pixels".into());
    }
    let svg = overlay_svg(p, review_id)?;
    let tree =
        svg2pdf::usvg::Tree::from_str(&svg, &overlay_font_options()).map_err(|e| e.to_string())?;
    let scale = width as f32 / tree.size().width();
    let height = (tree.size().height() * scale).ceil() as u32;
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(width, height).ok_or("Cannot allocate overlay PNG")?;
    pixmap.fill(resvg::tiny_skia::Color::WHITE);
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().map_err(|e| e.to_string())
}

/// Bounded structured readback for commit receipts that touch design reviews
/// (calibration item A). Validation already passed at this point; the frozen
/// diff stays available through the read query instead of the receipt.
pub fn commit_readback(delta: &crate::command::ProjectDelta) -> Option<Value> {
    let before = delta.before_header.as_ref()?;
    let after = delta.after_header.as_ref()?;
    let (b, a) = (&before.design_process, &after.design_process);
    if b.reviews.len() == a.reviews.len() && b.review_feedbacks.len() == a.review_feedbacks.len() {
        return None;
    }
    let latest = a.reviews.last()?;
    Some(json!({
        "reviews": {
            "count": a.reviews.len(),
            "new_reviews": a.reviews.len() - b.reviews.len(),
            "new_feedbacks": a.review_feedbacks.len() - b.review_feedbacks.len(),
            "latest_id": latest.id,
            "task_id": latest.task_id,
            "option": latest.option,
            "status": "committed_validation_passed",
            "unknowns": latest.brief.pending,
        },
        "diff_tool": "query_design_reviews",
        "interpretation": "bounded commit readback; the frozen pair and real differences come from the read query",
    }))
}

pub(crate) fn summary(journal: &Journal) -> Value {
    let latest = journal.reviews.last();
    json!({
        "review_count": journal.reviews.len(),
        "feedback_count": journal.review_feedbacks.len(),
        "latest_review": latest.map(|r| json!({"id":r.id,"task_id":r.task_id,"option":r.option,"created_unix":r.created_unix})),
        "read_tool": "query_design_reviews",
    })
}

/// Paged review summaries. Bounded by design: no geometry, no snapshot payloads.
pub fn query(p: &Project, offset: usize, limit: usize) -> Result<Value, String> {
    if !(1..=20).contains(&limit) || offset > p.design_process.reviews.len() {
        return Err("Invalid design review range".into());
    }
    let journal = &p.design_process;
    let end = (offset + limit).min(journal.reviews.len());
    let mut bytes = 0usize;
    let rows = journal.reviews[offset..end]
        .iter()
        .map(|r| {
            let status = journal
                .tasks
                .iter()
                .find(|t| t.id == r.task_id)
                .map(|t| t.compare(p).map(|c| c.basis_current).unwrap_or(false));
            let row = json!({
                "id":r.id,"parent_id":r.parent_id,"task_id":r.task_id,"option":r.option,
                "update_id":r.update_id,"script_run_id":r.script_run_id,"brief":r.brief,"entry":r.entry,
                "operator_label":r.operator_label,"created_unix":r.created_unix,
                "before_available":r.before_sha256.is_some(),
                "feedbacks":journal.review_feedbacks.iter().filter(|f|f.review_id==r.id).count(),
                "basis_current":status,
                "status":scope_status(p, r),
            });
            bytes += serde_json::to_vec(&row).map_err(|e| e.to_string())?.len();
            Ok(row)
        })
        .collect::<Result<Vec<_>, String>>()?;
    if bytes > 16 * 1024 {
        return Err("Design review summary exceeds the 16 KiB page limit".into());
    }
    Ok(json!({
        "reviews": rows,
        "total": journal.reviews.len(),
        "next_offset": (end < journal.reviews.len()).then_some(end),
        "snapshot_pool": {"snapshots": journal.review_snapshots.len(), "read_tool": "query_design_reviews detail"},
        "interpretation": "frozen review history over committed scoped updates; no execution authority, briefs are declarations not host verdicts",
    }))
}

/// Full frozen detail of one review including the element diffs.
pub fn detail(p: &Project, review_id: &str) -> Result<Value, String> {
    if p.design_process.reviews.iter().any(|r| r.id == review_id) {
        diff(p, review_id)
    } else {
        Err("Review is missing".into())
    }
}

/// Client-declared registration metadata. The host captures every geometry
/// fact from the project; the caller only names the review and its brief.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registration {
    pub id: String,
    pub parent_id: Option<String>,
    pub brief: Brief,
    pub entry: Entry,
    pub operator_label: String,
    pub created_unix: u64,
}

/// Build the record and frozen pair for one committed scoped update. The
/// before side is captured from the live project before geometry applies.
pub(crate) fn build_for_update(
    p: &Project,
    journal: &Journal,
    task: &Task,
    update_id: &str,
    option: u32,
    after_elements: &[Element],
    registration: &Registration,
) -> Result<(Record, Snapshot, Snapshot), String> {
    if !crate::storage::valid_document_identity(&registration.id) {
        return Err("Invalid review identity".into());
    }
    if journal.reviews.iter().any(|r| r.id == registration.id) {
        return Err("Review identity is already recorded; inspect its original state".into());
    }
    if journal
        .reviews
        .iter()
        .any(|r| r.update_id.as_deref() == Some(update_id))
    {
        return Err("This result already has a review; compare or give feedback instead".into());
    }
    if let Some(parent) = &registration.parent_id {
        let parent = journal
            .reviews
            .iter()
            .find(|r| &r.id == parent)
            .ok_or("Review parent is missing")?;
        if parent.task_id != task.id {
            return Err("Review parent belongs to another exploration".into());
        }
    }
    let base_z = p.elevation(task.story);
    let mut after = Snapshot {
        elements: after_elements.to_vec(),
        story: task.story,
        base_z,
        context_sha256: hash(
            &after_elements
                .iter()
                .map(|e| e.material)
                .collect::<Vec<_>>(),
        )?,
    };
    after.elements.sort_by_key(|e| e.id);
    after.validate()?;
    let before = capture_snapshot(
        p,
        task,
        &after.elements.iter().map(|e| e.id).collect::<Vec<_>>(),
        base_z,
    )?;
    let record = Record {
        id: registration.id.clone(),
        parent_id: registration.parent_id.clone(),
        task_id: task.id.clone(),
        option,
        update_id: Some(update_id.into()),
        script_run_id: None,
        before_sha256: Some(before.key()?),
        after_sha256: after.key()?,
        brief: registration.brief.clone(),
        entry: registration.entry,
        operator_label: registration.operator_label.clone(),
        created_unix: registration.created_unix,
    };
    record.validate()?;
    Ok((record, before, after))
}

/// Late registration after a committed update: the result side is captured from
/// the live project; the pre-change side stays explicitly unavailable.
pub fn prepare_late_change(
    editor: &crate::editor::Editor,
    id: &str,
    update_id: &str,
    parent_id: Option<String>,
    brief: Brief,
    entry: Entry,
    operator_label: String,
) -> Result<crate::model_service::PreparedChange, String> {
    let p = &editor.project;
    let (record, after) = prepare_late(
        p,
        id,
        update_id,
        parent_id,
        brief,
        entry,
        operator_label,
        super::service::now(),
    )?;
    editor
        .prepare_change(
            editor.revision,
            vec![crate::command::ModelCommand::DesignProcess {
                edit: super::Edit::RecordReview {
                    record,
                    before: None,
                    after,
                },
            }],
        )
        .map_err(|e| e.message)
}

/// One appended feedback as its own transaction. Never changes geometry and
/// never restores or extends write authority.
pub fn prepare_feedback_change(
    editor: &crate::editor::Editor,
    feedback: Feedback,
) -> Result<crate::model_service::PreparedChange, String> {
    feedback.validate()?;
    if !editor
        .project
        .design_process
        .reviews
        .iter()
        .any(|r| r.id == feedback.review_id)
    {
        return Err("Review feedback target is missing".into());
    }
    if editor
        .project
        .design_process
        .review_feedbacks
        .iter()
        .any(|f| f.id == feedback.id)
    {
        return Err("Review feedback already recorded; inspect the original response".into());
    }
    editor
        .prepare_change(
            editor.revision,
            vec![crate::command::ModelCommand::DesignProcess {
                edit: super::Edit::RecordFeedback { feedback },
            }],
        )
        .map_err(|e| e.message)
}

// ---- Journal-level validation helpers, called from design_process.rs ----

pub(crate) fn validate_journal<'a>(
    journal: &'a Journal,
    ids: &mut BTreeSet<&'a String>,
) -> Result<(), String> {
    if journal.reviews.len() > MAX_REVIEWS
        || journal.review_feedbacks.len() > MAX_FEEDBACKS
        || journal.review_snapshots.len() > MAX_SNAPSHOTS
    {
        return Err("Design review history exceeds supported limits".into());
    }
    let mut pool_bytes = 0usize;
    let mut pool_keys = BTreeSet::new();
    for (key, snapshot) in &journal.review_snapshots {
        snapshot.validate()?;
        if hash(snapshot)? != *key || !pool_keys.insert(key.as_str()) {
            return Err("Review snapshot identity differs from its content".into());
        }
        pool_bytes += serde_json::to_vec(snapshot)
            .map_err(|e| e.to_string())?
            .len();
    }
    if pool_bytes > SNAPSHOT_POOL_BYTES {
        return Err("Review snapshot pool exceeds its 2 MiB budget".into());
    }
    for record in &journal.reviews {
        record.validate()?;
        if !ids.insert(&record.id) {
            return Err("Duplicate design journal identity".into());
        }
        let after = journal
            .review_snapshots
            .get(&record.after_sha256)
            .ok_or("Review result snapshot is missing")?;
        let script_bound = record.script_run_id.is_some();
        let task = journal.tasks.iter().find(|t| t.id == record.task_id);
        if let Some(task) = task {
            if record.option != 0
                && !task.candidates.iter().any(|c| c.option == record.option)
                && !script_bound
            {
                return Err("Review is outside its exploration task".into());
            }
        } else if !script_bound {
            return Err("Review task is missing".into());
        }
        if let Some(parent) = &record.parent_id {
            let parent = journal
                .reviews
                .iter()
                .find(|r| &r.id == parent)
                .ok_or("Review parent is missing")?;
            if parent.task_id != record.task_id {
                return Err("Review parent belongs to another exploration".into());
            }
        }
        if let Some(update_id) = &record.update_id {
            let update = journal
                .updates
                .iter()
                .find(|r| &r.id == update_id)
                .ok_or("Review operation reference is missing")?;
            if update.task_id != record.task_id || update.option != record.option {
                return Err("Review operation belongs to another candidate".into());
            }
        }
        let task_story = task.map(|task| task.story);
        let in_domain = |actual: &Element| -> bool {
            let story_ok = task_story.is_none_or(|story| actual.story == story);
            if script_bound || is_architecture_shape(&actual.shape) {
                story_ok
                    && actual
                        .design_option
                        .is_none_or(|option| option == record.option)
            } else {
                actual.design_option == Some(record.option) && story_ok
            }
        };
        for snapshot in after.elements.iter() {
            if !in_domain(snapshot) {
                return Err("Review snapshot is outside its candidate domain".into());
            }
        }
        if let Some(before_key) = &record.before_sha256 {
            let before = journal
                .review_snapshots
                .get(before_key)
                .ok_or("Review baseline snapshot is missing")?;
            for snapshot in before.elements.iter() {
                if !in_domain(snapshot) {
                    return Err("Review baseline is outside its candidate domain".into());
                }
            }
            if !script_bound
                && (before.elements.len() != after.elements.len()
                    || before
                        .elements
                        .iter()
                        .zip(&after.elements)
                        .any(|(b, a)| b.id != a.id))
            {
                return Err("Review pair requires the same object correspondence".into());
            }
        }
    }
    for feedback in &journal.review_feedbacks {
        feedback.validate()?;
        if !ids.insert(&feedback.id) {
            return Err("Duplicate design journal identity".into());
        }
        let record = journal
            .reviews
            .iter()
            .find(|r| r.id == feedback.review_id)
            .ok_or("Review feedback target is missing")?;
        if record.content_sha256()? != feedback.review_sha256 {
            return Err("Review feedback binds a stale review version".into());
        }
        if !feedback.object_ids.is_empty() {
            let after = journal
                .review_snapshots
                .get(&record.after_sha256)
                .ok_or("Review result snapshot is missing")?;
            if feedback
                .object_ids
                .iter()
                .any(|id| !after.elements.iter().any(|e| e.id == *id))
            {
                return Err("Review feedback object is outside the reviewed result".into());
            }
        }
    }
    Ok(())
}

fn insert_snapshot(journal: &mut Journal, snapshot: &Snapshot) -> Result<(), String> {
    let key = snapshot.key()?;
    if let Some(existing) = journal.review_snapshots.get(&key) {
        if existing != snapshot {
            return Err("Review snapshot identity conflicts".into());
        }
    } else {
        journal.review_snapshots.insert(key, snapshot.clone());
    }
    Ok(())
}

/// Shared-model registration. Identical resends are accepted; a same-ID record
/// with different content always rejects so history can never be rewritten.
pub(crate) fn apply_record(
    p: &Project,
    journal: &mut Journal,
    record: &Record,
    before: Option<&Snapshot>,
    after: &Snapshot,
) -> Result<(), String> {
    record.validate()?;
    if let Some(existing) = journal.reviews.iter().find(|r| r.id == record.id) {
        if existing == record {
            return Ok(());
        }
        return Err("Review request identity conflicts".into());
    }
    let script_bound = record.script_run_id.is_some();
    if let Some(task) = journal.tasks.iter().find(|t| t.id == record.task_id) {
        if !task.candidates.iter().any(|c| c.option == record.option) && !script_bound {
            return Err("Review is outside its exploration task".into());
        }
    } else if !script_bound {
        return Err("Review task is missing".into());
    }
    if let Some(update_id) = &record.update_id {
        if journal
            .reviews
            .iter()
            .any(|r| r.update_id.as_deref() == Some(update_id))
        {
            return Err(
                "This result already has a review; compare or give feedback instead".into(),
            );
        }
        let update = journal
            .updates
            .iter()
            .find(|r| &r.id == update_id)
            .ok_or("Review operation reference is missing")?;
        if update.task_id != record.task_id || update.option != record.option {
            return Err("Review operation belongs to another candidate".into());
        }
        if super::update::scope_hash(p, &update.affected_ids)? != update.after_sha256 {
            return Err("Reviewed result changed since the operation".into());
        }
    }
    if let Some(parent) = &record.parent_id {
        let parent = journal
            .reviews
            .iter()
            .find(|r| &r.id == parent)
            .ok_or("Review parent is missing")?;
        if parent.task_id != record.task_id {
            return Err("Review parent belongs to another exploration".into());
        }
    }
    let after_key = after.key()?;
    if after_key != record.after_sha256 {
        return Err("Review result snapshot identity differs".into());
    }
    for e in &after.elements {
        let actual = p
            .elements
            .iter()
            .find(|a| a.id == e.id)
            .ok_or("Review result element is missing")?;
        if actual != e {
            return Err("Review result snapshot differs from the live result".into());
        }
    }
    if let Some(before_snapshot) = before {
        let key = before_snapshot.key()?;
        if Some(&key) != record.before_sha256.as_ref() {
            return Err("Review baseline snapshot identity differs".into());
        }
        if !script_bound
            && (before_snapshot.elements.len() != after.elements.len()
                || before_snapshot
                    .elements
                    .iter()
                    .zip(&after.elements)
                    .any(|(b, a)| b.id != a.id))
        {
            return Err("Review pair requires the same object correspondence".into());
        }
        insert_snapshot(journal, before_snapshot)?;
    }
    insert_snapshot(journal, after)?;
    journal.reviews.push(record.clone());
    Ok(())
}

pub(crate) fn apply_feedback(journal: &mut Journal, feedback: &Feedback) -> Result<(), String> {
    feedback.validate()?;
    if let Some(existing) = journal
        .review_feedbacks
        .iter()
        .find(|f| f.id == feedback.id)
    {
        if existing == feedback {
            return Ok(());
        }
        return Err("Review feedback identity conflicts".into());
    }
    let record = journal
        .reviews
        .iter()
        .find(|r| r.id == feedback.review_id)
        .ok_or("Review feedback target is missing")?;
    if record.content_sha256()? != feedback.review_sha256 {
        return Err("Review feedback binds a stale review version".into());
    }
    if !feedback.object_ids.is_empty() {
        let after = journal
            .review_snapshots
            .get(&record.after_sha256)
            .ok_or("Review result snapshot is missing")?;
        if feedback
            .object_ids
            .iter()
            .any(|id| !after.elements.iter().any(|e| e.id == *id))
        {
            return Err("Review feedback object is outside the reviewed result".into());
        }
    }
    journal.review_feedbacks.push(feedback.clone());
    Ok(())
}

/// Review registration transition checks. One registration per prepared batch;
/// in-batch registration must capture both real states, late registration must
/// not touch the model at all. Called from update::validate_transition.
pub(crate) fn validate_transition(before: &Project, after: &Project) -> Result<(), String> {
    let added = after
        .design_process
        .reviews
        .iter()
        .filter(|r| {
            !before
                .design_process
                .reviews
                .iter()
                .any(|old| old.id == r.id)
        })
        .collect::<Vec<_>>();
    if added.is_empty() {
        return Ok(());
    }
    if added.len() != 1 {
        return Err("One review registration per transaction is required".into());
    }
    let record = added[0];
    let added_updates = after
        .design_process
        .updates
        .iter()
        .filter(|r| {
            !before
                .design_process
                .updates
                .iter()
                .any(|old| old.id == r.id)
        })
        .map(|r| r.id.clone())
        .collect::<Vec<_>>();
    let snapshot_equal = |key: &str, project: &Project| -> Result<(), String> {
        let snapshot = after
            .design_process
            .review_snapshots
            .get(key)
            .ok_or("Review snapshot is missing")?;
        snapshot.validate()?;
        for e in &snapshot.elements {
            let actual = project
                .elements
                .iter()
                .find(|a| a.id == e.id)
                .ok_or("Review snapshot element is missing")?;
            if actual != e {
                return Err("Review snapshot differs from the actual project state".into());
            }
        }
        Ok(())
    };
    if !added_updates.is_empty() {
        // In-batch registration: the reviewed update is committed right here.
        let Some(update_id) = record.update_id.as_ref() else {
            return Err("In-batch review registration requires its update reference".into());
        };
        if !added_updates.contains(update_id) {
            return Err("Review must reference the update committed in this transaction".into());
        }
        if record.before_sha256.is_none() {
            return Err("In-batch review registration must capture the pre-change state".into());
        }
        snapshot_equal(&record.after_sha256, after)?;
        snapshot_equal(
            record
                .before_sha256
                .as_ref()
                .ok_or("Review baseline is missing")?,
            before,
        )?;
    } else if record.script_run_id.is_some() && record.before_sha256.is_some() {
        // Review bound to a script run: either a read-only registration of an
        // already-frozen historical pair, or one bounded element change in this
        // transaction. No other project field may move.
        if record.update_id.is_some() {
            return Err("Script-bound review must not claim a task update".into());
        }
        snapshot_equal(&record.after_sha256, after)?;
        // The baseline of a read-only historical registration is the frozen
        // historical state, not this batch's pre-change project.
        if before.elements != after.elements {
            snapshot_equal(
                record
                    .before_sha256
                    .as_ref()
                    .ok_or("Review baseline is missing")?,
                before,
            )?;
        }
        if after.next_id < before.next_id || after.elements.iter().any(|e| e.id >= after.next_id) {
            return Err("Architectural review registration has an invalid identity range".into());
        }
        let mut reconstructed = before.clone();
        reconstructed.elements = after.elements.clone();
        reconstructed.design_process = after.design_process.clone();
        reconstructed.next_id = after.next_id;
        if reconstructed != *after {
            return Err(
                "Architectural review registration must not change undeclared project state".into(),
            );
        }
    } else {
        // Late registration: strictly read-only, result captured from live.
        if record.update_id.is_none() {
            return Err("Late review registration requires its update reference".into());
        }
        if record.before_sha256.is_some() {
            return Err("Late review registration cannot reconstruct the pre-change state".into());
        }
        if before.elements != after.elements {
            return Err("Late review registration must not change the model".into());
        }
        snapshot_equal(&record.after_sha256, after)?;
    }
    // Strip the added review, its snapshots and any added update records; the
    // remaining journal must equal the pre-batch state exactly.
    let mut journal = after.design_process.clone();
    journal.updates.retain(|r| !added_updates.contains(&r.id));
    journal.reviews.retain(|r| r.id != record.id);
    journal.review_snapshots = before.design_process.review_snapshots.clone();
    if journal != before.design_process {
        return Err("Review registration changes undeclared history".into());
    }
    Ok(())
}

/// Late (post-commit) registration: the result side is captured from the live
/// project; the pre-change side is explicitly unavailable, never reconstructed.
pub fn prepare_late(
    p: &Project,
    id: &str,
    update_id: &str,
    parent_id: Option<String>,
    brief: Brief,
    entry: Entry,
    operator_label: String,
    created_unix: u64,
) -> Result<(Record, Snapshot), String> {
    let journal = &p.design_process;
    let update = journal
        .updates
        .iter()
        .find(|r| r.id == update_id)
        .ok_or("Reviewed operation is missing")?;
    let task = journal
        .tasks
        .iter()
        .find(|t| t.id == update.task_id)
        .ok_or("Review task is missing")?;
    if journal.reviews.iter().any(|r| r.id == id) {
        return Err("Review identity is already recorded; inspect its original state".into());
    }
    if journal
        .reviews
        .iter()
        .any(|r| r.update_id.as_deref() == Some(update_id))
    {
        return Err("This result already has a review; compare or give feedback instead".into());
    }
    if super::update::scope_hash(p, &update.affected_ids)? != update.after_sha256 {
        return Err(
            "Reviewed result changed since the operation; review the current state explicitly"
                .into(),
        );
    }
    let task_ref = task.clone();
    let after = capture_snapshot(p, &task_ref, &update.affected_ids, p.elevation(task.story))?;
    let record = Record {
        id: id.into(),
        parent_id,
        task_id: update.task_id.clone(),
        option: update.option,
        update_id: Some(update_id.into()),
        script_run_id: None,
        before_sha256: None,
        after_sha256: after.key()?,
        brief,
        entry,
        operator_label,
        created_unix,
    };
    record.validate()?;
    Ok((record, after))
}
