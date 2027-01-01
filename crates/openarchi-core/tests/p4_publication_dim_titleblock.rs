//! P4 A3 acceptance: optional two-tier automatic grid dimensions outside an
//! orthogonal plan and a standard bottom-right Chinese title block.
//!
//! The default switch-off path must stay byte-identical to the historic A3
//! plan/section/schedule output. With the switches on, a multi-page vector PDF
//! is rasterised into `target/p4-pub-acceptance/` for visual inspection.
mod common;
use openarchi_core::{
    command::ModelCommand,
    drafting::{DraftingGeometry, DraftingSpec, DraftingStyle},
    editor::Editor,
    grid_element::{GridElementSpec, GridLinePattern},
    model::{Material, Point, Project, Shape},
    publication::{
        self, Edit, LayoutSource, LayoutViewpointKind, PublicationOptions, TitleBlockMeta,
        UpdateMode, output,
    },
    schedule::ScheduleDefinition,
    viewpoint_projections::{LookSide, SectionSpec, ViewpointEdit},
};
use std::{fs, path::Path, process::Command};

const ACCEPTANCE: &str = "target/p4-pub-acceptance";
const GRID: [f64; 5] = [0., 4.75, 9.5, 14.25, 19.];

fn add_wall(project: &mut Project, story: u32, a: (f64, f64), b: (f64, f64), thickness: f64) {
    project.add(
        story,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(a.0, a.1),
            end: Point::new(b.0, b.1),
            thickness,
            height: 3.1,
        },
    );
}

fn add_grid(project: &mut Project, story: u32, start: (f64, f64), end: (f64, f64), label: &str) {
    project.add(
        story,
        Material::Timber,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::GridElement {
                    spec: GridElementSpec {
                        start: Point::new(start.0, start.1),
                        end: Point::new(end.0, end.1),
                        label: label.into(),
                        marker_start: true,
                        marker_end: true,
                        radius_m: 0.3,
                        text_height_m: 0.25,
                        line_pattern: GridLinePattern::DashDot,
                    },
                },
                style: DraftingStyle::default(),
                source_identity: None,
            },
        },
    );
}

/// 19 m × 19 m, 5 × 5 orthogonal 4.75 m grid with real walls and slabs.
fn grid_project() -> Project {
    let mut project = Project::default();
    project.name = "P4 轴网图签验收".into();
    project.stories[0].name = "首层".into();
    project.stories[1].name = "二层".into();
    project.stories[1].elevation = 3.2;
    for story in 0..2 {
        for (a, b) in [
            ((0., 0.), (19., 0.)),
            ((19., 0.), (19., 19.)),
            ((19., 19.), (0., 19.)),
            ((0., 19.), (0., 0.)),
        ] {
            add_wall(&mut project, story, a, b, 0.24);
        }
        for position in &GRID[1..4] {
            add_wall(&mut project, story, (*position, 0.), (*position, 19.), 0.12);
            add_wall(&mut project, story, (0., *position), (19., *position), 0.12);
        }
        project.add(
            story,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 0.),
                max: Point::new(19., 19.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
    }
    for (index, position) in GRID.iter().enumerate() {
        add_grid(
            &mut project,
            0,
            (*position, -1.2),
            (*position, 20.2),
            &(index + 1).to_string(),
        );
        add_grid(
            &mut project,
            0,
            (-1.2, *position),
            (20.2, *position),
            ["A", "B", "C", "D", "E"][index],
        );
    }
    project
}

fn commit(editor: &mut Editor, edit: Edit) {
    editor.apply(ModelCommand::Publication { edit }).unwrap();
}

/// Plan + section + schedule publisher set, so the compatibility case covers
/// all three existing output families.
fn build_set(editor: &mut Editor) -> u64 {
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "P4 构件统计".into(),
                kinds: vec!["Wall".into(), "Slab".into()],
                stories: vec![],
            }],
        })
        .unwrap();
    commit(
        editor,
        Edit::CreateView {
            name: "首层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-5., -5., 24., 24.],
            scale: 200,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;
    editor
        .apply(ModelCommand::ViewpointExt {
            edit: ViewpointEdit::CreateSection {
                name: "剖面 1-1".into(),
                spec: SectionSpec {
                    start: Point::new(-2., 9.5),
                    end: Point::new(21., 9.5),
                    look_side: LookSide::Left,
                    depth_m: 24.,
                    z_min_m: -0.5,
                    z_max_m: 6.6,
                    scale: 200.,
                },
            },
        })
        .unwrap();
    let section_id = editor.project.drawings.viewpoints.sections[0].id;
    commit(
        editor,
        Edit::CreateLayout {
            name: "A-101 首层平面图".into(),
            view_id,
            update_mode: UpdateMode::Automatic,
            source: None,
        },
    );
    commit(
        editor,
        Edit::CreateLayout {
            name: "A-201 剖面图".into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source: Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Section,
                id: section_id,
                marker_id: None,
                crop_m: None,
                scale: 200,
            }),
        },
    );
    commit(
        editor,
        Edit::CreateLayout {
            name: "A-401 构件统计表".into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source: Some(LayoutSource::Schedule {
                schedule_name: "P4 构件统计".into(),
                page_index: None,
            }),
        },
    );
    let ids: Vec<u64> = editor
        .project
        .drawings
        .publication
        .layouts
        .iter()
        .map(|layout| layout.id)
        .collect();
    commit(
        editor,
        Edit::CreateSet {
            name: "P4 A3 套图".into(),
            layout_ids: ids,
        },
    );
    editor.project.drawings.publication.sets[0].id
}

fn feet_options() -> PublicationOptions {
    PublicationOptions {
        auto_grid_dimensions: true,
        title_block: Some(TitleBlockMeta {
            drawing_number: "A-10".into(),
            date: "2026-12-17".into(),
            revision: Some("Rev A".into()),
            project_name: Some("南庭之家 P4 验收".into()),
        }),
    }
}

fn title_block(page: &str) -> &str {
    page.split("id=\"title-block\"").nth(1).unwrap()
}

fn bind(plan: output::Plan, editor: &Editor, set_id: u64, root: &Path, id: &str) -> output::Plan {
    plan.bind_request(&serde_json::json!({
        "target":{"instance_id":"p4-acceptance","project_id":"grid-project","document_session_id":1},
        "expected_revision": editor.revision,
        "set_id": set_id,
        "output_dir": root,
        "request_id": id,
    }))
    .unwrap()
}

#[test]
fn switch_off_keeps_every_existing_family_identical() {
    let mut editor = Editor::new(grid_project());
    let set_id = build_set(&mut editor);
    let baseline = output::prepare(&editor.project, set_id).unwrap();
    let explicit_default =
        output::prepare_with_options(&editor.project, set_id, &PublicationOptions::default())
            .unwrap();
    assert_eq!(baseline.fingerprint(), explicit_default.fingerprint());
    assert_eq!(baseline.pdf().unwrap(), explicit_default.pdf().unwrap());
    for layout in &editor.project.drawings.publication.layouts {
        let plain = publication::render_layout(&editor.project, layout).unwrap();
        let opted = publication::render_layout_with_options(
            &editor.project,
            layout,
            &PublicationOptions::default(),
        )
        .unwrap();
        assert_eq!(plain, opted);
    }
    // Historic serialized options/text stay implicit when disabled.
    let value = serde_json::to_value(PublicationOptions::default()).unwrap();
    assert_eq!(value, serde_json::json!({}));
}

#[test]
fn grid_dimensions_and_title_block_render_multipage_a3() {
    let mut editor = Editor::new(grid_project());
    let set_id = build_set(&mut editor);
    let evidence = common::repo_root().join(ACCEPTANCE);
    let root = evidence.join("out");
    fs::create_dir_all(&root).unwrap();
    let options = feet_options();
    let plan = output::prepare_with_options(&editor.project, set_id, &options).unwrap();
    let baseline = output::prepare(&editor.project, set_id).unwrap();
    assert_ne!(plan.fingerprint(), baseline.fingerprint());

    let pages = plan.svg_pages().unwrap();
    assert_eq!(pages.len(), 3);
    for (index, page) in pages.iter().enumerate() {
        assert!(
            page.contains("title-block"),
            "page {index} is missing the title block"
        );
        for label in ["项目名称", "图名", "比例", "图号", "日期/版本"] {
            assert!(page.contains(label), "page {index} is missing {label}");
        }
        assert!(page.contains("南庭之家 P4 验收"));
    }
    // Plan pages label the storey; viewpoint/schedule pages label the source.
    assert!(title_block(&pages[0]).contains("楼层"));
    assert!(!title_block(&pages[0]).contains("来源"));
    for page in &pages[1..] {
        assert!(title_block(page).contains("来源"));
        assert!(!title_block(page).contains("楼层"));
    }
    // Schedule pages have no drawing scale and print a dash.
    assert!(!pages[2].contains(">1:1<"));
    assert!(pages[2].contains(">-<"));
    assert!(pages[0].contains(">4750<"), "adjacent axis spacing missing");
    assert!(pages[0].contains(">19000<"), "overall grid length missing");
    assert!(!pages[1].contains(">19000<"));

    let bound = bind(plan, &editor, set_id, &root, "p4-grid-titleblock");
    let receipt = bound.execute(&root, "p4-grid-titleblock").unwrap();
    assert_eq!(receipt.pages.len(), 3);
    let pdf = fs::read(&receipt.path).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    fs::create_dir_all(&evidence).unwrap();
    fs::write(evidence.join("a3-dimensions-titleblock.pdf"), &pdf).unwrap();

    let prefix = evidence.join("a3-page");
    let raster = Command::new("pdftoppm")
        .args(["-png", "-r", "140"])
        .arg(&receipt.path)
        .arg(&prefix)
        .status();
    let status = match raster {
        Ok(status) => status,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("pdftoppm unavailable; skipping A3 raster acceptance");
            return;
        }
        Err(error) => panic!("pdftoppm failed to launch: {error}"),
    };
    assert!(status.success(), "PDF to PNG rasterisation failed");
    for index in 1..=3 {
        let png = evidence.join(format!("a3-page-{index}.png"));
        assert!(png.is_file(), "missing {}", png.display());
        assert!(fs::metadata(&png).unwrap().len() > 20_000);
    }
}
