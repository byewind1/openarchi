mod common;

use openarchi_core::{
    design_brief::{
        DEFAULT_MAX_BYTES, DesignBrief, DesignBriefOptions, build_design_brief,
        to_compact_json_within_budget,
    },
    model::{Material, Point, Project, Shape, Story},
    model_audit::AuditProfile,
    program::{Area, AreaBasis, AreaUnit, Mapping, Program, ProgramSheet, Requirement, Values},
    site::{
        LengthUnit, SiteContext,
        boundary::{BoundaryOrigin, Placement, SiteBoundary},
    },
    zones::{ZoneSpec, surfaces::ZoneSurface},
};
use std::time::Instant;

fn rect(origin: (f64, f64), width: f64, depth: f64) -> Vec<Point> {
    vec![
        Point::new(origin.0, origin.1),
        Point::new(origin.0 + width, origin.1),
        Point::new(origin.0 + width, origin.1 + depth),
        Point::new(origin.0, origin.1 + depth),
    ]
}

fn add_slab(project: &mut Project, story: u32, origin: (f64, f64), width: f64, depth: f64) -> u64 {
    project.add(
        story,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(origin.0, origin.1),
            max: Point::new(origin.0 + width, origin.1 + depth),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    )
}

fn add_zone(
    project: &mut Project,
    story: u32,
    origin: (f64, f64),
    width: f64,
    depth: f64,
    name: &str,
) -> u64 {
    let id = project.add(
        story,
        Material::Concrete,
        Shape::Zone {
            spec: ZoneSpec {
                surface: ZoneSurface::Inherit,
                purpose: "office".into(),
                outline: rect(origin, width, depth),
                holes: vec![],
                height: 3.0,
                bottom_offset: 0.0,
                label_position: None,
            },
        },
    );
    element_mut(project, id).name = name.into();
    id
}

fn element_mut<'a>(project: &'a mut Project, id: u64) -> &'a mut openarchi_core::model::Element {
    project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .expect("element exists")
}

fn program_with_target(m2: f64) -> Program {
    let values = Values {
        label: "Office".into(),
        scope: "work".into(),
        note: String::new(),
        quantity: 1,
        area: Area::Known { m2 },
    };
    Program {
        sheets: vec![ProgramSheet {
            id: "sheet-1".into(),
            name: "Requirements".into(),
            source_sha256: "c".repeat(64),
            mapping: Mapping {
                sheet: "Program".into(),
                first_row: 1,
                last_row: 1,
                key_column: 1,
                label_column: 2,
                area_column: Some(3),
                quantity_column: None,
                scope_column: None,
                note_column: None,
                area_unit: AreaUnit::SquareMetre,
                area_basis: AreaBasis::RowTotal,
            },
            rows: vec![Requirement {
                key: "office".into(),
                source_row: 1,
                values: values.clone(),
                imported: values,
            }],
            blank_rows: vec![],
        }],
    }
}

fn attach_site_square(project: &mut Project, side: f64) -> u64 {
    let id = project.add(
        0,
        Material::Concrete,
        Shape::Polyline {
            points: vec![
                Point::new(0.0, 0.0),
                Point::new(side, 0.0),
                Point::new(side, side),
                Point::new(0.0, side),
                Point::new(0.0, 0.0),
            ],
            arcs: vec![],
        },
    );
    project.site = SiteContext {
        boundary: Some(SiteBoundary {
            name: "Synthetic site".into(),
            element_id: id,
            origin: BoundaryOrigin {
                source_sha256: "a".repeat(64),
                entity_handle: "A1".into(),
                record_sha256: "b".repeat(64),
                unit: LengthUnit::Metre,
                placement: Placement::ModelAxes,
                centerline_width_native: None,
            },
            imported_outline_m: vec![[0.0, 0.0], [side, 0.0], [side, side], [0.0, side]],
        }),
        ..Default::default()
    };
    id
}

fn approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-6,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn synthetic_site_three_floors_rooms_program_and_locks_are_exact() {
    let mut project = Project::default();
    project.name = "D7 P7-A synthetic".into();
    attach_site_square(&mut project, 40.0);
    for story in 0..3 {
        add_slab(&mut project, story, (0.0, 0.0), 20.0, 10.0);
    }
    let living = add_zone(&mut project, 0, (0.0, 0.0), 10.0, 5.0, "Living");
    let study = add_zone(&mut project, 0, (10.0, 0.0), 10.0, 3.0, "Study");
    project.program = program_with_target(100.0);

    element_mut(&mut project, living).semantic_key = Some("space.living".into());
    element_mut(&mut project, living).manual_lock = true;
    element_mut(&mut project, living).scope = Some("interior".into());
    element_mut(&mut project, study).semantic_key = Some("space.study".into());
    element_mut(&mut project, study).scope = Some("interior".into());
    project.validate().expect("synthetic project is valid");

    let brief = build_design_brief(&project, 42, &DesignBriefOptions::default());
    assert_eq!(brief.project.name, "D7 P7-A synthetic");
    assert_eq!(brief.project.revision, 42);
    assert_eq!(brief.project.branch_count, 0);
    assert!(brief.project.active_branch.is_none());

    approx(brief.metrics.site_area_m2.unwrap(), 1600.0);
    approx(brief.metrics.footprint_area_m2, 200.0);
    assert_eq!(brief.metrics.footprint_basis, "ground_slab_union");
    approx(brief.metrics.gross_floor_area_m2, 600.0);
    approx(brief.metrics.building_coverage.unwrap(), 0.125);
    approx(brief.metrics.floor_area_ratio.unwrap(), 0.375);
    approx(brief.metrics.net_zone_area_m2, 80.0);
    approx(brief.metrics.unassigned_area_m2.unwrap(), 520.0);
    approx(brief.metrics.program_target_m2.unwrap(), 100.0);
    approx(brief.metrics.program_delta_m2.unwrap(), -20.0);

    assert_eq!(brief.stories.len(), 3);
    let ground = &brief.stories[0];
    assert_eq!(ground.id, 0);
    approx(ground.elevation_m, 0.0);
    approx(ground.height_m, 3.2);
    assert_eq!(ground.element_count, 4);
    approx(ground.zone_area_m2, 80.0);

    assert_eq!(brief.governance.total_elements, 6);
    assert_eq!(brief.governance.semantic_key_count, 2);
    assert_eq!(brief.governance.manual_lock_count, 1);
    assert_eq!(brief.governance.scopes.get("interior"), Some(&2));
    assert_eq!(
        brief.governance.locked_keys_sample,
        vec!["space.living".to_string()]
    );
    assert_eq!(brief.audit.profile, "standard");
    assert!(!brief.truncated);

    let json = to_compact_json_within_budget(&brief, DEFAULT_MAX_BYTES);
    eprintln!(
        "design_brief synthetic: elements={} compact_bytes={}",
        project.elements.len(),
        json.len()
    );
    assert!(json.len() <= DEFAULT_MAX_BYTES);
    let decoded: DesignBrief = serde_json::from_str(&json).expect("compact JSON round-trips");
    assert!(!decoded.truncated);
    approx(decoded.metrics.gross_floor_area_m2, 600.0);
}

#[test]
fn without_site_boundary_ratios_are_none_and_finite() {
    let mut project = Project::default();
    for story in 0..3 {
        add_slab(&mut project, story, (0.0, 0.0), 12.0, 8.0);
    }
    add_zone(&mut project, 0, (0.0, 0.0), 6.0, 4.0, "Lobby");

    let brief = build_design_brief(&project, 7, &DesignBriefOptions::default());
    assert!(brief.metrics.site_area_m2.is_none());
    assert!(brief.metrics.building_coverage.is_none());
    assert!(brief.metrics.floor_area_ratio.is_none());
    approx(brief.metrics.footprint_area_m2, 96.0);
    approx(brief.metrics.gross_floor_area_m2, 288.0);

    let json = to_compact_json_within_budget(&brief, DEFAULT_MAX_BYTES);
    eprintln!(
        "design_brief no-site: elements={} compact_bytes={}",
        project.elements.len(),
        json.len()
    );
    assert!(!json.contains("NaN"));
    assert!(!json.contains("Infinity"));
    let decoded: DesignBrief = serde_json::from_str(&json).expect("compact JSON round-trips");
    for value in [
        decoded.metrics.footprint_area_m2,
        decoded.metrics.gross_floor_area_m2,
        decoded.metrics.net_zone_area_m2,
        decoded.metrics.unassigned_area_m2.unwrap(),
    ] {
        assert!(value.is_finite());
    }
}

#[test]
fn stress_project_folds_structurally_under_budget_without_losing_metrics() {
    let mut project = Project::default();
    project.name = "D7 P7-A stress".into();
    for id in 0..12u32 {
        project.stories.push(Story {
            id: 10 + id,
            name: format!("Level {id:02} with an intentionally long storey name"),
            elevation: f64::from(id) * 3.0,
        });
    }
    attach_site_square(&mut project, 200.0);

    let mut locked = 0usize;
    for index in 0..250u32 {
        let story = 10 + index % 12;
        let x = f64::from(index % 15) * 11.0;
        let y = f64::from((index / 15) % 15) * 11.0;
        let slab = add_slab(&mut project, story, (x, y), 10.0, 10.0);
        let element = element_mut(&mut project, slab);
        element.semantic_key = Some(format!("{}-{index:04}", "slab.key".repeat(7)));
        if index % 2 == 0 {
            element.manual_lock = true;
            locked += 1;
        }
        element.scope = Some(format!(
            "scope-{index:02}-{}-{}",
            "residential-block".repeat(2),
            index
        ));
    }
    for index in 0..160u32 {
        let wall = project.add(
            11,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(f64::from(index), 0.0),
                end: Point::new(f64::from(index) + 0.1, 0.0),
                thickness: 0.2,
                height: 3.0,
            },
        );
        let element = element_mut(&mut project, wall);
        element.semantic_key = Some(format!("{}-wall-{index:04}", "fragment.key".repeat(5)));
        element.manual_lock = true;
        element.scope = Some(format!("scope-walls-{index:02}"));
    }
    for index in 0..40u32 {
        let zone = add_zone(
            &mut project,
            10,
            (f64::from(index) * 2.0, 0.0),
            1.8,
            1.8,
            &format!("Room {index:02} with a deliberately verbose long name"),
        );
        element_mut(&mut project, zone).scope = Some(format!("scope-room-{index:02}"));
    }
    assert!(project.elements.len() >= 400);

    let options = DesignBriefOptions {
        audit_profile: Some(AuditProfile::Core),
        active_branch: Some("w7-brief".into()),
        branch_count: 3,
        ..Default::default()
    };
    let brief = build_design_brief(&project, 99, &options);
    assert!(brief.governance.manual_lock_count >= locked);
    assert!(brief.audit.warning_count > 0);

    let full = serde_json::to_string(&brief).unwrap();
    assert!(
        full.len() > DEFAULT_MAX_BYTES,
        "stress fixture must exceed the budget, got {}",
        full.len()
    );

    let json = to_compact_json_within_budget(&brief, DEFAULT_MAX_BYTES);
    eprintln!(
        "design_brief stress: elements={} full_bytes={} compact_bytes={}",
        project.elements.len(),
        full.len(),
        json.len()
    );
    assert!(
        json.len() <= DEFAULT_MAX_BYTES,
        "compact brief must fit 4096 B, got {}",
        json.len()
    );
    let decoded: DesignBrief = serde_json::from_str(&json).expect("folded JSON round-trips");
    assert!(decoded.truncated);
    approx(decoded.metrics.site_area_m2.unwrap(), 40000.0);
    assert!(decoded.metrics.gross_floor_area_m2 > 0.0);
    assert!(decoded.metrics.building_coverage.is_some());
    assert!(decoded.metrics.floor_area_ratio.is_some());
    assert_eq!(decoded.project.revision, 99);
    assert_eq!(decoded.project.active_branch.as_deref(), Some("w7-brief"));
    assert_eq!(decoded.project.branch_count, 3);
}

#[test]
fn benchmark_reports_bytes_and_latency_on_equivalent_project() {
    let project = common::legacy_villa_98();
    let start = Instant::now();
    let brief = build_design_brief(&project, 1, &DesignBriefOptions::default());
    let json = to_compact_json_within_budget(&brief, DEFAULT_MAX_BYTES);
    let elapsed = start.elapsed();
    eprintln!(
        "design_brief benchmark: elements={} bytes={} truncated={} elapsed_ms={:.3}",
        project.elements.len(),
        json.len(),
        brief.truncated,
        elapsed.as_secs_f64() * 1000.0
    );
    assert!(json.len() <= DEFAULT_MAX_BYTES);
    let decoded: DesignBrief = serde_json::from_str(&json).expect("benchmark JSON round-trips");
    assert_eq!(decoded.project.revision, 1);
}
