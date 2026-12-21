use openarchi_core::{
    application_host::{ApplicationHost, HostCommand},
    cad_explode::{self, ExplodeOptions, LayerMode},
    cad_reference::{self as cad, Transform},
    drafting::DraftingGeometry,
    drawings::DrawingDocument,
    editor::Editor,
    model::{Point, Project, Shape},
    storage,
};
use std::{fs, path::PathBuf};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("oa-explode-{}", storage::new_document_identity()));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn project(&self, entities: &str, blocks: &str) -> Project {
        let path = self.0.join("source.dxf");
        let text = format!(
            "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nBLOCKS\n{blocks}0\nENDSEC\n0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n"
        );
        fs::write(&path, text).unwrap();
        let source = cad::prepare(&path, None, &self.0.join("cache")).unwrap();
        let (mut drawings, worksheet, _) = cad::attach(
            &DrawingDocument::default(),
            source,
            None,
            Transform {
                anchor: [50000., 70000.],
                metres_per_unit: 0.001,
                xy: Point::new(3., 4.),
                angle: 90.,
                elevation: 0.,
            },
            true,
        )
        .unwrap();
        drawings.cad_underlays[0].locked = false;
        let mut project = Project {
            drawings,
            ..Default::default()
        };
        project.plan_options.active_worksheet = Some(worksheet);
        project
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const LINE: &str = "0\nLINE\n5\nL\n8\nSurvey\n10\n50000\n20\n70000\n11\n50000.1\n21\n70000\n";
fn options() -> ExplodeOptions {
    ExplodeOptions {
        accept_partial: true,
        ..Default::default()
    }
}
fn prepare(project: &Project, options: &ExplodeOptions) -> cad_explode::PreparedExplode {
    let u = &project.drawings.cad_underlays[0];
    cad_explode::prepare_explode(project, u.id, u, options).unwrap()
}
fn dispatch(host: &mut ApplicationHost, prepared: &cad_explode::PreparedExplode) {
    let commands = prepared
        .confirm_commands(&host.document.editor.project)
        .unwrap();
    host.dispatch(
        host.context(),
        HostCommand::Apply {
            request_id: storage::new_document_identity(),
            commands,
        },
    )
    .unwrap();
}
#[test]
fn explode_groups_only_its_batch_and_preserves_group_editing_and_history() {
    use openarchi_core::{editing::EditCommand, model::Material};
    for keep_original in [true, false] {
        for layers in [LayerMode::default(), LayerMode::ImportEmbeddedLayers] {
            let fixture = Fixture::new();
            let other = LINE.replace("Survey", "Other").replace("5\nL", "5\nM");
            let mut project = fixture.project(&format!("{LINE}{other}"), "");
            for x in [20., 30.] {
                project.add(
                    0,
                    Material::Concrete,
                    Shape::Polyline {
                        points: vec![Point::new(x, 0.), Point::new(x + 1., 0.)],
                        arcs: vec![],
                    },
                );
            }
            project.edit_state.groups = vec![vec![1, 2]];
            let before = project.clone();
            let p = prepare(
                &project,
                &ExplodeOptions {
                    keep_original,
                    layers,
                    ..options()
                },
            );
            assert_eq!(p.created_count, 2);
            assert_eq!(project, before, "preparation must not create a group");
            let mut host = ApplicationHost::new(project);
            dispatch(&mut host, &p);
            let editor = &mut host.document.editor;
            assert_eq!(editor.undo.len(), 1, "creation and grouping are one undo");
            assert_eq!(
                editor.project.edit_state.groups,
                vec![p.created_ids.clone(), vec![1, 2]]
            );
            assert_eq!(
                editor.project.edit_state.autogroup,
                before.edit_state.autogroup
            );
            editor.set_selection(vec![p.created_ids[0]]);
            assert_eq!(editor.selection_ids(), p.created_ids);
            let after = editor.project.clone();
            let saved = fixture.0.join("grouped.json");
            storage::save(&after, &saved).unwrap();
            let reopened = storage::load(&saved).unwrap();
            assert_eq!(reopened.edit_state, after.edit_state);
            let mut reopened = Editor::new(reopened);
            reopened.switch_worksheet(after.plan_options.active_worksheet);
            reopened.set_selection(vec![p.created_ids[1]]);
            assert_eq!(reopened.selection_ids(), p.created_ids);
            editor.undo();
            assert_eq!(editor.project, before);
            editor.redo();
            assert_eq!(editor.project, after);
            editor.set_selection(vec![p.created_ids[0]]);
            editor
                .edit(EditCommand::Transform {
                    offset: Point::new(2., 3.),
                    origin: Point::default(),
                    angle: 0.,
                    scale: 1.,
                    mirror: false,
                    copies: 0,
                })
                .unwrap();
            for id in &p.created_ids {
                let old = after.elements.iter().find(|e| e.id == *id).unwrap();
                let new = editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .unwrap();
                let (Shape::Drafting { spec: a }, Shape::Drafting { spec: b }) =
                    (&old.shape, &new.shape)
                else {
                    panic!()
                };
                let (pa, _) = a.path().unwrap();
                let (pb, _) = b.path().unwrap();
                assert!(pb[0].distance(Point::new(pa[0].x + 2., pa[0].y + 3.)) < 1e-9);
            }
            assert_eq!(editor.project.elements[..2], before.elements);
            editor.undo();
            assert_eq!(editor.project, after);
            editor.edit(EditCommand::Ungroup).unwrap();
            assert_eq!(editor.project.edit_state.groups, before.edit_state.groups);
            editor.set_selection(vec![p.created_ids[0]]);
            assert_eq!(editor.selection_ids(), vec![p.created_ids[0]]);
            editor.undo();
            assert_eq!(editor.project, after);
            editor.edit(EditCommand::SuspendGroups).unwrap();
            editor.set_selection(vec![p.created_ids[0]]);
            assert_eq!(editor.selection_ids(), vec![p.created_ids[0]]);
            assert_eq!(editor.project.edit_state.groups, after.edit_state.groups);
            if keep_original {
                let next = prepare(&editor.project, &options());
                dispatch(&mut host, &next);
                assert_eq!(
                    host.document.editor.project.edit_state.groups,
                    vec![next.created_ids, p.created_ids.clone(), vec![1, 2]]
                );
                assert!(host.document.editor.project.edit_state.suspend_groups);
            }
        }
    }
}
#[test]
fn original_arcs_and_short_lines_become_native_without_sampling_or_moving_source() {
    let fixture = Fixture::new();
    let entities = format!(
        "{LINE}0\nLWPOLYLINE\n5\nB\n8\nSurvey\n70\n0\n10\n50000\n20\n70000\n42\n1\n10\n52000\n20\n70000\n0\nARC\n5\nA\n8\nSurvey\n10\n50000\n20\n70000\n40\n1000\n50\n0\n51\n270\n0\nCIRCLE\n5\nC\n8\nSurvey\n10\n50000\n20\n70000\n40\n500\n"
    );
    let project = fixture.project(&entities, "");
    let before = project.clone();
    let p = prepare(&project, &options());
    assert_eq!(p.created_count, 4);
    assert!(p.omitted.is_empty());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &p);
    let elements = &host.document.editor.project.elements;
    let Shape::Drafting { spec } = &elements[0].shape else {
        panic!()
    };
    let DraftingGeometry::Path { points, arcs } = &spec.geometry else {
        panic!()
    };
    assert_eq!(points.len(), 2);
    assert!(arcs.is_empty());
    assert!(points[0].distance(Point::new(3., 4.)) < 1e-9);
    assert!((points[0].distance(points[1]) - 0.0001).abs() < 1e-9);
    let Shape::Drafting { spec } = &elements[1].shape else {
        panic!()
    };
    let DraftingGeometry::Path { points, arcs } = &spec.geometry else {
        panic!()
    };
    assert_eq!(points.len(), 2);
    assert_eq!(arcs.len(), 1);
    assert!((arcs[0].unwrap().radius - 1.).abs() < 1e-9);
    assert!(!arcs[0].unwrap().clockwise);
    let Shape::Drafting { spec } = &elements[2].shape else {
        panic!()
    };
    let DraftingGeometry::Path { points, arcs } = &spec.geometry else {
        panic!()
    };
    assert_eq!(points.len(), 2);
    assert!(arcs[0].unwrap().large_arc);
    let Shape::Drafting { spec } = &elements[3].shape else {
        panic!()
    };
    let DraftingGeometry::Path { points, arcs } = &spec.geometry else {
        panic!()
    };
    assert_eq!(points.len(), 3);
    assert_eq!(arcs.len(), 2);
    assert_eq!(points[0], points[2]);
    assert_eq!(host.document.editor.project.drawings, before.drawings);
}
#[test]
fn text_and_solid_hatch_holes_are_native_and_explicit_about_layout_substitution() {
    let fixture = Fixture::new();
    let text = "0\nTEXT\n5\nT\n8\nLabels\n10\n50000\n20\n70000\n40\n1000\n1\nHello\\U+4E2D\n50\n30\n41\n0.8\n";
    let hatch = "0\nHATCH\n5\nH\n8\nFill\n70\n1\n91\n2\n92\n3\n72\n0\n73\n1\n93\n4\n10\n50000\n20\n70000\n10\n54000\n20\n70000\n10\n54000\n20\n74000\n10\n50000\n20\n74000\n97\n0\n92\n2\n72\n0\n73\n1\n93\n4\n10\n51000\n20\n71000\n10\n52000\n20\n71000\n10\n52000\n20\n72000\n10\n51000\n20\n72000\n97\n0\n";
    let project = fixture.project(&format!("{text}{hatch}"), "");
    let p = prepare(&project, &options());
    assert_eq!(p.created_count, 2);
    assert!(p.omitted.is_empty());
    assert!(p.requires_review);
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &p);
    let Shape::Drafting { spec } = &host.document.editor.project.elements[0].shape else {
        panic!()
    };
    let DraftingGeometry::Text {
        text,
        height,
        angle_degrees,
        width_factor,
        ..
    } = &spec.geometry
    else {
        panic!()
    };
    assert_eq!(text, "Hello中");
    assert!((*height - 1.).abs() < 1e-9);
    assert!((*angle_degrees - 120.).abs() < 1e-9);
    assert!((*width_factor - 0.8).abs() < 1e-9);
    let Shape::Drafting { spec } = &host.document.editor.project.elements[1].shape else {
        panic!()
    };
    let DraftingGeometry::Fill { rings } = &spec.geometry else {
        panic!()
    };
    assert_eq!(rings.len(), 2);
    assert!((spec.snapshot(0.).unwrap().area_m2 - 15.).abs() < 1e-7);
}
#[test]
fn nonuniform_circular_block_is_reported_and_original_cannot_be_removed() {
    let fixture = Fixture::new();
    let blocks = "0\nBLOCK\n2\nArcBlock\n10\n0\n20\n0\n0\nCIRCLE\n5\nC\n8\n0\n10\n0\n20\n0\n40\n1000\n0\nENDBLK\n";
    let insert = "0\nINSERT\n5\nI\n8\nSurvey\n2\nArcBlock\n10\n50000\n20\n70000\n41\n2\n42\n1\n";
    let project = fixture.project(&format!("{LINE}{insert}"), blocks);
    let mut p = prepare(&project, &ExplodeOptions::default());
    assert_eq!(p.created_count, 1);
    assert!(!p.omitted.is_empty());
    assert!(p.confirm_commands(&project).is_err());
    p.accept_partial_review(true);
    assert!(p.confirm_commands(&project).is_ok());
    let p = prepare(
        &project,
        &ExplodeOptions {
            keep_original: false,
            ..options()
        },
    );
    assert!(p.confirm_commands(&project).is_err());
}
#[test]
fn hidden_embedded_layers_are_not_imported_and_whole_batch_undo_restores_layers_and_source() {
    let fixture = Fixture::new();
    let hidden = LINE.replace("Survey", "Hidden").replace("5\nL", "5\nH");
    let mut project = fixture.project(&format!("{LINE}{hidden}"), "");
    project.drawings.cad_underlays[0]
        .hidden_layers
        .insert("Hidden".into());
    let before = project.clone();
    let p = prepare(
        &project,
        &ExplodeOptions {
            layers: LayerMode::ImportEmbeddedLayers,
            keep_original: false,
            ..options()
        },
    );
    assert_eq!(p.created_count, 1);
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &p);
    assert_eq!(host.document.editor.undo.len(), 1);
    assert!(
        host.document.editor.project.edit_state.groups.is_empty(),
        "one exploded element does not require a singleton group"
    );
    assert!(
        host.document
            .editor
            .project
            .drawings
            .cad_underlays
            .is_empty()
    );
    assert_eq!(
        host.document.editor.project.drawings.cad_sources,
        before.drawings.cad_sources
    );
    assert_eq!(
        host.document.editor.project.layers.layers.len(),
        before.layers.layers.len() + 1
    );
    let imported_layers = host
        .document
        .editor
        .project
        .layers
        .layers
        .iter()
        .filter(|layer| {
            !before
                .layers
                .layers
                .iter()
                .any(|existing| existing.id == layer.id)
        })
        .collect::<Vec<_>>();
    assert_eq!(imported_layers.len(), 1);
    assert!(imported_layers[0].name.contains("Survey"));
    assert!(!imported_layers[0].name.contains("Hidden"));
    let after = host.document.editor.project.clone();
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert_eq!(host.document.editor.project, after);
    let saved = fixture.0.join("saved.json");
    storage::save(&after, &saved).unwrap();
    let reopened = storage::load(&saved).unwrap();
    assert_eq!(reopened.elements, after.elements);
    assert_eq!(reopened.layers, after.layers);
    assert_eq!(reopened.drawings.cad_sources.len(), 1);
}
#[test]
fn locked_hidden_wrong_sheet_stale_and_tampered_frozen_sources_are_rejected() {
    let fixture = Fixture::new();
    let project = fixture.project(LINE, "");
    let expected = project.drawings.cad_underlays[0].clone();
    for kind in 0..4 {
        let mut p = project.clone();
        match kind {
            0 => p.drawings.cad_underlays[0].locked = true,
            1 => p.drawings.cad_underlays[0].visible = false,
            2 => p.plan_options.active_worksheet = None,
            _ => p.drawings.cad_underlays[0].transform.angle += 1.,
        };
        assert!(cad_explode::prepare_explode(&p, expected.id, &expected, &options()).is_err());
    }
    let p = prepare(&project, &options());
    let mut changed = project.clone();
    changed.next_id += 1;
    assert!(p.confirm_commands(&changed).is_err());
    let mut changed = project.clone();
    changed.drawings.cad_sources[0].name.push('x');
    assert!(p.confirm_commands(&changed).is_err());
    fs::write(&project.drawings.cad_sources[0].dxf.path, b"tampered").unwrap();
    assert!(cad_explode::prepare_explode(&project, expected.id, &expected, &options()).is_err());
}
#[test]
fn legacy_sampled_cache_is_rebuilt_from_verified_frozen_dxf_without_rewriting_asset_identity() {
    let fixture = Fixture::new();
    let mut project = fixture.project(LINE, "");
    let source = &mut project.drawings.cad_sources[0];
    let mut old = serde_json::to_value(source.data.as_ref().unwrap().as_ref()).unwrap();
    old["version"] = 3.into();
    for field in [
        "exact_primitives",
        "exact_complete",
        "exact_losses",
        "exact_warnings",
    ] {
        old.as_object_mut().unwrap().remove(field);
    }
    let path = fixture.0.join("old-cache.json");
    let bytes = serde_json::to_vec(&old).unwrap();
    fs::write(&path, &bytes).unwrap();
    source.parsed = cad::Blob {
        path,
        sha256: openarchi_core::drawings::digest(&bytes),
    };
    source.data = None;
    let before = (
        source.original.clone(),
        source.dxf.clone(),
        source.parsed.clone(),
    );
    source.load().unwrap();
    assert_eq!(source.data.as_ref().unwrap().version, 4);
    assert!(source.data.as_ref().unwrap().exact_complete);
    assert_eq!(source.data.as_ref().unwrap().exact_primitives.len(), 1);
    assert_eq!(
        (
            source.original.clone(),
            source.dxf.clone(),
            source.parsed.clone()
        ),
        before
    );
    assert_eq!(prepare(&project, &options()).created_count, 1);
    let saved = fixture.0.join("legacy-resaved.json");
    storage::save(&project, &saved).unwrap();
    let reopened = storage::load(&saved).unwrap();
    assert_eq!(
        reopened.drawings.cad_sources[0]
            .data
            .as_ref()
            .unwrap()
            .version,
        4
    );
    // Active canvas scope is deliberately runtime-only. Re-enter through the
    // same Editor operation a user takes after opening the file.
    let worksheet = reopened.drawings.cad_underlays[0].worksheet;
    let mut editor = Editor::new(reopened);
    editor.switch_worksheet(Some(worksheet));
    assert_eq!(prepare(&editor.project, &options()).created_count, 1);
}

#[test]
fn triangle_solids_repeated_polyline_closure_and_reflected_circles_keep_geometry() {
    let fixture = Fixture::new();
    let solid = "0\nSOLID\n5\nS\n8\nFill\n10\n50000\n20\n70000\n11\n52000\n21\n70000\n12\n50000\n22\n72000\n13\n50000\n23\n72000\n";
    let path = "0\nLWPOLYLINE\n5\nP\n8\nSurvey\n70\n1\n10\n50000\n20\n70000\n10\n52000\n20\n70000\n10\n50000\n20\n72000\n10\n50000\n20\n70000\n";
    let blocks =
        "0\nBLOCK\n2\nC\n10\n0\n20\n0\n0\nCIRCLE\n5\nC\n8\n0\n10\n0\n20\n0\n40\n1000\n0\nENDBLK\n";
    let insert = "0\nINSERT\n5\nI\n8\nSurvey\n2\nC\n10\n50000\n20\n70000\n41\n-1\n42\n1\n";
    let project = fixture.project(&format!("{solid}{path}{insert}"), blocks);
    let p = prepare(&project, &options());
    assert_eq!(p.created_count, 3);
    assert!(p.omitted.is_empty());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &p);
    let Shape::Drafting { spec } = &host.document.editor.project.elements[0].shape else {
        panic!()
    };
    assert!((spec.snapshot(0.).unwrap().area_m2 - 2.).abs() < 1e-7);
    let Shape::Drafting { spec } = &host.document.editor.project.elements[1].shape else {
        panic!()
    };
    let DraftingGeometry::Path { points, .. } = &spec.geometry else {
        panic!()
    };
    assert_eq!(points.len(), 4);
    let Shape::Drafting { spec } = &host.document.editor.project.elements[2].shape else {
        panic!()
    };
    let DraftingGeometry::Path { arcs, .. } = &spec.geometry else {
        panic!()
    };
    assert!(arcs.iter().all(|arc| arc.unwrap().clockwise));
    assert!((spec.snapshot(0.).unwrap().length_m - std::f64::consts::TAU).abs() < 1e-8);
}

#[test]
fn invalid_layer_replacement_is_refused_atomically_before_creating_elements() {
    let fixture = Fixture::new();
    let project = fixture.project(LINE, "");
    let p = prepare(&project, &options());
    let mut layers = project.layers.clone();
    layers.layers[0].name = "Replaced protected layer".into();
    let mut commands = vec![openarchi_core::command::ModelCommand::SetLayers { document: layers }];
    commands.extend_from_slice(p.commands());
    let mut host = ApplicationHost::new(project.clone());
    let revision = host.document.editor.revision;
    assert!(
        host.dispatch(
            host.context(),
            HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands
            }
        )
        .is_err()
    );
    assert_eq!(host.document.editor.project, project);
    assert_eq!(host.document.editor.revision, revision);
    assert!(host.document.editor.undo.is_empty());
}

/// Local protected input only. The output variable names a fresh directory,
/// never an existing project or evidence directory. No GUI or formal save is used.
#[test]
#[ignore = "local protected project; requires OPENARCHI_CAD_PROJECT and fresh OPENARCHI_CAD_OUTPUT directory"]
fn cad_explode_protected_project_roundtrip() {
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    let input =
        PathBuf::from(std::env::var_os("OPENARCHI_CAD_PROJECT").expect("OPENARCHI_CAD_PROJECT"));
    let output =
        PathBuf::from(std::env::var_os("OPENARCHI_CAD_OUTPUT").expect("OPENARCHI_CAD_OUTPUT"));
    let input = input.canonicalize().expect("protected input must exist");
    assert!(input.is_file(), "protected input must be a project file");
    assert!(
        !output.exists(),
        "output directory already exists; preserve it and choose a new directory"
    );
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).expect("create output parent");
    }
    fs::create_dir(&output).expect("create fresh output directory exclusively");
    let output = output.canonicalize().unwrap();
    let report_path = output.join("转换覆盖与保存重开检查.json");
    let input_hash = openarchi_core::drawings::digest(&fs::read(&input).unwrap());
    let mut report = json!({
        "input": input, "input_sha256_before": input_hash,
        "output_directory": output, "status": "running", "case_scope": "protected-copy headless model integration",
        "native_ui": "unverified", "user_acceptance": "pending", "rows": [],
    });
    fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    let mut assets = BTreeMap::<PathBuf, String>::new();
    let mut assets_verified = false;
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
        let project = storage::load(&input)?;
        report["input_elements"] = json!(project.elements.len());
        report["input_cad_sources"] = json!(project.drawings.cad_sources.len());
        report["input_underlays"] = json!(project.drawings.cad_underlays.len());
        if project.elements.len() != 13 || project.drawings.cad_sources.len() != 1 {
            return Err(format!(
                "Protected case identity changed: expected 13 elements and 1 CAD source; found {} elements and {} sources",
                project.elements.len(),
                project.drawings.cad_sources.len()
            ));
        }
        if project.drawings.cad_underlays.is_empty() {
            return Err("Protected case has no CAD drawing".into());
        }
        for source in &project.drawings.cad_sources {
            for blob in [&source.original, &source.dxf, &source.parsed] {
                blob.bytes()?;
                assets.insert(blob.path.clone(), blob.sha256.clone());
            }
        }
        assets_verified = true;
        report["frozen_asset_identities"] = json!(
            assets
                .iter()
                .map(|(path, sha)| json!({"path":path,"sha256":sha}))
                .collect::<Vec<_>>()
        );
        let original_elements = project.elements.clone();
        let story = project
            .stories
            .iter()
            .find(|s| s.id == 0)
            .or(project.stories.first())
            .ok_or("Protected case has no story")?
            .id;
        for original_underlay in &project.drawings.cad_underlays {
            let mut candidate = project.clone();
            candidate.plan_options.active_worksheet = Some(original_underlay.worksheet);
            candidate
                .drawings
                .cad_underlays
                .iter_mut()
                .find(|u| u.id == original_underlay.id)
                .unwrap()
                .locked = false;
            let expected = candidate
                .drawings
                .cad_underlays
                .iter()
                .find(|u| u.id == original_underlay.id)
                .unwrap()
                .clone();
            let source = candidate
                .drawings
                .cad_sources
                .iter()
                .find(|s| s.id == expected.source)
                .ok_or("Protected CAD source missing")?;
            let mut row = json!({
                "underlay": expected.id, "worksheet": expected.worksheet, "source": expected.source,
                "data_version": source.data.as_ref().map(|d|d.version),
                "source_count_meaning": "visible exact source candidates, not the complete DWG entity count",
                "keep_original": true, "layers": "ImportEmbeddedLayers", "status": "preparing",
                "created_count": null, "source_count": null,
            });
            let rows = report["rows"].as_array_mut().unwrap();
            let row_index = rows.len();
            rows.push(row.clone());
            fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap())
                .map_err(|e| e.to_string())?;
            let prepared = cad_explode::prepare_explode(
                &candidate,
                expected.id,
                &expected,
                &ExplodeOptions {
                    keep_original: true,
                    layers: LayerMode::ImportEmbeddedLayers,
                    accept_partial: false,
                    story,
                },
            );
            let mut prepared = match prepared {
                Ok(prepared) => prepared,
                Err(error) => {
                    row["status"] = json!("prepare_failed");
                    row["error"] = json!(error);
                    report["rows"][row_index] = row;
                    return Err(format!(
                        "Underlay {} preparation failed: {error}",
                        expected.id
                    ));
                }
            };
            row["source_count"] = json!(prepared.source_count);
            row["created_count"] = json!(prepared.created_count);
            row["clipped_out_count"] = json!(prepared.clipped_out_count);
            row["clipped_source_count"] = json!(prepared.clipped_source_count);
            row["omitted"] = json!(prepared.omitted);
            row["warnings"] = json!(prepared.warnings);
            row["source_display_diagnostics"] = json!(prepared.source_display_diagnostics);
            row["source_coverage_unknown"] = json!(prepared.source_coverage_unknown);
            row["requires_review"] = json!(prepared.requires_review);
            row["created_ids"] = json!(prepared.created_ids);
            row["status"] = json!("prepared");
            report["rows"][row_index] = row.clone();
            fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap())
                .map_err(|e| e.to_string())?;
            // This is a model harness review of recorded losses, not user approval
            // or native dialog evidence. All effects remain in the new copy.
            prepared.accept_partial_review(true);
            let before = candidate.clone();
            let commands = prepared.confirm_commands(&candidate)?;
            let mut host = ApplicationHost::new(candidate);
            host.dispatch(
                host.context(),
                HostCommand::Apply {
                    request_id: storage::new_document_identity(),
                    commands,
                },
            )?;
            let after = host.document.editor.project.clone();
            if host.document.editor.undo.len() != 1 {
                return Err("Explode did not create exactly one undo record".into());
            }
            if after.elements.len() != original_elements.len() + prepared.created_count {
                return Err("Explode element count does not match the prepared result".into());
            }
            for original in &original_elements {
                if after.elements.iter().find(|e| e.id == original.id) != Some(original) {
                    return Err(format!(
                        "Original element {} changed during explode",
                        original.id
                    ));
                }
            }
            for id in &prepared.created_ids {
                if !after.elements.iter().any(|e| {
                    e.id == *id
                        && e.worksheet == Some(expected.worksheet)
                        && matches!(e.shape, Shape::Drafting { .. })
                }) {
                    return Err(format!(
                        "Exploded element {id} is missing, in the wrong worksheet or not native 2D"
                    ));
                }
            }
            if after.drawings.cad_underlays != before.drawings.cad_underlays
                || after.drawings.cad_sources != before.drawings.cad_sources
            {
                return Err("Explode changed the preserved source drawing or placement".into());
            }
            host.dispatch(host.context(), HostCommand::Undo)?;
            if host.document.editor.project != before {
                return Err(
                    "One Undo did not restore the exact layers, source, underlays and elements"
                        .into(),
                );
            }
            host.dispatch(host.context(), HostCommand::Redo)?;
            if host.document.editor.project != after {
                return Err("Redo did not restore the exact exploded project".into());
            }
            let saved = output.join(format!("底图-{}-分解保护副本.openarchi.json", expected.id));
            if saved.exists() {
                return Err("Refusing to overwrite an existing protected output".into());
            }
            storage::save(&host.document.editor.project, &saved)?;
            let mut fresh_editor = Editor::new(storage::load(&saved)?);
            fresh_editor.switch_worksheet(Some(expected.worksheet));
            let reopened = fresh_editor.project;
            row["reopen_view_entry"] = json!(
                "Editor.switch_worksheet; runtime scope is not serialized by the model-only save"
            );
            if reopened.elements != after.elements
                || reopened.layers != after.layers
                || reopened.drawings.cad_underlays != after.drawings.cad_underlays
                || reopened.plan_options.active_worksheet != Some(expected.worksheet)
            {
                return Err("Independent reopen did not preserve native elements, layers, worksheet and drawing placement".into());
            }
            let source_identities =
                |p: &Project| {
                    p.drawings.cad_sources.iter().map(|s|json!({
                "id":s.id,"name":s.name,"original":s.original.sha256,"dxf":s.dxf.sha256,
                "parsed":s.parsed.sha256,"report":s.report,
            })).collect::<Vec<Value>>()
                };
            if source_identities(&reopened) != source_identities(&after)
                || reopened
                    .drawings
                    .cad_sources
                    .iter()
                    .any(|s| s.load_error.is_some() || s.data.is_none())
            {
                return Err(
                    "Independent reopen did not preserve and load the frozen CAD source identities"
                        .into(),
                );
            }
            row["output"] = json!(saved);
            row["output_sha256"] = json!(openarchi_core::drawings::digest(
                &fs::read(&saved).map_err(|e| e.to_string())?
            ));
            row["status"] = json!("passed");
            row["original_elements_unchanged"] = json!(true);
            row["one_undo_exact_restore"] = json!(true);
            row["redo_exact_restore"] = json!(true);
            row["independent_reopen"] = json!("passed");
            report["rows"][row_index] = row;
            fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }));
    let mut result = match run {
        Ok(result) => result,
        Err(payload) => Err(payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "Panic during protected CAD integration".into())),
    };
    let after_hash = fs::read(&input).map(|bytes| openarchi_core::drawings::digest(&bytes));
    report["input_sha256_after"] = json!(after_hash.as_ref().ok());
    if after_hash.as_ref().ok() != Some(&input_hash) {
        result = Err("Protected input file changed during the check".into());
    }
    let mut assets_unchanged = true;
    for (path, hash) in &assets {
        if fs::read(path)
            .map(|bytes| openarchi_core::drawings::digest(&bytes))
            .as_ref()
            .ok()
            != Some(hash)
        {
            assets_unchanged = false;
        }
    }
    report["frozen_input_assets_checked"] = json!(assets.len());
    report["all_frozen_input_assets_verified"] = json!(assets_verified);
    report["frozen_input_assets_unchanged"] = if assets_verified {
        json!(assets_unchanged)
    } else {
        Value::Null
    };
    if !assets_unchanged {
        result = Err("Protected frozen input assets changed during the check".into());
    }
    report["status"] = json!(if result.is_ok() { "passed" } else { "failed" });
    if let Err(error) = &result {
        report["error"] = json!(error);
    }
    fs::write(&report_path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!("protected CAD report={}", report_path.display());
    assert!(
        result.is_ok(),
        "{}; evidence kept at {}",
        result.unwrap_err(),
        report_path.display()
    );
}

#[test]
fn historic_point_and_solid_display_diagnostics_are_separate_from_native_explode_losses() {
    let fixture = Fixture::new();
    let point = "0\nPOINT\n5\nP\n8\nSurvey\n10\n50000\n20\n70000\n";
    let solid = "0\nSOLID\n5\nS\n8\nFill\n10\n50000\n20\n70000\n11\n52000\n21\n70000\n12\n50000\n22\n72000\n13\n50000\n23\n72000\n";
    let mut project = fixture.project(&format!("{LINE}{point}{solid}"), "");
    let source = &mut project.drawings.cad_sources[0];
    source.report.omitted.insert("POINT".into(), 1);
    source.report.warnings.insert(
        "SOLID and TRACE fills are shown as outlines; filled display is not supported".into(),
    );
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.created_count, 3);
    assert!(
        prepared.omitted.is_empty(),
        "historic display loss must not claim the converted native point was omitted"
    );
    assert_eq!(prepared.source_display_diagnostics.omitted["POINT"], 1);
    assert!(
        !prepared
            .warnings
            .iter()
            .any(|w| w.contains("filled display is not supported"))
    );
    assert!(
        prepared
            .source_display_diagnostics
            .warnings
            .iter()
            .any(|w| w.contains("filled display is not supported"))
    );
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    assert!(host.document.editor.project.elements.iter().any(|e|matches!(e.shape,Shape::Drafting{ref spec} if matches!(spec.geometry,DraftingGeometry::Point{..}))));
    assert!(host.document.editor.project.elements.iter().any(|e|matches!(e.shape,Shape::Drafting{ref spec} if matches!(spec.geometry,DraftingGeometry::Fill{..}))));
}

#[test]
fn unknown_dwg_provider_coverage_requires_preserving_original_without_inventing_native_loss_counts()
{
    let fixture = Fixture::new();
    let mut project = fixture.project(LINE, "");
    project.drawings.cad_sources[0].linked_path = fixture.0.join("source.dwg");
    let prepared = prepare(
        &project,
        &ExplodeOptions {
            keep_original: false,
            ..options()
        },
    );
    assert!(prepared.omitted.is_empty());
    assert!(prepared.source_coverage_unknown);
    assert!(
        prepared
            .confirm_commands(&project)
            .unwrap_err()
            .contains("source conversion coverage is unverified")
    );
    let prepared = prepare(&project, &options());
    assert!(prepared.confirm_commands(&project).is_ok());
}

fn source_frame(
    project: &mut Project,
    points: Vec<Point>,
    arcs: Vec<Option<openarchi_core::model::ArcSegment>>,
) {
    project.drawings.cad_underlays[0].frame =
        Some(openarchi_core::cad_frame::CadFrame { points, arcs });
}
fn source_rectangle(project: &mut Project, bounds: [f64; 4]) {
    project.drawings.cad_underlays[0].frame =
        Some(openarchi_core::cad_frame::CadFrame::rectangle(bounds));
}
fn native_specs(project: &Project) -> Vec<&openarchi_core::drafting::DraftingSpec> {
    project
        .elements
        .iter()
        .filter_map(|e| {
            if let Shape::Drafting { spec } = &e.shape {
                Some(spec)
            } else {
                None
            }
        })
        .collect()
}
fn hatch(rings: &[Vec<[f64; 2]>]) -> String {
    let mut out = format!("0\nHATCH\n5\nH\n8\nFill\n70\n1\n91\n{}\n", rings.len());
    for ring in rings {
        out.push_str(&format!("92\n2\n72\n0\n73\n1\n93\n{}\n", ring.len()));
        for p in ring {
            out.push_str(&format!("10\n{}\n20\n{}\n", p[0], p[1]));
        }
        out.push_str("97\n0\n");
    }
    out
}
fn u_frame() -> Vec<Point> {
    [
        [0., 0.],
        [3000., 0.],
        [3000., 3000.],
        [2000., 3000.],
        [2000., 1000.],
        [1000., 1000.],
        [1000., 3000.],
        [0., 3000.],
        [0., 0.],
    ]
    .map(|p| Point::new(50000. + p[0], 70000. + p[1]))
    .to_vec()
}

#[test]
fn drawing_frame_explode_cuts_source_lines_and_keeps_exact_arc_parameters() {
    let fixture = Fixture::new();
    let entities = "0\nLINE\n5\nL\n8\nSurvey\n10\n49500\n20\n70500\n11\n51500\n21\n70500\n0\nARC\n5\nA\n8\nSurvey\n10\n50000\n20\n70000\n40\n1000\n50\n0\n51\n180\n0\nLINE\n5\nO\n8\nSurvey\n10\n50000\n20\n72000\n11\n51000\n21\n72000\n";
    let mut project = fixture.project(entities, "");
    source_rectangle(&mut project, [50000., 70000., 51000., 71000.]);
    let before = project.clone();
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.created_count, 2);
    assert_eq!(prepared.clipped_out_count, 1);
    assert_eq!(prepared.clipped_source_count, 2);
    assert!(prepared.omitted.is_empty());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    let specs = native_specs(&host.document.editor.project);
    let DraftingGeometry::Path { points, arcs } = &specs[0].geometry else {
        panic!()
    };
    assert_eq!(points.len(), 2);
    assert!(arcs.iter().all(Option::is_none));
    assert!(points[0].distance(Point::new(2.5, 4.)) < 1e-9);
    assert!(points[1].distance(Point::new(2.5, 5.)) < 1e-9);
    let DraftingGeometry::Path { points, arcs } = &specs[1].geometry else {
        panic!()
    };
    assert_eq!(points.len(), 2);
    assert_eq!(arcs.len(), 1);
    let arc = arcs[0].unwrap();
    assert!((arc.radius - 1.).abs() < 1e-9);
    assert!(!arc.clockwise && !arc.large_arc);
    assert!((specs[1].snapshot(0.).unwrap().length_m - std::f64::consts::FRAC_PI_2).abs() < 1e-8);
    assert_eq!(host.document.editor.project.drawings, before.drawings);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
}

#[test]
fn concave_drawing_frame_creates_separate_exact_paths_in_one_atomic_explode() {
    let fixture = Fixture::new();
    let line = "0\nLINE\n5\nL\n8\nSurvey\n10\n49000\n20\n72000\n11\n54000\n21\n72000\n";
    let mut project = fixture.project(line, "");
    source_frame(&mut project, u_frame(), vec![]);
    let before = project.clone();
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.source_count, 1);
    assert_eq!(prepared.created_count, 2);
    assert_eq!(prepared.clipped_source_count, 1);
    assert_eq!(prepared.clipped_out_count, 0);
    assert!(prepared.omitted.is_empty());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    let specs = native_specs(&host.document.editor.project);
    assert_eq!(specs.len(), 2);
    let expected = [
        (Point::new(1., 4.), Point::new(1., 5.)),
        (Point::new(1., 6.), Point::new(1., 7.)),
    ];
    for (spec, (a, b)) in specs.iter().zip(expected) {
        let DraftingGeometry::Path { points, arcs } = &spec.geometry else {
            panic!()
        };
        assert_eq!(points.len(), 2);
        assert!(arcs.iter().all(Option::is_none));
        assert!(points[0].distance(a) < 1e-9 && points[1].distance(b) < 1e-9);
    }
    assert_eq!(host.document.editor.undo.len(), 1);
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    let after = host.document.editor.project.clone();
    let saved = fixture.0.join("frame-paths.json");
    storage::save(&after, &saved).unwrap();
    let reopened = storage::load(&saved).unwrap();
    assert_eq!(reopened.elements, after.elements);
    assert_eq!(
        reopened.drawings.cad_underlays,
        after.drawings.cad_underlays
    );
}

#[test]
fn straight_drawing_frame_clips_fills_with_holes_and_opens_cut_holes() {
    let fixture = Fixture::new();
    let fill = hatch(&[
        vec![
            [50000., 70000.],
            [54000., 70000.],
            [54000., 74000.],
            [50000., 74000.],
        ],
        vec![
            [51000., 71000.],
            [52000., 71000.],
            [52000., 72000.],
            [51000., 72000.],
        ],
    ]);
    for (bounds, area, rings_count) in [
        ([50000., 70000., 52500., 74000.], 9., 2),
        ([51500., 70000., 54000., 74000.], 9.5, 1),
    ] {
        let mut project = fixture.project(&fill, "");
        source_rectangle(&mut project, bounds);
        let prepared = prepare(&project, &options());
        assert_eq!(prepared.created_count, 1);
        assert!(prepared.omitted.is_empty());
        assert_eq!(prepared.clipped_source_count, 1);
        let mut host = ApplicationHost::new(project);
        dispatch(&mut host, &prepared);
        let specs = native_specs(&host.document.editor.project);
        let DraftingGeometry::Fill { rings } = &specs[0].geometry else {
            panic!()
        };
        assert_eq!(rings.len(), rings_count);
        assert!((specs[0].snapshot(0.).unwrap().area_m2 - area).abs() < 1e-7);
    }
}

#[test]
fn concave_drawing_frame_keeps_disconnected_fill_regions_instead_of_connecting_them() {
    let fixture = Fixture::new();
    let fill = hatch(&[vec![
        [50000., 72000.],
        [53000., 72000.],
        [53000., 73000.],
        [50000., 73000.],
    ]]);
    let mut project = fixture.project(&fill, "");
    source_frame(&mut project, u_frame(), vec![]);
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.created_count, 2);
    assert!(prepared.omitted.is_empty());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    let specs = native_specs(&host.document.editor.project);
    assert_eq!(specs.len(), 2);
    let area = specs
        .iter()
        .map(|s| s.snapshot(0.).unwrap().area_m2)
        .sum::<f64>();
    assert!((area - 2.).abs() < 1e-7);
}

#[test]
fn drawing_frame_text_outside_is_filtered_and_partial_text_requires_explicit_omission_review() {
    let fixture = Fixture::new();
    let mut entities = String::new();
    for (id, x, y) in [
        ("I", 50100., 70100.),
        ("O", 55000., 75000.),
        ("P", 53900., 70100.),
    ] {
        entities.push_str(&format!(
            "0\nTEXT\n5\n{id}\n8\nText\n10\n{x}\n20\n{y}\n40\n500\n1\nA\n"
        ));
    }
    let mut project = fixture.project(&entities, "");
    source_rectangle(&mut project, [50000., 70000., 54000., 74000.]);
    let mut prepared = prepare(&project, &ExplodeOptions::default());
    assert_eq!(prepared.created_count, 1);
    assert_eq!(prepared.clipped_out_count, 1);
    assert_eq!(
        prepared.omitted["Partially clipped CAD text cannot be exploded without changing the text"],
        1
    );
    assert!(prepared.confirm_commands(&project).is_err());
    prepared.accept_partial_review(true);
    assert!(prepared.confirm_commands(&project).is_ok());
    let no_original = prepare(
        &project,
        &ExplodeOptions {
            keep_original: false,
            ..options()
        },
    );
    assert!(no_original.confirm_commands(&project).is_err());
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    assert_eq!(native_specs(&host.document.editor.project).len(), 1);
}

#[test]
fn curved_drawing_frame_keeps_inside_fills_and_reports_partial_curved_fill_without_flattening() {
    use openarchi_core::model::ArcSegment;
    let fixture = Fixture::new();
    let inside = hatch(&[vec![
        [49500., 69500.],
        [50500., 69500.],
        [50500., 70500.],
        [49500., 70500.],
    ]]);
    let mut partial = hatch(&[vec![
        [49000., 69000.],
        [53000., 69000.],
        [53000., 73000.],
        [49000., 73000.],
    ]]);
    partial = partial.replace("5\nH\n", "5\nH2\n");
    let mut project = fixture.project(&format!("{inside}{partial}"), "");
    source_frame(
        &mut project,
        vec![
            Point::new(52000., 70000.),
            Point::new(48000., 70000.),
            Point::new(52000., 70000.),
        ],
        vec![
            Some(ArcSegment {
                radius: 2000.,
                clockwise: false,
                large_arc: false
            });
            2
        ],
    );
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.created_count, 1);
    assert_eq!(
        prepared.omitted["Partially clipped fills with curved CAD frames cannot be exploded without flattening"],
        1
    );
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    let specs = native_specs(&host.document.editor.project);
    assert_eq!(specs.len(), 1);
    assert!((specs[0].snapshot(0.).unwrap().area_m2 - 1.).abs() < 1e-7);
}

#[test]
fn changing_drawing_frame_invalidates_an_existing_explode_preview() {
    let fixture = Fixture::new();
    let mut project = fixture.project(LINE, "");
    source_rectangle(&mut project, [49900., 69900., 51000., 71000.]);
    let prepared = prepare(&project, &options());
    source_rectangle(&mut project, [49900., 69900., 52000., 72000.]);
    assert!(
        prepared
            .confirm_commands(&project)
            .unwrap_err()
            .contains("stale")
    );
}

#[test]
fn rotated_remote_drawing_frame_recovers_analytic_fill_vertices_from_boolean_topology() {
    let fixture = Fixture::new();
    let anchor = Point::new(1_000_000_000.125, 2_000_000_000.375);
    let source_point = |x: f64, y: f64| {
        let (sin, cos) = 23.7_f64.to_radians().sin_cos();
        Point::new(anchor.x + x * cos - y * sin, anchor.y + x * sin + y * cos)
    };
    let outer = [
        (-1000., -1000.),
        (3000., -1000.),
        (3000., 1500.),
        (-1000., 1500.),
    ]
    .map(|(x, y)| source_point(x, y));
    let fill = hatch(&[outer.iter().map(|p| [p.x, p.y]).collect()]);
    let mut project = fixture.project(&fill, "");
    let transform = &mut project.drawings.cad_underlays[0].transform;
    transform.anchor = [anchor.x, anchor.y];
    transform.angle = 37.2;
    let mut frame = [(0., 0.), (2000., 0.), (2000., 3000.), (0., 3000.), (0., 0.)]
        .map(|(x, y)| source_point(x, y))
        .to_vec();
    // Keep the repeated closure bit-identical even at large source offsets.
    frame[4] = frame[0];
    source_frame(&mut project, frame, vec![]);
    let prepared = prepare(&project, &options());
    assert_eq!(prepared.created_count, 1);
    assert_eq!(prepared.clipped_source_count, 1);
    assert!(prepared.omitted.is_empty(), "{:?}", prepared.omitted);
    let mut host = ApplicationHost::new(project);
    dispatch(&mut host, &prepared);
    let specs = native_specs(&host.document.editor.project);
    let DraftingGeometry::Fill { rings } = &specs[0].geometry else {
        panic!()
    };
    assert_eq!(rings.len(), 1);
    let area = specs[0].snapshot(0.).unwrap().area_m2;
    let source_coordinate_ulp_m = 2_f64.powi(30 - 52) * 0.001;
    assert!(
        (area - 3.).abs() < 1e-8,
        "area={area:.17}, expected=3, delta={:.17e}, source_coordinate_ulp_m={source_coordinate_ulp_m:.17e}",
        area - 3.
    );
    let expected = [(0., 0.), (2000., 0.), (2000., 1500.), (0., 1500.)].map(|(x, y)| {
        let p = source_point(x, y);
        let (sin, cos) = 37.2_f64.to_radians().sin_cos();
        let x = (p.x - anchor.x) * 0.001;
        let y = (p.y - anchor.y) * 0.001;
        Point::new(3. + x * cos - y * sin, 4. + x * sin + y * cos)
    });
    assert!(
        rings[0]
            .iter()
            .all(|p| expected.iter().any(|q| p.distance(*q) < 1e-9))
    );
}

#[test]
fn fully_unsupported_frame_explode_still_reports_omissions_and_cannot_commit_empty_transaction() {
    let fixture = Fixture::new();
    let text = "0\nTEXT\n5\nP\n8\nText\n10\n53900\n20\n70100\n40\n500\n1\nA\n";
    let mut project = fixture.project(text, "");
    source_rectangle(&mut project, [50000., 70000., 54000., 74000.]);
    let before = project.clone();
    let mut prepared = prepare(&project, &ExplodeOptions::default());
    assert_eq!(prepared.source_count, 1);
    assert_eq!(prepared.created_count, 0);
    assert_eq!(prepared.omitted.values().sum::<usize>(), 1);
    assert!(prepared.commands().is_empty());
    prepared.accept_partial_review(true);
    assert!(
        prepared
            .confirm_commands(&project)
            .unwrap_err()
            .contains("No visible CAD")
    );
    assert_eq!(project, before);
}
