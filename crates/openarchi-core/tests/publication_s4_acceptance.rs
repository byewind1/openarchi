//! S4 acceptance exercise: a real five-page A3 set (ground-floor plan,
//! section cutting interior walls, south elevation, 3D document and a
//! building-element schedule) on the public 南庭之家 baseline and a controlled
//! copy, including stale detection, explicit refresh, re-publish, Undo and
//! save/reopen round-trip.
//!
//! Run with evidence output enabled:
//! `OPENARCHI_S4_ACCEPTANCE="$PWD/target/acceptance-direction1-20261215" \
//!  ./scripts/cargo.sh test --locked --test publication_s4_acceptance`
mod common;
use openarchi_core::{
    command::ModelCommand,
    editor::Editor,
    model::Shape,
    publication::{
        self, Edit, LayoutSource, LayoutViewpointKind, UpdateMode,
        output::{self, Receipt},
    },
    schedule::ScheduleDefinition,
    storage,
    viewpoint_projections::{Document3dSpec, ElevationSpec, LookSide, SectionSpec, ViewpointEdit},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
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
        .find(|row| row["layout"]["id"].as_u64() == Some(id))
        .and_then(|row| row["status"].as_str())
        .unwrap_or("missing")
        .to_owned()
}

fn commit_publication(editor: &mut Editor, edit: Edit) {
    editor.apply(ModelCommand::Publication { edit }).unwrap();
}

fn commit_viewpoint(editor: &mut Editor, edit: ViewpointEdit) {
    editor.apply(ModelCommand::ViewpointExt { edit }).unwrap();
}

fn publish_to(editor: &Editor, set_id: u64, root: &Path, request_id: &str) -> (Receipt, Vec<u8>) {
    let plan = output::prepare(&editor.project, set_id)
        .unwrap()
        .bind_request(&serde_json::json!({
            "target":{"instance_id":"s4-acceptance","project_id":"nanting-villa","document_session_id":1},
            "expected_revision": editor.revision,
            "set_id": set_id,
            "output_dir": root,
            "request_id": request_id,
        }))
        .unwrap();
    let receipt = plan.execute(root, request_id).unwrap();
    let bytes = fs::read(&receipt.path).unwrap();
    (receipt, bytes)
}

fn page_svg_texts(editor: &Editor, layout_id: u64) -> (String, Vec<String>) {
    let layout = publication::layout(&editor.project, layout_id).unwrap();
    let scene = publication::render_layout(&editor.project, layout).unwrap();
    let page = output::Page {
        layout_id,
        view_id: layout.view_id,
        name: layout.name.clone(),
        scene,
    };
    let svg = output::page_svg(&page).unwrap();
    let mut texts = Vec::new();
    let mut rest = svg.as_str();
    while let Some(start) = rest.find("<tspan") {
        let after = &rest[start..];
        if let Some(open_end) = after.find('>') {
            let body = &after[open_end + 1..];
            if let Some(close) = body.find("</tspan>") {
                let raw = &body[..close];
                texts.push(
                    raw.replace("&amp;", "&")
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&quot;", "\"")
                        .replace("&apos;", "'"),
                );
                rest = &body[close..];
                continue;
            }
        }
        break;
    }
    (svg, texts)
}

/// Build the same five-page set on any loaded 南庭之家 project.
fn build_five_page_set(editor: &mut Editor) -> (u64, Vec<u64>) {
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "建筑构件工程量".into(),
                kinds: vec!["Wall".into(), "Slab".into()],
                stories: vec![],
            }],
        })
        .unwrap();

    // A-101 一层平面: saved ground-floor plan view around the villa + porch.
    commit_publication(
        editor,
        Edit::CreateView {
            name: "一层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-1.5, -3.0, 16.5, 11.5],
            scale: 100,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;

    // A-201 剖面 1-1: plane y = 6.0 cuts interior walls at x = 3.0 / 6.0 /
    // 7.6 / 10.8 plus the outer walls; looks north through the rooms.
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateSection {
            name: "剖面 1-1".into(),
            spec: SectionSpec {
                start: openarchi_core::model::Point::new(-1.5, 6.0),
                end: openarchi_core::model::Point::new(16.5, 6.0),
                look_side: LookSide::Left,
                depth_m: 12.,
                z_min_m: -0.5,
                z_max_m: 7.2,
                scale: 100.,
            },
        },
    );
    // A-202 南立面: south facade viewed from y = -4 m looking north.
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateElevation {
            name: "南立面".into(),
            spec: ElevationSpec {
                start: openarchi_core::model::Point::new(-1.5, -4.0),
                end: openarchi_core::model::Point::new(16.5, -4.0),
                look_side: LookSide::Left,
                depth_m: 20.,
                z_min_m: -0.5,
                z_max_m: 7.2,
                scale: 100.,
            },
        },
    );
    // A-301 3D 轴测文档: orthographic axonometric with HLR.
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateDocument3d {
            name: "轴测文档".into(),
            spec: Document3dSpec {
                origin_m: [7.5, 5.0, 0.0],
                view_direction: [-1.0, -1.2, -0.8],
                up: [0.0, 0.0, 1.0],
                vertical_span_m: 15.,
                crop_m: Some([-10.5, -5.0, 10.5, 11.5]),
                scale: 100.,
            },
        },
    );
    let viewpoints = &editor.project.drawings.viewpoints;
    let section_id = viewpoints.sections[0].id;
    let elevation_id = viewpoints.elevations[0].id;
    let document_id = viewpoints.documents_3d[0].id;

    let layout_names = [
        "A-101 一层平面",
        "A-201 剖面 1-1",
        "A-202 南立面",
        "A-301 轴测文档",
        "A-401 建筑构件工程量明细表",
    ];
    // Plan and 3D document are automatic; section, elevation and schedule are
    // manual so a model change must be reported stale until explicitly refreshed.
    commit_publication(
        editor,
        Edit::CreateLayout {
            name: layout_names[0].into(),
            view_id,
            update_mode: UpdateMode::Automatic,
            source: None,
        },
    );
    commit_publication(
        editor,
        Edit::CreateLayout {
            name: layout_names[1].into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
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
        editor,
        Edit::CreateLayout {
            name: layout_names[2].into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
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
        editor,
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
        editor,
        Edit::CreateLayout {
            name: layout_names[4].into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source: Some(LayoutSource::Schedule {
                schedule_name: "建筑构件工程量".into(),
                page_index: None,
            }),
        },
    );
    let ids = layout_ids(editor);
    assert_eq!(ids.len(), 5);
    commit_publication(
        editor,
        Edit::CreateSet {
            name: "南庭之家 A3 五页套图".into(),
            layout_ids: ids.clone(),
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    (set_id, ids)
}

fn write_json(path: &Path, value: &serde_json::Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

#[test]
fn nanting_five_page_set_baseline_copy_stale_refresh_undo_roundtrip() {
    let Ok(directory) = std::env::var("OPENARCHI_S4_ACCEPTANCE") else {
        return;
    };
    let out = PathBuf::from(directory);
    fs::create_dir_all(&out).unwrap();
    let publish_root = out.join("publish");
    fs::create_dir_all(&publish_root).unwrap();

    let baseline = common::repo_root().join("assets/examples/nanting-villa.openarchi.json");
    let baseline_bytes = fs::read(&baseline).unwrap();
    let baseline_sha = sha256_hex(&baseline_bytes);
    let baseline_project = storage::load(&baseline).unwrap();
    assert_eq!(baseline_project.elements.len(), 130);

    // 1) Public baseline: in-memory five-page set, baseline file untouched.
    let mut baseline_editor = Editor::new(baseline_project.clone());
    let (baseline_set, _) = build_five_page_set(&mut baseline_editor);
    let (baseline_receipt, baseline_pdf) =
        publish_to(&baseline_editor, baseline_set, &publish_root, "baseline");
    assert_eq!(baseline_receipt.pages.len(), 5);
    assert_eq!(fs::read(&baseline).unwrap(), baseline_bytes);
    fs::copy(&baseline_receipt.path, out.join("公开基线-五页套图.pdf")).unwrap();
    assert_eq!(
        sha256_hex(&fs::read(&baseline).unwrap()),
        baseline_sha,
        "public baseline file must stay byte-identical"
    );

    // 2) Controlled copy: copy the public baseline bytes, then build the same
    // five-page set, publish, save and reopen.
    let copy_path = out.join("南庭之家-受控副本.openarchi.json");
    fs::write(&copy_path, &baseline_bytes).unwrap();
    let mut editor = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(editor.project, baseline_project);
    let (set_id, ids) = build_five_page_set(&mut editor);
    for id in &ids {
        assert_eq!(layout_status(&editor, *id), "current");
    }
    let (initial_receipt, initial_pdf) =
        publish_to(&editor, set_id, &publish_root, "copy-baseline");
    assert_eq!(initial_receipt.pages.len(), 5);
    for page in &initial_receipt.pages {
        assert!(
            !page
                .warnings
                .iter()
                .any(|warning| warning.contains("not refreshed")
                    || warning.contains("分页")
                    || warning.contains("截断")),
            "unexpected stale/pagination/truncation warning on {}: {:?}",
            page.name,
            page.warnings
        );
    }
    fs::copy(&initial_receipt.path, out.join("南庭之家-五页套图.pdf")).unwrap();
    // Schedule page parity with query_schedule through the live table.
    let (schedule_svg, schedule_texts) = page_svg_texts(&editor, ids[4]);
    assert!(
        schedule_texts
            .iter()
            .any(|text| text == "模型清单 · 建筑构件工程量")
    );
    assert!(schedule_texts.iter().any(|text| text == "合计"));
    assert!(schedule_texts.iter().any(|text| text == "共 40 条"));
    assert!(schedule_texts.iter().any(|text| text == "V.L0.Ext.S"));
    assert!(schedule_svg.contains("表 · A3 · OpenArchi"));
    assert!(!schedule_svg.contains("1:1"));
    // Save the controlled copy with all five layouts (format 59) and reopen.
    storage::save_document(&editor.project, &copy_path, editor.project_identity()).unwrap();
    let saved_raw: serde_json::Value =
        serde_json::from_slice(&fs::read(&copy_path).unwrap()).unwrap();
    assert_eq!(saved_raw["schema_version"], 59);
    let reopened = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(reopened.project, editor.project);
    assert_eq!(
        publication::query(&reopened.project),
        publication::query(&editor.project)
    );

    // 3) Controlled modification: lower the ground-floor south exterior wall
    // V.L0.Ext.S from 3.2 m to 2.8 m. Manual section / elevation / schedule
    // layouts must report stale; automatic layouts keep live sources.
    let before_change = editor.project.clone();
    let wall_id = editor
        .project
        .elements
        .iter()
        .find(|element| element.name == "V.L0.Ext.S")
        .unwrap()
        .id;
    let mut wall = editor
        .project
        .elements
        .iter()
        .find(|element| element.id == wall_id)
        .unwrap()
        .clone();
    let Shape::Wall { height, .. } = &mut wall.shape else {
        panic!("V.L0.Ext.S must be a wall");
    };
    assert!((*height - 3.2).abs() < 1e-9);
    *height = 2.8;
    editor
        .apply(ModelCommand::UpdateElement { element: wall })
        .unwrap();
    let stale_after_change: Vec<String> =
        ids.iter().map(|id| layout_status(&editor, *id)).collect();
    assert_eq!(
        stale_after_change,
        vec!["stale", "stale", "stale", "stale", "stale"],
        "all five layouts must report stale after the wall height change"
    );

    // 4) Explicit RefreshLayout for the three manual layouts, then re-publish.
    for id in [ids[1], ids[2], ids[4]] {
        let expected =
            publication::hash(publication::layout(&editor.project, id).unwrap()).unwrap();
        commit_publication(
            &mut editor,
            Edit::RefreshLayout {
                id,
                expected_sha256: expected,
            },
        );
    }
    for id in [ids[1], ids[2], ids[4]] {
        assert_eq!(layout_status(&editor, id), "current");
    }
    let (refreshed_receipt, refreshed_pdf) = publish_to(&editor, set_id, &publish_root, "refresh");
    assert_eq!(refreshed_receipt.pages.len(), 5);
    assert_ne!(
        refreshed_receipt.pdf_sha256, initial_receipt.pdf_sha256,
        "refreshed five-page PDF must change after the wall height edit"
    );
    let (refreshed_svg, refreshed_texts) = page_svg_texts(&editor, ids[4]);
    assert!(refreshed_svg.contains("表 · A3 · OpenArchi"));
    assert!(!refreshed_svg.contains("1:1"));
    assert_ne!(
        schedule_texts, refreshed_texts,
        "refreshed schedule page must reflect the edited wall quantity"
    );
    assert!(refreshed_texts.iter().any(|text| text == "V.L0.Ext.S"));
    fs::copy(&refreshed_receipt.path, out.join("刷新后-五页套图.pdf")).unwrap();
    // Section / elevation / schedule source hashes changed after refresh.
    for (before, after) in initial_receipt.pages.iter().zip(&refreshed_receipt.pages) {
        assert_ne!(
            before.source_sha256, after.source_sha256,
            "page {} should reflect the edited wall",
            before.name
        );
    }

    // 5) Undo all changes back to the pre-change state, save and reopen.
    let mut guard = 0;
    while editor.project != before_change {
        editor.undo();
        guard += 1;
        assert!(guard <= 20, "undo did not restore the pre-change project");
    }
    assert_eq!(editor.project, before_change);
    storage::save_document(&editor.project, &copy_path, editor.project_identity()).unwrap();
    let reopened_after_undo = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(reopened_after_undo.project, before_change);
    assert_eq!(
        publication::query(&reopened_after_undo.project),
        publication::query(&before_change)
    );
    let (undo_receipt, undo_pdf) =
        publish_to(&reopened_after_undo, set_id, &publish_root, "after-undo");
    assert_eq!(undo_receipt.pages.len(), 5);
    fs::copy(&undo_receipt.path, out.join("Undo恢复后-五页套图.pdf")).unwrap();
    let (_undo_svg, undo_texts) = page_svg_texts(&reopened_after_undo, ids[4]);
    assert_eq!(undo_texts, schedule_texts);

    // Independent PDF page box sanity: five A3 landscape pages.
    let media_boxes = pdf_media_boxes(&initial_pdf);
    assert_eq!(media_boxes.len(), 5);
    for [width, height] in &media_boxes {
        assert!((*width - 1190.55).abs() < 2.0, "A3 width: {width}");
        assert!((*height - 841.89).abs() < 2.0, "A3 height: {height}");
    }
    assert_eq!(pdf_media_boxes(&baseline_pdf).len(), 5);
    assert_eq!(pdf_media_boxes(&refreshed_pdf).len(), 5);
    assert_eq!(pdf_media_boxes(&undo_pdf).len(), 5);

    let report = serde_json::json!({
        "baseline": {
            "path": baseline.to_string_lossy(),
            "sha256": baseline_sha,
            "elements": baseline_project.elements.len(),
            "pdf_sha256": baseline_receipt.pdf_sha256,
            "pages": baseline_receipt.pages.iter().map(|p| p.name.clone()).collect::<Vec<_>>(),
        },
        "controlled_copy": {
            "path": copy_path.to_string_lossy(),
            "sha256_after_undo_save": sha256_hex(&fs::read(&copy_path).unwrap()),
            "schema_version": saved_raw["schema_version"],
            "layout_ids": ids,
            "set_id": set_id,
            "initial_pdf_sha256": initial_receipt.pdf_sha256,
            "initial_pdf_bytes": initial_receipt.bytes,
            "initial_pages": initial_receipt.pages.iter().map(|p| serde_json::json!({
                "name": p.name, "source_sha256": p.source_sha256, "warnings": p.warnings,
            })).collect::<Vec<_>>(),
            "stale_status_after_wall_height_change": stale_after_change,
            "refreshed_pdf_sha256": refreshed_receipt.pdf_sha256,
            "refreshed_pages": refreshed_receipt.pages.iter().map(|p| serde_json::json!({
                "name": p.name, "source_sha256": p.source_sha256, "warnings": p.warnings,
            })).collect::<Vec<_>>(),
            "undo_restored_pdf_sha256": undo_receipt.pdf_sha256,
            "undo_pdf_matches_initial": undo_receipt.pdf_sha256 == initial_receipt.pdf_sha256,
            "schedule_totals_before": schedule_texts.iter().filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-')).cloned().collect::<Vec<_>>(),
            "schedule_totals_after": refreshed_texts.iter().filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-')).cloned().collect::<Vec<_>>(),
        },
    });
    write_json(&out.join("report.json"), &report);
}

/// Minimal PDF page-count and MediaBox parser (uncompressed page objects).
fn pdf_media_boxes(pdf: &[u8]) -> Vec<[f64; 2]> {
    let text = String::from_utf8_lossy(pdf);
    let mut boxes = Vec::new();
    let mut rest = text.as_ref();
    while let Some(index) = rest.find("/MediaBox") {
        let after = &rest[index + "/MediaBox".len()..];
        let Some(open) = after.find('[') else { break };
        let Some(close) = after[open..].find(']') else {
            break;
        };
        let values: Vec<f64> = after[open + 1..open + close]
            .split_whitespace()
            .filter_map(|value| value.parse().ok())
            .collect();
        if values.len() == 4 {
            boxes.push([values[2] - values[0], values[3] - values[1]]);
        }
        rest = &after[open + close..];
    }
    boxes
}
