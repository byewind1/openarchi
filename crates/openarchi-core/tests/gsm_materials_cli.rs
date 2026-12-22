#![cfg(unix)]
mod common;
use openarchi_core::{
    application_host::ApplicationHost, automation_ipc::Endpoint, gsm::instance::Instance,
    model::Shape, storage,
};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
#[test]
#[ignore = "Private real surface catalog and persisted School Desk proof from gsm_materials"]
fn real_material_catalog_cli_transactions() {
    let output = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_OUTPUT").unwrap());
    let root = output.join(format!("CLI-{}", storage::new_document_identity()));
    std::fs::create_dir(&root).unwrap();
    let mut project = storage::load(&output.join("真实桌子分材质.openarchi.json")).unwrap();
    let Shape::GsmObject { spec } = &mut project.elements[0].shape else {
        panic!()
    };
    spec.material_bindings.clear();
    let object: Instance = (**spec).clone();
    project.surfaces = Default::default();
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", root.join("journal"));
    }
    let mut host = ApplicationHost::new(project);
    let socket = PathBuf::from("/tmp")
        .join(format!(
            "oa-mat-{}",
            &storage::new_document_identity()[..12]
        ))
        .join("app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let source = std::env::var("OPENARCHI_MATERIAL_SOURCE").unwrap();
    let converter = std::env::var("OPENARCHI_MATERIAL_CONVERTER").unwrap();
    let hash =
        openarchi_core::gsm::source::file_hash(std::path::Path::new(&converter), 512 * 1024 * 1024)
            .unwrap();
    let installation = openarchi_core::gsm::catalog::detect()
        .unwrap()
        .into_iter()
        .find(|i| i.converter == PathBuf::from(&converter))
        .unwrap();
    let object_library = openarchi_core::gsm::catalog::Inspect {
        path: installation
            .root
            .join("Archicad Library Packages/Tables.libpack"),
        converter: installation.converter,
        converter_sha256: hash.clone(),
        dependency_roots: installation.shared_dependencies,
        refresh: false,
        offset: 0,
        limit: 1,
        include_instance: false,
    };
    let source_before = openarchi_core::gsm::source::activity();
    let admitted = openarchi_core::gsm::catalog::restore_cached(
        &object_library,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap()
    .expect("reuse existing real Tables admission; never convert on a miss");
    assert!(
        admitted
            .entries
            .iter()
            .any(|e| e.name == "School Desk" && e.can_insert())
    );
    let repo = common::repo_root();
    std::fs::write(root.join("input.json"),serde_json::to_vec(&serde_json::json!({"source":source,"converter":converter,"hash":hash,"instance":object.reference_input(),"object_library":object_library})).unwrap()).unwrap();
    let mut child = Command::new("python3")
        .arg(repo.join("tests/tooling/gsm_materials_cli_scenario.py"))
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
    let status = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > Duration::from_secs(240) {
            let _ = child.kill();
            panic!("CLI timeout {}", root.display());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(
        status.success(),
        "{}\n{}",
        root.display(),
        std::fs::read_to_string(root.join("stderr.txt")).unwrap()
    );
    let bytes = openarchi_core::storage::JsonAdapter
        .export(&host.document.editor.project)
        .unwrap();
    use openarchi_core::model::ModelAdapter;
    let restored = openarchi_core::storage::JsonAdapter.import(&bytes).unwrap();
    assert_eq!(restored.elements, host.document.editor.project.elements);
    assert_eq!(restored.surfaces, host.document.editor.project.surfaces);
    let after = openarchi_core::gsm::source::activity();
    assert_eq!(source_before.conversions_started, after.conversions_started);
    assert_eq!(source_before.extractions_started, after.extractions_started);
    std::fs::write(root.join("长期库复用副作用.json"),serde_json::to_vec_pretty(&serde_json::json!({"before":source_before,"after":after,"running_archicad_required":false,"library_entries":admitted.entries.len()})).unwrap()).unwrap();
    std::fs::write(root.join("CLI后独立保存.openarchi.json"), bytes).unwrap();
}
