//! P2 acceptance: native HSF `proposal.gsm.place` chain, L/U turn stairs,
//! Ramp clipping paths and the upgraded `look` view snapshots (perspective,
//! hard-shadow map, 2x2 sheet, crop zoom).
//!
//! The real OpenBrep sample is read-only and optional: point
//! `OPENARCHI_OPENBREP_HSF` at a local HSF object directory to exercise it;
//! when absent a synthetic HSF object is written into a temp directory, so CI
//! stays green without external folders.

mod common;
use openarchi_core::{
    automation::ReadService,
    automation_change::{ChangeService, Commit},
    automation_registry::NativeBatch,
    derivation_cache::DerivationCache,
    derived_geometry::inspect_closed_surface,
    editor::Editor,
    geometry::{Camera, ModelViewFilter},
    model::{ModelAdapter, Point, Project, Shape},
    ramp::RampSpec,
    stairs::{StairKind, StairSpec, generate as generate_stair},
    storage::{self, JsonAdapter},
    view_snapshot::{self, ElevationSide, RenderStyle, Request, SheetCell, View},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    common::repo_root()
}

fn acceptance_dir() -> PathBuf {
    let dir = manifest_dir().join("target/p2-acceptance");
    std::fs::create_dir_all(&dir).expect("create P2 acceptance directory");
    dir
}

fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "oa-p2-{tag}-{}-{}",
        std::process::id(),
        &storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    dir
}

// ---------------------------------------------------------------------------
// Native HSF fixtures
// ---------------------------------------------------------------------------

fn real_openbrep_sample() -> PathBuf {
    std::env::var_os("OPENARCHI_OPENBREP_HSF")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/path/to/openbrep/hsf/旋转楼梯"))
}

fn write_bom(path: &Path, text: &str) {
    let mut content = String::from("\u{feff}");
    content.push_str(text);
    std::fs::write(path, content).expect("write HSF fixture");
}

fn synthetic_hsf_object(where_to: &Path) -> PathBuf {
    let dir = where_to.join("旋转楼梯");
    std::fs::create_dir_all(dir.join("scripts")).expect("create synthetic HSF scripts");
    write_bom(
        &dir.join("paramlist.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ParamSection>
  <ParamSectHeader><AutoHotspots>false</AutoHotspots></ParamSectHeader>
  <Parameters SectVersion="27" SectionFlags="0" SubIdent="0">
    <Length Name="A"><Description><![CDATA["Overall width"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="B"><Description><![CDATA["Overall depth"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="diameter"><Description><![CDATA["Stair diameter"]]></Description><Value>2.0</Value></Length>
    <Length Name="height"><Description><![CDATA["Total height"]]></Description><Value>3.0</Value></Length>
    <Integer Name="num_steps"><Description><![CDATA["Wedge tread count"]]></Description><Value>6</Value></Integer>
    <Angle Name="total_rotation"><Description><![CDATA["Wrap angle"]]></Description><Value>360</Value></Angle>
    <RealNum Name="ratio"><Description><![CDATA["Scale ratio"]]></Description><Value>1.0</Value></RealNum>
    <Boolean Name="show_top"><Description><![CDATA["Show top tread"]]></Description><Value>1</Value></Boolean>
    <String Name="label"><Description><![CDATA["Display label"]]></Description><Value>"测试梯"</Value></String>
    <Material Name="mat_override"><Description><![CDATA["Explicit override material"]]></Description><Value>0</Value></Material>
  </Parameters>
</ParamSection>"#,
    );
    write_bom(
        &dir.join("scripts/1d.gdl"),
        "A = diameter\nB = diameter\nradius_pole = 0.10\nIF num_steps < 2 THEN num_steps = 2\nIF diameter < 0.6 THEN diameter = 0.6\n",
    );
    write_bom(
        &dir.join("scripts/3d.gdl"),
        r#"DEFINE MATERIAL "synth_wood" 2, 0.52, 0.30, 0.12
DEFINE MATERIAL "synth_metal" 2, 0.28, 0.36, 0.42
ADD A / 2, B / 2, 0
MATERIAL "synth_metal"
CYLIND height, radius_pole
MATERIAL "synth_wood"
FOR i = 0 TO num_steps - 1
    ADDZ i * height / num_steps
    ROTZ i * total_rotation / num_steps
    BLOCK diameter * 0.5, 0.12, 0.03
    DEL 2
NEXT i
_path_pts = 4
_sec_pts = 8
FOR i = 0 TO 3
    PUT COS(i * 90) * diameter * 0.5, SIN(i * 90) * diameter * 0.5, height * i / 3
NEXT i
FOR k = 0 TO 7
    PUT COS(k * 45) * 0.02, SIN(k * 45) * 0.02
NEXT k
TUBE_ _path_pts, _sec_pts, 127, GET(_path_pts * 3 + _sec_pts * 2)
END"#,
    );
    write_bom(&dir.join("scripts/2d.gdl"), "PROJECT2 3, 270, 2\n");
    write_bom(
        &dir.join("scripts/vl.gdl"),
        "VALUES \"height\" RANGE [1.0, 8.0]\n",
    );
    dir
}

/// Returns (library path, object name, is_external, temp root to clean).
fn hsf_fixture() -> (PathBuf, String, bool, Option<PathBuf>) {
    let real = real_openbrep_sample();
    if real.is_dir() {
        return (real, "旋转楼梯".into(), true, None);
    }
    let root = temp_dir("hsf");
    let object = synthetic_hsf_object(&root);
    (object, "旋转楼梯".into(), true, Some(root))
}

fn tree_hashes(dir: &Path) -> Vec<(String, u64, [u8; 32])> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(path) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = std::fs::read(&p) {
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&Sha256::digest(&bytes));
                out.push((
                    p.strip_prefix(dir).unwrap().to_string_lossy().into_owned(),
                    bytes.len() as u64,
                    hash,
                ));
            }
        }
    }
    out.sort();
    out
}

fn gsm_geometry(
    library_path: &Path,
    object_name: &str,
    x: f64,
    y: f64,
    parameters: Value,
) -> Value {
    json!({
        "type": "gsm_object",
        "instance": {
            "library_path": library_path.to_string_lossy(),
            "object_name": object_name,
            "parameters": parameters,
            "position": {"x": x, "y": y},
            "rotation_degrees": 0.0,
            "bottom_offset": 0.0
        }
    })
}

fn script_source_text() -> &'static str {
    "def build(ctx, p):\n    p.gsm.place(key='spiral', library_path=LIBRARY_PATH, object_name=OBJECT_NAME, parameters={'height': 3.2})\n"
}

fn make_prepare(
    service: &ChangeService,
    read: &ReadService,
    editor: &Editor,
    version: u32,
    base_run_id: Option<&str>,
    change: Value,
) -> openarchi_core::scripting::Prepare {
    let text = script_source_text();
    let run_id = storage::new_document_identity();
    let mut source = json!({
        "version": version,
        "run_id": run_id,
        "source": text,
        "source_sha256": hash_bytes(text.as_bytes()),
        "parameters": {},
        "input_sha256": "b".repeat(64),
        "assumptions": []
    });
    if let Some(base) = base_run_id {
        source["base_run_id"] = json!(base);
        source["update_policy"] =
            json!({"conflict":"reject_user_modified","remove_obsolete":false});
    }
    let _ = service;
    serde_json::from_value(json!({
        "target": read.target(editor),
        "expected_revision": editor.revision,
        "expected_context_revision": read.context_revision(editor),
        "source": source,
        "change": change
    }))
    .expect("valid script prepare")
}

fn commit_preview(
    service: &mut ChangeService,
    editor: &mut Editor,
    target: &openarchi_core::automation::Target,
    preview_id: &str,
    run_id: &str,
) -> Value {
    service.commit(
        editor,
        Commit {
            target: target.clone(),
            preview_id: preview_id.into(),
            request_id: format!("script-{run_id}"),
        },
    )
}

fn showcase_change(library_path: &Path, object_name: &str, gsm_height: f64) -> Value {
    let p = |x: f64, y: f64| json!({"x": x, "y": y});
    json!({
        "version": 1,
        "creates": [
            {"name": "floor", "story": 0, "layer": 0, "material": "concrete",
             "geometry": {"type": "slab", "outline": [p(0.,0.), p(14.,0.), p(14.,10.), p(0.,10.)],
                          "thickness": 0.2, "elevation": 0.0}},
            {"name": "canopy", "story": 0, "layer": 0, "material": "metal",
             "geometry": {"type": "slab", "outline": [p(7.5,5.5), p(12.5,5.5), p(12.5,9.2), p(7.5,9.2)],
                          "thickness": 0.25, "elevation": 3.6}},
            {"name": "spiral", "story": 0, "layer": 0, "material": "concrete",
             "geometry": gsm_geometry(library_path, object_name, 1.6, 1.8,
                                      json!({"height": gsm_height, "num_steps": 14.0}))},
            {"name": "stair_u", "story": 0, "layer": 0, "material": "timber",
             "geometry": {"type": "stair", "kind": "u_turn", "start": p(5.0, 0.8), "end": p(8.2, 4.6),
                          "width": 1.3, "total_rise": 3.0, "risers": 18,
                          "slab_thickness": 0.10, "handrail_height": 1.0}},
            {"name": "stair_l", "story": 0, "layer": 0, "material": "white_plaster",
             "geometry": {"type": "stair", "kind": "l_turn", "start": p(9.2, 0.8), "end": p(13.0, 4.6),
                          "width": 1.3, "total_rise": 2.8, "risers": 17,
                          "slab_thickness": 0.10, "handrail_height": 1.0}},
            {"name": "ramp", "story": 0, "layer": 0, "material": "plaster",
             "geometry": {"type": "ramp", "start": p(1.0, 6.2), "end": p(7.0, 6.2), "width": 1.4,
                          "total_rise": 1.0, "bottom_offset": 0.0, "slab_thickness": 0.18,
                          "side_wall_height": 0.5, "side_wall_thickness": 0.12}}
        ]
    })
}

fn commit_change(editor: &mut Editor, change: &Value, label: &str) -> Vec<u64> {
    let batch: NativeBatch = serde_json::from_value(change.clone()).expect("valid native batch");
    let before = editor.project.clone();
    let prepared = editor
        .prepare_batch_change(editor.revision, &batch.lower(editor).unwrap())
        .expect("prepare native batch");
    assert_eq!(editor.project, before, "lowering/prepare must not mutate");
    let receipt = editor
        .commit_change(label, &prepared)
        .expect("commit native batch");
    receipt
        .resolved_references
        .values()
        .copied()
        .collect::<Vec<_>>()
}

// ---------------------------------------------------------------------------
// 1. HSF placement chain: script lowering, override, controlled rerun, undo/redo,
//    frozen definition persistence and reopen.
// ---------------------------------------------------------------------------

#[test]
fn p2_hsf_place_script_rerun_undo_redo_and_frozen_reopen() {
    let (library, object_name, external, temp_root) = hsf_fixture();
    let before = tree_hashes(&library);

    let mut editor = Editor::new(Project::default());
    let read = ReadService::new("p2-hsf-test".into());
    let journal = temp_dir("journal");
    let mut service =
        ChangeService::new("p2-hsf-test".into(), true).with_journal_directory(journal.clone());
    service.observe_document(&editor);

    let change = showcase_change(&library, &object_name, 3.2);
    let first = make_prepare(&service, &read, &editor, 2, None, change.clone());
    let first_run_id = first.source.run_id.clone();
    let response = service.prepare_script(&editor, first);
    assert!(
        response.get("error").is_none(),
        "prepare_script failed: {response}"
    );
    let preview_id = response["result"]["preview_id"]
        .as_str()
        .expect("preview id")
        .to_string();
    let target = read.target(&editor);
    let committed = commit_preview(
        &mut service,
        &mut editor,
        &target,
        &preview_id,
        &first_run_id,
    );
    assert!(
        committed.get("error").is_none(),
        "commit failed: {committed}"
    );

    assert_eq!(editor.project.elements.len(), 6);
    assert_eq!(editor.project.script_records.len(), 1);
    let spiral_id = editor
        .project
        .elements
        .iter()
        .find(|e| e.name == "spiral")
        .expect("spiral placed")
        .id;
    let (definition_name, custom_count, parameter_height) = {
        let Shape::GsmObject { spec } = &editor
            .project
            .elements
            .iter()
            .find(|e| e.id == spiral_id)
            .unwrap()
            .shape
        else {
            panic!("spiral is not a GsmObject")
        };
        assert_eq!(spec.bundle.definition().name, object_name);
        assert!((spec.parameters["height"] - 3.2).abs() < 1e-9);
        let evaluated = spec.evaluate().expect("frozen definition evaluates");
        assert_eq!(
            evaluated.triangle_materials.len(),
            evaluated.triangles_m.len()
        );
        (
            spec.bundle.definition().name.clone(),
            evaluated.custom_materials.len(),
            spec.parameters["height"],
        )
    };
    assert_eq!(definition_name, object_name);
    assert!(
        custom_count >= 2,
        "DEFINE MATERIAL palette retained: {custom_count}"
    );
    assert!((parameter_height - 3.2).abs() < 1e-9);

    let after_first = editor.project.clone();
    // Undo/redo the whole script transaction.
    editor.undo();
    assert_eq!(editor.project.elements.len(), 0);
    assert_eq!(editor.project.script_records.len(), 0);
    editor.redo();
    assert_eq!(
        editor.project, after_first,
        "redo restores the script batch"
    );

    // Save and reopen: the frozen definition survives without the source folder.
    let bytes = JsonAdapter.export(&editor.project).expect("export project");
    let wire: Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(
        wire["schema_version"], 65,
        "L/U and gsm script outputs carry semantic keys in a v65 document"
    );
    let reopened = JsonAdapter.import(&bytes).expect("reopen saved project");
    assert_eq!(reopened, editor.project, "v63 roundtrip equality");
    let Shape::GsmObject { spec } = &reopened
        .elements
        .iter()
        .find(|e| e.id == spiral_id)
        .unwrap()
        .shape
    else {
        panic!("reopened GSM object missing")
    };
    let evaluated = spec
        .evaluate()
        .expect("reopened frozen definition evaluates");
    assert!(evaluated.custom_materials.len() >= 2);

    // Controlled re-run: same keys, changed parameters, conflict policy rejects
    // user-modified outputs. `plan_v2` should emit same-identity updates.
    let old_ids = editor.project.script_records[0].outputs.clone();
    let mut rerun_change = showcase_change(&library, &object_name, 2.4);
    rerun_change["creates"][0]["geometry"]["elevation"] = json!(0.0);
    service.observe_document(&editor);
    service.authorize_current(&editor);
    let rerun = make_prepare(
        &service,
        &read,
        &editor,
        2,
        Some(&first_run_id),
        rerun_change.clone(),
    );
    let rerun_run_id = rerun.source.run_id.clone();
    let second = service.prepare_script(&editor, rerun);
    assert!(
        second.get("error").is_none(),
        "controlled rerun failed: {second}"
    );
    let preview2 = second["result"]["preview_id"].as_str().unwrap().to_string();
    let committed2 = commit_preview(&mut service, &mut editor, &target, &preview2, &rerun_run_id);
    assert!(
        committed2.get("error").is_none(),
        "rerun commit failed: {committed2}"
    );
    assert_eq!(editor.project.script_records.len(), 2);
    assert_eq!(
        editor.project.elements.len(),
        6,
        "re-run updates in place, no duplicates"
    );
    let record2 = editor.project.script_records.last().unwrap();
    for key in ["spiral", "stair_u", "stair_l", "ramp"] {
        assert_eq!(
            record2.outputs.get(key),
            old_ids.get(key),
            "stable key {key} keeps the same element id after controlled rerun"
        );
    }
    let Shape::GsmObject { spec } = &editor
        .project
        .elements
        .iter()
        .find(|e| e.id == spiral_id)
        .unwrap()
        .shape
    else {
        unreachable!()
    };
    assert!((spec.parameters["height"] - 2.4).abs() < 1e-9);
    // Undo/redo still works on the re-run.
    let after_rerun = editor.project.clone();
    editor.undo();
    assert_eq!(editor.project.script_records.len(), 1);
    editor.redo();
    assert_eq!(editor.project, after_rerun);

    assert_eq!(
        before,
        tree_hashes(&library),
        "external HSF sample stayed read-only"
    );
    if let Some(root) = temp_root {
        // The frozen definition is enough after the source folder disappears.
        std::fs::remove_dir_all(&root).ok();
        let frozen = JsonAdapter
            .import(&JsonAdapter.export(&editor.project).unwrap())
            .unwrap();
        let Shape::GsmObject { spec } = &frozen
            .elements
            .iter()
            .find(|e| e.id == spiral_id)
            .unwrap()
            .shape
        else {
            unreachable!()
        };
        assert!(
            spec.evaluate().is_ok(),
            "frozen definition needs no external folder"
        );
    }
    let _ = external;
    let _ = std::fs::remove_dir_all(&journal);
}

// ---------------------------------------------------------------------------
// 2. L/U turn stairs + straight compatibility + Ramp clipping paths.
// ---------------------------------------------------------------------------

#[test]
fn p2_turn_stairs_are_closed_and_legacy_straight_bytes_stay_unchanged() {
    let straight = StairSpec::default();
    let straight_json = serde_json::to_value(&straight).unwrap();
    assert!(
        straight_json.get("kind").is_none(),
        "straight stair must not serialise the new kind field: {straight_json}"
    );
    // Old documents without `kind` still deserialise to the same straight spec.
    let legacy: StairSpec = serde_json::from_value(json!({
        "start":{"x":0.0,"y":0.0},"end":{"x":4.8,"y":0.0},"width":1.1,
        "total_rise":3.2,"risers":18,"slab_thickness":0.1,"handrail_height":1.0
    }))
    .unwrap();
    assert_eq!(legacy, straight);

    let cases = [
        (
            "u",
            StairSpec {
                start: Point::new(5.0, 0.8),
                end: Point::new(8.2, 4.6),
                width: 1.3,
                total_rise: 3.0,
                risers: 18,
                slab_thickness: 0.10,
                handrail_height: 1.0,
                kind: StairKind::UTurn,
                bottom_offset: 0.0,
            },
        ),
        (
            "l",
            StairSpec {
                start: Point::new(9.2, 0.8),
                end: Point::new(13.0, 4.6),
                width: 1.3,
                total_rise: 2.8,
                risers: 17,
                slab_thickness: 0.10,
                handrail_height: 1.0,
                kind: StairKind::LTurn,
                bottom_offset: 0.0,
            },
        ),
    ];
    for (name, spec) in &cases {
        let geometry = generate_stair(spec, 0.0).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            geometry.triangles.len() > 100,
            "{name}: generated body too small"
        );
        assert!(geometry.triangles.iter().flatten().all(|p| p.is_finite()));
        let metrics =
            inspect_closed_surface(&geometry.triangles).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            (metrics.signed_volume_m3 - spec.material_volume_m3()).abs() < 1e-6,
            "{name}: volume {} vs {}",
            metrics.signed_volume_m3,
            spec.material_volume_m3()
        );
        let snapshot = openarchi_core::stair_geometry::snapshot(spec, 0.0).unwrap();
        let area: f64 = snapshot
            .plan_triangles
            .iter()
            .map(|t| {
                ((t[1].x - t[0].x) * (t[2].y - t[0].y) - (t[1].y - t[0].y) * (t[2].x - t[0].x))
                    .abs()
                    / 2.
            })
            .sum();
        assert!(
            (area - spec.plan_area_m2()).abs() < 1e-5,
            "{name}: plan area {area} vs {}",
            spec.plan_area_m2()
        );
        assert!(
            geometry.plan_outline.len() >= 6,
            "{name}: true L/U outline expected"
        );
        assert!(
            geometry.handrails.len() == 4,
            "{name}: two flights need four rails"
        );
        // Clipping a turn stair through the shared half-space clipper.
        let clip = [
            Point::new(spec.start.x - 1.0, 0.0),
            Point::new(spec.start.x + 2.2, 0.0),
            Point::new(spec.start.x + 2.2, 5.5),
            Point::new(spec.start.x - 1.0, 5.5),
        ];
        let clipped = snapshot
            .clipped(Some(&clip), None)
            .expect("turn staircase clips");
        assert!(!clipped.mesh.triangles.is_empty());
        let max_x = clipped
            .mesh
            .triangles
            .iter()
            .flatten()
            .map(|p| p.x)
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(max_x <= spec.start.x + 2.2001, "{name}: clip max x {max_x}");
        assert!(!clipped.handrails.is_empty());
    }

    // Stairs with the new kind open document version 63; legacy straight-only
    // exports remain on the old version chain and keep the old field set.
    let mut project = Project::default();
    let id = project.add(
        0,
        openarchi_core::surfaces::Material::Concrete,
        Shape::Stair {
            spec: straight.clone(),
        },
    );
    assert!(id > 0);
    let legacy_bytes = JsonAdapter.export(&project).unwrap();
    let legacy_wire: Value = serde_json::from_slice(&legacy_bytes).unwrap();
    assert!(legacy_wire["schema_version"].as_u64().unwrap() < 63);
    let legacy_stair = legacy_wire["elements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["shape"]["kind"] == "Stair")
        .expect("legacy stair serialised");
    assert!(
        legacy_stair["shape"]["spec"].get("kind").is_none(),
        "straight stair spec must not serialise the new kind field: {legacy_stair}"
    );
    project.add(
        0,
        openarchi_core::surfaces::Material::Concrete,
        Shape::Stair {
            spec: cases[0].1.clone(),
        },
    );
    let bytes = JsonAdapter.export(&project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 63);
    assert_eq!(JsonAdapter.import(&bytes).unwrap(), project);
    let round: StairSpec = serde_json::from_value(json!({
        "start":{"x":5.0,"y":0.8},"end":{"x":8.2,"y":4.6},"width":1.3,
        "total_rise":3.0,"risers":18,"slab_thickness":0.1,"handrail_height":1.0,
        "kind":"u_turn"
    }))
    .unwrap();
    assert_eq!(round.kind, StairKind::UTurn);
}

#[test]
fn p2_ramp_clipping_is_shared_across_cutaway_selection_and_ray_paths() {
    let mut project = Project::default();
    let spec = RampSpec {
        start: Point::new(1.0, 6.2),
        end: Point::new(7.0, 6.2),
        width: 1.4,
        total_rise: 1.0,
        bottom_offset: 0.0,
        slab_thickness: 0.18,
        side_wall_height: 0.5,
        side_wall_thickness: 0.12,
        ..Default::default()
    };
    let ramp_id = project.add(
        0,
        openarchi_core::surfaces::Material::Concrete,
        Shape::Ramp { spec: spec.clone() },
    );
    let mut cache = DerivationCache::default();
    let mut read = cache.read(&project, 0, 0).expect("geometry read");
    let handle = read.source(ramp_id).expect("ramp source");
    let full = handle
        .source
        .view_surface_mesh(None, None)
        .expect("full ramp surface");
    let clip = [
        Point::new(0.0, 5.2),
        Point::new(4.0, 5.2),
        Point::new(4.0, 7.2),
        Point::new(0.0, 7.2),
    ];
    let clipped = handle
        .source
        .view_surface_mesh(Some(&clip), None)
        .expect("ramp marquee clip");
    let max_x = clipped
        .triangles
        .iter()
        .flatten()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    eprintln!(
        "ramp clip: full={} clipped={} max_x={max_x}",
        full.triangles.len(),
        clipped.triangles.len()
    );
    assert!(
        max_x <= 4.0001,
        "ramp marquee clip must stop at x=4 (got {max_x})"
    );
    assert!(clipped.triangles.len() > 20);
    inspect_closed_surface(&clipped.triangles).expect("clipped ramp remains a closed solid");
    let empty = handle
        .source
        .view_surface_mesh(
            Some(&[
                Point::new(0.0, 0.0),
                Point::new(0.2, 0.0),
                Point::new(0.2, 0.2),
                Point::new(0.0, 0.2),
            ]),
            None,
        )
        .expect("empty clip still returns a mesh");
    assert!(empty.triangles.is_empty());
    // Ray picking honours the same clip (hit inside the slice, miss outside).
    let origin = glam::DVec3::new(2.0, 6.2, 10.0);
    let direction = glam::DVec3::NEG_Z;
    assert!(
        handle
            .source
            .ray_hit(origin, direction, Some(&clip), None)
            .unwrap()
            .is_some()
    );
    let outside = [
        Point::new(5.5, 5.0),
        Point::new(6.5, 5.0),
        Point::new(6.5, 5.6),
        Point::new(5.5, 5.6),
    ];
    assert!(
        handle
            .source
            .ray_hit(origin, direction, Some(&outside), None)
            .unwrap()
            .is_none()
    );

    // Screen-space box selection uses clipped triangles through the existing
    // Editor::model_selection_paths path.
    let editor = Editor::new(project);
    let camera = Camera::default();
    let filter = ModelViewFilter {
        story: None,
        selected: &[],
        selection_only: false,
        marquee: None,
        outside_marquee: false,
    };
    let unclipped_paths = editor
        .model_selection_paths(&camera, 4.0 / 3.0, filter)
        .expect("unclipped selection paths");
    let area = openarchi_core::editor::MarqueeArea::new(
        clip.to_vec(),
        openarchi_core::editor::MarqueeScope::CurrentStory,
        0,
    )
    .expect("valid marquee");
    let filter = ModelViewFilter {
        marquee: Some(&area),
        ..filter
    };
    assert!(editor.project.elements.iter().any(|e| e.id == ramp_id));
    let clipped_paths = editor
        .model_selection_paths(&camera, 4.0 / 3.0, filter)
        .expect("clipped selection paths");
    let unclipped_tri = unclipped_paths.len();
    let clipped_tri = clipped_paths.len();
    assert!(
        clipped_tri != unclipped_tri,
        "screen selection must use the clipped ramp triangles ({clipped_tri} vs {unclipped_tri})"
    );
    assert!(clipped_tri > 0);
}

// ---------------------------------------------------------------------------
// 3. look: perspective, hard shadow, sheet, crop.
// ---------------------------------------------------------------------------

fn request(
    target: &openarchi_core::automation::Target,
    revision: u64,
    view: View,
    style: RenderStyle,
    name: &str,
    max_width: u32,
    crop: Option<[f64; 4]>,
) -> Request {
    Request {
        target: target.clone(),
        expected_revision: revision,
        view,
        output_path: acceptance_dir().join(name).to_string_lossy().to_string(),
        max_width: Some(max_width),
        render_style: style,
        crop,
        sun_direction: None,
        shadows: None,
        show_zones: false,
    }
}

fn perspective_eye() -> ([f64; 3], [f64; 3], f64) {
    ([15.0, -10.0, 9.5], [6.2, 4.2, 1.0], 52.0)
}

fn project_pixel(
    eye: [f64; 3],
    target: [f64; 3],
    fov_deg: f64,
    width: u32,
    height: u32,
    point: [f64; 3],
) -> (i64, i64) {
    let eye = glam::DVec3::from_array(eye);
    let target = glam::DVec3::from_array(target);
    let forward = (target - eye).normalize();
    let right = forward.cross(glam::DVec3::Z).normalize();
    let up = right.cross(forward).normalize();
    let d = glam::DVec3::from_array(point) - eye;
    let w = d.dot(forward);
    let focal = 0.5 * f64::from(height) / (fov_deg.to_radians() * 0.5).tan();
    (
        (f64::from(width) * 0.5 + d.dot(right) / w * focal).round() as i64,
        (f64::from(height) * 0.5 - d.dot(up) / w * focal).round() as i64,
    )
}

fn image_pixel(image: &image::RgbaImage, x: i64, y: i64) -> [u8; 4] {
    if x < 0 || y < 0 || x >= i64::from(image.width()) || y >= i64::from(image.height()) {
        return [255, 255, 255, 255];
    }
    let p = image.get_pixel(x as u32, y as u32);
    [p[0], p[1], p[2], p[3]]
}

#[test]
fn p2_look_perspective_shadows_sheet_crop_and_acceptance_pngs() {
    let (library, object_name, _external, temp_root) = hsf_fixture();
    let mut editor = Editor::new(Project::default());
    commit_change(
        &mut editor,
        &showcase_change(&library, &object_name, 3.2),
        "p2-showcase",
    );
    let project = editor.project.clone();
    let target = ReadService::new("p2-look-test".into()).target(&editor);
    let revision = editor.revision;

    let (eye, look_at, fov) = perspective_eye();
    let perspective = View::Perspective3d {
        eye_m: eye,
        target_m: look_at,
        fov_deg: fov,
        up_m: None,
    };
    let persp = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            perspective.clone(),
            RenderStyle::Shaded,
            "p2-perspective-shaded.png",
            1400,
            None,
        ),
    )
    .expect("perspective shaded");
    assert_eq!(persp["view_kind"], "perspective_3d");
    assert_eq!(persp["render_style"], "shaded");
    assert!(persp["scale"].is_null());

    // Same camera without the shadow map: the two images must differ where the
    // canopy casts its hard shadow (proves the Shadow Map is active).
    let mut no_shadow = request(
        &target,
        revision,
        perspective.clone(),
        RenderStyle::Shaded,
        "p2-perspective-shadows-off.png",
        1400,
        None,
    );
    no_shadow.shadows = Some(false);
    let no_shadow_result = view_snapshot::render(&project, &no_shadow).expect("no shadow render");
    assert_eq!(no_shadow_result["render_style"], "shaded");
    let with_shadow_img = image::open(acceptance_dir().join("p2-perspective-shaded.png"))
        .unwrap()
        .to_rgba8();
    let no_shadow_img = image::open(acceptance_dir().join("p2-perspective-shadows-off.png"))
        .unwrap()
        .to_rgba8();
    let differing = with_shadow_img
        .pixels()
        .zip(no_shadow_img.pixels())
        .filter(|(a, b)| {
            a[0].abs_diff(b[0]) > 12 || a[1].abs_diff(b[1]) > 12 || a[2].abs_diff(b[2]) > 12
        })
        .count();
    assert!(
        differing > 1500,
        "shadow map must change a visible area (differing={differing})"
    );

    // Both DEFINE MATERIAL colours of the OpenBrep spiral stair survive into the
    // shaded snapshot (warm wood + blue-grey metal).
    let mut warm = 0usize;
    let mut metal = 0usize;
    for p in with_shadow_img.pixels() {
        let (r, g, b) = (u32::from(p[0]), u32::from(p[1]), u32::from(p[2]));
        if r > g && g > b && r - b > 25 {
            warm += 1;
        }
        if b > r + 12 && b > g {
            metal += 1;
        }
    }
    assert!(warm > 120, "wood material colour missing (warm={warm})");
    assert!(metal > 120, "metal material colour missing (metal={metal})");

    // Verify a floor point inside the canopy shadow is darker than a lit floor
    // point with the same material.
    let height = with_shadow_img.height();
    // Perspective correction fixed the old affine world->shadow boundary
    // offset, so the sample moved diagonally by the corrected half pixel.
    let shadowed_point = [9.6, 7.9, 0.0];
    let lit_point = [3.0, 3.4, 0.0];
    let sp = project_pixel(
        eye,
        look_at,
        fov,
        with_shadow_img.width(),
        height,
        shadowed_point,
    );
    let lp = project_pixel(
        eye,
        look_at,
        fov,
        with_shadow_img.width(),
        height,
        lit_point,
    );
    let shadow_px = image_pixel(&with_shadow_img, sp.0, sp.1);
    let lit_px = image_pixel(&with_shadow_img, lp.0, lp.1);
    let shadow_px_off = image_pixel(&no_shadow_img, sp.0, sp.1);
    let lum = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    assert!(
        lum(shadow_px) + 20 < lum(lit_px),
        "expected dark shadow at {sp:?} ({shadow_px:?}) vs lit {lp:?} ({lit_px:?})"
    );
    assert!(
        lum(shadow_px) + 15 < lum(shadow_px_off),
        "shadow-on pixel must be darker at the same location ({shadow_px:?} vs {shadow_px_off:?})"
    );

    // 2x2 labelled sheet: perspective, axon, plan, south elevation.
    let sheet = View::Sheet {
        cells: vec![
            SheetCell {
                view: perspective.clone(),
                render_style: Some(RenderStyle::Shaded),
                label: Some("A · OpenBrep spiral / perspective".into()),
            },
            SheetCell {
                view: View::Axon3d {
                    origin_m: None,
                    view_direction: Some([-0.85, 1.15, -0.45]),
                    crop_m: None,
                    scale: None,
                },
                render_style: Some(RenderStyle::Shaded),
                label: Some("B · Axon 3D".into()),
            },
            SheetCell {
                view: View::Plan {
                    story: 0,
                    crop_m: Some([0.0, 0.0, 14.0, 10.0]),
                    scale: None,
                },
                render_style: None,
                label: Some("C · Plan · U/L stairs + ramp".into()),
            },
            SheetCell {
                view: View::Elevation {
                    side: ElevationSide::South,
                    scale: None,
                },
                render_style: Some(RenderStyle::Shaded),
                label: Some("D · South elevation".into()),
            },
        ],
    };
    let sheet_result = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            sheet,
            RenderStyle::Shaded,
            "p2-sheet-2x2.png",
            1600,
            None,
        ),
    )
    .expect("2x2 sheet");
    assert_eq!(sheet_result["view_kind"], "sheet");
    let sheet_img = image::open(acceptance_dir().join("p2-sheet-2x2.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(sheet_img.width(), 1600);
    assert!(sheet_img.height() > 1000);
    // Sheet cells are rendered with their own styles; the plan cell is line and
    // still contributes many dark lines, while the 3D cells stay chromatic.
    let coloured = sheet_img
        .pixels()
        .filter(|p| p[0].max(p[1]).max(p[2]) > 40 && p[0].abs_diff(p[1]) > 12)
        .count();
    assert!(
        coloured > 5000,
        "sheet 3D cells lost their material colours ({coloured})"
    );

    // Crop: normalised local zoom of the same perspective render.
    let crop = Some([0.08, 0.18, 0.62, 0.88]);
    let cropped = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            perspective.clone(),
            RenderStyle::Shaded,
            "p2-crop-zoom.png",
            1400,
            crop,
        ),
    )
    .expect("crop zoom");
    assert_eq!(cropped["crop"], json!([0.08, 0.18, 0.62, 0.88]));
    let crop_img = image::open(acceptance_dir().join("p2-crop-zoom.png"))
        .unwrap()
        .to_rgba8();
    assert_eq!(crop_img.dimensions(), with_shadow_img.dimensions());
    let crop_diff = crop_img
        .pixels()
        .zip(with_shadow_img.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        crop_diff > 200_000,
        "crop zoom must visibly magnify a local region ({crop_diff})"
    );

    // Additional evidence: orthographic axon shaded, plan line and a section cut
    // through the ramp (Ramp full-path clipping is exercised above).
    let axon = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            View::Axon3d {
                origin_m: None,
                view_direction: Some([-0.85, 1.15, -0.45]),
                crop_m: None,
                scale: None,
            },
            RenderStyle::Shaded,
            "p2-axon-shaded.png",
            1400,
            None,
        ),
    )
    .expect("axon shaded");
    assert_eq!(axon["render_style"], "shaded");
    let plan = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            View::Plan {
                story: 0,
                crop_m: Some([0.0, 0.0, 14.0, 10.0]),
                scale: None,
            },
            RenderStyle::Line,
            "p2-plan.png",
            1400,
            None,
        ),
    )
    .expect("plan");
    assert_eq!(plan["view_kind"], "plan");
    let section = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            View::Section {
                start: Point::new(0.0, 6.2),
                end: Point::new(14.0, 6.2),
                look_side: openarchi_core::viewpoint_projections::LookSide::Left,
                depth_m: 1.4,
                z_min_m: -0.5,
                z_max_m: 4.2,
                scale: None,
            },
            RenderStyle::Line,
            "p2-ramp-section.png",
            1400,
            None,
        ),
    )
    .expect("ramp section cut");
    assert_eq!(section["view_kind"], "section");

    // Perspective line style remains a documented wireframe.
    let wire = view_snapshot::render(
        &project,
        &request(
            &target,
            revision,
            perspective.clone(),
            RenderStyle::Line,
            "p2-perspective-line.png",
            1000,
            None,
        ),
    )
    .expect("perspective wireframe");
    assert_eq!(wire["view_kind"], "perspective_3d");

    // Invalid view contracts keep the historic shaded plan error.
    let mut invalid = request(
        &target,
        revision,
        View::Plan {
            story: 0,
            crop_m: None,
            scale: None,
        },
        RenderStyle::Shaded,
        "p2-invalid-plan-shaded.png",
        800,
        None,
    );
    invalid.output_path = acceptance_dir()
        .join("p2-invalid-plan-shaded.png")
        .to_string_lossy()
        .into();
    let error = view_snapshot::render(&project, &invalid).unwrap_err();
    assert_eq!(error.code, "INVALID_VIEW_SNAPSHOT");
    assert!(error.message.contains("axon_3d and elevation"));

    if let Some(root) = temp_root {
        std::fs::remove_dir_all(root).ok();
    }
}

// ---------------------------------------------------------------------------
// 4. Read-only audit highlight contract.
// ---------------------------------------------------------------------------

#[test]
fn p2_audit_highlight_contract_flattens_ids_and_exposes_describe_schema() {
    use openarchi_core::model_audit;
    let report = json!({
        "findings": [
            {"element_ids": [3, 1]},
            {"element_ids": [1, 4]},
            {"element_ids": []}
        ]
    });
    assert_eq!(model_audit::finding_element_ids(&report), vec![3, 1, 4]);
    let target = json!({"instance_id":"p2","project_id":"a".repeat(64),"document_session_id":1});
    let request: model_audit::HighlightRequest = serde_json::from_value(json!({
        "target": target, "expected_revision": 0, "element_ids": [1, 4]
    }))
    .expect("highlight_elements request");
    assert_eq!(request.element_ids, vec![1, 4]);
    assert!(
        serde_json::from_value::<model_audit::HighlightRequest>(json!({
            "target": target, "expected_revision": 0, "element_ids": []
        }))
        .is_ok(),
        "length bounds are validated by the handler/schema"
    );
    let audit = model_audit::description("audit_model_geometry").unwrap();
    assert_eq!(
        audit["input_schema"]["properties"]["highlight_findings"]["type"],
        "boolean"
    );
    let highlight = model_audit::highlight_description("highlight_elements").unwrap();
    assert_eq!(highlight["read_only"], true);
    assert_eq!(highlight["requires_write_authorization"], false);
    assert_eq!(
        highlight["input_schema"]["properties"]["element_ids"]["maxItems"],
        256
    );
}
