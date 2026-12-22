//! W5 track 1 (P5-C) acceptance: native U/L turn ramps with a seamless
//! half-platform and real U/L plan outline, the automation `Geometry::Wall`
//! `reference_line` alignment, and the strict native document v64 gate.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_registry::NativeBatch,
    derivation_cache::DerivationCache,
    derived_geometry::inspect_closed_surface,
    editor::Editor,
    model::{Material, ModelAdapter, Point, Project, Shape},
    ramp::{RampKind, RampSpec},
    ramp_geometry,
    storage::JsonAdapter,
    view_snapshot::{self, RenderStyle, Request, View},
    wall::WallReferenceLine,
    wall_solid,
};
use serde_json::{Value, json};
use std::path::PathBuf;

fn polygon_area(points: &[Point]) -> f64 {
    let mut sum = 0.;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        sum += a.x * b.y - b.x * a.y;
    }
    (sum * 0.5).abs()
}

fn u_turn_gap_spec() -> RampSpec {
    RampSpec {
        start: Point::new(0., 0.),
        end: Point::new(4.0, 6.0),
        width: 1.3,
        bottom_offset: 0.,
        total_rise: 3.0,
        slab_thickness: 0.18,
        side_wall_height: 0.,
        side_wall_thickness: 0.1,
        kind: RampKind::UTurn,
        landing_depth: None,
    }
}

fn u_turn_tight_spec() -> RampSpec {
    RampSpec {
        start: Point::new(6.0, 0.),
        end: Point::new(8.6, 6.0),
        width: 1.3,
        bottom_offset: 0.,
        total_rise: 3.0,
        slab_thickness: 0.18,
        side_wall_height: 0.,
        side_wall_thickness: 0.1,
        kind: RampKind::UTurn,
        landing_depth: None,
    }
}

fn l_turn_spec() -> RampSpec {
    RampSpec {
        start: Point::new(11.0, 0.),
        end: Point::new(17.0, 4.0),
        width: 1.3,
        bottom_offset: 0.,
        total_rise: 2.6,
        slab_thickness: 0.18,
        side_wall_height: 0.,
        side_wall_thickness: 0.1,
        kind: RampKind::LTurn,
        landing_depth: None,
    }
}

fn unique_top_heights(spec: &RampSpec, base: f64) -> Vec<f64> {
    let snapshot = ramp_geometry::snapshot(spec, base).expect("turn ramp snapshot");
    let mut heights: Vec<f64> = snapshot
        .source
        .triangles
        .iter()
        .flatten()
        .map(|p| (p.z * 1e9).round() / 1e9)
        .collect();
    heights.sort_by(|a, b| a.total_cmp(b));
    heights.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    heights
}

#[test]
fn ul_turn_ramps_are_closed_with_seamless_half_platform_and_true_outline() {
    let base = 2.0;
    for (kind, spec, expected_min_outline) in [
        (RampKind::UTurn, u_turn_gap_spec(), 8_usize),
        (RampKind::LTurn, l_turn_spec(), 6_usize),
    ] {
        spec.validate().unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        let snapshot =
            ramp_geometry::snapshot(&spec, base).unwrap_or_else(|e| panic!("{kind:?}: {e}"));

        let metrics = inspect_closed_surface(&snapshot.source.triangles)
            .unwrap_or_else(|e| panic!("{kind:?}: {e}"));
        assert!(
            (metrics.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8,
            "{kind:?}: volume {} vs {}",
            metrics.signed_volume_m3,
            spec.material_volume_m3()
        );
        assert_eq!(
            snapshot.source.plan_outline.len(),
            expected_min_outline,
            "{kind:?}: clean U/L outline points"
        );
        assert!(
            (polygon_area(&snapshot.source.plan_outline) - spec.plan_area_m2()).abs() < 1e-6,
            "{kind:?}: outline area {} vs plan area {}",
            polygon_area(&snapshot.source.plan_outline),
            spec.plan_area_m2()
        );
        assert!((snapshot.plan_area_m2 - spec.plan_area_m2()).abs() < 1e-9);
        assert!((snapshot.material_volume_m3 - spec.material_volume_m3()).abs() < 1e-9);

        // Seamless half-platform holds mid rise as a flat top between the start
        // slab face and the end top.
        let mid = base + (spec.slab_thickness + spec.total_rise) * 0.5;
        let heights = unique_top_heights(&spec, base);
        let has = |value: f64| heights.iter().any(|h| (h - value).abs() < 1e-6);
        assert!(
            has(base + spec.slab_thickness),
            "{kind:?}: start top missing"
        );
        assert!(has(mid), "{kind:?}: half-platform top {mid} missing");
        assert!(has(base + spec.total_rise), "{kind:?}: end top missing");
        assert!(snapshot.source.has_slope_arrow, "{kind:?}: slope arrow");
    }
}

#[test]
fn tight_u_turn_flush_double_run_is_a_clean_closed_rectangle() {
    let spec = u_turn_tight_spec();
    spec.validate().expect("tight double-run is valid");
    let snapshot = ramp_geometry::snapshot(&spec, 0.0).unwrap();
    let metrics = inspect_closed_surface(&snapshot.source.triangles).unwrap();
    assert!((metrics.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8);
    // The flush double-run has no courtyard notch: a plain bounding rectangle.
    assert_eq!(snapshot.source.plan_outline.len(), 4);
    assert!((polygon_area(&snapshot.source.plan_outline) - spec.plan_area_m2()).abs() < 1e-6);
    // Outline + landing split + centre divider + two arrows.
    assert!(snapshot.source.plan_paths.len() >= 4);
}

#[test]
fn landing_depth_resizes_the_half_platform_without_breaking_the_body() {
    let default = u_turn_gap_spec();
    let shallow = RampSpec {
        landing_depth: Some(1.9),
        ..default.clone()
    };
    assert!(shallow.validate().is_ok());
    assert!(default.plan_area_m2() < shallow.plan_area_m2());
    let snapshot = ramp_geometry::snapshot(&shallow, 0.0).unwrap();
    let metrics = inspect_closed_surface(&snapshot.source.triangles).unwrap();
    assert!((metrics.signed_volume_m3 - shallow.material_volume_m3()).abs() < 1e-8);
}

#[test]
fn ramp_plan_outline_queries_return_the_real_ul_footprint() {
    for (kind, spec, expected_points) in [
        (RampKind::UTurn, u_turn_gap_spec(), 8_usize),
        (RampKind::UTurn, u_turn_tight_spec(), 4_usize),
        (RampKind::LTurn, l_turn_spec(), 6_usize),
    ] {
        let mut project = Project::default();
        let id = project.add(0, Material::Concrete, Shape::Ramp { spec: spec.clone() });
        let element = project.elements.iter().find(|e| e.id == id).unwrap();
        let direct = openarchi_core::geometry::element_plan_outline(&project, element);
        assert_eq!(
            direct.len(),
            expected_points,
            "{kind:?}: element_plan_outline points"
        );
        assert!(
            (polygon_area(&direct) - spec.plan_area_m2()).abs() < 1e-6,
            "{kind:?}: element_plan_outline area {} vs {}",
            polygon_area(&direct),
            spec.plan_area_m2()
        );

        let mut cache = DerivationCache::default();
        let mut read = cache.read(&project, 0, 0).unwrap();
        let cached = read.batch(&[id], Some(0)).plan_outline(id).unwrap();
        assert_eq!(
            cached.len(),
            expected_points,
            "{kind:?}: DerivationCache plan_outline points"
        );
        assert!(
            (polygon_area(&cached) - spec.plan_area_m2()).abs() < 1e-6,
            "{kind:?}: DerivationCache plan_outline area {} vs {}",
            polygon_area(&cached),
            spec.plan_area_m2()
        );
        // Never a bounding-box stand-in for the gapped double-run.
        if expected_points > 4 {
            assert_ne!(cached.len(), 4, "{kind:?}: must not be a 4-point box");
        }
    }
}

#[test]
fn turn_ramps_open_v64_and_straight_flights_stay_v61() {
    let mut straight = Project::default();
    straight.add(
        0,
        Material::Concrete,
        Shape::Ramp {
            spec: RampSpec::default(),
        },
    );
    let straight_bytes = JsonAdapter.export(&straight).unwrap();
    let straight_wire: Value = serde_json::from_slice(&straight_bytes).unwrap();
    assert_eq!(straight_wire["schema_version"], 61);
    let straight_ramp = straight_wire["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["shape"]["kind"] == "Ramp")
        .expect("straight ramp serialised");
    assert!(
        straight_ramp["shape"]["spec"].get("kind").is_none(),
        "straight ramp must not serialise the turn kind: {straight_ramp}"
    );

    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Ramp {
            spec: u_turn_gap_spec(),
        },
    );
    let bytes = JsonAdapter.export(&project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 64, "turn ramp opens v64");
    let ramp_wire = wire["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["shape"]["kind"] == "Ramp")
        .expect("turn ramp serialised");
    assert_eq!(ramp_wire["shape"]["spec"]["kind"], "u_turn");
    assert_eq!(
        JsonAdapter.import(&bytes).unwrap(),
        project,
        "v64 roundtrip"
    );

    for stale in [63_u64, 61] {
        let mut bad = wire.clone();
        bad["schema_version"] = json!(stale);
        assert!(
            JsonAdapter
                .import(&serde_json::to_vec(&bad).unwrap())
                .is_err(),
            "a v{stale} claim must be rejected for a turn ramp"
        );
    }
    let mut over_claim = wire.clone();
    over_claim["elements"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|e| e["shape"]["kind"] == "Ramp")
        .unwrap()["shape"]["spec"]["kind"] = json!("straight");
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&over_claim).unwrap())
            .is_err(),
        "v64 must require an actual turn ramp"
    );
}

#[test]
fn placing_a_turn_ramp_is_one_undoable_transaction() {
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let id = editor.place_ramp(u_turn_gap_spec()).unwrap();
    assert!(matches!(
        editor.project.elements[0].shape,
        Shape::Ramp { .. }
    ));
    assert_eq!(editor.project.elements[0].id, id);
    let placed = editor.project.clone();
    editor.undo();
    assert_eq!(
        editor.project, before,
        "undo removes the turn ramp transaction"
    );
    editor.redo();
    assert_eq!(
        editor.project, placed,
        "redo restores the turn ramp exactly"
    );
}

fn wall_reference_line(id: u64, project: &Project) -> WallReferenceLine {
    project
        .elements
        .iter()
        .find(|e| e.id == id)
        .expect("wall present")
        .wall_settings
        .as_ref()
        .map(|s| s.geometry.reference_line)
        .unwrap_or(WallReferenceLine::Center)
}

fn wall_geometry(reference_line: Option<&str>, omit_reference: bool) -> Value {
    let mut geometry = json!({
        "type": "wall",
        "start": {"x": 0., "y": 0.},
        "end": {"x": 4., "y": 0.},
        "thickness": 0.2,
        "height": 3.0
    });
    if let Some(line) = reference_line
        && !omit_reference
    {
        geometry["reference_line"] = json!(line);
    }
    geometry
}

fn commit_wall(editor: &mut Editor, geometry: Value, label: &str) -> u64 {
    let batch: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [{
            "name": "w",
            "story": 0,
            "layer": 1,
            "material": "concrete",
            "geometry": geometry
        }]
    }))
    .unwrap();
    let lowered = batch.lower(editor).unwrap();
    let revision = editor.revision;
    let prepared = editor.prepare_batch_change(revision, &lowered).unwrap();
    let receipt = editor.commit_change(label, &prepared).unwrap();
    receipt.resolved_references["w"]
}

fn wall_bounds_y(project: &Project, id: u64) -> (f64, f64) {
    let wall = project.elements.iter().find(|e| e.id == id).unwrap();
    let derived = wall_solid::derive(project, wall).expect("wall derives");
    let ys = derived
        .geometry
        .mesh
        .triangles
        .iter()
        .flatten()
        .map(|p| p.y);
    (
        ys.clone().fold(f64::INFINITY, f64::min),
        ys.fold(f64::NEG_INFINITY, f64::max),
    )
}

#[test]
fn automation_wall_reference_line_aligns_real_mesh_bounds_and_defaults_to_center() {
    for (line, expected) in [
        (None, (-0.1, 0.1)),
        (Some("inside"), (-0.2, 0.0)),
        (Some("outside"), (0.0, 0.2)),
    ] {
        let mut editor = Editor::new(Project::default());
        let id = commit_wall(
            &mut editor,
            wall_geometry(line, false),
            &format!("wall-{}", line.unwrap_or("center")),
        );
        let expected_line = match line {
            None => WallReferenceLine::Center,
            Some("inside") => WallReferenceLine::Inside,
            Some("outside") => WallReferenceLine::Outside,
            _ => unreachable!(),
        };
        assert_eq!(wall_reference_line(id, &editor.project), expected_line);
        let (min_y, max_y) = wall_bounds_y(&editor.project, id);
        assert!(
            (min_y - expected.0).abs() < 1e-6,
            "{line:?}: min_y {min_y} vs {}",
            expected.0
        );
        assert!(
            (max_y - expected.1).abs() < 1e-6,
            "{line:?}: max_y {max_y} vs {}",
            expected.1
        );
    }
}

#[test]
fn omitting_reference_line_on_update_resets_alignment_to_center() {
    let mut editor = Editor::new(Project::default());
    let id = commit_wall(
        &mut editor,
        wall_geometry(Some("outside"), false),
        "wall-outside",
    );
    assert_eq!(
        wall_reference_line(id, &editor.project),
        WallReferenceLine::Outside
    );
    let (min_y, max_y) = wall_bounds_y(&editor.project, id);
    assert!((min_y - 0.0).abs() < 1e-6 && (max_y - 0.2).abs() < 1e-6);

    // A controlled update that omits reference_line must reset to centre.
    let update: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [{
            "operation": "update",
            "target": {"kind": "existing", "value": id},
            "geometry": wall_geometry(Some("outside"), true)
        }]
    }))
    .unwrap();
    let lowered = update.lower(&editor).unwrap();
    let prepared = editor
        .prepare_batch_change(editor.revision, &lowered)
        .unwrap();
    editor.commit_change("wall-reset", &prepared).unwrap();
    assert_eq!(
        wall_reference_line(id, &editor.project),
        WallReferenceLine::Center
    );
    let (min_y, max_y) = wall_bounds_y(&editor.project, id);
    assert!(
        (min_y - -0.1).abs() < 1e-6 && (max_y - 0.1).abs() < 1e-6,
        "body re-centres after the field is omitted: {min_y}..{max_y}"
    );
}

fn acceptance_scene() -> Project {
    let mut project = Project::default();
    for spec in [u_turn_gap_spec(), u_turn_tight_spec(), l_turn_spec()] {
        project.add(0, Material::WhitePlaster, Shape::Ramp { spec });
    }
    for (start, end, line) in [
        (Point::new(0., -2.), Point::new(4., -2.), None),
        (
            Point::new(6., -2.),
            Point::new(8.6, -2.),
            Some(WallReferenceLine::Inside),
        ),
        (
            Point::new(11., -2.),
            Point::new(17., -2.),
            Some(WallReferenceLine::Outside),
        ),
    ] {
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start,
                end,
                thickness: 0.2,
                height: 3.0,
            },
        );
        if let Some(reference_line) = line {
            project
                .elements
                .iter_mut()
                .find(|e| e.id == id)
                .unwrap()
                .wall_settings
                .as_mut()
                .unwrap()
                .geometry
                .reference_line = reference_line;
        }
    }
    project
}

#[test]
fn acceptance_pngs_render_plan_and_shaded_axon() {
    let out_dir = common::repo_root().join("target/p5-c-acceptance");
    std::fs::create_dir_all(&out_dir).unwrap();
    let project = acceptance_scene();
    project.validate().expect("acceptance scene validates");
    let host = ApplicationHost::new(project.clone());
    let target = host.operation_target();
    let crop = Some([-1.5, -3.5, 18.5, 7.5]);

    let plan_path = out_dir.join("p5-c-ramps-plan.png");
    let plan = view_snapshot::render(
        &host.document.editor.project,
        &Request {
            target: target.clone(),
            expected_revision: 0,
            view: View::Plan {
                story: 0,
                crop_m: crop,
                scale: Some(100),
            },
            output_path: plan_path.to_string_lossy().to_string(),
            max_width: Some(1600),
            render_style: RenderStyle::Line,
            crop: None,
            sun_direction: None,
            shadows: None,
            show_zones: false,
        },
    )
    .expect("plan renders");
    assert_eq!(plan["status"], "rendered");

    let axon_path = out_dir.join("p5-c-ramps-axon.png");
    let axon = view_snapshot::render(
        &host.document.editor.project,
        &Request {
            target,
            expected_revision: 0,
            view: View::Axon3d {
                origin_m: None,
                view_direction: Some([-0.85, 1.15, -0.45]),
                crop_m: crop,
                scale: None,
            },
            output_path: axon_path.to_string_lossy().to_string(),
            max_width: Some(1600),
            render_style: RenderStyle::Shaded,
            crop: None,
            sun_direction: None,
            shadows: None,
            show_zones: false,
        },
    )
    .expect("shaded axon renders");
    assert_eq!(axon["status"], "rendered");

    for path in [&plan_path, &axon_path] {
        let meta = std::fs::metadata(path).unwrap();
        assert!(meta.len() > 4_000, "{} looks empty", path.display());
    }
}
