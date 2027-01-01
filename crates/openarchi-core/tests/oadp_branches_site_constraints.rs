//! Three mini architectural design exam regressions exercising:
//! 1. Exam 1 (150m2 exhibition hall): verified_survey setbacks + height double red flags vs compliant branch
//! 2. Exam 2 (800m2 office floor): design_assumption credibility, human region hard_lock veto (lock_id + avoidance_boundary), clean promote + single-step Undo
//! 3. Exam 3 (300m2 courtyard vs slab block): cited_regulation (with source_ref), daylight & perimeter-to-area differentiation, lossless ProjectStorage v66 roundtrip

use openarchi_core::application_host::{ApplicationHost, BranchTarget};
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::command::ModelCommand;
use openarchi_core::governance::{
    DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget, MutationPolicy,
};
use openarchi_core::model::{Element, Material, OpeningKind, Point, Project, Shape};
use openarchi_core::program::{DaylightRequirement, ProgramGraph, ProgramSpace, StoryScope};
use openarchi_core::site::{ConstraintSource, SourceCredibility};
use openarchi_core::storage::{ProjectStorage, default_storage, new_document_identity};
use openarchi_core::zones::{ZoneSpec, surfaces::ZoneSurface};
use serde_json::{Value, json};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "oa-oadp-exams-{label}-{}",
            &new_document_identity()[..12]
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn call(transport: &mut HeadlessTransport<'_>, method: &str, params: Option<Value>) -> Value {
    let mut frame = json!({ "method": method });
    if let Some(params) = params {
        frame["params"] = params;
    }
    let line = serde_json::to_vec(&frame).unwrap();
    transport.handle_line(&line)
}

fn target_and_rev(transport: &mut HeadlessTransport<'_>) -> (Value, u64) {
    let target = call(transport, "get_target", None)["result"]["target"].clone();
    let rev = call(transport, "get_context", Some(target.clone()))["result"]["revision"]
        .as_u64()
        .expect("revision");
    (target, rev)
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
    vec![
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}

fn new_host(dir: &TempDir) -> (ApplicationHost, PathBuf, PathBuf) {
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");
    let store = default_storage();
    store
        .save_document(&Project::default(), &model_file, &new_document_identity())
        .unwrap();
    let (project, version, id) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(project);
    if let Some(id) = id {
        host.document.editor.adopt_document_identity(id).unwrap();
    }
    host.document.editor.bind_file_generation(version.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    (host, project_dir, journal_dir)
}

fn add_slab(project: &mut Project, story: u32, min: [f64; 2], max: [f64; 2]) -> u64 {
    project.add(
        story,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(min[0], min[1]),
            max: Point::new(max[0], max[1]),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    )
}

fn add_wall(project: &mut Project, story: u32, a: [f64; 2], b: [f64; 2], height: f64) -> u64 {
    project.add(
        story,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(a[0], a[1]),
            end: Point::new(b[0], b[1]),
            thickness: 0.2,
            height,
        },
    )
}

fn add_window(project: &mut Project, story: u32, host_wall: u64, offset: f64) -> u64 {
    project.add(
        story,
        Material::Timber,
        Shape::Opening {
            host_wall,
            kind: OpeningKind::Window,
            width: 2.0,
            height: 1.5,
            sill: 0.9,
            offset,
        },
    )
}

fn add_zone(
    project: &mut Project,
    story: u32,
    name: &str,
    key: &str,
    purpose: &str,
    bounds: [f64; 4],
    height: f64,
) -> u64 {
    let id = project.add(
        story,
        Material::Plaster,
        Shape::Zone {
            spec: ZoneSpec {
                surface: ZoneSurface::Inherit,
                purpose: purpose.into(),
                outline: rect(bounds[0], bounds[1], bounds[2], bounds[3]),
                holes: vec![],
                height,
                bottom_offset: 0.0,
                label_position: None,
            },
        },
    );
    let el = project.elements.iter_mut().find(|e| e.id == id).unwrap();
    el.name = name.into();
    el.semantic_key = Some(key.into());
    id
}

fn make_detached_slab(id: u64, story: u32, min: [f64; 2], max: [f64; 2]) -> Element {
    let mut tmp = Project::default();
    tmp.next_id = id;
    add_slab(&mut tmp, story, min, max);
    tmp.elements.pop().unwrap()
}

fn find_row<'a>(compare: &'a Value, name: &str) -> &'a Value {
    compare["result"]["branches"]
        .as_array()
        .expect("branches array")
        .iter()
        .find(|row| row["branch"] == name)
        .unwrap_or_else(|| panic!("branch {name:?} missing in {compare}"))
}

#[test]
fn exam_1_150m2_exhibition_hall() {
    let dir = TempDir::new("exam1");
    let (mut host, project_dir, journal_dir) = new_host(&dir);
    let model_file = project_dir.join("model.openarchi.json");

    // Trunk: compliant 150m2 exhibition hall inside [2,4]..[13,18] (11x12 + 9x2 = 150m2)
    let p = &mut host.document.editor.project;
    add_slab(p, 0, [2.0, 6.0], [13.0, 18.0]);
    add_slab(p, 0, [2.0, 4.0], [11.0, 6.0]);
    let w_south = add_wall(p, 0, [2.0, 4.0], [11.0, 4.0], 4.8);
    add_wall(p, 0, [13.0, 6.0], [13.0, 18.0], 4.8);
    let w_north = add_wall(p, 0, [2.0, 18.0], [13.0, 18.0], 4.8);
    add_wall(p, 0, [2.0, 4.0], [2.0, 18.0], 4.8);
    add_window(p, 0, w_south, 4.5);
    add_zone(
        p,
        0,
        "Gallery",
        "zone.gallery",
        "exhibition",
        [2.2, 6.2, 12.8, 17.8],
        4.2,
    );
    add_zone(
        p,
        0,
        "Foyer",
        "zone.foyer",
        "public",
        [2.2, 4.2, 10.8, 5.8],
        4.2,
    );

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir),
        },
    )
    .unwrap();
    transport.bind_file(model_file);

    let (target, rev) = target_and_rev(&mut transport);

    // Define site envelope via oa_define_site_envelope (dry_run then commit)
    let site_payload = json!({
        "target": target,
        "expected_revision": rev,
        "plot_polygon": [[0, 0], [15, 0], [15, 20], [0, 20]],
        "north_angle_deg": 0.0,
        "setbacks": [
            {"edge_index": 0, "distance_m": 4.0, "role": "road"},
            {"edge_index": 1, "distance_m": 2.0, "role": "neighbor"},
            {"edge_index": 2, "distance_m": 2.0, "role": "landscape"},
            {"edge_index": 3, "distance_m": 2.0, "role": "neighbor"}
        ],
        "zoning_limits": {"max_height_m": 6.0},
        "source": {"credibility": "verified_survey", "source_ref": "SURVEY-EX1"}
    });
    let mut dry_payload = site_payload.clone();
    dry_payload["dry_run"] = json!(true);
    let dry = call(&mut transport, "oa_define_site_envelope", Some(dry_payload));
    assert_eq!(dry["result"]["status"], "dry_run", "{dry}");
    assert_eq!(dry["result"]["envelope"]["buildable_area_m2"], 154.0);

    let mut commit_payload = site_payload;
    commit_payload["dry_run"] = json!(false);
    commit_payload["idempotency_key"] = json!("exam1-site-1");
    let committed = call(
        &mut transport,
        "oa_define_site_envelope",
        Some(commit_payload),
    );
    assert_eq!(committed["result"]["status"], "updated", "{committed}");
    assert_eq!(
        committed["result"]["credibility"]["contains_unverified_assumptions"],
        false
    );

    // Fork branch_a (compliant) and branch_b (setback violation + height violation)
    let (target, rev) = target_and_rev(&mut transport);
    let fa = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "fork",
            "name": "branch_a",
            "from_branch": "base"
        })),
    );
    assert!(fa.get("result").is_some(), "{fa}");
    let fb = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "fork",
            "name": "branch_b",
            "from_branch": "base"
        })),
    );
    assert!(fb.get("result").is_some(), "{fb}");

    drop(transport);
    host.switch_branch(BranchTarget::named("branch_b")).unwrap();
    // Violate south 4m setback (extends to y = 2.0) and max_height_m 6.0m (wall height 7.2m)
    let north_wall_id = w_north;
    let next_id = host.document.editor.project.next_id;
    let bad_slab = make_detached_slab(next_id, 0, [2.0, 2.0], [11.0, 4.0]);
    host.document
        .editor
        .apply(ModelCommand::AddElement { element: bad_slab })
        .unwrap();
    let mut raised = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == north_wall_id)
        .unwrap()
        .clone();
    if let Shape::Wall { height, .. } = &mut raised.shape {
        *height = 7.2;
    }
    host.document
        .editor
        .apply(ModelCommand::UpdateElement { element: raised })
        .unwrap();

    // Verify compare_kpis is strictly read-only and catches both red flags on branch_b
    let active_before = host.active_branch_name();
    let rev_before = host.document.editor.revision;
    let undo_before = host.document.editor.undo.len();

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: None,
            file_root: None,
        },
    )
    .unwrap();
    let (target, rev) = target_and_rev(&mut transport);
    let compare = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "compare_kpis",
            "baseline": "base"
        })),
    );
    drop(transport);

    assert_eq!(host.active_branch_name(), active_before);
    assert_eq!(host.document.editor.revision, rev_before);
    assert_eq!(host.document.editor.undo.len(), undo_before);

    let row_a = find_row(&compare, "branch_a");
    let row_b = find_row(&compare, "branch_b");
    assert_eq!(row_a["site_violation_count"], 0, "{row_a}");
    assert!(
        row_b["site_violation_count"].as_u64().unwrap() >= 2,
        "{row_b}"
    );
    let codes: Vec<&str> = row_b["site_violation_codes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(codes.contains(&"SITE_SETBACK_VIOLATION"), "{codes:?}");
    assert!(codes.contains(&"SITE_HEIGHT_EXCEEDED"), "{codes:?}");
    assert!(
        row_a["overall_score"].as_u64().unwrap() > row_b["overall_score"].as_u64().unwrap(),
        "branch_a should outscore branch_b: {compare}"
    );
}

#[test]
fn exam_2_800m2_office_floor_human_lock_and_promote_undo() {
    let dir = TempDir::new("exam2");
    let (mut host, project_dir, journal_dir) = new_host(&dir);
    let model_file = project_dir.join("model.openarchi.json");

    let core_polygon = vec![[17.0, 12.0], [23.0, 12.0], [23.0, 18.0], [17.0, 18.0]];
    let p = &mut host.document.editor.project;
    add_slab(p, 0, [17.0, 12.0], [23.0, 18.0]); // 36m2 core slab
    p.design_locks = DesignLockSet {
        locks: vec![DesignLock {
            lock_id: "lock.human_core".into(),
            kind: LockKind::HardLock,
            owner: LockOwner::Human,
            target: LockTarget::Region {
                story: Some(0),
                polygon: core_polygon.clone(),
            },
            reason: Some("Protected core area".into()),
        }],
    };
    p.site_constraints = Some(openarchi_core::site::SiteConstraints {
        plot_polygon: vec![[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [0.0, 30.0]],
        north_angle_deg: Some(0.0),
        setbacks: (0..4)
            .map(|edge_index| openarchi_core::site::EdgeSetback {
                edge_index,
                distance_m: 3.0,
                role: openarchi_core::site::EdgeRole::General,
                source: None,
            })
            .collect(),
        zoning_limits: openarchi_core::site::SiteZoningLimits {
            max_height_m: 12.0,
            max_far: None,
            max_coverage: Some(0.70),
            source: None,
        },
        source: ConstraintSource {
            credibility: SourceCredibility::DesignAssumption,
            source_ref: None,
            note: Some("Concept-stage assumption for Exam 2".into()),
        },
    });

    host.fork_branch("branch_compact").unwrap();
    host.fork_branch("branch_intrude").unwrap();

    // branch_compact: adds ~767m2 office slabs & zones keeping >= 0.5m outside [17,12]..[23,18]
    host.switch_branch(BranchTarget::named("branch_compact"))
        .unwrap();
    {
        let p = &mut host.document.editor.project;
        add_slab(p, 0, [3.0, 3.0], [16.5, 27.0]); // 324m2
        add_slab(p, 0, [23.5, 3.0], [37.0, 27.0]); // 324m2
        add_slab(p, 0, [16.5, 3.0], [23.5, 11.5]); // 59.5m2
        add_slab(p, 0, [16.5, 18.5], [23.5, 27.0]); // 59.5m2
        add_wall(p, 0, [3.0, 3.0], [16.5, 3.0], 3.6);
        add_wall(p, 0, [3.0, 27.0], [16.5, 27.0], 3.6);
        add_wall(p, 0, [3.0, 3.0], [3.0, 27.0], 3.6);
        add_wall(p, 0, [37.0, 3.0], [37.0, 27.0], 3.6);
        add_zone(
            p,
            0,
            "West Office",
            "zone.office_w",
            "work",
            [3.2, 3.2, 16.3, 26.8],
            3.2,
        );
        add_zone(
            p,
            0,
            "East Office",
            "zone.office_e",
            "work",
            [23.7, 3.2, 36.8, 26.8],
            3.2,
        );
    }
    host.sync_active_branch().unwrap();

    // branch_intrude: injects a slab colliding with human core region [17,12]..[23,18]
    let intrude_id = host
        .branch_sandbox
        .as_ref()
        .unwrap()
        .find_branch("branch_intrude")
        .unwrap()
        .unwrap();
    let bad_el = make_detached_slab(100, 0, [18.0, 13.0], [22.0, 17.0]);
    host.branch_sandbox
        .as_ref()
        .unwrap()
        .insert_element(&intrude_id, bad_el)
        .unwrap();

    host.switch_branch(BranchTarget::Base).unwrap();
    host.operations
        .borrow_mut()
        .authorize_current(&host.document.editor);
    let base_count_before = host.document.editor.project.elements.len();

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir),
        },
    )
    .unwrap();
    transport.bind_file(model_file);

    let (target, rev) = target_and_rev(&mut transport);
    let compare = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "compare_kpis",
            "baseline": "base"
        })),
    );
    let compact_row = find_row(&compare, "branch_compact");
    assert!(compact_row["efficiency_ratio"].is_number(), "{compact_row}");
    assert!(
        compact_row["exterior_wall_perimeter_to_area_ratio"].is_number(),
        "{compact_row}"
    );
    assert!(
        compare["result"]["site_credibility_summary"]["assumption_count"]
            .as_u64()
            .unwrap()
            >= 1,
        "{compare}"
    );
    assert_eq!(
        compare["result"]["site_credibility_summary"]["contains_unverified_assumptions"],
        true
    );
    assert!(
        !compare["result"]["site_credibility_summary"]["non_approval_notice"]
            .as_str()
            .unwrap_or("")
            .is_empty()
    );

    // Promote intruding branch -> hard kernel rejection with lock_id & avoidance_boundary
    let rejected = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "promote",
            "name": "branch_intrude",
            "dry_run": false,
            "idempotency_key": "promote-intrude-1"
        })),
    );
    assert_eq!(
        rejected["error"]["code"], "DESIGN_LOCK_VIOLATION",
        "{rejected}"
    );
    assert_eq!(rejected["error"]["lock_id"], "lock.human_core");
    assert_eq!(rejected["error"]["avoidance_boundary"], json!(core_polygon));

    // Promote compact branch: dry_run first, then real commit
    let dry_prom = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "promote",
            "name": "branch_compact",
            "dry_run": true
        })),
    );
    assert_eq!(dry_prom["result"]["status"], "dry_run", "{dry_prom}");

    let promoted = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "promote",
            "name": "branch_compact",
            "dry_run": false,
            "idempotency_key": "promote-compact-1"
        })),
    );
    assert_eq!(promoted["result"]["status"], "promoted", "{promoted}");
    drop(transport);

    assert!(host.document.editor.project.elements.len() > base_count_before);
    // Single-step Undo restores pre-promote base cleanly
    host.document
        .editor
        .undo_with_policy(&MutationPolicy::agent_default())
        .unwrap();
    assert_eq!(
        host.document.editor.project.elements.len(),
        base_count_before
    );
}

#[test]
fn exam_3_300m2_courtyard_vs_slab_block_and_storage_roundtrip() {
    let dir = TempDir::new("exam3");
    let (mut host, project_dir, _journal_dir) = new_host(&dir);
    let model_file = project_dir.join("model.openarchi.json");

    let p = &mut host.document.editor.project;
    p.site_constraints = Some(openarchi_core::site::SiteConstraints {
        plot_polygon: vec![[0.0, 0.0], [24.0, 0.0], [24.0, 20.0], [0.0, 20.0]],
        north_angle_deg: Some(0.0),
        setbacks: vec![
            openarchi_core::site::EdgeSetback {
                edge_index: 0,
                distance_m: 3.0,
                role: openarchi_core::site::EdgeRole::Road,
                source: None,
            },
            openarchi_core::site::EdgeSetback {
                edge_index: 1,
                distance_m: 2.0,
                role: openarchi_core::site::EdgeRole::Neighbor,
                source: None,
            },
            openarchi_core::site::EdgeSetback {
                edge_index: 2,
                distance_m: 2.0,
                role: openarchi_core::site::EdgeRole::Landscape,
                source: None,
            },
            openarchi_core::site::EdgeSetback {
                edge_index: 3,
                distance_m: 2.0,
                role: openarchi_core::site::EdgeRole::Neighbor,
                source: None,
            },
        ],
        zoning_limits: openarchi_core::site::SiteZoningLimits {
            max_height_m: 7.5,
            max_far: None,
            max_coverage: None,
            source: None,
        },
        source: ConstraintSource {
            credibility: SourceCredibility::CitedRegulation,
            source_ref: Some("GB 50352-2019 §4.2".into()),
            note: Some("Exam 3 courtyard comparison".into()),
        },
    });
    // Both branches use zone.primary with DaylightRequirement::Required.
    p.program_graph = ProgramGraph {
        spaces: vec![ProgramSpace {
            key: "zone.primary".into(),
            label: "Primary".into(),
            story: StoryScope::Story(0),
            category: "work".into(),
            area_target_m2: 180.0,
            area_tolerance_pct: 70.0,
            min_width_m: None,
            max_aspect_ratio: None,
            daylight: DaylightRequirement::Required,
            preferred_orientation: vec![],
            ceiling_min_m: None,
        }],
        relations: vec![],
        zoning_limits: None,
        structural_intent: None,
    };

    host.fork_branch("branch_courtyard").unwrap();
    host.fork_branch("branch_slab_block").unwrap();

    // branch_courtyard: 2 stories x 3.2m = 6.4m (<= 7.5m, flush with story 1 elevation 3.2m),
    // two 5m x 15m wings per floor = 300m2 GFA around 10m x 15m open courtyard
    host.switch_branch(BranchTarget::named("branch_courtyard"))
        .unwrap();
    {
        let p = &mut host.document.editor.project;
        for story in [0u32, 1u32] {
            let wall_h = 3.2;
            // West wing [2,3]..[7,18]
            add_slab(p, story, [2.0, 3.0], [7.0, 18.0]);
            let ww_out = add_wall(p, story, [2.0, 3.0], [2.0, 18.0], wall_h);
            let ww_in = add_wall(p, story, [7.0, 3.0], [7.0, 18.0], wall_h);
            add_wall(p, story, [2.0, 3.0], [7.0, 3.0], wall_h);
            add_wall(p, story, [2.0, 18.0], [7.0, 18.0], wall_h);
            add_window(p, story, ww_out, 7.5);
            add_window(p, story, ww_in, 7.5);
            // East wing [17,3]..[22,18]
            add_slab(p, story, [17.0, 3.0], [22.0, 18.0]);
            let ew_in = add_wall(p, story, [17.0, 3.0], [17.0, 18.0], wall_h);
            let ew_out = add_wall(p, story, [22.0, 3.0], [22.0, 18.0], wall_h);
            add_wall(p, story, [17.0, 3.0], [22.0, 3.0], wall_h);
            add_wall(p, story, [17.0, 18.0], [22.0, 18.0], wall_h);
            add_window(p, story, ew_in, 7.5);
            add_window(p, story, ew_out, 7.5);
        }
        add_zone(
            p,
            0,
            "Primary",
            "zone.primary",
            "work",
            [2.2, 3.2, 6.8, 17.8],
            3.2,
        );
    }
    host.sync_active_branch().unwrap();

    // branch_slab_block: 1 story 20m x 15m = 300m2 deep solid block, single south window
    host.switch_branch(BranchTarget::named("branch_slab_block"))
        .unwrap();
    {
        let p = &mut host.document.editor.project;
        add_slab(p, 0, [2.0, 3.0], [22.0, 18.0]);
        let s_wall = add_wall(p, 0, [2.0, 3.0], [22.0, 3.0], 4.0);
        add_wall(p, 0, [22.0, 3.0], [22.0, 18.0], 4.0);
        add_wall(p, 0, [2.0, 18.0], [22.0, 18.0], 4.0);
        add_wall(p, 0, [2.0, 3.0], [2.0, 18.0], 4.0);
        add_window(p, 0, s_wall, 10.0);
        add_zone(
            p,
            0,
            "Primary",
            "zone.primary",
            "work",
            [2.2, 3.2, 21.8, 17.8],
            3.2,
        );
    }
    host.sync_active_branch().unwrap();

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: false,
            journal_directory: None,
            file_root: None,
        },
    )
    .unwrap();
    let (target, rev) = target_and_rev(&mut transport);
    let compare = call(
        &mut transport,
        "oa_explore_branches",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "action": "compare_kpis",
            "baseline": "base"
        })),
    );
    drop(transport);

    let courtyard = find_row(&compare, "branch_courtyard");
    let slab_block = find_row(&compare, "branch_slab_block");
    assert_eq!(courtyard["site_violation_count"], 0, "{courtyard}");
    assert_eq!(slab_block["site_violation_count"], 0, "{slab_block}");
    assert!(
        courtyard["daylight_issue_count"].as_u64().unwrap()
            < slab_block["daylight_issue_count"].as_u64().unwrap(),
        "courtyard should have fewer daylight issues: {compare}"
    );
    assert!(
        courtyard["exterior_wall_perimeter_to_area_ratio"]
            .as_f64()
            .unwrap()
            > slab_block["exterior_wall_perimeter_to_area_ratio"]
                .as_f64()
                .unwrap(),
        "courtyard should have higher exterior wall perimeter-to-area ratio: {compare}"
    );
    assert!(
        courtyard["overall_score"].as_u64().unwrap()
            > slab_block["overall_score"].as_u64().unwrap(),
        "courtyard should outscore deep slab block: {compare}"
    );

    // ProjectStorage save/reload preserves site_constraints & CitedRegulation source_ref losslessly
    host.switch_branch(BranchTarget::Base).unwrap();
    let store = default_storage();
    store
        .save_document(
            &host.document.editor.project,
            &model_file,
            &new_document_identity(),
        )
        .unwrap();
    let raw: Value = openarchi_core::storage::load_json_value(&model_file).unwrap();
    assert_eq!(raw["schema_version"], 66);
    let (reloaded, _, _) = store.load_document(&model_file).unwrap();
    assert_eq!(
        reloaded.site_constraints,
        host.document.editor.project.site_constraints
    );
    let src = &reloaded.site_constraints.as_ref().unwrap().source;
    assert_eq!(src.credibility, SourceCredibility::CitedRegulation);
    assert_eq!(src.source_ref.as_deref(), Some("GB 50352-2019 §4.2"));
}
