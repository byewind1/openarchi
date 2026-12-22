//! Typed edits of one CAD placement. The immutable source is never rewritten.
//! Preview owns only one candidate Underlay; confirmation uses the normal model transaction.
use crate::{
    cad_reference::{self, Underlay},
    drawings::DrawingDocument,
    model::{Point, Project},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CadEditContext {
    /// `None` means the model plan, rather than an omitted scope guard.
    pub active_worksheet: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum CadAction {
    Move {
        offset: Point,
        copy: bool,
    },
    Rotate {
        base: Point,
        angle_degrees: f64,
    },
    Scale {
        base: Point,
        factor: f64,
    },
    Delete,
    SetLocked {
        locked: bool,
    },
    SetFrame {
        frame: Option<crate::cad_frame::CadFrame>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CadEdit {
    pub id: u64,
    pub expected: Underlay,
    #[serde(default)]
    pub context: Option<CadEditContext>,
    pub action: CadAction,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CadEditResult {
    pub document: DrawingDocument,
    /// CAD placement identities, not model Element identities.
    pub affected_ids: Vec<u64>,
    /// The copied/edited placement, or `None` after deletion.
    pub result_id: Option<u64>,
}

/// Compute one display candidate without cloning the project, drawing document,
/// source paths, or parsed CAD arrays. This function performs no filesystem work.
pub fn preview(project: &Project, edit: &CadEdit) -> Result<Option<Underlay>, String> {
    let document = &project.drawings;
    if edit.id == 0 || edit.expected.id != edit.id {
        return Err("Invalid CAD placement identity".into());
    }
    let current = document
        .cad_underlays
        .iter()
        .find(|underlay| underlay.id == edit.id)
        .ok_or("CAD reference no longer exists")?;
    if current != &edit.expected {
        return Err("CAD placement changed; restart the edit".into());
    }
    current.transform.validate()?;
    if let Some(frame) = &current.frame {
        frame.validate()?;
    }
    if !document.worksheet_exists(current.worksheet)
        || !document
            .cad_sources
            .iter()
            .any(|source| source.id == current.source)
    {
        return Err("CAD source or worksheet no longer exists".into());
    }
    if let Some(context) = edit.context {
        if project.plan_options.active_worksheet != context.active_worksheet {
            return Err("CAD edit view changed; restart the edit".into());
        }
        if !current.visible_in_plan(context.active_worksheet) {
            return Err("CAD reference is not visible in the active view".into());
        }
    }
    // A manager may unlock a hidden placement without an active-canvas guard.
    // Every geometric edit, copy and deletion still requires an unlocked source.
    if !matches!(edit.action, CadAction::SetLocked { .. }) {
        if current.locked {
            return Err("CAD placement is locked".into());
        }
        if !current.visible {
            return Err("CAD reference is not visible".into());
        }
    }
    let mut candidate = current.clone();
    match &edit.action {
        CadAction::Move { offset, copy } => {
            if !offset.finite() {
                return Err("CAD move offset must be finite".into());
            }
            candidate.transform.xy.x += offset.x;
            candidate.transform.xy.y += offset.y;
            if *copy {
                candidate.id = document.next_id()?;
                if document.cad_underlays.len() >= 1000 {
                    return Err("Too many CAD references".into());
                }
            }
        }
        CadAction::Rotate {
            base,
            angle_degrees,
        } => {
            if !base.finite() || !angle_degrees.is_finite() {
                return Err("CAD rotation base and angle must be finite".into());
            }
            if *angle_degrees == 0. {
                return Ok(Some(candidate));
            }
            let (sin, cos) = angle_degrees.to_radians().sin_cos();
            let delta = Point::new(
                current.transform.xy.x - base.x,
                current.transform.xy.y - base.y,
            );
            candidate.transform.xy = Point::new(
                base.x + delta.x * cos - delta.y * sin,
                base.y + delta.x * sin + delta.y * cos,
            );
            candidate.transform.angle += angle_degrees;
        }
        CadAction::Scale { base, factor } => {
            if !base.finite() || !factor.is_finite() || *factor <= 0. {
                return Err("CAD scale base must be finite and factor must be positive".into());
            }
            if *factor == 1. {
                return Ok(Some(candidate));
            }
            candidate.transform.xy = Point::new(
                base.x + (current.transform.xy.x - base.x) * factor,
                base.y + (current.transform.xy.y - base.y) * factor,
            );
            candidate.transform.metres_per_unit *= factor;
        }
        CadAction::SetFrame { frame } => {
            if let Some(frame) = frame {
                frame.validate()?;
            }
            candidate.frame = frame.clone();
        }
        CadAction::Delete => return Ok(None),
        CadAction::SetLocked { locked } => candidate.locked = *locked,
    }
    candidate.transform.validate()?;
    Ok(Some(candidate))
}

/// Confirmation builds one candidate drawing document. The caller commits it
/// through ModelCommand::CadEdit; source assets and other placements are retained.
pub fn apply(project: &Project, edit: &CadEdit) -> Result<CadEditResult, String> {
    let candidate = preview(project, edit)?;
    let mut document = project.drawings.clone();
    let result_id = candidate.as_ref().map(|underlay| underlay.id);
    match candidate {
        Some(candidate) if matches!(edit.action, CadAction::Move { copy: true, .. }) => {
            if let Some(level) = document.external_display_order.get(&edit.id).copied() {
                document.external_display_order.insert(candidate.id, level);
            }
            document.cad_underlays.push(candidate);
        }
        Some(candidate) => {
            *document
                .cad_underlays
                .iter_mut()
                .find(|u| u.id == edit.id)
                .unwrap() = candidate;
        }
        None => {
            document.cad_underlays.retain(|u| u.id != edit.id);
            document.external_display_order.remove(&edit.id);
        }
    }
    cad_reference::validate(&document)?;
    Ok(CadEditResult {
        document,
        affected_ids: vec![result_id.unwrap_or(edit.id)],
        result_id,
    })
}
