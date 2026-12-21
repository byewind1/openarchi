use openarchi_core::{
    cad_reference as cad,
    model::{Point, Project},
    storage,
    trace::{TraceReference, TraceState},
    trace_document::{TraceSettings, TraceView},
};
use std::path::PathBuf;

fn fixture() -> (PathBuf, Project, u64, u64) {
    let root = std::env::temp_dir().join(format!(
        "oa-cad-model-sync-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("survey.dxf");
    std::fs::write(&path, "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nRoad\n10\n50000\n20\n70000\n11\n50006\n21\n70000\n0\nENDSEC\n0\nEOF\n").unwrap();
    let source = cad::prepare(&path, None, &root.join("cache")).unwrap();
    let transform = cad::Transform {
        anchor: [50000., 70000.],
        metres_per_unit: 0.5,
        xy: Point::new(54500., 50500.),
        angle: 17.,
        elevation: 2.4,
    };
    let (doc, a, _) = cad::attach(
        &Default::default(),
        source.clone(),
        None,
        transform.clone(),
        true,
    )
    .unwrap();
    let (mut doc, b, _) = cad::attach(
        &doc,
        source,
        None,
        cad::Transform {
            xy: Point::new(54540., 50560.),
            ..transform
        },
        true,
    )
    .unwrap();
    doc.cad_underlays[0].show_3d = true;
    let project = Project {
        drawings: doc,
        ..Default::default()
    };
    (root, project, a, b)
}
fn select(p: &mut Project, worksheet: u64) {
    let state = TraceState {
        enabled: true,
        reference: TraceReference::Worksheet(worksheet),
        source_identity: Some(openarchi_core::trace_document::TraceSourceIdentity::Worksheet),
        pivot: Some(Point::new(54502., 50501.)),
        ..Default::default()
    };
    p.trace
        .set(TraceView::FloorPlan, TraceSettings::capture(&state), 0, 0)
        .unwrap();
}

#[test]
fn model_trace_replaces_legacy_source_and_never_falls_back_when_off_or_missing() {
    let (root, mut p, a, b) = fixture();
    assert_eq!(cad::model_display::references(&p)[0].underlay.worksheet, a);
    select(&mut p, b);
    let references = cad::model_display::references(&p);
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].underlay.worksheet, b);
    assert!(
        !references[0].underlay.show_3d,
        "shared Trace does not rewrite legacy source flags"
    );
    for mode in 0..4 {
        let mut q = p.clone();
        let s = &mut q.trace.windows[0].settings;
        match mode {
            0 => s.enabled = false,
            1 => s.reference_opacity = 0,
            2 => s.visibility.drawings = false,
            _ => s.reference = TraceReference::Worksheet(u64::MAX),
        }
        assert!(
            cad::model_display::references(&q).is_empty(),
            "mode {mode} must not show the unrelated old source"
        );
    }
    p.drawings.cad_underlays[1].visible = false;
    assert!(cad::model_display::references(&p).is_empty());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_trace_clipping_and_alignment_match_plan_transform_at_survey_coordinates() {
    let (root, mut p, a, _) = fixture();
    select(&mut p, a);
    p.drawings.cad_underlays[0].frame = Some(openarchi_core::cad_frame::CadFrame::rectangle([
        50001., 69999., 50005., 70001.,
    ]));
    let s = &mut p.trace.windows[0].settings;
    s.offset = Point::new(7.25, -3.5);
    s.rotation_deg = 33.;
    let trace = s.runtime();
    let pivot = s.pivot.unwrap();
    let before = p.clone();
    let display = cad::model_display::references(&p);
    let r = &display[0];
    let data = p.drawings.cad_sources[0].data.as_ref().unwrap();
    let segments: Vec<_> = r.underlay.model_segments_at(data, &r.transform).collect();
    assert_eq!(segments.len(), 1);
    for (got, native) in segments[0].iter().zip([[50001., 70000.], [50005., 70000.]]) {
        let expected = trace.transform(r.underlay.transform.world(native), pivot);
        assert!((got.x - expected.x).abs() < 1e-8 && (got.y - expected.y).abs() < 1e-8);
        assert_eq!(got.z, 2.4);
    }
    assert_eq!(
        p, before,
        "derived 3D projection must leave geometry and placements unchanged"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_trace_cache_inputs_ignore_viewport_and_other_window_state_but_track_display() {
    let (root, mut p, a, b) = fixture();
    select(&mut p, a);
    let key = |p: &Project| serde_json::to_vec(&cad::model_display::references(p)).unwrap();
    let before = key(&p);
    p.trace.viewport = Some(openarchi_core::trace_document::TraceViewport {
        center: Point::new(1., 2.),
        scale: 932.,
    });
    p.trace.active_view = TraceView::Worksheet(b);
    p.plan_options.orientation_degrees = 61.;
    let settings = p.trace.windows[0].settings.clone();
    p.trace
        .set(TraceView::Worksheet(b), settings, 1, 0)
        .unwrap();
    assert_eq!(key(&p), before);
    p.trace.windows[0].settings.offset.x = 10.;
    assert_ne!(key(&p), before);
    p.trace.windows[0].settings.offset.x = 0.;
    p.trace.windows[0].settings.reference_color = Some([255, 0, 0]);
    assert_ne!(key(&p), before);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn model_trace_save_and_reopen_keep_shared_source_without_rewriting_placements() {
    let (root, mut p, a, b) = fixture();
    select(&mut p, b);
    let flags = p
        .drawings
        .cad_underlays
        .iter()
        .map(|u| (u.id, u.show_3d, u.show_plan, u.transform.clone()))
        .collect::<Vec<_>>();
    p.trace.windows[0].settings.offset = Point::new(2., 3.);
    let before = serde_json::to_vec(&cad::model_display::references(&p)).unwrap();
    storage::save(&p, &root.join("saved.json")).unwrap();
    let reopened = storage::load(&root.join("saved.json")).unwrap();
    assert_eq!(
        serde_json::to_vec(&cad::model_display::references(&reopened)).unwrap(),
        before
    );
    assert_eq!(
        reopened
            .drawings
            .cad_underlays
            .iter()
            .map(|u| (u.id, u.show_3d, u.show_plan, u.transform.clone()))
            .collect::<Vec<_>>(),
        flags
    );
    assert_eq!(reopened.drawings.cad_underlays[0].worksheet, a);
    assert_eq!(reopened.elements, p.elements);
    std::fs::remove_dir_all(root).unwrap();
}
