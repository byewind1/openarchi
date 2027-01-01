//! P5-A visual inspection acceptance. Builds three small read-only models and
//! renders the five review PNGs into `target/p5-a-acceptance/`:
//!
//! 1. `p5-a-perspective-no-bleed.png` — long south wall with a dense row of
//!    green columns hidden 0.15 m behind it, shot from a close, wide, low
//!    southwest perspective. Asserts zero column-green pixels reach the wall
//!    (the affine-interpolation depth bug would bleed them through).
//! 2. `p5-a-zone-hidden-3d.png` / `p5-a-zone-shown-3d.png` — a room with one
//!    opaque full-height Zone. Zone volumes are hidden by default (interior
//!    visible, no green) and reappear with `show_zones = true`.
//! 3. `p5-a-cutaway-story1.png` — horizontal cutaway axon of a two-storey villa
//!    with columns, an arc wall, partitions, a door gap and floor slabs.
//! 4. `p5-a-arch-review-sheet.png` — one-shot 2x2 architectural review sheet.
//!
//! The test only reads the model and writes PNG/JSON into the worktree; it
//! never edits the project, revision, history or recovery state.
mod common;
use openarchi_core::{
    automation::Target,
    column::ColumnSection,
    model::{Material, Point, Project, Shape},
    publication::{self, LayerState, Primitive, SavedView},
    view_snapshot::{self, RenderStyle, Request, View},
    zones::ZoneSpec,
};
use serde_json::Value;
use std::path::PathBuf;

fn repo() -> PathBuf {
    common::repo_root()
}

fn acceptance_dir() -> PathBuf {
    let dir = repo().join("target/p5-a-acceptance");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn target() -> Target {
    Target {
        instance_id: "p5-a-inspection".into(),
        project_id: "p5-a-inspection".into(),
        document_session_id: 0,
    }
}

fn render_png(
    project: &Project,
    view: View,
    style: RenderStyle,
    show_zones: bool,
    max_width: u32,
    name: &str,
) -> (Value, PathBuf) {
    let path = acceptance_dir().join(name);
    let result = view_snapshot::render(
        project,
        &Request {
            target: target(),
            expected_revision: 0,
            view,
            output_path: path.to_string_lossy().to_string(),
            max_width: Some(max_width),
            render_style: style,
            crop: None,
            sun_direction: None,
            shadows: None,
            show_zones,
        },
    )
    .unwrap_or_else(|error| panic!("{name}: render failed: {}", error.message));
    assert_eq!(result["status"], "rendered", "{name}: {result}");
    (result, path)
}

fn load(path: &PathBuf) -> image::RgbaImage {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{path:?} is not a PNG");
    image::load_from_memory(&bytes).unwrap().to_rgba8()
}

fn painted(img: &image::RgbaImage) -> usize {
    img.pixels()
        .filter(|p| p[0] < 245 || p[1] < 245 || p[2] < 245)
        .count()
}

/// Count "greenery" pixels: the green channel clearly dominates red/blue.
/// Only the Greenery surface ([86,169,46]) and its shaded variants satisfy
/// this; white plaster, concrete and black iron do not.
fn green_pixels(img: &image::RgbaImage) -> usize {
    img.pixels()
        .filter(|p| {
            let (r, g, b) = (p[0] as i32, p[1] as i32, p[2] as i32);
            g > 90 && g - r.max(b) > 40
        })
        .count()
}

/// 1 — perspective depth/shadow bleed regression.
#[test]
fn p5_a_perspective_wall_does_not_bleed_hidden_columns() {
    let mut project = Project::default();
    // Long south-facing wall: x 0..20 m, y centred on 0, thickness 0.25 m.
    let wall = project.add(
        0,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(20., 0.),
            thickness: 0.25,
            height: 3.2,
        },
    );
    // Dense row of green columns 0.15 m behind the wall's north face
    // (north face at y = 0.125; column surface clears it by 0.15 m, so the
    // centres sit at y = 0.125 + 0.15 + 0.15 = 0.425). Height 2.8 m is fully
    // hidden by the 3.2 m wall from any camera south of the wall.
    let mut columns = 0;
    let mut x = 1.0;
    while x <= 19.0 {
        project.add(
            0,
            Material::Greenery,
            Shape::Column {
                center: Point::new(x, 0.425),
                section: ColumnSection::Circular { diameter: 0.30 },
                height: 2.8,
                bottom_offset: 0.,
                axis_rotation: 0.,
                inclination: None,
                plan: Default::default(),
            },
        );
        columns += 1;
        x += 1.2;
    }
    assert!(columns >= 12, "expected a dense column row, got {columns}");
    assert_eq!(project.elements.len(), columns + 1);

    // Close, wide, low southwest oblique perspective: the exact configuration
    // where affine depth interpolation lets the small column triangles win the
    // z-test against the long wall triangles.
    let view = View::Perspective3d {
        eye_m: [-4.0, -9.0, 0.9],
        target_m: [8.0, 1.0, 1.6],
        fov_deg: 58.0,
        up_m: None,
    };
    let (result, path) = render_png(
        &project,
        view,
        RenderStyle::Shaded,
        false,
        1100,
        "p5-a-perspective-no-bleed.png",
    );
    assert_eq!(result["view_kind"], "perspective_3d");
    let img = load(&path);
    let painted_px = painted(&img);
    assert!(
        painted_px > 20_000,
        "perspective wall render looks blank: {painted_px} painted pixels"
    );
    let green = green_pixels(&img);
    assert_eq!(
        green, 0,
        "columns behind the wall bled through it ({green} green pixels); the perspective depth/shadow interpolation is wrong \
         (wall element id {wall})"
    );
}

fn room_with_zone() -> Project {
    let mut project = Project::default();
    // Three interior walls forming a U open to the south (camera side).
    for (a, b) in [
        (Point::new(0., 5.), Point::new(6., 5.)),
        (Point::new(0., 0.), Point::new(0., 5.)),
        (Point::new(6., 0.), Point::new(6., 5.)),
    ] {
        project.add(
            0,
            Material::WhitePlaster,
            Shape::Wall {
                start: a,
                end: b,
                thickness: 0.2,
                height: 3.0,
            },
        );
    }
    // An interior column as furniture so we can prove the room interior is
    // visible when the Zone volume is hidden.
    project.add(
        0,
        Material::BlackIron,
        Shape::Column {
            center: Point::new(2.0, 2.5),
            section: ColumnSection::Circular { diameter: 0.35 },
            height: 2.9,
            bottom_offset: 0.,
            axis_rotation: 0.,
            inclination: None,
            plan: Default::default(),
        },
    );
    // One opaque full-height green Zone covering the room interior.
    project.add(
        0,
        Material::Greenery,
        Shape::Zone {
            spec: ZoneSpec {
                surface: Default::default(),
                purpose: "Living".into(),
                outline: vec![
                    Point::new(0.2, 0.2),
                    Point::new(5.8, 0.2),
                    Point::new(5.8, 4.8),
                    Point::new(0.2, 4.8),
                ],
                holes: Vec::new(),
                height: 2.8,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    project
}

/// Verify a plan capture still carries the Zone label (proves the plan path is
/// independent of `show_zones`). Mirrors the saved-view setup used by the plan
/// snapshot internally.
fn plan_zone_label_present(project: &Project) -> bool {
    let crop = [-1.0, -1.0, 7.0, 6.0];
    let scale = 100;
    let mut options = project.plan_options.clone();
    options.active_worksheet = None;
    options.drawing_scale = scale;
    let saved = SavedView {
        id: 1,
        name: "P5-A plan".into(),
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
    let scene = publication::capture(project, &saved).unwrap();
    scene.primitives.iter().any(|primitive| {
        matches!(
            primitive,
            Primitive::Text { text, .. } if text.contains("Zone") || text.contains("Z0")
        )
    })
}

/// 2 — Zone volumes hidden by default, restored on request; plan keeps Zone.
#[test]
fn p5_a_zones_hidden_by_default_and_restored_on_request() {
    let project = room_with_zone();

    // Default: show_zones = false -> interior visible, no Zone green.
    let (hidden_result, hidden_path) = render_png(
        &project,
        View::Axon3d {
            origin_m: None,
            view_direction: None,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Shaded,
        false,
        1000,
        "p5-a-zone-hidden-3d.png",
    );
    assert_eq!(hidden_result["view_kind"], "axon_3d");
    let hidden = load(&hidden_path);
    assert!(
        painted(&hidden) > 8_000,
        "default axon with hidden Zone looks blank"
    );
    assert_eq!(
        green_pixels(&hidden),
        0,
        "a Zone volume is still drawn with show_zones=false"
    );

    // Explicit: show_zones = true -> the green Zone solid reappears.
    let (shown_result, shown_path) = render_png(
        &project,
        View::Axon3d {
            origin_m: None,
            view_direction: None,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Shaded,
        true,
        1000,
        "p5-a-zone-shown-3d.png",
    );
    assert_eq!(shown_result["view_kind"], "axon_3d");
    let shown = load(&shown_path);
    let shown_green = green_pixels(&shown);
    assert!(
        shown_green > 5_000,
        "show_zones=true did not restore the Zone solid ({shown_green} green pixels)"
    );

    // Section with the default hide still renders a non-blank cut.
    let (section_result, section_path) = render_png(
        &project,
        View::Section {
            start: Point::new(-1.0, 2.5),
            end: Point::new(7.0, 2.5),
            look_side: Default::default(),
            depth_m: 8.0,
            z_min_m: -0.5,
            z_max_m: 3.6,
            scale: None,
        },
        RenderStyle::Line,
        false,
        900,
        "p5-a-zone-hidden-section.png",
    );
    assert_eq!(section_result["view_kind"], "section");
    assert!(
        painted(&load(&section_path)) > 2_000,
        "section with hidden Zone looks blank"
    );

    // Plan is unaffected: the Zone room label survives regardless of show_zones.
    assert!(
        plan_zone_label_present(&project),
        "plan capture must still show the Zone room label"
    );
    let (plan_result, plan_path) = render_png(
        &project,
        View::Plan {
            story: 0,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Line,
        false,
        900,
        "p5-a-zone-hidden-plan.png",
    );
    assert_eq!(plan_result["view_kind"], "plan");
    assert!(
        painted(&load(&plan_path)) > 2_000,
        "plan render looks blank"
    );
}

fn two_storey_villa() -> Project {
    let mut project = Project::default(); // stories 0/1/2 at 0.0 / 3.2 / 6.4 m

    // ---- Ground storey (story 0, elevation 0.0) ----
    // Floor slab.
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-0.5, -0.5),
            max: Point::new(12.5, 9.5),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    // Column grid.
    for cx in [1.0, 5.0, 9.0] {
        for cy in [1.0, 4.5, 8.0] {
            project.add(
                0,
                Material::BlackIron,
                Shape::Column {
                    center: Point::new(cx, cy),
                    section: ColumnSection::Circular { diameter: 0.34 },
                    height: 3.2,
                    bottom_offset: 0.,
                    axis_rotation: 0.,
                    inclination: None,
                    plan: Default::default(),
                },
            );
        }
    }
    // A curved wall approximated by short straight segments along a circular
    // arc (centre 6,4.5, radius 4.0, 200 deg..340 deg).
    let mut prior: Option<Point> = None;
    for step in 0..=12 {
        let t = 200.0 + (140.0 * step as f64 / 12.0);
        let rad = t.to_radians();
        let p = Point::new(6.0 + 4.0 * rad.cos(), 4.5 + 4.0 * rad.sin());
        if let Some(a) = prior {
            project.add(
                0,
                Material::WhitePlaster,
                Shape::Wall {
                    start: a,
                    end: p,
                    thickness: 0.2,
                    height: 3.2,
                },
            );
        }
        prior = Some(p);
    }

    // ---- First storey (story 1, elevation 3.2) ----
    // Floor slab at the storey boundary.
    project.add(
        1,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-0.5, -0.5),
            max: Point::new(12.5, 9.5),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    // Perimeter walls.
    for (a, b) in [
        (Point::new(0., 0.), Point::new(12., 0.)),
        (Point::new(12., 0.), Point::new(12., 9.)),
        (Point::new(12., 9.), Point::new(0., 9.)),
        (Point::new(0., 9.), Point::new(0., 0.)),
    ] {
        project.add(
            1,
            Material::WhitePlaster,
            Shape::Wall {
                start: a,
                end: b,
                thickness: 0.2,
                height: 3.0,
            },
        );
    }
    // Interior partition across y = 4.5 with a 1.0 m door gap around x = 6.
    project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(0., 4.5),
            end: Point::new(5.5, 4.5),
            thickness: 0.15,
            height: 3.0,
        },
    );
    project.add(
        1,
        Material::WhitePlaster,
        Shape::Wall {
            start: Point::new(6.5, 4.5),
            end: Point::new(12., 4.5),
            thickness: 0.15,
            height: 3.0,
        },
    );
    // A column upstairs too.
    project.add(
        1,
        Material::BlackIron,
        Shape::Column {
            center: Point::new(3.0, 7.0),
            section: ColumnSection::Circular { diameter: 0.30 },
            height: 3.0,
            bottom_offset: 0.,
            axis_rotation: 0.,
            inclination: None,
            plan: Default::default(),
        },
    );

    // ---- Full-height Zones on both storeys (hidden by default) ----
    for story in [0u32, 1u32] {
        project.add(
            story,
            Material::Greenery,
            Shape::Zone {
                spec: ZoneSpec {
                    surface: Default::default(),
                    purpose: "Room".into(),
                    outline: vec![
                        Point::new(0.3, 0.3),
                        Point::new(11.7, 0.3),
                        Point::new(11.7, 8.7),
                        Point::new(0.3, 8.7),
                    ],
                    holes: Vec::new(),
                    height: 2.8,
                    bottom_offset: 0.,
                    label_position: None,
                },
            },
        );
    }
    project
}

/// 3 — horizontal cutaway axon + one-shot review sheet.
#[test]
fn p5_a_cutaway_and_arch_review_render() {
    let project = two_storey_villa();

    let (cutaway_result, cutaway_path) = render_png(
        &project,
        View::CutawayAxon {
            story: 1,
            cut_offset_m: Some(1.2),
            floor_offset_m: None,
            view_direction: None,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Shaded,
        false,
        1200,
        "p5-a-cutaway-story1.png",
    );
    assert_eq!(cutaway_result["view_kind"], "cutaway_axon");
    let cutaway = load(&cutaway_path);
    assert!(
        painted(&cutaway) > 15_000,
        "cutaway axon looks blank: {} painted pixels",
        painted(&cutaway)
    );
    // A shaded cutaway must show wall thickness/edges, so there is plenty of
    // dark outline ink plus filled surface, not an empty white sheet.
    assert!(
        green_pixels(&cutaway) == 0,
        "cutaway leaked the hidden Zone volume"
    );

    let (review_result, review_path) = render_png(
        &project,
        View::ArchReview {
            story: 1,
            cut_offset_m: None,
        },
        RenderStyle::Shaded,
        false,
        1500,
        "p5-a-arch-review-sheet.png",
    );
    assert_eq!(review_result["view_kind"], "arch_review");
    let review = load(&review_path);
    assert!(painted(&review) > 30_000, "arch review sheet looks blank");
    // Every quadrant must carry content (labels sit inside each cell).
    let (w, h) = (review.width() as usize, review.height() as usize);
    let (cw, ch) = (w / 2, h / 2);
    for (qi, (ox, oy, qw, qh)) in [
        (0usize, 0usize, cw, ch),
        (cw, 0usize, w - cw, ch),
        (0usize, ch, cw, h - ch),
        (cw, ch, w - cw, h - ch),
    ]
    .into_iter()
    .enumerate()
    {
        let mut count = 0usize;
        for y in oy..oy + qh {
            for x in ox..ox + qw {
                let p = review.get_pixel(x as u32, y as u32);
                if p[0] < 245 || p[1] < 245 || p[2] < 245 {
                    count += 1;
                }
            }
        }
        assert!(
            count > 500,
            "arch_review quadrant {qi} looks empty ({count} painted pixels)"
        );
    }

    // Record the render receipts next to the images for the acceptance package.
    std::fs::write(
        acceptance_dir().join("p5-a-render-results.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "cutaway_axon": cutaway_result,
            "arch_review": review_result,
        }))
        .unwrap(),
    )
    .unwrap();
}
