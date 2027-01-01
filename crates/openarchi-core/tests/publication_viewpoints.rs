//! S2 multi-source A3 layouts: engineering viewpoints (Section / Elevation /
//! Interior Elevation / Detail / 3D Document) captured into publication scenes
//! and published as multi-page vector PDF, with deletion protection, v59
//! storage gating, legacy byte compatibility and a real CLI subprocess.
mod common;
use openarchi_core::{
    command::ModelCommand,
    editor::Editor,
    model::{Material, OpeningKind, Point, Project, Shape},
    publication::{self, Edit, ItemKind, LayoutSource, LayoutViewpointKind, UpdateMode},
    storage,
    viewpoint_projections::{
        DetailMode, Document3dSpec, ElevationSpec, InteriorElevationGroupSpec,
        InteriorElevationMarkerSpec, LookSide, SectionSpec, ViewpointEdit,
    },
};

fn add_wall(
    project: &mut Project,
    story: u32,
    material: Material,
    start: (f64, f64),
    end: (f64, f64),
    thickness: f64,
) -> u64 {
    project.add(
        story,
        material,
        Shape::Wall {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            thickness,
            height: 3.1,
        },
    )
}

/// Deterministic 12 m wide, two-storey villa (0..12 m × 0..8 m, story levels
/// at 0 / 3.3 / 6.6 m) with real interior partition walls, floor/roof slabs
/// and a south window plus an interior door. Section, elevation and interior
/// elevation fixtures below must cut through this construction, not empty air.
fn villa() -> Project {
    let mut p = Project::default();
    for (index, (name, elevation)) in [("首层", 0.0), ("二层", 3.3), ("屋面", 6.6)]
        .into_iter()
        .enumerate()
    {
        p.stories[index].name = name.into();
        p.stories[index].elevation = elevation;
    }
    let mut south = 0;
    let mut north = 0;
    for story in 0..2 {
        // Exterior walls: 12 m × 8 m, 0.24 m thick, 3.1 m high, flush with the
        // 0.2 m slabs (ground 0..3.1, floor slab 3.1..3.3, upper 3.3..6.4,
        // roof slab 6.4..6.6).
        let s = add_wall(&mut p, story, Material::Concrete, (0., 0.), (12., 0.), 0.24);
        add_wall(
            &mut p,
            story,
            Material::Concrete,
            (12., 0.),
            (12., 8.),
            0.24,
        );
        let n = add_wall(&mut p, story, Material::Concrete, (12., 8.), (0., 8.), 0.24);
        add_wall(&mut p, story, Material::Concrete, (0., 8.), (0., 0.), 0.24);
        // Two interior partitions split the villa into three 4 m bays; the
        // section plane at y = 3.5 cuts both of them and all four side walls.
        add_wall(&mut p, story, Material::Timber, (4., 0.), (4., 8.), 0.12);
        add_wall(&mut p, story, Material::Timber, (8., 0.), (8., 8.), 0.12);
        if story == 0 {
            south = s;
            north = n;
        }
    }
    p.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(12., 8.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    p.add(
        2,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(12., 8.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    // South window in the left bay and an interior door into the middle room.
    p.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: south,
            kind: OpeningKind::Window,
            width: 1.8,
            height: 1.5,
            sill: 0.9,
            offset: 3.0,
        },
    );
    p.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: north,
            kind: OpeningKind::Door,
            width: 0.9,
            height: 2.1,
            sill: 0.0,
            offset: 6.0,
        },
    );
    p
}

/// Section A-A along X at y = 3.5 m, looking +Y through the whole 12 m villa.
fn section_spec() -> SectionSpec {
    SectionSpec {
        start: Point::new(-1., 3.5),
        end: Point::new(13., 3.5),
        look_side: LookSide::Left,
        depth_m: 10.,
        z_min_m: -1.,
        z_max_m: 7.6,
        scale: 100.,
    }
}

/// South elevation of the full 12 m facade, looking +Y from y = -4 m.
fn elevation_spec() -> ElevationSpec {
    ElevationSpec {
        start: Point::new(-1., -4.),
        end: Point::new(13., -4.),
        look_side: LookSide::Left,
        depth_m: 20.,
        z_min_m: -1.,
        z_max_m: 7.6,
        scale: 100.,
    }
}

/// Interior elevation of the middle room looking north at its door.
fn interior_elevation_spec() -> InteriorElevationGroupSpec {
    InteriorElevationGroupSpec {
        markers: vec![InteriorElevationMarkerSpec {
            name: "中厅北墙".into(),
            start: Point::new(4.3, 0.5),
            end: Point::new(7.7, 0.5),
            look_side: LookSide::Left,
            depth_m: 8.,
            z_min_m: 0.,
            z_max_m: 4.,
            scale: 50.,
        }],
    }
}

/// Derived-plan wall detail around the south-west corner, 5 m × 5 m at 1:20.
fn detail_mode() -> DetailMode {
    DetailMode::DerivedPlan {
        source_story: 0,
        source_worksheet: None,
        crop_m: [-0.5, -0.5, 4.5, 4.5],
        scale: 20.,
    }
}

/// Story names and elevations of the fixture project for label assertions.
fn story_levels(editor: &Editor) -> Vec<(String, f64)> {
    editor
        .project
        .stories
        .iter()
        .map(|story| (story.name.clone(), story.elevation))
        .collect()
}

fn commit_publication(editor: &mut Editor, edit: Edit) {
    editor.apply(ModelCommand::Publication { edit }).unwrap();
}

fn commit_viewpoint(editor: &mut Editor, edit: ViewpointEdit) {
    editor.apply(ModelCommand::ViewpointExt { edit }).unwrap();
}

fn layout_ids(editor: &Editor) -> Vec<u64> {
    editor
        .project
        .drawings
        .publication
        .layouts
        .iter()
        .map(|l| l.id)
        .collect()
}

fn query_layouts(editor: &Editor) -> Vec<serde_json::Value> {
    publication::query(&editor.project)["layouts"]
        .as_array()
        .unwrap()
        .clone()
}

fn publish(
    editor: &Editor,
    set_id: u64,
    directory: &std::path::Path,
    request_id: &str,
) -> (openarchi_core::publication::output::Receipt, Vec<u8>) {
    let plan = publication::output::prepare(&editor.project, set_id)
        .unwrap()
        .bind_request(&serde_json::json!({
            "target":{"instance_id":"s2-test","project_id":"s2-project","document_session_id":1},
            "expected_revision":7,"set_id":set_id,"output_dir":directory,"request_id":request_id,
        }))
        .unwrap();
    let receipt = plan.execute(directory, request_id).unwrap();
    let bytes = std::fs::read(&receipt.path).unwrap();
    (receipt, bytes)
}

/// Create the five engineering viewpoints on the villa and return their ids.
fn create_viewpoints(editor: &mut Editor) -> [u64; 5] {
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateSection {
            name: "剖面 A-A".into(),
            spec: section_spec(),
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateElevation {
            name: "南立面".into(),
            spec: elevation_spec(),
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateInteriorElevation {
            name: "室内立面组".into(),
            spec: interior_elevation_spec(),
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateDetail {
            name: "墙身大样".into(),
            mode: detail_mode(),
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateDocument3d {
            name: "整体轴测".into(),
            spec: Document3dSpec::default(),
        },
    );
    let vp = &editor.project.drawings.viewpoints;
    [
        vp.sections[0].id,
        vp.elevations[0].id,
        vp.interior_elevations[0].markers[0].id,
        vp.details[0].id,
        vp.documents_3d[0].id,
    ]
}

/// Conservative glyph-run width in paper millimetres for a LeftBottom label.
fn paper_text_width_mm(text: &str, font_size_mm: f64) -> f64 {
    let em: f64 = text
        .chars()
        .map(|c| match c {
            ' ' => 0.35,
            c if c.is_ascii() => 0.65,
            _ => 1.0,
        })
        .sum();
    em * font_size_mm
}

/// Extract `(x, y, font_size)` of every level label (`fill="#5a5a5a"`) from
/// the generated SVG in paper millimetres.
fn svg_level_text_anchors(svg: &str) -> Vec<(f64, f64, f64)> {
    let mut out = Vec::new();
    for chunk in svg.split("<text ").skip(1) {
        if !chunk.contains("fill=\"#5a5a5a\"") {
            continue;
        }
        let translate = "transform=\"translate(";
        let start = chunk.find(translate).expect("level text translate") + translate.len();
        let rest = &chunk[start..];
        let end = rest.find(')').expect("translate close");
        let mut numbers = rest[..end]
            .split_whitespace()
            .map(|value| value.parse::<f64>().unwrap());
        let x = numbers.next().unwrap();
        let y = numbers.next().unwrap();
        let size_start = "font-size=\"";
        let fs = chunk.find(size_start).unwrap() + size_start.len();
        let fs_end = chunk[fs..].find('"').unwrap() + fs;
        let font_size = chunk[fs..fs_end].parse::<f64>().unwrap();
        out.push((x, y, font_size));
    }
    out
}

/// Assert every level label in the scene has an SVG anchor and glyph run
/// strictly inside the crop clip, and sits slightly above its datum line.
fn assert_level_labels_inside_crop(page: &publication::output::Page, stories: &[(String, f64)]) {
    let scene = &page.scene;
    let c = scene.crop_m;
    let f = 1000. / f64::from(scene.scale);
    let center = [(c[0] + c[2]) / 2., (c[1] + c[3]) / 2.];
    let left = 210. + (c[0] - center[0]) * f;
    let right = 210. + (c[2] - center[0]) * f;
    let top = 148.5 - (c[3] - center[1]) * f;
    let bottom = 148.5 - (c[1] - center[1]) * f;
    let texts: Vec<(&str, f64)> = scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            publication::Primitive::Text { text, height_m, .. } => Some((text.as_str(), *height_m)),
            _ => None,
        })
        .collect();
    let svg = publication::output::page_svg(page).unwrap();
    let anchors = svg_level_text_anchors(&svg);
    let visible: Vec<&(String, f64)> = stories
        .iter()
        .filter(|(_, elevation)| *elevation >= c[1] - 1e-9 && *elevation <= c[3] + 1e-9)
        .collect();
    assert!(!texts.is_empty(), "{} has no level labels", page.name);
    assert_eq!(
        anchors.len(),
        texts.len(),
        "{} must emit one SVG text per level label",
        page.name
    );
    assert_eq!(
        texts.len(),
        visible.len(),
        "{} must label every story level inside its crop",
        page.name
    );
    for ((text, _), (x, y, font_size)) in texts.iter().zip(&anchors) {
        let width = paper_text_width_mm(text, *font_size);
        assert!(
            *x >= left - 1e-6 && *x + width <= right + 1e-6,
            "{}: label {text:?} run [{x}, {}] escapes crop [{left}, {right}]",
            page.name,
            x + width
        );
        assert!(
            *y >= top - 1e-6 && *y <= bottom + 1e-6,
            "{}: label {text:?} baseline {y} outside crop [{top}, {bottom}]",
            page.name
        );
    }
    // Every story label sits slightly above its own datum line.
    for (name, elevation) in visible {
        let (_, (_, y, font_size)) = texts
            .iter()
            .zip(&anchors)
            .find(|((text, _), _)| text.starts_with(&format!("{name} ")))
            .unwrap_or_else(|| panic!("{}: missing label for story {name}", page.name));
        let line_y = 148.5 - (elevation - center[1]) * f;
        assert!(
            *y < line_y && line_y - *y <= font_size * 0.6,
            "{}: label {name} baseline {y} must sit just above datum line {line_y}",
            page.name
        );
    }
}

#[test]
fn six_multi_source_layouts_publish_one_six_page_a3_pdf() {
    let mut editor = Editor::new(villa());
    let [section, elevation, ie_marker, detail, document_3d] = create_viewpoints(&mut editor);
    let ie_group = editor.project.drawings.viewpoints.interior_elevations[0].id;
    // Saved plan view (classic saved-view source).
    let crop = [-2., -3., 18., 12.];
    commit_publication(
        &mut editor,
        Edit::CreateView {
            name: "首层总平面".into(),
            story: 0,
            worksheet: None,
            crop_m: crop,
            scale: 100,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;
    let sources: [(String, Option<LayoutSource>); 6] = [
        ("A-101 首层平面图".into(), None),
        (
            "A-201 剖面图".into(),
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Section,
                id: section,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        ),
        (
            "A-301 南立面图".into(),
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Elevation,
                id: elevation,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        ),
        (
            "A-401 室内立面图".into(),
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::InteriorElevation,
                id: ie_group,
                marker_id: Some(ie_marker),
                crop_m: None,
                scale: 50,
            }),
        ),
        (
            "A-501 墙身大样图".into(),
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Detail,
                id: detail,
                marker_id: None,
                crop_m: None,
                scale: 20,
            }),
        ),
        (
            "A-601 三维文档图".into(),
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Document3d,
                id: document_3d,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        ),
    ];
    for (name, source) in sources {
        let edit = Edit::CreateLayout {
            name: name.clone(),
            view_id: if source.is_some() { 0 } else { view_id },
            update_mode: UpdateMode::Automatic,
            source,
        };
        editor
            .apply(ModelCommand::Publication { edit })
            .unwrap_or_else(|error| panic!("layout {name} failed: {error}"));
    }
    let all_layout_ids = layout_ids(&editor);
    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "S2 六图验收".into(),
            layout_ids: all_layout_ids,
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    let plan = publication::output::prepare(&editor.project, set_id).unwrap();
    let pages = plan.pages();
    assert_eq!(pages.len(), 6);
    for page in pages {
        assert!(
            !page.scene.primitives.is_empty(),
            "{} must carry real drawing content",
            page.name
        );
        // Every page must render a legal vector preview (parses through usvg).
        publication::output::preview(page, 320).unwrap();
    }
    // Section A-A really cuts through the 12 m villa: closed gray cut fills,
    // heavy cut outline, fine HLR background lines and labels inside the crop.
    let section_scene = &pages[1].scene;
    let fills: Vec<_> = section_scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            publication::Primitive::Path {
                closed: true,
                fill_rgb: Some(rgb),
                line_rgb,
                line_width_mm,
                rings,
                ..
            } if *rgb == [214, 214, 214] => Some((*line_rgb, *line_width_mm, rings.len())),
            _ => None,
        })
        .collect();
    assert!(
        !fills.is_empty(),
        "section must draw closed gray cut fills through interior walls and slabs"
    );
    assert!(
        fills
            .iter()
            .all(|(line_rgb, width, _)| *line_rgb == [214, 214, 214] && *width > 0.),
        "cut fill paths need a hairline same-colour stroke against seams: {fills:?}"
    );
    assert!(
        section_scene.primitives.iter().any(|primitive| matches!(
            primitive,
            publication::Primitive::Path {
                closed: false,
                line_rgb,
                line_width_mm,
                rings,
                ..
            } if *line_rgb == [15, 15, 15] && *line_width_mm >= 0.3 && !rings.is_empty()
        )),
        "section must draw the heavy cut outline"
    );
    assert!(
        section_scene.primitives.iter().any(|primitive| matches!(
            primitive,
            publication::Primitive::Path {
                closed: false,
                line_rgb,
                line_width_mm,
                rings,
                ..
            } if *line_rgb == [55, 55, 55] && *line_width_mm <= 0.2 && !rings.is_empty()
        )),
        "section must draw fine HLR background lines"
    );
    let levels = story_levels(&editor);
    // Plan has no level labels; Section, Elevation and Interior Elevation do.
    for page in &pages[1..4] {
        assert_level_labels_inside_crop(page, &levels);
    }
    let directory = std::env::temp_dir().join(format!(
        "oa-s2-six-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&directory).unwrap();
    let (receipt, bytes) = publish(&editor, set_id, &directory, "s2-six-page");
    assert!(bytes.starts_with(b"%PDF-"));
    assert_eq!(receipt.pages.len(), 6);
    let string = String::from_utf8_lossy(&bytes);
    for page in &receipt.pages {
        assert_eq!(page.paper_mm, [420., 297.]);
        assert!(!page.warnings.iter().any(|w| w.contains("not refreshed")));
    }
    assert_eq!(string.matches("/MediaBox [").count(), 6);
    assert!(
        string.contains("/FontFile"),
        "Chinese level annotations must embed the CJK font"
    );
    assert!(
        string.contains("/ToUnicode"),
        "Chinese level annotations must retain a Unicode mapping"
    );
    if std::env::var_os("OPENARCHI_S2_EVIDENCE").is_some() {
        println!("S2 evidence: {}", directory.display());
    } else {
        std::fs::remove_dir_all(directory).unwrap();
    }
}

#[test]
fn detail_capture_keeps_segments_isolated_without_flying_lines() {
    let mut editor = Editor::new(villa());
    let [_, _, _, detail, _] = create_viewpoints(&mut editor);
    let source = LayoutSource::Viewpoint {
        viewpoint_kind: LayoutViewpointKind::Detail,
        id: detail,
        marker_id: None,
        crop_m: None,
        scale: 20,
    };
    let scene = publication::capture_scene(&editor.project, &source).unwrap();
    let rings = scene
        .primitives
        .iter()
        .find_map(|primitive| match primitive {
            publication::Primitive::Path { rings, .. } => Some(rings),
            _ => None,
        })
        .expect("detail must emit one path primitive");
    let ring_count = rings.len();
    assert!(
        ring_count > 4,
        "the wall detail must contain several independent segments"
    );
    assert!(
        rings.iter().all(|ring| ring.len() == 2),
        "every derived detail segment must stay an isolated two-point ring; \
         longer rings bridge separate segments into flying lines"
    );
    // SVG regression: each subpath has exactly one M and one L, so no pen
    // stroke can connect the end of one clipped segment to the next start.
    let page = publication::output::Page {
        layout_id: 1,
        view_id: 0,
        name: "A-501 墙身大样图".into(),
        scene,
    };
    let svg = publication::output::page_svg(&page).unwrap();
    let path_start = svg.find("<path ").expect("detail path element");
    let d_start = svg[path_start..].find("d=\"").unwrap() + path_start + 3;
    let d_end = svg[d_start..].find('"').unwrap() + d_start;
    let data = &svg[d_start..d_end];
    assert_eq!(
        data.matches('M').count(),
        ring_count,
        "each segment must start its own subpath"
    );
    assert_eq!(
        data.matches('M').count(),
        data.matches('L').count(),
        "every subpath must contain exactly one line segment: {data}"
    );
}

#[test]
fn manual_viewpoint_layout_reports_stale_keeps_snapshot_and_refreshes() {
    let mut editor = Editor::new(villa());
    let [section, ..] = create_viewpoints(&mut editor);
    let source = Some(LayoutSource::Viewpoint {
        viewpoint_kind: LayoutViewpointKind::Section,
        id: section,
        marker_id: None,
        crop_m: None,
        scale: 100,
    });
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "剖面-自动".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: source.clone(),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "剖面-手动".into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source,
        },
    );
    let ids = layout_ids(&editor);
    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "过期刷新验收".into(),
            layout_ids: ids.clone(),
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    let frozen_hash = editor.project.drawings.publication.layouts[1]
        .snapshot
        .source_sha256
        .clone();
    // Raise a story: the level datum and the source fingerprint both change.
    editor
        .apply(ModelCommand::SetStoryElevation {
            story: 1,
            elevation: 3.6,
        })
        .unwrap();
    let rows = query_layouts(&editor);
    assert!(rows.iter().all(|row| row["status"] == "stale"));
    let directory = std::env::temp_dir().join(format!(
        "oa-s2-stale-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&directory).unwrap();
    let (receipt, bytes) = publish(&editor, set_id, &directory, "s2-stale");
    assert_eq!(receipt.pages.len(), 2);
    // Automatic layout publishes the latest geometry with a new fingerprint.
    assert_ne!(receipt.pages[0].source_sha256, frozen_hash);
    assert!(
        !receipt.pages[0]
            .warnings
            .iter()
            .any(|w| w.contains("not refreshed"))
    );
    // Manual layout keeps the old snapshot and reports the stale source.
    assert_eq!(receipt.pages[1].source_sha256, frozen_hash);
    assert!(
        receipt.pages[1]
            .warnings
            .iter()
            .any(|w| w.contains("changed and was not refreshed"))
    );
    // Explicit refresh brings the manual layout back to current.
    let expected = publication::hash(&editor.project.drawings.publication.layouts[1]).unwrap();
    commit_publication(
        &mut editor,
        Edit::RefreshLayout {
            id: ids[1],
            expected_sha256: expected,
        },
    );
    let rows = query_layouts(&editor);
    assert_eq!(rows[1]["status"], "current");
    assert_eq!(rows[0]["status"], "stale");
    let (_, refreshed) = publish(&editor, set_id, &directory, "s2-refreshed");
    assert_ne!(refreshed, bytes, "a refreshed layout must change the PDF");
    assert_ne!(
        editor.project.drawings.publication.layouts[1]
            .snapshot
            .source_sha256,
        frozen_hash
    );
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn viewpoint_deletion_is_protected_history_restores_and_format59_roundtrips() {
    let mut editor = Editor::new(villa());
    let [section, ..] = create_viewpoints(&mut editor);
    let source = LayoutSource::Viewpoint {
        viewpoint_kind: LayoutViewpointKind::Section,
        id: section,
        marker_id: None,
        crop_m: None,
        scale: 100,
    };
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "受保护剖面".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(source.clone()),
        },
    );
    let layout_id = editor.project.drawings.publication.layouts[0].id;
    // v59 storage round trip: save, reopen, refuse a forged lower version.
    let directory = std::env::temp_dir().join(format!(
        "oa-s2-v59-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&directory).unwrap();
    let saved = directory.join("多源布局-v59.openarchi.json");
    storage::save_document(&editor.project, &saved, editor.project_identity()).unwrap();
    let raw: serde_json::Value = openarchi_core::storage::load_json_value(&saved).unwrap();
    assert_eq!(raw["schema_version"], 59);
    let reopened = Editor::from_stored_document(&saved).unwrap();
    assert_eq!(reopened.project, editor.project);
    let mut forged = raw.clone();
    forged["schema_version"] = serde_json::json!(58);
    let forged_path = directory.join("forged-v58.json");
    std::fs::write(&forged_path, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(matches!(Editor::from_stored_document(&forged_path),
        Err(error) if error.contains("version 59")));
    // Deleting the referenced section viewpoint is refused.
    let error = editor
        .apply(ModelCommand::ViewpointExt {
            edit: ViewpointEdit::RemoveSection {
                id: section,
                expected_name: "剖面 A-A".into(),
            },
        })
        .unwrap_err();
    assert!(
        error.contains("referenced by publication layout"),
        "deletion must name the referencing layout: {error}"
    );
    // Remove the layout first, then the viewpoint succeeds.
    let expected = publication::hash(&editor.project.drawings.publication.layouts[0]).unwrap();
    commit_publication(
        &mut editor,
        Edit::Delete {
            kind: ItemKind::Layout,
            id: layout_id,
            expected_sha256: expected,
        },
    );
    commit_viewpoint(
        &mut editor,
        ViewpointEdit::RemoveSection {
            id: section,
            expected_name: "剖面 A-A".into(),
        },
    );
    assert!(editor.project.drawings.viewpoints.sections.is_empty());
    assert!(editor.project.drawings.publication.layouts.is_empty());
    // Undo restores the section viewpoint, then the layout, in order.
    editor.undo();
    assert_eq!(editor.project.drawings.viewpoints.sections.len(), 1);
    editor.undo();
    assert_eq!(editor.project.drawings.publication.layouts.len(), 1);
    let layout = &editor.project.drawings.publication.layouts[0];
    assert_eq!(layout.source, Some(source));
    publication::render_layout(&editor.project, layout).unwrap();
    // Redo walks back to the deleted state.
    editor.redo();
    editor.redo();
    assert!(editor.project.drawings.viewpoints.sections.is_empty());
    assert!(editor.project.drawings.publication.layouts.is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn legacy_saved_view_layouts_keep_exact_serialization_and_legacy_format() {
    let mut editor = Editor::new(villa());
    let crop = [-2., -3., 18., 12.];
    commit_publication(
        &mut editor,
        Edit::CreateView {
            name: "底层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: crop,
            scale: 100,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "A-01 总平面".into(),
            view_id,
            update_mode: UpdateMode::Automatic,
            source: None,
        },
    );
    let layout = &editor.project.drawings.publication.layouts[0];
    // The stored layout keeps the exact pre-S2 JSON shape: no "source" key and
    // byte-identical to the five-field legacy serialization.
    let value = serde_json::to_value(layout).unwrap();
    assert!(value.get("source").is_none());
    let legacy = serde_json::json!({
        "id": layout.id,
        "name": layout.name,
        "view_id": layout.view_id,
        "update_mode": layout.update_mode,
        "snapshot": layout.snapshot,
    });
    assert_eq!(value, legacy, "v58-era layout bytes must not change");
    // A project without viewpoint layouts never selects format 59.
    let directory = std::env::temp_dir().join(format!(
        "oa-s2-legacy-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&directory).unwrap();
    let saved = directory.join("旧格式布局.openarchi.json");
    storage::save_document(&editor.project, &saved, editor.project_identity()).unwrap();
    let raw: serde_json::Value = openarchi_core::storage::load_json_value(&saved).unwrap();
    assert_ne!(raw["schema_version"], 59);
    let bytes = std::fs::read(&saved).unwrap();
    assert!(
        !String::from_utf8_lossy(&bytes).contains("\"source\""),
        "legacy exports must not grow a source field"
    );
    let reopened = Editor::from_stored_document(&saved).unwrap();
    assert_eq!(reopened.project, editor.project);
    std::fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
mod cli {
    use super::*;
    use openarchi_core::{application_host::ApplicationHost, automation_ipc::Endpoint};
    use std::{
        process::{Command, Stdio},
        time::{Duration, Instant},
    };

    #[test]
    fn real_cli_and_mcp_publish_viewpoint_layout_end_to_end() {
        let root = std::path::PathBuf::from("/tmp").join(format!(
            "oa-publication-viewpoints-cli-{}",
            &storage::new_document_identity()[..16]
        ));
        std::fs::create_dir(&root).unwrap();
        unsafe {
            std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
            std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
        }
        let mut host = ApplicationHost::new(villa());
        commit_viewpoint(
            &mut host.document.editor,
            ViewpointEdit::CreateSection {
                name: "剖面 A-A".into(),
                spec: section_spec(),
            },
        );
        let section_id = host.document.editor.project.drawings.viewpoints.sections[0].id;
        std::fs::write(
            root.join("fixture.json"),
            serde_json::to_vec(&serde_json::json!({"section_id": section_id})).unwrap(),
        )
        .unwrap();
        let socket = root.join("ipc").join("app.sock");
        let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
        let repo = common::repo_root();
        let mut child = Command::new("python3")
            .arg(repo.join("tests/tooling/publication_viewpoints_cli_scenario.py"))
            .arg(repo.join("scripts/openarchi-cli.py"))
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
        let start = Instant::now();
        let status = loop {
            endpoint.poll_with_host(&mut host, None);
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(120) {
                child.kill().unwrap();
                panic!("CLI timed out: {}", root.display());
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        assert!(
            status.success(),
            "{}\nEvidence {}",
            std::fs::read_to_string(root.join("stderr.txt")).unwrap(),
            root.display()
        );
        let p = &host.document.editor.project;
        assert_eq!(p.drawings.publication.layouts.len(), 1);
        assert_eq!(
            p.drawings.publication.layouts[0].source,
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Section,
                id: section_id,
                marker_id: None,
                crop_m: None,
                scale: 100,
            })
        );
        assert_eq!(p.drawings.publication.sets.len(), 1);
        let committed = host.document.editor.project.clone();
        host.document.editor.undo();
        assert!(
            host.document
                .editor
                .project
                .drawings
                .publication
                .sets
                .is_empty()
        );
        host.document.editor.redo();
        assert_eq!(host.document.editor.project, committed);
        println!("Publication viewpoints CLI evidence: {}", root.display());
    }
}
