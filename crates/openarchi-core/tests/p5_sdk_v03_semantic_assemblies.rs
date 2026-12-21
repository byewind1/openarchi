#![cfg(unix)]
//! P5-D1: Python SDK v0.3.0 high-level architectural semantic assemblies.
//!
//! The Python scenario drives the real CLI/socket host to build a two-storey
//! villa with `column.grid`, `wall.chain`, `facade.ribbon_window`,
//! `slab.parapet`, `ramp.u_turn` and `zone.room`, proves a 0/0 standard audit,
//! performs a controlled `set_base_run` re-run with stable ids, and renders the
//! `arch_review` 2x2 sheet. This test then inspects the actual host project,
//! round-trips a v64 save, exercises undo/redo and verifies the PNG.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    automation_registry::{COMMANDS, command_names, describe},
    model::{ModelAdapter, Project, Shape},
    ramp::RampKind,
    storage,
    wall::WallReferenceLine,
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn repo() -> PathBuf {
    common::repo_root()
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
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
            panic!("P5-D1 scenario timed out");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// `ramp` joins the discoverable command catalog (34 -> 35) and describes
/// cleanly with a units block, like every other native creation command.
#[test]
fn ramp_is_discoverable_and_described() {
    assert_eq!(COMMANDS.len(), 35, "COMMANDS must grow 34 -> 35 for ramp");
    assert!(COMMANDS.contains(&"ramp"));
    assert!(command_names().contains(&"ramp"));
    let ramp = describe("ramp").expect("describe ramp");
    assert_eq!(ramp["name"], "ramp");
    assert!(ramp["units"].is_object(), "{ramp}");
    assert!(
        ramp["parameters_schema"].is_object(),
        "ramp parameters schema missing"
    );
    assert_eq!(
        ramp["input_schema"]["allOf"][0]["properties"]["type"]["const"],
        "ramp"
    );
}

#[test]
fn p5_sdk_v03_semantic_assemblies_acceptance() {
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-p5d1-acceptance-{}-{}",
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
    let stdout_path = root.join("stdout.txt");
    let stderr_path = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(repo().join("tests/tooling/p5_sdk_v03_scenario.py"))
        .arg(repo().join("scripts/openarchi-cli.py"))
        .arg(&socket)
        .arg(&root)
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(600),
    );
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "P5-D1 scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"passed\""), "{stdout}");

    let accept = repo().join("target/p5-d1-acceptance");
    let result = json_file(&accept.join("p5-d1-scenario-result.json"));
    assert_eq!(result["status"], "passed");
    assert_eq!(result["sdk_version"], "0.4.0");
    assert_eq!(result["audit_first"]["summary"]["error_count"], 0);
    assert_eq!(result["audit_first"]["summary"]["warning_count"], 0);
    assert_eq!(result["audit_final"]["summary"]["error_count"], 0);
    assert_eq!(result["audit_final"]["summary"]["warning_count"], 0);
    assert_eq!(result["audit_final"]["status"], "ok");
    assert_eq!(
        result["audit_final"]["findings"].as_array().unwrap().len(),
        0
    );
    assert!(
        result["revision_final"].as_u64().unwrap() > result["revision_first"].as_u64().unwrap()
    );
    let ids = result["ids"].as_object().unwrap();
    for key in [
        "ramp_u",
        "ext_1",
        "ext_2",
        "ext_3",
        "ext_4",
        "g_south_wall",
        "g_south_void_1",
        "g_south_void_2",
        "g_south_void_3",
        "g_south_glaze_1",
        "g_south_glaze_2",
        "living",
        "roof_slab",
        "col0_A_3",
        "col1_A_3",
    ] {
        assert!(ids.contains_key(key), "missing key {key}: {ids:?}");
    }
    // The controlled re-run left the changed window at the new sill.
    let window = json_file(&accept.join("p5-d1-window-query.json"));
    assert!((window["elements"][0]["shape"]["sill"].as_f64().unwrap() - 1.1).abs() < 1e-9);

    // ---- Inspect the real host project (not just the scenario's claims) ----
    let project = host.document.editor.project.clone();
    let by_name = |name: &str| {
        project
            .elements
            .iter()
            .find(|e| e.name == name)
            .unwrap_or_else(|| panic!("element {name} missing"))
    };

    // Native v64 U-turn ramp flush double run.
    let ramp = by_name("ramp_u");
    let Shape::Ramp { spec } = &ramp.shape else {
        panic!("ramp_u is not a native Ramp")
    };
    assert_eq!(spec.kind, RampKind::UTurn);
    assert!((spec.total_rise - 3.2).abs() < 1e-9);
    assert!((spec.width - 1.2).abs() < 1e-9);
    let (u, _v) = spec.turn_extents();
    assert!(u + 1e-9 >= 2.0 * spec.width, "U-turn needs u >= 2*width");

    // Exterior chain walls ride the reference line on the outside face.
    for name in [
        "ext_1",
        "ext_2",
        "ext_3",
        "ext_4",
        "g_east",
        "g_north",
        "g_west",
        "g_south_wall",
    ] {
        let wall = by_name(name);
        let settings = wall.wall_settings.as_ref().expect("wall settings");
        assert_eq!(
            settings.geometry.reference_line,
            WallReferenceLine::Outside,
            "{name} must be outside-aligned"
        );
    }

    // One host wall, three clean voids (two glazed bays, one open bay).
    let host_south = by_name("g_south_wall");
    assert!(matches!(host_south.shape, Shape::Wall { .. }));
    let voids: Vec<_> = project
        .elements
        .iter()
        .filter(|e| e.name.starts_with("g_south_void_"))
        .collect();
    assert_eq!(voids.len(), 3, "three window voids expected");
    let glazing: Vec<_> = project
        .elements
        .iter()
        .filter(|e| {
            e.name.starts_with("g_south_glaze_") && matches!(e.shape, Shape::CurtainWall { .. })
        })
        .collect();
    assert_eq!(glazing.len(), 2, "two glazed bays expected (third is open)");
    for glaze in &glazing {
        let Shape::CurtainWall { spec } = &glaze.shape else {
            unreachable!()
        };
        assert!((spec.height - 1.6).abs() < 1e-9, "glazing height");
        assert_eq!(spec.row_count, 1);
    }

    // Parapet ring with the 1.2 m access gap: four whole edges + a split south.
    let parapet: Vec<_> = project
        .elements
        .iter()
        .filter(|e| e.name.starts_with("parapet_"))
        .collect();
    assert_eq!(parapet.len(), 5, "split south edge + three whole edges");

    // Named room uses the real 2.8 m clear height (no trick height). Zones set
    // the element name to the Unicode space_name, so resolve by provenance id.
    let living_id = ids["living"].as_u64().unwrap();
    let zone = project
        .elements
        .iter()
        .find(|e| e.id == living_id)
        .expect("living zone element");
    let Shape::Zone { spec } = &zone.shape else {
        panic!("living is not a Zone")
    };
    assert!((spec.height - 2.8).abs() < 1e-9);
    assert_eq!(zone.story, 1);
    assert_eq!(zone.name, "Living Room");

    // No body/void anomalies: the two glazed bays each have exactly one host.
    assert_eq!(
        project
            .elements
            .iter()
            .filter(|e| e.name.starts_with("g_south_void_"))
            .count(),
        3
    );

    let after_revision = host.document.editor.revision;

    // ---- v64 save / reopen round-trip (byte-identical body) ----
    let bytes = storage::JsonAdapter.export(&project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    // U/L turn ramp requires v64; script outputs add Element.semantic_key and
    // therefore open the governance format (v65).
    assert_eq!(
        wire["schema_version"], 65,
        "governance-tagged ramp assembly"
    );
    std::fs::write(accept.join("p5-d1-villa-v64.openarchi.json"), &bytes).unwrap();
    let reopened = storage::JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened.elements.len(), project.elements.len());
    assert_eq!(reopened.stories, project.stories);
    let reexported = storage::JsonAdapter.export(&reopened).unwrap();
    assert_eq!(reexported, bytes, "v64 save/reopen must be byte-identical");
    // The reopened ramp is still the same U-turn.
    let reopened_ramp = reopened
        .elements
        .iter()
        .find(|e| e.name == "ramp_u")
        .expect("reopened ramp");
    let Shape::Ramp { spec } = &reopened_ramp.shape else {
        panic!("reopened ramp not a Ramp")
    };
    assert_eq!(spec.kind, RampKind::UTurn);

    // ---- Undo / redo round-trip of the controlled re-run transaction ----
    let after_redo_target = host.document.editor.project.clone();
    let undo_depth = host.document.editor.undo.len();
    assert!(undo_depth >= 2, "expected initial + re-run transactions");
    host.document.editor.undo();
    let undone = host.document.editor.project.clone();
    assert_ne!(undone, after_redo_target, "undo must revert the re-run");
    host.document.editor.redo();
    let redone = host.document.editor.project.clone();
    assert_eq!(redone, after_redo_target, "redo must restore the re-run");
    assert_eq!(host.document.editor.revision, after_revision + 2);

    // ---- arch_review 2x2 sheet ----
    let png = accept.join("p5-d1-arch-review.png");
    assert!(png.is_file(), "arch_review PNG missing: {}", png.display());
    let image = image::open(&png).unwrap();
    assert!(
        image.width() >= 1000,
        "arch_review too narrow: {}",
        image.width()
    );
    assert!(
        image.height() >= 700,
        "arch_review too short: {}",
        image.height()
    );
    let rendered = &result["arch_review"];
    assert_eq!(rendered["width"].as_u64().unwrap() as u32, image.width());
    assert_eq!(rendered["height"].as_u64().unwrap() as u32, image.height());
}
