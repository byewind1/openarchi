#![cfg(unix)]
//! M3 acceptance: read-only BIM geometry audit (`audit_model_geometry`),
//! zero-false-positive clean building and multi-module script isolation.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation::Target,
    automation_ipc::Endpoint,
    column::ColumnSection,
    curtain_wall::CurtainWallSpec,
    drafting::{DraftingGeometry, DraftingSpec, DraftingStyle},
    editor::Editor,
    grid_element::{GridElementSpec, GridLinePattern},
    model::{ArcSegment, Material, OpeningKind, Point, Project, Shape, WallContour},
    model_audit,
    ramp::RampSpec,
    stairs::StairSpec,
    storage,
};
use serde_json::{Value, json};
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
    let dir = repo().join("target/m3-acceptance");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn dummy_target() -> Target {
    Target {
        instance_id: "m3-test".into(),
        project_id: "a".repeat(64),
        document_session_id: 1,
    }
}

fn audit_request() -> model_audit::Request {
    model_audit::Request {
        target: dummy_target(),
        expected_revision: 0,
        story: None,
        max_findings: None,
        highlight_findings: false,
        profile: Some(model_audit::AuditProfile::Core),
    }
}

fn column(
    project: &mut Project,
    story: u32,
    x: f64,
    y: f64,
    section: ColumnSection,
    height: f64,
) -> u64 {
    project.add(
        story,
        Material::Concrete,
        Shape::Column {
            center: Point::new(x, y),
            section,
            height,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    )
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

struct Defects {
    project: Project,
    square: u64,
    round: u64,
    clash_ramp: u64,
    clash_wall: u64,
    blocked_column: u64,
    door: u64,
    host_wall: u64,
    sunk_ramp: u64,
    floating_wall: u64,
    fragment_wall: u64,
}

fn defect_project() -> Defects {
    let mut project = Project::default();
    // 1. OVERLAPPING_ELEMENTS: square column enclosing a round column.
    let square = column(
        &mut project,
        0,
        1.0,
        1.0,
        ColumnSection::Rectangular {
            width: 0.8,
            depth: 0.8,
        },
        3.0,
    );
    let round = column(
        &mut project,
        0,
        1.0,
        1.0,
        ColumnSection::Circular { diameter: 0.5 },
        3.0,
    );
    // 2. CIRCULATION_WALL_CLASH: ramp cutting straight through a partition wall.
    let clash_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(5.0, 2.0),
            end: Point::new(5.0, 6.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    let clash_ramp = project.add(
        0,
        Material::WhitePlaster,
        Shape::Ramp {
            spec: RampSpec {
                start: Point::new(3.5, 4.0),
                end: Point::new(6.5, 4.0),
                width: 1.2,
                bottom_offset: 0.0,
                total_rise: 0.9,
                slab_thickness: 0.18,
                side_wall_height: 0.0,
                side_wall_thickness: 0.1,
                ..Default::default()
            },
        },
    );
    // 3. COLUMN_BLOCKS_OPENING: column standing inside a door opening.
    let host_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(9.0, 0.0),
            end: Point::new(13.0, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    let door = project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall,
            kind: OpeningKind::Door,
            width: 1.0,
            height: 2.1,
            sill: 0.0,
            offset: 2.0,
        },
    );
    let blocked_column = column(
        &mut project,
        0,
        11.0,
        0.0,
        ColumnSection::Rectangular {
            width: 0.4,
            depth: 0.4,
        },
        3.0,
    );
    // 4. BELOW_STORY_BASE: negative-rise ramp sinking below ±0.000.
    let sunk_ramp = project.add(
        0,
        Material::WhitePlaster,
        Shape::Ramp {
            spec: RampSpec {
                start: Point::new(16.0, 1.0),
                end: Point::new(19.0, 1.0),
                width: 1.0,
                bottom_offset: -0.35,
                total_rise: 0.6,
                slab_thickness: 0.18,
                side_wall_height: 0.0,
                side_wall_thickness: 0.1,
                ..Default::default()
            },
        },
    );
    // 5. FLOATING_ELEMENT: second-floor wall with no supporting slab below.
    let floating_wall = project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(21.0, 1.0),
            end: Point::new(24.0, 1.0),
            thickness: 0.2,
            height: 2.8,
        },
    );
    // 6. FRAGMENT_WALL: accidental 0.08 m wall fragment.
    let fragment_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(30.0, 1.0),
            end: Point::new(30.08, 1.0),
            thickness: 0.2,
            height: 2.8,
        },
    );
    Defects {
        project,
        square,
        round,
        clash_ramp,
        clash_wall,
        blocked_column,
        door,
        host_wall,
        sunk_ramp,
        floating_wall,
        fragment_wall,
    }
}

fn expected_before(d: &Defects) -> Value {
    json!({
        "mode": "before",
        "status": "issues_found",
        "error_count": 4,
        "warning_count": 2,
        "min_audited": 10,
        "codes": {
            "OVERLAPPING_ELEMENTS": {
                "severity": "error",
                "element_ids": [d.square, d.round],
                "measured_min": 0.99,
                "measured_max": 1.01,
                "threshold": 0.5,
                "location": [1.0, 1.0, 1.5],
                "location_tolerance": 0.05
            },
            "CIRCULATION_WALL_CLASH": {
                "severity": "error",
                "element_ids": [d.clash_ramp, d.clash_wall],
                "measured_min": 0.19,
                "measured_max": 0.21,
                "threshold": 0.05,
                "location": [5.0, 4.0, 0.45],
                "location_tolerance": 0.15
            },
            "COLUMN_BLOCKS_OPENING": {
                "severity": "error",
                "element_ids": [d.blocked_column, d.door, d.host_wall],
                "measured_min": 0.29,
                "measured_max": 0.31,
                "threshold": 0.02,
                "location": [11.0, 0.0, 1.05],
                "location_tolerance": 0.15
            },
            "BELOW_STORY_BASE": {
                "severity": "error",
                "element_ids": [d.sunk_ramp],
                "measured_min": 0.34,
                "measured_max": 0.36,
                "threshold": 0.02,
                "location": [17.5, 1.0, -0.35],
                "location_tolerance": 0.05
            },
            "FLOATING_ELEMENT": {
                "severity": "warning",
                "element_ids": [d.floating_wall],
                "measured_min": 3.15,
                "measured_max": 3.25,
                "threshold": 0.05,
                "location": [22.5, 1.0, 3.2],
                "location_tolerance": 0.05
            },
            "FRAGMENT_WALL": {
                "severity": "warning",
                "element_ids": [d.fragment_wall],
                "measured_min": 0.079,
                "measured_max": 0.081,
                "threshold": 0.15,
                "location": [30.04, 1.0, 1.4],
                "location_tolerance": 0.05
            }
        },
        "story1_codes": ["FLOATING_ELEMENT"]
    })
}

fn repaired_project(d: &Defects) -> Project {
    let mut project = d.project.clone();
    // Fix 1: remove the duplicate round column nested inside the square column.
    project.elements.retain(|element| element.id != d.round);
    for element in &mut project.elements {
        match element.id {
            // Fix 2: move the ramp clear of the partition wall.
            id if id == d.clash_ramp => {
                if let Shape::Ramp { spec } = &mut element.shape {
                    spec.start = Point::new(3.0, 8.0);
                    spec.end = Point::new(6.0, 8.0);
                }
            }
            // Fix 3: move the column out of the door opening.
            id if id == d.blocked_column => {
                if let Shape::Column { center, .. } = &mut element.shape {
                    *center = Point::new(14.5, 2.0);
                }
            }
            // Fix 4: reset the ramp bottom offset to grade.
            id if id == d.sunk_ramp => {
                if let Shape::Ramp { spec } = &mut element.shape {
                    spec.bottom_offset = 0.0;
                }
            }
            // Fix 6: lengthen the accidental wall fragment.
            id if id == d.fragment_wall => {
                if let Shape::Wall { end, .. } = &mut element.shape {
                    *end = Point::new(30.5, 1.0);
                }
            }
            _ => {}
        }
    }
    // Fix 5: add the missing second-floor slab supporting the floating wall.
    project.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(20.5, 0.5),
            max: Point::new(24.5, 1.5),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    project
}

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
    label: &str,
) -> std::process::ExitStatus {
    let started = Instant::now();
    loop {
        endpoint.poll_with_host(host, None);
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if started.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{label} timed out");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn run_audit_scenario(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    socket: &PathBuf,
    root: &PathBuf,
    expected_path: &PathBuf,
    label: &str,
) -> String {
    let stdout_path = root.join(format!("stdout-{label}.txt"));
    let stderr_path = root.join(format!("stderr-{label}.txt"));
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/m3_audit_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(repo().join("scripts/openarchi-mcp.py"))
        .arg(socket)
        .arg(root)
        .arg(expected_path)
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(endpoint, host, &mut child, Duration::from_secs(300), label);
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "{label} failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"pass\""), "{label}: {stdout}");
    stdout
}

#[test]
fn six_defect_fixture_is_detected_and_repaired_to_zero_via_real_cli_and_mcp() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let defects = defect_project();
    let root = PathBuf::from("/tmp").join(format!(
        "oa-m3-audit-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::remove_var("OPENARCHI_AUTOMATION_WRITE");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(defects.project.clone());
    let socket = root.join("runtime/app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let project_before = host.document.editor.project.clone();
    let revision_before = host.document.editor.revision;
    let dirty_before = host.document.editor.dirty();
    let undo_before = host.document.editor.undo.len();
    let redo_before = host.document.editor.redo.len();
    let selection_before = host.document.editor.selection_ids();

    let expected = root.join("expected-before.json");
    std::fs::write(
        &expected,
        serde_json::to_vec_pretty(&expected_before(&defects)).unwrap(),
    )
    .unwrap();
    let stdout = run_audit_scenario(
        &mut endpoint,
        &mut host,
        &socket,
        &root,
        &expected,
        "before",
    );
    println!("M3 audit before evidence: {stdout}");

    // Strict read-only invariants over the real CLI + MCP stdio transport.
    assert_eq!(
        host.document.editor.project, project_before,
        "model must be untouched"
    );
    assert_eq!(
        host.document.editor.revision, revision_before,
        "revision must be untouched"
    );
    assert_eq!(
        host.document.editor.dirty(),
        dirty_before,
        "dirty must be untouched"
    );
    assert_eq!(
        host.document.editor.undo.len(),
        undo_before,
        "undo stack must be untouched"
    );
    assert_eq!(
        host.document.editor.redo.len(),
        redo_before,
        "redo stack must be untouched"
    );
    assert_eq!(
        host.document.editor.selection_ids(),
        selection_before,
        "selection must be untouched"
    );
    let journal_files: Vec<_> = std::fs::read_dir(root.join("journal"))
        .map(|entries| entries.filter_map(Result::ok).collect())
        .unwrap_or_default();
    assert!(
        journal_files.is_empty(),
        "read-only audit must not write recovery/journal files: {journal_files:?}"
    );

    let cli_before: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("audit-before-cli.json")).unwrap())
            .unwrap();
    let mcp_before: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("audit-before-mcp.json")).unwrap())
            .unwrap();
    assert_eq!(
        cli_before, mcp_before,
        "CLI and MCP audit receipts must match"
    );
    assert_eq!(cli_before["status"], "issues_found");
    assert_eq!(cli_before["summary"]["error_count"], 4);
    assert_eq!(cli_before["summary"]["warning_count"], 2);
    assert_eq!(cli_before["summary"]["by_code"]["OVERLAPPING_ELEMENTS"], 1);
    assert_eq!(cli_before["summary"]["by_code"]["FRAGMENT_WALL"], 1);
    assert_eq!(cli_before["truncated"], false);
    let findings = cli_before["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 6);
    let by_code: BTreeMap<String, &Value> = findings
        .iter()
        .map(|finding| (finding["code"].as_str().unwrap().to_string(), finding))
        .collect();
    assert_eq!(
        by_code.len(),
        6,
        "all six codes must be reported exactly once"
    );
    assert_eq!(
        by_code["OVERLAPPING_ELEMENTS"]["element_ids"],
        json!([defects.square, defects.round])
    );
    assert_eq!(
        by_code["CIRCULATION_WALL_CLASH"]["element_ids"],
        json!([defects.clash_ramp, defects.clash_wall])
    );
    assert_eq!(
        by_code["COLUMN_BLOCKS_OPENING"]["element_ids"],
        json!([defects.blocked_column, defects.door, defects.host_wall])
    );
    assert_eq!(
        by_code["BELOW_STORY_BASE"]["element_ids"],
        json!([defects.sunk_ramp])
    );
    assert_eq!(
        by_code["FLOATING_ELEMENT"]["element_ids"],
        json!([defects.floating_wall])
    );
    assert_eq!(
        by_code["FRAGMENT_WALL"]["element_ids"],
        json!([defects.fragment_wall])
    );
    assert!(
        (by_code["OVERLAPPING_ELEMENTS"]["measured_value"]
            .as_f64()
            .unwrap()
            - 1.0)
            .abs()
            < 1e-6
    );
    assert!(
        (by_code["CIRCULATION_WALL_CLASH"]["measured_value"]
            .as_f64()
            .unwrap()
            - 0.2)
            .abs()
            < 0.01
    );
    assert!(
        (by_code["COLUMN_BLOCKS_OPENING"]["measured_value"]
            .as_f64()
            .unwrap()
            - 0.3)
            .abs()
            < 0.01
    );
    assert!(
        (by_code["BELOW_STORY_BASE"]["measured_value"]
            .as_f64()
            .unwrap()
            - 0.35)
            .abs()
            < 0.01
    );
    assert!(
        (by_code["FLOATING_ELEMENT"]["measured_value"]
            .as_f64()
            .unwrap()
            - 3.2)
            .abs()
            < 0.01
    );
    assert!((by_code["FRAGMENT_WALL"]["measured_value"].as_f64().unwrap() - 0.08).abs() < 1e-3);

    // Persist the raw before receipt.
    std::fs::write(
        acceptance_dir().join("audit-before.json"),
        serde_json::to_vec_pretty(&cli_before).unwrap(),
    )
    .unwrap();

    // Repair all six defects and re-audit through the same real CLI + MCP path.
    let repaired = repaired_project(&defects);
    host.document.editor = Editor::new(repaired.clone());
    let after_root = root.join("after");
    std::fs::create_dir_all(&after_root).unwrap();
    let expected_after = after_root.join("expected-after.json");
    std::fs::write(
        &expected_after,
        serde_json::to_vec_pretty(&json!({
            "mode": "after",
            "status": "ok",
            "error_count": 0,
            "warning_count": 0,
            "codes": {},
            "min_audited": 10
        }))
        .unwrap(),
    )
    .unwrap();
    let stdout = run_audit_scenario(
        &mut endpoint,
        &mut host,
        &socket,
        &after_root,
        &expected_after,
        "after",
    );
    println!("M3 audit after evidence: {stdout}");
    let cli_after: Value = serde_json::from_str(
        &std::fs::read_to_string(after_root.join("audit-after-cli.json")).unwrap(),
    )
    .unwrap();
    let mcp_after: Value = serde_json::from_str(
        &std::fs::read_to_string(after_root.join("audit-after-mcp.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cli_after, mcp_after);
    assert_eq!(cli_after["status"], "ok", "{cli_after}");
    assert_eq!(cli_after["summary"]["error_count"], 0);
    assert_eq!(cli_after["summary"]["warning_count"], 0);
    assert_eq!(cli_after["summary"]["by_code"], json!({}));
    assert_eq!(cli_after["findings"], json!([]));
    assert_eq!(cli_after["truncated"], false);
    assert_eq!(
        host.document.editor.project, repaired,
        "after audit must stay read-only"
    );
    assert_eq!(host.document.editor.revision, 0);
    assert_eq!(host.document.editor.undo.len(), 0);
    std::fs::write(
        acceptance_dir().join("audit-after.json"),
        serde_json::to_vec_pretty(&cli_after).unwrap(),
    )
    .unwrap();
    drop(endpoint);
}

fn clean_two_storey_building() -> Project {
    let mut project = Project::default();
    // 5x5 structural grid = 10 GridElement drafting axes.
    let xs = [0.0, 3.0, 6.0, 9.0, 12.0];
    let ys = [0.0, 3.0, 6.0, 9.0, 12.0];
    let x_labels = ["A", "B", "C", "D", "E"];
    let y_labels = ["1", "2", "3", "4", "5"];
    for (x, label) in xs.into_iter().zip(x_labels) {
        add_grid(
            &mut project,
            label,
            Point::new(x, -2.0),
            Point::new(x, 14.0),
            GridLinePattern::DashDot,
        );
    }
    for (y, label) in ys.into_iter().zip(y_labels) {
        add_grid(
            &mut project,
            label,
            Point::new(-2.0, y),
            Point::new(14.0, y),
            GridLinePattern::DashDot,
        );
    }
    // Story 0: circular columns, envelope walls, door + window, slab, beams,
    // curtain wall, arc wall, grade-level ramp with low side walls.
    for (x, y) in [(0.0, 0.0), (9.0, 0.0), (0.0, 6.0), (9.0, 6.0)] {
        column(
            &mut project,
            0,
            x,
            y,
            ColumnSection::Circular { diameter: 0.4 },
            3.2,
        );
    }
    project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(0.0, 6.0),
            thickness: 0.2,
            height: 3.2,
        },
    );
    project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(9.0, 0.0),
            end: Point::new(9.0, 6.0),
            thickness: 0.2,
            height: 3.2,
        },
    );
    let north_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0.0, 6.0),
            end: Point::new(9.0, 6.0),
            thickness: 0.2,
            height: 3.2,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: north_wall,
            kind: OpeningKind::Door,
            width: 1.0,
            height: 2.1,
            sill: 0.0,
            offset: 1.5,
        },
    );
    project.add(
        0,
        Material::Glass,
        Shape::Opening {
            host_wall: north_wall,
            kind: OpeningKind::Window,
            width: 1.8,
            height: 1.4,
            sill: 1.0,
            offset: 6.0,
        },
    );
    // Normal slab extrudes downward from the story top: never BELOW_STORY_BASE.
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(9.0, 6.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    // Normal beams extrude downward from top_offset: never BELOW_STORY_BASE.
    project.add(
        0,
        Material::Timber,
        Shape::Beam {
            start: Point::new(0.0, 0.0),
            end: Point::new(9.0, 0.0),
            width: 0.2,
            height: 0.3,
            top_offset: 3.2,
            slant_angle: 0.0,
            arc: None,
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Beam {
            start: Point::new(0.0, 6.0),
            end: Point::new(9.0, 6.0),
            width: 0.2,
            height: 0.3,
            top_offset: 3.2,
            slant_angle: 0.0,
            arc: None,
        },
    );
    project.add(
        0,
        Material::Glass,
        Shape::CurtainWall {
            spec: CurtainWallSpec {
                start: Point::new(1.0, 0.0),
                end: Point::new(8.0, 0.0),
                height: 3.2,
                ..Default::default()
            },
        },
    );
    let arc_wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(20.0, 0.0),
            end: Point::new(20.0, 4.0),
            thickness: 0.2,
            height: 3.2,
        },
    );
    if let Some(element) = project.elements.iter_mut().find(|e| e.id == arc_wall) {
        element.wall_contour = Some(WallContour::Arc {
            arc: ArcSegment {
                radius: 3.0,
                clockwise: false,
                large_arc: false,
            },
        });
    }
    project.add(
        0,
        Material::WhitePlaster,
        Shape::Ramp {
            spec: RampSpec {
                start: Point::new(0.0, 10.0),
                end: Point::new(6.0, 10.0),
                width: 1.4,
                bottom_offset: 0.0,
                total_rise: 1.2,
                slab_thickness: 0.18,
                side_wall_height: 0.7,
                side_wall_thickness: 0.1,
                ..Default::default()
            },
        },
    );
    // A normal straight Stair has a sloped soffit below its story base. That
    // theoretical drop is an allowance and must not cause BELOW_STORY_BASE.
    project.add(
        0,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                start: Point::new(12.0, 10.0),
                end: Point::new(16.8, 10.0),
                width: 1.1,
                total_rise: 3.2,
                risers: 18,
                slab_thickness: 0.10,
                handrail_height: 1.0,
                kind: openarchi_core::stairs::StairKind::Straight,
                bottom_offset: 0.0,
            },
        },
    );
    // Story 1: two double-sided cantilevered slabs (top at 3.2).
    project.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-1.25, 0.0),
            max: Point::new(4.4, 6.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    project.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(4.6, 0.0),
            max: Point::new(10.25, 6.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    for (x, y) in [(0.0, 0.0), (9.0, 0.0), (0.0, 6.0), (9.0, 6.0)] {
        column(
            &mut project,
            1,
            x,
            y,
            ColumnSection::Circular { diameter: 0.4 },
            3.0,
        );
    }
    project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(0.0, 6.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(9.0, 0.0),
            end: Point::new(9.0, 6.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0.0, 6.0),
            end: Point::new(9.0, 6.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    project.add(
        1,
        Material::Timber,
        Shape::Beam {
            start: Point::new(0.0, 3.0),
            end: Point::new(9.0, 3.0),
            width: 0.2,
            height: 0.3,
            top_offset: 3.0,
            slant_angle: 0.0,
            arc: None,
        },
    );
    project
}

#[test]
fn clean_two_storey_building_has_zero_audit_findings() {
    let project = clean_two_storey_building();
    let report = model_audit::audit(&project, &audit_request()).unwrap();
    println!(
        "M3 clean building audit: status={} audited={} summary={}",
        report["status"], report["audited_elements"], report["summary"]
    );
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["summary"]["error_count"], 0, "{report}");
    assert_eq!(report["summary"]["warning_count"], 0, "{report}");
    assert_eq!(report["summary"]["by_code"], json!({}));
    assert_eq!(report["findings"], json!([]));
    assert_eq!(report["truncated"], false);
    assert_eq!(
        report["audited_elements"].as_u64().unwrap() as usize,
        project.elements.len(),
        "every element in the clean building must be audited"
    );
    assert!(
        project
            .elements
            .iter()
            .any(|element| matches!(element.shape, Shape::CurtainWall { .. }))
    );
    assert!(
        project
            .elements
            .iter()
            .any(|element| matches!(element.shape, Shape::Ramp { .. }))
    );
    assert!(
        project
            .elements
            .iter()
            .any(|element| matches!(element.shape, Shape::Stair { .. }))
    );
    assert!(
        project
            .elements
            .iter()
            .any(|element| element.wall_contour.is_some())
    );
    assert!(
        project
            .elements
            .iter()
            .filter(|element| element.kind() == "Grid Element")
            .count()
            == 10
    );
}

#[test]
fn multi_module_scripts_rerun_isolated_and_stale_revision_conflicts() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-m3-multiscript-{}-{}",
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
    let stdout_path = root.join("stdout.txt");
    let stderr_path = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/m3_multi_script_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(300),
        "M3 multi-script scenario",
    );
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "M3 multi-script scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"pass\""), "{stdout}");
    println!("M3 multi-script evidence: {stdout}");

    let result: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("multi-script-result.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(result["status"], "pass");
    assert_eq!(result["removed_keys"], json!(["col_C3"]));
    assert_eq!(result["changed_keys"], json!(["col_A1"]));
    let a_ids = result["a_ids"].as_object().unwrap();
    let a2_ids = result["a2_ids"].as_object().unwrap();
    let b_ids = result["b_ids"].as_object().unwrap();
    assert_eq!(a_ids.len(), 15, "10 grid axes + 5 columns in module A");
    assert_eq!(a2_ids.len(), 14, "module A v2 removes exactly one column");
    assert_eq!(b_ids.len(), 5, "4 walls + 1 ramp in module B");
    let deleted_id = a_ids["col_C3"].as_u64().unwrap();
    let changed_id = a2_ids["col_A1"].as_u64().unwrap();
    assert_eq!(changed_id, a_ids["col_A1"].as_u64().unwrap());

    let project = &host.document.editor.project;
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for element in &project.elements {
        *kinds.entry(element.kind().to_string()).or_default() += 1;
    }
    assert_eq!(project.elements.len(), 19, "15 - 1 module A + 5 module B");
    assert_eq!(kinds.get("Grid Element").copied().unwrap_or(0), 10);
    assert_eq!(kinds.get("Column").copied().unwrap_or(0), 4);
    assert_eq!(kinds.get("Wall").copied().unwrap_or(0), 4);
    assert_eq!(kinds.get("Ramp").copied().unwrap_or(0), 1);
    assert!(
        project
            .elements
            .iter()
            .all(|element| element.id != deleted_id),
        "remove_obsolete must delete col_C3"
    );
    let changed = project
        .elements
        .iter()
        .find(|element| element.id == changed_id)
        .expect("col_A1 must survive the controlled re-run");
    assert_eq!(changed.material, Material::WhitePlaster);
    assert!(matches!(changed.shape, Shape::Column { .. }));
    // Every module B element survives with its original id.
    for (key, id) in b_ids {
        let id = id.as_u64().unwrap();
        assert!(
            project.elements.iter().any(|element| element.id == id),
            "module B element {key} ({id}) must be untouched"
        );
    }
    // Script provenance: A1, B1, A2 with A2 bound to A1's run_id.
    assert_eq!(
        project.script_records.len(),
        3,
        "A1, B1 and A2 provenance records"
    );
    let a1_run = result["run_a1"].as_str().unwrap();
    let last = project.script_records.last().unwrap();
    assert_eq!(last.source.base_run_id.as_deref(), Some(a1_run));
    assert_eq!(last.removed_keys, vec!["col_C3".to_string()]);
    assert_eq!(
        last.source
            .update_policy
            .as_ref()
            .map(|policy| policy.remove_obsolete),
        Some(true)
    );
    // Final model stays audit-clean.
    let report = model_audit::audit(project, &audit_request()).unwrap();
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["summary"]["error_count"], 0);
    assert_eq!(report["summary"]["warning_count"], 0);
    std::fs::write(
        acceptance_dir().join("multi-script-result.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .unwrap();
    drop(endpoint);
}
