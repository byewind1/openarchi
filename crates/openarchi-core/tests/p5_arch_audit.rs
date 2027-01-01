//! P5-B: architectural-profile geometry audit.
//!
//! The tests pin both sides of every new rule: an exact triggering geometry
//! and an anti-false-positive boundary (large cantilever, face-touching
//! column, smooth landing, joined L/T walls, touching beam/curtain, protected
//! roof edge with a 1.2 m ramp opening).

mod common;
use openarchi_core::{
    automation::Target,
    column::ColumnSection,
    curtain_wall::CurtainWallSpec,
    model::{Material, ModelAdapter, Point, Project, Shape, SlabContour},
    model_audit::{self, AuditProfile, Request},
    ramp::RampSpec,
};
use serde_json::{Value, json};
use std::path::PathBuf;

fn repo() -> PathBuf {
    common::repo_root()
}

fn request(profile: Option<AuditProfile>) -> Request {
    Request {
        target: Target {
            instance_id: "p5-test".into(),
            project_id: "b".repeat(64),
            document_session_id: 1,
        },
        expected_revision: 0,
        story: None,
        max_findings: None,
        highlight_findings: false,
        profile,
    }
}

fn run(project: &Project, profile: Option<AuditProfile>) -> Value {
    model_audit::audit(project, &request(profile)).expect("audit request")
}

fn findings_for<'a>(report: &'a Value, code: &str) -> Vec<&'a Value> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["code"] == code)
        .collect()
}

fn assert_fix_hints(report: &Value) {
    for finding in report["findings"].as_array().unwrap() {
        let hint = finding["fix_hint"].as_str().unwrap_or_default();
        assert!(!hint.trim().is_empty(), "missing fix_hint in {finding}");
        assert!(
            hint.chars().any(|ch| ch.is_ascii_digit()),
            "fix_hint must carry a quantitative suggestion: {finding}"
        );
    }
}

fn write_sample(name: &str, report: &Value) {
    let dir = repo().join("target/p5-b-acceptance/samples");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), serde_json::to_vec_pretty(report).unwrap()).unwrap();
}

fn wall(
    project: &mut Project,
    story: u32,
    start: (f64, f64),
    end: (f64, f64),
    thickness: f64,
    height: f64,
) -> u64 {
    project.add(
        story,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            thickness,
            height,
        },
    )
}

fn beam(
    project: &mut Project,
    story: u32,
    start: (f64, f64),
    end: (f64, f64),
    width: f64,
    height: f64,
    top_offset: f64,
) -> u64 {
    project.add(
        story,
        Material::Timber,
        Shape::Beam {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            width,
            height,
            top_offset,
            slant_angle: 0.0,
            arc: None,
        },
    )
}

fn column_rect(
    project: &mut Project,
    story: u32,
    x: f64,
    y: f64,
    width: f64,
    depth: f64,
    height: f64,
) -> u64 {
    project.add(
        story,
        Material::Concrete,
        Shape::Column {
            center: Point::new(x, y),
            section: ColumnSection::Rectangular { width, depth },
            height,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    )
}

fn ramp(
    project: &mut Project,
    story: u32,
    start: (f64, f64),
    end: (f64, f64),
    width: f64,
    bottom_offset: f64,
    total_rise: f64,
) -> u64 {
    project.add(
        story,
        Material::WhitePlaster,
        Shape::Ramp {
            spec: RampSpec {
                start: Point::new(start.0, start.1),
                end: Point::new(end.0, end.1),
                width,
                bottom_offset,
                total_rise,
                slab_thickness: 0.18,
                side_wall_height: 0.0,
                side_wall_thickness: 0.1,
                ..Default::default()
            },
        },
    )
}

fn slab(
    project: &mut Project,
    story: u32,
    min: (f64, f64),
    max: (f64, f64),
    thickness: f64,
) -> u64 {
    project.add(
        story,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(min.0, min.1),
            max: Point::new(max.0, max.1),
            thickness,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    )
}

#[test]
fn beam_protrusion_positive_and_cantilever_centerline_negative() {
    let mut project = Project::default();
    let exterior = wall(&mut project, 0, (0.0, 0.0), (0.0, 4.0), 0.2, 3.0);
    let sticking = beam(&mut project, 0, (1.0, 2.0), (-0.18, 2.0), 0.2, 0.3, 2.0);
    let report = run(&project, None);
    write_sample("beam-protrusion-positive.json", &report);
    let findings = findings_for(&report, "BEAM_PROTRUDES_WALL");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["severity"], "error");
    assert_eq!(findings[0]["element_ids"], json!([sticking, exterior]));
    assert!((findings[0]["measured_value"].as_f64().unwrap() - 0.08).abs() < 0.01);
    assert_fix_hints(&report);

    // 0.60 m beyond the outer face is a deliberate cantilever, not an error.
    let mut cantilever = Project::default();
    wall(&mut cantilever, 0, (0.0, 0.0), (0.0, 4.0), 0.2, 3.0);
    beam(&mut cantilever, 0, (1.0, 2.0), (-0.70, 2.0), 0.2, 0.3, 2.0);
    let report = run(&cantilever, None);
    write_sample("beam-cantilever-0p60-negative.json", &report);
    assert!(
        findings_for(&report, "BEAM_PROTRUDES_WALL").is_empty(),
        "{report}"
    );

    // A beam ending exactly at the wall centreline is a legitimate support node.
    let mut centered = Project::default();
    wall(&mut centered, 0, (0.0, 0.0), (0.0, 4.0), 0.2, 3.0);
    beam(&mut centered, 0, (2.0, 2.0), (0.0, 2.0), 0.2, 0.3, 2.0);
    let report = run(&centered, None);
    write_sample("beam-centerline-stop-negative.json", &report);
    assert!(
        findings_for(&report, "BEAM_PROTRUDES_WALL").is_empty(),
        "{report}"
    );
}

#[test]
fn beam_through_slab_positive_and_top_contact_negative() {
    let mut project = Project::default();
    let upper = slab(&mut project, 1, (0.0, 0.0), (4.0, 4.0), 0.2);
    let piercing = beam(&mut project, 0, (0.5, 2.0), (3.5, 2.0), 0.2, 0.3, 3.3);
    perimeter_parapet(&mut project, (4.0, 4.0));
    let report = run(&project, None);
    write_sample("beam-slab-pierce-positive.json", &report);
    let findings = findings_for(&report, "BEAM_PROTRUDES_WALL");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["element_ids"], json!([piercing, upper]));
    assert!((findings[0]["measured_value"].as_f64().unwrap() - 0.10).abs() < 0.01);

    // Beam top exactly at the slab top is a supported edge, not a penetration.
    let mut touching = Project::default();
    slab(&mut touching, 1, (0.0, 0.0), (4.0, 4.0), 0.2);
    perimeter_parapet(&mut touching, (4.0, 4.0));
    beam(&mut touching, 0, (0.5, 2.0), (3.5, 2.0), 0.2, 0.3, 3.2);
    let report = run(&touching, None);
    write_sample("beam-slab-top-contact-negative.json", &report);
    assert!(
        findings_for(&report, "BEAM_PROTRUDES_WALL").is_empty(),
        "{report}"
    );
}

#[test]
fn column_embedded_positive_and_face_touch_or_enclosed_negative() {
    let mut project = Project::default();
    wall(&mut project, 0, (0.0, 0.0), (6.0, 0.0), 0.2, 3.0);
    let column = column_rect(&mut project, 0, 3.0, 0.12, 0.4, 0.4, 3.0);
    let report = run(&project, None);
    write_sample("column-embedded-positive.json", &report);
    let findings = findings_for(&report, "COLUMN_EMBEDDED_IN_WALL");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["severity"], "warning");
    assert_eq!(findings[0]["element_ids"][0], json!(column));
    let ratio = findings[0]["measured_value"].as_f64().unwrap();
    assert!((0.05..=0.90).contains(&ratio), "{report}");
    assert_fix_hints(&report);

    // 10 mm clear of the face: zero solid overlap, zero warning.
    let mut face = Project::default();
    wall(&mut face, 0, (0.0, 0.0), (6.0, 0.0), 0.2, 3.0);
    column_rect(&mut face, 0, 3.0, 0.31, 0.4, 0.4, 3.0);
    let report = run(&face, None);
    write_sample("column-face-touch-negative.json", &report);
    assert!(
        findings_for(&report, "COLUMN_EMBEDDED_IN_WALL").is_empty(),
        "{report}"
    );

    // A fully enclosed construction column (ratio > 0.90) is allowed.
    let mut enclosed = Project::default();
    wall(&mut enclosed, 0, (0.0, 0.0), (6.0, 0.0), 0.6, 3.0);
    column_rect(&mut enclosed, 0, 3.0, 0.0, 0.2, 0.2, 3.0);
    let report = run(&enclosed, None);
    write_sample("column-full-enclosed-negative.json", &report);
    assert!(
        findings_for(&report, "COLUMN_EMBEDDED_IN_WALL").is_empty(),
        "{report}"
    );
}

#[test]
fn ramp_landing_step_positive_and_flat_transitions_negative() {
    let mut broken = Project::default();
    ramp(&mut broken, 0, (0.0, 0.0), (4.0, 0.0), 1.2, 0.0, 1.2);
    ramp(&mut broken, 0, (4.05, 0.0), (4.05, 2.5), 1.2, 1.12, 0.18);
    let report = run(&broken, None);
    write_sample("ramp-ramp-step-positive.json", &report);
    let findings = findings_for(&report, "RAMP_LANDING_STEP");
    assert!(!findings.is_empty(), "{report}");
    assert!(findings.iter().any(|finding| {
        finding["severity"] == "error" && finding["measured_value"].as_f64().unwrap() > 0.03
    }));
    assert_fix_hints(&report);

    // Matching walking tops: no ramp-to-ramp landing step.
    let mut smooth = Project::default();
    ramp(&mut smooth, 0, (0.0, 0.0), (4.0, 0.0), 1.2, 0.0, 1.2);
    ramp(&mut smooth, 0, (4.05, 0.0), (4.05, 2.5), 1.2, 1.02, 0.18);
    let report = run(&smooth, None);
    write_sample("ramp-ramp-smooth-negative.json", &report);
    assert!(
        findings_for(&report, "RAMP_LANDING_STEP").is_empty(),
        "{report}"
    );

    // Ramp endpoint on a slab whose top is 0.18 m below the ramp start top.
    let mut on_slab = Project::default();
    slab(&mut on_slab, 0, (0.0, 0.0), (4.0, 4.0), 0.2);
    ramp(&mut on_slab, 0, (1.0, 1.0), (5.0, 1.0), 1.2, 0.0, 0.5);
    let report = run(&on_slab, None);
    write_sample("ramp-slab-step-positive.json", &report);
    assert!(
        !findings_for(&report, "RAMP_LANDING_STEP").is_empty(),
        "{report}"
    );

    // Raise the slab finish to the walking top: flush landing, zero finding.
    let mut flush = Project::default();
    let slab_id = slab(&mut flush, 0, (0.0, 0.0), (4.0, 4.0), 0.2);
    let element = flush
        .elements
        .iter_mut()
        .find(|element| element.id == slab_id)
        .unwrap();
    element.slab_contour = Some(SlabContour {
        points: vec![
            Point::new(0.0, 0.0),
            Point::new(4.0, 0.0),
            Point::new(4.0, 4.0),
            Point::new(0.0, 4.0),
        ],
        elevation: 0.18,
        ..Default::default()
    });
    ramp(&mut flush, 0, (1.0, 1.0), (5.0, 1.0), 1.2, 0.0, 0.5);
    let report = run(&flush, None);
    write_sample("ramp-slab-flush-negative.json", &report);
    assert!(
        findings_for(&report, "RAMP_LANDING_STEP").is_empty(),
        "{report}"
    );
}

#[test]
fn wall_endpoint_gap_positive_and_joined_l_corner_negative() {
    let mut gap = Project::default();
    // This deliberate micro-gap is an as-built defect, not a wall join: put
    // the walls in the non-intersecting layer group so the join solver does
    // not auto-close the gap before the audit sees the derived solids.
    gap.layers.layers[0].group = 0;
    let first = wall(&mut gap, 0, (0.0, 0.0), (3.0, 0.0), 0.2, 3.0);
    let second = wall(&mut gap, 0, (3.18, -2.0), (3.18, 2.0), 0.2, 3.0);
    let report = run(&gap, None);
    write_sample("wall-endpoint-gap-positive.json", &report);
    let findings = findings_for(&report, "WALL_ENDPOINT_GAP");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["severity"], "warning");
    assert_eq!(findings[0]["element_ids"], json!([first, second]));
    assert!((findings[0]["measured_value"].as_f64().unwrap() - 0.08).abs() < 0.01);
    assert_fix_hints(&report);

    // Joined L corner: actual wall solids meet; no 5–12 cm air gap.
    let mut corner = Project::default();
    wall(&mut corner, 0, (0.0, 0.0), (3.0, 0.0), 0.2, 3.0);
    wall(&mut corner, 0, (3.0, 0.0), (3.0, 3.0), 0.2, 3.0);
    let report = run(&corner, None);
    write_sample("wall-l-corner-negative.json", &report);
    assert!(
        findings_for(&report, "WALL_ENDPOINT_GAP").is_empty(),
        "{report}"
    );

    // A 0.20 m doorway is an intentional opening (> 0.12 m), not a micro-gap.
    let mut doorway = Project::default();
    wall(&mut doorway, 0, (0.0, 0.0), (3.0, 0.0), 0.2, 3.0);
    wall(&mut doorway, 0, (3.20, 0.0), (6.20, 0.0), 0.2, 3.0);
    let report = run(&doorway, None);
    write_sample("wall-doorway-0p20-negative.json", &report);
    assert!(
        findings_for(&report, "WALL_ENDPOINT_GAP").is_empty(),
        "{report}"
    );

    // A column physically bridging the air gap suppresses the endpoint warning.
    let mut bridged = Project::default();
    bridged.layers.layers[0].group = 0;
    wall(&mut bridged, 0, (0.0, 0.0), (3.0, 0.0), 0.2, 3.0);
    wall(&mut bridged, 0, (3.18, -2.0), (3.18, 2.0), 0.2, 3.0);
    column_rect(&mut bridged, 0, 3.04, 0.0, 0.3, 0.3, 3.0);
    let report = run(&bridged, None);
    write_sample("wall-gap-bridged-by-column-negative.json", &report);
    assert!(
        findings_for(&report, "WALL_ENDPOINT_GAP").is_empty(),
        "{report}"
    );
}

#[test]
fn curtain_beam_clash_positive_and_head_sill_touch_negative() {
    let spec = CurtainWallSpec {
        start: Point::new(0.0, 0.0),
        end: Point::new(4.0, 0.0),
        height: 3.0,
        ..Default::default()
    };
    let mut clash = Project::default();
    let curtain = clash.add(
        0,
        Material::Glass,
        Shape::CurtainWall { spec: spec.clone() },
    );
    let crossing = beam(&mut clash, 0, (2.0, -1.0), (2.0, 1.0), 0.2, 0.3, 1.3);
    let report = run(&clash, None);
    write_sample("curtain-beam-clash-positive.json", &report);
    let findings = findings_for(&report, "CURTAIN_BEAM_Z_CLASH");
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["severity"], "error");
    assert_eq!(findings[0]["element_ids"], json!([curtain, crossing]));
    assert_fix_hints(&report);

    // Beam top exactly touches the curtain bottom (Z overlap = 0): allowed.
    let mut below = Project::default();
    below.add(
        0,
        Material::Glass,
        Shape::CurtainWall { spec: spec.clone() },
    );
    beam(&mut below, 0, (2.0, -1.0), (2.0, 1.0), 0.2, 0.3, 0.0);
    let report = run(&below, None);
    write_sample("curtain-beam-sill-touch-negative.json", &report);
    assert!(
        findings_for(&report, "CURTAIN_BEAM_Z_CLASH").is_empty(),
        "{report}"
    );

    // Beam underside exactly touches the curtain head: also allowed.
    let mut above = Project::default();
    above.add(0, Material::Glass, Shape::CurtainWall { spec });
    beam(&mut above, 0, (2.0, -1.0), (2.0, 1.0), 0.2, 0.3, 3.3);
    let report = run(&above, None);
    write_sample("curtain-beam-head-touch-negative.json", &report);
    assert!(
        findings_for(&report, "CURTAIN_BEAM_Z_CLASH").is_empty(),
        "{report}"
    );
}

fn protected_terrace_project() -> (Project, u64) {
    let mut project = Project::default();
    let slab_id = slab(&mut project, 1, (0.0, 0.0), (8.0, 4.0), 0.2);
    // Parapet walls at 0.10 m inside the slab edge, 1.0 m high, with a 1.2 m
    // ramp/stair opening in the south parapet (x 3.50..4.70).
    wall(&mut project, 1, (0.1, 0.1), (0.1, 3.9), 0.2, 1.0);
    wall(&mut project, 1, (0.1, 3.9), (7.9, 3.9), 0.2, 1.0);
    wall(&mut project, 1, (7.9, 3.9), (7.9, 0.1), 0.2, 1.0);
    wall(&mut project, 1, (7.9, 0.1), (4.7, 0.1), 0.2, 1.0);
    wall(&mut project, 1, (3.5, 0.1), (0.1, 0.1), 0.2, 1.0);
    (project, slab_id)
}

#[test]
fn roof_edge_unprotected_positive_and_guarded_1p2_gap_negative() {
    let mut open = Project::default();
    slab(&mut open, 1, (0.0, 0.0), (8.0, 4.0), 0.2);
    let report = run(&open, None);
    write_sample("roof-edge-open-positive.json", &report);
    let findings = findings_for(&report, "ROOF_EDGE_UNPROTECTED");
    assert!(!findings.is_empty(), "{report}");
    assert!(
        findings
            .iter()
            .all(|finding| finding["severity"] == "warning")
    );
    assert!(
        findings
            .iter()
            .any(|finding| { finding["measured_value"].as_f64().unwrap() > 3.0 })
    );
    assert_fix_hints(&report);

    let (protected, slab_id) = protected_terrace_project();
    let report = run(&protected, None);
    write_sample("roof-edge-guarded-negative.json", &report);
    assert!(
        findings_for(&report, "ROOF_EDGE_UNPROTECTED")
            .iter()
            .all(|finding| finding["element_ids"] != json!([slab_id])),
        "a 1.2 m ramp opening in an otherwise continuous parapet must not report: {report}"
    );
    assert!(
        report["summary"]["by_code"]
            .get("ROOF_EDGE_UNPROTECTED")
            .is_none(),
        "{report}"
    );
}

fn slab_with_hole(
    project: &mut Project,
    outer: ((f64, f64), (f64, f64)),
    hole: ((f64, f64), (f64, f64)),
) -> u64 {
    let slab_id = slab(project, 1, outer.0, outer.1, 0.2);
    let element = project
        .elements
        .iter_mut()
        .find(|element| element.id == slab_id)
        .unwrap();
    element.slab_contour = Some(SlabContour {
        points: vec![
            Point::new(outer.0.0, outer.0.1),
            Point::new(outer.1.0, outer.0.1),
            Point::new(outer.1.0, outer.1.1),
            Point::new(outer.0.0, outer.1.1),
        ],
        holes: vec![SlabContour {
            points: vec![
                Point::new(hole.0.0, hole.0.1),
                Point::new(hole.1.0, hole.0.1),
                Point::new(hole.1.0, hole.1.1),
                Point::new(hole.0.0, hole.1.1),
            ],
            ..Default::default()
        }],
        ..Default::default()
    });
    slab_id
}

fn perimeter_parapet(project: &mut Project, max: (f64, f64)) {
    wall(project, 1, (0.1, 0.1), (0.1, max.1 - 0.1), 0.2, 1.0);
    wall(
        project,
        1,
        (0.1, max.1 - 0.1),
        (max.0 - 0.1, max.1 - 0.1),
        0.2,
        1.0,
    );
    wall(
        project,
        1,
        (max.0 - 0.1, max.1 - 0.1),
        (max.0 - 0.1, 0.1),
        0.2,
        1.0,
    );
    wall(project, 1, (max.0 - 0.1, 0.1), (0.1, 0.1), 0.2, 1.0);
}

#[test]
fn roof_large_hole_edges_are_checked_and_small_hole_is_ignored() {
    let mut large = Project::default();
    let slab_id = slab_with_hole(
        &mut large,
        ((0.0, 0.0), (10.0, 10.0)),
        ((2.5, 2.5), (7.5, 7.5)),
    );
    perimeter_parapet(&mut large, (10.0, 10.0));
    let report = run(&large, None);
    write_sample("roof-large-hole-positive.json", &report);
    let findings = findings_for(&report, "ROOF_EDGE_UNPROTECTED");
    assert!(!findings.is_empty(), "{report}");
    assert!(
        findings.iter().all(|finding| {
            finding["element_ids"] == json!([slab_id])
                && finding["message"].as_str().unwrap().contains("hole edge")
        }),
        "{report}"
    );

    // 0.5 x 6.0 m = 3.0 m² hole: long edges must be ignored (< 4.0 m²).
    let mut small = Project::default();
    slab_with_hole(
        &mut small,
        ((0.0, 0.0), (10.0, 10.0)),
        ((4.0, 2.0), (4.5, 8.0)),
    );
    perimeter_parapet(&mut small, (10.0, 10.0));
    let report = run(&small, None);
    write_sample("roof-small-hole-negative.json", &report);
    assert!(
        findings_for(&report, "ROOF_EDGE_UNPROTECTED").is_empty(),
        "{report}"
    );
}

#[test]
fn upper_equal_size_slab_covers_lower_roof_edge() {
    let mut project = Project::default();
    let lower = slab(&mut project, 1, (0.0, 0.0), (8.0, 4.0), 0.2);
    // Same footprint, next storey: the lower slab is an intermediate floor.
    slab(&mut project, 2, (0.0, 0.0), (8.0, 4.0), 0.2);
    let report = run(&project, None);
    write_sample("roof-edge-covered-by-upper-slab.json", &report);
    let findings = findings_for(&report, "ROOF_EDGE_UNPROTECTED");
    assert!(
        findings
            .iter()
            .all(|finding| finding["element_ids"] != json!([lower])),
        "upper equal-area slab must cover the lower slab edges: {report}"
    );
}

#[test]
fn profile_core_standard_fix_hint_and_summary_contract() {
    let mut project = Project::default();
    wall(&mut project, 0, (100.0, 0.0), (100.08, 0.0), 0.2, 2.8);
    slab(&mut project, 1, (0.0, 0.0), (8.0, 4.0), 0.2);

    let core = run(&project, Some(AuditProfile::Core));
    let standard = run(&project, Some(AuditProfile::Standard));
    let default = run(&project, None);
    write_sample("profile-core.json", &core);
    write_sample("profile-standard.json", &standard);
    write_sample("profile-default.json", &default);

    assert_eq!(default, standard, "omitted profile means Standard");
    assert_eq!(
        core["summary"]["by_code"],
        json!({"FRAGMENT_WALL": 1}),
        "{core}"
    );
    assert!(
        core["summary"]["by_code"]
            .as_object()
            .unwrap()
            .keys()
            .all(|code| matches!(
                code.as_str(),
                "OVERLAPPING_ELEMENTS"
                    | "CIRCULATION_WALL_CLASH"
                    | "COLUMN_BLOCKS_OPENING"
                    | "BELOW_STORY_BASE"
                    | "FLOATING_ELEMENT"
                    | "FRAGMENT_WALL"
            ))
    );
    assert!(
        standard["summary"]["by_code"]
            .get("ROOF_EDGE_UNPROTECTED")
            .is_some(),
        "{standard}"
    );
    for report in [&core, &standard, &default] {
        assert_fix_hints(report);
        let findings = report["findings"].as_array().unwrap();
        let mut counted = std::collections::BTreeMap::<String, usize>::new();
        for finding in findings {
            *counted
                .entry(finding["code"].as_str().unwrap().to_string())
                .or_insert(0) += 1;
            assert!(finding["fix_hint"].as_str().is_some());
        }
        let summary: std::collections::BTreeMap<String, usize> = report["summary"]["by_code"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(code, count)| (code.clone(), count.as_u64().unwrap() as usize))
            .collect();
        assert_eq!(counted, summary, "summary.by_code must match findings");
    }

    let description = model_audit::description("audit_model_geometry").unwrap();
    let checks = description["checks"].as_object().unwrap();
    for code in [
        "OVERLAPPING_ELEMENTS",
        "CIRCULATION_WALL_CLASH",
        "COLUMN_BLOCKS_OPENING",
        "BELOW_STORY_BASE",
        "FLOATING_ELEMENT",
        "FRAGMENT_WALL",
        "BEAM_PROTRUDES_WALL",
        "COLUMN_EMBEDDED_IN_WALL",
        "RAMP_LANDING_STEP",
        "WALL_ENDPOINT_GAP",
        "CURTAIN_BEAM_Z_CLASH",
        "ROOF_EDGE_UNPROTECTED",
    ] {
        assert!(
            checks.contains_key(code),
            "description missing {code}: {description}"
        );
        assert!(description["semantics"].as_str().unwrap().contains(code));
    }
    let properties = description["input_schema"]["properties"]
        .as_object()
        .unwrap();
    assert!(properties.contains_key("profile"), "{description}");
    let request_value = json!({
        "target": {"instance_id":"p5-test","project_id":"b".repeat(64),"document_session_id":1},
        "expected_revision": 0,
        "profile": "core"
    });
    let parsed: Request = serde_json::from_value(request_value).unwrap();
    assert_eq!(parsed.profile, Some(AuditProfile::Core));
    assert_eq!(AuditProfile::default(), AuditProfile::Standard);
}

#[test]
fn public_nanting_villa_standard_profile_has_zero_findings() {
    for (relative, sample) in [
        (
            "assets/examples/nanting-villa.openarchi.json",
            "nanting-villa-standard.json",
        ),
        (
            "assets/examples/archive/nanting-villa-zones-20261108.openarchi.json",
            "nanting-villa-archive-zones-standard.json",
        ),
        (
            "assets/examples/archive/nanting-villa-checks-20261112-native19.openarchi.json",
            "nanting-villa-archive-checks-standard.json",
        ),
    ] {
        let path = repo().join(relative);
        let project = openarchi_core::storage::JsonAdapter
            .import(&std::fs::read(&path).unwrap())
            .unwrap_or_else(|error| panic!("public Nanting asset {relative}: {error}"));
        let report = run(&project, None);
        write_sample(sample, &report);
        assert_eq!(report["status"], "ok", "{relative}: {report}");
        assert_eq!(report["summary"]["error_count"], 0, "{relative}: {report}");
        assert_eq!(
            report["summary"]["warning_count"], 0,
            "{relative}: {report}"
        );
        assert_eq!(report["findings"], json!([]), "{relative}");
        assert!(report["audited_elements"].as_u64().unwrap() >= 90);
        assert_fix_hints(&report);
    }
}

fn concept_mass_support(project: &mut Project, max: (f64, f64), height: f64) -> u64 {
    project.add(
        0,
        Material::Concrete,
        Shape::ConceptMass {
            spec: openarchi_core::concept_mass::ConceptMassSpec {
                outline: vec![
                    Point::new(0.0, 0.0),
                    Point::new(max.0, 0.0),
                    Point::new(max.0, max.1),
                    Point::new(0.0, max.1),
                ],
                height,
                bottom_offset: 0.0,
                ..Default::default()
            },
        },
    )
}

#[test]
fn upper_story_ribbon_window_curtain_wall_on_wall_void_sill_is_not_floating() {
    use openarchi_core::model::OpeningKind;

    let curtain = |project: &mut Project| {
        project.add(
            1,
            Material::Glass,
            Shape::CurtainWall {
                spec: CurtainWallSpec {
                    start: Point::new(0.0, 0.0),
                    end: Point::new(6.0, 0.0),
                    bottom_offset: 1.15,
                    height: 1.6,
                    column_count: 4,
                    row_count: 1,
                    ..Default::default()
                },
            },
        )
    };

    // Positive: an upper-storey full-height host wall carries a wall Void at
    // the curtain sill; the solid wall segment beneath the void is the support.
    let mut supported = Project::default();
    concept_mass_support(&mut supported, (6.0, 4.0), 3.2);
    let wall_id = wall(&mut supported, 1, (0.0, 0.0), (6.0, 0.0), 0.25, 2.8);
    supported.add(
        1,
        Material::WhitePlaster,
        Shape::Opening {
            host_wall: wall_id,
            kind: OpeningKind::Void,
            width: 3.0,
            height: 1.6,
            sill: 1.15,
            offset: 3.0,
        },
    );
    let supported_curtain = curtain(&mut supported);
    let report = run(&supported, Some(AuditProfile::Standard));
    write_sample("upper-ribbon-curtain-on-void-sill-negative.json", &report);
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["summary"]["error_count"], 0, "{report}");
    assert_eq!(report["summary"]["warning_count"], 0, "{report}");
    assert_eq!(report["findings"], json!([]), "{report}");
    assert!(
        findings_for(&report, "FLOATING_ELEMENT").is_empty(),
        "host wall void sill must support the ribbon curtain: {report}"
    );

    // Negative control: identical curtain height with no host wall void sill
    // still reports FLOATING_ELEMENT.
    let mut bare = Project::default();
    concept_mass_support(&mut bare, (6.0, 4.0), 3.2);
    wall(&mut bare, 1, (0.0, 0.0), (6.0, 0.0), 0.25, 2.8);
    let floating_curtain = curtain(&mut bare);
    let report = run(&bare, Some(AuditProfile::Standard));
    write_sample("upper-ribbon-curtain-no-sill-positive.json", &report);
    let floating = findings_for(&report, "FLOATING_ELEMENT");
    assert_eq!(floating.len(), 1, "{report}");
    assert_eq!(floating[0]["element_ids"], json!([floating_curtain]));
    assert_eq!(floating[0]["severity"], "warning");
    // The supported case must reference the curtain we created; keep the id
    // meaningful in the positive fixture too.
    let _ = supported_curtain;
}

#[test]
fn holed_slab_stepping_slab_in_hole_is_not_overlapping_but_solid_overlap_is() {
    let mut project = Project::default();
    let holed = slab_with_hole(
        &mut project,
        ((0.0, 0.0), (10.0, 10.0)),
        ((3.0, 3.0), (7.0, 7.0)),
    );
    // Stepping slab fully inside the hole at the same elevation must not overlap.
    slab(&mut project, 1, (4.0, 4.0), (6.0, 6.0), 0.2);
    let report = run(&project, Some(AuditProfile::Core));
    assert!(
        findings_for(&report, "OVERLAPPING_ELEMENTS").is_empty(),
        "slab inside hole must not trigger OVERLAPPING_ELEMENTS: {report}"
    );

    // Small slab overlapping the solid ring of the holed slab must still be reported.
    let overlapping = slab(&mut project, 1, (0.5, 0.5), (2.5, 2.5), 0.2);
    let report = run(&project, Some(AuditProfile::Core));
    let overlaps = findings_for(&report, "OVERLAPPING_ELEMENTS");
    assert_eq!(overlaps.len(), 1, "{report}");
    assert_eq!(overlaps[0]["element_ids"], json!([holed, overlapping]));

    // Two plain solid slabs overlapping >= 50% must still be reported.
    let mut solid = Project::default();
    let a = slab(&mut solid, 0, (0.0, 0.0), (6.0, 4.0), 0.2);
    let b = slab(&mut solid, 0, (1.0, 0.5), (5.0, 3.5), 0.2);
    let report = run(&solid, Some(AuditProfile::Core));
    let overlaps = findings_for(&report, "OVERLAPPING_ELEMENTS");
    assert_eq!(overlaps.len(), 1, "{report}");
    assert_eq!(overlaps[0]["element_ids"], json!([a, b]));
}

#[test]
fn upper_story_stair_on_slab_is_not_floating_but_unsupported_stair_is() {
    use openarchi_core::stairs::{StairKind, StairSpec};

    let stair = |project: &mut Project| {
        project.add(
            1,
            Material::Concrete,
            Shape::Stair {
                spec: StairSpec {
                    start: Point::new(1.0, 1.0),
                    end: Point::new(5.8, 1.0),
                    width: 1.1,
                    total_rise: 3.2,
                    risers: 18,
                    slab_thickness: 0.12,
                    handrail_height: 1.0,
                    kind: StairKind::Straight,
                    bottom_offset: 0.0,
                },
            },
        )
    };

    let mut supported = Project::default();
    slab(&mut supported, 1, (0.0, 0.0), (8.0, 6.0), 0.2);
    let _stair_id = stair(&mut supported);
    let report = run(&supported, Some(AuditProfile::Core));
    assert!(
        findings_for(&report, "FLOATING_ELEMENT").is_empty(),
        "upper-story stair starting on slab top must not be reported floating: {report}"
    );
    assert!(
        findings_for(&report, "BELOW_STORY_BASE").is_empty(),
        "normal sloped soffit drop must not be reported below story base: {report}"
    );

    let mut unsupported = Project::default();
    let floating_id = stair(&mut unsupported);
    let report = run(&unsupported, Some(AuditProfile::Core));
    let floating = findings_for(&report, "FLOATING_ELEMENT");
    assert_eq!(floating.len(), 1, "{report}");
    assert_eq!(floating[0]["element_ids"], json!([floating_id]));
    assert_eq!(floating[0]["severity"], "warning");
}

#[test]
fn non_walkable_canopy_scope_exempts_roof_edge_but_terrace_still_warns() {
    for scope in [
        "canopy",
        "roof_canopy",
        "non_walkable",
        "site",
        "canopy:entry",
    ] {
        let mut project = Project::default();
        let slab_id = slab(&mut project, 1, (0.0, 0.0), (8.0, 4.0), 0.15);
        project
            .elements
            .iter_mut()
            .find(|element| element.id == slab_id)
            .unwrap()
            .scope = Some(scope.to_owned());
        let report = run(&project, Some(AuditProfile::Standard));
        assert!(
            findings_for(&report, "ROOF_EDGE_UNPROTECTED").is_empty(),
            "scope={scope} canopy slab must be exempt from ROOF_EDGE_UNPROTECTED: {report}"
        );
    }

    for scope in [None, Some("terrace")] {
        let mut project = Project::default();
        let slab_id = slab(&mut project, 1, (0.0, 0.0), (8.0, 4.0), 0.2);
        project
            .elements
            .iter_mut()
            .find(|element| element.id == slab_id)
            .unwrap()
            .scope = scope.map(str::to_owned);
        let report = run(&project, Some(AuditProfile::Standard));
        assert!(
            !findings_for(&report, "ROOF_EDGE_UNPROTECTED").is_empty(),
            "scope={scope:?} terrace slab must still report ROOF_EDGE_UNPROTECTED: {report}"
        );
    }
}

#[test]
fn direct_audit_architecture_report_matches_desktop_ui_contract() {
    // The desktop panel calls this pure read-only function directly (no IPC,
    // no authorization envelope) and consumes the report below.
    let mut project = Project::default();
    slab(&mut project, 0, (0.0, 0.0), (6.0, 4.0), 0.2);
    wall(&mut project, 0, (0.0, 0.0), (6.0, 0.0), 0.2, 3.0);
    let element_count = project.elements.len();
    let params = openarchi_core::oadp::audit::AuditArchitectureParams {
        target: Target {
            instance_id: "desktop-audit-ui".into(),
            project_id: "b".repeat(64),
            document_session_id: 1,
        },
        expected_revision: 0,
        story: None,
        dimensions: None,
        rule_pack: None,
        max_issues: None,
    };
    let report = openarchi_core::oadp::audit::audit_architecture(&project, 0, &params)
        .expect("direct read-only audit");
    let dims = report["dimensions_checked"].as_array().unwrap();
    assert_eq!(dims.len(), 7, "{report}");
    for dim in [
        "geometry",
        "program",
        "topology",
        "circulation",
        "daylight_proportion",
        "rule_pack",
        "structure",
    ] {
        assert!(
            dims.iter().any(|value| value == dim),
            "missing {dim}: {report}"
        );
        assert!(
            report["summary"]["by_dimension"].get(dim).is_some(),
            "missing by_dimension {dim}: {report}"
        );
    }
    for issue in report["issues"].as_array().unwrap() {
        assert!(issue["code"].is_string(), "{issue}");
        assert!(issue["dimension"].is_string(), "{issue}");
        assert!(issue["severity"].is_string(), "{issue}");
        assert!(issue["entities"].is_array(), "{issue}");
    }
    assert_eq!(
        project.elements.len(),
        element_count,
        "audit must stay read-only"
    );
}
