//! D2-S3 acceptance: architectural frozen reviews, precise diff, overlay
//! rendering, bounded patch scope, v60 storage and 16 KiB paging.
mod common;
use openarchi_core::{
    command::ModelCommand,
    design_process::{self as dp, Entry, review, service},
    editor::Editor,
    evidence::topic_tasks::Mode,
    model::{Material, ModelAdapter, Point, Project, Shape},
    storage,
};
use serde_json::Value;

fn id() -> String {
    storage::new_document_identity()
}

fn brief() -> review::Brief {
    review::Brief {
        question: "Does the revised wall and slab keep the pavilion proportion?".into(),
        strategy: "Raise one wall, thicken one slab, replace one column with a wall".into(),
        expected_effect: "One added, one removed and two modified members".into(),
        tradeoffs: "More enclosure, slightly more material".into(),
        pending: vec!["Structural adequacy remains unknown".into()],
        ask: "Keep this version or defer?".into(),
    }
}

fn wall(x: f64, y: f64, height: f64) -> Shape {
    Shape::Wall {
        start: Point::new(x, y),
        end: Point::new(x + 6., y),
        thickness: 0.2,
        height,
    }
}

fn setup() -> (Project, u64, u64, u64, u64) {
    let mut p = Project::default();
    let wall_id = p.add(0, Material::Concrete, wall(0., 0., 3.0));
    let slab_id = p.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-0.2, -0.2),
            max: Point::new(6.2, 5.2),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    let column_id = p.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(5., 4.),
            section: openarchi_core::column::ColumnSection::Circular { diameter: 0.4 },
            height: 3.0,
            bottom_offset: 0.,
            axis_rotation: 0.,
            inclination: None,
            plan: Default::default(),
        },
    );
    let keep_id = p.add(0, Material::Concrete, wall(0., 4., 3.0));
    (p, wall_id, slab_id, column_id, keep_id)
}

fn row(diff: &Value, element: u64) -> Value {
    diff["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["element"] == serde_json::json!(element))
        .unwrap()
        .clone()
}

#[test]
fn architectural_review_diff_overlay_bounded_patch_and_v60_roundtrip() {
    let (before, wall_id, slab_id, column_id, keep_id) = setup();
    let mut after = before.clone();
    let wall_after = {
        let mut element = before
            .elements
            .iter()
            .find(|e| e.id == wall_id)
            .unwrap()
            .clone();
        element.shape = wall(0., 0., 3.6);
        element
    };
    let slab_after = {
        let mut element = before
            .elements
            .iter()
            .find(|e| e.id == slab_id)
            .unwrap()
            .clone();
        if let Shape::Slab { thickness, .. } = &mut element.shape {
            *thickness = 0.3;
        }
        element
    };
    after
        .elements
        .iter_mut()
        .find(|e| e.id == wall_id)
        .unwrap()
        .shape = wall_after.shape.clone();
    after
        .elements
        .iter_mut()
        .find(|e| e.id == slab_id)
        .unwrap()
        .shape = slab_after.shape.clone();
    after.elements.retain(|e| e.id != column_id);
    let new_wall_id = after.add(0, Material::Concrete, wall(0., 8., 3.0));
    let new_wall = after
        .elements
        .iter()
        .find(|e| e.id == new_wall_id)
        .unwrap()
        .clone();

    let before_ids = vec![wall_id, slab_id, column_id, keep_id];
    let after_ids = vec![wall_id, slab_id, keep_id, new_wall_id];
    let before_snapshot =
        review::capture_elements_snapshot(&before, 0, before.elevation(0), &before_ids).unwrap();
    let after_snapshot =
        review::capture_elements_snapshot(&after, 0, after.elevation(0), &after_ids).unwrap();
    assert_eq!(before_snapshot.elements.len(), 4);
    assert_eq!(after_snapshot.elements.len(), 4);
    assert!(review::snapshot_has_architecture(&after_snapshot));

    let review_id = id();
    let script_run_id = "d".repeat(64);
    let record = review::Record {
        id: review_id.clone(),
        parent_id: None,
        task_id: "c".repeat(64),
        option: 0,
        update_id: None,
        script_run_id: Some(script_run_id.clone()),
        before_sha256: Some(before_snapshot.key().unwrap()),
        after_sha256: after_snapshot.key().unwrap(),
        brief: brief(),
        entry: Entry::AgentProposal,
        operator_label: "Integration agent".into(),
        created_unix: service::now(),
    };
    let mut editor = Editor::new(before.clone());
    let prepared = editor
        .prepare_change(
            editor.revision,
            vec![
                ModelCommand::UpdateElement {
                    element: wall_after,
                },
                ModelCommand::UpdateElement {
                    element: slab_after,
                },
                ModelCommand::RemoveElements {
                    ids: vec![column_id],
                },
                ModelCommand::AddElement { element: new_wall },
                ModelCommand::DesignProcess {
                    edit: dp::Edit::RecordReview {
                        record,
                        before: Some(before_snapshot.clone()),
                        after: after_snapshot.clone(),
                    },
                },
            ],
        )
        .unwrap();
    editor.commit_change(&id(), &prepared).unwrap();
    assert_eq!(editor.project.elements, after.elements);
    assert_eq!(editor.project.next_id, after.next_id);
    let done = editor.project.clone();
    let stored = done.design_process.reviews[0].clone();
    assert_eq!(
        stored.script_run_id.as_deref(),
        Some(script_run_id.as_str())
    );
    assert_eq!(stored.update_id, None);

    // Precise classification and real field changes.
    let diff = review::diff(&done, &review_id).unwrap();
    assert_eq!(diff["script_run_id"], serde_json::json!(script_run_id));
    assert_eq!(diff["summary"]["added"], 1);
    assert_eq!(diff["summary"]["removed"], 1);
    assert_eq!(diff["summary"]["modified"], 2);
    assert_eq!(diff["summary"]["unchanged"], 1);
    assert_eq!(row(&diff, keep_id)["change"], "unchanged");
    assert_eq!(row(&diff, new_wall_id)["change"], "added");
    assert_eq!(row(&diff, column_id)["change"], "removed");
    let wall_row = row(&diff, wall_id);
    assert_eq!(wall_row["kind"], "Wall");
    assert_eq!(wall_row["change"], "modified");
    let wall_fields = wall_row["fields"].as_array().unwrap();
    assert!(
        wall_fields
            .iter()
            .any(|f| { f["field"] == "height" && f["before_m"] == 3.0 && f["after_m"] == 3.6 })
    );
    let slab_field = row(&diff, slab_id)["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["field"] == "thickness")
        .cloned()
        .unwrap();
    assert_eq!(slab_field["before_m"], 0.2);
    assert_eq!(slab_field["after_m"], 0.3);

    // Plan picking works for architectural footprints and excludes far points.
    assert_eq!(
        review::hit_test_elements(&after_snapshot.elements, Point::new(3., 0.), 0.2),
        Some(wall_id)
    );
    assert_eq!(
        review::hit_test_elements(&after_snapshot.elements, Point::new(50., 50.), 0.2),
        None
    );
    assert_eq!(
        review::snapshot_counts(Some(&before_snapshot), &after_snapshot),
        (1, 2, 1, 1)
    );

    // Bounded patch scope accepts reviewed members and rejects drift/foreign ids.
    let mode = Mode::ReviewElementPatch {
        review_id: review_id.clone(),
        review_sha256: stored.content_sha256().unwrap(),
        object_ids: vec![wall_id],
        allowed_fields: vec!["height".into(), "thickness".into()],
    };
    assert_eq!(mode.check_current(&done).unwrap(), vec![wall_id]);
    let foreign = Mode::ReviewElementPatch {
        review_id: review_id.clone(),
        review_sha256: stored.content_sha256().unwrap(),
        object_ids: vec![column_id],
        allowed_fields: vec!["height".into()],
    };
    assert!(foreign.check_current(&done).is_err());
    let mut drifted = done.clone();
    if let Shape::Wall { height, .. } = &mut drifted
        .elements
        .iter_mut()
        .find(|e| e.id == wall_id)
        .unwrap()
        .shape
    {
        *height = 4.2;
    }
    assert!(mode.check_current(&drifted).is_err());

    // Frozen facts never drift with the live model.
    let manual = ModelCommand::UpdateElement {
        element: {
            let mut element = done
                .elements
                .iter()
                .find(|e| e.id == wall_id)
                .unwrap()
                .clone();
            element.shape = wall(0., 0., 4.2);
            element
        },
    };
    editor.apply(manual).unwrap();
    let drifted_diff = review::diff(&editor.project, &review_id).unwrap();
    assert_eq!(
        drifted_diff["status"],
        "Reviewed script result changed or is missing"
    );
    assert_eq!(
        row(&drifted_diff, wall_id)["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["field"] == "height")
            .unwrap()["after_m"],
        3.6
    );
    editor.undo();
    assert_eq!(
        review::diff(&editor.project, &review_id).unwrap()["status"],
        "Review matches the current script result"
    );

    // Feedback binds a selected frozen member and becomes the latest decision.
    let feedback = review::Feedback {
        id: id(),
        review_id: review_id.clone(),
        review_sha256: stored.content_sha256().unwrap(),
        action: review::Action::LocalPatch,
        object_ids: vec![wall_id],
        text: "Raise only if the courtyard keeps 1:1".into(),
        entry: Entry::ManualInterface,
        operator_label: "Studio reviewer".into(),
        created_unix: service::now(),
        successor: None,
    };
    let prepared = review::prepare_feedback_change(&editor, feedback).unwrap();
    editor.commit_change(&id(), &prepared).unwrap();
    assert_eq!(
        editor
            .project
            .design_process
            .review_feedbacks
            .last()
            .unwrap()
            .action,
        review::Action::LocalPatch
    );

    // 16 KiB summary paging and script provenance.
    let page = review::query(&editor.project, 0, 20).unwrap();
    assert!(serde_json::to_vec(&page).unwrap().len() <= 16 * 1024);
    assert_eq!(
        page["reviews"][0]["script_run_id"],
        serde_json::json!(script_run_id)
    );

    // Overlay SVG/PNG evidence with the required colors and Chinese legend.
    let svg = review::overlay_svg(&editor.project, &review_id).unwrap();
    for token in [
        "rgb(46,160,67)",
        "rgb(218,54,51)",
        "rgb(210,130,20)",
        "rgb(155,158,152)",
        "新增",
        "移除",
        "修改（旧轮廓）",
        "修改（新轮廓）",
        "未变",
    ] {
        assert!(svg.contains(token), "overlay SVG missing {token}");
    }
    let out = common::repo_root().join("target/d2-s3-acceptance");
    std::fs::create_dir_all(&out).unwrap();
    let png = review::overlay_png(&editor.project, &review_id, 1200).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    std::fs::write(out.join("overlay-diff.png"), &png).unwrap();

    // Version 60 storage round-trip and strict rejection of a v59 downgrade.
    let bytes = storage::JsonAdapter.export(&editor.project).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema_version"], 60);
    assert_eq!(storage::JsonAdapter.import(&bytes).unwrap(), editor.project);
    let mut downgraded = value.clone();
    downgraded["schema_version"] = serde_json::json!(59);
    assert!(
        storage::JsonAdapter
            .import(&serde_json::to_vec(&downgraded).unwrap())
            .is_err()
    );
}
