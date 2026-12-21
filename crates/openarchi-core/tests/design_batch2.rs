//! Integration tests for Batch 2 Design tools:
//! Void Opening, Wall End, Corner-Window, Skylight, Mesh, Shell.
use openarchi_core::{
    automation_registry::NativeBatch,
    corner_window::CornerWindowSpec,
    derivation_cache::GeometrySource,
    editor::Editor,
    mesh_element::MeshSpec,
    model::{Point, Project, Shape},
    shell_element::{ShellGeometry, ShellSpec},
    skylight::SkylightSpec,
    storage,
    void_opening::{VoidOpeningSpec, VoidProfile},
    wall_end::{WallEndProfile, WallEndSide, WallEndSpec},
};
use serde_json::json;

fn commit(editor: &mut Editor, batch: &NativeBatch, label: &str) {
    let before = editor.project.clone();
    let command = batch.lower(editor).expect(label);
    let prepared = editor
        .prepare_batch_change(editor.revision, &command)
        .expect(label);
    assert_eq!(editor.project, before);
    editor.commit_change(label, &prepared).expect(label);
}

#[test]
fn batch2_six_design_tools_create_update_undo_redo_and_format56_roundtrip() {
    let mut editor = Editor::new(Project::default());

    let create_all: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [
            {
                "name": "vo",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "void_opening", "spec": VoidOpeningSpec::default() }
            },
            {
                "name": "we",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "wall_end", "spec": WallEndSpec::default() }
            },
            {
                "name": "cw",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "corner_window", "spec": CornerWindowSpec::default() }
            },
            {
                "name": "sk",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "skylight", "spec": SkylightSpec::default() }
            },
            {
                "name": "ms",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "mesh", "spec": MeshSpec::default() }
            },
            {
                "name": "sh",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "shell", "spec": ShellSpec::default() }
            }
        ]
    }))
    .unwrap();
    commit(&mut editor, &create_all, "create all 6 batch2 tools");
    assert_eq!(editor.project.elements.len(), 6);

    // Verify derived geometry & quantities for each
    for elem in &editor.project.elements {
        match &elem.shape {
            Shape::VoidOpening { .. } => {
                let s = GeometrySource::VoidOpening(
                    openarchi_core::void_opening::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.void_volume_m3().unwrap() > 0.3);
                assert!(s.material_volume_m3().is_none());
            }
            Shape::WallEnd { .. } => {
                let s = GeometrySource::WallEnd(
                    openarchi_core::wall_end::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.material_volume_m3().unwrap() > 0.2);
            }
            Shape::CornerWindow { .. } => {
                let s = GeometrySource::CornerWindow(
                    openarchi_core::corner_window::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.material_volume_m3().is_none());
            }
            Shape::Skylight { .. } => {
                let s = GeometrySource::Skylight(
                    openarchi_core::skylight::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.material_volume_m3().is_none());
            }
            Shape::Mesh { .. } => {
                let s = GeometrySource::Mesh(
                    openarchi_core::mesh_element::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.material_volume_m3().unwrap() > 80.0);
            }
            Shape::Shell { .. } => {
                let s = GeometrySource::Shell(
                    openarchi_core::shell_element::derive(&editor.project, elem).unwrap(),
                );
                assert!(s.material_volume_m3().unwrap() > 5.0);
            }
            other => panic!("unexpected shape: {other:?}"),
        }
    }

    // Update Shell to Revolved and VoidOpening to Circular
    let vo_id = editor.project.elements[0].id;
    let sh_id = editor.project.elements[5].id;
    let mut new_vo = VoidOpeningSpec::default();
    new_vo.profile = VoidProfile::Circular {
        diameter_m: 1.0,
        segments: 16,
    };
    let new_sh = ShellSpec {
        origin: [2., 3., 2.5],
        rotation_degrees: 30.,
        thickness_m: 0.2,
        geometry: ShellGeometry::Revolved {
            profile: vec![[3.0, 0.0], [2.4, 1.5], [1.2, 2.5], [0.25, 2.9]],
            start_angle_degrees: 0.0,
            sweep_degrees: 180.0,
            segments: 12,
        },
    };
    let update_batch: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "edits": [
            {
                "operation": "update",
                "target": { "kind": "existing", "value": vo_id },
                "geometry": { "type": "void_opening", "spec": new_vo }
            },
            {
                "operation": "update",
                "target": { "kind": "existing", "value": sh_id },
                "geometry": { "type": "shell", "spec": new_sh }
            }
        ]
    }))
    .unwrap();
    commit(&mut editor, &update_batch, "update vo and shell");

    // Save -> verify format 56 -> reopen equality
    let path = std::env::temp_dir().join(format!(
        "batch2-design-{}.openarchi.json",
        storage::new_document_identity()
    ));
    storage::save_document(&editor.project, &path, editor.project_identity()).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["schema_version"], 56);
    let reopened = Editor::from_stored_document(&path).unwrap();
    assert_eq!(reopened.project, editor.project);

    // Reject false version claim (downgraded to 55 while holding batch2 elements)
    let mut forged = raw.clone();
    forged["schema_version"] = json!(55);
    let forged_path = std::env::temp_dir().join(format!(
        "batch2-forged-{}.openarchi.json",
        storage::new_document_identity()
    ));
    std::fs::write(&forged_path, serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(Editor::from_stored_document(&forged_path).is_err());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(&forged_path);

    // Undo / Redo
    editor.undo();
    assert!(matches!(
        &editor.project.elements[0].shape,
        Shape::VoidOpening { spec } if matches!(spec.profile, VoidProfile::Rectangular { .. })
    ));
    editor.redo();
    assert!(matches!(
        &editor.project.elements[0].shape,
        Shape::VoidOpening { spec } if matches!(spec.profile, VoidProfile::Circular { .. })
    ));
}

#[test]
fn batch2_host_alignment_and_invalid_host_refusal() {
    let mut editor = Editor::new(Project::default());
    // Add a wall and a sloped roof
    let hosts: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [
            {
                "name": "w",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": {
                    "type": "wall",
                    "start": { "x": 1.0, "y": 2.0 },
                    "end": { "x": 7.0, "y": 2.0 },
                    "thickness": 0.3,
                    "height": 3.0
                }
            },
            {
                "name": "r",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": {
                    "type": "roof",
                    "outline": [
                        { "x": 0.0, "y": 0.0 },
                        { "x": 8.0, "y": 0.0 },
                        { "x": 8.0, "y": 6.0 },
                        { "x": 0.0, "y": 6.0 }
                    ],
                    "pivot_start": { "x": 0.0, "y": 0.0 },
                    "pivot_end": { "x": 8.0, "y": 0.0 },
                    "rise_left": true,
                    "pivot_offset": 3.0,
                    "pitch_degrees": 30.0,
                    "thickness": 0.25
                }
            }
        ]
    }))
    .unwrap();
    commit(&mut editor, &hosts, "create wall and roof hosts");
    let wall_id = editor.project.elements[0].id;
    let roof_id = editor.project.elements[1].id;

    let wall_end = WallEndSpec {
        host_wall: Some(wall_id),
        side: WallEndSide::End,
        profile: WallEndProfile::Chamfered,
        ..Default::default()
    };
    let skylight = SkylightSpec {
        center: Point::new(4.0, 3.0),
        host_roof: Some(roof_id),
        ..Default::default()
    };
    let void_op = VoidOpeningSpec {
        host_element_id: Some(wall_id),
        ..Default::default()
    };
    let attached: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [
            {
                "name": "we_host",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "wall_end", "spec": wall_end }
            },
            {
                "name": "sk_host",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "skylight", "spec": skylight }
            },
            {
                "name": "vo_host",
                "story": 0,
                "layer": 1,
                "material": "concrete",
                "geometry": { "type": "void_opening", "spec": void_op }
            }
        ]
    }))
    .unwrap();
    commit(&mut editor, &attached, "attach to hosts");

    // Verify WallEnd aligned to wall end (x=7..7.25)
    let we_elem = &editor.project.elements[2];
    let we_derived = openarchi_core::wall_end::derive(&editor.project, we_elem).unwrap();
    assert!((we_derived.geometry.bounds[0].x - 7.0).abs() < 1e-4);
    assert!((we_derived.geometry.bounds[1].x - 7.25).abs() < 1e-4);

    // Verify Skylight aligned to roof plane at (4, 3): z = 3.0 + 3.0 * tan(30deg) ~= 4.732
    let sk_elem = &editor.project.elements[3];
    let sk_derived = openarchi_core::skylight::derive(&editor.project, sk_elem).unwrap();
    let mid_z = 0.5 * (sk_derived.geometry.bounds[0].z + sk_derived.geometry.bounds[1].z);
    let expected_z = 3.0 + 3.0 * 30.0_f64.to_radians().tan();
    assert!(
        (mid_z - expected_z).abs() < 0.35,
        "mid_z={mid_z} expected={expected_z}"
    );

    // Verify VoidOpening with missing host fails derivation
    let bad_vo = VoidOpeningSpec {
        host_element_id: Some(999_999),
        ..Default::default()
    };
    let bad_batch: NativeBatch = serde_json::from_value(json!({
        "version": 1,
        "creates": [{
            "name": "bad_vo",
            "story": 0,
            "layer": 1,
            "material": "concrete",
            "geometry": { "type": "void_opening", "spec": bad_vo }
        }]
    }))
    .unwrap();
    let cmd = bad_batch.lower(&editor).unwrap();
    assert!(editor.prepare_batch_change(editor.revision, &cmd).is_err());
}
