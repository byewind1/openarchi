//! Integration tests for deterministic `oa_propose_zone_layout` proposals.

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_registry::describe;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::model::Project;
use openarchi_core::program::{
    DaylightRequirement, ProgramGraph, ProgramRelation, ProgramSpace, RelationKind, StoryScope,
};
use serde_json::{Value, json};

fn call(transport: &mut HeadlessTransport<'_>, method: &str, params: Option<Value>) -> Value {
    let mut frame = json!({ "method": method });
    if let Some(params) = params {
        frame["params"] = params;
    }
    transport.handle_line(&serde_json::to_vec(&frame).unwrap())
}
fn target_and_rev(transport: &mut HeadlessTransport<'_>) -> (Value, u64) {
    let target = call(transport, "get_target", None)["result"]["target"].clone();
    let rev = call(transport, "get_context", Some(target.clone()))["result"]["revision"]
        .as_u64()
        .expect("revision");
    (target, rev)
}
fn space(key: &str, category: &str, area: f64, orientation: &[&str]) -> ProgramSpace {
    ProgramSpace {
        key: key.into(),
        label: key.into(),
        story: StoryScope::Story(0),
        category: category.into(),
        area_target_m2: area,
        area_tolerance_pct: 10.0,
        min_width_m: Some(1.5),
        max_aspect_ratio: Some(4.0),
        daylight: DaylightRequirement::Optional,
        preferred_orientation: orientation.iter().map(|s| (*s).to_owned()).collect(),
        ceiling_min_m: Some(3.0),
    }
}
fn relation(from: &str, to: &str, kind: RelationKind) -> ProgramRelation {
    ProgramRelation {
        from: from.into(),
        to: to.into(),
        kind,
        flow_class: None,
        weight: None,
        max_walk_m: None,
        required: true,
    }
}
fn exam_project() -> Project {
    let mut project = Project::default();
    project.stories.truncate(2);
    project.program_graph = ProgramGraph {
        spaces: vec![
            space("lobby", "public", 40.0, &["S"]),
            space("office", "work", 80.0, &["S"]),
            space("archive", "storage", 25.0, &["N"]),
            space("corridor", "circulation", 15.0, &[]),
        ],
        relations: vec![
            relation("lobby", "office", RelationKind::Flow),
            relation("lobby", "corridor", RelationKind::Adjacent),
            relation("office", "archive", RelationKind::Separated),
        ],
        zoning_limits: None,
        structural_intent: None,
    };
    project
}
fn transport_for(host: &mut ApplicationHost) -> HeadlessTransport<'_> {
    HeadlessTransport::attach(host, None, HeadlessOptions::default()).unwrap()
}

#[test]
fn propose_zone_layout_returns_deterministic_orthogonal_candidates_without_mutation() {
    let mut host = ApplicationHost::new(exam_project());
    let before = host.document.editor.project.clone();
    let revision = host.document.editor.revision;
    let undo = host.document.editor.undo.len();
    let mut transport = transport_for(&mut host);
    let (target, rev) = target_and_rev(&mut transport);
    let first = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev})),
    );
    assert_eq!(first["result"]["status"], "proposed", "{first}");
    assert_eq!(first["result"]["deterministic"], true);
    assert_eq!(first["result"]["llm_used"], false);
    assert_eq!(first["result"]["candidate_count"], 3);
    assert_eq!(first["result"]["space_count"], 4);
    let candidates = first["result"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 3);
    let total_target: f64 = candidates[0]["zones"]
        .as_array()
        .unwrap()
        .iter()
        .map(|z| z["target_area_m2"].as_f64().unwrap())
        .sum();
    assert!((total_target - 160.0).abs() < 1e-6);
    for candidate in candidates {
        let score = candidate["score"].as_u64().unwrap();
        assert!(score <= 100);
        assert_eq!(candidate["area_tolerance_pass_all"], true);
        let zones = candidate["zones"].as_array().unwrap();
        assert_eq!(zones.len(), 4);
        let mut rects = Vec::new();
        let mut area_sum = 0.0;
        for zone in zones {
            let outline = zone["outline"].as_array().unwrap();
            assert_eq!(outline.len(), 4, "orthogonal rectangle outline");
            let pts: Vec<(f64, f64)> = outline
                .iter()
                .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
                .collect();
            for i in 0..4 {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                assert!(
                    (a.0 - b.0).abs() < 1e-6 || (a.1 - b.1).abs() < 1e-6,
                    "outline edge must be axis-aligned"
                );
            }
            let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
            let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
            rects.push((
                xs.iter().cloned().fold(f64::INFINITY, f64::min),
                ys.iter().cloned().fold(f64::INFINITY, f64::min),
                xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
            ));
            area_sum += zone["area_m2"].as_f64().unwrap();
            assert_eq!(zone["story"], 0);
            assert_eq!(zone["height_m"], 3.0);
        }
        assert!((area_sum - total_target).abs() < 0.05);
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let a = rects[i];
                let b = rects[j];
                let overlap_x = (a.2.min(b.2) - a.0.max(b.0)).max(0.0);
                let overlap_y = (a.3.min(b.3) - a.1.max(b.1)).max(0.0);
                assert!(overlap_x * overlap_y < 1e-6, "zones must not overlap");
            }
        }
    }
    let flow = candidates
        .iter()
        .find(|c| c["strategy"] == "flow_adjacency")
        .unwrap();
    assert!(
        flow["required_adjacency_satisfied"].as_u64().unwrap() >= 1,
        "{flow}"
    );
    let oriented = candidates
        .iter()
        .find(|c| c["strategy"] == "orientation_bands")
        .unwrap();
    assert_eq!(
        oriented["orientation_preferences_satisfied"], 3,
        "{oriented}"
    );
    assert_eq!(oriented["required_separated_satisfied"], 1, "{oriented}");

    let second = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev, "max_candidates": 2})),
    );
    assert_eq!(second["result"]["candidate_count"], 2);
    let third = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev})),
    );
    assert_eq!(first["result"]["candidates"], third["result"]["candidates"]);
    drop(transport);
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(host.document.editor.undo.len(), undo);
    let contract = describe("oa_propose_zone_layout").unwrap();
    assert_eq!(contract["read_only"], true);
    assert!(contract["input_schema"]["properties"]["story"].is_object());
}

#[test]
fn propose_zone_layout_rejects_empty_graph_bad_story_and_stale_revision() {
    let mut host = ApplicationHost::new(Project::default());
    let mut transport = transport_for(&mut host);
    let (target, rev) = target_and_rev(&mut transport);
    let empty = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev})),
    );
    assert_eq!(empty["error"]["code"], "PROGRAM_GRAPH_EMPTY", "{empty}");
    drop(transport);

    host.document.editor.project = exam_project();
    let mut transport = transport_for(&mut host);
    let (target, rev) = target_and_rev(&mut transport);
    let bad_story = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev, "story": 99})),
    );
    assert_eq!(bad_story["error"]["code"], "STORY_NOT_FOUND", "{bad_story}");
    let stale = call(
        &mut transport,
        "oa_propose_zone_layout",
        Some(json!({"target": target, "expected_revision": rev + 1})),
    );
    assert_eq!(stale["error"]["code"], "REVISION_CONFLICT", "{stale}");
}
