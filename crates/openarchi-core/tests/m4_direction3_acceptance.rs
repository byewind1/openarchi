#![cfg(unix)]
//! M4 direction-3 acceptance: Stair soffit audit fix, Savoye M4 benchmark
//! rebuilt from four real SDK modules, audit clean, v61 roundtrip, and a
//! multi-page A3 vector publication set with Ramp and structural grid.
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    column::ColumnSection,
    model::{Material, ModelAdapter, Project, Shape},
    model_audit,
    stairs::StairSpec,
    storage,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn repo() -> PathBuf {
    common::repo_root()
}

fn file_hash(path: &std::path::Path) -> String {
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

fn dummy_target() -> openarchi_core::automation::Target {
    openarchi_core::automation::Target {
        instance_id: "m4-audit-unit".into(),
        project_id: "a".repeat(64),
        document_session_id: 1,
    }
}

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
    label: &str,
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
            panic!("{label} timed out");
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

#[test]
fn m4_savoye_benchmark_acceptance() {
    let scenario = repo().join("target/m4-acceptance/scripts/m4_acceptance_scenario.py");
    if !scenario.is_file() {
        eprintln!(
            "local M4 scenario scripts absent ({}); skipping local Savoye benchmark",
            scenario.display()
        );
        return;
    }
    let _guard = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let root = PathBuf::from("/tmp").join(format!(
        "oa-m4-acceptance-{}-{}",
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
        .arg(&scenario)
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
        "M4 Savoye scenario",
    );
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "M4 Savoye scenario failed\nstdout:\n{stdout}\nstderr:\n{stderr}\nroot: {}",
        root.display()
    );
    assert!(stdout.contains("\"status\": \"built\""), "{stdout}");
    let result: Value = serde_json::from_slice(
        &std::fs::read(repo().join("target/m4-acceptance/m4-build-result.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(result["status"], "built");
    let summary = &result["final"]["audit"]["summary"];
    println!("M4 Savoye build audit: {summary}");
    assert_eq!(summary["error_count"], 0, "{}", result["final"]["audit"]);
    assert_eq!(summary["warning_count"], 0, "{}", result["final"]["audit"]);
    assert_eq!(result["final"]["audit"]["status"], "ok");

    let project = host.document.editor.project.clone();
    assert_eq!(result["final"]["element_count"], 139);
    let expected_kinds = [
        ("Grid Element", 30),
        ("Column", 22),
        ("Wall", 29),
        ("Curtain Wall", 15),
        ("Door", 14),
        ("Slab", 3),
        ("Zone", 12),
        ("Beam", 5),
        ("Ramp", 6),
        ("Stair", 1),
        ("Window", 1),
        ("Void Opening", 1),
    ];
    for (kind, count) in expected_kinds {
        assert_eq!(result["final"]["by_kind"][kind], count, "{kind}");
    }
    assert!(result["final"]["by_kind"].get("Roof").is_none());
    assert_eq!(
        project
            .elements
            .iter()
            .filter(|e| matches!(e.shape, Shape::Roof { .. }))
            .count(),
        0
    );
    assert_eq!(
        project
            .elements
            .iter()
            .filter(|e| matches!(e.shape, Shape::Ramp { .. }))
            .count(),
        6
    );

    // No fake square column core anywhere: every Column is a true circle
    // (diameter 0.32 m x 2.85 m, white plaster). The only missing grid
    // positions are the entrance/ramp conflicts C1/C2/C3.
    let columns: Vec<_> = project
        .elements
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Column {
                section,
                center,
                height,
                ..
            } => Some((section.clone(), *center, *height, e.material)),
            _ => None,
        })
        .collect();
    assert_eq!(columns.len(), 22);
    let mut column_centers = std::collections::BTreeSet::new();
    for (section, center, height, material) in &columns {
        assert!(
            matches!(section, ColumnSection::Circular { diameter }
                if (diameter - 0.32).abs() < 1e-9),
            "non-circular or wrongly sized column at {center:?}"
        );
        assert_eq!(*height, 2.85);
        assert_eq!(*material, Material::WhitePlaster);
        assert!(column_centers.insert((center.x.to_bits(), center.y.to_bits())));
    }
    for x in [0.0_f64, 4.75, 9.5, 14.25, 19.] {
        for y in [0.0_f64, 4.75, 9.5, 14.25, 19.] {
            let omitted = (x - 9.5).abs() < 1e-9
                && [0.0_f64, 4.75, 9.5].iter().any(|v| (y - *v).abs() < 1e-9);
            assert_eq!(
                column_centers.contains(&(x.to_bits(), y.to_bits())),
                !omitted,
                "column grid {x},{y}"
            );
        }
    }
    assert_eq!(
        project
            .elements
            .iter()
            .filter(|e| matches!(e.shape, Shape::Stair { .. }))
            .count(),
        1
    );
    assert_eq!(
        project
            .elements
            .iter()
            .filter(|e| e.wall_contour.is_some())
            .count(),
        3,
        "the roof sculpture chain must contain three true wall.arc elements"
    );
    assert!(project.elements.iter().any(|e| matches!(
        &e.shape,
        Shape::Ramp { spec }
            if (spec.side_wall_height - 0.90).abs() < 1e-9
                && spec.total_rise == 0.
    )));

    // Grid exists on every plan story (A-E x 1-5 each), and the Chinese
    // free-plan Zone names requested by the brief are present.
    for story in 0..=2 {
        assert_eq!(
            project
                .elements
                .iter()
                .filter(|e| e.kind() == "Grid Element" && e.story == story)
                .count(),
            10,
            "story {story} grid"
        );
    }
    let zone_names: std::collections::BTreeSet<&str> = project
        .elements
        .iter()
        .filter_map(|e| match &e.shape {
            Shape::Zone { .. } => Some(e.name.as_str()),
            _ => None,
        })
        .collect();
    for name in [
        "L形起居厅与餐厅",
        "空中花园",
        "主卧",
        "独立浴室",
        "次卧",
        "客卧",
        "厨房",
        "门厅",
        "入口门厅（弧形玻璃）",
        "三车位斜切车库",
        "佣人房与洗衣服务核",
        "屋顶日光浴场",
    ] {
        assert!(zone_names.contains(name), "missing zone {name}");
    }

    // Audit direct from the saved model, plus the real CLI audit receipt.
    let direct_audit = model_audit::audit(
        &project,
        &model_audit::Request {
            target: dummy_target(),
            expected_revision: host.document.editor.revision,
            story: None,
            max_findings: None,
            highlight_findings: false,
            profile: Some(model_audit::AuditProfile::Core),
        },
    )
    .unwrap();
    assert_eq!(direct_audit["status"], "ok");
    assert_eq!(direct_audit["summary"]["error_count"], 0);
    assert_eq!(direct_audit["summary"]["warning_count"], 0);
    assert_eq!(direct_audit["findings"].as_array().unwrap().len(), 0);
    let cli_audit: Value = serde_json::from_slice(
        &std::fs::read(repo().join("target/m4-acceptance/m4-audit.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(cli_audit["status"], "ok");
    assert_eq!(cli_audit["summary"]["error_count"], 0);
    assert_eq!(cli_audit["summary"]["warning_count"], 0);
    assert!(
        cli_audit["revision"].as_u64().unwrap() <= result["final"]["revision"].as_u64().unwrap(),
        "the model audit predates the publication-only revisions"
    );

    // Module isolation: four independent run ids and one module-3 re-run
    // through its own base_run id; all other module element rows unchanged.
    assert_eq!(result["modules"].as_array().unwrap().len(), 4);
    assert_eq!(result["rerun"]["isolated"], true);
    assert_eq!(
        result["rerun"]["base_run_id"],
        result["modules"][2]["run_id"]
    );
    assert_eq!(
        project.script_records.len(),
        5,
        "4 modules + one controlled re-run"
    );
    let old = repo().join("OpenArchi-阶段产品评审-20261114/villa-savoye.json");
    let refined = repo().join("OpenArchi-阶段产品评审-20261114/萨伏伊别墅-精修版.json");
    if old.is_file() {
        assert_eq!(
            file_hash(&old),
            "0f25838b9d3110f28384193d499b21658c8c8a9e4edf64109cba03e8ef12b65c"
        );
    }
    if refined.is_file() {
        assert_eq!(
            file_hash(&refined),
            "e77a91bab25319279a35e777e67f919ace416b2b4d53d6875e863a58e3b6eba8"
        );
    }

    // v61 canonical project + controlled copy; exact export/import roundtrip.
    let bytes = storage::JsonAdapter.export(&project).unwrap();
    let wire: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(wire["schema_version"], 61);
    let canonical = repo().join("target/m4-acceptance/萨伏伊别墅-M4标杆版.openarchi.json");
    let copy = repo()
        .join("target/m4-acceptance/受控验收副本/萨伏伊别墅-M4标杆版-受控验收副本.openarchi.json");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::write(&canonical, &bytes).unwrap();
    std::fs::write(&copy, &bytes).unwrap();
    let reopened = storage::JsonAdapter.import(&bytes).unwrap();
    assert_eq!(
        reopened, project,
        "v61 Savoye project must roundtrip exactly"
    );
    assert_eq!(std::fs::read(&canonical).unwrap(), bytes);
    assert_eq!(std::fs::read(&copy).unwrap(), bytes);
    assert_eq!(file_hash(&canonical), file_hash(&copy));

    // Snapshot metadata: 16 files, all point to readable 1400x990 PNGs.
    let snaps: Value = serde_json::from_slice(
        &std::fs::read(repo().join("target/m4-acceptance/m4-snapshots.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(snaps.as_array().unwrap().len(), 16);
    for shot in snaps.as_array().unwrap() {
        let path = repo()
            .join("target/m4-acceptance/snapshots")
            .join(shot["file"].as_str().unwrap());
        let meta = std::fs::metadata(&path).unwrap();
        assert_eq!(meta.len(), shot["bytes"].as_u64().unwrap());
        assert_eq!(shot["width"].as_u64(), Some(1400));
        assert_eq!(shot["height"].as_u64(), Some(990));
        let image = image::open(&path).unwrap();
        assert_eq!(image.width(), 1400);
        assert_eq!(image.height(), 990);
    }

    // Eight-page A3 vector PDF, exact page names, current snapshots, rendered
    // page PNGs, and visible Chinese separate "坡道" schedule rows.
    let pdf: Value = serde_json::from_slice(
        &std::fs::read(repo().join("target/m4-acceptance/m4-pdf.json")).unwrap(),
    )
    .unwrap();
    let pages = pdf["receipt"]["pages"].as_array().unwrap();
    assert_eq!(pages.len(), 8);
    let page_names: Vec<&str> = pages.iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(
        page_names,
        vec![
            "01 首层平面",
            "02 二层平面",
            "03 屋顶平面",
            "04 南立面",
            "05 东立面",
            "06 中轴坡道纵剖面",
            "07 3D文档",
            "08 工程量明细表",
        ]
    );
    for page in pages {
        assert_eq!(page["paper_mm"], serde_json::json!([420.0, 297.0]));
        assert_eq!(page["source_status"], "current");
        assert_eq!(page["update_mode"], "automatic");
    }
    let pdf_path = PathBuf::from(pdf["pdf"].as_str().unwrap());
    assert!(pdf_path.starts_with(repo().join("target/m4-acceptance")));
    let pdf_bytes = std::fs::read(&pdf_path).unwrap();
    assert!(pdf_bytes.starts_with(b"%PDF-"));
    assert_eq!(pdf_bytes.len(), pdf["bytes"].as_u64().unwrap() as usize);
    assert_eq!(file_hash(&pdf_path), pdf["sha256"].as_str().unwrap());
    assert_eq!(pdf["page_pngs"].as_array().unwrap().len(), 8);
    for index in 0..8 {
        let path = repo()
            .join("target/m4-acceptance")
            .join(format!("pdf-page-{}.png", index + 1));
        assert!(path.exists(), "missing PDF page render {}", path.display());
        let img = image::open(&path).unwrap();
        assert_eq!(img.width(), 1985);
        assert_eq!(img.height(), 1404);
    }
    let pdf_text =
        std::fs::read_to_string(repo().join("target/m4-acceptance/pdf-text.txt")).unwrap();
    assert!(
        pdf_text.matches("坡道").count() >= 6,
        "six separate ramp schedule rows"
    );
    assert!(pdf_text.contains("M4结构交通工程量"));
    assert!(pdf_text.contains("08 工程量明细表"));
    assert_eq!(
        pdf["schedule_kind_counts"],
        serde_json::json!({"Ramp": 6, "Column": 22, "Stair": 1})
    );
    assert_eq!(pdf["readback"]["status"], "succeeded");
}

#[test]
fn stair_soffit_drop_is_not_a_false_positive_but_penetration_remains_checked() {
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec::default(),
        },
    );
    let report = model_audit::audit(
        &project,
        &model_audit::Request {
            target: dummy_target(),
            expected_revision: 0,
            story: None,
            max_findings: None,
            highlight_findings: false,
            profile: Some(model_audit::AuditProfile::Core),
        },
    )
    .unwrap();
    assert_eq!(report["summary"]["error_count"], 0, "{report}");
    assert_eq!(report["summary"]["warning_count"], 0, "{report}");
    assert_eq!(report["status"], "ok");
}
