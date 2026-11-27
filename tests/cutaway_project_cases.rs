//! Opt-in read-only project verification. Private inputs stay outside the repo.
use atelier_bim::{
    cutaway::{CutawayDocument, CutawayEdit},
    editor::Editor,
    geometry::ModelViewFilter,
    render::{CpuSceneCache, SceneView, prepare_scene_with_cutaway},
};
use glam::DVec3;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, time::Instant};

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn view() -> SceneView<'static> {
    SceneView {
        selected: &[],
        hovered: None,
        story: None,
        marquee: None,
        outside_marquee: false,
        selection_only: false,
    }
}
fn read_case(label: &str, path: &Path) -> Value {
    let begin = Instant::now();
    let bytes = std::fs::read(path).unwrap();
    let input_sha = digest(&bytes);
    let editor = Editor::from_stored_document(path).unwrap();
    let load_ms = begin.elapsed().as_secs_f64() * 1000.;
    let project = &editor.project;
    let model_sha = digest(&serde_json::to_vec(project).unwrap());
    let revision = editor.revision;
    let dirty = editor.dirty();
    let mut initial = project.plan_options.cutaway.clone();
    initial.enabled = false;
    let started = Instant::now();
    let scene = editor
        .with_geometry_read(|read| {
            prepare_scene_with_cutaway(project, view(), Some(read), Some(&initial))
        })
        .unwrap();
    let baseline_ms = started.elapsed().as_secs_f64() * 1000.;
    let bounds = scene
        .framing_points()
        .fold(None, |bounds, point| {
            Some(bounds.map_or([point, point], |[lo, hi]: [DVec3; 2]| {
                [lo.min(point), hi.max(point)]
            }))
        })
        .expect("Project must have visible model geometry");
    let center = (bounds[0] + bounds[1]) * 0.5;
    let normals = [
        ("horizontal", vec![DVec3::Z]),
        ("vertical", vec![DVec3::X]),
        ("oblique", vec![DVec3::new(1., 0.3, 0.7).normalize()]),
        (
            "two_planes",
            vec![DVec3::Z, DVec3::new(1., 0.3, 0.2).normalize()],
        ),
    ];
    let filter = ModelViewFilter::default();
    let mut scenarios = Vec::new();
    for (name, normals) in normals {
        let mut cut = CutawayDocument::default();
        cut.enabled = true;
        for normal in normals {
            cut = CutawayEdit::AddPlane {
                normal: normal.to_array(),
                offset_m: normal.dot(center),
            }
            .apply(&cut)
            .unwrap();
        }
        let started = Instant::now();
        let mut source_errors = Vec::new();
        let mut input_triangles = 0;
        let mut output_triangles = 0;
        let mut clipped_elements = 0;
        let mut violations = 0;
        let query_stats = editor
            .with_geometry_read(|read| {
                for e in &project.elements {
                    if !filter.includes(project, e) {
                        continue;
                    }
                    let result = read.source(e.id).and_then(|handle| {
                        let mesh = handle.source.view_surface_mesh(None, None)?;
                        input_triangles += mesh.triangles.len();
                        let out = read.cutaway_mesh(e.id, None, None, cut.active_planes())?;
                        let repeated = read.cutaway_mesh(e.id, None, None, cut.active_planes())?;
                        assert!(std::sync::Arc::ptr_eq(&out, &repeated));
                        if !mesh.triangles.is_empty() {
                            clipped_elements += 1;
                        }
                        output_triangles += out.triangles.len();
                        for triangle in &out.triangles {
                            for &p in &triangle.points {
                                if !p.is_finite()
                                    || cut.active_planes().iter().any(|plane| {
                                        DVec3::from_array(plane.normal).dot(p) - plane.offset_m
                                            > 1e-6
                                    })
                                {
                                    violations += 1;
                                }
                            }
                        }
                        Ok(())
                    });
                    if let Err(error) = result {
                        source_errors
                            .push(json!({"element_id":e.id,"shape":e.name,"diagnostic":error}));
                    }
                }
                read.stats().clone()
            })
            .unwrap();
        let mesh_ms = started.elapsed().as_secs_f64() * 1000.;
        let started = Instant::now();
        let displayed = editor
            .with_geometry_read(|read| {
                prepare_scene_with_cutaway(project, view(), Some(read), Some(&cut))
            })
            .unwrap();
        let render_ms = started.elapsed().as_secs_f64() * 1000.;
        let render_violations = displayed
            .framing_points()
            .filter(|&p| {
                cut.active_planes()
                    .iter()
                    .any(|plane| DVec3::from_array(plane.normal).dot(p) - plane.offset_m > 1e-6)
            })
            .count();
        let mut cache = CpuSceneCache::default();
        let fingerprints = editor
            .with_geometry_read(|read| {
                let first = cache
                    .prepare_with_cutaway(project, view(), read, Some(&cut))
                    .content_fingerprint();
                let second = cache
                    .prepare_with_cutaway(project, view(), read, Some(&cut))
                    .content_fingerprint();
                [first, second]
            })
            .unwrap();
        let stats = cache.stats();
        scenarios.push(json!({"scenario":name,"planes":cut.planes,"clipped_elements":clipped_elements,"input_triangles":input_triangles,
            "output_triangles":output_triangles,"mesh_errors":source_errors,"mesh_error_count":source_errors.len(),"mesh_ms":mesh_ms,"query_cache_stats":query_stats,
            "render_triangles":displayed.triangle_count(),"render_lines":displayed.line_count(),"render_diagnostics":displayed.diagnostics,
            "render_error_count":displayed.diagnostics.len(),"render_ms":render_ms,"halfspace_violations":violations,
            "render_halfspace_violations":render_violations,"cache_equal":fingerprints[0]==fingerprints[1],"cache_stats":stats}));
    }
    // Cancelling is precisely discarding the derived settings; source is untouched.
    let restored = editor
        .with_geometry_read(|read| {
            prepare_scene_with_cutaway(project, view(), Some(read), Some(&initial))
        })
        .unwrap();
    let unchanged = digest(&std::fs::read(path).unwrap()) == input_sha
        && digest(&serde_json::to_vec(&editor.project).unwrap()) == model_sha
        && editor.revision == revision
        && editor.dirty() == dirty
        && editor.undo.is_empty();
    let restored_equal = restored.content_fingerprint() == scene.content_fingerprint();
    let passed = scene.diagnostics.is_empty()
        && unchanged
        && restored_equal
        && scenarios.iter().all(|s| {
            s["mesh_error_count"] == 0
                && s["render_error_count"] == 0
                && s["halfspace_violations"] == 0
                && s["render_halfspace_violations"] == 0
                && s["cache_equal"] == true
                && s["cache_stats"]["builds"] == 1
                && s["cache_stats"]["hits"] == 1
        });
    json!({"case":label,"status":if passed {"pass"} else {"fail"},"input_path":path,"input_sha256":input_sha,
        "elements":project.elements.len(),"document_id":editor.project_identity(),"load_ms":load_ms,
        "bounds_m":bounds.map(|p|p.to_array()),"baseline_ms":baseline_ms,"baseline_triangles":scene.triangle_count(),
        "baseline_lines":scene.line_count(),"baseline_diagnostics":scene.diagnostics,"scenarios":scenarios,
        "source_file_and_project_unchanged":unchanged,"cancel_restores_baseline_scene":restored_equal,
        "total_ms":begin.elapsed().as_secs_f64()*1000.,"classification":"read-only CPU geometry/render/query service; no native GPU, desktop input, recovery write or product approval claim"})
}

#[test]
#[ignore = "requires explicit private project paths and a private evidence directory"]
fn cutaway_latest_private_project_cases_read_only() {
    let variables = [
        ("gankao", "OPENARCHI_CUTAWAY_GANKAO_PROJECT"),
        ("nanting", "OPENARCHI_CUTAWAY_NANTING_PROJECT"),
    ];
    let output = std::env::var_os("OPENARCHI_CUTAWAY_CASE_OUTPUT");
    let mut results = Vec::new();
    for (label, variable) in variables {
        if let Some(path) = std::env::var_os(variable) {
            results.push(read_case(label, Path::new(&path)));
        } else {
            results.push(json!({"case":label,"status":"skipped","reason":format!("{variable} is not supplied; no actual-project verification was run")}));
        }
    }
    let passed = results.iter().all(|r| r["status"] == "pass");
    if let Some(directory) = output {
        let directory = Path::new(&directory);
        std::fs::create_dir_all(directory).unwrap();
        let path = directory.join(format!(
            "后台项目检查-{}.json",
            atelier_bim::storage::new_document_identity()
        ));
        std::fs::write(
            &path,
            serde_json::to_vec_pretty(
                &json!({"status":if passed {"pass"} else {"incomplete_or_failed"},"cases":results}),
            )
            .unwrap(),
        )
        .unwrap();
        println!("Private evidence: {}", path.display());
    }
    for result in &results {
        println!("{}: {}", result["case"], result["status"]);
    }
    assert!(
        passed,
        "Both explicit latest project inputs must be supplied and pass; skipped inputs do not count as actual-case verification"
    );
}
