//! S3 model-schedule A3 layout tables: live quantity parity with
//! `query_schedule`, manual stale/refresh and automatic updates, explicit
//! 40-row pagination with warnings and out-of-range rejection, schedule
//! deletion/rename reference protection with Undo/Redo and format-59 storage,
//! and a five-page plan + section + elevation + 3D document + schedule set.
use openarchi_core::{
    automation::{ReadService, ScheduleQuery},
    command::ModelCommand,
    concept_mass::ConceptMassSpec,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    publication::{
        self, Edit, ItemKind, LayoutSource, LayoutViewpointKind, UpdateMode,
        output::{Page, Receipt, page_svg},
    },
    schedule::ScheduleDefinition,
    storage,
    viewpoint_projections::{Document3dSpec, ElevationSpec, LookSide, SectionSpec, ViewpointEdit},
    zones::ZoneSpec,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

fn name_element(project: &mut Project, id: u64, name: &str) {
    project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .unwrap()
        .name = name.into();
}

fn add_wall(
    project: &mut Project,
    story: u32,
    name: &str,
    start: (f64, f64),
    end: (f64, f64),
    thickness: f64,
    height: f64,
) -> u64 {
    let id = project.add(
        story,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(start.0, start.1),
            end: Point::new(end.0, end.1),
            thickness,
            height,
        },
    );
    name_element(project, id, name);
    id
}

fn schedule_project() -> Project {
    let mut p = Project::default();
    p.stories[0].name = "首层".into();
    p.stories[0].elevation = 0.;
    p.stories[1].name = "二层".into();
    p.stories[1].elevation = 3.2;
    add_wall(&mut p, 0, "南外墙", (0., 0.), (10., 0.), 0.24, 3.2);
    add_wall(&mut p, 0, "北外墙", (0., 5.), (10., 5.), 0.24, 3.2);
    add_wall(&mut p, 0, "室内隔墙", (4., 0.), (4., 5.), 0.12, 3.2);
    add_wall(&mut p, 1, "二层外墙", (0., 0.), (8., 0.), 0.24, 3.0);
    let slab = p.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(10., 5.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    name_element(&mut p, slab, "首层楼板");
    let zone = p.add(
        0,
        Material::Concrete,
        Shape::Zone {
            spec: ZoneSpec {
                surface: Default::default(),
                purpose: "客厅".into(),
                outline: vec![
                    Point::new(6., 0.),
                    Point::new(10., 0.),
                    Point::new(10., 4.),
                    Point::new(6., 4.),
                ],
                holes: vec![],
                height: 3.0,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    name_element(&mut p, zone, "客厅");
    let mass = p.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: vec![
                    Point::new(0., 6.),
                    Point::new(4., 6.),
                    Point::new(4., 9.),
                    Point::new(0., 9.),
                ],
                height: 2.5,
                bottom_offset: 0.,
                ..Default::default()
            },
        },
    );
    name_element(&mut p, mass, "入口体量");
    let polyline = p.add(
        0,
        Material::Timber,
        Shape::Polyline {
            points: vec![Point::new(0., -2.), Point::new(6., -2.)],
            arcs: vec![],
        },
    );
    name_element(&mut p, polyline, "轴线");
    p
}

fn house_project() -> Project {
    let mut p = Project::default();
    p.stories[0].name = "首层".into();
    p.stories[0].elevation = 0.;
    p.stories[1].name = "屋面".into();
    p.stories[1].elevation = 3.2;
    add_wall(&mut p, 0, "南外墙", (0., 0.), (8., 0.), 0.24, 3.0);
    add_wall(&mut p, 0, "东外墙", (8., 0.), (8., 6.), 0.24, 3.0);
    add_wall(&mut p, 0, "北外墙", (8., 6.), (0., 6.), 0.24, 3.0);
    add_wall(&mut p, 0, "西外墙", (0., 6.), (0., 0.), 0.24, 3.0);
    add_wall(&mut p, 0, "室内隔墙", (4., 0.), (4., 6.), 0.12, 3.0);
    let slab = p.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(8., 6.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    name_element(&mut p, slab, "屋面板");
    p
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
        .map(|layout| layout.id)
        .collect()
}

fn layout_status(editor: &Editor, id: u64) -> String {
    publication::query(&editor.project)["layouts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["layout"]["id"] == id)
        .and_then(|row| row["status"].as_str())
        .unwrap()
        .to_owned()
}

fn schedule_json(editor: &Editor, name: &str) -> serde_json::Value {
    let service = ReadService::new("s3-schedule-test".into());
    let target = service.target(editor);
    service
        .query_schedule(
            editor,
            &ScheduleQuery {
                target,
                expected_revision: editor.revision,
                name: Some(name.into()),
            },
        )
        .unwrap()["table"]
        .clone()
}

fn format_qty(value: Option<f64>) -> String {
    match value {
        Some(value) if value.is_finite() => {
            if value.abs() < 0.0005 {
                "0.000".into()
            } else {
                format!("{value:.3}")
            }
        }
        _ => "-".into(),
    }
}

fn json_qty(value: Option<&serde_json::Value>) -> String {
    format_qty(value.and_then(|value| value.as_f64()))
}

fn kind_label(kind: &str) -> &str {
    match kind {
        "Concept mass" => "概念体量",
        "Slab" => "楼板",
        "Wall" => "墙",
        "Zone" => "区域",
        "Polyline" => "多段线",
        other => other,
    }
}

fn svg_texts(svg: &str) -> Vec<String> {
    let mut texts = Vec::new();
    let mut rest = svg;
    let close_tag = "</tspan>";
    while let Some(start) = rest.find("<tspan") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let body = &after[open_end + 1..];
        let Some(close) = body.find(close_tag) else {
            break;
        };
        texts.push(
            body[..close]
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&apos;", "'")
                .replace("&amp;", "&"),
        );
        rest = &body[close + close_tag.len()..];
    }
    texts
}

fn media_boxes(pdf: &[u8]) -> Vec<[f64; 4]> {
    let text = String::from_utf8_lossy(pdf);
    text.split("/MediaBox [")
        .skip(1)
        .filter_map(|chunk| {
            let end = chunk.find(']')?;
            let numbers: Vec<f64> = chunk[..end]
                .split_whitespace()
                .map(|value| value.parse().ok())
                .collect::<Option<Vec<_>>>()?;
            (numbers.len() == 4).then_some([numbers[0], numbers[1], numbers[2], numbers[3]])
        })
        .collect()
}

fn temp_dir(tag: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "oa-s3-{tag}-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&directory).unwrap();
    directory
}

fn publish(editor: &Editor, set_id: u64, directory: &Path, request_id: &str) -> (Receipt, Vec<u8>) {
    let plan = publication::output::prepare(&editor.project, set_id)
        .unwrap()
        .bind_request(&serde_json::json!({
            "target":{"instance_id":"s3-test","project_id":"s3-project","document_session_id":1},
            "expected_revision":7,"set_id":set_id,"output_dir":directory,"request_id":request_id,
        }))
        .unwrap();
    let receipt = plan.execute(directory, request_id).unwrap();
    let bytes = std::fs::read(&receipt.path).unwrap();
    (receipt, bytes)
}

fn maybe_write_evidence(file_name: &str, bytes: &[u8]) {
    if let Ok(directory) = std::env::var("OPENARCHI_S3_EVIDENCE") {
        let directory = PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join(file_name), bytes).unwrap();
    }
}

fn layout_page(editor: &Editor, layout_id: u64) -> (Page, String) {
    let layout = publication::layout(&editor.project, layout_id).unwrap();
    let scene = publication::render_layout(&editor.project, layout).unwrap();
    let page = Page {
        layout_id,
        view_id: layout.view_id,
        name: layout.name.clone(),
        scene,
    };
    let svg = page_svg(&page).unwrap();
    (page, svg)
}

fn assert_totals(texts: &[String], table: &serde_json::Value) {
    let totals = &table["totals"];
    let count = totals["count"].as_u64().unwrap();
    let label = format!("共 {count} 条");
    let index = texts
        .iter()
        .position(|text| text == "合计")
        .unwrap_or_else(|| panic!("totals label 合计 missing: {texts:?}"));
    assert_eq!(texts[index + 1], label);
    let expected = [
        json_qty(totals.get("length_m")),
        json_qty(totals.get("area_m2")),
        json_qty(totals.get("volume_m3")),
    ];
    assert_eq!(
        &texts[index + 2..index + 5],
        &expected,
        "totals must match query_schedule exactly"
    );
}

#[test]
fn schedule_layout_renders_vector_table_matching_query_schedule() {
    let mut editor = Editor::new(schedule_project());
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "全部构件".into(),
                kinds: vec![],
                stories: vec![],
            }],
        })
        .unwrap();
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "A-401 全部构件明细表".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "全部构件".into(),
                page_index: None,
            }),
        },
    );
    let layout_id = layout_ids(&editor)[0];
    let (page, svg) = layout_page(&editor, layout_id);
    assert_eq!(page.scene.crop_m, [0.0, 0.0, 0.400, 0.277]);
    assert_eq!(page.scene.scale, 1);
    assert_eq!(page.scene.footer.as_deref(), Some("表 · A3 · OpenArchi"));
    assert!(
        page.scene.warnings.is_empty(),
        "single-page schedule must not warn: {:?}",
        page.scene.warnings
    );
    assert!(svg.contains("表 · A3 · OpenArchi"));
    assert!(!svg.contains("1:1"), "schedule footer must omit 1:1 scale");
    assert!(
        svg.contains("text-anchor=\"end\""),
        "numeric columns must be right aligned"
    );
    let texts = svg_texts(&svg);
    for header in ["类型", "楼层", "名称", "长度 (m)", "面积 (m²)", "体积 (m³)"] {
        assert!(
            texts.iter().any(|text| text == header),
            "missing table header {header:?}: {texts:?}"
        );
    }
    assert!(texts.iter().any(|text| text == "模型清单 · 全部构件"));

    let table = schedule_json(&editor, "全部构件");
    let rows = table["rows"].as_array().unwrap();
    assert!(rows.len() >= 7, "fixture should cover all element kinds");
    let stories: BTreeMap<u32, String> = editor
        .project
        .stories
        .iter()
        .map(|story| (story.id, story.name.clone()))
        .collect();
    let mut cursor = 0usize;
    for row in rows {
        let name = row["name"].as_str().unwrap();
        let index = texts[cursor..]
            .iter()
            .position(|text| text == name)
            .map(|offset| offset + cursor)
            .unwrap_or_else(|| panic!("row name {name:?} missing: {texts:?}"));
        assert!(index >= 2);
        assert_eq!(
            texts[index - 2],
            kind_label(row["kind"].as_str().unwrap()),
            "kind cell for {name}"
        );
        assert_eq!(
            texts[index - 1],
            stories[&(row["story"].as_u64().unwrap() as u32)],
            "story cell for {name}"
        );
        let expected = [
            json_qty(row.get("length_m")),
            json_qty(row.get("area_m2")),
            json_qty(row.get("volume_m3")),
        ];
        assert_eq!(&texts[index + 1..index + 4], &expected, "row {name}");
        cursor = index + 4;
    }
    // At least one linear kind (polyline) renders a real length, and at least
    // one row has a missing quantity rendered as an explicit "-".
    assert!(texts.iter().any(|text| text == "6.000"));
    assert!(texts.iter().any(|text| text == "-"));
    assert_totals(&texts, &table);

    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "清单套图".into(),
            layout_ids: vec![layout_id],
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    let directory = temp_dir("table");
    let (receipt, bytes) = publish(&editor, set_id, &directory, "s3-table");
    assert_eq!(receipt.pages.len(), 1);
    assert_eq!(receipt.pages[0].scale, 1);
    assert_eq!(receipt.pages[0].paper_mm, [420., 297.]);
    assert!(receipt.pages[0].warnings.is_empty());
    assert!(bytes.starts_with(b"%PDF-"));
    let pdf_text = String::from_utf8_lossy(&bytes);
    assert!(pdf_text.contains("/FontFile"), "CJK font must embed");
    assert!(
        pdf_text.contains("/ToUnicode"),
        "CJK text needs Unicode map"
    );
    let boxes = media_boxes(&bytes);
    assert_eq!(boxes.len(), 1);
    assert!((boxes[0][2] * 25.4 / 72. - 420.).abs() < 0.001);
    assert!((boxes[0][3] * 25.4 / 72. - 297.).abs() < 0.001);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn schedule_changes_mark_manual_stale_and_refresh_while_automatic_stays_live() {
    let mut editor = Editor::new(schedule_project());
    let definition = ScheduleDefinition {
        name: "墙明细".into(),
        kinds: vec!["Wall".into()],
        stories: vec![],
    };
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![definition],
        })
        .unwrap();
    let source = Some(LayoutSource::Schedule {
        schedule_name: "墙明细".into(),
        page_index: None,
    });
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "墙明细-自动".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: source.clone(),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "墙明细-手动".into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source,
        },
    );
    let ids = layout_ids(&editor);
    let (automatic_id, manual_id) = (ids[0], ids[1]);
    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "清单刷新".into(),
            layout_ids: ids.clone(),
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    assert_eq!(layout_status(&editor, automatic_id), "current");
    assert_eq!(layout_status(&editor, manual_id), "current");
    let frozen_hash = publication::layout(&editor.project, manual_id)
        .unwrap()
        .snapshot
        .source_sha256
        .clone();
    let before_table = schedule_json(&editor, "墙明细");

    // Rename one wall and lengthen it: every matching quantity changes.
    let wall_id = editor
        .project
        .elements
        .iter()
        .find(|element| element.name == "南外墙")
        .unwrap()
        .id;
    let mut wall = editor
        .project
        .elements
        .iter()
        .find(|element| element.id == wall_id)
        .unwrap()
        .clone();
    wall.name = "南外墙加长".into();
    if let Shape::Wall { end, .. } = &mut wall.shape {
        *end = Point::new(14., 0.);
    }
    editor
        .apply(ModelCommand::UpdateElement { element: wall })
        .unwrap();
    assert_eq!(layout_status(&editor, automatic_id), "stale");
    assert_eq!(layout_status(&editor, manual_id), "stale");
    let after_table = schedule_json(&editor, "墙明细");
    assert_ne!(before_table, after_table);

    let directory = temp_dir("stale");
    let (receipt, _) = publish(&editor, set_id, &directory, "s3-stale");
    assert_eq!(receipt.pages.len(), 2);
    // Automatic layout renders the current live table.
    assert_ne!(receipt.pages[0].source_sha256, frozen_hash);
    assert!(
        !receipt.pages[0]
            .warnings
            .iter()
            .any(|warning| warning.contains("not refreshed"))
    );
    // Manual layout keeps its old snapshot and warns explicitly.
    assert_eq!(receipt.pages[1].source_sha256, frozen_hash);
    assert!(
        receipt.pages[1]
            .warnings
            .iter()
            .any(|warning| warning.contains("changed and was not refreshed")),
        "{:?}",
        receipt.pages[1].warnings
    );
    let (_, automatic_svg) = layout_page(&editor, automatic_id);
    let automatic_texts = svg_texts(&automatic_svg);
    assert!(automatic_texts.iter().any(|text| text == "南外墙加长"));
    assert!(!automatic_texts.iter().any(|text| text == "南外墙"));
    assert_totals(&automatic_texts, &after_table);
    let (_, manual_svg) = layout_page(&editor, manual_id);
    let manual_texts = svg_texts(&manual_svg);
    assert!(manual_texts.iter().any(|text| text == "南外墙"));
    assert!(!manual_texts.iter().any(|text| text == "南外墙加长"));
    assert_totals(&manual_texts, &before_table);

    // Explicit RefreshLayout updates the manual snapshot and clears stale.
    let expected =
        publication::hash(publication::layout(&editor.project, manual_id).unwrap()).unwrap();
    commit_publication(
        &mut editor,
        Edit::RefreshLayout {
            id: manual_id,
            expected_sha256: expected,
        },
    );
    assert_eq!(layout_status(&editor, manual_id), "current");
    let (_, refreshed_svg) = layout_page(&editor, manual_id);
    let refreshed_texts = svg_texts(&refreshed_svg);
    assert!(refreshed_texts.iter().any(|text| text == "南外墙加长"));
    assert_totals(&refreshed_texts, &after_table);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn long_schedule_paginates_explicitly_and_rejects_out_of_range_pages() {
    let mut project = Project::default();
    project.stories[0].name = "首层".into();
    project.stories[0].elevation = 0.;
    for index in 0..65 {
        add_wall(
            &mut project,
            0,
            &format!("构件 {:02}", index + 1),
            (0., index as f64 * 1.2),
            (2.5, index as f64 * 1.2),
            0.2,
            3.0,
        );
    }
    let mut editor = Editor::new(project);
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "六十五墙".into(),
                kinds: vec!["Wall".into()],
                stories: vec![0],
            }],
        })
        .unwrap();
    assert!(
        LayoutSource::Schedule {
            schedule_name: "六十五墙".into(),
            page_index: Some(0),
        }
        .validate()
        .is_err(),
        "page_index must be 1-based"
    );
    assert!(
        LayoutSource::Schedule {
            schedule_name: "  ".into(),
            page_index: None,
        }
        .validate()
        .is_err()
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "A-402 墙明细-1".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "六十五墙".into(),
                page_index: None,
            }),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "A-403 墙明细-2".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "六十五墙".into(),
                page_index: Some(2),
            }),
        },
    );
    let ids = layout_ids(&editor);
    assert_eq!(ids.len(), 2);
    let page_three = editor.apply(ModelCommand::Publication {
        edit: Edit::CreateLayout {
            name: "A-404 越界页".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "六十五墙".into(),
                page_index: Some(3),
            }),
        },
    });
    assert!(
        page_three
            .as_ref()
            .is_err_and(|error| error.contains("exceeds total pages 2")),
        "{page_three:?}"
    );
    assert_eq!(
        layout_ids(&editor).len(),
        2,
        "out-of-range page must not create a layout"
    );
    let capture_error = publication::capture_scene(
        &editor.project,
        &LayoutSource::Schedule {
            schedule_name: "六十五墙".into(),
            page_index: Some(3),
        },
    )
    .unwrap_err();
    assert!(
        capture_error.contains("exceeds total pages 2"),
        "{capture_error}"
    );
    let table = schedule_json(&editor, "六十五墙");
    assert_eq!(table["rows"].as_array().unwrap().len(), 65);
    assert_eq!(table["totals"]["count"], 65);

    let (page_one, svg_one) = layout_page(&editor, ids[0]);
    let warning_one = page_one.scene.warnings.join("\n");
    assert!(warning_one.contains("第 1 / 2 页"), "{warning_one}");
    assert!(warning_one.contains("共 65 条"), "{warning_one}");
    assert!(warning_one.contains("显示 1–40 条"), "{warning_one}");
    assert!(
        warning_one.contains("请新建第 2 页布局查看其余项"),
        "{warning_one}"
    );
    assert_eq!(
        page_one.scene.footer.as_deref(),
        Some("表 · 第 1 / 2 页 · A3 · OpenArchi")
    );
    assert!(svg_one.contains("表 · 第 1 / 2 页 · A3 · OpenArchi"));
    assert!(!svg_one.contains("1:1"));
    let texts_one = svg_texts(&svg_one);
    assert!(
        texts_one
            .iter()
            .any(|text| text == "共 65 条 · 第 1 / 2 页")
    );
    assert!(texts_one.iter().any(|text| text == "构件 01"));
    assert!(texts_one.iter().any(|text| text == "构件 40"));
    assert!(!texts_one.iter().any(|text| text == "构件 41"));
    assert!(texts_one.iter().any(|text| {
        text == "第 1 / 2 页，共 65 条，显示 1–40 条；请新建第 2 页布局查看其余项"
    }));
    assert_totals(&texts_one, &table);

    let (page_two, svg_two) = layout_page(&editor, ids[1]);
    let warning_two = page_two.scene.warnings.join("\n");
    assert!(warning_two.contains("第 2 / 2 页"), "{warning_two}");
    assert!(warning_two.contains("显示 41–65 条"), "{warning_two}");
    assert!(warning_two.contains("其余项见前面的页面"), "{warning_two}");
    assert_eq!(
        page_two.scene.footer.as_deref(),
        Some("表 · 第 2 / 2 页 · A3 · OpenArchi")
    );
    let texts_two = svg_texts(&svg_two);
    assert!(
        texts_two
            .iter()
            .any(|text| text == "共 65 条 · 第 2 / 2 页")
    );
    assert!(texts_two.iter().any(|text| text == "构件 41"));
    assert!(texts_two.iter().any(|text| text == "构件 65"));
    assert!(!texts_two.iter().any(|text| text == "构件 01"));
    assert!(!texts_two.iter().any(|text| text == "构件 40"));
    assert!(texts_two.iter().any(|text| {
        text == "第 2 / 2 页，共 65 条，显示 41–65 条；其余项见前面的页面"
    }));
    assert_totals(&texts_two, &table);

    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "分页套图".into(),
            layout_ids: ids,
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    let directory = temp_dir("pages");
    let (receipt, bytes) = publish(&editor, set_id, &directory, "s3-pages");
    assert_eq!(receipt.pages.len(), 2);
    assert!(
        receipt.pages[0]
            .warnings
            .iter()
            .any(|warning| warning.contains("第 1 / 2 页"))
    );
    assert!(
        receipt.pages[1]
            .warnings
            .iter()
            .any(|warning| warning.contains("第 2 / 2 页"))
    );
    assert_eq!(media_boxes(&bytes).len(), 2);
    maybe_write_evidence("schedule-pagination.pdf", &bytes);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn referenced_schedule_deletion_is_atomic_history_restores_and_format59_roundtrips() {
    let mut editor = Editor::new(schedule_project());
    let definition = ScheduleDefinition {
        name: "墙明细".into(),
        kinds: vec!["Wall".into()],
        stories: vec![],
    };
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![definition.clone()],
        })
        .unwrap();
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: "A-401 墙明细".into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "墙明细".into(),
                page_index: None,
            }),
        },
    );
    let layout_id = layout_ids(&editor)[0];
    let before = editor.project.clone();
    let revision = editor.revision;
    let undo_len = editor.undo.len();
    // Deleting the referenced schedule is rejected atomically and names the layout.
    let error = editor
        .apply(ModelCommand::SetSchedules { schedules: vec![] })
        .unwrap_err();
    assert!(error.contains("A-401 墙明细"), "{error}");
    assert!(error.contains("墙明细"), "{error}");
    assert!(error.contains("referenced"), "{error}");
    assert_eq!(editor.project, before);
    assert_eq!(editor.revision, revision);
    assert_eq!(editor.undo.len(), undo_len);
    // Renaming is equally refused while the layout still points at the old name.
    let rename = editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "改名墙明细".into(),
                kinds: vec!["Wall".into()],
                stories: vec![],
            }],
        })
        .unwrap_err();
    assert!(rename.contains("A-401 墙明细"), "{rename}");
    assert_eq!(editor.project, before);
    // The shared prepare path rejects the same removal before commit.
    let prepare_error = match editor.prepare_change(
        editor.revision,
        vec![ModelCommand::SetSchedules { schedules: vec![] }],
    ) {
        Ok(_) => panic!("prepare must reject removal of a referenced schedule"),
        Err(error) => error.message,
    };
    assert!(prepare_error.contains("A-401 墙明细"), "{prepare_error}");
    assert_eq!(editor.project, before);
    // Schedule layouts must not reference a saved view id.
    let view_error = editor.apply(ModelCommand::Publication {
        edit: Edit::CreateLayout {
            name: "坏布局".into(),
            view_id: 1,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "墙明细".into(),
                page_index: None,
            }),
        },
    });
    assert!(
        view_error
            .as_ref()
            .is_err_and(|error| error.contains("view_id to 0")),
        "{view_error:?}"
    );
    // A valid addition keeps the referenced schedule and supports Undo/Redo.
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![
                definition,
                ScheduleDefinition {
                    name: "楼板明细".into(),
                    kinds: vec!["Slab".into()],
                    stories: vec![],
                },
            ],
        })
        .unwrap();
    assert_eq!(editor.project.schedules.len(), 2);
    editor.undo();
    assert_eq!(editor.project, before);
    editor.redo();
    assert_eq!(editor.project.schedules.len(), 2);
    editor.undo();
    assert_eq!(editor.project, before);

    // Format 59 roundtrip: source survives save/reopen and renders identically.
    let directory = temp_dir("protect");
    let saved = directory.join("清单布局-v59.openarchi.json");
    storage::save_document(&editor.project, &saved, editor.project_identity()).unwrap();
    let raw: serde_json::Value = openarchi_core::storage::load_json_value(&saved).unwrap();
    assert_eq!(raw["schema_version"], 59);
    let reopened = Editor::from_stored_document(&saved).unwrap();
    assert_eq!(reopened.project, editor.project);
    assert_eq!(
        publication::query(&reopened.project),
        publication::query(&editor.project)
    );
    let layout = publication::layout(&reopened.project, layout_id).unwrap();
    assert_eq!(
        layout.source,
        Some(LayoutSource::Schedule {
            schedule_name: "墙明细".into(),
            page_index: None,
        })
    );
    let before_svg = layout_page(&editor, layout_id).1;
    let reopened_svg = layout_page(&reopened, layout_id).1;
    assert_eq!(before_svg, reopened_svg);
    let mut forged = raw.clone();
    forged["schema_version"] = serde_json::json!(58);
    let forged_path = directory.join("forged-v58.json");
    std::fs::write(&forged_path, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(matches!(
        Editor::from_stored_document(&forged_path),
        Err(error) if error.contains("version 59")
    ));

    // Remove the layout, then deleting the schedule succeeds. Without any
    // extended layout the project keeps its legacy format and bytes.
    let expected =
        publication::hash(publication::layout(&editor.project, layout_id).unwrap()).unwrap();
    commit_publication(
        &mut editor,
        Edit::Delete {
            kind: ItemKind::Layout,
            id: layout_id,
            expected_sha256: expected,
        },
    );
    let legacy_path = directory.join("无清单布局.openarchi.json");
    storage::save_document(&editor.project, &legacy_path, editor.project_identity()).unwrap();
    let legacy_raw: serde_json::Value =
        openarchi_core::storage::load_json_value(&legacy_path).unwrap();
    assert_ne!(legacy_raw["schema_version"], 59);
    let legacy_bytes = std::fs::read(&legacy_path).unwrap();
    let legacy_text = String::from_utf8_lossy(&legacy_bytes);
    assert!(!legacy_text.contains("\"source\""));
    assert!(!legacy_text.contains("\"schedule_name\""));
    assert!(!legacy_text.contains("\"footer\""));
    assert_eq!(
        Editor::from_stored_document(&legacy_path).unwrap().project,
        editor.project
    );
    editor
        .apply(ModelCommand::SetSchedules { schedules: vec![] })
        .unwrap();
    assert!(editor.project.schedules.is_empty());
    assert!(editor.project.drawings.publication.layouts.is_empty());
    // Undo restores the schedule, then the layout, in order.
    editor.undo();
    assert_eq!(editor.project.schedules.len(), 1);
    editor.undo();
    assert_eq!(editor.project, before);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn five_page_publisher_set_exports_plan_section_elevation_3d_and_schedule_pdf() {
    let mut editor = Editor::new(house_project());
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "全部构件".into(),
                kinds: vec![],
                stories: vec![],
            }],
        })
        .unwrap();
    commit_publication(
        &mut editor,
        Edit::CreateView {
            name: "一层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-1., -1., 9., 7.],
            scale: 100,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;
    commit_viewpoint(
        &mut editor,
        ViewpointEdit::CreateSection {
            name: "剖面 1-1".into(),
            spec: SectionSpec {
                start: Point::new(-1., 3.),
                end: Point::new(9., 3.),
                look_side: LookSide::Left,
                depth_m: 8.,
                z_min_m: -1.,
                z_max_m: 5.,
                scale: 100.,
            },
        },
    );
    commit_viewpoint(
        &mut editor,
        ViewpointEdit::CreateElevation {
            name: "南立面".into(),
            spec: ElevationSpec {
                start: Point::new(-1., -3.),
                end: Point::new(9., -3.),
                look_side: LookSide::Left,
                depth_m: 15.,
                z_min_m: -1.,
                z_max_m: 5.,
                scale: 100.,
            },
        },
    );
    commit_viewpoint(
        &mut editor,
        ViewpointEdit::CreateDocument3d {
            name: "整体轴测".into(),
            spec: Document3dSpec::default(),
        },
    );
    let vps = &editor.project.drawings.viewpoints;
    let section_id = vps.sections[0].id;
    let elevation_id = vps.elevations[0].id;
    let document_id = vps.documents_3d[0].id;
    let layout_names = [
        "A-101 一层平面",
        "A-201 剖面 1-1",
        "A-202 南立面",
        "A-301 整体轴测",
        "A-401 全部构件明细表",
    ];
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: layout_names[0].into(),
            view_id,
            update_mode: UpdateMode::Automatic,
            source: None,
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: layout_names[1].into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Section,
                id: section_id,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: layout_names[2].into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Elevation,
                id: elevation_id,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: layout_names[3].into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Document3d,
                id: document_id,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        },
    );
    commit_publication(
        &mut editor,
        Edit::CreateLayout {
            name: layout_names[4].into(),
            view_id: 0,
            update_mode: UpdateMode::Automatic,
            source: Some(LayoutSource::Schedule {
                schedule_name: "全部构件".into(),
                page_index: None,
            }),
        },
    );
    let ids = layout_ids(&editor);
    assert_eq!(ids.len(), 5);
    commit_publication(
        &mut editor,
        Edit::CreateSet {
            name: "五页套图".into(),
            layout_ids: ids,
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    let plan = publication::output::prepare(&editor.project, set_id).unwrap();
    assert_eq!(plan.pages().len(), 5);
    for (page, expected_name) in plan.pages().iter().zip(layout_names) {
        assert_eq!(page.name, expected_name);
        let svg = page_svg(page).unwrap();
        assert!(svg.starts_with("<svg "));
        assert!(svg.ends_with("</svg>"));
        if page.scene.scale == 1 {
            assert_eq!(page.scene.footer.as_deref(), Some("表 · A3 · OpenArchi"));
            assert!(svg.contains("表 · A3 · OpenArchi"));
            assert!(!svg.contains("1:1"));
        } else {
            assert!(page.scene.footer.is_none());
            assert!(
                serde_json::to_value(&page.scene)
                    .unwrap()
                    .get("footer")
                    .is_none(),
                "legacy plan/viewpoint scenes must not grow a footer key"
            );
            assert!(svg.contains(&format!("1:{} · A3 · OpenArchi", page.scene.scale)));
        }
    }
    let schedule_texts = svg_texts(&page_svg(&plan.pages()[4]).unwrap());
    assert!(
        schedule_texts
            .iter()
            .any(|text| text == "模型清单 · 全部构件")
    );
    assert!(schedule_texts.iter().any(|text| text == "合计"));
    assert!(schedule_texts.iter().any(|text| text == "屋面板"));

    let directory = temp_dir("five");
    let (receipt, bytes) = publish(&editor, set_id, &directory, "s3-five-page");
    assert_eq!(receipt.pages.len(), 5);
    for (page, expected_name) in receipt.pages.iter().zip(layout_names) {
        assert_eq!(page.name, expected_name);
        assert_eq!(page.paper_mm, [420., 297.]);
        assert_eq!(page.source_status, "current");
        assert!(
            !page
                .warnings
                .iter()
                .any(|warning| warning.contains("not refreshed")),
            "{:?}",
            page.warnings
        );
    }
    assert_eq!(receipt.pages[4].scale, 1);
    assert!(receipt.pages[4].warnings.is_empty());
    assert!(bytes.starts_with(b"%PDF-"));
    let pdf_text = String::from_utf8_lossy(&bytes);
    assert_eq!(pdf_text.matches("/MediaBox [").count(), 5);
    assert!(pdf_text.contains("/FontFile"));
    assert!(pdf_text.contains("/ToUnicode"));
    for bounds in media_boxes(&bytes) {
        assert!((bounds[2] * 25.4 / 72. - 420.).abs() < 0.001);
        assert!((bounds[3] * 25.4 / 72. - 297.).abs() < 0.001);
    }
    maybe_write_evidence("publication.pdf", &bytes);
    maybe_write_evidence(
        "receipt.json",
        &serde_json::to_vec_pretty(&receipt).unwrap(),
    );
    std::fs::remove_dir_all(directory).unwrap();
}
