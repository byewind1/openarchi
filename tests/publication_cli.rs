#![cfg(unix)]
use atelier_bim::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    concept_mass::ConceptMassSpec,
    editor::Editor,
    model::{Material, Point, Project, Shape},
    storage,
};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[test]
fn real_cli_publication_roundtrip_update_republish_and_rejection() {
    let root = std::path::PathBuf::from("/tmp").join(format!(
        "oa-publication-cli-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir(&root).unwrap();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut project = Project::default();
    project.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(8., 0.),
                    Point::new(8., 6.),
                    Point::new(0., 6.),
                ],
                height: 6.,
                ..Default::default()
            },
        },
    );
    let mut host = ApplicationHost::new(project);
    if let Some(path) = std::env::var_os("OPENARCHI_PUBLICATION_TEST_PROJECT") {
        host.document.editor = Editor::from_stored_document(std::path::Path::new(&path)).unwrap();
    }
    let e = &host.document.editor;
    let crop = atelier_bim::publication::bounds_for_current(
        &e.project,
        e.story,
        e.project.plan_options.active_worksheet,
    )
    .unwrap();
    let fit = ((crop[2] - crop[0]) * 1000. / 400.)
        .max((crop[3] - crop[1]) * 1000. / 277.)
        .ceil() as u32;
    let scale = [50, 100, 200, 250, 500, 1000, 2000, 5000, 10000]
        .into_iter()
        .find(|s| *s >= fit.max(100))
        .unwrap();
    std::fs::write(root.join("fixture.json"),serde_json::to_vec(&serde_json::json!({"story":e.story,"worksheet":e.project.plan_options.active_worksheet,"crop":crop,"scale":scale})).unwrap()).unwrap();
    let socket = root.join("ipc").join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/publication_cli_scenario.py"))
        .arg(repo.join("scripts/openarchi-cli.py"))
        .arg(&socket)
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
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(120) {
            child.kill().unwrap();
            panic!("CLI timed out: {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "{}\nEvidence {}",
        std::fs::read_to_string(root.join("stderr.txt")).unwrap(),
        root.display()
    );
    let saved = root.join("publication.openarchi.json");
    storage::save_document(
        &host.document.editor.project,
        &saved,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let reopened = Editor::from_stored_document(&saved).unwrap();
    fn portable(project: &Project) -> serde_json::Value {
        use sha2::{Digest, Sha256};
        fn normalize(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::Object(map) => {
                    for (key, child) in map {
                        if key == "path" {
                            if let Some(path) = child.as_str() {
                                if let Ok(bytes) = std::fs::read(path) {
                                    *child = serde_json::json!({"verified_asset_sha256":format!("{:x}",Sha256::digest(bytes))});
                                    continue;
                                }
                            }
                        }
                        normalize(child);
                    }
                }
                serde_json::Value::Array(items) => items.iter_mut().for_each(normalize),
                _ => {}
            }
        }
        let mut value = serde_json::to_value(project).unwrap();
        normalize(&mut value);
        value
    }
    assert_eq!(
        portable(&reopened.project),
        portable(&host.document.editor.project)
    );
    assert_eq!(
        atelier_bim::publication::query(&reopened.project),
        atelier_bim::publication::query(&host.document.editor.project)
    );
    let before = host.document.editor.project.clone();
    host.document.editor.undo();
    assert_ne!(
        before.drawings.publication,
        host.document.editor.project.drawings.publication
    );
    host.document.editor.redo();
    assert_eq!(before, host.document.editor.project);
    let plan = atelier_bim::publication::output::prepare(
        &reopened.project,
        reopened.project.drawings.publication.sets[0].id,
    )
    .unwrap();
    assert_eq!(plan.pages().len(), 2);
    println!("Publication CLI evidence: {}", root.display());
}
