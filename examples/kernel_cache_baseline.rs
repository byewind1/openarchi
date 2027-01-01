//! Headless timing of production consumers, not GPU frames or an alternative model.
use atelier_bim::{
    column::ColumnSection,
    command::ModelCommand,
    derivation_cache::{DerivationCache, GeometrySource, NominalMeasure},
    editor::Editor,
    geometry::{self, Camera, ModelViewFilter},
    geometry_validation::validate_cached,
    model::{ArcSegment, Material, OpeningKind, Point, Project, Shape, SlabContour},
    render::{CpuSceneCache, SceneView},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{hint::black_box, time::Instant};

fn fixture(count: usize, mixed: bool) -> Project {
    let mut p = Project::default();
    for i in 0..count {
        let x = (i / 8 % 100) as f64 * 12.;
        let y = (i / 800) as f64 * 12.;
        let q = |a, b| Point::new(x + a, y + b);
        let shape = match if mixed { i % 8 } else { 0 } {
            0 => Shape::Wall {
                start: q(0., 0.),
                end: q(4., 0.),
                thickness: 0.3,
                height: 3.,
            },
            1 => Shape::Opening {
                host_wall: i as u64,
                kind: OpeningKind::Window,
                width: 1.,
                height: 1.,
                sill: 1.,
                offset: 2.,
            },
            2 => Shape::Slab {
                min: q(0., 1.),
                max: q(4., 5.),
                thickness: 0.3,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
            3 => Shape::Column {
                center: q(5., 2.),
                section: ColumnSection::Circular { diameter: 0.4 },
                height: 3.,
                bottom_offset: 0.,
                axis_rotation: 0.,
                inclination: Some(atelier_bim::column_inclination::ColumnInclination {
                    slant_degrees: 75.,
                    direction_degrees: 30.,
                }),
                plan: Default::default(),
            },
            4 => Shape::Beam {
                start: q(0., 6.),
                end: q(4., 6.),
                width: 0.3,
                height: 0.5,
                top_offset: 3.,
                slant_angle: if i % 16 == 4 { 20. } else { 0. },
                arc: None,
            },
            5 => Shape::Roof {
                spec: atelier_bim::roof::RoofSpec {
                    contour: None,
                    pivot_start: q(0., 1.),
                    pivot_end: q(4., 1.),
                    rise_left: true,
                    min: q(0., 1.),
                    max: q(4., 5.),
                    pitch: 25.,
                    thickness: 0.2,
                    pivot_offset: 3.,
                },
            },
            6 => Shape::Stair {
                spec: atelier_bim::stairs::StairSpec {
                    start: q(6., 0.),
                    end: q(10.8, 0.),
                    ..Default::default()
                },
            },
            _ => Shape::Polyline {
                points: vec![q(0., 8.), q(2., 8.)],
                arcs: vec![Some(ArcSegment {
                    radius: 1.,
                    clockwise: false,
                    large_arc: false,
                })],
            },
        };
        let id = p.add(0, Material::Concrete, shape);
        if !mixed {
            // A sparse grid of short connected pairs, not eight overlapping walls.
            let x = (i / 2 % 200) as f64 * 8.;
            let y = (i / 400) as f64 * 8.;
            p.elements.last_mut().unwrap().shape = if i % 2 == 0 {
                Shape::Wall {
                    start: Point::new(x, y),
                    end: Point::new(x + 3., y),
                    thickness: 0.3,
                    height: 3.,
                }
            } else {
                Shape::Wall {
                    start: Point::new(x + 3., y),
                    end: Point::new(x + 3., y + 3.),
                    thickness: 0.3,
                    height: 3.,
                }
            };
        } else if i % 8 == 2 {
            // Every mixed slab has a real hole.
            p.elements.last_mut().unwrap().slab_contour = Some(SlabContour {
                points: vec![q(0., 1.), q(4., 1.), q(4., 5.), q(0., 5.)],
                holes: vec![SlabContour {
                    points: vec![q(1., 2.), q(2., 2.), q(2., 3.), q(1., 3.)],
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
        assert_eq!(id, i as u64 + 1);
    }
    p
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes.as_ref()))
}
fn milliseconds(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.
}
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let count = args[1].parse::<usize>().unwrap();
    let kind = &args[2];
    let mode = &args[3];
    assert!([1000, 10000, 50000].contains(&count));
    assert!(["walls", "mixed"].contains(&kind.as_str()));
    assert!(["cold", "warm", "disabled"].contains(&mode.as_str()));
    let project = fixture(count, kind == "mixed");
    let ids: Vec<_> = project.elements.iter().map(|e| e.id).collect();
    let mut cache = DerivationCache::default();
    let mut scene_cache = CpuSceneCache::default();
    cache.set_enabled(mode != "disabled");
    scene_cache.set_enabled(mode != "disabled");
    let view = SceneView {
        selected: &[],
        hovered: None,
        story: None,
        marquee: None,
        outside_marquee: false,
        selection_only: false,
    };
    let camera = Camera {
        target: glam::DVec3::new(1.5, 0., 1.5),
        ..Default::default()
    };
    let filter = ModelViewFilter {
        story: None,
        selected: &[],
        marquee: None,
        outside_marquee: false,
        selection_only: false,
    };
    if mode == "warm" {
        let mut read = cache.read(&project, 0, 1).unwrap();
        black_box(read.batch(&ids, Some(0)));
        black_box(scene_cache.prepare(&project, view, &mut read));
    }
    let mut measurements = Vec::<Value>::new();
    for phase in [
        "scene_cpu",
        "plan_batch_and_perimeter",
        "pick",
        "full_input_and_source_validation",
    ] {
        if mode == "cold" {
            cache.clear();
            scene_cache = Default::default();
        }
        let start = Instant::now();
        let output = if phase == "full_input_and_source_validation" {
            let report = validate_cached(&project, &mut cache, 0, 1);
            assert!(report.first_error().is_none(), "{:?}", report.diagnostics);
            json!({"inspected": report.inspected_elements, "diagnostics": report.diagnostics})
        } else {
            let mut read = cache.read(&project, 0, 1).unwrap();
            match phase {
                "scene_cpu" => {
                    let scene = scene_cache.prepare(&project, view, &mut read);
                    assert!(scene.diagnostics.is_empty(), "{:?}", scene.diagnostics);
                    // Hashing is checked evidence, timed separately from CPU preparation.
                    let elapsed_ms = milliseconds(start);
                    let output = json!({"digest": digest(scene.content_fingerprint()),
                        "triangles": scene.triangle_count(), "lines": scene.line_count()});
                    measurements.push(json!({"phase": phase, "ms": elapsed_ms,
                        "output": output, "cache": read.stats(), "scene": scene_cache.stats()}));
                    continue;
                }
                "pick" => {
                    json!({"hit": camera.pick_in_view_cached(&mut read, [0., 0.], 1., filter).unwrap()})
                }
                _ => {
                    let batch = read.batch(&ids, Some(0));
                    let mut hash = Sha256::new();
                    let mut polygons = Vec::new();
                    let mut nominal = 0.;
                    let mut material_volume = 0.;
                    let mut void_volume = 0.;
                    for id in &ids {
                        let handle = batch.source(*id).unwrap();
                        let outline = batch.plan_outline(*id).unwrap();
                        hash.update(serde_json::to_vec(&outline).unwrap());
                        if matches!(handle.source.as_ref(), GeometrySource::Wall(_)) {
                            polygons.push(outline);
                        }
                        match handle.source.nominal_measure() {
                            NominalMeasure::AreaM2(n) | NominalMeasure::LengthM(n) => nominal += n,
                        }
                        material_volume += handle.source.material_volume_m3().unwrap_or(0.);
                        void_volume += handle.source.void_volume_m3().unwrap_or(0.);
                    }
                    let perimeter = geometry::wall_polygon_outline_segments_by_wall(&polygons);
                    hash.update(serde_json::to_vec(&perimeter).unwrap());
                    json!({"digest": format!("{:x}", hash.finalize()), "nominal_mixed_units": nominal,
                        "material_volume_m3": material_volume, "void_volume_m3": void_volume,
                        "wall_segments": perimeter.len()})
                }
            }
        };
        measurements.push(json!({"phase": phase, "ms": milliseconds(start), "output": output, "cache": cache.stats()}));
    }
    // The real command path keeps complete input validation in every mode.
    drop(scene_cache);
    drop(cache);
    let mut editor = Editor::new(project);
    editor.set_source_cache_enabled(mode != "disabled");
    if mode == "warm" {
        black_box(editor.geometry_batch(&ids, None).unwrap());
    }
    let start = Instant::now();
    editor
        .apply(ModelCommand::MoveElements {
            ids: vec![1],
            offset: Point::new(0.1, 0.),
        })
        .unwrap();
    let apply_ms = milliseconds(start);
    let start = Instant::now();
    editor.undo();
    let undo_ms = milliseconds(start);
    let start = Instant::now();
    editor.redo();
    let redo_ms = milliseconds(start);
    measurements.push(json!({"phase": "real_move_undo_redo", "apply_ms": apply_ms,
        "undo_ms": undo_ms, "redo_ms": redo_ms, "revision": editor.revision,
        "elements": editor.project.elements.len(), "undo_records": editor.undo.len()}));
    println!(
        "{}",
        json!({"count": count, "kind": kind, "mode": mode,
        "profile": "dev opt-level1 dependency2", "measurements": measurements})
    );
}
