use openarchi_core::{
    application_host::{ApplicationHost, HostCommand},
    editor::Editor,
    gsm::{
        self,
        instance::{Bundle, Input, Instance},
        tool::Action,
    },
    model::{Material, Point, Project, Shape},
};
use std::sync::Arc;
fn sample() -> Instance {
    let definition=gsm::parse_xml("Authored desk",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000012"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,1]]></Script_2D></Symbol>"#).unwrap();
    Instance {
        material_bindings: Default::default(),
        random_seed: 0,
        bundle: Arc::new(
            Bundle::new(
                definition,
                Default::default(),
                gsm::source::SourceIdentity {
                    path: "authored-desk.gsm".into(),
                    sha256: "authored".into(),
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
    }
}
#[test]
fn copy_gsm_native_plan_preserves_metadata_and_refuses_unrepresented_group_or_order_state() {
    let mut project = Project::default();
    let mut instance = sample();
    instance.position = Point::new(1.5, 2.5);
    instance.rotation_degrees = 27.;
    instance.bottom_offset = 0.7;
    instance.parameters.insert("a".into(), 3.5);
    let id = project.add(
        0,
        Material::Metal,
        Shape::GsmObject {
            spec: Box::new(instance.clone()),
        },
    );
    project.elements[0].name = "手工命名桌子".into();
    let mut editor = Editor::new(project);
    let request:openarchi_core::automation_registry::NativeBatch=serde_json::from_value(serde_json::json!({"version":1,"edits":[{"operation":"copy_gsm","targets":[id],"offset":{"x":2.,"y":-1.},"copies":2}]})).unwrap();
    let before = editor.project.clone();
    let plan = request.lower(&editor).unwrap();
    assert_eq!(plan.creates.len(), 2);
    assert!(plan.edits.is_empty());
    assert_eq!(editor.project, before);
    for (i, c) in plan.creates.iter().enumerate() {
        assert_eq!(c.template.element.id, 0);
        assert_eq!(c.template.element.name, before.elements[0].name);
        assert_eq!(c.template.element.material, before.elements[0].material);
        assert_eq!(c.template.element.layer, before.elements[0].layer);
        let Shape::GsmObject { spec } = &c.template.element.shape else {
            unreachable!()
        };
        assert_eq!(spec.bundle, instance.bundle);
        assert_eq!(spec.parameters, instance.parameters);
        assert_eq!(spec.rotation_degrees, 27.);
        assert_eq!(spec.bottom_offset, 0.7);
        assert_eq!(
            spec.position,
            Point::new(1.5 + 2. * (i + 1) as f64, 2.5 - (i + 1) as f64)
        );
        assert!(spec.random_seed > 0);
    }
    editor.project.edit_state.groups.push(vec![id]);
    assert!(request.lower(&editor).unwrap_err().contains("GROUP"));
    editor.project.edit_state.groups.clear();
    editor.project.edit_state.display_order.insert(id, 7);
    assert!(
        request
            .lower(&editor)
            .unwrap_err()
            .contains("DISPLAY_ORDER")
    );
    editor.project.edit_state.display_order.clear();
    editor.project.edit_state.locked.insert(id);
    assert!(request.lower(&editor).is_err());
}
fn set(host: &mut ApplicationHost, instance: Instance) {
    let g = host.object_tool.generation;
    host.object_settings_action(Action::Set {
        expected_generation: g,
        instance: Input::Embedded(instance),
        story: 0,
    })
    .unwrap();
}
fn accept(host: &mut ApplicationHost) -> Result<(), String> {
    host.object_settings_action(Action::Accept {
        expected_generation: host.object_tool.generation,
    })
}
#[test]
fn defaults_cancel_and_instance_edit_keep_independent_values_with_one_undo() {
    let mut host = ApplicationHost::new(Project::default());
    let mut a = sample();
    let first = host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(a.clone()),
        },
    );
    let second = host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(a.clone()),
        },
    );
    let before = host.document.editor.project.clone();
    let revision = host.context().revision;
    a.random_seed = gsm::tool::instance_random_seed(
        host.document.editor.project_identity(),
        host.document.editor.project.next_id,
    );
    host.object_settings_action(Action::OpenDefaults).unwrap();
    set(&mut host, a.clone());
    accept(&mut host).unwrap();
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.context().revision, revision);
    assert!(host.document.editor.undo.is_empty());
    host.object_settings_action(Action::OpenDefaults).unwrap();
    let mut other = a.clone();
    other.parameters.insert("a".into(), 4.);
    set(&mut host, other.clone());
    let g = host.object_tool.generation;
    assert!(
        host.object_settings_action(Action::Cancel {
            expected_generation: g - 1
        })
        .is_err()
    );
    host.object_settings_action(Action::Cancel {
        expected_generation: g,
    })
    .unwrap();
    assert_eq!(host.object_tool.defaults.as_ref().unwrap().instance, a);
    host.object_settings_action(Action::OpenSelection { element_id: first })
        .unwrap();
    set(&mut host, other);
    accept(&mut host).unwrap();
    assert_eq!(host.document.editor.undo.len(), 1);
    assert_eq!(host.object_tool.defaults.as_ref().unwrap().instance, a);
    assert_eq!(
        host.document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == second),
        before.elements.iter().find(|e| e.id == second)
    );
    let Shape::GsmObject { spec } = &host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == first)
        .unwrap()
        .shape
    else {
        panic!()
    };
    assert_eq!(
        spec.evaluate()
            .unwrap()
            .triangles_m
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(0., f64::max),
        4.
    );
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert_ne!(host.document.editor.project, before);
}
#[test]
fn invalid_parameter_context_changes_and_project_switch_preserve_committed_objects() {
    let mut host = ApplicationHost::new(Project::default());
    let mut a = sample();
    a.random_seed = gsm::tool::instance_random_seed(
        host.document.editor.project_identity(),
        host.document.editor.project.next_id,
    );
    host.object_settings_action(Action::OpenDefaults).unwrap();
    set(&mut host, a.clone());
    accept(&mut host).unwrap();
    let before = host.document.editor.project.clone();
    host.object_settings_action(Action::OpenDefaults).unwrap();
    let mut bad = a.clone();
    bad.parameters.insert("a".into(), -1.);
    set(&mut host, bad);
    assert!(accept(&mut host).is_err());
    assert_eq!(host.object_tool.defaults.as_ref().unwrap().instance, a);
    assert_eq!(host.document.editor.project, before);
    set(&mut host, a);
    host.document.editor.revision += 1;
    assert!(accept(&mut host).is_err());
    host.object_settings_action(Action::Cancel {
        expected_generation: host.object_tool.generation,
    })
    .unwrap();
    host.document.editor = Editor::new(Project::default());
    host.object_tool.sync_document(host.context().session);
    assert!(!host.object_tool.open);
    assert!(host.object_tool.defaults.is_none());
    assert!(host.object_tool.draft.is_none());
}

fn replacement() -> Instance {
    let mut instance = sample();
    let definition=gsm::parse_xml("Authored replacement chair",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000014"><ParamSection><Parameters><Length Name="A"><Value>1.25</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,2,0.5]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,2]]></Script_2D></Symbol>"#).unwrap();
    instance.bundle = Arc::new(
        Bundle::new(
            definition,
            Default::default(),
            instance.bundle.source().clone(),
        )
        .unwrap(),
    );
    instance
}
fn load_replacement(host: &mut ApplicationHost, replacement: Instance) {
    *host.gsm_catalogue.lock().unwrap() = Some(Arc::new(gsm::catalog::Catalogue {
        source: "authored-catalogue".into(),
        entries: vec![gsm::catalog::Entry {
            path: "authored-chair.gsm".into(),
            name: replacement.bundle.definition().name.clone(),
            instance: Some(replacement),
            error: None,
            warnings: vec![],
            parameter_rules: Default::default(),
        }],

        resident: Default::default(),
    }));
}
#[test]
fn choose_definition_is_cancelable_and_replaces_selected_objects_once_preserving_each_placement() {
    use openarchi_core::model::Material;
    let mut host = ApplicationHost::new(Project::default());
    let a = sample();
    let mut b = a.clone();
    b.position = Point::new(11., 7.);
    b.rotation_degrees = 35.;
    b.bottom_offset = 0.4;
    b.parameters.insert("a".into(), 8.);
    b.random_seed = 123;
    let first = host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(a.clone()),
        },
    );
    let second = host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(b.clone()),
        },
    );
    let untouched = host.document.editor.project.add(
        0,
        Material::Timber,
        Shape::GsmObject {
            spec: Box::new(a.clone()),
        },
    );
    host.document
        .editor
        .project
        .elements
        .iter_mut()
        .find(|e| e.id == first)
        .unwrap()
        .name = a.bundle.definition().name.clone();
    host.document
        .editor
        .project
        .elements
        .iter_mut()
        .find(|e| e.id == second)
        .unwrap()
        .name = "User named object".into();
    host.document.editor.set_selection(vec![first, second]);
    let before = host.document.editor.project.clone();
    let revision = host.context().revision;
    let replacement = replacement();
    let key = replacement.bundle.identity().to_owned();
    load_replacement(&mut host, replacement);
    host.object_settings_action(Action::OpenSelection { element_id: first })
        .unwrap();
    assert_eq!(
        host.object_tool.readback(host.context().session)["draft"]["element_ids"],
        serde_json::json!([first, second])
    );
    let generation = host.object_tool.generation;
    assert!(
        host.object_settings_action(Action::ChooseDefinition {
            expected_generation: generation,
            definition_id: "missing".into()
        })
        .is_err()
    );
    assert_eq!(host.object_tool.generation, generation);
    host.object_settings_action(Action::ChooseDefinition {
        expected_generation: generation,
        definition_id: key.clone(),
    })
    .unwrap();
    assert_eq!(host.document.editor.project, before);
    assert_eq!(host.context().revision, revision);
    host.object_settings_action(Action::Cancel {
        expected_generation: host.object_tool.generation,
    })
    .unwrap();
    assert_eq!(host.document.editor.project, before);
    host.object_settings_action(Action::OpenSelection { element_id: first })
        .unwrap();
    host.object_settings_action(Action::ChooseDefinition {
        expected_generation: host.object_tool.generation,
        definition_id: key.clone(),
    })
    .unwrap();
    accept(&mut host).unwrap();
    assert_eq!(host.document.editor.undo.len(), 1);
    assert_eq!(host.context().revision, revision + 1);
    for (id, original) in [(first, a), (second, b)] {
        let Shape::GsmObject { spec } = &host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .shape
        else {
            panic!()
        };
        assert_eq!(spec.bundle.identity(), key);
        assert!(
            spec.parameters.is_empty(),
            "new definition defaults replace incompatible old parameters"
        );
        assert_eq!(spec.position, original.position);
        assert_eq!(spec.rotation_degrees, original.rotation_degrees);
        assert_eq!(spec.bottom_offset, original.bottom_offset);
        assert_eq!(spec.random_seed, original.random_seed);
        assert!(spec.snapshot(id, 0.).unwrap().mesh.triangles.len() > 0);
    }
    assert_eq!(
        host.document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == untouched),
        before.elements.iter().find(|e| e.id == untouched)
    );
    assert_eq!(
        host.document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == second)
            .unwrap()
            .name,
        "User named object"
    );
    let changed = host.document.editor.project.clone();
    host.dispatch(host.context(), HostCommand::Undo).unwrap();
    assert_eq!(host.document.editor.project, before);
    host.dispatch(host.context(), HostCommand::Redo).unwrap();
    assert_eq!(host.document.editor.project, changed);
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&changed).unwrap()).unwrap();
    assert_eq!(restored, changed);
    restored.validate().unwrap();
}
