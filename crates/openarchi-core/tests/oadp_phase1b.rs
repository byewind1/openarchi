//! OADP Phase 1B integration tests:
//! - `oa_audit_architecture` across all 6 dimensions
//! - `oa_capture_annotated_view` for plan & axonometric_cut with crop + all 5 overlays

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport};
use openarchi_core::governance::{
    DesignLock, DesignLockSet, LockKind, LockOwner, LockTarget, MutationPolicy,
};
use openarchi_core::model::{Material, OpeningKind, Point, Project, Shape};
use openarchi_core::program::{
    DaylightRequirement, ProgramGraph, ProgramRelation, ProgramSpace, ProgramZoningBudget,
    RelationKind, StoryScope,
};
use openarchi_core::storage::{ProjectStorage, default_storage, new_document_identity};
use openarchi_core::zones::{ZoneSpec, surfaces::ZoneSurface};
use serde_json::{Value, json};
use std::path::PathBuf;

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "oa-oadp-1b-{label}-{}",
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

fn add_zone(
    project: &mut Project,
    story: u32,
    name: &str,
    key: &str,
    purpose: &str,
    bounds: [f64; 4],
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

#[test]
fn oadp_phase1b_six_dim_audit_and_annotated_view_snapshots() {
    let dir = TempDir::new("main");
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");

    let mut project = Project::default();
    // Base slab
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(18.0, 8.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    // Exterior south wall + door into lobby
    let south_wall = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(18.0, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: south_wall,
            kind: OpeningKind::Door,
            width: 1.2,
            height: 2.1,
            sill: 0.0,
            offset: 2.5,
        },
    );
    // Deliberately overlapping fragment wall to trigger Dim 1 geometry finding
    project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(0.10, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    // Zones:
    // - lobby (5x4 = 20m2)
    // - kitchen (5x4 = 20m2, touching lobby -> violates Separated relation)
    // - office (isolated at x=12..18 -> unreachable, no window -> daylight missing, broken adjacency to lobby)
    add_zone(
        &mut project,
        0,
        "Lobby",
        "zone.lobby",
        "public",
        [0.2, 0.2, 5.2, 4.2],
    );
    add_zone(
        &mut project,
        0,
        "Kitchen",
        "zone.kitchen",
        "service",
        [5.3, 0.2, 10.3, 4.2],
    );
    add_zone(
        &mut project,
        0,
        "Office",
        "zone.office",
        "work",
        [12.0, 0.2, 17.8, 1.2],
    );

    // ProgramGraph exercising program, topology, daylight & proportion rules
    project.program_graph = ProgramGraph {
        spaces: vec![
            ProgramSpace {
                key: "zone.lobby".into(),
                label: "Lobby".into(),
                story: StoryScope::Story(0),
                category: "public".into(),
                area_target_m2: 40.0, // actual 20m2 -> deviation
                area_tolerance_pct: 10.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Optional,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.kitchen".into(),
                label: "Kitchen".into(),
                story: StoryScope::Story(0),
                category: "service".into(),
                area_target_m2: 20.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::None,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.office".into(),
                label: "Office".into(),
                story: StoryScope::Story(0),
                category: "work".into(),
                area_target_m2: 12.0,
                area_tolerance_pct: 15.0,
                min_width_m: Some(2.5), // actual 1.0m -> min width violated
                max_aspect_ratio: Some(3.0), // actual 5.8:1 -> aspect violated
                daylight: DaylightRequirement::Required, // no window -> missing daylight
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.storage".into(),
                label: "Storage".into(),
                story: StoryScope::Story(0),
                category: "support".into(),
                area_target_m2: 10.0, // missing zone
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::None,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
        ],
        relations: vec![
            ProgramRelation {
                from: "zone.lobby".into(),
                to: "zone.kitchen".into(),
                kind: RelationKind::Separated,
                flow_class: None,
                weight: None,
                max_walk_m: None,
                required: true,
            },
            ProgramRelation {
                from: "zone.lobby".into(),
                to: "zone.office".into(),
                kind: RelationKind::Adjacent,
                flow_class: None,
                weight: None,
                max_walk_m: None,
                required: true,
            },
        ],
        zoning_limits: Some(ProgramZoningBudget {
            max_total_area_m2: Some(120.0), // slab 144m2 -> ZONING_GFA_EXCEEDED
            max_far: None,
            max_coverage: None,
            circulation_allowance_pct: Some(10.0),
        }),
        structural_intent: None,
    };

    let store = default_storage();
    let id = new_document_identity();
    store.save_document(&project, &model_file, &id).unwrap();
    let (loaded, ver, id_opt) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(loaded);
    if let Some(identity) = id_opt {
        host.document
            .editor
            .adopt_document_identity(identity)
            .unwrap();
    }
    host.document.editor.bind_file_generation(ver.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    host.document
        .editor
        .set_design_locks(
            &MutationPolicy::human_default(),
            DesignLockSet {
                locks: vec![DesignLock {
                    lock_id: "lock.lobby_core".into(),
                    kind: LockKind::HardLock,
                    owner: LockOwner::Human,
                    target: LockTarget::Region {
                        story: Some(0),
                        polygon: vec![[0.5, 0.5], [4.5, 0.5], [4.5, 3.5], [0.5, 3.5]],
                    },
                    reason: Some("Keep lobby".into()),
                }],
            },
        )
        .unwrap();
    host.document.editor.project.site_constraints = Some(openarchi_core::site::SiteConstraints {
        plot_polygon: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 12.0], [0.0, 12.0]],
        north_angle_deg: Some(0.0),
        setbacks: vec![openarchi_core::site::EdgeSetback {
            edge_index: 0,
            distance_m: 1.5,
            role: openarchi_core::site::EdgeRole::Road,
            source: None,
        }],
        zoning_limits: openarchi_core::site::SiteZoningLimits {
            max_height_m: 9.0,
            max_far: Some(1.5),
            max_coverage: Some(0.6),
            source: None,
        },
        source: openarchi_core::site::ConstraintSource {
            credibility: openarchi_core::site::SourceCredibility::DesignAssumption,
            source_ref: None,
            note: Some("phase1b overlay test".into()),
        },
    });

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: false,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir),
        },
    )
    .unwrap();
    let (target, rev) = target_and_rev(&mut transport);

    // 1. 6-dim audit with custom rule_pack
    let audit_resp = call(
        &mut transport,
        "oa_audit_architecture",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "story": 0,
            "rule_pack": {
                "name": "office-smoke",
                "version": "1.0",
                "rules": [
                    {"id": "min_office_area", "kind": "min_zone_area_m2", "category": "work", "threshold": 15.0, "severity": "warning"}
                ]
            }
        })),
    );
    assert!(audit_resp.get("result").is_some(), "{audit_resp}");
    let res = &audit_resp["result"];
    assert_eq!(res["status"], "needs_revision");
    assert!(res["overall_score"].as_u64().unwrap() < 100);
    let codes: Vec<&str> = res["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["code"].as_str())
        .collect();
    for expected in [
        "PROGRAM_SPACE_MISSING",
        "PROGRAM_AREA_DEVIATION",
        "ZONING_GFA_EXCEEDED",
        "TOPOLOGY_SEPARATION_VIOLATED",
        "TOPOLOGY_ADJACENCY_BROKEN",
        "CIRCULATION_UNREACHABLE_ZONE",
        "DAYLIGHT_WINDOW_MISSING",
        "ROOM_MIN_WIDTH_VIOLATED",
        "ROOM_ASPECT_RATIO_EXCEEDED",
        "RULE_PACK_MIN_OFFICE_AREA",
    ] {
        assert!(
            codes.contains(&expected),
            "missing audit code {expected} in {codes:?}"
        );
    }
    let dims = &res["summary"]["by_dimension"];
    assert!(
        dims["geometry"].as_u64().unwrap() >= 1,
        "expected geometry finding: {res}"
    );

    // 2. Annotated plan view with crop_to_entities and all 5 overlays
    let plan_png = dir.0.join("annotated_plan.png");
    let view_plan = call(
        &mut transport,
        "oa_capture_annotated_view",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view_type": "plan",
            "story": 0,
            "crop_to_entities": ["zone.lobby", "zone.kitchen"],
            "overlays": [
                "room_labels_and_area",
                "grid_bubbles",
                "audit_error_markers",
                "human_locks",
                "north_arrow_scale",
                "flow_arrows",
                "site_envelope"
            ],
            "resolution": "800x600",
            "output_path": plan_png.to_string_lossy(),
            "include_base64": true
        })),
    );
    assert_eq!(view_plan["result"]["status"], "rendered", "{view_plan}");
    assert!(plan_png.is_file());
    let plan_bytes = std::fs::read(&plan_png).unwrap();
    assert!(plan_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(
        view_plan["result"]["annotations_summary"]["room_labels"]
            .as_u64()
            .unwrap()
            >= 3
    );
    assert!(
        view_plan["result"]["annotations_summary"]["human_locks"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert!(
        view_plan["result"]["annotations_summary"]["audit_error_markers"]
            .as_u64()
            .unwrap()
            >= 1
    );
    assert!(
        view_plan["result"]["annotations_summary"]["flow_arrows"]
            .as_u64()
            .unwrap()
            >= 2,
        "{view_plan}"
    );
    assert!(
        view_plan["result"]["annotations_summary"]["site_envelope"]
            .as_u64()
            .unwrap()
            >= 2,
        "{view_plan}"
    );
    assert!(view_plan["result"]["image_base64"].is_string());

    // 3. Annotated axonometric_cut view skips 2D-XY overlays and reports them
    let axon_png = dir.0.join("annotated_axon.png");
    let view_axon = call(
        &mut transport,
        "oa_capture_annotated_view",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view_type": "axonometric_cut",
            "story": 0,
            "resolution": "640x480",
            "output_path": axon_png.to_string_lossy()
        })),
    );
    assert_eq!(view_axon["result"]["status"], "rendered", "{view_axon}");
    assert!(axon_png.is_file());
    let axon_bytes = std::fs::read(&axon_png).unwrap();
    assert!(axon_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(
        view_axon["result"]["overlays_applied"],
        json!(["north_arrow_scale"]),
        "{view_axon}"
    );
    let skipped = view_axon["result"]["skipped_2d_overlays"]
        .as_array()
        .expect("skipped_2d_overlays array");
    for expected in [
        "room_labels_and_area",
        "grid_bubbles",
        "audit_error_markers",
        "human_locks",
        "flow_arrows",
        "site_envelope",
    ] {
        assert!(
            skipped.iter().any(|v| v == expected),
            "missing {expected} in skipped_2d_overlays: {skipped:?}"
        );
    }
    let summary = &view_axon["result"]["annotations_summary"];
    for k in [
        "room_labels",
        "grid_bubbles",
        "audit_error_markers",
        "human_locks",
        "flow_arrows",
        "site_envelope",
    ] {
        assert_eq!(
            summary[k], 0,
            "expected {k}=0 on axonometric_cut: {summary}"
        );
    }
}

fn mean_foreground_luma(png_bytes: &[u8]) -> f64 {
    let img = image::load_from_memory(png_bytes)
        .expect("decode png")
        .to_rgba8();
    let mut sum = 0.0;
    let mut count = 0usize;
    for p in img.pixels() {
        let [r, g, b, _] = p.0;
        if r < 245 || g < 245 || b < 245 {
            sum += 0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64;
            count += 1;
        }
    }
    assert!(count > 100, "expected building pixels, got {count}");
    sum / count as f64
}

#[test]
fn plan_long_lock_id_and_north_elevation_auto_lighting() {
    let dir = TempDir::new("polish");
    let project_dir = dir.0.join("project");
    let journal_dir = dir.0.join("journal");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_file = project_dir.join("model.openarchi.json");

    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(10.0, 8.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    for (a, b) in [
        (Point::new(0.0, 0.0), Point::new(10.0, 0.0)),
        (Point::new(10.0, 0.0), Point::new(10.0, 8.0)),
        (Point::new(10.0, 8.0), Point::new(0.0, 8.0)),
        (Point::new(0.0, 8.0), Point::new(0.0, 0.0)),
    ] {
        project.add(
            0,
            Material::Plaster,
            Shape::Wall {
                start: a,
                end: b,
                thickness: 0.24,
                height: 3.5,
            },
        );
    }
    add_zone(
        &mut project,
        0,
        "Gallery",
        "zone.gallery",
        "exhibition",
        [0.2, 0.2, 9.8, 7.8],
    );

    let store = default_storage();
    store
        .save_document(&project, &model_file, &new_document_identity())
        .unwrap();
    let (loaded, ver, id_opt) = store.load_document(&model_file).unwrap();
    let mut host = ApplicationHost::new(loaded);
    if let Some(identity) = id_opt {
        host.document
            .editor
            .adopt_document_identity(identity)
            .unwrap();
    }
    host.document.editor.bind_file_generation(ver.token());
    host.document
        .editor
        .bind_file_path(Some(model_file.clone()));
    host.document
        .editor
        .set_design_locks(
            &MutationPolicy::human_default(),
            DesignLockSet {
                locks: vec![DesignLock {
                    lock_id: "lock.human_courtyard_preservation_boundary_v1".into(),
                    kind: LockKind::HardLock,
                    owner: LockOwner::Human,
                    target: LockTarget::Region {
                        story: Some(0),
                        polygon: vec![[2.0, 2.0], [6.0, 2.0], [6.0, 6.0], [2.0, 6.0]],
                    },
                    reason: Some("Long lock id test".into()),
                }],
            },
        )
        .unwrap();

    let mut transport = HeadlessTransport::attach(
        &mut host,
        None,
        HeadlessOptions {
            write_enabled: false,
            journal_directory: Some(journal_dir),
            file_root: Some(project_dir),
        },
    )
    .unwrap();
    let (target, rev) = target_and_rev(&mut transport);

    // Long lock_id renders cleanly on Plan.
    let plan_png = dir.0.join("long_lock_plan.png");
    let plan_res = call(
        &mut transport,
        "oa_capture_annotated_view",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view_type": "plan",
            "story": 0,
            "overlays": ["human_locks", "room_labels_and_area", "north_arrow_scale"],
            "resolution": "800x600",
            "output_path": plan_png.to_string_lossy()
        })),
    );
    assert_eq!(plan_res["result"]["status"], "rendered", "{plan_res}");
    assert_eq!(plan_res["result"]["annotations_summary"]["human_locks"], 1);
    assert!(
        std::fs::read(&plan_png)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );

    // Annotated North elevation uses optional elevation_side and auto front-fill light.
    let north_ann_png = dir.0.join("north_annotated.png");
    let north_ann = call(
        &mut transport,
        "oa_capture_annotated_view",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view_type": "elevation",
            "elevation_side": "north",
            "resolution": "640x480",
            "output_path": north_ann_png.to_string_lossy()
        })),
    );
    assert_eq!(north_ann["result"]["status"], "rendered", "{north_ann}");
    assert_eq!(north_ann["result"]["elevation_side"], "north");
    let north_ann_luma = mean_foreground_luma(&std::fs::read(&north_ann_png).unwrap());
    assert!(
        north_ann_luma > 90.0,
        "expected front-lit north annotated elevation > 90, got {north_ann_luma:.1}"
    );

    // render_view_snapshot North default vs explicit backlit south sun.
    let north_lit_png = dir.0.join("north_default.png");
    let north_lit = call(
        &mut transport,
        "render_view_snapshot",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view": {"kind": "elevation", "side": "north"},
            "render_style": "shaded",
            "max_width": 640,
            "output_path": north_lit_png.to_string_lossy()
        })),
    );
    assert_eq!(north_lit["result"]["status"], "rendered", "{north_lit}");

    let north_back_png = dir.0.join("north_backlit.png");
    let north_back = call(
        &mut transport,
        "render_view_snapshot",
        Some(json!({
            "target": target,
            "expected_revision": rev,
            "view": {"kind": "elevation", "side": "north"},
            "render_style": "shaded",
            "sun_direction": [0.36, -0.48, 0.80],
            "max_width": 640,
            "output_path": north_back_png.to_string_lossy()
        })),
    );
    assert_eq!(north_back["result"]["status"], "rendered", "{north_back}");

    let lit_luma = mean_foreground_luma(&std::fs::read(&north_lit_png).unwrap());
    let back_luma = mean_foreground_luma(&std::fs::read(&north_back_png).unwrap());
    assert!(
        lit_luma > 90.0,
        "expected default north elevation luminance > 90, got {lit_luma:.1}"
    );
    assert!(
        lit_luma > back_luma + 20.0,
        "expected default north ({lit_luma:.1}) brighter than backlit ({back_luma:.1})"
    );
}

#[test]
fn milestone1_four_pillars_structure_circulation_true_north_and_skylight() {
    use openarchi_core::drafting::{DraftingGeometry, DraftingSpec};
    use openarchi_core::grid_element::GridElementSpec;
    use openarchi_core::program::{StructuralIntent, StructuralSystem};
    use openarchi_core::site::{
        ConstraintSource, SiteConstraints, SiteZoningLimits, SourceCredibility,
    };
    use openarchi_core::skylight::SkylightSpec;
    use openarchi_core::stairs::{StairKind, StairSpec};

    // 1. StructuralIntent validation + legacy JSON lossless deserialization + v66 roundtrip
    let legacy_json = r#"{"spaces":[],"relations":[]}"#;
    let legacy: ProgramGraph = serde_json::from_str(legacy_json).unwrap();
    assert!(legacy.structural_intent.is_none());
    assert!(legacy.is_empty());

    let bad_intent = ProgramGraph {
        structural_intent: Some(StructuralIntent {
            system: Some(StructuralSystem::Frame),
            grid_module_x_m: Some(8.4),
            grid_module_y_m: Some(8.4),
            max_span_m: Some(6.0),
            max_cantilever_m: Some(7.5),
        }),
        ..Default::default()
    };
    let err = bad_intent.validate_consistency(2, None).unwrap_err();
    assert_eq!(err.code, "PROGRAM_STRUCTURAL_INTENT_INVALID");

    let mut project = Project::default();
    project.stories = vec![
        openarchi_core::model::Story {
            id: 0,
            name: "L1".into(),
            elevation: 0.0,
        },
        openarchi_core::model::Story {
            id: 1,
            name: "L2".into(),
            elevation: 3.2,
        },
    ];
    project.program_graph = ProgramGraph {
        spaces: vec![
            ProgramSpace {
                key: "zone.entry".into(),
                label: "Entry".into(),
                story: StoryScope::Story(0),
                category: "public".into(),
                area_target_m2: 24.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Optional,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.upper_atrium".into(),
                label: "Upper Atrium".into(),
                story: StoryScope::Story(1),
                category: "public".into(),
                area_target_m2: 24.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Required, // satisfied by Skylight only
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.south_office".into(),
                label: "South Office".into(),
                story: StoryScope::Story(0),
                category: "work".into(),
                area_target_m2: 24.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Required,
                preferred_orientation: vec!["S".into()], // true north rotated +90 deg -> model -Y is true E
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.gallery".into(),
                label: "Gallery".into(),
                story: StoryScope::Story(0),
                category: "public".into(),
                area_target_m2: 16.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Optional,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
            ProgramSpace {
                key: "zone.service".into(),
                label: "Service".into(),
                story: StoryScope::Story(0),
                category: "service".into(),
                area_target_m2: 16.0,
                area_tolerance_pct: 15.0,
                min_width_m: None,
                max_aspect_ratio: None,
                daylight: DaylightRequirement::Optional,
                preferred_orientation: vec![],
                ceiling_min_m: None,
            },
        ],
        relations: vec![
            ProgramRelation {
                from: "zone.entry".into(),
                to: "zone.gallery".into(),
                kind: RelationKind::Flow,
                flow_class: Some("public".into()),
                weight: Some(1.0),
                max_walk_m: None,
                required: true,
            },
            ProgramRelation {
                from: "zone.service".into(),
                to: "zone.south_office".into(),
                kind: RelationKind::Flow,
                flow_class: Some("service".into()),
                weight: Some(1.0),
                max_walk_m: None,
                required: true,
            },
        ],
        zoning_limits: None,
        structural_intent: Some(StructuralIntent {
            system: Some(StructuralSystem::Frame),
            grid_module_x_m: Some(6.0),
            grid_module_y_m: Some(6.0),
            max_span_m: Some(8.0),
            max_cantilever_m: Some(2.0),
        }),
    };
    project.site_constraints = Some(SiteConstraints {
        plot_polygon: vec![[-2.0, -2.0], [20.0, -2.0], [20.0, 14.0], [-2.0, 14.0]],
        north_angle_deg: Some(90.0),
        setbacks: vec![],
        zoning_limits: SiteZoningLimits {
            max_height_m: 12.0,
            max_far: Some(2.0),
            max_coverage: Some(0.8),
            source: None,
        },
        source: ConstraintSource {
            credibility: SourceCredibility::DesignAssumption,
            source_ref: Some("M1-TEST".into()),
            note: None,
        },
    });

    // Helper zones
    let add_z =
        |p: &mut Project, story: u32, key: &str, name: &str, x0: f64, y0: f64, x1: f64, y1: f64| {
            let id = p.add(
                story,
                Material::Plaster,
                Shape::Zone {
                    spec: ZoneSpec {
                        surface: openarchi_core::zones::surfaces::ZoneSurface::Inherit,
                        purpose: "general".into(),
                        outline: vec![
                            Point::new(x0, y0),
                            Point::new(x1, y0),
                            Point::new(x1, y1),
                            Point::new(x0, y1),
                        ],
                        holes: vec![],
                        height: 3.0,
                        bottom_offset: 0.0,
                        label_position: None,
                    },
                },
            );
            let el = p.elements.iter_mut().find(|e| e.id == id).unwrap();
            el.name = name.into();
            el.semantic_key = Some(key.into());
            id
        };

    // Story 0: cross-shaped plan where choke [4,0]..[8,4] is the sole bridge between
    // entry/gallery (west/east wings) and service/south_office (north/south wings),
    // with no accidental corner-touching shortcuts between wing rooms.
    add_z(&mut project, 0, "zone.entry", "Entry", 0.0, 1.0, 4.0, 3.0);
    add_z(&mut project, 0, "zone.choke", "Choke", 4.0, 0.0, 8.0, 4.0);
    add_z(
        &mut project,
        0,
        "zone.gallery",
        "Gallery",
        8.0,
        1.0,
        12.0,
        3.0,
    );
    add_z(
        &mut project,
        0,
        "zone.service",
        "Service",
        5.0,
        4.0,
        7.0,
        8.0,
    );
    add_z(
        &mut project,
        0,
        "zone.south_office",
        "South Office",
        5.0,
        -4.0,
        7.0,
        0.0,
    );

    // Exterior door on Entry
    let w_entry = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0.0, 1.0),
            end: Point::new(0.0, 3.0),
            thickness: 0.24,
            height: 3.0,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: w_entry,
            kind: OpeningKind::Door,
            width: 1.0,
            height: 2.1,
            sill: 0.0,
            offset: 1.0,
        },
    );

    // Window on model -Y wall of south_office (with north_angle_deg=90, model -Y faces True East, not South!)
    let w_office_y_minus = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(5.0, -4.0),
            end: Point::new(7.0, -4.0),
            thickness: 0.24,
            height: 3.0,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: w_office_y_minus,
            kind: OpeningKind::Window,
            width: 1.2,
            height: 1.4,
            sill: 0.9,
            offset: 1.0,
        },
    );

    // Story 1: upper_atrium connected via Stair from entry, plus isolated upper room
    add_z(
        &mut project,
        1,
        "zone.upper_atrium",
        "Upper Atrium",
        0.0,
        0.0,
        4.0,
        4.0,
    );
    add_z(
        &mut project,
        1,
        "zone.upper_isolated",
        "Upper Isolated",
        12.0,
        12.0,
        16.0,
        16.0,
    );
    project.add(
        0,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                start: Point::new(1.0, 2.0),
                end: Point::new(3.5, 2.0),
                width: 1.0,
                total_rise: 3.2,
                risers: 16,
                slab_thickness: 0.15,
                handrail_height: 1.0,
                kind: StairKind::Straight,
                bottom_offset: 0.0,
            },
        },
    );
    // Skylight directly above upper_atrium -> should satisfy DaylightRequirement::Required
    project.add(
        1,
        Material::Glass,
        Shape::Skylight {
            spec: SkylightSpec {
                center: Point::new(2.0, 2.0),
                width_m: 1.5,
                length_m: 1.5,
                elevation_offset_m: 3.0,
                ..Default::default()
            },
        },
    );

    // Structural elements: grid axis at x=0, ground column at (0,0), upper misaligned column at (2.5, 2.5),
    // long beam (10m > max_span 8m)
    project.add(
        1,
        Material::Concrete,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::GridElement {
                    spec: GridElementSpec {
                        start: Point::new(0.0, -2.0),
                        end: Point::new(0.0, 10.0),
                        label: "A".into(),
                        ..Default::default()
                    },
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    project.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(0.0, 0.0),
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.2,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    let col_mis_id = project.add(
        1,
        Material::Concrete,
        Shape::Column {
            center: Point::new(2.5, 2.5),
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.2,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    project
        .elements
        .iter_mut()
        .find(|e| e.id == col_mis_id)
        .unwrap()
        .semantic_key = Some("col.upper_misaligned".into());
    project.add(
        0,
        Material::Concrete,
        Shape::Beam {
            start: Point::new(0.0, 0.0),
            end: Point::new(10.0, 0.0),
            width: 0.3,
            height: 0.6,
            top_offset: 0.0,
            slant_angle: 0.0,
            arc: None,
        },
    );

    // Save & reload through ProjectStorage (schema_version 66)
    let dir = TempDir::new("m1-pillars");
    let model_file = dir.0.join("m1.openarchi.json");
    let store = default_storage();
    store
        .save_document(&project, &model_file, &new_document_identity())
        .unwrap();
    let parsed: Value = openarchi_core::storage::load_json_value(&model_file).unwrap();
    assert_eq!(parsed["schema_version"], 66);
    assert_eq!(
        parsed["program_graph"]["structural_intent"]["system"],
        "frame"
    );
    let (loaded, _, _) = store.load_document(&model_file).unwrap();
    assert_eq!(
        loaded.program_graph.structural_intent,
        project.program_graph.structural_intent
    );

    // Context briefing includes structural_intent & zone_vs_program_gap
    let ctx_val = openarchi_core::oadp::context::inspect_context(
        &loaded,
        0,
        &openarchi_core::oadp::context::InspectContextParams {
            target: openarchi_core::automation::Target {
                instance_id: "m1".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: 0,
            scope: Some(vec!["skeleton".into()]),
            story_filter: None,
            zone_key: None,
            response_format: openarchi_core::oadp::context::ResponseFormat::Concise,
            max_bytes: None,
        },
        None,
        0,
    )
    .unwrap();
    assert!(ctx_val["bytes"].as_u64().unwrap() <= 4096);
    assert_eq!(
        ctx_val["context"]["skeleton"]["structural_intent"]["max_span_m"],
        8.0
    );
    assert_eq!(
        ctx_val["context"]["skeleton"]["zone_vs_program_gap"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // 7-dimension audit checks
    let audit_val = openarchi_core::oadp::audit::audit_architecture(
        &loaded,
        0,
        &openarchi_core::oadp::audit::AuditArchitectureParams {
            target: openarchi_core::automation::Target {
                instance_id: "m1".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: 0,
            story: None,
            dimensions: None,
            rule_pack: None,
            max_issues: Some(200),
        },
    )
    .unwrap();
    let dims = audit_val["dimensions_checked"].as_array().unwrap();
    assert!(dims.iter().any(|v| v == "structure"), "{audit_val}");
    let issues = audit_val["issues"].as_array().unwrap();
    let has_code = |code: &str, ent: Option<&str>| {
        issues.iter().any(|i| {
            i["code"] == code
                && ent.is_none_or(|e| {
                    i["entities"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|x| x == e))
                })
        })
    };
    assert!(
        !has_code("CIRCULATION_UNREACHABLE_ZONE", Some("zone.upper_atrium")),
        "stair must connect upper_atrium: {issues:?}"
    );
    assert!(
        has_code("CIRCULATION_UNREACHABLE_ZONE", Some("zone.upper_isolated")),
        "isolated upper room must be flagged: {issues:?}"
    );
    assert!(
        has_code("CIRCULATION_FLOW_CLASS_CONFLICT", Some("zone.choke")),
        "shared choke point must warn: {issues:?}"
    );
    assert!(
        !has_code("DAYLIGHT_WINDOW_MISSING", Some("zone.upper_atrium")),
        "skylight must satisfy daylight: {issues:?}"
    );
    assert!(
        has_code("DAYLIGHT_ORIENTATION_MISMATCH", Some("zone.south_office")),
        "true-north rotated window must mismatch S preference: {issues:?}"
    );
    let has_code_with_severity = |code: &str, ent: Option<&str>, severity: &str| {
        issues.iter().any(|i| {
            i["code"] == code
                && i["severity"] == severity
                && ent.is_none_or(|e| {
                    i["entities"]
                        .as_array()
                        .is_some_and(|arr| arr.iter().any(|x| x == e))
                })
        })
    };
    assert!(
        has_code_with_severity(
            "STRUCTURAL_VERTICAL_MISALIGNMENT",
            Some("col.upper_misaligned"),
            "warning"
        ),
        "upper misaligned column must warn: {issues:?}"
    );
    assert!(
        has_code_with_severity("STRUCTURAL_SPAN_EXCEEDED", None, "warning"),
        "10m beam > 8m max_span_m must warn: {issues:?}"
    );
    assert!(
        has_code("STRUCTURAL_OFF_GRID", Some("col.upper_misaligned")),
        "column off grid axis A must warn: {issues:?}"
    );

    // Transfer beam support (lower story or current story) suppresses misalignment warning.
    let mut beam_supported = loaded.clone();
    let col_on_lower_beam = beam_supported.add(
        1,
        Material::Concrete,
        Shape::Column {
            center: Point::new(5.0, 0.2), // within 0.35m of story 0 beam (0,0)->(10,0)
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.2,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    beam_supported
        .elements
        .iter_mut()
        .find(|e| e.id == col_on_lower_beam)
        .unwrap()
        .semantic_key = Some("col.on_lower_beam".into());
    beam_supported.add(
        1,
        Material::Concrete,
        Shape::Beam {
            start: Point::new(2.0, 6.0),
            end: Point::new(8.0, 6.0),
            width: 0.3,
            height: 0.6,
            top_offset: 0.0,
            slant_angle: 0.0,
            arc: None,
        },
    );
    let col_on_same_beam = beam_supported.add(
        1,
        Material::Concrete,
        Shape::Column {
            center: Point::new(5.0, 6.2), // within 0.35m of story 1 beam (2,6)->(8,6)
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.2,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    beam_supported
        .elements
        .iter_mut()
        .find(|e| e.id == col_on_same_beam)
        .unwrap()
        .semantic_key = Some("col.on_same_beam".into());
    let beam_audit = openarchi_core::oadp::audit::audit_architecture(
        &beam_supported,
        0,
        &openarchi_core::oadp::audit::AuditArchitectureParams {
            target: openarchi_core::automation::Target {
                instance_id: "m1-beam".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: 0,
            story: None,
            dimensions: Some(vec!["structure".into()]),
            rule_pack: None,
            max_issues: Some(200),
        },
    )
    .unwrap();
    let beam_issues = beam_audit["issues"].as_array().unwrap();
    assert!(
        !beam_issues.iter().any(|i| {
            i["code"] == "STRUCTURAL_VERTICAL_MISALIGNMENT"
                && i["entities"].as_array().is_some_and(|arr| {
                    arr.iter()
                        .any(|x| x == "col.on_lower_beam" || x == "col.on_same_beam")
                })
        }),
        "transfer-beam-supported columns must not trigger misalignment: {beam_issues:?}"
    );

    // Lower story without any column or support wall skips upper-story column misalignment check.
    let mut no_lower_struct = Project::default();
    no_lower_struct.stories = vec![
        openarchi_core::model::Story {
            id: 0,
            name: "L1".into(),
            elevation: 0.0,
        },
        openarchi_core::model::Story {
            id: 1,
            name: "L2".into(),
            elevation: 3.2,
        },
    ];
    let upper_only_col = no_lower_struct.add(
        1,
        Material::Concrete,
        Shape::Column {
            center: Point::new(4.0, 4.0),
            section: openarchi_core::column::ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.2,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    no_lower_struct
        .elements
        .iter_mut()
        .find(|e| e.id == upper_only_col)
        .unwrap()
        .semantic_key = Some("col.upper_only".into());
    let skip_audit = openarchi_core::oadp::audit::audit_architecture(
        &no_lower_struct,
        0,
        &openarchi_core::oadp::audit::AuditArchitectureParams {
            target: openarchi_core::automation::Target {
                instance_id: "m1-skip".into(),
                project_id: "a".repeat(64),
                document_session_id: 1,
            },
            expected_revision: 0,
            story: None,
            dimensions: Some(vec!["structure".into()]),
            rule_pack: None,
            max_issues: Some(200),
        },
    )
    .unwrap();
    let skip_issues = skip_audit["issues"].as_array().unwrap();
    assert!(
        !skip_issues
            .iter()
            .any(|i| i["code"] == "STRUCTURAL_VERTICAL_MISALIGNMENT"),
        "upper column with empty lower structure must be skipped: {skip_issues:?}"
    );

    // True-north compile_zones_to_bim WWR mapping + human lock hard-reject
    let mut comp_proj = Project::default();
    comp_proj.site_constraints = project.site_constraints.clone(); // north_angle_deg = 90.0
    let z_id = add_z(&mut comp_proj, 0, "zone.rot", "Rot", 0.0, 0.0, 6.0, 5.0);
    let mut host = ApplicationHost::new(comp_proj);
    let target = host.operation_target();
    let comp_res = openarchi_core::oadp::compile::compile_zones_to_bim(
        &mut host.document.editor,
        &openarchi_core::oadp::compile::CompileZonesToBimParams {
            target,
            expected_revision: 0,
            story: Some(0),
            zone_keys: None,
            exterior_wall_thickness_m: 0.24,
            interior_wall_thickness_m: 0.12,
            wall_height_m: Some(3.0),
            // With north_angle_deg = 90.0, model -X (West in model) faces TRUE SOUTH.
            facade_wwr_by_orientation: Some(
                openarchi_core::oadp::compile::FacadeWwrByOrientation {
                    north: Some(0.0),
                    south: Some(0.4),
                    east: Some(0.0),
                    west: Some(0.0),
                },
            ),
            generate_slabs: false,
            slab_thickness_m: 0.2,
            door_width_m: 0.9,
            door_height_m: 2.1,
            window_sill_m: 0.9,
            window_height_m: 1.5,
            dry_run: false,
            idempotency_key: Some("m1-true-north".into()),
        },
    )
    .unwrap();
    assert_eq!(comp_res["summary"]["windows"], 1);
    let win = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| {
            matches!(
                e.shape,
                Shape::Opening {
                    kind: OpeningKind::Window,
                    ..
                }
            )
        })
        .expect("compiled window");
    let Shape::Opening { host_wall, .. } = win.shape else {
        unreachable!()
    };
    let hw = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == host_wall)
        .unwrap();
    let Shape::Wall { start, end, .. } = hw.shape else {
        unreachable!()
    };
    assert!(
        start.x.abs() < 1e-3 && end.x.abs() < 1e-3,
        "expected true-south window on model -X wall, got ({start:?} -> {end:?})"
    );

    // Human lock still hard-rejects compile
    host.document
        .editor
        .set_design_locks(
            &MutationPolicy::human_default(),
            DesignLockSet {
                locks: vec![DesignLock {
                    lock_id: "lock.human_rot".into(),
                    kind: LockKind::HardLock,
                    owner: LockOwner::Human,
                    target: LockTarget::Element {
                        semantic_key: Some("zone.rot".into()),
                        element_id: Some(z_id),
                    },
                    reason: Some("Frozen by human".into()),
                }],
            },
        )
        .unwrap();
    let target2 = host.operation_target();
    let rev2 = host.document.editor.revision;
    let lock_err = openarchi_core::oadp::compile::compile_zones_to_bim(
        &mut host.document.editor,
        &openarchi_core::oadp::compile::CompileZonesToBimParams {
            target: target2,
            expected_revision: rev2,
            story: Some(0),
            zone_keys: None,
            exterior_wall_thickness_m: 0.24,
            interior_wall_thickness_m: 0.12,
            wall_height_m: Some(3.0),
            facade_wwr_by_orientation: None,
            generate_slabs: false,
            slab_thickness_m: 0.2,
            door_width_m: 0.9,
            door_height_m: 2.1,
            window_sill_m: 0.9,
            window_height_m: 1.5,
            dry_run: true,
            idempotency_key: None,
        },
    )
    .unwrap_err();
    assert_eq!(lock_err.code, "DESIGN_LOCK_VIOLATION");
    assert_eq!(lock_err.lock_id.as_deref(), Some("lock.human_rot"));
}
