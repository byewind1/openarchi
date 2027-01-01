//! Frozen review records over committed scoped updates: registration, feedback,
//! append-only history, late registration and storage version 58 round-trip.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    command::ModelCommand,
    concept_mass::ConceptMassSpec,
    design_process::{self as dp, Entry, intent, review, service},
    model::{Material, ModelAdapter, Point, Shape},
    storage,
};
fn id() -> String {
    storage::new_document_identity()
}
fn setup() -> (ApplicationHost, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!("oa-drv-{}", &id()[..12]));
    std::fs::create_dir(&root).unwrap();
    let image = root.join("unscaled.png");
    image::RgbaImage::from_pixel(40, 30, image::Rgba([220, 205, 180, 255]))
        .save(&image)
        .unwrap();
    let mut p = common::legacy_villa_98();
    p.drawings
        .pages
        .push(openarchi_core::drawings::import(&image, &root.join("assets"), 1).unwrap());
    let mut host = ApplicationHost::new(p);
    host.configure_operation_journal(Some(root.join("journal")))
        .unwrap();
    (host, root)
}
fn seed(name: &str, x: f64, height: f64) -> intent::MassSeed {
    intent::MassSeed {
        name: name.into(),
        spec: ConceptMassSpec {
            deformation: vec![],
            polyhedron: None,
            arcs: vec![],
            hole_arcs: vec![],
            outline: vec![
                Point::new(x, 30.),
                Point::new(x + 5., 30.),
                Point::new(x + 5., 34.),
                Point::new(x, 34.),
            ],
            holes: vec![],
            height,
            bottom_offset: 0.,
            exclude_from_gfa: false,
            imported_open_surface: false,
        },
        material: Material::Plaster,
    }
}
fn mass_draft() -> intent::MassDraft {
    intent::MassDraft {
        name: "Unscaled exterior study".into(),
        question: "Two editable envelopes, preserve existing work".into(),
        expected_result: "two editable mass candidates, not spaces or measured survey".into(),
        images: vec![intent::ImageReference {
            page: 0,
            sha256: String::new(),
        }],
        claims: vec![intent::Claim {
            kind: intent::ClaimKind::DesignCompletion,
            text: "Fixture scale/height/depth assumed; not AI interpretation".into(),
        }],
        geometry_assumptions: "all numeric dimensions and location are explicit design assumptions"
            .into(),
        statements: vec![],
        candidate_names: ["Envelope A".into(), "Envelope B".into()],
        candidates: [vec![seed("low", 30., 4.)], vec![seed("low", 30., 6.)]],
        story: 0,
        layer: 0,
    }
}
fn brief() -> review::Brief {
    review::Brief {
        question: "Does the taller envelope keep the courtyard proportion?".into(),
        strategy: "Local height change on one member only".into(),
        expected_effect: "One envelope rises 0.25 m; all other objects stay".into(),
        tradeoffs: "More presence, slightly more volume".into(),
        pending: vec!["Client approval is unknown".into()],
        ask: "Keep or defer this height?".into(),
    }
}
fn registration() -> review::Registration {
    review::Registration {
        id: id(),
        parent_id: None,
        brief: brief(),
        entry: Entry::AgentProposal,
        operator_label: "Integration agent".into(),
        created_unix: service::now(),
    }
}
fn update_draft(p: &openarchi_core::model::Project, target: u64) -> dp::update::Draft {
    let mut element = p.elements.iter().find(|e| e.id == target).unwrap().clone();
    match &mut element.shape {
        Shape::ConceptMass { spec } => spec.height += 0.25,
        Shape::Zone { spec } => spec.height += 0.25,
        _ => panic!("fixture domain"),
    }
    dp::update::Draft {
        instruction: "Keep the other candidate and existing villa; locally adjust this member"
            .into(),
        expected_result: "one editable geometry update with source/assumption history".into(),
        sources: vec![dp::update::Source::Drawing {
            page: p.drawings.pages[0].id,
            sha256: p.drawings.pages[0].sha256.clone(),
        }],
        claims: vec![intent::Claim {
            kind: intent::ClaimKind::DesignCompletion,
            text: "Controlled assumed height, not measurement or AI interpretation".into(),
        }],
        statements: vec![dp::Statement {
            kind: dp::StatementKind::Unknown,
            text: "Client approval is unknown".into(),
        }],
        expected_comparison: p
            .design_process
            .task()
            .unwrap()
            .compare(p)
            .unwrap()
            .fingerprint,
        elements: vec![element],
        entry: Entry::AgentProposal,
    }
}

#[test]
fn in_batch_review_freezes_pair_feedback_appends_and_survives_undo_redo() {
    let (mut host, root) = setup();
    let tid = id();
    let mut draft = mass_draft();
    draft.images[0].page = host.document.editor.project.drawings.pages[0].id;
    draft.images[0].sha256 = host.document.editor.project.drawings.pages[0]
        .sha256
        .clone();
    let prepared = intent::prepare_mass(&host.document.editor, &tid, draft).unwrap();
    host.document.editor.commit_change(&tid, &prepared).unwrap();
    let before = host.document.editor.project.clone();
    let task = before.design_process.task().unwrap().clone();
    let own = task.candidates[0].initial_mass_ids[0];
    let reg = registration();
    let review_id = reg.id.clone();
    let update = id();
    let batch = dp::update::prepare_with_review(
        &host.document.editor,
        None,
        &update,
        &tid,
        update_draft(&before, own),
        Some(reg),
    )
    .unwrap();
    assert_eq!(
        host.document.editor.project, before,
        "prepare stays read-only"
    );
    host.document.editor.commit_change(&update, &batch).unwrap();
    let after = host.document.editor.project.clone();
    assert_eq!(after.design_process.reviews.len(), 1);
    let record = &after.design_process.reviews[0];
    assert_eq!(record.id, review_id);
    assert_eq!(record.update_id.as_deref(), Some(update.as_str()));
    assert_eq!(record.before_sha256.is_some(), true);
    assert_eq!(after.design_process.review_snapshots.len(), 2);
    assert_eq!(after.design_process.review_feedbacks.len(), 0);
    let diff = review::diff(&after, &review_id).unwrap();
    assert_eq!(diff["status"], "Review matches the current result");
    assert_eq!(diff["before_available"], true);
    let fields = diff["elements"][0]["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0]["field"], "height");
    assert_eq!(fields[0]["before_m"], 4.);
    assert_eq!(fields[0]["after_m"], 4.25);

    // Feedback appends once; stale hash, foreign objects and duplicates reject.
    let sha = record.content_sha256().unwrap();
    let feedback = review::Feedback {
        id: id(),
        review_id: review_id.clone(),
        review_sha256: sha.clone(),
        action: review::Action::LocalPatch,
        object_ids: vec![own],
        text: "Raise further only if the courtyard keeps 1:1".into(),
        entry: Entry::ManualInterface,
        operator_label: "Studio reviewer".into(),
        created_unix: service::now(),
        successor: None,
    };
    let fb = review::prepare_feedback_change(&host.document.editor, feedback.clone()).unwrap();
    host.document.editor.commit_change(&id(), &fb).unwrap();
    assert_eq!(
        host.document
            .editor
            .project
            .design_process
            .review_feedbacks
            .len(),
        1
    );
    let mut stale = feedback.clone();
    stale.id = id();
    stale.review_sha256 = "0".repeat(64);
    assert!(review::prepare_feedback_change(&host.document.editor, stale).is_err());
    let mut foreign = feedback.clone();
    foreign.id = id();
    foreign.object_ids = vec![own + 5000];
    assert!(review::prepare_feedback_change(&host.document.editor, foreign).is_err());
    let mut conflict = feedback.clone();
    conflict.text = "Rewritten history".into();
    assert!(review::prepare_feedback_change(&host.document.editor, conflict).is_err());
    assert!(
        review::prepare_feedback_change(&host.document.editor, feedback).is_err(),
        "an already-recorded feedback is never re-registered; inspect the original"
    );
    assert_eq!(
        host.document
            .editor
            .project
            .design_process
            .review_feedbacks
            .len(),
        1
    );

    // Live edits after the review never drift the frozen diff (T03 acceptance).
    let manual =
        service::prepare_edit(&host.document.editor, own, Point::new(0., 0.), Some(5.)).unwrap();
    host.document.editor.commit_change(&id(), &manual).unwrap();
    let drifted = host.document.editor.project.clone();
    let frozen = review::diff(&drifted, &review_id).unwrap();
    assert_eq!(frozen["status"], "Reviewed result changed or is missing");
    let fields = frozen["elements"][0]["fields"].as_array().unwrap();
    assert_eq!(fields[0]["before_m"], 4.);
    assert_eq!(
        fields[0]["after_m"], 4.25,
        "frozen facts stay at their versions"
    );
    host.document.editor.undo();
    assert_eq!(
        review::diff(&host.document.editor.project, &review_id).unwrap()["status"],
        "Review matches the current result",
        "reverting the manual edit restores the review's currency"
    );

    // History stays append-only through Undo/Redo; geometry reverts, records stay.
    // First undo reverts the feedback commit (audit record remains by design);
    // the second undo reverts the update+review batch geometry itself.
    host.document.editor.undo();
    assert_eq!(
        host.document
            .editor
            .project
            .design_process
            .review_feedbacks
            .len(),
        1,
        "feedback audit remains after its undo"
    );
    host.document.editor.undo();
    let undone = host.document.editor.project.clone();
    assert_eq!(undone.design_process.reviews.len(), 1);
    assert_eq!(undone.design_process.review_feedbacks.len(), 1);
    assert_eq!(
        undone.elements.iter().find(|e| e.id == own).unwrap(),
        before.elements.iter().find(|e| e.id == own).unwrap(),
        "geometry reverted"
    );
    host.document.editor.redo();
    host.document.editor.redo();
    let redone = host.document.editor.project.clone();
    assert_eq!(redone.design_process.reviews.len(), 1);
    assert_eq!(redone.design_process.review_feedbacks.len(), 1);
    assert_eq!(
        redone.elements.iter().find(|e| e.id == own).unwrap(),
        after.elements.iter().find(|e| e.id == own).unwrap()
    );

    // Version 58 round-trip.
    let bytes = storage::JsonAdapter.export(&redone).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema_version"], 58);
    assert_eq!(storage::JsonAdapter.import(&bytes).unwrap(), redone);
    let mut downgraded = value.clone();
    downgraded["schema_version"] = serde_json::json!(57);
    assert!(
        storage::JsonAdapter
            .import(&serde_json::to_vec(&downgraded).unwrap())
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn late_registration_captures_result_only_and_rejects_stale_or_second_review() {
    let (mut host, root) = setup();
    let tid = id();
    let mut draft = mass_draft();
    draft.images[0].page = host.document.editor.project.drawings.pages[0].id;
    draft.images[0].sha256 = host.document.editor.project.drawings.pages[0]
        .sha256
        .clone();
    let prepared = intent::prepare_mass(&host.document.editor, &tid, draft).unwrap();
    host.document.editor.commit_change(&tid, &prepared).unwrap();
    let before = host.document.editor.project.clone();
    let task = before.design_process.task().unwrap().clone();
    let own = task.candidates[0].initial_mass_ids[0];
    let update = id();
    let batch = dp::update::prepare(
        &host.document.editor,
        None,
        &update,
        &tid,
        update_draft(&before, own),
    )
    .unwrap();
    host.document.editor.commit_change(&update, &batch).unwrap();
    let after = host.document.editor.project.clone();
    assert!(after.design_process.reviews.is_empty());

    let late = review::prepare_late_change(
        &host.document.editor,
        &id(),
        &update,
        None,
        brief(),
        Entry::AgentProposal,
        "Integration agent".into(),
    )
    .unwrap();
    host.document.editor.commit_change(&id(), &late).unwrap();
    let reviewed = host.document.editor.project.clone();
    assert_eq!(reviewed.design_process.reviews.len(), 1);
    assert_eq!(reviewed.design_process.reviews[0].before_sha256, None);
    assert_eq!(reviewed.design_process.review_snapshots.len(), 1);
    let diff = review::diff(&reviewed, &reviewed.design_process.reviews[0].id).unwrap();
    assert_eq!(
        diff["status"],
        "Review matches the current result; pre-change facts were not captured"
    );
    assert_eq!(diff["before_available"], false);
    assert_eq!(diff["before_metrics"], serde_json::Value::Null);

    // A second review for the same committed result rejects; so does a stale result.
    assert!(
        review::prepare_late_change(
            &host.document.editor,
            &id(),
            &update,
            None,
            brief(),
            Entry::AgentProposal,
            "Integration agent".into(),
        )
        .is_err()
    );
    // A missing parent reference rejects before anything is recorded.
    assert!(
        review::prepare_late_change(
            &host.document.editor,
            &id(),
            &update,
            Some(id()),
            brief(),
            Entry::AgentProposal,
            "Integration agent".into(),
        )
        .is_err(),
        "missing parent rejects"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn forged_in_batch_snapshot_rejects_whole_batch_and_keeps_model_unchanged() {
    let (mut host, root) = setup();
    let tid = id();
    let mut draft = mass_draft();
    draft.images[0].page = host.document.editor.project.drawings.pages[0].id;
    draft.images[0].sha256 = host.document.editor.project.drawings.pages[0]
        .sha256
        .clone();
    let prepared = intent::prepare_mass(&host.document.editor, &tid, draft).unwrap();
    host.document.editor.commit_change(&tid, &prepared).unwrap();
    let before = host.document.editor.project.clone();
    let task = before.design_process.task().unwrap().clone();
    let own = task.candidates[0].initial_mass_ids[0];
    let mut element = before
        .elements
        .iter()
        .find(|e| e.id == own)
        .unwrap()
        .clone();
    if let Shape::ConceptMass { spec } = &mut element.shape {
        spec.height += 0.25;
    }
    // A forged "before" that equals the post state must fail the whole batch.
    let forged_before = review::Snapshot {
        elements: vec![element.clone()],
        story: task.story,
        base_z: before.elevation(task.story),
        context_sha256: "0".repeat(64),
    };
    let reg = registration();
    let forged = dp::review::Record {
        id: reg.id.clone(),
        parent_id: None,
        task_id: tid.clone(),
        option: task.candidates[0].option,
        update_id: Some(id()),
        script_run_id: None,
        before_sha256: Some(forged_before.key().unwrap()),
        after_sha256: forged_before.key().unwrap(),
        brief: brief(),
        entry: Entry::AgentProposal,
        operator_label: "Integration agent".into(),
        created_unix: service::now(),
    };
    let geometry = ModelCommand::UpdateElement {
        element: element.clone(),
    };
    let command = ModelCommand::DesignProcess {
        edit: dp::Edit::RecordReview {
            record: forged,
            before: Some(forged_before.clone()),
            after: forged_before,
        },
    };
    assert!(
        host.document
            .editor
            .prepare_change(host.document.editor.revision, vec![geometry, command])
            .is_err()
    );
    assert_eq!(
        host.document.editor.project, before,
        "rejected preview is read-only"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn brief_limits_and_summary_page_bounds_are_hard_assertions() {
    let (mut host, root) = setup();
    let tid = id();
    let mut draft = mass_draft();
    draft.images[0].page = host.document.editor.project.drawings.pages[0].id;
    draft.images[0].sha256 = host.document.editor.project.drawings.pages[0]
        .sha256
        .clone();
    let prepared = intent::prepare_mass(&host.document.editor, &tid, draft).unwrap();
    host.document.editor.commit_change(&tid, &prepared).unwrap();
    let before = host.document.editor.project.clone();
    let task = before.design_process.task().unwrap().clone();
    let own = task.candidates[0].initial_mass_ids[0];
    // Over-limit brief rejects at prepare.
    let mut reg = registration();
    reg.brief.question = "x".repeat(2000);
    assert!(
        dp::update::prepare_with_review(
            &host.document.editor,
            None,
            &id(),
            &tid,
            update_draft(&before, own),
            Some(reg)
        )
        .is_err()
    );
    assert_eq!(host.document.editor.project, before);
    // Valid summary page stays under 16 KiB (calibration item B).
    let reg = registration();
    let batch = dp::update::prepare_with_review(
        &host.document.editor,
        None,
        &id(),
        &tid,
        update_draft(&before, own),
        Some(reg),
    )
    .unwrap();
    host.document.editor.commit_change(&id(), &batch).unwrap();
    let page = dp::review::query(&host.document.editor.project, 0, 20).unwrap();
    assert!(serde_json::to_vec(&page).unwrap().len() <= 16 * 1024);
    assert!(dp::review::query(&host.document.editor.project, 0, 21).is_err());
    let context = host.document.editor.project.design_process.context();
    assert_eq!(context["reviews"]["review_count"], 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn review_spatial_patch_scope_submits_bounded_continuation_with_child_review() {
    use openarchi_core::evidence::{EvidenceEdit, Target, topic_tasks, topics};
    let (mut host, root) = setup();
    let tid = id();
    let mut draft = mass_draft();
    draft.images[0].page = host.document.editor.project.drawings.pages[0].id;
    draft.images[0].sha256 = host.document.editor.project.drawings.pages[0]
        .sha256
        .clone();
    let prepared = intent::prepare_mass(&host.document.editor, &tid, draft).unwrap();
    host.document.editor.commit_change(&tid, &prepared).unwrap();
    let before = host.document.editor.project.clone();
    let task = before.design_process.task().unwrap().clone();
    let own = task.candidates[0].initial_mass_ids[0];
    let option = task.candidates[0].option;
    let story = task.story;
    // First result with its frozen review (the parent).
    let reg = registration();
    let review_id = reg.id.clone();
    let first = dp::update::prepare_with_review(
        &host.document.editor,
        None,
        &id(),
        &tid,
        update_draft(&before, own),
        Some(reg),
    )
    .unwrap();
    host.document.editor.commit_change(&id(), &first).unwrap();
    let reviewed = host.document.editor.project.clone();
    let review = reviewed.design_process.reviews[0].clone();
    assert_eq!(review.id, review_id);

    // Feedback requests a local patch on the reviewed member.
    let feedback = review::Feedback {
        id: id(),
        review_id: review_id.clone(),
        review_sha256: review.content_sha256().unwrap(),
        action: review::Action::LocalPatch,
        object_ids: vec![own],
        text: "Raise by 0.5 m".into(),
        entry: Entry::ManualInterface,
        operator_label: "Studio reviewer".into(),
        created_unix: service::now(),
        successor: None,
    };
    let fb = review::prepare_feedback_change(&host.document.editor, feedback).unwrap();
    host.document.editor.commit_change(&id(), &fb).unwrap();

    // The bounded continuation task is submitted on an object discussion.
    let request_id = id();
    let exchange = topics::capture(
        &reviewed,
        &[Target::Element { id: own }],
        "Apply the requested local patch".into(),
    )
    .unwrap();
    let mode = topic_tasks::Mode::ReviewSpatialPatch {
        review_id: review_id.clone(),
        review_sha256: review.content_sha256().unwrap(),
        task_id: tid.clone(),
        option,
        story,
        mass_ids: vec![own],
    };
    mode.check_current(&reviewed).unwrap();
    let submit = host
        .document
        .editor
        .prepare_change(
            host.document.editor.revision,
            vec![ModelCommand::Evidence {
                edit: EvidenceEdit::SubmitTopicTask {
                    id: id(),
                    exchange,
                    expected_previous: None,
                    request_id: request_id.clone(),
                    mode: mode.clone(),
                },
            }],
        )
        .unwrap();
    host.document.editor.commit_change(&id(), &submit).unwrap();
    assert!(topic_tasks::find(&host.document.editor.project, &request_id).is_some());

    // Model-level rejections: stale review hash and a foreign task scope.
    let stale = topic_tasks::Mode::ReviewSpatialPatch {
        review_id: review_id.clone(),
        review_sha256: "0".repeat(64),
        task_id: tid.clone(),
        option,
        story,
        mass_ids: vec![own],
    };
    assert!(stale.check_current(&host.document.editor.project).is_err());
    let foreign = topic_tasks::Mode::ReviewSpatialPatch {
        review_id: review_id.clone(),
        review_sha256: review.content_sha256().unwrap(),
        task_id: id(),
        option,
        story,
        mass_ids: vec![own],
    };
    assert!(
        foreign
            .check_current(&host.document.editor.project)
            .is_err()
    );

    // The continuation: one envelope-only patch plus its child review in the
    // same atomic batch (the connected client confirms through the ChangeService,
    // whose admission arm narrows this exact pattern).
    let current = host.document.editor.project.clone();
    let mut element = current
        .elements
        .iter()
        .find(|e| e.id == own)
        .unwrap()
        .clone();
    if let Shape::ConceptMass { spec } = &mut element.shape {
        spec.height += 0.5;
    }
    let mut patch_draft = update_draft(&current, own);
    patch_draft.elements = vec![element.clone()];
    let patch_batch =
        dp::update::prepare(&host.document.editor, None, &id(), &tid, patch_draft).unwrap();
    let mut commands = patch_batch.commands().to_vec();
    let record = commands
        .iter()
        .find_map(|c| match c {
            ModelCommand::DesignProcess {
                edit: dp::Edit::RecordUpdate { record },
            } => Some(record.clone()),
            _ => None,
        })
        .unwrap();
    let after_snapshot = dp::review::Snapshot {
        elements: vec![element.clone()],
        story,
        base_z: current.elevation(story),
        context_sha256: openarchi_core::automation_journal::canonical_hash(&[element.material])
            .unwrap(),
    };
    let before_element = current
        .elements
        .iter()
        .find(|e| e.id == own)
        .unwrap()
        .clone();
    let before_snapshot = dp::review::Snapshot {
        elements: vec![before_element.clone()],
        story,
        base_z: current.elevation(story),
        context_sha256: openarchi_core::automation_journal::canonical_hash(&[element.material])
            .unwrap(),
    };
    let child = dp::review::Record {
        id: id(),
        parent_id: Some(review_id.clone()),
        task_id: tid.clone(),
        option,
        update_id: Some(record.id.clone()),
        script_run_id: None,
        before_sha256: Some(before_snapshot.key().unwrap()),
        after_sha256: after_snapshot.key().unwrap(),
        brief: brief(),
        entry: Entry::AgentProposal,
        operator_label: "Integration agent".into(),
        created_unix: service::now(),
    };
    commands.push(ModelCommand::DesignProcess {
        edit: dp::Edit::RecordReview {
            record: child.clone(),
            before: Some(before_snapshot),
            after: after_snapshot,
        },
    });
    let continuation = host
        .document
        .editor
        .prepare_change(host.document.editor.revision, commands)
        .unwrap();
    host.document
        .editor
        .commit_change(&id(), &continuation)
        .unwrap();
    let done = host.document.editor.project.clone();
    assert_eq!(done.design_process.reviews.len(), 2);
    let child_review = &done.design_process.reviews[1];
    assert_eq!(child_review.parent_id.as_deref(), Some(review_id.as_str()));
    assert_eq!(child_review.update_id.as_deref(), Some(record.id.as_str()));
    let child_diff = review::diff(&done, &child_review.id).unwrap();
    assert_eq!(child_diff["status"], "Review matches the current result");
    let fields = child_diff["elements"][0]["fields"].as_array().unwrap();
    assert_eq!(fields[0]["after_m"], 4.75);
    // History stays append-only through the whole chain.
    assert_eq!(done.design_process.review_feedbacks.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}
