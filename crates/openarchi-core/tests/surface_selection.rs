mod common;
use openarchi_core::{
    command::ModelCommand,
    editor::Editor,
    gsm::surface_catalog::{self, Candidate},
    model::{ModelAdapter, Point, Project},
    storage::JsonAdapter,
    surface_selection::{Choice, Slot},
    surfaces::ImportedSurface,
};
use std::sync::Arc;
fn candidate() -> Candidate {
    Candidate {
        name: "Choice fixture".into(),
        color: [20, 100, 180],
        transparency: 0,
        imported: Arc::new(ImportedSurface {
            source_path: "authored".into(),
            source_sha256: "a".repeat(64),
            member_sha256: "b".repeat(64),
            converter_sha256: "c".repeat(64),
            main_guid: "10000000-0000-4000-8000-000000000099".into(),
            limitations: vec![],
            texture: None,
        }),
    }
}
fn editor() -> Editor {
    let mut e = Editor::new(Project::default());
    e.place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
        .unwrap();
    e
}
#[test]
fn staged_choice_cancel_atomic_undo_reopen_and_project_authorship() {
    let mut e = editor();
    let before = e.project.clone();
    let rev = e.revision;
    let token = e
        .surface_choices
        .admit(candidate(), &e.project.surfaces)
        .unwrap();
    let mut wall = e.project.elements[0].clone();
    openarchi_core::surface_selection::assign(&mut wall, &Slot::WallLeft, token).unwrap();
    let commands = vec![ModelCommand::UpdateElement { element: wall }];
    let p = e.prepare_change(rev, commands.clone()).unwrap();
    assert_eq!(e.project, before);
    drop(p);
    assert_eq!(e.revision, rev);
    let p = e.prepare_change(rev, commands).unwrap();
    e.commit_change("choose-once", &p).unwrap();
    assert_eq!(e.project.surfaces.surfaces.len(), 14);
    let id = e.project.elements[0]
        .wall_settings
        .as_ref()
        .unwrap()
        .model
        .left_surface
        .id()
        .unwrap();
    assert_ne!(id, token);
    let saved = JsonAdapter.export(&e.project).unwrap();
    let reopened = JsonAdapter.import(&saved).unwrap();
    assert_eq!(reopened.elements, e.project.elements);
    assert_eq!(reopened.surfaces, e.project.surfaces);
    e.undo();
    assert_eq!(e.project.elements, before.elements);
    assert_eq!(e.project.surfaces, before.surfaces);
    e.redo();
    assert_eq!(e.project.surfaces.surfaces.len(), 14);
    let mut library = e.project.surfaces.clone();
    library.surface_mut(id).unwrap().color = [1, 2, 3];
    e.set_surface_library(library).unwrap();
    let mut wall = e.project.elements[0].clone();
    openarchi_core::surface_selection::assign(&mut wall, &Slot::WallRight, token).unwrap();
    e.apply(ModelCommand::UpdateElement { element: wall })
        .unwrap();
    assert_eq!(e.project.surfaces.surfaces.len(), 14);
    assert_eq!(e.project.surfaces.rgb(id), [1, 2, 3]);
}
#[test]
fn rejected_edit_never_imports_and_other_document_cannot_resolve_handle() {
    let mut e = editor();
    let before = e.project.clone();
    let token = e
        .surface_choices
        .admit(candidate(), &e.project.surfaces)
        .unwrap();
    let mut bad = e.project.elements[0].clone();
    bad.material = token;
    bad.story = 999;
    assert!(
        e.apply(ModelCommand::UpdateElement { element: bad })
            .is_err()
    );
    assert_eq!(e.project, before);
    let other = editor();
    let mut wall = other.project.elements[0].clone();
    wall.material = token;
    assert!(
        other
            .prepare_change(
                other.revision,
                vec![ModelCommand::UpdateElement { element: wall }]
            )
            .is_err()
    );
}
#[test]
fn same_name_different_content_and_invalid_candidate() {
    let e = editor();
    let first = candidate();
    let mut second = first.clone();
    Arc::make_mut(&mut second.imported).member_sha256 = "d".repeat(64);
    let a = e.surface_choices.admit(first, &e.project.surfaces).unwrap();
    let b = e
        .surface_choices
        .admit(second, &e.project.surfaces)
        .unwrap();
    assert_ne!(a, b);
    assert!(
        e.surface_choices
            .choose(
                &Choice::Installed {
                    candidate_id: "missing".into()
                },
                &e.project.surfaces
            )
            .is_err()
    );
}
#[cfg(unix)]
#[test]
fn direct_surface_real_cli() {
    use openarchi_core::{application_host::ApplicationHost, automation_ipc::Endpoint, storage};
    use std::{
        path::PathBuf,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let root = std::env::temp_dir().join(format!(
        "oa-direct-surface-{}",
        storage::new_document_identity()
    ));
    std::fs::create_dir_all(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(editor().project);
    let original = host.document.editor.project.clone();
    let candidate_id = surface_catalog::admit(&candidate()).unwrap();
    std::fs::write(
        root.join("candidate.json"),
        serde_json::to_vec(&candidate_id).unwrap(),
    )
    .unwrap();
    let socket = PathBuf::from("/tmp")
        .join(format!("oa-ds-{}", &storage::new_document_identity()[..10]))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = common::repo_root();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/direct_surface_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(socket)
        .arg(&root)
        .stdout(Stdio::from(
            std::fs::File::create(root.join("stdout.txt")).unwrap(),
        ))
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr.txt")).unwrap(),
        ))
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(status) = child.try_wait().unwrap() {
            assert!(
                status.success(),
                "{}: {}",
                root.display(),
                std::fs::read_to_string(root.join("stderr.txt")).unwrap()
            );
            break;
        }
        if start.elapsed() >= Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("CLI timed out: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(host.document.editor.project.elements, original.elements);
    assert_eq!(host.document.editor.project.surfaces, original.surfaces);
}

#[test]
fn object_default_choice_waits_for_placement_and_selection_uses_one_transaction() {
    use openarchi_core::{
        application_host::ApplicationHost,
        gsm::{
            self,
            instance::{Bundle, Input, Instance},
            tool::Action,
        },
        model::{Material, Shape},
    };
    let definition=gsm::parse_xml("Choice object",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000098"><ParamSection><Parameters><Material Name="top"><Value>14</Value></Material></Parameters></ParamSection><Script_3D><![CDATA[MATERIAL top
BLOCK 2,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,2,1]]></Script_2D></Symbol>"#).unwrap();
    let instance = Instance {
        bundle: Arc::new(
            Bundle::new(
                definition,
                Default::default(),
                gsm::source::SourceIdentity {
                    path: "authored".into(),
                    sha256: "authored".into(),
                    converter_path: "none".into(),
                    converter_sha256: "none".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: Default::default(),
        material_bindings: Default::default(),
        position: Point::default(),
        random_seed: 0,
        rotation_degrees: 0.,
        bottom_offset: 0.,
    };
    let mut host = ApplicationHost::new(Project::default());
    let original = host.document.editor.project.clone();
    host.object_settings_action(Action::OpenDefaults).unwrap();
    host.object_settings_action(Action::Set {
        expected_generation: host.object_tool.generation,
        instance: Input::Embedded(instance),
        story: 0,
    })
    .unwrap();
    let candidate_id = surface_catalog::admit(&candidate()).unwrap();
    host.object_settings_action(Action::ChooseMaterial {
        expected_generation: host.object_tool.generation,
        parameter: "top".into(),
        surface: Choice::Installed { candidate_id },
    })
    .unwrap();
    host.object_settings_action(Action::Accept {
        expected_generation: host.object_tool.generation,
    })
    .unwrap();
    assert_eq!(host.document.editor.project, original);
    let spec = host.object_tool.defaults.as_ref().unwrap().instance.clone();
    let element = openarchi_core::model::Element {
        id: host.document.editor.project.next_id,
        name: "Choice object".into(),
        story: 0,
        material: Material::Concrete,
        layer: Default::default(),
        renovation: Default::default(),
        worksheet: None,
        design_option: None,
        wall_settings: None,
        wall_contour: None,
        slab_contour: None,
        opening_joinery: None,
        semantic_key: None,
        manual_lock: false,
        scope: None,
        compiled_from: None,
        manual_override: false,
        shape: Shape::GsmObject {
            spec: Box::new(spec),
        },
    };
    host.document
        .editor
        .apply(ModelCommand::AddElement { element })
        .unwrap();
    assert_eq!(host.document.editor.project.surfaces.surfaces.len(), 14);
    assert_eq!(host.document.editor.project.elements.len(), 1);
    let id = host.document.editor.project.elements[0].id;
    host.object_settings_action(Action::OpenSelection { element_id: id })
        .unwrap();
    host.object_settings_action(Action::ChooseMaterial {
        expected_generation: host.object_tool.generation,
        parameter: "top".into(),
        surface: Choice::Project {
            id: Material::Timber,
        },
    })
    .unwrap();
    host.object_settings_action(Action::Cancel {
        expected_generation: host.object_tool.generation,
    })
    .unwrap();
    let Shape::GsmObject { spec } = &host.document.editor.project.elements[0].shape else {
        panic!()
    };
    assert_eq!(spec.material_bindings["top"].0, 14);
    host.object_settings_action(Action::OpenSelection { element_id: id })
        .unwrap();
    host.object_settings_action(Action::ChooseMaterial {
        expected_generation: host.object_tool.generation,
        parameter: "top".into(),
        surface: Choice::Project {
            id: Material::Timber,
        },
    })
    .unwrap();
    host.object_settings_action(Action::Accept {
        expected_generation: host.object_tool.generation,
    })
    .unwrap();
    let Shape::GsmObject { spec } = &host.document.editor.project.elements[0].shape else {
        panic!()
    };
    assert_eq!(spec.material_bindings["top"], Material::Timber);
    host.document.editor.undo();
    let Shape::GsmObject { spec } = &host.document.editor.project.elements[0].shape else {
        panic!()
    };
    assert_eq!(spec.material_bindings["top"].0, 14);
    host.document.editor.undo();
    assert!(host.document.editor.project.elements.is_empty());
    assert_eq!(host.document.editor.project.surfaces, original.surfaces);
}
