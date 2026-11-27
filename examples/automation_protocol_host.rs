//! Disposable headless protocol fixture; never an AI/native UI acceptance substitute.
#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{BufRead, Write},
        sync::mpsc,
        thread,
        time::Duration,
    };
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let path = args.first().ok_or("socket path required")?;
    let model = args.iter().skip(1).find(|arg| !arg.starts_with("--"));
    // Explicit QA export only: not a product save RPC or new file-write permission.
    let checkpoint = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--checkpoint="))
        .map(std::path::PathBuf::from);
    if let Some(path) = &checkpoint {
        if !path.is_absolute() || path.exists() || !path.parent().is_some_and(|p| p.is_dir()) {
            return Err(
                "Checkpoint requires an absolute NEW path in an existing owned directory".into(),
            );
        }
    }
    let mut host =
        atelier_bim::application_host::ApplicationHost::new(atelier_bim::model::Project::default());
    if let Some(model) = model {
        host.document.editor =
            atelier_bim::editor::Editor::from_stored_document(std::path::Path::new(model))?;
    }
    if let Some(directory) = args.iter().find_map(|arg| arg.strip_prefix("--plugins=")) {
        host.configure_plugins(std::path::Path::new(directory))?;
    }
    if let Some(directory) = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--environment="))
    {
        host.configure_environment(
            std::path::Path::new(directory),
            atelier_bim::workbench::WorkMode::Architecture,
        )?;
    }
    let mut endpoint = if args.iter().any(|arg| arg == "--application-host") {
        atelier_bim::automation_ipc::Endpoint::bind_application(path.into(), &mut host)?
    } else {
        atelier_bim::automation_ipc::Endpoint::bind(path.into())?
    };
    let repository = args
        .iter()
        .find_map(|arg| arg.strip_prefix("--repository="))
        .map(|root| atelier_bim::project_repository::Repository::open(std::path::Path::new(root)))
        .transpose()?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let stop = line.is_empty();
            if tx.send(line).is_err() || stop {
                break;
            }
        }
    });
    loop {
        match rx.try_recv() {
            Ok(line) if line == "fixture:checkpoint" => {
                let result = (|| -> Result<serde_json::Value, String> {
                    let path = checkpoint
                        .as_ref()
                        .ok_or("No QA checkpoint target configured")?;
                    if path.exists() {
                        return Err("Checkpoint exists; inspect the original, never replay".into());
                    }
                    let snapshot = host.project_snapshot_for_save().collect()?;
                    atelier_bim::storage::save_document(
                        &snapshot,
                        path,
                        host.document.editor.project_identity(),
                    )?;
                    let reopened = atelier_bim::editor::Editor::from_stored_document(path)?;
                    let mut expected = snapshot.clone();
                    if expected.drawings.pages.len() != reopened.project.drawings.pages.len() {
                        return Err("Checkpoint asset set differs".into());
                    }
                    for (source, target) in expected
                        .drawings
                        .pages
                        .iter_mut()
                        .zip(&reopened.project.drawings.pages)
                    {
                        if atelier_bim::drawings::verified_bytes(source)?
                            != atelier_bim::drawings::verified_bytes(target)?
                        {
                            return Err("Checkpoint image bytes differ".into());
                        }
                        // Normal Save As legally rebinds only the verified image path.
                        source.path = target.path.clone();
                    }
                    if reopened.project != expected {
                        return Err("Checkpoint readback differs".into());
                    }
                    Ok(
                        serde_json::json!({"path":path,"elements":snapshot.elements.len(),"sha256":atelier_bim::drawings::digest(&std::fs::read(path).map_err(|e|e.to_string())?),"readback":"pass","scope":"QA checkpoint; not native GUI save or live-file rebind"}),
                    )
                })();
                println!("{}", serde_json::json!({"fixture_checkpoint":result}));
                std::io::stdout().flush()?;
            }
            Ok(line) if line == "fixture:manual-edit" => {
                let editor = &mut host.document.editor;
                // Test-host control only; never an automation command/permission bypass.
                let editable = editor
                    .project
                    .elements
                    .iter()
                    .find(|element| {
                        element.story == editor.story
                            && element.design_option
                                == editor.project.plan_options.active_design_option
                            && !editor.locked_element(element.id)
                    })
                    .map(|element| element.id);
                let result = if let Some(id) = editable {
                    editor
                        .apply(atelier_bim::command::ModelCommand::MoveElements {
                            ids: vec![id],
                            offset: atelier_bim::model::Point::new(0.25, 0.),
                        })
                        .map(|_| ())
                } else {
                    editor
                        .place_wall_segments(vec![(
                            atelier_bim::model::Point::new(20., 0.),
                            atelier_bim::model::Point::new(24., 0.),
                        )])
                        .map(|_| ())
                };
                println!(
                    "{}",
                    serde_json::json!({"fixture_manual_revision":editor.revision,"success":result.is_ok()})
                );
                std::io::stdout().flush()?;
            }
            Ok(_) | Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        endpoint.poll_with_host(&mut host, repository.as_ref());
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
#[cfg(not(unix))]
fn main() {
    eprintln!("Unix protocol fixture unavailable");
    std::process::exit(2);
}
