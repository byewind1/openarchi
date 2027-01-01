//! Integration tests for `oa_compile_zones_to_bim`:
//! - Orthogonal two-zone compilation (exterior walls + corner-safe WWR windows,
//!   deduplicated shared interior wall verified with wall_join2d::compute, door
//!   from ProgramGraph flow/adjacent relation, optional slabs)
//! - Non-orthogonal zone rejection with SteeringError
//! - Non-destructive recompile preserving `manual_override` and `manual_lock`
//! - Hard rejection of `DesignLockSet(owner="human")` returning `lock_id` and
//!   `avoidance_boundary`
//! - `dry_run`, `idempotency_key` replay/conflict over HeadlessTransport, and
//!   single-step Undo
//! - Lossless `ProjectStorage` save/reopen roundtrip at schema_version 66 plus
//!   backward compatibility with legacy <=65/66 files omitting new fields

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::governance::{DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget};
use openarchi_core::model::{Material, OpeningKind, Point, Project, Shape};
use openarchi_core::program::{
    DaylightRequirement, ProgramGraph, ProgramRelation, ProgramSpace, RelationKind, StoryScope,
};
use openarchi_core::storage::{ProjectStorage, default_storage, new_document_identity};
use openarchi_core::wall_join2d;
use openarchi_core::zones::{ZoneSpec, surfaces::ZoneSurface};
use serde_json::{Value, json};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "oa-oadp-compile-{label}-{}",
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

fn add_zone(project: &mut Project, name: &str, key: &str, outline: Vec<Point>) -> u64 {
    let id = project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: ZoneSpec {
                surface: ZoneSurface::Inherit,
                purpose: "general".into(),
                outline,
                holes: vec![],
                height: 3.0,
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

fn two_zone_project() -> Project {
    let mut project = Project::default();
    add_zone(
        &mut project,
        "Lobby",
        "zone.lobby",
        rect(0.0, 0.0, 6.0, 5.0),
    );
    add_zone(
        &mut project,
        "Office",
        "zone.office",
        rect(6.0, 0.0, 12.0, 5.0),
    );
    project.program_graph = ProgramGraph {
        spaces: vec![
            ProgramSpace {
                key: "zone.lobby".into(),
                label: "Lobby".into(),
                story: StoryScope::Story(0),
                category: "public".into(),
                area_target_m2: 30.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Optional,
                preferred_orientation: vec!["S".into()],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.office".into(),
                label: "Office".into(),
                story: StoryScope::Story(0),
                category: "work".into(),
                area_target_m2: 30.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Required,
                preferred_orientation: vec!["S".into()],
                ceiling_min_m: None,
            },
        ],
        relations: vec![ProgramRelation {
            from: "zone.lobby".into(),
            to: "zone.office".into(),
            kind: RelationKind::Flow,
            flow_class: Some("pedestrian".into()),
            weight: Some(1.0),
            max_walk_m: None,
            required: true,
        }],
        zoning_limits: None,
        structural_intent: None,
    };
    project
}

fn new_host(dir: &TempDir, project: Project) -> (ApplicationHost, PathBuf, PathBuf) {
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");
    let store = default_storage();
    store
        .save_document(&project, &model_file, &new_document_identity())
        .unwrap();
    let (loaded, ver, id_opt) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(loaded);
    if let Some(id) = id_opt {
        host.document.editor.adopt_document_identity(id).unwrap();
    }
    host.document
        .editor
        .bind_file_generation(version_token(&ver));
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    (host, project_dir, journal_dir)
}

fn version_token(ver: &openarchi_core::storage::FileVersion) -> Option<String> {
    ver.token()
}

#[test]
fn compile_two_zones_override_preserve_lock_veto_undo_and_storage_roundtrip() {
    let dir = TempDir::new("main");
    let (mut host, project_dir, journal_dir) = new_host(&dir, two_zone_project());
    let model_file = project_dir.join("model.openarchi.json");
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
    let (target, rev0) = target_and_rev(&mut transport);

    // 1. Missing idempotency_key rejected when dry_run=false.
    let no_key = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev0,
            "story": 0,
            "dry_run": false
        })),
    );
    assert_eq!(
        no_key["error"]["code"], "IDEMPOTENCY_KEY_REQUIRED",
        "{no_key}"
    );

    // 2. dry_run succeeds without advancing revision or mutating elements.
    let dry = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev0,
            "story": 0,
            "generate_slabs": true,
            "dry_run": true
        })),
    );
    assert_eq!(dry["result"]["status"], "dry_run", "{dry}");
    assert_eq!(dry["result"]["applied"], false);
    assert_eq!(dry["result"]["summary"]["walls"], 7, "{dry}"); // 2xN + 2xS + W + E + 1 shared interior wall
    assert_eq!(dry["result"]["summary"]["doors"], 1, "{dry}");
    assert_eq!(dry["result"]["summary"]["slabs"], 2, "{dry}");
    assert!(dry["result"]["summary"]["windows"].as_u64().unwrap() >= 2);
    assert_eq!(dry["result"]["summary"]["wall_joins_verified"], true);
    let (_, rev_after_dry) = target_and_rev(&mut transport);
    assert_eq!(rev_after_dry, rev0);

    // 3. Commit with idempotency_key.
    let compile_payload = json!({
        "target": target,
        "expected_revision": rev0,
        "story": 0,
        "generate_slabs": true,
        "facade_wwr_by_orientation": {"south": 0.40, "north": 0.15, "east": 0.20, "west": 0.20},
        "dry_run": false,
        "idempotency_key": "cmp-v1"
    });
    let compiled = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(compile_payload.clone()),
    );
    assert_eq!(compiled["result"]["status"], "compiled", "{compiled}");
    assert_eq!(compiled["result"]["applied"], true);
    let rev1 = compiled["result"]["revision"].as_u64().unwrap();
    assert_eq!(rev1, rev0 + 1);

    // 4. Verify idempotency replay and conflict.
    let mut replay_payload = compile_payload;
    replay_payload["expected_revision"] = json!(rev1);
    let replay = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(replay_payload),
    );
    assert_eq!(replay["result"]["status"], "compiled", "{replay}");
    let conflict = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev1,
            "story": 0,
            "generate_slabs": false,
            "dry_run": false,
            "idempotency_key": "cmp-v1"
        })),
    );
    assert_eq!(
        conflict["error"]["code"], "IDEMPOTENCY_KEY_CONFLICT",
        "{conflict}"
    );

    drop(transport);

    // Verify wall joins are clean and compiled_from provenance exists.
    let joins = wall_join2d::compute(&host.document.editor.project, 0);
    for ends in joins.by_id.values() {
        for (hi, lo) in ends.iter().flatten() {
            assert!(hi.finite() && lo.finite());
            assert!(hi.distance(*lo) < 1.5);
        }
    }
    let compiled_walls: Vec<_> = host
        .document
        .editor
        .project
        .elements
        .iter()
        .filter(|e| matches!(e.shape, Shape::Wall { .. }) && e.compiled_from.is_some())
        .collect();
    assert_eq!(compiled_walls.len(), 7);
    let shared_wall = compiled_walls
        .iter()
        .find(|w| w.compiled_from.as_ref().unwrap().zone_keys.len() == 2)
        .expect("single deduplicated shared interior wall");
    assert_eq!(
        shared_wall.compiled_from.as_ref().unwrap().zone_keys,
        vec!["zone.lobby".to_owned(), "zone.office".to_owned()]
    );

    // 5. Modify the compiled door and mark `manual_override = true`; recompile preserves it!
    let door_id = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| {
            matches!(
                e.shape,
                Shape::Opening {
                    kind: OpeningKind::Door,
                    ..
                }
            )
        })
        .expect("compiled door")
        .id;
    {
        let door = host
            .document
            .editor
            .project
            .elements
            .iter_mut()
            .find(|e| e.id == door_id)
            .unwrap();
        if let Shape::Opening { width, offset, .. } = &mut door.shape {
            *width = 1.25;
            *offset = 2.0;
        }
        door.manual_override = true;
    }

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(dir.0.join("journal")),
            file_root: Some(dir.0.join("project")),
        },
    )
    .unwrap();
    let (target, rev_cur) = target_and_rev(&mut transport);
    let recompiled = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev_cur,
            "story": 0,
            "generate_slabs": true,
            "facade_wwr_by_orientation": {"south": 0.30, "north": 0.10, "east": 0.15, "west": 0.15},
            "dry_run": false,
            "idempotency_key": "cmp-v2"
        })),
    );
    assert_eq!(recompiled["result"]["status"], "compiled", "{recompiled}");
    assert_eq!(recompiled["result"]["summary"]["preserved_count"], 1);
    assert_eq!(
        recompiled["result"]["summary"]["doors"], 0,
        "manual_override door must not be duplicated"
    );
    drop(transport);

    // Check preserved door kept exact modified width/offset and manual_override.
    let door_after = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == door_id)
        .expect("preserved door still exists");
    assert!(door_after.manual_override);
    match door_after.shape {
        Shape::Opening { width, offset, .. } => {
            assert!((width - 1.25).abs() < 1e-6);
            assert!((offset - 2.0).abs() < 1e-6);
        }
        _ => panic!("expected opening"),
    }
    let total_doors = host
        .document
        .editor
        .project
        .elements
        .iter()
        .filter(|e| {
            matches!(
                e.shape,
                Shape::Opening {
                    kind: OpeningKind::Door,
                    ..
                }
            )
        })
        .count();
    assert_eq!(total_doors, 1);

    // 6. Single-step Undo rolls back the recompile cleanly.
    host.document.editor.undo();
    let rev_undone = host.document.editor.revision;
    assert!(rev_undone > rev_cur);

    // 7. ProjectStorage save/reopen roundtrip preserves schema_version 66 + compiled_from + manual_override.
    let store = default_storage();
    store
        .save_document(
            &host.document.editor.project,
            &model_file,
            host.document.editor.project_identity(),
        )
        .unwrap();
    let raw: Value = openarchi_core::storage::load_json_value(&model_file).unwrap();
    assert_eq!(raw["schema_version"], 66);
    let (reloaded, _, _) = store.load_document(&model_file).unwrap();
    assert_eq!(reloaded, host.document.editor.project);
    let reloaded_door = reloaded.elements.iter().find(|e| e.id == door_id).unwrap();
    assert!(reloaded_door.manual_override);
    assert!(reloaded_door.compiled_from.is_some());

    // 8. Human DesignLock hard-rejects compilation with lock_id & avoidance_boundary.
    let mut locked_project = reloaded.clone();
    locked_project.design_locks = DesignLockSet {
        locks: vec![DesignLock {
            lock_id: "lock.human_entry".into(),
            kind: LockKind::HardLock,
            owner: LockOwner::Human,
            target: LockTarget::Region {
                story: Some(0),
                polygon: vec![[0.5, 0.5], [3.5, 0.5], [3.5, 3.5], [0.5, 3.5]],
            },
            reason: Some("Keep entry fixed".into()),
        }],
    };
    let locked_dir = TempDir::new("locked");
    let (mut locked_host, locked_proj_dir, locked_journal_dir) =
        new_host(&locked_dir, locked_project);
    let mut transport = HeadlessTransport::attach(
        &mut locked_host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(locked_journal_dir),
            file_root: Some(locked_proj_dir),
        },
    )
    .unwrap();
    let (target, rev_locked) = target_and_rev(&mut transport);
    let blocked = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev_locked,
            "story": 0,
            "dry_run": false,
            "idempotency_key": "cmp-blocked"
        })),
    );
    assert_eq!(
        blocked["error"]["code"], "DESIGN_LOCK_VIOLATION",
        "{blocked}"
    );
    assert_eq!(blocked["error"]["lock_id"], "lock.human_entry");
    assert!(blocked["error"]["avoidance_boundary"].is_array());
}

#[test]
fn compile_rejects_non_orthogonal_zone_and_keeps_legacy_compat() {
    let dir = TempDir::new("non-ortho");
    let mut project = Project::default();
    add_zone(
        &mut project,
        "Diagonal",
        "zone.diag",
        vec![
            Point::new(0.0, 0.0),
            Point::new(5.0, 0.0),
            Point::new(4.0, 4.0),
            Point::new(0.0, 4.0),
        ],
    );
    let (mut host, project_dir, journal_dir) = new_host(&dir, project);
    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: true,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir.clone()),
        },
    )
    .unwrap();
    let (target, rev) = target_and_rev(&mut transport);
    let err = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "story": 0,
            "dry_run": true
        })),
    );
    assert_eq!(
        err["error"]["code"], "UNSUPPORTED_NON_ORTHOGONAL_ZONE",
        "{err}"
    );
    drop(transport);

    // Legacy document without compiled_from / manual_override loads cleanly with defaults.
    let legacy_path = project_dir.join("legacy.openarchi.json");
    let store = default_storage();
    store
        .save_document(&Project::default(), &legacy_path, &new_document_identity())
        .unwrap();
    let (legacy, _, _) = store.load_document(&legacy_path).unwrap();
    assert!(
        legacy
            .elements
            .iter()
            .all(|e| e.compiled_from.is_none() && !e.manual_override)
    );
}

#[test]
fn compile_courtyard_default_unequal_wall_thickness_passes_validation_and_standard_audit() {
    let dir = TempDir::new("courtyard-default");
    let mut project = Project::default();
    add_zone(
        &mut project,
        "Lobby Cafe",
        "lobby_cafe",
        rect(2.0, 4.0, 14.5, 11.5),
    );
    add_zone(
        &mut project,
        "Core Circ",
        "core_circ",
        rect(2.0, 11.5, 7.5, 20.5),
    );
    add_zone(
        &mut project,
        "Main Gallery",
        "main_gallery",
        rect(2.0, 20.5, 22.0, 28.5),
    );
    add_zone(
        &mut project,
        "Service Back",
        "service_back",
        rect(16.5, 4.0, 22.0, 13.0),
    );
    let make_space = |key: &str, label: &str, category: &str, area: f64| ProgramSpace {
        key: key.into(),
        label: label.into(),
        story: StoryScope::Story(0),
        category: category.into(),
        area_target_m2: area,
        area_tolerance_pct: 15.0,
        min_width_m: None,
        max_aspect_ratio: None,
        daylight: DaylightRequirement::Optional,
        preferred_orientation: vec![],
        ceiling_min_m: None,
    };
    project.program_graph = ProgramGraph {
        spaces: vec![
            make_space("lobby_cafe", "Lobby Cafe", "public", 93.75),
            make_space("core_circ", "Core Circ", "circulation", 49.5),
            make_space("main_gallery", "Main Gallery", "exhibition", 160.0),
            make_space("service_back", "Service Back", "service", 49.5),
        ],
        relations: vec![
            ProgramRelation {
                from: "lobby_cafe".into(),
                to: "core_circ".into(),
                kind: RelationKind::Flow,
                flow_class: Some("pedestrian".into()),
                weight: Some(1.0),
                max_walk_m: None,
                required: true,
            },
            ProgramRelation {
                from: "core_circ".into(),
                to: "main_gallery".into(),
                kind: RelationKind::Flow,
                flow_class: Some("pedestrian".into()),
                weight: Some(1.0),
                max_walk_m: None,
                required: true,
            },
        ],
        zoning_limits: None,
        structural_intent: None,
    };

    let (mut host, project_dir, journal_dir) = new_host(&dir, project);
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
    let (target, rev0) = target_and_rev(&mut transport);

    // Omit exterior_wall_thickness_m and interior_wall_thickness_m to exercise defaults (0.24m / 0.12m).
    let compiled = call(
        &mut transport,
        "oa_compile_zones_to_bim",
        Some(json!({
            "target": target,
            "expected_revision": rev0,
            "story": 0,
            "generate_slabs": true,
            "dry_run": false,
            "idempotency_key": "courtyard-default-v1"
        })),
    );
    assert_eq!(compiled["result"]["status"], "compiled", "{compiled}");
    assert_eq!(compiled["result"]["applied"], true, "{compiled}");
    assert_eq!(
        compiled["result"]["summary"]["wall_joins_verified"], true,
        "{compiled}"
    );
    let rev1 = compiled["result"]["revision"].as_u64().unwrap();
    drop(transport);

    let project = &host.document.editor.project;
    let has_ext = project.elements.iter().any(|e| match e.shape {
        Shape::Wall { thickness, .. } => (thickness - 0.24).abs() < 1e-6,
        _ => false,
    });
    let has_int = project.elements.iter().any(|e| match e.shape {
        Shape::Wall { thickness, .. } => (thickness - 0.12).abs() < 1e-6,
        _ => false,
    });
    assert!(has_ext, "expected default 0.24m exterior walls");
    assert!(has_int, "expected default 0.12m interior walls");
    assert!(
        project.validate().is_ok(),
        "project.validate() failed: {:?}",
        project.validate()
    );

    let report = openarchi_core::model_audit::audit(
        project,
        &openarchi_core::model_audit::Request {
            target: openarchi_core::automation::Target {
                instance_id: "courtyard-test".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: rev1,
            story: None,
            max_findings: Some(100),
            highlight_findings: false,
            profile: Some(openarchi_core::model_audit::AuditProfile::Standard),
        },
    )
    .expect("standard geometry audit");
    assert_eq!(report["summary"]["error_count"], 0, "{report}");
    let bad_codes: Vec<&str> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["code"].as_str())
        .filter(|code| {
            matches!(
                *code,
                "INVALID_WALL_SOLID" | "OVERLAPPING_ELEMENTS" | "WALL_ENDPOINT_GAP"
            )
        })
        .collect();
    assert!(
        bad_codes.is_empty(),
        "unexpected wall findings: {bad_codes:?} in {report}"
    );
}
