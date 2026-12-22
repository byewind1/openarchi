//! D2-S4 double-case acceptance: SDK v2 + R2 review + re-run preservation
//! (case A), and 南庭之家 controlled copy + five-page PDF + journal v2 (case B).
//!
//! Run with evidence output enabled:
//! `OPENARCHI_D2_S4_ACCEPTANCE="$PWD/target/acceptance-direction2-20261216" \
//!  ./scripts/cargo.sh test --locked --test direction2_s4_acceptance`
#![cfg(unix)]
mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    automation_journal::{Journal, canonical_hash},
    command::ModelCommand,
    concept_mass::ConceptMassSpec,
    design_process::{self as dp, Entry, review, service as dp_service},
    editor::Editor,
    model::{Material, Point, Project, Shape},
    publication::{
        self, Edit, LayoutSource, LayoutViewpointKind, UpdateMode,
        output::{self, Receipt},
    },
    schedule::ScheduleDefinition,
    storage,
    viewpoint_projections::{Document3dSpec, ElevationSpec, LookSide, SectionSpec, ViewpointEdit},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

static CLI_SEQUENCE: AtomicU64 = AtomicU64::new(1);

fn id() -> String {
    storage::new_document_identity()
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn brief(question: &str) -> review::Brief {
    review::Brief {
        question: question.into(),
        strategy: "Controlled SDK v2 re-run; preserve user-modified outputs".into(),
        expected_effect: "Unchanged outputs update in place; the hand-edited member stays".into(),
        tradeoffs: "More volume in the study; no structural or compliance claim".into(),
        pending: vec!["User acceptance remains unknown".into()],
        ask: "Keep this result or continue the branch?".into(),
    }
}

fn write_json(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn run_cli(
    host: &mut ApplicationHost,
    endpoint: &mut Endpoint,
    cli: &Path,
    socket: &Path,
    root: &Path,
    tag: &str,
    args: &[&str],
) -> Value {
    let seq = CLI_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let stdout = root.join(format!("cli-{tag}-{seq}.stdout.json"));
    let stderr = root.join(format!("cli-{tag}-{seq}.stderr.txt"));
    let mut child = Command::new("python3")
        .arg(cli)
        .arg("--socket")
        .arg(socket)
        .args(args)
        .stdout(Stdio::from(fs::File::create(&stdout).unwrap()))
        .stderr(Stdio::from(fs::File::create(&stderr).unwrap()))
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        endpoint.poll_with_host(host, None);
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(180) {
            child.kill().unwrap();
            panic!("CLI timeout: {tag}");
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let text = fs::read_to_string(&stdout).unwrap();
    let value: Value = serde_json::from_str(text.trim()).unwrap_or_else(|error| {
        panic!(
            "invalid CLI JSON for {tag}: {error}\nstdout={text}\nstderr={}",
            fs::read_to_string(&stderr).unwrap_or_default()
        )
    });
    if !status.success() && value.get("error").is_none() {
        panic!(
            "CLI failed without an error envelope: {tag}\n{text}\n{}",
            fs::read_to_string(&stderr).unwrap_or_default()
        );
    }
    value
}

fn ok(value: Value) -> Value {
    assert!(value.get("error").is_none(), "{value}");
    value.get("result").cloned().unwrap_or(value)
}

fn script(
    host: &mut ApplicationHost,
    endpoint: &mut Endpoint,
    cli: &Path,
    socket: &Path,
    root: &Path,
    tag: &str,
    args: &[&str],
) -> Value {
    let mut full = vec!["script"];
    full.extend_from_slice(args);
    let value = run_cli(host, endpoint, cli, socket, root, tag, &full);
    assert!(value.get("error").is_none(), "{value}");
    value.get("result").cloned().unwrap_or(value)
}

fn native_update(
    host: &mut ApplicationHost,
    endpoint: &mut Endpoint,
    cli: &Path,
    socket: &Path,
    root: &Path,
    tag: &str,
    change: Value,
) -> Value {
    let target = serde_json::to_value(host.operation_target()).unwrap();
    let revision = host.document.editor.revision;
    let params = json!({"target":target.clone(),"expected_revision":revision,"change":change});
    let params_path = root.join(format!("{tag}-prepare.json"));
    write_json(&params_path, &params);
    let receipt = root.join(format!("{tag}-prepare.receipt.json"));
    let prepared = run_cli(
        host,
        endpoint,
        cli,
        socket,
        root,
        tag,
        &[
            "--params",
            params_path.to_str().unwrap(),
            "--receipt",
            receipt.to_str().unwrap(),
            "call",
            "prepare_native_change",
        ],
    );
    let prepared = ok(prepared);
    let preview = prepared["preview_id"].as_str().unwrap().to_owned();
    let commit = json!({"target":target,"preview_id":preview,"request_id":id()});
    let commit_path = root.join(format!("{tag}-commit.json"));
    write_json(&commit_path, &commit);
    let receipt = root.join(format!("{tag}-commit.receipt.json"));
    let result = run_cli(
        host,
        endpoint,
        cli,
        socket,
        root,
        tag,
        &[
            "--params",
            commit_path.to_str().unwrap(),
            "--receipt",
            receipt.to_str().unwrap(),
            "call",
            "commit_change",
        ],
    );
    ok(result)
}

fn snapshot_ids(project: &Project, ids: &[u64]) -> review::Snapshot {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    review::capture_elements_snapshot(project, 0, project.elevation(0), &ids).unwrap()
}

fn register_review(
    editor: &mut Editor,
    review_id: String,
    parent_id: Option<String>,
    script_run_id: String,
    before: Option<review::Snapshot>,
    after: review::Snapshot,
    question: &str,
) -> review::Record {
    let record = review::Record {
        id: review_id,
        parent_id,
        task_id: "c".repeat(64),
        option: 0,
        update_id: None,
        script_run_id: Some(script_run_id),
        before_sha256: before.as_ref().map(|s| s.key().unwrap()),
        after_sha256: after.key().unwrap(),
        brief: brief(question),
        entry: Entry::AgentProposal,
        operator_label: "D2-S4 acceptance".into(),
        created_unix: dp_service::now(),
    };
    let prepared = editor
        .prepare_change(
            editor.revision,
            vec![ModelCommand::DesignProcess {
                edit: dp::Edit::RecordReview {
                    record: record.clone(),
                    before,
                    after,
                },
            }],
        )
        .unwrap();
    editor.commit_change(&id(), &prepared).unwrap();
    record
}

fn concept_seed() -> Project {
    let mut p = Project::default();
    p.add(
        0,
        Material::Timber,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(6., 0.),
                    Point::new(6., 5.),
                    Point::new(0., 5.),
                ],
                height: 4.,
                ..Default::default()
            },
        },
    );
    p
}

fn setup_host(
    project: Project,
    root: &Path,
    journal: &Path,
) -> (ApplicationHost, Endpoint, PathBuf) {
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", journal);
    }
    let mut host = ApplicationHost::new(project);
    host.configure_operation_journal(Some(journal.into()))
        .unwrap();
    let _ = root;
    let socket_root = std::env::temp_dir().join(format!("oa-d2s4-{}", &id()[..10]));
    fs::create_dir_all(&socket_root).unwrap();
    let socket = socket_root.join("runtime").join("app.sock");
    let endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    (host, endpoint, socket)
}

fn journal_stats(path: &Path) -> Value {
    let path = path.to_path_buf();
    let journal = Journal::open(path.clone()).unwrap();
    let stats = journal.stats();
    let records = journal.records().unwrap();
    let mut wire = serde_json::Map::new();
    let on_disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let keys: Vec<String> = on_disk["records"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(keys.len(), records.len());
    for (key, record) in keys.iter().zip(records) {
        wire.insert(key.clone(), serde_json::to_value(record).unwrap());
    }
    let v1 = json!({"version":1,"records":wire});
    let v1_bytes = serde_json::to_vec(&v1).unwrap().len() as u64;
    json!({
        "version": stats.version,
        "records": stats.records,
        "v2_bytes": stats.file_bytes,
        "v1_estimated_bytes": v1_bytes,
        "compression_ratio": v1_bytes as f64 / stats.file_bytes as f64,
        "element_blobs": stats.element_blobs,
        "section_blobs": stats.section_blobs,
        "state_roots": stats.state_roots,
    })
}

// ---- publication helpers (same five-page contract as direction-one S4) ----
fn layout_ids(editor: &Editor) -> Vec<u64> {
    editor
        .project
        .drawings
        .publication
        .layouts
        .iter()
        .map(|layout| layout.id)
        .collect()
}

fn layout_status(editor: &Editor, id: u64) -> String {
    publication::query(&editor.project)["layouts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["layout"]["id"].as_u64() == Some(id))
        .and_then(|row| row["status"].as_str())
        .unwrap_or("missing")
        .to_owned()
}

fn commit_publication(editor: &mut Editor, edit: Edit) {
    editor.apply(ModelCommand::Publication { edit }).unwrap();
}

fn commit_viewpoint(editor: &mut Editor, edit: ViewpointEdit) {
    editor.apply(ModelCommand::ViewpointExt { edit }).unwrap();
}

fn publish_to(editor: &Editor, set_id: u64, root: &Path, request_id: &str) -> (Receipt, Vec<u8>) {
    let plan = output::prepare(&editor.project, set_id)
        .unwrap()
        .bind_request(&json!({
            "target":{"instance_id":"d2-s4-acceptance","project_id":"nanting-villa","document_session_id":1},
            "expected_revision": editor.revision,
            "set_id": set_id,
            "output_dir": root,
            "request_id": request_id,
        }))
        .unwrap();
    let receipt = plan.execute(root, request_id).unwrap();
    let bytes = fs::read(&receipt.path).unwrap();
    (receipt, bytes)
}

fn build_five_page_set(editor: &mut Editor) -> (u64, Vec<u64>) {
    editor
        .apply(ModelCommand::SetSchedules {
            schedules: vec![ScheduleDefinition {
                name: "建筑构件工程量".into(),
                kinds: vec!["Wall".into(), "Slab".into()],
                stories: vec![],
            }],
        })
        .unwrap();
    commit_publication(
        editor,
        Edit::CreateView {
            name: "一层平面".into(),
            story: 0,
            worksheet: None,
            crop_m: [-1.5, -3.0, 16.5, 11.5],
            scale: 100,
        },
    );
    let view_id = editor.project.drawings.publication.views[0].id;
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateSection {
            name: "剖面 1-1".into(),
            spec: SectionSpec {
                start: Point::new(-1.5, 6.0),
                end: Point::new(16.5, 6.0),
                look_side: LookSide::Left,
                depth_m: 12.,
                z_min_m: -0.5,
                z_max_m: 7.2,
                scale: 100.,
            },
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateElevation {
            name: "南立面".into(),
            spec: ElevationSpec {
                start: Point::new(-1.5, -4.0),
                end: Point::new(16.5, -4.0),
                look_side: LookSide::Left,
                depth_m: 20.,
                z_min_m: -0.5,
                z_max_m: 7.2,
                scale: 100.,
            },
        },
    );
    commit_viewpoint(
        editor,
        ViewpointEdit::CreateDocument3d {
            name: "轴测文档".into(),
            spec: Document3dSpec {
                origin_m: [7.5, 5.0, 0.0],
                view_direction: [-1.0, -1.2, -0.8],
                up: [0.0, 0.0, 1.0],
                vertical_span_m: 15.,
                crop_m: Some([-10.5, -5.0, 10.5, 11.5]),
                scale: 100.,
            },
        },
    );
    let viewpoints = &editor.project.drawings.viewpoints;
    let section_id = viewpoints.sections[0].id;
    let elevation_id = viewpoints.elevations[0].id;
    let document_id = viewpoints.documents_3d[0].id;
    let names = [
        "A-101 一层平面",
        "A-201 剖面 1-1",
        "A-202 南立面",
        "A-301 轴测文档",
        "A-401 建筑构件工程量明细表",
    ];
    commit_publication(
        editor,
        Edit::CreateLayout {
            name: names[0].into(),
            view_id,
            update_mode: UpdateMode::Automatic,
            source: None,
        },
    );
    for (name, kind, source_id, mode) in [
        (
            names[1],
            LayoutViewpointKind::Section,
            section_id,
            UpdateMode::Manual,
        ),
        (
            names[2],
            LayoutViewpointKind::Elevation,
            elevation_id,
            UpdateMode::Manual,
        ),
        (
            names[3],
            LayoutViewpointKind::Document3d,
            document_id,
            UpdateMode::Automatic,
        ),
    ] {
        commit_publication(
            editor,
            Edit::CreateLayout {
                name: name.into(),
                view_id: 0,
                update_mode: mode,
                source: Some(LayoutSource::Viewpoint {
                    viewpoint_kind: kind,
                    id: source_id,
                    marker_id: None,
                    crop_m: None,
                    scale: 100,
                }),
            },
        );
    }
    commit_publication(
        editor,
        Edit::CreateLayout {
            name: names[4].into(),
            view_id: 0,
            update_mode: UpdateMode::Manual,
            source: Some(LayoutSource::Schedule {
                schedule_name: "建筑构件工程量".into(),
                page_index: None,
            }),
        },
    );
    let ids = layout_ids(editor);
    assert_eq!(ids.len(), 5);
    commit_publication(
        editor,
        Edit::CreateSet {
            name: "南庭之家 A3 五页套图".into(),
            layout_ids: ids.clone(),
        },
    );
    (editor.project.drawings.publication.sets[0].id, ids)
}

fn page_pngs(editor: &Editor, ids: &[u64], out: &Path) {
    for (index, layout_id) in ids.iter().enumerate() {
        let layout = publication::layout(&editor.project, *layout_id).unwrap();
        let scene = publication::render_layout(&editor.project, layout).unwrap();
        let page = output::Page {
            layout_id: *layout_id,
            view_id: layout.view_id,
            name: layout.name.clone(),
            scene,
        };
        let preview = output::preview(&page, 1600).unwrap();
        let image =
            image::RgbaImage::from_raw(preview.width, preview.height, preview.rgba).unwrap();
        image
            .save(out.join(format!("page-{}.png", index + 1)))
            .unwrap();
    }
}

fn mass_height(project: &Project, element_id: u64) -> f64 {
    match &project
        .elements
        .iter()
        .find(|e| e.id == element_id)
        .unwrap()
        .shape
    {
        Shape::ConceptMass { spec } => spec.height,
        _ => panic!("not a mass"),
    }
}

#[test]
fn double_case_sdk_v2_r2_five_page_journal_and_roundtrip() {
    let Ok(directory) = std::env::var("OPENARCHI_D2_S4_ACCEPTANCE") else {
        return;
    };
    let out = PathBuf::from(directory);
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
    let case_a = out.join("case-a-concept");
    let case_b = out.join("case-b-nanting");
    fs::create_dir_all(&case_a).unwrap();
    fs::create_dir_all(&case_b).unwrap();
    let repo = common::repo_root();
    let cli = repo.join("scripts/openarchi-cli.py");

    // ---------------- Case A: concept masses + Zones, review, re-run ----------------
    let before_script = concept_seed();
    let seed_id = before_script.elements[0].id;
    let (mut host, mut endpoint, mut socket) =
        setup_host(before_script.clone(), &case_a, &case_a.join("journal"));
    let input = case_a.join("snapshot-1.json");
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-snap",
        &["snapshot", "--output", input.to_str().unwrap()],
    );
    let params = case_a.join("parameters-1.json");
    write_json(
        &params,
        &json!({"origin_m":[20.0,0.0],"count":3,"spacing_m":14.0,"width_m":10.0,"depth_m":8.0,"height_m":6.0}),
    );
    let run1 = case_a.join("run-1");
    let built = script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-build",
        &[
            "build",
            "--source",
            repo.join("examples/scripts/concept_masses_zones.py")
                .to_str()
                .unwrap(),
            "--input",
            input.to_str().unwrap(),
            "--parameters",
            params.to_str().unwrap(),
            "--run-dir",
            run1.to_str().unwrap(),
        ],
    );
    let run1_id = built["run_id"].as_str().unwrap().to_owned();
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-prepare",
        &["prepare", "--run-dir", run1.to_str().unwrap()],
    );
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-commit",
        &["commit", "--run-dir", run1.to_str().unwrap()],
    );
    let after_script = host.document.editor.project.clone();
    let initial = after_script.script_records.last().unwrap().clone();
    let initial_ids: Vec<u64> = initial.outputs.values().copied().collect();
    let after_ids: Vec<u64> = std::iter::once(seed_id)
        .chain(initial_ids.iter().copied())
        .collect();
    let before_snapshot = snapshot_ids(&before_script, &[seed_id]);
    let after_snapshot = snapshot_ids(&after_script, &after_ids);
    let first_review = register_review(
        &mut host.document.editor,
        id(),
        None,
        run1_id.clone(),
        Some(before_snapshot),
        after_snapshot,
        "Does the massing study keep the courtyard axis?",
    );
    let feedback = review::Feedback {
        id: id(),
        review_id: first_review.id.clone(),
        review_sha256: first_review.content_sha256().unwrap(),
        action: review::Action::LocalPatch,
        object_ids: vec![initial.outputs["block_1"]],
        text: "Keep the first block taller for the axis".into(),
        entry: Entry::ManualInterface,
        operator_label: "D2-S4 reviewer".into(),
        created_unix: dp_service::now(),
        successor: None,
    };
    let prepared = review::prepare_feedback_change(&host.document.editor, feedback).unwrap();
    host.document
        .editor
        .commit_change(&id(), &prepared)
        .unwrap();

    // Manual edit one script-owned mass, then re-run other parameters with preserve.
    let preserved_id = initial.outputs["block_1"];
    let mut mass = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == preserved_id)
        .unwrap()
        .clone();
    if let Shape::ConceptMass { spec } = &mut mass.shape {
        spec.height = 9.0;
    }
    host.document
        .editor
        .apply(ModelCommand::UpdateElement { element: mass })
        .unwrap();
    let pre_rerun = host.document.editor.project.clone();
    // A native edit suspends the old remote grant; rebind a fresh service over
    // the same document so the controlled re-run is explicitly re-authorized.
    drop(endpoint);
    drop(host);
    let _ = fs::remove_dir_all(socket.parent().unwrap().parent().unwrap());
    let (new_host, new_endpoint, new_socket) =
        setup_host(pre_rerun.clone(), &case_a, &case_a.join("journal"));
    host = new_host;
    endpoint = new_endpoint;
    socket = new_socket;
    let pre_rerun_snapshot = snapshot_ids(&pre_rerun, &after_ids);
    let input2 = case_a.join("snapshot-2.json");
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-snap2",
        &["snapshot", "--output", input2.to_str().unwrap()],
    );
    let params2 = case_a.join("parameters-2.json");
    write_json(
        &params2,
        &json!({"origin_m":[20.0,0.0],"count":3,"spacing_m":14.0,"width_m":10.0,"depth_m":8.0,"height_m":7.0}),
    );
    let run2 = case_a.join("run-2");
    let built2 = script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-build2",
        &[
            "build",
            "--source",
            repo.join("examples/scripts/concept_masses_zones.py")
                .to_str()
                .unwrap(),
            "--input",
            input2.to_str().unwrap(),
            "--parameters",
            params2.to_str().unwrap(),
            "--run-dir",
            run2.to_str().unwrap(),
            "--base-run",
            &run1_id,
            "--preserve-user-modified",
        ],
    );
    assert_eq!(built2["count"], 6);
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-prepare2",
        &["prepare", "--run-dir", run2.to_str().unwrap()],
    );
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_a,
        "a-commit2",
        &["commit", "--run-dir", run2.to_str().unwrap()],
    );
    let post_rerun = host.document.editor.project.clone();
    let rerun = post_rerun.script_records.last().unwrap().clone();
    let run2_id = rerun.source.run_id.clone();
    for (key, element_id) in &initial.outputs {
        assert_eq!(rerun.outputs[key], *element_id, "stable id for {key}");
    }
    assert_eq!(mass_height(&post_rerun, preserved_id), 9.0);
    let updated_id = initial.outputs["block_2"];
    assert!((mass_height(&post_rerun, updated_id) - 7.0).abs() < 1e-9);
    assert_eq!(
        canonical_hash(
            post_rerun
                .elements
                .iter()
                .find(|e| e.id == preserved_id)
                .unwrap()
        )
        .unwrap(),
        canonical_hash(
            pre_rerun
                .elements
                .iter()
                .find(|e| e.id == preserved_id)
                .unwrap()
        )
        .unwrap(),
    );
    let post_rerun_snapshot = snapshot_ids(&post_rerun, &after_ids);
    let rerun_review = register_review(
        &mut host.document.editor,
        id(),
        Some(first_review.id.clone()),
        run2_id,
        Some(pre_rerun_snapshot),
        post_rerun_snapshot,
        "Does the preserved block and updated massing read coherently?",
    );
    let diff = review::diff(&host.document.editor.project, &rerun_review.id).unwrap();
    assert!(diff["summary"]["modified"].as_u64().unwrap() >= 2, "{diff}");
    assert!(
        diff["summary"]["unchanged"].as_u64().unwrap() >= 1,
        "{diff}"
    );
    let png = review::overlay_png(&host.document.editor.project, &rerun_review.id, 1200).unwrap();
    fs::write(case_a.join("overlay-concept.png"), &png).unwrap();
    write_json(
        &case_a.join("report.json"),
        &json!({
            "run_1": run1_id, "run_2": rerun.source.run_id,
            "initial_outputs": initial.outputs, "rerun_outputs": rerun.outputs,
            "preserved_key": "block_1", "preserved_height_m": mass_height(&post_rerun, preserved_id),
            "updated_key": "block_2", "updated_height_m": mass_height(&post_rerun, updated_id),
            "review_id": rerun_review.id, "diff_summary": diff["summary"],
            "feedback_action": "local_patch", "model_changed": false,
        }),
    );
    drop(endpoint);
    drop(host);
    let _ = fs::remove_dir_all(socket.parent().unwrap().parent().unwrap());

    // ---------------- Case B: 南庭之家 controlled copy + five pages + journal ----------------
    let baseline = repo.join("assets/examples/nanting-villa.openarchi.json");
    let baseline_bytes = fs::read(&baseline).unwrap();
    let baseline_sha = sha256_hex(&baseline_bytes);
    let copy_path = case_b.join("南庭之家-受控副本.openarchi.json");
    fs::write(&copy_path, &baseline_bytes).unwrap();
    let mut editor = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(editor.project.elements.len(), 130);
    let (set_id, ids) = build_five_page_set(&mut editor);
    let publish_root = case_b.join("publish");
    fs::create_dir_all(&publish_root).unwrap();
    let (initial_receipt, _) = publish_to(&editor, set_id, &publish_root, "d2s4-initial");
    assert_eq!(initial_receipt.pages.len(), 5);

    let project = editor.project.clone();
    let (mut host, mut endpoint, socket) = setup_host(project, &case_b, &case_b.join("journal"));
    let input = case_b.join("snapshot-1.json");
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_b,
        "b-snap",
        &["snapshot", "--output", input.to_str().unwrap()],
    );
    let params = case_b.join("parameters.json");
    write_json(
        &params,
        &json!({"origin_m":[40.0,40.0],"width_m":5.0,"depth_m":4.0,"height_m":3.0,"wall_thickness_m":0.2}),
    );
    let run = case_b.join("run-annex");
    let built = script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_b,
        "b-build",
        &[
            "build",
            "--source",
            repo.join("examples/scripts/annex_pavilion.py")
                .to_str()
                .unwrap(),
            "--input",
            input.to_str().unwrap(),
            "--parameters",
            params.to_str().unwrap(),
            "--run-dir",
            run.to_str().unwrap(),
        ],
    );
    let run_id = built["run_id"].as_str().unwrap().to_owned();
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_b,
        "b-prepare",
        &["prepare", "--run-dir", run.to_str().unwrap()],
    );
    script(
        &mut host,
        &mut endpoint,
        &cli,
        &socket,
        &case_b,
        "b-commit",
        &["commit", "--run-dir", run.to_str().unwrap()],
    );
    let after_script = host.document.editor.project.clone();
    let before_ids: Vec<u64> = baseline_pre_ids(&after_script, &editor.project.elements);
    let added_ids: Vec<u64> = after_script
        .script_records
        .last()
        .unwrap()
        .outputs
        .values()
        .copied()
        .collect();
    let review_ids: Vec<u64> = before_ids.iter().chain(&added_ids).copied().collect();
    let before_snapshot = snapshot_ids(&editor.project, &before_ids);
    let after_snapshot = snapshot_ids(&after_script, &review_ids);
    let stale: Vec<String> = ids
        .iter()
        .map(|id| layout_status(&host.document.editor, *id))
        .collect();
    assert_eq!(
        stale,
        vec!["stale"; 5],
        "all five layouts must be stale after the annex"
    );

    // 30+ continuous journaled operations on one wall, then Undo and roundtrip.
    let wall_id = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.name == "V.L0.Ext.S")
        .map(|e| e.id)
        .unwrap();
    let base_wall = host
        .document
        .editor
        .project
        .elements
        .iter()
        .find(|e| e.id == wall_id)
        .unwrap()
        .clone();
    let Shape::Wall {
        start,
        end,
        thickness,
        ..
    } = &base_wall.shape
    else {
        panic!()
    };
    let (start, end, thickness) = (*start, *end, *thickness);
    for index in 0..30 {
        let change = json!({"version":1,"creates":[],"edits":[{
            "operation":"update","target":{"kind":"existing","value":wall_id},
            "geometry":{"type":"wall","start":{"x":start.x,"y":start.y},"end":{"x":end.x,"y":end.y},
                        "thickness":thickness,"height":3.2 + (index as f64 + 1.0) * 0.01}}]});
        native_update(
            &mut host,
            &mut endpoint,
            &cli,
            &socket,
            &case_b,
            &format!("b-op-{index}"),
            change,
        );
    }
    for _ in 0..30 {
        host.document.editor.undo();
    }
    assert_eq!(
        host.document.editor.project, after_script,
        "Undo must restore the post-script state"
    );
    storage::save_document(
        &host.document.editor.project,
        &copy_path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let mut reopened = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(reopened.project, after_script);
    let undo_restored = reopened.project == after_script;

    // Review, refresh and publish after the journaled operations (no further CLI writes).
    let b_review = register_review(
        &mut reopened,
        id(),
        None,
        run_id.clone(),
        Some(before_snapshot),
        after_snapshot,
        "Does the controlled annex belong to the courtyard?",
    );
    for id in [ids[1], ids[2], ids[4]] {
        let expected =
            publication::hash(publication::layout(&reopened.project, id).unwrap()).unwrap();
        commit_publication(
            &mut reopened,
            Edit::RefreshLayout {
                id,
                expected_sha256: expected,
            },
        );
        assert_eq!(layout_status(&reopened, id), "current");
    }
    let (final_receipt, final_pdf) = publish_to(&reopened, set_id, &case_b, "d2s4-final");
    assert_eq!(final_receipt.pages.len(), 5);
    fs::write(case_b.join("nanting-d2-five-page.pdf"), &final_pdf).unwrap();
    page_pngs(&reopened, &ids, &case_b);
    let b_png = review::overlay_png(&reopened.project, &b_review.id, 1200).unwrap();
    fs::write(case_b.join("overlay-nanting.png"), &b_png).unwrap();
    storage::save_document(&reopened.project, &copy_path, reopened.project_identity()).unwrap();
    let final_editor = Editor::from_stored_document(&copy_path).unwrap();
    assert_eq!(final_editor.project, reopened.project);

    drop(endpoint);
    drop(host);
    let _ = fs::remove_dir_all(socket.parent().unwrap().parent().unwrap());

    let journal_file = fs::read_dir(case_b.join("journal"))
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    let stats = journal_stats(&journal_file);
    assert!(stats["records"].as_u64().unwrap() >= 31);
    write_json(&case_b.join("journal-stats.json"), &stats);
    write_json(
        &case_b.join("report.json"),
        &json!({
            "baseline_sha256": baseline_sha,
            "baseline_elements": 130,
            "controlled_copy": copy_path.to_string_lossy(),
            "layout_ids": ids, "set_id": set_id,
            "stale_after_annex": stale,
            "initial_pdf_sha256": initial_receipt.pdf_sha256,
            "final_pdf_sha256": final_receipt.pdf_sha256,
            "final_pdf_bytes": final_pdf.len(),
            "final_pages": final_receipt.pages.iter().map(|p| json!({"name":p.name,"source_sha256":p.source_sha256,"warnings":p.warnings})).collect::<Vec<_>>(),
            "review_id": b_review.id,
            "review_summary": review::diff(&final_editor.project, &b_review.id).unwrap()["summary"],
            "journal": stats,
            "undo_restored_project": undo_restored,
            "five_page_pngs": (1..=5).map(|i| format!("page-{i}.png")).collect::<Vec<_>>(),
        }),
    );
}

fn baseline_pre_ids(after: &Project, before: &[openarchi_core::model::Element]) -> Vec<u64> {
    before
        .iter()
        .filter(|element| after.elements.iter().any(|e| e.id == element.id))
        .map(|element| element.id)
        .take(1)
        .collect()
}
