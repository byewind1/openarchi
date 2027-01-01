//! OADP (OpenArchi Architectural Design Protocol) high-level primitives.
//!
//! All modules here are pure Rust, zero-GUI, and operate solely over the
//! authoritative `Project` / `Editor` / `ApplicationHost` boundary. Write
//! primitives enforce `dry_run`, `idempotency_key`, single-transaction undo,
//! human lock protection, and structured Steering Errors.

use crate::governance::GovernanceError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub mod annotated_view;
pub mod audit;
pub mod branches;
pub mod compile;
pub mod context;
pub mod locks;
pub mod lowlevel;
pub mod program_graph;
pub mod semantic_edit;
pub mod site_envelope;
pub mod zone_layout;

/// Structured error that tells the caller what constraint failed, which
/// semantic entities were involved, the measured vs. limit values, and an
/// actionable repair suggestion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SteeringError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entities: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avoidance_boundary: Option<Vec<[f64; 2]>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lock_owner: Option<String>,
    pub suggested_fix: String,
}

impl SteeringError {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        suggested_fix: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            constraint: None,
            entities: Vec::new(),
            measured: None,
            limit: None,
            lock_id: None,
            avoidance_boundary: None,
            lock_owner: None,
            suggested_fix: suggested_fix.into(),
        }
    }

    pub fn from_governance(err: GovernanceError) -> Self {
        let mut entities = Vec::new();
        if let Some(id) = err.element_id {
            entities.push(format!("element:{id}"));
        }
        Self {
            code: err.code.to_owned(),
            message: err.message,
            constraint: Some("governance_lock_policy".into()),
            entities,
            measured: None,
            limit: None,
            lock_id: err.lock_id,
            avoidance_boundary: err.avoidance_boundary,
            lock_owner: None,
            suggested_fix: err.fix_hint,
        }
    }

    pub fn with_constraint(mut self, constraint: impl Into<String>) -> Self {
        self.constraint = Some(constraint.into());
        self
    }

    pub fn with_entities(mut self, entities: Vec<String>) -> Self {
        self.entities = entities;
        self
    }

    pub fn with_measure(mut self, measured: Option<String>, limit: Option<String>) -> Self {
        self.measured = measured;
        self.limit = limit;
        self
    }

    pub fn with_lock(
        mut self,
        lock_id: impl Into<String>,
        avoidance_boundary: Option<Vec<[f64; 2]>>,
    ) -> Self {
        self.lock_id = Some(lock_id.into());
        self.avoidance_boundary = avoidance_boundary;
        self
    }

    pub fn with_lock_owner(mut self, owner: impl Into<String>) -> Self {
        self.lock_owner = Some(owner.into());
        self
    }

    pub fn to_error_json(&self) -> Value {
        let mut err = serde_json::Map::new();
        err.insert("code".into(), json!(self.code));
        err.insert("message".into(), json!(self.message));
        if let Some(c) = &self.constraint {
            err.insert("constraint".into(), json!(c));
        }
        if !self.entities.is_empty() {
            err.insert("entities".into(), json!(self.entities));
        }
        if let Some(m) = &self.measured {
            err.insert("measured".into(), json!(m));
        }
        if let Some(l) = &self.limit {
            err.insert("limit".into(), json!(l));
        }
        if let Some(id) = &self.lock_id {
            err.insert("lock_id".into(), json!(id));
        }
        if let Some(owner) = &self.lock_owner {
            err.insert("lock_owner".into(), json!(owner));
        }
        if let Some(boundary) = &self.avoidance_boundary {
            err.insert("avoidance_boundary".into(), json!(boundary));
        }
        err.insert("suggested_fix".into(), json!(self.suggested_fix));
        err.insert("fix_hint".into(), json!(self.suggested_fix));
        json!({ "error": Value::Object(err) })
    }
}

/// Resolve active true-north clockwise rotation from model +Y (degrees).
/// Prefers `SiteConstraints.north_angle_deg`, then `SiteContext.true_north`.
pub fn project_north_angle_deg(project: &crate::model::Project) -> f64 {
    project
        .site_constraints
        .as_ref()
        .and_then(|sc| sc.north_angle_deg)
        .or_else(|| {
            project
                .site
                .true_north
                .as_ref()
                .map(|tn| tn.clockwise_from_model_y_deg)
        })
        .filter(|v| v.is_finite())
        .unwrap_or(0.0)
}

/// Convert an outward 2D model normal `[nx, ny]` into true compass azimuth
/// degrees in `[0, 360)` where 0 = True North, 90 = East, 180 = South, 270 = West.
pub fn true_azimuth_deg(normal_xy: [f64; 2], north_angle_deg: f64) -> f64 {
    let model_bearing_deg = normal_xy[0]
        .atan2(normal_xy[1])
        .to_degrees()
        .rem_euclid(360.0);
    let offset = if north_angle_deg.is_finite() {
        north_angle_deg
    } else {
        0.0
    };
    (model_bearing_deg - offset).rem_euclid(360.0)
}

/// Validate caller-supplied idempotency key for non-dry-run writes.
pub fn validate_idempotency_key(key: Option<&str>) -> Result<String, SteeringError> {
    let Some(raw) = key else {
        return Err(SteeringError::new(
            "IDEMPOTENCY_KEY_REQUIRED",
            "Non-dry-run OADP write requires an idempotency_key",
            "Supply a unique non-empty idempotency_key (1-128 ASCII chars) or set dry_run=true",
        )
        .with_constraint("idempotency_key required when dry_run=false"));
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:/-".contains(&b))
    {
        return Err(SteeringError::new(
            "INVALID_IDEMPOTENCY_KEY",
            format!("idempotency_key {raw:?} must be 1-128 ASCII chars from [A-Za-z0-9_.:/-]"),
            "Provide a stable ASCII token such as prog-v1-001",
        )
        .with_constraint("1 <= idempotency_key.len <= 128"));
    }
    Ok(trimmed.to_owned())
}
