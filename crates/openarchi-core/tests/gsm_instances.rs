use openarchi_core::{
    automation_registry::NativeBatch,
    editor::Editor,
    gsm::{
        self,
        instance::{Bundle, Instance},
        source::SourceIdentity,
    },
    model::{Point, Project, Shape},
};
use std::{collections::BTreeMap, sync::Arc};

fn instance() -> Instance {
    let definition=gsm::parse_xml("Original parametric table",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000010"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length><Length Name="B"><Value>1</Value></Length><Length Name="height"><Value>0.8</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[ADD 0,0,height-0.1
BLOCK A,B,0.1
DEL 1
BLOCK 0.1,0.1,height-0.1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,B
HOTSPOT2 0,0]]></Script_2D></Symbol>"#).unwrap();
    Instance {
        material_bindings: Default::default(),
        random_seed: 0,
        bundle: Arc::new(
            Bundle::new(
                definition,
                BTreeMap::new(),
                SourceIdentity {
                    path: "original-test.gsm".into(),
                    sha256: "authored-test".into(),
                    converter_path: "not-required-for-reopening".into(),
                    converter_sha256: "none".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: BTreeMap::new(),
        position: Point::new(3., 4.),
        rotation_degrees: 90.,
        bottom_offset: 0.5,
    }
}
fn batch(instance: Instance) -> NativeBatch {
    serde_json::from_value(serde_json::json!({"version":1,"creates":[{"name":"table","story":0,"layer":0,"material":"timber","geometry":{"type":"gsm_object","instance":instance}}]})).unwrap()
}

#[test]
fn rnd_instances_keep_server_seed_through_preview_edits_copy_history_and_json_reopen() {
    use openarchi_core::{command::ModelCommand, editing::EditCommand};
    fn get(project: &Project, id: u64) -> &Instance {
        let Shape::GsmObject { spec } =
            &project.elements.iter().find(|e| e.id == id).unwrap().shape
        else {
            panic!("GSM instance required")
        };
        spec
    }
    fn geometry(project: &Project) -> BTreeMap<u64, gsm::instance::Derived> {
        project
            .elements
            .iter()
            .map(|element| {
                (
                    element.id,
                    get(project, element.id)
                        .snapshot(element.id, project.elevation(element.story))
                        .unwrap(),
                )
            })
            .collect()
    }
    fn width(result: &gsm::Evaluation) -> f64 {
        result
            .triangles_m
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max)
    }
    let definition = gsm::parse_xml("Authored seeded block", r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000031"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[w=A*(0.5+rnd(0.5))
d=0.5+rnd(0.5)
BLOCK w,d,0.2]]></Script_3D><Script_2D><![CDATA[w=A*(0.5+rnd(0.5))
d=0.5+rnd(0.5)
RECT2 0,0,w,d]]></Script_2D></Symbol>"#).unwrap();
    let supplied = Instance {
        material_bindings: Default::default(),
        random_seed: 777,
        bundle: Arc::new(
            Bundle::new(
                definition,
                Default::default(),
                SourceIdentity {
                    path: "authored-random.gsm".into(),
                    sha256: "authored-fixture".into(),
                    converter_path: "unused".into(),
                    converter_sha256: "unused".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: Default::default(),
        position: Point::default(),
        rotation_degrees: 0.,
        bottom_offset: 0.,
    };
    let creates:NativeBatch = serde_json::from_value(serde_json::json!({"version":1,"creates":[
        {"name":"first","story":0,"layer":0,"material":"timber","geometry":{"type":"gsm_object","instance":supplied}},
        {"name":"second","story":0,"layer":0,"material":"timber","geometry":{"type":"gsm_object","instance":supplied}}
    ]})).unwrap();
    let mut editor = Editor::new(Project::default());
    let mut checkpoints = vec![editor.project.clone()];
    let lowered = creates.lower(&editor).unwrap();
    let preview = editor
        .prepare_batch_change(editor.revision, &lowered)
        .unwrap();
    let repeated = editor
        .prepare_batch_change(editor.revision, &lowered)
        .unwrap();
    assert_eq!(editor.project, checkpoints[0], "preparation is uncommitted");
    assert_eq!(
        preview.project(),
        repeated.project(),
        "fresh candidate sessions use the original document seed context"
    );
    assert_eq!(geometry(preview.project()), geometry(repeated.project()));
    let proposed = preview.project().clone();
    let proposed_geometry = geometry(&proposed);
    let receipt = editor.commit_change("random-pair", &preview).unwrap();
    assert_eq!(editor.project, proposed);
    assert_eq!(
        geometry(&editor.project),
        proposed_geometry,
        "commit cannot reroll the reviewed geometry"
    );
    assert_eq!(receipt.changed_ids.len(), 2);
    let first = receipt.changed_ids[0];
    let second = receipt.changed_ids[1];
    for id in [first, second] {
        assert_eq!(
            get(&editor.project, id).random_seed,
            gsm::tool::instance_random_seed(editor.project_identity(), id)
        );
        assert_ne!(get(&editor.project, id).random_seed, 0);
    }
    let first_spec = get(&editor.project, first).clone();
    let second_spec = get(&editor.project, second).clone();
    let first_evaluation = first_spec.evaluate().unwrap();
    assert_ne!(first_spec.random_seed, second_spec.random_seed);
    assert_ne!(
        first_evaluation.triangles_m,
        second_spec.evaluate().unwrap().triangles_m,
        "different instance patterns cannot be a transform of one cached random result"
    );
    let mut alternate = first_spec.clone();
    alternate.random_seed = second_spec.random_seed;
    assert_ne!(
        first_spec.snapshot(first, 0.).unwrap().identity,
        alternate.snapshot(first, 0.).unwrap().identity,
        "random context belongs in derivation identity"
    );
    checkpoints.push(editor.project.clone());

    editor.set_selection(vec![first]);
    editor
        .edit(EditCommand::Transform {
            offset: Point::new(1., 2.),
            origin: Point::default(),
            angle: 0.,
            scale: 1.,
            mirror: false,
            copies: 0,
        })
        .unwrap();
    let mut expected_move = first_spec.clone();
    expected_move.position = Point::new(1., 2.);
    assert_eq!(get(&editor.project, first), &expected_move);
    assert_eq!(
        get(&editor.project, first).evaluate().unwrap(),
        first_evaluation,
        "moving cannot reroll local geometry"
    );
    checkpoints.push(editor.project.clone());

    let mut edited = editor
        .project
        .elements
        .iter()
        .find(|e| e.id == first)
        .unwrap()
        .clone();
    let Shape::GsmObject { spec } = &mut edited.shape else {
        panic!()
    };
    spec.parameters.insert("a".into(), 3.25);
    spec.random_seed = second_spec.random_seed;
    editor
        .apply(ModelCommand::UpdateElement { element: edited })
        .unwrap();
    let updated = get(&editor.project, first).clone();
    assert_eq!(
        updated.random_seed, first_spec.random_seed,
        "updates preserve the existing server seed even if the request supplies another"
    );
    assert!(
        (width(&updated.evaluate().unwrap()) / width(&first_evaluation) - 3.25 / 2.).abs() < 1e-12
    );
    assert_eq!(
        get(&editor.project, second),
        &second_spec,
        "editing first cannot change second parameters or random geometry"
    );
    checkpoints.push(editor.project.clone());

    editor.set_selection(vec![first]);
    editor
        .edit(EditCommand::Transform {
            offset: Point::new(4., 0.),
            origin: Point::default(),
            angle: 0.,
            scale: 1.,
            mirror: false,
            copies: 1,
        })
        .unwrap();
    let copy = editor.selection_ids()[0];
    assert!(![first, second].contains(&copy));
    let copy_spec = get(&editor.project, copy).clone();
    assert_eq!(
        copy_spec.random_seed,
        gsm::tool::instance_random_seed(editor.project_identity(), copy)
    );
    assert_ne!(copy_spec.random_seed, updated.random_seed);
    assert_eq!(copy_spec.parameters, updated.parameters);
    assert_ne!(
        copy_spec.evaluate().unwrap().triangles_m,
        updated.evaluate().unwrap().triangles_m
    );
    checkpoints.push(editor.project.clone());

    assert_eq!(editor.copy_selection(), 1);
    assert_eq!(editor.paste(Point::new(4., 0.)), 1);
    let pasted = editor.selection_ids()[0];
    assert!(![first, second, copy].contains(&pasted));
    let pasted_spec = get(&editor.project, pasted);
    assert_eq!(
        pasted_spec.random_seed,
        gsm::tool::instance_random_seed(editor.project_identity(), pasted)
    );
    assert_ne!(pasted_spec.random_seed, copy_spec.random_seed);
    assert_eq!(pasted_spec.parameters, copy_spec.parameters);
    assert_ne!(
        pasted_spec.evaluate().unwrap().triangles_m,
        copy_spec.evaluate().unwrap().triangles_m
    );
    checkpoints.push(editor.project.clone());
    assert_eq!(editor.undo.len(), checkpoints.len() - 1);
    let accepted_geometry = geometry(&editor.project);
    for expected in checkpoints[..checkpoints.len() - 1].iter().rev() {
        editor.undo();
        assert_eq!(&editor.project, expected);
        assert_eq!(geometry(&editor.project), geometry(expected));
    }
    for expected in &checkpoints[1..] {
        editor.redo();
        assert_eq!(&editor.project, expected);
        assert_eq!(geometry(&editor.project), geometry(expected));
    }
    assert_eq!(geometry(&editor.project), accepted_geometry);

    let root = std::path::PathBuf::from("/tmp").join(format!(
        "oa-rnd-{}",
        &openarchi_core::storage::new_document_identity()[..12]
    ));
    std::fs::create_dir(&root).unwrap();
    let saved = root.join("seeded-instances.openarchi.json");
    openarchi_core::storage::save_document(&editor.project, &saved, editor.project_identity())
        .unwrap();
    let reopened = Editor::from_stored_document(&saved).unwrap();
    assert_eq!(reopened.project, editor.project);
    assert_eq!(reopened.project_identity(), editor.project_identity());
    assert_eq!(geometry(&reopened.project), accepted_geometry);
    for element in &reopened.project.elements {
        assert_eq!(
            get(&reopened.project, element.id).evaluate().unwrap(),
            get(&editor.project, element.id).evaluate().unwrap()
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn native_object_is_parametric_selectable_undoable_and_portable_without_source() {
    let mut editor = Editor::new(Project::default());
    let original = editor.project.clone();
    let a = instance();
    let key = a.bundle.identity().to_owned();
    let prepared = editor
        .prepare_batch_change(0, &batch(a.clone()).lower(&editor).unwrap())
        .unwrap();
    assert_eq!(editor.project, original);
    let receipt = editor.commit_change("gsm-original", &prepared).unwrap();
    let id = receipt.changed_ids[0];
    let object = editor.project.elements.iter().find(|e| e.id == id).unwrap();
    let Shape::GsmObject { spec } = &object.shape else {
        panic!("No static proxy allowed")
    };
    let g = spec.snapshot(id, 0.).unwrap();
    assert_eq!(g.mesh.triangles.len(), 24);
    assert_eq!(g.plan_lines.len(), 4);
    assert!((g.bounds[0].x - 2.).abs() < 1e-10);
    assert!((g.bounds[1].y - 6.).abs() < 1e-10);
    assert!((g.bounds[1].z - 1.3).abs() < 1e-10);
    let source = openarchi_core::derivation_cache::GeometrySource::GsmObject(g.clone());
    assert!(
        source
            .ray_hit(
                glam::DVec3::new(2.5, 5., 5.),
                glam::DVec3::NEG_Z,
                None,
                None
            )
            .unwrap()
            .is_some()
    );
    assert_eq!(g.clipped(None, None).unwrap().triangles.len(), 24);
    let serialized = serde_json::to_string(&editor.project).unwrap();
    assert!(!serialized.contains("triangles_m"));
    let restored: Project = serde_json::from_str(&serialized).unwrap();
    restored.validate().unwrap();
    use openarchi_core::model::ModelAdapter;
    let exported = openarchi_core::storage::JsonAdapter
        .export(&restored)
        .unwrap();
    let mut disk: serde_json::Value = serde_json::from_slice(&exported).unwrap();
    assert_eq!(disk["schema_version"], 45);
    assert_eq!(
        openarchi_core::storage::JsonAdapter
            .import(&exported)
            .unwrap(),
        restored
    );
    disk["schema_version"] = serde_json::json!(2);
    assert!(
        openarchi_core::storage::JsonAdapter
            .import(&serde_json::to_vec(&disk).unwrap())
            .is_err()
    );
    let Shape::GsmObject { spec } = &restored.elements.iter().find(|e| e.id == id).unwrap().shape
    else {
        panic!()
    };
    assert_eq!(spec.bundle.identity(), key);
    assert_eq!(spec.snapshot(id, 0.).unwrap(), g);
    let mut taller = spec.clone();
    taller.parameters.insert("height".into(), 1.2);
    assert!((taller.snapshot(id, 0.).unwrap().bounds[1].z - 1.7).abs() < 1e-10);
    assert_eq!(spec.parameters, BTreeMap::new());
    editor.undo();
    assert_eq!(editor.project, original);
    editor.redo();
    assert_eq!(editor.project, restored);
}
#[test]
fn unsupported_and_illegal_parameters_do_not_submit_partial_instances() {
    let editor = Editor::new(Project::default());
    let baseline = editor.project.clone();
    let mut bad = instance();
    bad.parameters.insert("height".into(), -2.);
    assert!(batch(bad).lower(&editor).is_err());
    let mut huge = instance();
    huge.parameters.insert("A".into(), 1e200);
    assert!(huge.validate().is_err());
    let mut huge_plan = instance();
    let mut definition = huge_plan.bundle.definition().clone();
    definition
        .scripts
        .insert("Script_2D".into(), "LINE2 1e200,0,0,0".into());
    huge_plan.bundle = Arc::new(
        Bundle::new(
            definition,
            Default::default(),
            huge_plan.bundle.source().clone(),
        )
        .unwrap(),
    );
    assert!(huge_plan.validate().is_err());
    let mut uppercase = serde_json::to_value(instance()).unwrap();
    uppercase["parameters"] = serde_json::json!({"A":3.});
    let normalized: Instance = serde_json::from_value(uppercase.clone()).unwrap();
    assert_eq!(normalized.parameters["a"], 3.);
    assert!(normalized.validate().is_ok());
    uppercase["parameters"]["a"] = serde_json::json!(4.);
    assert!(serde_json::from_value::<Instance>(uppercase).is_err());
    assert_eq!(editor.project, baseline);
    let mut bad = instance();
    bad.parameters.insert("unknown".into(), 1.);
    assert!(batch(bad).lower(&editor).is_err());
    assert!(openarchi_core::automation_registry::describe("gsm_object").is_some());
    assert!(openarchi_core::automation_registry::describe("inspect_gsm_library").is_some());
}

#[test]
fn common_move_rotate_copy_elevate_preserve_object_parameters_and_reject_scaling() {
    use openarchi_core::editing::EditCommand;
    let mut editor = Editor::new(Project::default());
    let p = editor
        .prepare_batch_change(0, &batch(instance()).lower(&editor).unwrap())
        .unwrap();
    let id = editor.commit_change("place", &p).unwrap().changed_ids[0];
    editor.set_selection(vec![id]);
    editor
        .edit(EditCommand::Transform {
            offset: Point::new(1., 2.),
            origin: Point::new(0., 0.),
            angle: 90.,
            scale: 1.,
            mirror: false,
            copies: 0,
        })
        .unwrap();
    let get = |e: &Editor| {
        let Shape::GsmObject { spec } = &e
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .shape
        else {
            panic!()
        };
        (**spec).clone()
    };
    let moved = get(&editor);
    assert!((moved.position.x + 3.).abs() < 1e-10);
    assert!((moved.position.y - 5.).abs() < 1e-10);
    assert_eq!(moved.rotation_degrees, 180.);
    assert_eq!(moved.parameters, instance().parameters);
    editor.edit(EditCommand::Elevate(0.2)).unwrap();
    assert!((get(&editor).bottom_offset - 0.7).abs() < 1e-10);
    let before = editor.project.clone();
    assert!(
        editor
            .edit(EditCommand::Transform {
                offset: Point::default(),
                origin: Point::default(),
                angle: 0.,
                scale: 2.,
                mirror: false,
                copies: 0
            })
            .is_err()
    );
    assert_eq!(before, editor.project);
    editor
        .edit(EditCommand::Transform {
            offset: Point::new(5., 0.),
            origin: Point::default(),
            angle: 0.,
            scale: 1.,
            mirror: false,
            copies: 1,
        })
        .unwrap();
    assert_eq!(
        editor
            .project
            .elements
            .iter()
            .filter(|e| matches!(e.shape, Shape::GsmObject { .. }))
            .count(),
        2
    );
    editor.undo();
    assert_eq!(editor.project, before);
}

#[test]
fn plan_picking_and_snapping_follow_script_symbol_instead_of_model_bounds() {
    let mut spec = instance();
    spec.position = Point::default();
    spec.rotation_degrees = 0.;
    let mut definition = spec.bundle.definition().clone();
    definition
        .scripts
        .insert("Script_2D".into(), "LINE2 10,10,12,10".into());
    spec.bundle = Arc::new(
        Bundle::new(definition, Default::default(), spec.bundle.source().clone()).unwrap(),
    );
    let mut project = Project::default();
    let id = project.add(
        0,
        openarchi_core::model::Material::Timber,
        Shape::GsmObject {
            spec: Box::new(spec),
        },
    );
    assert_eq!(
        openarchi_core::geometry::hit_plan(&project, 0, Point::new(11., 10.), 0.01),
        Some(id)
    );
    assert_eq!(
        openarchi_core::geometry::hit_plan(&project, 0, Point::new(1., 0.), 0.01),
        None
    );
    let points = openarchi_core::geometry::element_snap_points(&project, &project.elements[0], 0);
    assert!(points.iter().any(|(p, _)| *p == Point::new(10., 10.)));
    assert!(!points.iter().any(|(p, _)| *p == Point::new(2., 1.)));
}

#[test]
fn library_source_settings_and_definition_references_survive_undo_and_reopen() {
    let mut editor = Editor::new(Project::default());
    let s = openarchi_core::gsm::catalog::Registration {
        path: "/explicit/library.gsm".into(),
        converter: "/explicit/LP_XMLConverter".into(),
        converter_sha256: "a".repeat(64),
        dependency_roots: vec!["/explicit/macros".into()],
    };
    let settings: NativeBatch = serde_json::from_value(
        serde_json::json!({"version":1,"edits":[{"operation":"gsm_libraries","sources":[s]}]}),
    )
    .unwrap();
    let p = editor
        .prepare_batch_change(0, &settings.lower(&editor).unwrap())
        .unwrap();
    assert!(editor.project.gsm_libraries.is_empty());
    editor.commit_change("library-source", &p).unwrap();
    let with_source = editor.project.clone();
    editor.undo();
    assert!(editor.project.gsm_libraries.is_empty());
    editor.redo();
    assert_eq!(editor.project, with_source);
    let p = editor
        .prepare_batch_change(editor.revision, &batch(instance()).lower(&editor).unwrap())
        .unwrap();
    editor.commit_change("table", &p).unwrap();
    let encoded = serde_json::to_vec(&editor.project).unwrap();
    let restored: Project = serde_json::from_slice(&encoded).unwrap();
    restored.validate().unwrap();
    let e = Editor::new(restored);
    let id = instance().bundle.identity().to_owned();
    let reference:NativeBatch=serde_json::from_value(serde_json::json!({"version":1,"creates":[{"name":"same_definition","story":0,"layer":0,"material":"timber","geometry":{"type":"gsm_object","instance":{"definition_id":id,"parameters":{"height":1.4},"position":{"x":8,"y":1}}}}]})).unwrap();
    let candidate = e
        .prepare_batch_change(e.revision, &reference.lower(&e).unwrap())
        .unwrap();
    assert_eq!(e.project.elements.len(), 1);
    assert!(serde_json::to_string(&reference).unwrap().len() < 1024);
    drop(candidate);
    let empty = Editor::new(Project::default());
    assert!(
        reference
            .lower(&empty)
            .unwrap_err()
            .contains("DEFINITION_NOT_LOADED")
    );
}
