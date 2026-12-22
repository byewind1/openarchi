#![cfg(unix)]
//! M2 acceptance: native Ramp, structural GridElement output/SDK and shaded snapshot.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation::Target,
    automation_ipc::Endpoint,
    column::ColumnSection,
    derivation_cache::DerivationCache,
    drafting::{DraftingGeometry, DraftingSpec, DraftingStyle},
    editor::Editor,
    grid_element::{GridElementSpec, GridLinePattern},
    model::{Material, ModelAdapter, Point, Project, Shape},
    morph::MorphSpec,
    publication::{self, LayerState, Primitive, SavedView},
    ramp::RampSpec,
    ramp_geometry,
    schedule::{self, ScheduleDefinition},
    scripting, storage,
    view_snapshot::{self, ElevationSide, RenderStyle, Request, View},
    viewpoint_projections::{
        ElevationSpec, ElevationViewpoint, LookSide, SectionSpec, SectionViewpoint,
        derive_elevation, derive_section,
    },
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn repo() -> PathBuf {
    common::repo_root()
}
fn acceptance_dir() -> PathBuf {
    let dir = repo().join("target/m2-acceptance");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn ramp_spec() -> RampSpec {
    RampSpec {
        start: Point::new(1., 2.),
        end: Point::new(9., 2.),
        width: 1.5,
        bottom_offset: 0.2,
        total_rise: 1.5,
        slab_thickness: 0.18,
        side_wall_height: 0.8,
        side_wall_thickness: 0.1,
        ..Default::default()
    }
}

fn v60_fixture() -> Project {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(4., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    let fingerprint = openarchi_core::automation_journal::canonical_hash(
        project.elements.iter().find(|e| e.id == wall).unwrap(),
    )
    .unwrap();
    let text = "v60 fixture source";
    let mut outputs = BTreeMap::new();
    outputs.insert("wall".to_string(), wall);
    let mut fingerprints = BTreeMap::new();
    fingerprints.insert("wall".to_string(), fingerprint);
    project.script_records.push(scripting::Record {
        source: scripting::Source {
            version: 2,
            run_id: "3".repeat(64),
            source: text.into(),
            source_sha256: sha256(text.as_bytes()),
            parameters: json!({}),
            input_sha256: "a".repeat(64),
            assumptions: vec![],
            base_run_id: None,
            update_policy: None,
        },
        outputs,
        fingerprints,
        skipped_user_modified: vec![],
        removed_keys: vec![],
    });
    project
}

#[test]
fn ramp_endpoints_volume_schedule_v61_and_undo_redo() {
    let spec = ramp_spec();
    let base = 3.2;
    let snap = ramp_geometry::snapshot(&spec, base).unwrap();
    let under_base = base + spec.bottom_offset;
    let min_z = snap
        .source
        .triangles
        .iter()
        .flatten()
        .map(|p| p.z)
        .fold(f64::INFINITY, f64::min);
    let max_z = snap
        .source
        .triangles
        .iter()
        .flatten()
        .map(|p| p.z)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!(
        (min_z - under_base).abs() < 1e-9,
        "start underside must meet base exactly: {min_z} vs {under_base}"
    );
    assert!(min_z >= under_base - 1e-9, "ramp must not spike below base");
    assert!(
        (snap.source.section[2][1] - spec.total_rise).abs() < 1e-9,
        "end slab top must reach total_rise: {:?}",
        snap.source.section
    );
    assert!(
        (max_z - (under_base + spec.total_rise + spec.side_wall_height)).abs() < 1e-9,
        "side-wall top must be the total top"
    );
    assert!(snap.source.has_slope_arrow);
    assert_eq!(snap.source.plan_paths.len(), 3, "outline + shaft + head");
    let metrics =
        openarchi_core::derived_geometry::inspect_closed_surface(&snap.source.triangles).unwrap();
    assert!((metrics.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-8);

    let mut project = Project::default();
    let ramp = project.add(
        1,
        Material::WhitePlaster,
        Shape::Ramp { spec: spec.clone() },
    );
    assert_eq!(project.elements[0].kind(), "Ramp");
    let definition = ScheduleDefinition {
        name: "M2 ramps".into(),
        kinds: vec!["Ramp".into()],
        stories: vec![1],
    };
    definition.validate(&project).unwrap();
    let mut cache = DerivationCache::default();
    let mut read = cache.read(&project, 0, 0).unwrap();
    let table = schedule::table(&project, &definition, |e| {
        schedule::quantities_from_source(read.source(e.id).unwrap().source.as_ref())
    });
    assert_eq!(table.rows.len(), 1);
    assert_eq!(table.rows[0].kind, "Ramp");
    assert_eq!(table.rows[0].area_m2, Some(spec.plan_area_m2()));
    assert_eq!(table.rows[0].volume_m3, Some(spec.material_volume_m3()));
    let roof_only = ScheduleDefinition {
        name: "Not ramps".into(),
        kinds: vec!["Roof".into()],
        stories: vec![],
    };
    assert!(schedule::matching_elements(&project, &roof_only).is_empty());
    assert_eq!(ramp, project.elements[0].id);

    // Save/load through the real format gate and exercise undo/redo.
    let mut editor = Editor::new(Project::default());
    let before = editor.project.clone();
    let id = editor.place_ramp(spec.clone()).unwrap();
    assert!(matches!(
        editor.project.elements[0].shape,
        Shape::Ramp { .. }
    ));
    assert_eq!(editor.project.elements[0].id, id);
    let placed = editor.project.clone();
    editor.undo();
    assert_eq!(
        editor.project, before,
        "Undo must remove the ramp transaction"
    );
    editor.redo();
    assert_eq!(editor.project, placed, "Redo must restore the ramp exactly");
    let path = acceptance_dir().join("m2-ramp-v61-roundtrip.json");
    storage::save_document(&placed, &path, editor.project_identity()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 61);
    let reopened = Editor::from_stored_document(&path).unwrap().project;
    assert_eq!(reopened, placed, "v61 ramp document must roundtrip exactly");

    // Old v60 documents stay byte-identical; Ramp is the only v61 reason.
    let v60 = v60_fixture();
    let v60_bytes = storage::JsonAdapter.export(&v60).unwrap();
    let old_wire: Value = serde_json::from_slice(&v60_bytes).unwrap();
    assert_eq!(old_wire["schema_version"], 60);
    assert_eq!(storage::JsonAdapter.import(&v60_bytes).unwrap(), v60);
    let mut with_ramp = v60.clone();
    with_ramp.add(0, Material::WhitePlaster, Shape::Ramp { spec });
    let ramp_bytes = storage::JsonAdapter.export(&with_ramp).unwrap();
    let ramp_wire: Value = serde_json::from_slice(&ramp_bytes).unwrap();
    assert_eq!(ramp_wire["schema_version"], 61);
    assert_eq!(storage::JsonAdapter.import(&ramp_bytes).unwrap(), with_ramp);
    assert_eq!(
        storage::JsonAdapter.export(&v60).unwrap(),
        v60_bytes,
        "exporting an old v60 project after introducing Ramp must not change it"
    );
    let mut bad = ramp_wire.clone();
    bad["schema_version"] = json!(60);
    assert!(
        storage::JsonAdapter
            .import(&serde_json::to_vec(&bad).unwrap())
            .is_err()
    );
}

fn box_spec(min: [f64; 3], max: [f64; 3]) -> MorphSpec {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    MorphSpec {
        vertices: vec![
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ],
        faces: vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ],
    }
}

fn add_grid(
    project: &mut Project,
    label: &str,
    start: Point,
    end: Point,
    pattern: GridLinePattern,
) -> u64 {
    let spec = GridElementSpec {
        start,
        end,
        label: label.into(),
        marker_start: true,
        marker_end: true,
        radius_m: 0.30,
        text_height_m: 0.24,
        line_pattern: pattern,
    };
    project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::GridElement { spec },
                style: DraftingStyle {
                    line_rgb: [35, 35, 35],
                    line_width_mm: 0.13,
                    fill_rgb: None,
                },
                source_identity: None,
            },
        },
    )
}

struct AcceptanceModel {
    project: Project,
    ramp: u64,
    grid_labels: Vec<String>,
}

fn acceptance_model() -> AcceptanceModel {
    let mut project = Project::default();
    project.add(
        0,
        Material::WhitePlaster,
        Shape::Morph {
            spec: box_spec([0.8, 0.8, 0.0], [8.8, 7.2, 3.2]),
        },
    );
    project.add(
        0,
        Material::Greenery,
        Shape::Morph {
            spec: box_spec([9.2, 0.8, 0.0], [11.6, 4.0, 4.4]),
        },
    );
    for (index, x) in [1.2, 4.2, 7.2, 10.2].into_iter().enumerate() {
        project.add(
            0,
            Material::BlackIron,
            Shape::Column {
                center: Point::new(x, -0.25),
                section: ColumnSection::Circular { diameter: 0.34 },
                height: 2.8,
                bottom_offset: 0.,
                axis_rotation: 0.,
                inclination: None,
                plan: Default::default(),
            },
        );
        let _ = index;
    }
    project.add(
        0,
        Material::Glass,
        Shape::Wall {
            start: Point::new(0.9, -0.15),
            end: Point::new(11.5, -0.15),
            thickness: 0.045,
            height: 2.8,
        },
    );
    project.add(
        0,
        Material::BlackIron,
        Shape::Beam {
            start: Point::new(0.9, -0.15),
            end: Point::new(11.5, -0.15),
            width: 0.10,
            height: 0.12,
            top_offset: 2.92,
            slant_angle: 0.,
            arc: None,
        },
    );
    let ramp_spec = RampSpec {
        start: Point::new(16., 0.6),
        end: Point::new(16., 9.4),
        width: 1.5,
        bottom_offset: 0.,
        total_rise: 3.2,
        slab_thickness: 0.18,
        side_wall_height: 0.7,
        side_wall_thickness: 0.1,
        ..Default::default()
    };
    let ramp = project.add(0, Material::WhitePlaster, Shape::Ramp { spec: ramp_spec });
    let xs = [0., 4., 8., 12., 16.];
    let ys = [0., 2.5, 5., 7.5, 10.];
    let x_labels = ["A", "B", "C", "D", "E"];
    let y_labels = ["1", "2", "3", "4", "5"];
    let mut grid_labels = Vec::new();
    for (x, label) in xs.into_iter().zip(x_labels) {
        add_grid(
            &mut project,
            label,
            Point::new(x, -1.5),
            Point::new(x, 11.5),
            GridLinePattern::DashDot,
        );
        grid_labels.push(label.to_string());
    }
    for (y, label) in ys.into_iter().zip(y_labels) {
        add_grid(
            &mut project,
            label,
            Point::new(-1.5, y),
            Point::new(17.5, y),
            GridLinePattern::DashDot,
        );
        grid_labels.push(label.to_string());
    }
    AcceptanceModel {
        project,
        ramp,
        grid_labels,
    }
}

fn render_image(
    project: &Project,
    view: View,
    style: RenderStyle,
    name: &str,
    target: &Target,
) -> Value {
    let path = acceptance_dir().join(name);
    let result = view_snapshot::render(
        project,
        &Request {
            target: target.clone(),
            expected_revision: 0,
            view,
            output_path: path.to_string_lossy().to_string(),
            max_width: Some(1400),
            render_style: style,
            crop: None,
            sun_direction: None,
            shadows: None,
            show_zones: false,
        },
    )
    .unwrap();
    assert_eq!(result["status"], "rendered", "{name}: {result}");
    result
}

fn text_values(scene: &publication::Scene) -> Vec<(String, [f64; 2])> {
    scene
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Text {
                text, position_m, ..
            } => Some((text.clone(), *position_m)),
            _ => None,
        })
        .collect()
}

#[test]
fn grid_axis_vectors_appear_in_plan_and_elevation_scenes() {
    let acceptance = acceptance_model();
    let project = &acceptance.project;
    let crop = [-3., -2., 20., 14.];
    let scale = 100;
    let mut options = project.plan_options.clone();
    options.active_worksheet = None;
    options.drawing_scale = scale;
    let saved = SavedView {
        id: 1,
        name: "M2 plan grid".into(),
        story: 0,
        worksheet: None,
        crop_m: crop,
        scale,
        plan_options: options,
        layer_states: project
            .layers
            .layers
            .iter()
            .map(|layer| LayerState {
                id: layer.id,
                visible: layer.status.visible,
                locked: layer.status.locked,
                solid_3d: layer.status.solid_3d,
                group: layer.group,
            })
            .collect(),
    };
    let plan = publication::capture(project, &saved).unwrap();
    let plan_text = text_values(&plan);
    for expected in &acceptance.grid_labels {
        assert!(
            plan_text
                .iter()
                .filter(|(text, _)| text == expected)
                .count()
                >= 2,
            "plan must show both marker labels for {expected}: {plan_text:?}"
        );
    }
    for (_, pos) in &plan_text {
        assert!(pos[0] >= crop[0] && pos[0] <= crop[2] && pos[1] >= crop[1] && pos[1] <= crop[3]);
    }
    let dash_count: usize = plan
        .primitives
        .iter()
        .filter_map(|p| match p {
            Primitive::Path {
                rings,
                closed: false,
                ..
            } => Some(rings.iter().filter(|ring| ring.len() == 2).count()),
            _ => None,
        })
        .sum();
    assert!(
        dash_count >= 80,
        "dash-dot grid paths missing: {dash_count}"
    );

    let vp = ElevationViewpoint {
        id: 1,
        name: "M2 elevation grid".into(),
        spec: ElevationSpec {
            start: Point::new(-2., -1.),
            end: Point::new(18., -1.),
            look_side: LookSide::Left,
            depth_m: 30.,
            z_min_m: -1.,
            z_max_m: 6.,
            scale: 100.,
        },
    };
    let projection = derive_elevation(project, &vp).unwrap();
    let frame =
        publication::viewpoint_capture::VerticalGridFrame::new(vp.spec.start, vp.spec.end).unwrap();
    let elevation = publication::viewpoint_capture::capture_projection(
        project,
        publication::LayoutViewpointKind::Elevation,
        &projection,
        None,
        100,
        Some(&frame),
    )
    .unwrap();
    let elev_text = text_values(&elevation);
    for expected in ["A", "B", "C", "D", "E"] {
        assert!(
            elev_text
                .iter()
                .filter(|(text, _)| text == expected)
                .count()
                >= 2,
            "elevation must show top/bottom grid labels: {elev_text:?}"
        );
    }

    let section = SectionViewpoint {
        id: 2,
        name: "M2 ramp section".into(),
        spec: SectionSpec {
            start: Point::new(16., -0.8),
            end: Point::new(16., 10.8),
            look_side: LookSide::Left,
            depth_m: 1.0,
            z_min_m: -0.5,
            z_max_m: 5.5,
            scale: 100.,
        },
    };
    let projection = derive_section(project, &section).unwrap();
    assert!(projection.hidden_line_removal);
    assert!(!projection.cut_fills.is_empty());
    assert!(
        projection
            .edges
            .iter()
            .any(|edge| edge.element_id == acceptance.ramp),
        "ramp must participate in the section cut"
    );
    let frame = publication::viewpoint_capture::VerticalGridFrame::new(
        section.spec.start,
        section.spec.end,
    )
    .unwrap();
    let section_scene = publication::viewpoint_capture::capture_projection(
        project,
        publication::LayoutViewpointKind::Section,
        &projection,
        None,
        100,
        Some(&frame),
    )
    .unwrap();
    let section_text = text_values(&section_scene);
    for expected in ["1", "2", "3", "4", "5"] {
        assert!(
            section_text.iter().any(|(text, _)| text == expected),
            "section grid label {expected} missing: {section_text:?}"
        );
    }
}

fn colored_counts(img: &image::RgbaImage) -> (usize, usize, usize, usize) {
    let mut chromatic = 0;
    let mut green = 0;
    let mut dark = 0;
    let mut white = 0;
    for p in img.pixels() {
        let (r, g, b) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
        let hi = r.max(g).max(b);
        let lo = r.min(g).min(b);
        if hi - lo > 22 {
            chromatic += 1;
        }
        if g > r + 18 && g > b + 18 {
            green += 1;
        }
        if hi < 95 {
            dark += 1;
        }
        if lo > 238 {
            white += 1;
        }
    }
    (chromatic, green, dark, white)
}

#[test]
fn shaded_acceptance_snapshots_are_colored_and_read_only() {
    let acceptance = acceptance_model();
    let host = ApplicationHost::new(acceptance.project.clone());
    let target = host.operation_target();
    let before_project = host.document.editor.project.clone();
    let before_revision = host.document.editor.revision;
    let before_dirty = host.document.editor.dirty();
    let before_undo = host.document.editor.undo.len();
    let before_selection = host.document.editor.selection_ids();

    let plan = render_image(
        &host.document.editor.project,
        View::Plan {
            story: 0,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Line,
        "m2-plan-grid.png",
        &target,
    );
    assert_eq!(plan["view_kind"], "plan");
    assert_eq!(plan["render_style"], "line");
    let section = render_image(
        &host.document.editor.project,
        View::Section {
            start: Point::new(16., -0.8),
            end: Point::new(16., 10.8),
            look_side: LookSide::Left,
            depth_m: 1.0,
            z_min_m: -0.5,
            z_max_m: 5.5,
            scale: None,
        },
        RenderStyle::Line,
        "m2-section-ramp.png",
        &target,
    );
    assert_eq!(section["render_style"], "line");
    let elev_line = render_image(
        &host.document.editor.project,
        View::Elevation {
            side: ElevationSide::South,
            scale: None,
        },
        RenderStyle::Line,
        "m2-elev-line.png",
        &target,
    );
    assert_eq!(elev_line["render_style"], "line");
    let elev_shaded = render_image(
        &host.document.editor.project,
        View::Elevation {
            side: ElevationSide::South,
            scale: None,
        },
        RenderStyle::Shaded,
        "m2-elev-shaded.png",
        &target,
    );
    assert_eq!(elev_shaded["render_style"], "shaded");
    let axon = View::Axon3d {
        origin_m: None,
        view_direction: Some([-0.85, 1.15, -0.45]),
        crop_m: None,
        scale: None,
    };
    let axon_line = render_image(
        &host.document.editor.project,
        axon.clone(),
        RenderStyle::Line,
        "m2-axon-line.png",
        &target,
    );
    assert_eq!(axon_line["render_style"], "line");
    let axon_shaded = render_image(
        &host.document.editor.project,
        axon,
        RenderStyle::Shaded,
        "m2-axon-shaded.png",
        &target,
    );
    assert_eq!(axon_shaded["render_style"], "shaded");

    // Every shaded image is truly multicolour, with green service volume,
    // dark iron, bright white plaster and many shaded values.
    for name in ["m2-elev-shaded.png", "m2-axon-shaded.png"] {
        let path = acceptance_dir().join(name);
        let img = image::open(&path).unwrap().to_rgba8();
        let (chromatic, green, dark, white) = colored_counts(&img);
        println!(
            "{name}: width={} height={} chromatic={chromatic} green={green} dark={dark} white={white}",
            img.width(),
            img.height()
        );
        assert!(chromatic > 1000, "{name}: real colour pixels missing");
        assert!(green > 200, "{name}: greenery surface missing");
        assert!(dark > 200, "{name}: black iron/ink missing");
        assert!(white > 500, "{name}: white plaster missing");
        let colors = img
            .pixels()
            .map(|p| (p[0] / 8, p[1] / 8, p[2] / 8))
            .collect::<std::collections::BTreeSet<_>>();
        assert!(colors.len() > 24, "{name}: expected shaded colour ramps");
    }
    // The line and shaded outputs differ materially, not by a tiny tint.
    for stem in ["elev", "axon"] {
        let line = image::open(acceptance_dir().join(format!("m2-{stem}-line.png")))
            .unwrap()
            .to_rgba8();
        let shaded = image::open(acceptance_dir().join(format!("m2-{stem}-shaded.png")))
            .unwrap()
            .to_rgba8();
        let changed = line
            .pixels()
            .zip(shaded.pixels())
            .filter(|(a, b)| {
                a[0].abs_diff(b[0]) > 30 || a[1].abs_diff(b[1]) > 30 || a[2].abs_diff(b[2]) > 30
            })
            .count();
        assert!(
            changed > 1000,
            "{stem}: line/shaded are unexpectedly identical"
        );
        let (line_chroma, _, _, _) = colored_counts(&line);
        assert!(
            line_chroma < 500,
            "{stem}: line output must stay HLR grayscale"
        );
    }

    // Explicit, documented behavior for unsupported shaded plan/section.
    let invalid = view_snapshot::render(
        &host.document.editor.project,
        &Request {
            target: target.clone(),
            expected_revision: 0,
            view: View::Plan {
                story: 0,
                crop_m: None,
                scale: None,
            },
            output_path: acceptance_dir()
                .join("m2-invalid-shaded-plan.png")
                .to_string_lossy()
                .to_string(),
            max_width: Some(800),
            render_style: RenderStyle::Shaded,
            crop: None,
            sun_direction: None,
            shadows: None,
            show_zones: false,
        },
    )
    .unwrap_err();
    assert_eq!(invalid.code, "INVALID_VIEW_SNAPSHOT");
    assert!(invalid.message.contains("axon_3d and elevation"));

    // The default legacy request remains `line` when render_style is omitted.
    let legacy: Request = serde_json::from_value(json!({
        "target": target,
        "expected_revision": 0,
        "view": {"kind":"elevation","side":"south","scale":null},
        "output_path": "/tmp/unused-m2-default-line.png",
        "max_width": 800
    }))
    .unwrap();
    assert_eq!(legacy.render_style, RenderStyle::Line);

    // Pure read-only snapshot invariants.
    assert_eq!(host.document.editor.project, before_project);
    assert_eq!(host.document.editor.revision, before_revision);
    assert_eq!(host.document.editor.dirty(), before_dirty);
    assert_eq!(host.document.editor.undo.len(), before_undo);
    assert_eq!(host.document.editor.selection_ids(), before_selection);
    assert_eq!(host.document.editor.redo.len(), 0);
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn sdk_v23_grid_orthogonal_and_ramp_end_to_end() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-m2-sdk-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = root.join("runtime/app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/m2_grid_v23_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(
            std::fs::File::create(root.join("stdout.txt")).unwrap(),
        ))
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr.txt")).unwrap(),
        ))
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(240) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("M2 SDK grid scenario timed out: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = std::fs::read_to_string(root.join("stdout.txt")).unwrap_or_default();
    let stderr = std::fs::read_to_string(root.join("stderr.txt")).unwrap_or_default();
    assert!(
        status.success(),
        "M2 SDK grid scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"pass\""), "{stdout}");

    let project = &host.document.editor.project;
    assert_eq!(project.elements.len(), 39);
    let grid_elements = project
        .elements
        .iter()
        .filter(|e| e.kind() == "Grid Element")
        .count();
    let ramps = project
        .elements
        .iter()
        .filter(|e| matches!(e.shape, Shape::Ramp { .. }))
        .count();
    let by_center = |x: f64, y: f64| {
        project.elements.iter().any(|e| {
            matches!(
                e.shape,
                Shape::Column { center, .. }
                    if (center.x - x).abs() < 1e-9 && (center.y - y).abs() < 1e-9
            )
        })
    };
    assert_eq!(grid_elements, 11);
    assert_eq!(ramps, 1);
    assert!(
        by_center(4., 5.),
        "grid.point('B','3') did not place a column at (4,5)"
    );
    assert!(
        by_center(16., 10.),
        "grid.point('E','5') did not place a column at (16,10)"
    );
    assert!(
        project
            .elements
            .iter()
            .any(|e| e.kind() == "Grid Element" && matches!(e.shape, Shape::Drafting { .. })),
        "grid axes must use native GridElement drafting"
    );
    println!("M2 SDK evidence: {}", root.display());
    drop(endpoint);
}
