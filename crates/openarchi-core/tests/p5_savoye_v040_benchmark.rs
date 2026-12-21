#![cfg(unix)]
//! Direction 5 / P5-D2: Villa Savoye one-pass architectural semantic benchmark.
//!
//! A single clean host session builds `examples/scripts/villa_savoye_semantic.py`
//! through the real CLI/socket script workflow (build -> prepare -> commit),
//! proves a 0 error / 0 warning Standard audit on the first pass, renders the
//! four multi-dimensional review PNGs, exports read-only IFC, then registers the
//! structural views + A3 publication set (with an engineering schedule), saves
//! and reopens the project (sha256 + element count), exercises undo/redo, and
//! publishes the multi-page A3 vector PDF. Everything lands in
//! `target/acceptance-direction5-v040/`.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    command::ModelCommand,
    model::{ModelAdapter, Project},
    publication::{
        self, Edit, LayoutSource, LayoutViewpointKind, PublicationOptions, TitleBlockMeta,
        UpdateMode,
    },
    schedule::ScheduleDefinition,
    storage,
    viewpoint_projections::{Document3dSpec, ElevationSpec, LookSide, SectionSpec, ViewpointEdit},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn repo() -> PathBuf {
    common::repo_root()
}

fn acceptance() -> PathBuf {
    let dir = repo().join("target/acceptance-direction5-v040");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn write_json(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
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
            panic!("P5-D2 Savoye scenario timed out");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn apply_publication(editor: &mut openarchi_core::editor::Editor, edit: Edit) {
    editor.apply(ModelCommand::Publication { edit }).unwrap();
}

fn apply_viewpoint(editor: &mut openarchi_core::editor::Editor, edit: ViewpointEdit) {
    editor.apply(ModelCommand::ViewpointExt { edit }).unwrap();
}

/// Registers section / elevation / 3D viewpoints, plan views, an engineering
/// schedule and the A3 publisher set on the committed model.
fn register_deliverables(editor: &mut openarchi_core::editor::Editor) -> (u64, Vec<u64>) {
    let pp = openarchi_core::model::Point::new;
    apply_viewpoint(
        editor,
        ViewpointEdit::CreateSection {
            name: "剖面 A-A".into(),
            spec: SectionSpec {
                start: pp(10.75, -3.0),
                end: pp(10.75, 22.0),
                look_side: LookSide::Left,
                depth_m: 2.0,
                z_min_m: 0.0,
                z_max_m: 7.2,
                scale: 100.0,
            },
        },
    );
    apply_viewpoint(
        editor,
        ViewpointEdit::CreateElevation {
            name: "南立面".into(),
            spec: ElevationSpec {
                start: pp(-3.0, -4.0),
                end: pp(24.5, -4.0),
                look_side: LookSide::Left,
                depth_m: 6.0,
                z_min_m: 0.0,
                z_max_m: 7.2,
                scale: 100.0,
            },
        },
    );
    apply_viewpoint(
        editor,
        ViewpointEdit::CreateDocument3d {
            name: "整体轴测".into(),
            spec: Document3dSpec {
                vertical_span_m: 26.0,
                scale: 200.0,
                ..Default::default()
            },
        },
    );
    let vp = editor.project.drawings.viewpoints.clone();
    let section = vp.sections[0].id;
    let elevation = vp.elevations[0].id;
    let doc3d = vp.documents_3d[0].id;

    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "工程量明细".into(),
                kinds: vec![],
                stories: vec![],
            }],
        })
        .unwrap();

    apply_publication(
        editor,
        Edit::CreateView {
            name: "首层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-3.0, -3.0, 24.5, 22.0],
            scale: 150,
        },
    );
    apply_publication(
        editor,
        Edit::CreateView {
            name: "二层平面".into(),
            story: 1,
            worksheet: None,
            crop_m: [-3.0, -3.0, 24.5, 22.0],
            scale: 150,
        },
    );
    let view0 = editor.project.drawings.publication.views[0].id;
    let view1 = editor.project.drawings.publication.views[1].id;
    let sources: Vec<(&str, u64, Option<LayoutSource>)> = vec![
        ("A-101 首层平面图", view0, None),
        ("A-102 二层平面图", view1, None),
        (
            "A-201 剖面图",
            0,
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Section,
                id: section,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        ),
        (
            "A-301 南立面图",
            0,
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Elevation,
                id: elevation,
                marker_id: None,
                crop_m: None,
                scale: 100,
            }),
        ),
        (
            "A-601 三维轴测图",
            0,
            Some(LayoutSource::Viewpoint {
                viewpoint_kind: LayoutViewpointKind::Document3d,
                id: doc3d,
                marker_id: None,
                crop_m: None,
                scale: 200,
            }),
        ),
        (
            "S-001 工程量明细",
            0,
            Some(LayoutSource::Schedule {
                schedule_name: "工程量明细".into(),
                page_index: None,
            }),
        ),
    ];
    for (name, view_id, source) in sources {
        apply_publication(
            editor,
            Edit::CreateLayout {
                name: name.into(),
                view_id,
                update_mode: UpdateMode::Automatic,
                source,
            },
        );
    }
    let layout_ids: Vec<u64> = editor
        .project
        .drawings
        .publication
        .layouts
        .iter()
        .map(|layout| layout.id)
        .collect();
    apply_publication(
        editor,
        Edit::CreateSet {
            name: "萨伏伊 A3 发布集".into(),
            layout_ids: layout_ids.clone(),
        },
    );
    let set_id = editor.project.drawings.publication.sets[0].id;
    (set_id, layout_ids)
}

#[test]
fn villa_savoye_one_pass_semantic_benchmark() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-w5d2-savoye-{}-{}",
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

    // Materialise the orchestration scenario next to the acceptance evidence.
    let scenario = acceptance().join("savoye_scenario.py");
    std::fs::write(&scenario, SAVOYE_SCENARIO).unwrap();
    let stdout = root.join("stdout.txt");
    let stderr = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(&scenario)
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .arg(repo())
        .arg(acceptance())
        .stdout(Stdio::from(std::fs::File::create(&stdout).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(900),
    );
    let out = std::fs::read_to_string(&stdout).unwrap_or_default();
    let err = std::fs::read_to_string(&stderr).unwrap_or_default();
    assert!(
        status.success(),
        "P5-D2 scenario failed\nstdout:\n{out}\nstderr:\n{err}\nroot: {}",
        root.display()
    );
    assert!(out.contains("\"status\": \"passed\""), "{out}\n{err}");

    let result = json_file(&acceptance().join("savoye-v040-result.json"));
    let audit = &result["audit"];
    assert_eq!(audit["status"], "ok", "{audit}");
    assert_eq!(audit["summary"]["error_count"], 0, "{}", audit["findings"]);
    assert_eq!(
        audit["summary"]["warning_count"], 0,
        "{}",
        audit["findings"]
    );
    assert_eq!(audit["findings"].as_array().unwrap().len(), 0);
    let count = result["element_count"].as_u64().unwrap();
    assert!(count >= 80, "expected a full villa, got {count} elements");

    // ---- Inspect the real host project, not just the scenario's claims ----
    let committed = host.document.editor.project.clone();
    assert_eq!(committed.elements.len() as u64, count);
    let names: Vec<&str> = committed.elements.iter().map(|e| e.name.as_str()).collect();
    for required in [
        "ground_slab",
        "floor1_slab",
        "roof_slab",
        "ramp_up",
        "ramp_roof",
        "spiral_stair",
        "sv_core_glass",
        "sv_col0_A_1",
        "l1_south_wall",
        "l1_east_wall",
        "wind_mid",
        "wind_window",
    ] {
        assert!(names.contains(&required), "missing {required}: {names:?}");
    }
    assert_eq!(
        result["open_bay_glazed"], false,
        "east garden bay must be open"
    );
    assert!(result["ids"].get("l1_east_void_3").is_some());
    assert!(result["ids"].get("l1_east_glaze_3").is_none());

    // ---- Register structural views + A3 publication set (single session) ----
    let (set_id, layout_ids) = register_deliverables(&mut host.document.editor);
    assert_eq!(
        layout_ids.len(),
        6,
        "plan x2, section, elevation, 3D, schedule"
    );
    assert_eq!(host.document.editor.project.schedules.len(), 1);

    let final_project = host.document.editor.project.clone();

    // ---- Save / reopen round-trip: identical element count and sha256 ----
    let bytes = storage::JsonAdapter.export(&final_project).unwrap();
    let saved = acceptance().join("savoye-v040.openarchi.json");
    std::fs::write(&saved, &bytes).unwrap();
    let reopened = storage::JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened.elements.len(), final_project.elements.len());
    let reexported = storage::JsonAdapter.export(&reopened).unwrap();
    assert_eq!(
        sha256_hex(&reexported),
        sha256_hex(&bytes),
        "save/reopen must be byte-identical"
    );

    // ---- Undo / redo round-trip of the whole session ----
    let depth = host.document.editor.undo.len();
    assert!(depth >= 2, "expected script + publication transactions");
    for _ in 0..depth {
        host.document.editor.undo();
    }
    assert_eq!(
        host.document.editor.project.elements.len(),
        0,
        "undo to empty"
    );
    for _ in 0..depth {
        host.document.editor.redo();
    }
    let redone = storage::JsonAdapter
        .export(&host.document.editor.project)
        .unwrap();
    assert_eq!(
        sha256_hex(&redone),
        sha256_hex(&bytes),
        "redo must restore the saved project byte-for-byte"
    );

    // ---- Multi-page A3 vector PDF with auto grid dimensions + title block ----
    let options = PublicationOptions {
        auto_grid_dimensions: true,
        title_block: Some(TitleBlockMeta {
            drawing_number: "SV-A3-01".into(),
            date: "2026-12-20".into(),
            revision: Some("v0.4.0".into()),
            project_name: Some("萨伏伊别墅语意重建".into()),
        }),
    };
    let plan = publication::output::prepare_with_options(&final_project, set_id, &options)
        .unwrap_or_else(|error| panic!("prepare publication: {error}"));
    let pdf_bytes = plan
        .pdf()
        .unwrap_or_else(|error| panic!("render pdf: {error}"));
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    let pdf_path = acceptance().join("savoye-v040-set.pdf");
    std::fs::write(&pdf_path, &pdf_bytes).unwrap();
    // Rasterise the first 4 pages for visual acceptance (Poppler optional).
    match Command::new("pdftoppm")
        .args(["-png", "-r", "120", "-f", "1", "-l", "4"])
        .arg(&pdf_path)
        .arg(acceptance().join("savoye-v040-set"))
        .status()
    {
        Ok(status) => assert!(status.success(), "PDF rasterisation failed"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("pdftoppm unavailable; skipping PDF raster acceptance");
        }
        Err(error) => panic!("pdftoppm failed to launch: {error}"),
    }

    // ---- PNG verification of the four review images ----
    for name in [
        "savoye-v040-arch-review.png",
        "savoye-v040-perspective-sw.png",
        "savoye-v040-cutaway-l1.png",
        "savoye-v040-cutaway-l0.png",
    ] {
        let path = acceptance().join(name);
        assert!(path.is_file(), "missing render {name}");
        let image = image::open(&path).unwrap();
        assert!(image.width() >= 900, "{name} too narrow");
        assert!(image.height() >= 500, "{name} too short");
    }

    // ---- Read-only IFC export receipt ----
    let ifc = &result["ifc"];
    assert_eq!(ifc["receipt"]["validation_passed"], true, "{ifc}");
    assert_eq!(
        ifc["receipt"]["warnings"].as_array().unwrap().len(),
        0,
        "IFC warnings must be empty: {ifc}"
    );
    assert!(acceptance().join("savoye-v040.ifc").is_file());

    // ---- Quantitative efficiency ledger ----
    let summary = serde_json::json!({
        "element_count": final_project.elements.len(),
        "layout_pages": layout_ids.len(),
        "pdf_pages": plan.pages().len(),
        "audit_errors": audit["summary"]["error_count"],
        "audit_warnings": audit["summary"]["warning_count"],
        "ifc_types": ifc["receipt"]["type_counts"],
        "saved_sha256": sha256_hex(&bytes),
    });
    write_json(&acceptance().join("savoye-v040-summary.json"), &summary);
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
}

const SAVOYE_SCENARIO: &str = r#""""Villa Savoye P5-D2 one-pass benchmark driver (real CLI/socket host)."""
import json
import subprocess
import sys
import time
from pathlib import Path

CLI, SOCKET, ROOT, REPO, ACCEPT = sys.argv[1:]
ROOT = Path(ROOT)
REPO = Path(REPO)
ACCEPT = Path(ACCEPT)
SOURCE = REPO / 'examples/scripts/villa_savoye_semantic.py'
LAYOUT = []


def invoke(args, ok=True):
    child = subprocess.run([sys.executable, CLI, '--socket', SOCKET, '--timeout', '300',
                            *map(str, args)], text=True, capture_output=True,
                           stdin=subprocess.DEVNULL, timeout=360)
    try:
        value = json.loads(child.stdout)
    except Exception as error:
        raise AssertionError(f'non-JSON CLI output {args}: {child.stdout!r} {child.stderr!r}') from error
    LAYOUT.append({'args': [str(a) for a in args], 'exit': child.returncode})
    if (child.returncode == 0) != ok:
        raise AssertionError(f'CLI exit {child.returncode} for {args}: {value} {child.stderr}')
    return value.get('result', value)


def read(method, params):
    path = ROOT / f'params-{len(LAYOUT)}.json'
    path.write_text(json.dumps(params))
    return invoke(['--params', str(path), 'call', method])


def script(action, *flags):
    return invoke(['script', action, *flags])


target = invoke(['target'])['target']
run_dir = ROOT / 'savoye-run'
t_build = time.perf_counter()
snapshot = ROOT / 'savoye-input.json'
script('snapshot', '--output', str(snapshot))
params = ROOT / 'savoye-parameters.json'
params.write_text(json.dumps({'sill_m': 1.0, 'window_height_m': 1.4}))
built = script('build', '--source', str(SOURCE), '--input', str(snapshot),
               '--parameters', str(params), '--run-dir', str(run_dir))
assert built['model_changed'] is False, built
script('prepare', '--run-dir', str(run_dir))
committed = script('commit', '--run-dir', str(run_dir))
assert committed['status'] == 'committed', committed
build_seconds = round(time.perf_counter() - t_build, 3)
provenance = script('result', '--run-dir', str(run_dir))['provenance']
assert provenance is not None, provenance
ids = {item['key']: item['id'] for item in provenance['outputs']}

context = read('get_context', target)
revision = context['revision']
t_audit = time.perf_counter()
audit = read('audit_model_geometry', {'target': target, 'expected_revision': revision,
                                      'profile': 'standard'})
audit_seconds = round(time.perf_counter() - t_audit, 3)
ACCEPT.joinpath('savoye-v040-audit.json').write_text(json.dumps(audit, ensure_ascii=False, indent=2))
assert audit['status'] == 'ok', audit
assert audit['summary']['error_count'] == 0, audit['findings']
assert audit['summary']['warning_count'] == 0, audit['findings']

render_specs = [
    ('savoye-v040-arch-review.png', {'kind': 'arch_review', 'story': 1}, 'shaded'),
    ('savoye-v040-perspective-sw.png',
     {'kind': 'perspective_3d', 'eye_m': [-9.0, -13.5, 8.0],
      'target_m': [10.75, 9.5, 3.0], 'fov_deg': 52.0}, 'shaded'),
    ('savoye-v040-cutaway-l1.png',
     {'kind': 'cutaway_axon', 'story': 1, 'cut_offset_m': 1.2}, 'shaded'),
    ('savoye-v040-cutaway-l0.png',
     {'kind': 'cutaway_axon', 'story': 0, 'cut_offset_m': 1.2}, 'shaded'),
]
rendered = []
for name, view, style in render_specs:
    out = ACCEPT / name
    if out.exists():
        out.unlink()
    t_render = time.perf_counter()
    value = read('render_view_snapshot', {'target': target, 'expected_revision': revision,
                                          'view': view, 'output_path': str(out),
                                          'max_width': 1500, 'render_style': style})
    assert value['status'] == 'rendered', (name, value)
    assert out.is_file(), (name, value)
    rendered.append({'name': name, 'view': view, 'width': value['width'],
                     'height': value['height'],
                     'seconds': round(time.perf_counter() - t_render, 3)})

export_dir = ACCEPT
ifc = read('export_ifc', {'target': target, 'expected_revision': revision,
                          'output_path': str(export_dir), 'file_name': 'savoye-v040.ifc',
                          'include_geometry': True})
assert ifc['receipt']['validation_passed'] is True, ifc
assert ifc['receipt']['warnings'] == [], ifc

assert 'l1_east_void_3' in ids, sorted(ids)
assert 'l1_east_glaze_3' not in ids, 'the north-east garden bay must stay unglazed'
east_open = ids.get('l1_east_void_3')
result = {
    'status': 'passed',
    'target': target,
    'revision': revision,
    'element_count': len(provenance['outputs']),
    'ids': ids,
    'audit': audit,
    'renders': rendered,
    'ifc': {'receipt': ifc['receipt'], 'validation': ifc['validation']},
    'open_bay_glazed': 'l1_east_glaze_3' in ids,
    'east_open_void_id': east_open,
    'timing': {'build_seconds': build_seconds, 'audit_seconds': audit_seconds,
               'renders': {r['name']: r['seconds'] for r in rendered}},
}
ACCEPT.joinpath('savoye-v040-result.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'passed', 'count': len(ids), 'revision': revision}))
"#;
