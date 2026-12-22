#![cfg(unix)]
//! M1 acceptance: true curved HLR silhouettes and the real Python SDK v2.2 path.
mod common;
use glam::DVec3 as V;
use openarchi_core::{
    application_host::ApplicationHost,
    automation::Target,
    automation_ipc::Endpoint,
    column::ColumnSection,
    editor::Editor,
    model::{ArcSegment, Element, Material, OpeningKind, Point, Project, Shape, WallContour},
    opening_joinery::DoorStyle,
    storage,
    view_snapshot::{self, ElevationSide, RenderStyle, Request, View},
    viewpoint_projections::{
        Document3dSpec, Document3dViewpoint, ElevationSpec, ElevationViewpoint, LookSide,
        ProjectedEdge2D, SectionSpec, SectionViewpoint, derive_document_3d, derive_elevation,
        derive_section,
        hlr::{HLR_VERSION, silhouette_edges},
    },
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn repo() -> PathBuf {
    common::repo_root()
}

struct CurvedScene {
    project: Project,
    column: u64,
    arc_wall: u64,
    occluder: Option<u64>,
}

/// One true circular column, one wall whose authored contour is a half-circle,
/// and a foreground wall that hides the lower part of both.
fn curved_scene(with_occluder: bool) -> CurvedScene {
    let mut project = Project::default();
    let column = project.add(
        0,
        Material::WhitePlaster,
        Shape::Column {
            center: Point::new(4., 5.),
            section: ColumnSection::Circular { diameter: 1.2 },
            height: 4.2,
            bottom_offset: 0.,
            axis_rotation: 0.,
            inclination: None,
            plan: Default::default(),
        },
    );
    project
        .elements
        .iter_mut()
        .find(|e| e.id == column)
        .unwrap()
        .name = "M1 circular column".into();
    let arc_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(6.5, 6.),
            end: Point::new(11.5, 6.),
            thickness: 0.25,
            height: 3.,
        },
    );
    let arc = project
        .elements
        .iter_mut()
        .find(|e| e.id == arc_wall)
        .unwrap();
    arc.name = "M1 arc wall".into();
    arc.wall_contour = Some(WallContour::Arc {
        arc: ArcSegment {
            radius: 2.5,
            clockwise: false,
            large_arc: false,
        },
    });
    let occluder = with_occluder.then(|| {
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(-1., 2.),
                end: Point::new(8., 2.),
                thickness: 0.2,
                height: 2.2,
            },
        );
        project
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .name = "M1 foreground occluder".into();
        id
    });
    CurvedScene {
        project,
        column,
        arc_wall,
        occluder,
    }
}

fn elevation_vp() -> ElevationViewpoint {
    ElevationViewpoint {
        id: 1,
        name: "M1 elevation".into(),
        spec: ElevationSpec {
            start: Point::new(-2., -2.),
            end: Point::new(14., -2.),
            look_side: LookSide::Left,
            depth_m: 20.,
            z_min_m: -1.,
            z_max_m: 6.,
            scale: 100.,
        },
    }
}

fn section_vp() -> SectionViewpoint {
    SectionViewpoint {
        id: 2,
        name: "M1 foreground-wall section".into(),
        spec: SectionSpec {
            start: Point::new(-2., 2.),
            end: Point::new(14., 2.),
            look_side: LookSide::Left,
            depth_m: 12.,
            z_min_m: -1.,
            z_max_m: 6.,
            scale: 100.,
        },
    }
}

fn axon_vp() -> Document3dViewpoint {
    Document3dViewpoint {
        id: 3,
        name: "M1 axon".into(),
        spec: Document3dSpec {
            origin_m: [0., 0., 0.],
            view_direction: [0.75, 1.2, -0.65],
            up: [0., 0., 1.],
            vertical_span_m: 15.,
            crop_m: None,
            scale: 100.,
        },
    }
}

fn merge_spans(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in spans {
        match merged.last_mut() {
            Some(last) if lo <= last.1 + 1e-5 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    merged
}

/// Visible vertical edge spans, grouped by the projected drawing coordinate u.
fn vertical_spans(edges: &[ProjectedEdge2D], element_id: u64) -> BTreeMap<i64, Vec<(f64, f64)>> {
    let mut grouped: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
    for edge in edges.iter().filter(|e| e.element_id == element_id) {
        if (edge.start[0] - edge.end[0]).abs() > 1e-6 || (edge.start[1] - edge.end[1]).abs() < 1e-6
        {
            continue;
        }
        let key = (edge.start[0] * 1e6).round() as i64;
        grouped.entry(key).or_default().push((
            edge.start[1].min(edge.end[1]),
            edge.start[1].max(edge.end[1]),
        ));
    }
    grouped
        .into_iter()
        .map(|(key, spans)| (key, merge_spans(spans)))
        .collect()
}

fn assert_vertical_pair(
    spans: &BTreeMap<i64, Vec<(f64, f64)>>,
    expected_us: [f64; 2],
    expected_span: (f64, f64),
    what: &str,
) {
    assert_eq!(
        spans.len(),
        2,
        "{what}: unexpected vertical edge groups {spans:?}"
    );
    let keys: Vec<f64> = spans.keys().map(|key| *key as f64 / 1e6).collect();
    for (index, expected) in expected_us.iter().enumerate() {
        assert!(
            (keys[index] - expected).abs() < 0.01,
            "{what}: expected u≈{expected}, got {keys:?}"
        );
        let group = spans.values().nth(index).unwrap();
        assert_eq!(
            group.len(),
            1,
            "{what}: expected one merged span, got {group:?}"
        );
        assert!(
            (group[0].0 - expected_span.0).abs() < 0.02
                && (group[0].1 - expected_span.1).abs() < 0.02,
            "{what}: expected span {expected_span:?}, got {:?}",
            group[0]
        );
    }
}

#[test]
fn silhouette_edges_are_exact_deterministic_and_hlr_version_is_two() {
    assert_eq!(HLR_VERSION, 2);
    let a = V::new(0., 0., 0.);
    let b = V::new(0., 0., 1.);
    // n1 = (b-a) x (c1-a) = +Y, non-front; n2 = -Y, strictly front.
    let front = [a, b, V::new(-1., 0., 0.)];
    let back = [a, b, V::new(1., 0., 0.)];
    let elsewhere = [V::new(5., 0., 0.), V::new(5., 0., 1.), V::new(6., 0., 0.)];
    let input = [front, back, elsewhere];
    let first = silhouette_edges(input, V::new(0., 1., 0.));
    let second = silhouette_edges(input, V::new(0., 1., 0.));
    assert_eq!(first, second, "silhouette_edges must be deterministic");
    assert_eq!(
        first.len(),
        1,
        "only the shared front/non-front edge is a silhouette"
    );
    assert!(first[0][0].distance(a) < 1e-12 && first[0][1].distance(b) < 1e-12);
    // A quantized (1e-5 m) near-coincident twin still contributes to the same edge.
    let near = [a + V::new(1e-7, 0., 0.), b, V::new(1., 0., 0.)];
    assert_eq!(silhouette_edges([front, near], V::new(0., 1., 0.)).len(), 1);
}

#[test]
fn curved_hlr_silhouettes_are_exact_visible_and_occluded() {
    // The circular column is a real Column::Circular and has no fake column
    // core: the scene has only column + arc wall + occluder.
    let probe_scene = curved_scene(true);
    assert_eq!(probe_scene.project.elements.len(), 3);
    assert!(matches!(
        probe_scene
            .project
            .elements
            .iter()
            .find(|e| e.id == probe_scene.column)
            .unwrap()
            .shape,
        Shape::Column {
            section: ColumnSection::Circular { .. },
            ..
        }
    ));
    // The bare scene is the control: the finite column shows exactly two
    // vertical silhouettes at centre ± radius (no facet-stripe clutter).
    let bare = curved_scene(false);
    let bare_elevation = derive_elevation(&bare.project, &elevation_vp()).unwrap();
    assert!(bare_elevation.hidden_line_removal);
    assert!(
        bare_elevation.warnings.is_empty(),
        "{:?}",
        bare_elevation.warnings
    );
    let bare_column = vertical_spans(&bare_elevation.edges, bare.column);
    assert_vertical_pair(
        &bare_column,
        [5.4, 6.6],
        (0., 4.2),
        "bare circular column elevation silhouette",
    );
    let bare_arc = vertical_spans(&bare_elevation.edges, bare.arc_wall);
    assert_eq!(
        bare_arc.len(),
        2,
        "one arc wall must have two extreme vertical outlines"
    );
    for (key, spans) in &bare_arc {
        let u = *key as f64 / 1e6;
        assert!(
            (u - 8.375).abs() < 1e-3 || (u - 13.625).abs() < 1e-3,
            "unexpected arc wall outline u={u}"
        );
        assert_eq!(spans.len(), 1);
        assert!((spans[0].0).abs() < 0.02 && (spans[0].1 - 3.).abs() < 0.02);
    }

    // The foreground wall interrupts the lower 2.2 m but leaves the silhouette
    // above it; no silhouette line may survive behind the wall below its top.
    let scene = curved_scene(true);
    let wall = scene.occluder.unwrap();
    let elevation = derive_elevation(&scene.project, &elevation_vp()).unwrap();
    assert!(elevation.hidden_line_removal && elevation.hlr.is_some());
    assert_vertical_pair(
        &vertical_spans(&elevation.edges, scene.column),
        [5.4, 6.6],
        (2.2, 4.2),
        "occluded circular column elevation silhouette",
    );
    assert_eq!(
        vertical_spans(&elevation.edges, scene.column)
            .values()
            .map(|s| s.len())
            .sum::<usize>(),
        2,
        "no extra vertical cylinder stripes may survive"
    );
    let visible_arc = vertical_spans(&elevation.edges, scene.arc_wall);
    assert_eq!(visible_arc.len(), 2);
    assert!(
        visible_arc
            .values()
            .any(|spans| spans.len() == 1 && (spans[0].0 - 2.2).abs() < 0.02),
        "occluder must cut the near arc-wall vertical at its 2.2m top: {visible_arc:?}"
    );
    assert!(
        elevation.edges.iter().any(|e| e.element_id == wall),
        "foreground wall edges must remain visible"
    );

    // The section starts at the front face of the occluder: its closed cap is
    // present and the behind-column silhouette is still clipped above 2.2 m.
    let section = derive_section(&scene.project, &section_vp()).unwrap();
    assert!(section.hidden_line_removal);
    assert!(!section.cut_fills.is_empty(), "section cut fill missing");
    assert!(section.cut_edge_count > 0, "section cut edges missing");
    assert_vertical_pair(
        &vertical_spans(&section.edges, scene.column),
        [5.4, 6.6],
        (2.2, 4.2),
        "occluded circular column section silhouette",
    );

    // 3D Document HLR uses the same silhouette pass. In this south-west view
    // the column's full height is 4.2m; the 2.2m foreground wall hides its
    // lower portion, so the remaining top and horizontal extents are exact.
    let bare_doc = derive_document_3d(&bare.project, &axon_vp()).unwrap();
    let doc = derive_document_3d(&scene.project, &axon_vp()).unwrap();
    let (origin, right, up, forward) = axon_vp().spec.frame().unwrap();
    assert!(forward.y > 0., "occluder must be between camera and column");
    let center = V::new(4., 5., 0.);
    let center_u = (center - origin).dot(right);
    let horizontal = V::new(forward.x, forward.y, 0.).normalize();
    let tangent = V::new(-horizontal.y, horizontal.x, 0.);
    let half_width = 0.6 * tangent.dot(right).abs();
    let expected_u = [center_u - half_width, center_u + half_width];
    let bottom_v = (center - origin).dot(up);
    let top_v = bottom_v + 4.2 * up.z;
    for (projection, label, min_v) in [
        (&bare_doc, "bare circular column 3D silhouette", bottom_v),
        (
            &doc,
            "occluded circular column 3D silhouette",
            bottom_v + 0.2,
        ),
    ] {
        let spans = vertical_spans(&projection.edges, scene.column);
        assert_eq!(spans.len(), 2, "{label}: {spans:?}");
        let keys: Vec<f64> = spans.keys().map(|k| *k as f64 / 1e6).collect();
        for (i, expected) in expected_u.iter().enumerate() {
            assert!(
                (keys[i] - expected).abs() < 0.03,
                "{label}: expected u≈{expected}, got {keys:?}"
            );
            let merged = &spans.values().nth(i).unwrap()[0];
            assert!(
                merged.1 > top_v - 0.03 && merged.1 < top_v + 0.03,
                "{label}: expected top {top_v}, got {merged:?}"
            );
            assert!(
                merged.0 >= min_v - 0.03,
                "{label}: lower end {} conflicts with {min_v}: {merged:?}",
                merged.0
            );
        }
    }
    let bare_column_spans = vertical_spans(&bare_doc.edges, scene.column);
    let walled_column_spans = vertical_spans(&doc.edges, scene.column);
    let bare_min = bare_column_spans.values().next().unwrap()[0].0;
    let walled_min = walled_column_spans.values().next().unwrap()[0].0;
    assert!(
        walled_min > bare_min + 0.2,
        "3D occluder did not clip the lower silhouette: {walled_min} vs {bare_min}"
    );

    // The four required review PNGs come from the same read-only publication
    // snapshot pipeline used by the app/CLI; the current PNGs supersede cache.
    let acceptance = repo().join("target/m1-acceptance");
    std::fs::create_dir_all(&acceptance).unwrap();
    let target = Target {
        instance_id: "m1-acceptance".into(),
        project_id: "m1-acceptance".into(),
        document_session_id: 1,
    };
    let views = [
        (
            "m1-elev.png",
            View::Elevation {
                side: ElevationSide::South,
                scale: None,
            },
        ),
        (
            "m1-axon.png",
            View::Axon3d {
                origin_m: None,
                view_direction: Some([0.75, 1.2, -0.65]),
                crop_m: None,
                scale: None,
            },
        ),
        (
            "m1-plan.png",
            View::Plan {
                story: 0,
                crop_m: None,
                scale: None,
            },
        ),
        (
            "m1-section.png",
            View::Section {
                start: Point::new(-2., 2.),
                end: Point::new(14., 2.),
                look_side: LookSide::Left,
                depth_m: 12.,
                z_min_m: -1.,
                z_max_m: 6.,
                scale: None,
            },
        ),
    ];
    for (name, view) in views {
        let path = acceptance.join(name);
        let result = view_snapshot::render(
            &scene.project,
            &Request {
                target: target.clone(),
                expected_revision: 0,
                view,
                output_path: path.to_string_lossy().to_string(),
                max_width: Some(1400),
                render_style: RenderStyle::Line,
                crop: None,
                sun_direction: None,
                shadows: None,
                show_zones: false,
            },
        )
        .unwrap();
        assert_eq!(result["status"], "rendered", "{name}: {result}");
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{name} must be a PNG");
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        let painted = decoded
            .pixels()
            .filter(|p| p[0] < 245 || p[1] < 245 || p[2] < 245)
            .count();
        assert!(
            painted > 500,
            "{name} appears blank ({painted} painted pixels)"
        );
        println!("{name}: {} bytes, {painted} painted pixels", bytes.len());
    }
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn sdk_v22_end_to_end_roundtrip_and_rejections() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-m1-v22-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(Project::default());
    let socket = root.join("runtime").join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let stdout_path = root.join("stdout.txt");
    let stderr_path = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/m1_v22_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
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
            panic!("M1 SDK v2.2 scenario timed out: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "M1 SDK scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    let summary: Value = serde_json::from_str(
        stdout
            .lines()
            .rev()
            .find(|line| line.trim_start().starts_with('{'))
            .unwrap_or("null"),
    )
    .unwrap_or_else(|e| panic!("M1 SDK summary is not JSON: {e}\n{stdout}"));
    assert_eq!(summary["status"], "pass", "{summary}");
    assert!(summary["count"].as_u64().unwrap() >= 140);
    assert_eq!(summary["overflow_error"], "SCRIPT_V2_EXCEEDS_256_ELEMENTS");

    let final_project = host.document.editor.project.clone();
    assert_eq!(
        final_project.elements.len(),
        summary["count"].as_u64().unwrap() as usize
    );
    assert_eq!(
        final_project.script_records.len(),
        2,
        "two successful script runs expected"
    );
    let element = |project: &Project, name: &str| -> Element {
        project
            .elements
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("missing element {name}"))
            .clone()
    };
    let arc_wall = element(&final_project, "arc_wall_north");
    assert_eq!(arc_wall.material, Material::BlackIron);
    assert!(matches!(
        arc_wall.wall_contour,
        Some(WallContour::Arc { .. })
    ));
    let wall_settings = arc_wall
        .wall_settings
        .as_ref()
        .expect("non-zero wall offset settings");
    assert!((wall_settings.geometry.bottom_offset - 0.48).abs() < 1e-9);
    assert!((wall_settings.geometry.top_offset - 0.48).abs() < 1e-9);
    let plain_wall = element(&final_project, "arc_wall_south");
    assert!(plain_wall.wall_contour.is_some());
    assert!(
        plain_wall.wall_settings.is_none(),
        "zero offset must not write redundant settings"
    );
    assert_eq!(
        element(&final_project, "mat_00").material,
        Material::Plaster
    );
    let door = element(&final_project, "double_door");
    assert_eq!(door.opening_joinery.unwrap().door_style, DoorStyle::Double);
    assert!(matches!(
        element(&final_project, "corner_glazing").shape,
        Shape::CornerWindow { .. }
    ));
    assert!(matches!(
        element(&final_project, "sky_void").shape,
        Shape::VoidOpening { .. }
    ));
    assert!(matches!(
        element(&final_project, "roof_railing").shape,
        Shape::Railing { .. }
    ));
    assert!(matches!(
        element(&final_project, "curved_beam").shape,
        Shape::Beam { arc: Some(_), .. }
    ));
    assert!(matches!(
        element(&final_project, "picture_window").shape,
        Shape::Opening {
            kind: OpeningKind::Window,
            ..
        }
    ));
    assert_eq!(
        element(&final_project, "radial_deck")
            .slab_contour
            .as_ref()
            .unwrap()
            .arcs
            .len(),
        4
    );
    let columns = final_project
        .elements
        .iter()
        .filter(|e| e.name.starts_with("pilotis_") || e.name.starts_with("mat_"))
        .count();
    assert_eq!(columns, 133, "120 pilotis + 13 material samples");

    // v60 file round-trip and real undo/redo of both controlled script commits.
    let v60 = root.join("m1-v22-final-v60.openarchi.json");
    storage::save_document(
        &final_project,
        &v60,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&std::fs::read(&v60).unwrap()).unwrap();
    // v2 script outputs now stamp Element.semantic_key, opting into v65.
    assert_eq!(
        raw["schema_version"], 65,
        "governance-tagged script outputs open v65"
    );
    let reopened = Editor::from_stored_document(&v60).unwrap();
    assert_eq!(
        reopened.project, final_project,
        "v60 reopen must preserve the final project"
    );

    host.document.editor.undo();
    let undone = host.document.editor.project.clone();
    assert_eq!(undone.script_records.len(), 1);
    assert_ne!(undone, final_project);
    let undone_wall = element(&undone, "arc_wall_north");
    assert_eq!(undone_wall.material, Material::WhitePlaster);
    let undone_settings = undone_wall.wall_settings.as_ref().unwrap();
    assert!((undone_settings.geometry.bottom_offset - 0.18).abs() < 1e-9);
    assert!((undone_settings.geometry.top_offset - 0.18).abs() < 1e-9);
    host.document.editor.redo();
    assert_eq!(
        host.document.editor.project, final_project,
        "redo must restore both rerun edits"
    );

    println!("{}\nEvidence: {}", summary, root.display());
    drop(endpoint);
}
