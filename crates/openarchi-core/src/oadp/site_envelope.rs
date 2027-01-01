//! `oa_define_site_envelope`: validate and persist lightweight declarative
//! `SiteConstraints` inside `Project` via a single undoable transaction.

use crate::editor::Editor;
use crate::governance::MutationPolicy;
use crate::oadp::{SteeringError, validate_idempotency_key};
use crate::site::{
    ConstraintSource, EdgeSetback, SITE_CONSTRAINTS_NON_APPROVAL_NOTICE, SiteConstraints,
    SiteZoningLimits,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefineSiteEnvelopeParams {
    pub target: crate::automation::Target,
    pub expected_revision: u64,
    pub plot_polygon: Vec<[f64; 2]>,
    #[serde(default)]
    pub north_angle_deg: Option<f64>,
    #[serde(default)]
    pub setbacks: Vec<EdgeSetback>,
    pub zoning_limits: SiteZoningLimits,
    pub source: ConstraintSource,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub idempotency_key: Option<String>,
}

pub fn define_site_envelope(
    editor: &mut Editor,
    params: &DefineSiteEnvelopeParams,
) -> Result<Value, SteeringError> {
    if !params.dry_run {
        validate_idempotency_key(params.idempotency_key.as_deref())?;
    }
    let constraints = SiteConstraints {
        plot_polygon: params.plot_polygon.clone(),
        north_angle_deg: params.north_angle_deg,
        setbacks: params.setbacks.clone(),
        zoning_limits: params.zoning_limits.clone(),
        source: params.source.clone(),
    };
    let envelope = constraints.derive_buildable_envelope().map_err(|err| {
        SteeringError::new(err.code, err.message, err.suggested_fix)
            .with_constraint(err.constraint)
            .with_measure(err.measured, err.limit)
    })?;
    let credibility = envelope.credibility_summary.clone();

    let policy = MutationPolicy::agent_default();
    let cmd = crate::command::ModelCommand::SetSiteConstraints {
        constraints: Some(constraints.clone()),
    };
    crate::governance::check_command_governance(&editor.project, &cmd, &policy)
        .map_err(SteeringError::from_governance)?;

    if params.dry_run {
        return Ok(json!({
            "status": "dry_run",
            "applied": false,
            "revision": editor.revision,
            "envelope": envelope,
            "credibility": credibility,
            "non_approval_notice": SITE_CONSTRAINTS_NON_APPROVAL_NOTICE,
        }));
    }

    let input_value = serde_json::to_value(&constraints).unwrap_or(Value::Null);
    let input_digest = crate::receipt::digest_value(&input_value);
    let fingerprint = crate::receipt::replay_fingerprint(
        &input_value,
        &json!([{"operation": "set_site_constraints"}]),
    );
    let before_project = editor.project.clone();
    let before_revision = editor.revision;
    editor
        .set_site_constraints(&policy, Some(constraints))
        .map_err(SteeringError::from_governance)?;
    let undo_ref =
        crate::receipt::ReceiptUndoRef::recorded_without_id(before_revision, editor.revision);
    let receipt = crate::receipt::proposal_apply_receipt(
        &before_project,
        &editor.project,
        params.idempotency_key.clone(),
        input_digest,
        fingerprint,
        undo_ref,
    );

    Ok(json!({
        "status": "updated",
        "applied": true,
        "revision": editor.revision,
        "idempotency_key": params.idempotency_key,
        "envelope": envelope,
        "credibility": credibility,
        "non_approval_notice": SITE_CONSTRAINTS_NON_APPROVAL_NOTICE,
        "receipt": receipt,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Project;
    use crate::site::{EdgeRole, SourceCredibility};
    use crate::storage::{ProjectStorage, default_storage, new_document_identity};

    fn dummy_target() -> crate::automation::Target {
        crate::automation::Target {
            instance_id: "test".into(),
            project_id: "a".repeat(64),
            document_session_id: 1,
        }
    }

    fn valid_params(dry_run: bool, key: Option<&str>) -> DefineSiteEnvelopeParams {
        DefineSiteEnvelopeParams {
            target: dummy_target(),
            expected_revision: 0,
            plot_polygon: vec![[0.0, 0.0], [15.0, 0.0], [15.0, 20.0], [0.0, 20.0]],
            north_angle_deg: Some(0.0),
            setbacks: vec![
                EdgeSetback {
                    edge_index: 0,
                    distance_m: 4.0,
                    role: EdgeRole::Road,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 1,
                    distance_m: 2.0,
                    role: EdgeRole::Neighbor,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 2,
                    distance_m: 2.0,
                    role: EdgeRole::Landscape,
                    source: None,
                },
                EdgeSetback {
                    edge_index: 3,
                    distance_m: 2.0,
                    role: EdgeRole::Neighbor,
                    source: None,
                },
            ],
            zoning_limits: SiteZoningLimits {
                max_height_m: 6.0,
                max_far: Some(1.0),
                max_coverage: Some(0.55),
                source: None,
            },
            source: ConstraintSource {
                credibility: SourceCredibility::VerifiedSurvey,
                source_ref: Some("SURVEY-01".into()),
                note: Some("Exam 1 plot".into()),
            },
            dry_run,
            idempotency_key: key.map(str::to_owned),
        }
    }

    #[test]
    fn site_envelope_dry_run_idempotency_undo_and_storage_roundtrip() {
        let mut editor = Editor::new(Project::default());

        // Missing idempotency_key rejected when dry_run=false.
        let err = define_site_envelope(&mut editor, &valid_params(false, None)).unwrap_err();
        assert_eq!(err.code, "IDEMPOTENCY_KEY_REQUIRED");

        // dry_run succeeds without advancing revision or mutating project.
        let dry = define_site_envelope(&mut editor, &valid_params(true, None)).unwrap();
        assert_eq!(dry["status"], "dry_run");
        assert_eq!(dry["applied"], false);
        assert_eq!(dry["envelope"]["buildable_area_m2"], 154.0);
        assert_eq!(editor.revision, 0);
        assert!(editor.project.site_constraints.is_none());

        // Real commit updates project and supports single-step Undo.
        let res = define_site_envelope(&mut editor, &valid_params(false, Some("site-1"))).unwrap();
        assert_eq!(res["status"], "updated");
        assert_eq!(res["applied"], true);
        assert_eq!(editor.revision, 1);
        assert!(editor.project.site_constraints.is_some());

        // ProjectStorage roundtrip preserves site_constraints & schema_version 66.
        let dir = std::env::temp_dir().join(format!(
            "oa-site-env-unit-{}",
            &new_document_identity()[..12]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.openarchi.json");
        let store = default_storage();
        store
            .save_document(&editor.project, &path, &new_document_identity())
            .unwrap();
        let raw = crate::storage::load_json_value(&path).unwrap();
        assert_eq!(raw["schema_version"], 66);
        let (reloaded, _, _) = store.load_document(&path).unwrap();
        assert_eq!(reloaded.site_constraints, editor.project.site_constraints);

        // Legacy <= 66 JSON without site_constraints loads cleanly as None.
        let legacy_path = dir.join("legacy.openarchi.json");
        store
            .save_document(&Project::default(), &legacy_path, &new_document_identity())
            .unwrap();
        let (legacy, _, _) = store.load_document(&legacy_path).unwrap();
        assert!(legacy.site_constraints.is_none());
        let _ = std::fs::remove_dir_all(&dir);

        // Single-step Undo reverts site_constraints cleanly.
        editor.undo();
        assert!(editor.project.site_constraints.is_none());
    }
}
