#![cfg(unix)]
//! Direction 7 / P7-C: single-camera 4-channel Control Pack acceptance.
//!
//! Builds a small 3D test building (wall with a band window, column, slab and
//! roof, each carrying governance metadata) and exports a Control Pack for a
//! `perspective_3d` and a `cutaway_axon` view into
//! `target/p7-c-acceptance/renders/`, then hard-asserts pixel alignment,
//! id-mask purity and depth gradient.
mod common;
use openarchi_core::{
    automation::Target,
    column::ColumnSection,
    control_pack::{self, ControlChannel, ControlPackRequest, ControlPackResult},
    model::{Material, Point, Project, Shape},
    roof::RoofSpec,
    view_snapshot::{ElevationSide, RenderStyle, Request, View},
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    common::repo_root()
}

fn renders_dir() -> PathBuf {
    let dir = repo().join("target/p7-c-acceptance/renders");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn govern(project: &mut Project, id: u64, key: &str, scope: &str, lock: bool) {
    let element = project
        .elements
        .iter_mut()
        .find(|element| element.id == id)
        .unwrap_or_else(|| panic!("element {id} must exist"));
    element.semantic_key = Some(key.to_string());
    element.scope = Some(scope.to_string());
    element.manual_lock = lock;
}

/// Wall + band window + column + slab + roof, all on story 0.
fn governed_building() -> Project {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(8., 0.),
            thickness: 0.25,
            height: 3.2,
        },
    );
    govern(&mut project, wall, "envelope_south_wall", "envelope", true);

    let window = project.add(
        0,
        Material::Glass,
        Shape::Opening {
            host_wall: wall,
            kind: openarchi_core::model::OpeningKind::Window,
            width: 5.6,
            height: 1.1,
            sill: 1.0,
            offset: 4.0,
        },
    );
    govern(&mut project, window, "south_band_window", "facade", false);

    let column = project.add(
        0,
        Material::Concrete,
        Shape::Column {
            center: Point::new(6.4, 4.4),
            section: ColumnSection::Rectangular {
                width: 0.45,
                depth: 0.45,
            },
            height: 3.2,
            bottom_offset: 0.,
            axis_rotation: 0.,
            inclination: None,
            plan: Default::default(),
        },
    );
    govern(&mut project, column, "atrium_column", "structure", true);

    let slab = project.add(
        0,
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
    govern(&mut project, slab, "ground_slab", "structure", false);

    let roof = project.add(
        0,
        Material::Timber,
        Shape::Roof {
            spec: RoofSpec {
                contour: None,
                pivot_start: Point::new(0., 0.),
                pivot_end: Point::new(8., 0.),
                rise_left: true,
                min: Point::new(0., 0.),
                max: Point::new(8., 6.),
                pitch: 25.,
                thickness: 0.2,
                pivot_offset: 3.2,
            },
        },
    );
    govern(&mut project, roof, "pitched_roof", "envelope", true);

    project
}

fn snapshot_request(view: View) -> Request {
    Request {
        target: Target {
            instance_id: "p7c".into(),
            project_id: "p7c".into(),
            document_session_id: 1,
        },
        expected_revision: 0,
        view,
        output_path: String::new(),
        max_width: Some(900),
        render_style: RenderStyle::Shaded,
        crop: None,
        sun_direction: None,
        shadows: None,
        show_zones: false,
    }
}

struct PackStats {
    width: u32,
    height: u32,
    overlap_ratio: f64,
    depth_range_m: Option<[f64; 2]>,
    depth_gray_min: u8,
    depth_gray_max: u8,
    legend_count: usize,
    files: BTreeMap<String, String>,
}

fn decode(path: &Path) -> (u32, u32, Vec<u8>) {
    assert!(path.is_file(), "missing channel PNG: {}", path.display());
    let bytes = std::fs::read(path).unwrap();
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "not a valid PNG header: {}",
        path.display()
    );
    let image = image::open(path)
        .unwrap_or_else(|error| panic!("cannot decode {}: {error}", path.display()))
        .to_rgba8();
    (image.width(), image.height(), image.into_raw())
}

#[allow(clippy::too_many_lines)]
fn verify_pack(prefix: &str, result: &ControlPackResult) -> PackStats {
    assert_eq!(result.files.len(), 4, "{prefix}: expected four channels");
    for channel in ControlChannel::ALL {
        assert!(
            result.files.contains_key(channel.key()),
            "{prefix}: missing {} in files map",
            channel.key()
        );
    }

    let shaded_path = PathBuf::from(result.files.get("shaded").unwrap());
    let line_path = PathBuf::from(result.files.get("line").unwrap());
    let depth_path = PathBuf::from(result.files.get("depth").unwrap());
    let id_path = PathBuf::from(result.files.get("id_mask").unwrap());
    for path in [&shaded_path, &line_path, &depth_path, &id_path] {
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix),
            "{}: file {} must carry the requested prefix",
            prefix,
            path.display()
        );
    }

    let (sw, sh, shaded) = decode(&shaded_path);
    let (lw, lh, line) = decode(&line_path);
    let (dw, dh, depth) = decode(&depth_path);
    let (iw, ih, id_mask) = decode(&id_path);
    assert_eq!((sw, sh), (lw, lh), "{prefix}: shaded/line size mismatch");
    assert_eq!((sw, sh), (dw, dh), "{prefix}: shaded/depth size mismatch");
    assert_eq!((sw, sh), (iw, ih), "{prefix}: shaded/id_mask size mismatch");
    assert_eq!(
        (sw, sh),
        (result.width, result.height),
        "{prefix}: result size"
    );
    assert!(sw >= 320, "{prefix}: width must honour min width");

    // (b) depth non-zero mask must equal the id-mask non-zero mask pixel for
    // pixel. A single differing pixel fails at 0 px drift tolerance.
    let mut both = 0usize;
    let mut depth_only = 0usize;
    let mut id_only = 0usize;
    for pixel in 0..(sw as usize * sh as usize) {
        let depth_on = depth[pixel * 4] != 0;
        let id_on =
            id_mask[pixel * 4] != 0 || id_mask[pixel * 4 + 1] != 0 || id_mask[pixel * 4 + 2] != 0;
        if depth_on && id_on {
            both += 1;
        } else if depth_on {
            depth_only += 1;
        } else if id_on {
            id_only += 1;
        }
    }
    assert_eq!(
        depth_only, 0,
        "{prefix}: {depth_only} pixels are foreground in depth but not in id_mask"
    );
    assert_eq!(
        id_only, 0,
        "{prefix}: {id_only} pixels are foreground in id_mask but not in depth"
    );
    assert!(both > 0, "{prefix}: the masks are empty");
    let union = both + depth_only + id_only;
    let overlap_ratio = both as f64 / union as f64;

    // (c) purity: every non-black id-mask RGB must match exactly one legend rgb.
    let mut legend_by_rgb: BTreeMap<[u8; 3], u64> = BTreeMap::new();
    for entry in &result.legend {
        assert!(
            legend_by_rgb.insert(entry.rgb, entry.element_id).is_none(),
            "{prefix}: duplicate legend rgb {:?}",
            entry.rgb
        );
    }
    let mut seen_ids = std::collections::BTreeSet::new();
    for pixel in 0..(sw as usize * sh as usize) {
        let rgb = [
            id_mask[pixel * 4],
            id_mask[pixel * 4 + 1],
            id_mask[pixel * 4 + 2],
        ];
        if rgb == [0, 0, 0] {
            continue;
        }
        let id = legend_by_rgb.get(&rgb).unwrap_or_else(|| {
            panic!("{prefix}: impurity - id_mask rgb {rgb:?} is not an exact legend colour")
        });
        seen_ids.insert(*id);
    }
    assert_eq!(
        seen_ids.len(),
        result.legend.len(),
        "{prefix}: every legend entry must appear in the mask"
    );
    assert!(
        result.legend.len() >= 3,
        "{prefix}: expected at least three visible elements, got {}",
        result.legend.len()
    );
    for entry in &result.legend {
        assert!(!entry.kind.is_empty(), "{prefix}: legend kind must be set");
    }

    // (d) depth range and a real gradient (never flat white / flat black).
    let range = result
        .depth_range_m
        .unwrap_or_else(|| panic!("{prefix}: depth_range_m must be reported"));
    assert!(
        range[0] < range[1],
        "{prefix}: depth range must satisfy near < far: {range:?}"
    );
    let mut gray_min = 255u8;
    let mut gray_max = 0u8;
    for pixel in 0..(sw as usize * sh as usize) {
        if depth[pixel * 4] != 0 {
            gray_min = gray_min.min(depth[pixel * 4]);
            gray_max = gray_max.max(depth[pixel * 4]);
        }
    }
    assert!(
        gray_max > gray_min,
        "{prefix}: depth image must have a gradient, got flat {gray_min}"
    );
    assert!(gray_max >= 200, "{prefix}: nearest depth must be bright");
    assert!(gray_min <= 120, "{prefix}: farthest depth must be dark");
    // Sanity: the shaded channel is neither blank white nor blank black. Flat
    // per-triangle shading legitimately yields few distinct colours, so require
    // real coverage plus at least a handful of distinct shades.
    let mut distinct_shaded = std::collections::BTreeSet::new();
    let mut shaded_ink = 0usize;
    for pixel in 0..(sw as usize * sh as usize) {
        let rgb = [
            shaded[pixel * 4],
            shaded[pixel * 4 + 1],
            shaded[pixel * 4 + 2],
        ];
        if rgb != [255, 255, 255] {
            shaded_ink += 1;
        }
        distinct_shaded.insert(rgb);
    }
    assert!(
        shaded_ink * 100 >= (sw as usize * sh as usize) * 5,
        "{prefix}: shaded channel covers less than 5% of the frame"
    );
    assert!(
        distinct_shaded.len() >= 3,
        "{prefix}: shaded channel has no shading variety"
    );
    // The line channel is a white sheet with dark ink somewhere.
    let mut dark_ink = 0usize;
    for pixel in 0..(sw as usize * sh as usize) {
        if line[pixel * 4] < 64 {
            dark_ink += 1;
        }
    }
    assert!(dark_ink > 200, "{prefix}: line channel has no visible ink");

    PackStats {
        width: sw,
        height: sh,
        overlap_ratio,
        depth_range_m: Some(range),
        depth_gray_min: gray_min,
        depth_gray_max: gray_max,
        legend_count: result.legend.len(),
        files: result.files.clone(),
    }
}

fn summary(prefix: &str, stats: &PackStats) -> Value {
    json!({
        "prefix": prefix,
        "width": stats.width,
        "height": stats.height,
        "mask_overlap_ratio": stats.overlap_ratio,
        "depth_range_m": stats.depth_range_m,
        "depth_gray_min": stats.depth_gray_min,
        "depth_gray_max": stats.depth_gray_max,
        "legend_count": stats.legend_count,
        "files": stats.files,
    })
}

#[test]
fn perspective_and_cutaway_control_packs_are_pixel_aligned_and_pure() {
    let project = governed_building();
    let dir = renders_dir();

    let perspective = ControlPackRequest {
        snapshot_request: snapshot_request(View::Perspective3d {
            eye_m: [16., -14., 11.],
            target_m: [4., 3., 2.0],
            fov_deg: 32.,
            up_m: None,
        }),
        channels: ControlChannel::ALL.to_vec(),
        output_dir: dir.clone(),
        prefix: "perspective_".into(),
    };
    let perspective_result =
        control_pack::render(&project, &perspective).expect("perspective control pack renders");
    let perspective_stats = verify_pack("perspective_", &perspective_result);

    let cutaway = ControlPackRequest {
        snapshot_request: snapshot_request(View::CutawayAxon {
            story: 0,
            cut_offset_m: Some(1.4),
            floor_offset_m: None,
            view_direction: None,
            crop_m: None,
            scale: None,
        }),
        channels: ControlChannel::ALL.to_vec(),
        output_dir: dir.clone(),
        prefix: "cutaway_".into(),
    };
    let cutaway_result =
        control_pack::render(&project, &cutaway).expect("cutaway control pack renders");
    let cutaway_stats = verify_pack("cutaway_", &cutaway_result);

    let report = json!({
        "perspective": summary("perspective_", &perspective_stats),
        "cutaway": summary("cutaway_", &cutaway_stats),
        "perspective_legend": perspective_result.legend,
        "cutaway_legend": cutaway_result.legend,
    });
    std::fs::write(
        repo().join("target/p7-c-acceptance/control_pack_summary.json"),
        serde_json::to_vec_pretty(&report).unwrap(),
    )
    .unwrap();

    println!(
        "perspective overlap={:.6} depth={:?} gray={}..{} legend={}",
        perspective_stats.overlap_ratio,
        perspective_stats.depth_range_m,
        perspective_stats.depth_gray_min,
        perspective_stats.depth_gray_max,
        perspective_stats.legend_count
    );
    println!(
        "cutaway overlap={:.6} depth={:?} gray={}..{} legend={}",
        cutaway_stats.overlap_ratio,
        cutaway_stats.depth_range_m,
        cutaway_stats.depth_gray_min,
        cutaway_stats.depth_gray_max,
        cutaway_stats.legend_count
    );
}

#[test]
fn composite_and_plan_views_return_structured_errors() {
    let project = governed_building();
    let dir = renders_dir();

    let plan = ControlPackRequest {
        snapshot_request: snapshot_request(View::Plan {
            story: 0,
            crop_m: None,
            scale: None,
        }),
        channels: ControlChannel::ALL.to_vec(),
        output_dir: dir.clone(),
        prefix: "rejected_".into(),
    };
    let error = control_pack::render(&project, &plan).expect_err("plan must be rejected");
    assert_eq!(error.code, "UNSUPPORTED_CONTROL_VIEW");
    assert!(error.message.contains("plan"));
    assert!(!dir.join("rejected_shaded.png").exists());

    let review = ControlPackRequest {
        snapshot_request: snapshot_request(View::ArchReview {
            story: 0,
            cut_offset_m: None,
        }),
        channels: vec![ControlChannel::Shaded],
        output_dir: dir,
        prefix: "rejected_".into(),
    };
    let error = control_pack::render(&project, &review).expect_err("arch_review must be rejected");
    assert_eq!(error.code, "UNSUPPORTED_CONTROL_VIEW");
    assert!(error.message.contains("arch_review"));

    // Elevation side enum stays reachable for callers building supported views.
    let _ = ElevationSide::South;
}
