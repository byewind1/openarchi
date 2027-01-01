//! P4 acceptance tests: native IFC4 STEP-21 export and structural self-validator.

mod common;
use openarchi_core::column::ColumnSection;
use openarchi_core::concept_mass::ConceptMassSpec;
use openarchi_core::curtain_wall::CurtainWallSpec;
use openarchi_core::drafting::{DraftingGeometry, DraftingSpec};
use openarchi_core::grid_element::{GridElementSpec, GridLinePattern};
use openarchi_core::ifc_export::{
    IfcExportOptions, export_project_to_ifc4, export_project_to_ifc4_file, validate_ifc4_text,
};
use openarchi_core::model::{
    ArcSegment, ModelAdapter, OpeningKind, Point, Project, Shape, SlabContour, Story, WallContour,
};
use openarchi_core::railing::RailingSpec;
use openarchi_core::ramp::RampSpec;
use openarchi_core::roof::RoofSpec;
use openarchi_core::stairs::StairSpec;
use openarchi_core::storage::JsonAdapter;
use openarchi_core::surfaces::Material;
use openarchi_core::zones::ZoneSpec;
use openarchi_core::zones::surfaces::ZoneSurface;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    common::repo_root()
}

fn acceptance_dir() -> PathBuf {
    let dir = manifest_dir().join("target/p4-ifc-acceptance");
    std::fs::create_dir_all(&dir).expect("create acceptance directory");
    dir
}

fn asset_path() -> PathBuf {
    manifest_dir().join("assets/examples/nanting-villa.openarchi.json")
}

fn load_nanting() -> Project {
    let bytes = std::fs::read(asset_path()).expect("read public example");
    JsonAdapter
        .import(&bytes)
        .expect("public example must pass the project import validator")
}

fn rename(project: &mut Project, id: u64, name: &str) {
    project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .expect("element exists")
        .name = name.to_string();
}

fn rect_points(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Vec<Point> {
    vec![
        Point::new(min_x, min_y),
        Point::new(max_x, min_y),
        Point::new(max_x, max_y),
        Point::new(min_x, max_y),
    ]
}

fn synthetic_project() -> Project {
    let mut project = Project::default();
    project.name = "南庭测试项目".into();
    project.stories = vec![
        Story {
            id: 0,
            name: "首层".into(),
            elevation: 0.0,
        },
        Story {
            id: 1,
            name: "二层".into(),
            elevation: 3.2,
        },
    ];

    // Straight wall with a hosted door and window.
    let wall = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(6.0, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    rename(&mut project, wall, "首层外墙");

    let door = project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Door,
            width: 0.9,
            height: 2.1,
            sill: 0.0,
            offset: 2.0,
        },
    );
    rename(&mut project, door, "入口门");

    let window = project.add(
        0,
        Material::Glass,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Window,
            width: 1.2,
            height: 1.4,
            sill: 0.9,
            offset: 4.5,
        },
    );
    rename(&mut project, window, "客厅窗");

    // Curved wall.
    let arc_wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(6.0, 0.0),
            end: Point::new(10.0, 0.0),
            thickness: 0.2,
            height: 3.0,
        },
    );
    project
        .elements
        .iter_mut()
        .find(|element| element.id == arc_wall)
        .expect("arc wall")
        .wall_contour = Some(WallContour::Arc {
        arc: ArcSegment {
            radius: 5.0,
            clockwise: false,
            large_arc: false,
        },
    });
    rename(&mut project, arc_wall, "弧形外墙");

    // Ground slab with a rectangular opening.
    let slab = project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(10.0, 6.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    project
        .elements
        .iter_mut()
        .find(|element| element.id == slab)
        .expect("slab")
        .slab_contour = Some(SlabContour {
        points: rect_points(0.0, 0.0, 10.0, 6.0),
        arcs: vec![],
        holes: vec![SlabContour {
            points: rect_points(2.0, 2.0, 4.0, 4.0),
            arcs: vec![],
            holes: vec![],
            elevation: 0.0,
            edge_settings: vec![],
        }],
        elevation: 0.0,
        edge_settings: vec![],
    });
    rename(&mut project, slab, "首层楼板（带洞）");

    // Upper floor slab.
    let upper_slab = project.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0.0, 0.0),
            max: Point::new(6.0, 4.0),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    rename(&mut project, upper_slab, "二层楼板");

    // Column.
    let column = project.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(1.0, 5.0),
            section: ColumnSection::Rectangular {
                width: 0.4,
                depth: 0.4,
            },
            height: 3.0,
            bottom_offset: 0.0,
            axis_rotation: 0.0,
            inclination: None,
            plan: Default::default(),
        },
    );
    rename(&mut project, column, "结构柱 A'1");

    // Beam.
    let beam = project.add(
        1,
        Material::Concrete,
        Shape::Beam {
            start: Point::new(0.5, 1.0),
            end: Point::new(5.5, 1.0),
            width: 0.3,
            height: 0.4,
            top_offset: 0.0,
            slant_angle: 0.0,
            arc: None,
        },
    );
    rename(&mut project, beam, "屋面梁");

    // Ramp.
    let ramp = project.add(
        0,
        Material::Concrete,
        Shape::Ramp {
            spec: RampSpec {
                start: Point::new(1.0, 6.5),
                end: Point::new(4.0, 6.5),
                width: 1.2,
                bottom_offset: 0.0,
                total_rise: 1.2,
                slab_thickness: 0.18,
                side_wall_height: 0.9,
                side_wall_thickness: 0.1,
                ..Default::default()
            },
        },
    );
    rename(&mut project, ramp, "无障碍坡道");

    // Stair.
    let stair = project.add(
        0,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                start: Point::new(5.0, 6.5),
                end: Point::new(8.5, 6.5),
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
    rename(&mut project, stair, "主楼梯");

    // Roof.
    let roof = project.add(
        1,
        Material::Concrete,
        Shape::Roof {
            spec: RoofSpec {
                contour: None,
                pivot_start: Point::new(0.0, 0.0),
                pivot_end: Point::new(6.0, 0.0),
                rise_left: true,
                min: Point::new(0.0, 0.0),
                max: Point::new(6.0, 4.0),
                pitch: 0.0,
                thickness: 0.2,
                pivot_offset: 0.0,
            },
        },
    );
    rename(&mut project, roof, "二层屋面");

    // Curtain wall.
    let curtain = project.add(
        0,
        Material::Aluminium,
        Shape::CurtainWall {
            spec: CurtainWallSpec {
                start: Point::new(0.0, 4.0),
                end: Point::new(4.0, 4.0),
                bottom_offset: 0.0,
                height: 2.8,
                column_count: 3,
                row_count: 2,
                ..Default::default()
            },
        },
    );
    rename(&mut project, curtain, "玻璃幕墙");

    // Railing.
    let railing = project.add(
        1,
        Material::Metal,
        Shape::Railing {
            spec: RailingSpec {
                start: Point::new(0.0, 3.5),
                end: Point::new(4.0, 3.5),
                bottom_offset: 0.0,
                height: 1.1,
                post_spacing: 1.0,
                post_width: 0.06,
                post_depth: 0.06,
                rail_width: 0.06,
                rail_height: 0.05,
                rail_top_heights: vec![],
            },
        },
    );
    rename(&mut project, railing, "二层栏杆");

    // Zone (IfcSpace).
    let zone = project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: ZoneSpec {
                surface: ZoneSurface::default(),
                purpose: "living".into(),
                outline: rect_points(0.2, 0.2, 3.8, 3.8),
                holes: vec![],
                height: 3.0,
                bottom_offset: 0.0,
                label_position: None,
            },
        },
    );
    rename(&mut project, zone, "客厅");

    // Concept mass (IfcBuildingElementProxy).
    let concept = project.add(
        1,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: rect_points(0.5, 0.5, 2.5, 2.5),
                arcs: vec![],
                hole_arcs: vec![],
                holes: vec![],
                height: 2.5,
                bottom_offset: 0.0,
                deformation: vec![],
                polyhedron: None,
                exclude_from_gfa: false,
                imported_open_surface: false,
            },
        },
    );
    rename(&mut project, concept, "二层概念体块");

    // Grid axes: one U axis (1轴, running along Y) and one V axis (A轴,
    // running along X) so the storey forms a legal orthogonal IFCGRID with
    // both UAxes and VAxes populated.
    let grid_u = project.add(
        0,
        Material::Concrete,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::GridElement {
                    spec: GridElementSpec {
                        start: Point::new(-1.0, 0.0),
                        end: Point::new(-1.0, 8.0),
                        label: "1轴".into(),
                        marker_start: true,
                        marker_end: true,
                        radius_m: 0.3,
                        text_height_m: 0.25,
                        line_pattern: GridLinePattern::Solid,
                    },
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    rename(&mut project, grid_u, "1轴");

    let grid_v = project.add(
        0,
        Material::Concrete,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::GridElement {
                    spec: GridElementSpec {
                        start: Point::new(-1.0, 0.0),
                        end: Point::new(10.0, 0.0),
                        label: "A轴".into(),
                        marker_start: true,
                        marker_end: true,
                        radius_m: 0.3,
                        text_height_m: 0.25,
                        line_pattern: GridLinePattern::Solid,
                    },
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    rename(&mut project, grid_v, "A轴");

    project
}

#[test]
fn case1_public_project_exports_valid_deterministic_ifc4() {
    let asset = asset_path();
    let original_bytes = std::fs::read(&asset).expect("read original asset");
    let project = load_nanting();

    let out_dir = acceptance_dir();
    let ifc_path = out_dir.join("nanting-villa.ifc");
    let receipt_path = out_dir.join("nanting-villa-receipt.json");

    let options = IfcExportOptions::default();
    let output = export_project_to_ifc4(&project, &options).expect("export must succeed");
    let receipt = export_project_to_ifc4_file(&project, &ifc_path, &options)
        .expect("file export must succeed");

    // Determinism: two in-memory exports and the file bytes must be identical.
    let second = export_project_to_ifc4(&project, &options).expect("second export");
    assert_eq!(output.text.as_bytes(), second.text.as_bytes());
    assert_eq!(output.receipt, second.receipt);
    let file_bytes = std::fs::read(&ifc_path).expect("read exported ifc");
    assert_eq!(file_bytes, output.text.as_bytes());
    assert_eq!(receipt.bytes_written, file_bytes.len());

    // Validator: zero errors.
    let report = validate_ifc4_text(&output.text).expect("exported IFC must validate");
    assert!(report.project_count == 1);
    assert!(report.building_count >= 1);
    assert_eq!(report.storey_count, project.stories.len());
    assert!(output.receipt.validation_passed);
    assert_eq!(output.receipt.total_entities, report.total_entities);
    assert_eq!(output.receipt.type_counts, report.type_counts);
    assert_eq!(output.receipt.storey_count, project.stories.len());

    // Type counts must match the source model for every major category.
    let mut expected: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut openings = 0usize;
    for element in &project.elements {
        let key = match &element.shape {
            Shape::Wall { .. } => "IFCWALL",
            Shape::Slab { .. } => "IFCSLAB",
            Shape::Column { .. } => "IFCCOLUMN",
            Shape::Beam { .. } => "IFCBEAM",
            Shape::Ramp { .. } => "IFCRAMP",
            Shape::Stair { .. } => "IFCSTAIR",
            Shape::Roof { .. } => "IFCROOF",
            Shape::CurtainWall { .. } => "IFCCURTAINWALL",
            Shape::Railing { .. } => "IFCRAILING",
            Shape::Zone { .. } => "IFCSPACE",
            Shape::ConceptMass { .. }
            | Shape::GsmObject { .. }
            | Shape::Morph { .. }
            | Shape::Mesh { .. }
            | Shape::Shell { .. }
            | Shape::Lamp { .. }
            | Shape::VoidOpening { .. }
            | Shape::WallEnd { .. }
            | Shape::CornerWindow { .. }
            | Shape::Skylight { .. } => "IFCBUILDINGELEMENTPROXY",
            Shape::Opening { kind, .. } => {
                openings += 1;
                match kind {
                    OpeningKind::Door => "IFCDOOR",
                    OpeningKind::Window => "IFCWINDOW",
                    OpeningKind::Void => continue,
                }
            }
            Shape::Drafting { .. } | Shape::Polyline { .. } => continue,
        };
        *expected.entry(key).or_insert(0) += 1;
    }
    for (ifc_type, count) in &expected {
        let actual = report.type_counts.get(*ifc_type).copied().unwrap_or(0);
        assert_eq!(
            actual, *count,
            "IFC type {ifc_type} count must match source model"
        );
    }
    assert_eq!(
        report
            .type_counts
            .get("IFCOPENINGELEMENT")
            .copied()
            .unwrap_or(0),
        openings
    );
    assert_eq!(
        report
            .type_counts
            .get("IFCRELVOIDSELEMENT")
            .copied()
            .unwrap_or(0),
        openings
    );
    assert_eq!(
        report
            .type_counts
            .get("IFCRELFILLSELEMENT")
            .copied()
            .unwrap_or(0),
        openings
    );
    assert!(output.receipt.surface_style_count > 0);
    assert!(report.triangulated_face_set_count > 0);

    // The source asset must be byte-for-byte untouched.
    let after_bytes = std::fs::read(&asset).expect("re-read original asset");
    assert_eq!(original_bytes, after_bytes);

    let receipt_json = serde_json::to_string_pretty(&output.receipt).expect("serialize receipt");
    std::fs::write(&receipt_path, receipt_json).expect("write receipt json");
}

#[test]
fn case2_synthetic_fixture_covers_all_ifc_classes() {
    let project = synthetic_project();
    project
        .validate()
        .expect("synthetic fixture must be a valid project");

    let out_dir = acceptance_dir();
    let ifc_path = out_dir.join("synthetic-all-types.ifc");
    let receipt_path = out_dir.join("synthetic-all-types-receipt.json");

    let options = IfcExportOptions {
        file_name: Some("synthetic-all-types.ifc".into()),
        ..Default::default()
    };
    let output = export_project_to_ifc4(&project, &options).expect("synthetic export");
    let receipt =
        export_project_to_ifc4_file(&project, &ifc_path, &options).expect("synthetic file export");
    assert_eq!(receipt.bytes_written, output.text.len());

    let report = validate_ifc4_text(&output.text).expect("synthetic IFC must validate");
    assert_eq!(report.project_count, 1);
    assert!(report.building_count >= 1);
    assert_eq!(report.storey_count, 2);

    // Every expected IFC class must be present.
    for ifc_type in [
        "IFCPROJECT",
        "IFCSITE",
        "IFCBUILDING",
        "IFCBUILDINGSTOREY",
        "IFCGRID",
        "IFCGRIDAXIS",
        "IFCWALL",
        "IFCSLAB",
        "IFCCOLUMN",
        "IFCBEAM",
        "IFCRAMP",
        "IFCSTAIR",
        "IFCROOF",
        "IFCCURTAINWALL",
        "IFCRAILING",
        "IFCDOOR",
        "IFCWINDOW",
        "IFCOPENINGELEMENT",
        "IFCRELVOIDSELEMENT",
        "IFCRELFILLSELEMENT",
        "IFCSPACE",
        "IFCBUILDINGELEMENTPROXY",
        "IFCTRIANGULATEDFACESET",
        "IFCSURFACESTYLE",
        "IFCSURFACESTYLERENDERING",
        "IFCSTYLEDITEM",
    ] {
        let count = report.type_counts.get(ifc_type).copied().unwrap_or(0);
        assert!(count > 0, "expected at least one {ifc_type} entity");
    }

    // Void/fill pairing is complete: two openings (one door, one window).
    let doors = report.type_counts.get("IFCDOOR").copied().unwrap_or(0);
    let windows = report.type_counts.get("IFCWINDOW").copied().unwrap_or(0);
    let openings = report
        .type_counts
        .get("IFCOPENINGELEMENT")
        .copied()
        .unwrap_or(0);
    let voids = report
        .type_counts
        .get("IFCRELVOIDSELEMENT")
        .copied()
        .unwrap_or(0);
    let fills = report
        .type_counts
        .get("IFCRELFILLSELEMENT")
        .copied()
        .unwrap_or(0);
    assert_eq!(doors, 1);
    assert_eq!(windows, 1);
    assert_eq!(openings, doors + windows);
    assert_eq!(voids, doors + windows);
    assert_eq!(fills, doors + windows);
    assert_eq!(report.rel_voids_count, voids);
    assert_eq!(report.rel_fills_count, fills);

    // Arc wall and holed slab are present as single elements with geometry.
    assert_eq!(report.type_counts.get("IFCWALL").copied().unwrap_or(0), 2);
    assert_eq!(report.type_counts.get("IFCSLAB").copied().unwrap_or(0), 2);
    assert!(report.triangle_count > 0);
    assert!(report.vertex_count > 0);

    // Pure ASCII output with STEP-21 \X2\...\X0\ encoding for Chinese text.
    assert!(output.text.is_ascii(), "IFC output must be pure ASCII");
    assert!(output.text.contains("\\X2\\"));
    assert!(output.text.contains("\\X0\\"));
    // 南庭测试项目
    assert!(output.text.contains("\\X2\\53575EAD6D4B8BD5987976EE\\X0\\"));
    // 首层
    assert!(output.text.contains("\\X2\\99965C42\\X0\\"));
    // 二层
    assert!(output.text.contains("\\X2\\4E8C5C42\\X0\\"));
    // Apostrophes are doubled inside STEP strings, and a name containing a
    // single quote must be emitted as one well-formed literal, never with an
    // extra outer pair of quotes. "结构柱 A'1" -> 结构柱 = 7ED3 6784 67F1.
    assert!(
        output.text.contains("IFCCOLUMN('")
            && output
                .text
                .contains(",'\\X2\\7ED3678467F1\\X0\\ A''1',$,$,#"),
        "column name with apostrophe must be encoded as a single STEP literal"
    );
    // No entity attribute may be wrapped in doubled single quotes
    // (header FILE_NAME legitimately ends with the empty string `''`).
    for line in output.text.lines() {
        if !line.starts_with('#') {
            continue;
        }
        assert!(
            !line.contains(",''"),
            "found a doubled-quoted attribute in: {line}"
        );
        assert!(
            !line.contains("''',"),
            "found a doubled-quoted attribute in: {line}"
        );
    }

    // Grid: exactly one IFCGRID with non-empty UAxes and VAxes, both axes
    // present, and the grid mounted in a storey containment relation.
    let grid_lines: Vec<&str> = output
        .text
        .lines()
        .filter(|line| line.contains("=IFCGRID("))
        .collect();
    assert_eq!(grid_lines.len(), 1, "expected exactly one IFCGRID");
    let grid_line = grid_lines[0];
    assert!(
        grid_line.contains(",(#") && grid_line.matches(",(").count() >= 2,
        "IFCGRID must list non-empty UAxes and VAxes: {grid_line}"
    );
    assert!(
        !grid_line.contains(",$,$,$,$,"),
        "IFCGRID must not leave UAxes or VAxes as $: {grid_line}"
    );
    let grid_args = grid_line.split_once('(').unwrap().1.trim_end_matches(");");
    let grid_attr_count = split_top_level_commas(grid_args).len();
    assert_eq!(
        grid_attr_count, 11,
        "IFCGRID must have exactly 11 attributes: {grid_line}"
    );
    let grid_id = grid_line
        .trim_start_matches('#')
        .split('=')
        .next()
        .expect("grid entity id");
    let grid_ref = format!("#{grid_id}");
    let contained_line = output
        .text
        .lines()
        .find(|line| line.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE("))
        .expect("containment relation");
    assert!(
        contained_line.contains(&grid_ref),
        "IFCGRID {grid_ref} must be mounted via IFCRELCONTAINEDINSPATIALSTRUCTURE"
    );
    // Two grid axes (1轴 vertical -> U, A轴 horizontal -> V).
    assert_eq!(
        report.type_counts.get("IFCGRIDAXIS").copied().unwrap_or(0),
        2
    );

    // GlobalId: every entity that owns one carries a 22-character
    // IfcGloballyUniqueId whose first character is in '0'..='3'.
    let alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz_$";
    let mut global_id_count = 0usize;
    for line in output.text.lines() {
        if !(line.contains("=IFCPROJECT(")
            || line.contains("=IFCSITE(")
            || line.contains("=IFCBUILDING(")
            || line.contains("=IFCBUILDINGSTOREY(")
            || line.contains("=IFCGRID(")
            || line.contains("=IFCREL"))
        {
            continue;
        }
        let args = line.split_once('(').expect("entity args").1;
        let guid = args.split(',').next().expect("guid").trim();
        assert!(
            guid.starts_with('\'') && guid.ends_with('\'') && guid.len() == 24,
            "GlobalId must be a 22-character quoted literal: {guid}"
        );
        let inner = &guid[1..guid.len() - 1];
        assert_eq!(inner.chars().count(), 22, "GlobalId length: {inner}");
        assert!(
            inner.chars().all(|c| alphabet.contains(c)),
            "GlobalId uses characters outside the IFC alphabet: {inner}"
        );
        assert!(
            ('0'..='3').contains(&inner.chars().next().unwrap()),
            "GlobalId must start with '0'..'3': {inner}"
        );
        global_id_count += 1;
    }
    assert!(global_id_count >= 8);

    // STEP real literals never contain a double decimal point.
    for line in output.text.lines() {
        assert!(!line.contains(".."), "double decimal point in: {line}");
    }

    let receipt_json = serde_json::to_string_pretty(&output.receipt).expect("serialize receipt");
    std::fs::write(&receipt_path, receipt_json).expect("write receipt json");
}

#[test]
fn case3_validator_rejects_broken_documents() {
    let project = load_nanting();
    let output = export_project_to_ifc4(&project, &IfcExportOptions::default())
        .expect("baseline export must succeed");
    let valid = output.text;
    validate_ifc4_text(&valid).expect("baseline document must validate");

    // (a) Dangling reference.
    let dangling = valid.replacen("=IFCWALL(", "=IFCWALL(#999999,", 1);
    assert_ne!(dangling, valid);
    let errors = validate_ifc4_text(&dangling).expect_err("dangling ref must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("#999999") && message.contains("undefined")),
        "expected dangling reference error, got {errors:?}"
    );

    // (b) Missing IfcProject.
    let missing_project: String = valid
        .lines()
        .filter(|line| !line.contains("=IFCPROJECT("))
        .collect::<Vec<_>>()
        .join("\n");
    let errors = validate_ifc4_text(&missing_project).expect_err("missing project must fail");
    assert!(
        errors.iter().any(|message| message.contains("IfcProject")),
        "expected missing IfcProject error, got {errors:?}"
    );

    // (c) Triangle coordinate index out of range.
    let bad_index = valid.replacen("((1,2,3)", "((999999,2,3)", 1);
    assert_ne!(bad_index, valid);
    let errors = validate_ifc4_text(&bad_index).expect_err("out-of-range index must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("out of range") && message.contains("999999")),
        "expected out-of-range index error, got {errors:?}"
    );

    // (d) Duplicate entity id.
    let duplicate = valid.replacen("DATA;\n", "DATA;\n#1=IFCPERSON($,$,'Dup',$,$,$,$,$);\n", 1);
    let errors = validate_ifc4_text(&duplicate).expect_err("duplicate id must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("duplicate entity id #1")),
        "expected duplicate id error, got {errors:?}"
    );

    // (e) Wrong FILE_SCHEMA.
    let wrong_schema = valid.replacen("FILE_SCHEMA(('IFC4'))", "FILE_SCHEMA(('IFC2X3'))", 1);
    let errors = validate_ifc4_text(&wrong_schema).expect_err("wrong schema must fail");
    assert!(
        errors.iter().any(|message| message.contains("FILE_SCHEMA")),
        "expected FILE_SCHEMA error, got {errors:?}"
    );

    // (f) Broken opening relation target.
    let broken_relation = valid.replacen("=IFCRELVOIDSELEMENT(", "=IFCRELVOIDSELEMENT(#999999,", 1);
    let errors = validate_ifc4_text(&broken_relation).expect_err("broken relation must fail");
    assert!(
        errors.iter().any(|message| message.contains("#999999")),
        "expected relation reference error, got {errors:?}"
    );

    // ---- Second-round hardening: the six rejected defects ----

    // 6a) Double-wrapped STEP string literal (''Site'').
    let double_quoted = valid.replacen(",'Site',", ",''Site'',", 1);
    assert_ne!(double_quoted, valid);
    let errors = validate_ifc4_text(&double_quoted).expect_err("''Site'' must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("string literal")),
        "expected string literal error, got {errors:?}"
    );

    // 6a) Double-wrapped UTF-16 name literal (''\X2\...\X0\'').
    let double_utf16 = valid.replacen(",'\\X2\\", ",''\\X2\\", 1);
    if double_utf16 != valid {
        let errors = validate_ifc4_text(&double_utf16).expect_err("''\\X2\\ must fail");
        assert!(
            errors
                .iter()
                .any(|message| message.contains("string literal")),
            "expected string literal error, got {errors:?}"
        );
    }

    // 6b) Double decimal point (3.2.).
    let double_dot = valid.replacen("3.2,", "3.2.,", 1);
    assert_ne!(double_dot, valid);
    let errors = validate_ifc4_text(&double_dot).expect_err("3.2. must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("malformed numeric literal")),
        "expected numeric literal error, got {errors:?}"
    );

    // 6b) Non-finite numeric literal (NaN / Infinity).
    let nan_value = valid.replacen("3.2,", "NaN,", 1);
    assert_ne!(nan_value, valid);
    let errors = validate_ifc4_text(&nan_value).expect_err("NaN must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("malformed literal") || message.contains("non-finite")),
        "expected literal error, got {errors:?}"
    );
    let inf_value = valid.replacen("3.2,", "Infinity,", 1);
    let errors = validate_ifc4_text(&inf_value).expect_err("Infinity must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("malformed literal") || message.contains("non-finite")),
        "expected literal error, got {errors:?}"
    );

    // 6c) GlobalId with illegal first character ('A' encodes > 2 bits):
    // replace the whole first attribute of the first IFCWALL.
    let wall_line = valid
        .lines()
        .find(|line| line.contains("=IFCWALL("))
        .expect("wall line")
        .to_string();
    let wall_guid = wall_line
        .split_once('(')
        .unwrap()
        .1
        .split(',')
        .next()
        .unwrap()
        .trim()
        .to_string();
    let bad_first_guid = format!("'A{}'", &wall_guid[2..wall_guid.len() - 1]);
    let bad_first = valid.replacen(
        &wall_line,
        &wall_line.replacen(&wall_guid, &bad_first_guid, 1),
        1,
    );
    assert_ne!(bad_first, valid);
    let errors = validate_ifc4_text(&bad_first).expect_err("GlobalId starting with A must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("GlobalId") && message.contains("'0'..'3'")),
        "expected GlobalId first-character error, got {errors:?}"
    );

    // 6c) GlobalId with wrong length (23 characters).
    let bad_length = valid.replacen(
        &wall_line,
        &wall_line.replacen(
            &wall_guid,
            &format!("'0{}'", &wall_guid[1..wall_guid.len() - 1]),
            1,
        ),
        1,
    );
    assert_ne!(bad_length, valid);
    let errors = validate_ifc4_text(&bad_length).expect_err("23-char GlobalId must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("GlobalId") && message.contains("22 characters")),
        "expected GlobalId length error, got {errors:?}"
    );

    // 6c) GlobalId with a character outside the IFC Base64 alphabet.
    let bad_alphabet_guid = format!("'0-{}'", &wall_guid[3..wall_guid.len() - 1]);
    let bad_alphabet = valid.replacen(
        &wall_line,
        &wall_line.replacen(&wall_guid, &bad_alphabet_guid, 1),
        1,
    );
    assert_ne!(bad_alphabet, valid);
    let errors = validate_ifc4_text(&bad_alphabet).expect_err("GlobalId with '-' must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("GlobalId") && message.contains("illegal character")),
        "expected GlobalId alphabet error, got {errors:?}"
    );

    // 6d) IfcCartesianPointList3D carrying a second attribute.
    let point_list_line = valid
        .lines()
        .find(|line| line.contains("=IFCCARTESIANPOINTLIST3D("))
        .expect("point list line")
        .to_string();
    let point_list_extra = valid.replacen(
        &point_list_line,
        &point_list_line.replacen("));", "),$);", 1),
        1,
    );
    assert_ne!(point_list_extra, valid);
    let errors =
        validate_ifc4_text(&point_list_extra).expect_err("2-attribute point list must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcCartesianPointList3D") && message.contains('1')),
        "expected point-list attribute count error, got {errors:?}"
    );

    // 6e) IfcGrid with VAxes = $ (single-direction grid is illegal in IFC4).
    // The public villa asset has no GridElement, so splice a legal two-axis
    // grid (with fresh axis entities) into the baseline document first and
    // mount it, then derive each broken variant from it.
    let synthetic_grid = [
        "#9001=IFCCARTESIANPOINT((0.,0.,0.));",
        "#9002=IFCCARTESIANPOINT((0.,8.,0.));",
        "#9003=IFCPOLYLINE((#9001,#9002));",
        "#9004=IFCGRIDAXIS('1轴',#9003,.T.);",
        "#9005=IFCCARTESIANPOINT((0.,0.,0.));",
        "#9006=IFCCARTESIANPOINT((10.,0.,0.));",
        "#9007=IFCPOLYLINE((#9005,#9006));",
        "#9008=IFCGRIDAXIS('A轴',#9007,.T.);",
        "#9009=IFCGRID('0123456789012345678901',$,$,$,$,#1,$,(#9004),(#9008),$,$);",
    ]
    .join("\n");
    let with_grid = valid.replacen(
        "ENDSEC;\nEND-ISO-10303-21;",
        &format!("{synthetic_grid}\nENDSEC;\nEND-ISO-10303-21;"),
        1,
    );
    // Mount #9009 into the first containment relation.
    let with_grid = {
        let mut lines: Vec<String> = with_grid.lines().map(str::to_string).collect();
        for line in lines.iter_mut() {
            if line.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE(")
                && let Some(pos) = line.find(",(")
            {
                line.insert_str(pos + 1, "#9009,");
                break;
            }
        }
        lines.join("\n")
    };
    validate_ifc4_text(&with_grid).expect("spliced baseline with legal grid must validate");

    let grid_line = with_grid
        .lines()
        .find(|line| line.contains("=IFCGRID("))
        .expect("grid line")
        .to_string();
    let grid_id = grid_line
        .trim_start_matches('#')
        .split('=')
        .next()
        .unwrap()
        .to_string();
    let broken_grid = with_grid.replacen(&grid_line, &grid_line.replacen(",(#9008),", ",$,", 1), 1);
    assert_ne!(broken_grid, with_grid);
    let errors = validate_ifc4_text(&broken_grid).expect_err("IFCGRID with VAxes=$ must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcGrid") && message.contains("VAxes")),
        "expected IFCGRID VAxes error, got {errors:?}"
    );

    // 6e) IfcGrid with an empty UAxes list.
    let empty_u = with_grid.replacen(&grid_line, &grid_line.replacen(",(#9004),", ",(),", 1), 1);
    let errors = validate_ifc4_text(&empty_u).expect_err("IFCGRID with empty UAxes must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcGrid") && message.contains("UAxes")),
        "expected IFCGRID UAxes error, got {errors:?}"
    );

    // 6e) IfcGrid not referenced by any IFCRELCONTAINEDINSPATIALSTRUCTURE.
    let unmounted = with_grid.replace(",#9009", "");
    assert_ne!(unmounted, with_grid);
    let errors = validate_ifc4_text(&unmounted).expect_err("unmounted IFCGRID must fail");
    assert!(
        errors.iter().any(|message| message.contains("IfcGrid")
            && message.contains("IFCRELCONTAINEDINSPATIALSTRUCTURE")),
        "expected unmounted IFCGRID error, got {errors:?}"
    );
    let _ = grid_id;

    // 6e) IfcGrid with 12 attributes (an extra trailing `$` beyond the 11
    // attributes defined by IFC4) must be rejected.
    let twelve_attr =
        with_grid.replacen(&grid_line, &grid_line.replacen(",$,$);", ",$,$,$);", 1), 1);
    assert_ne!(twelve_attr, with_grid);
    let errors = validate_ifc4_text(&twelve_attr).expect_err("12-attribute IFCGRID must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcGrid") && message.contains("exactly 11")),
        "expected IFCGRID attribute count error, got {errors:?}"
    );
    // And 10 attributes (missing PredefinedType) must be rejected too.
    let ten_attr = with_grid.replacen(&grid_line, &grid_line.replacen(",$,$);", ",$);", 1), 1);
    assert_ne!(ten_attr, with_grid);
    let errors = validate_ifc4_text(&ten_attr).expect_err("10-attribute IFCGRID must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcGrid") && message.contains("exactly 11")),
        "expected IFCGRID attribute count error, got {errors:?}"
    );

    // 6f) IfcRelVoidsElement: RelatedOpeningElement (6) is not an IfcOpeningElement.
    let voids_line = valid
        .lines()
        .find(|line| line.contains("=IFCRELVOIDSELEMENT("))
        .expect("voids line")
        .to_string();
    let voids_id = voids_line
        .trim_start_matches('#')
        .split('=')
        .next()
        .unwrap()
        .to_string();
    // A wall is a building element but not an opening, so using it as the
    // RelatedOpeningElement (6) must be rejected.
    let wall_id = valid
        .lines()
        .find(|line| line.contains("=IFCWALL("))
        .expect("wall line")
        .trim_start_matches('#')
        .split('=')
        .next()
        .unwrap()
        .to_string();
    let broken_voids_line =
        format!("IFCRELVOIDSELEMENT('0123456789012345678901',$,$,$,#{wall_id},#{wall_id});");
    let broken_voids = valid.replacen(&voids_line, &format!("#{voids_id}={broken_voids_line}"), 1);
    let errors = validate_ifc4_text(&broken_voids).expect_err("bad voids target must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcRelVoidsElement")
                && message.contains("RelatedOpeningElement")
                && message.contains("IFCOPENINGELEMENT")),
        "expected IfcRelVoidsElement target error, got {errors:?}"
    );
    // And RelatingBuildingElement (5) must point at a building element, not an opening.
    let opening_id = valid
        .lines()
        .find(|line| line.contains("=IFCOPENINGELEMENT("))
        .expect("opening line")
        .trim_start_matches('#')
        .split('=')
        .next()
        .unwrap()
        .to_string();
    let broken_voids_host_line =
        format!("IFCRELVOIDSELEMENT('0123456789012345678901',$,$,$,#{opening_id},#{opening_id});");
    let broken_voids_host = valid.replacen(
        &voids_line,
        &format!("#{voids_id}={broken_voids_host_line}"),
        1,
    );
    let errors = validate_ifc4_text(&broken_voids_host).expect_err("opening as host must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcRelVoidsElement")
                && message.contains("RelatingBuildingElement")),
        "expected IfcRelVoidsElement host error, got {errors:?}"
    );

    // 6f) IfcRelFillsElement: RelatingOpeningElement (5) must be an opening.
    let fills_line = valid
        .lines()
        .find(|line| line.contains("=IFCRELFILLSELEMENT("))
        .expect("fills line")
        .to_string();
    let fills_id = fills_line
        .trim_start_matches('#')
        .split('=')
        .next()
        .unwrap()
        .to_string();
    let broken_fills_line =
        format!("IFCRELFILLSELEMENT('0123456789012345678901',$,$,$,#{wall_id},#{opening_id});");
    let broken_fills = valid.replacen(&fills_line, &format!("#{fills_id}={broken_fills_line}"), 1);
    let errors = validate_ifc4_text(&broken_fills).expect_err("bad fills opening must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcRelFillsElement")
                && message.contains("RelatingOpeningElement")
                && message.contains("IFCOPENINGELEMENT")),
        "expected IfcRelFillsElement opening error, got {errors:?}"
    );
    // RelatedBuildingElement (6) must be a building element, not an opening.
    let broken_fills_target_line =
        format!("IFCRELFILLSELEMENT('0123456789012345678901',$,$,$,#{opening_id},#{opening_id});");
    let broken_fills_target = valid.replacen(
        &fills_line,
        &format!("#{fills_id}={broken_fills_target_line}"),
        1,
    );
    let errors =
        validate_ifc4_text(&broken_fills_target).expect_err("opening as fill target must fail");
    assert!(
        errors
            .iter()
            .any(|message| message.contains("IfcRelFillsElement")
                && message.contains("RelatedBuildingElement")),
        "expected IfcRelFillsElement target error, got {errors:?}"
    );

    // 6-gate) Validation failure prevents writing to disk: a project that
    // cannot produce valid IFC must return Err from export_project_to_ifc4_file
    // and must not create or overwrite the target file.
    let mut broken_project = load_nanting();
    // A project with a non-finite story elevation is rejected before writing.
    broken_project.stories[0].elevation = f64::NAN;
    let target = acceptance_dir().join("must-not-exist.ifc");
    let _ = std::fs::remove_file(&target);
    let err = export_project_to_ifc4_file(&broken_project, &target, &IfcExportOptions::default())
        .expect_err("invalid project must not write");
    assert!(matches!(
        err,
        openarchi_core::ifc_export::IfcExportError::InvalidProject(_)
    ));
    assert!(!target.exists(), "failed export must not create a file");

    // Sanity: the exporter writes an actual file only through the explicit path.
    let _ = Path::new(&output.receipt.file_name);
    let _ = voids_id;
}

#[test]
fn case4_wall_void_exports_opening_without_fill() {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(5.0, 0.0),
            thickness: 0.25,
            height: 3.0,
        },
    );
    let void_id = project.add(
        0,
        Material::WhitePlaster,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Void,
            width: 1.6,
            height: 1.4,
            sill: 0.8,
            offset: 2.5,
        },
    );
    rename(&mut project, void_id, "立面净洞口");

    let output = export_project_to_ifc4(&project, &IfcExportOptions::default())
        .expect("wall Void must export cleanly");
    let report = validate_ifc4_text(&output.text).expect("Void IFC must validate");
    assert_eq!(report.type_counts.get("IFCWALL").copied().unwrap_or(0), 1);
    assert_eq!(
        report
            .type_counts
            .get("IFCOPENINGELEMENT")
            .copied()
            .unwrap_or(0),
        1
    );
    assert_eq!(
        report
            .type_counts
            .get("IFCRELVOIDSELEMENT")
            .copied()
            .unwrap_or(0),
        1
    );
    assert_eq!(report.type_counts.get("IFCDOOR").copied().unwrap_or(0), 0);
    assert_eq!(report.type_counts.get("IFCWINDOW").copied().unwrap_or(0), 0);
    assert_eq!(
        report
            .type_counts
            .get("IFCRELFILLSELEMENT")
            .copied()
            .unwrap_or(0),
        0
    );
    assert!(output.receipt.warnings.is_empty());
}

/// Split a STEP argument list on top-level commas, respecting nested
/// parentheses and quoted strings (used to count IfcGrid attributes).
fn split_top_level_commas(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_string = false;
    let mut current = String::new();
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_string {
            current.push(ch);
            if ch == '\'' {
                if chars.peek() == Some(&'\'') {
                    current.push(chars.next().unwrap());
                } else {
                    in_string = false;
                }
            }
            continue;
        }
        match ch {
            '\'' => {
                in_string = true;
                current.push(ch);
            }
            '(' => {
                depth += 1;
                current.push(ch);
            }
            ')' => {
                depth -= 1;
                current.push(ch);
            }
            ',' if depth == 0 => {
                out.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    out.push(current.trim().to_string());
    out
}

#[test]
fn ifc4_handoff_property_sets_receipt_and_determinism() {
    let mut project = Project::default();
    let wall_ext = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0.0, 0.0),
            end: Point::new(6.0, 0.0),
            thickness: 0.24,
            height: 3.0,
        },
    );
    let el = project
        .elements
        .iter_mut()
        .find(|e| e.id == wall_ext)
        .unwrap();
    el.semantic_key = Some("cmp.ext.south".into());
    el.scope = Some("compiled".into());
    el.compiled_from = Some(openarchi_core::model::CompiledFrom {
        zone_keys: vec!["zone.lobby".into()],
        edge_id: "ext:zone.lobby:S:0:0..6000".into(),
    });
    let out1 = export_project_to_ifc4(&project, &IfcExportOptions::default()).unwrap();
    let out2 = export_project_to_ifc4(&project, &IfcExportOptions::default()).unwrap();
    assert_eq!(
        out1.text, out2.text,
        "repeated export must be byte-identical"
    );
    assert!(out1.receipt.validation_passed);
    assert!(out1.receipt.handoff_notice.contains("not a statutory"));
    assert!(out1.receipt.audit_score <= 100);
    assert!(out1.text.contains("Pset_WallCommon"));
    assert!(out1.text.contains("OpenArchi_DesignIntent"));
    assert!(out1.text.contains("IFCRELDEFINESBYPROPERTIES"));
    assert!(out1.text.contains("'IsExternal'"));
    assert!(out1.text.contains("'LoadBearing'"));
    assert!(out1.text.contains("'semantic_key'"));
    assert!(out1.text.contains("'compiled_from'"));
    validate_ifc4_text(&out1.text).expect("valid IFC4 with property sets");
}
