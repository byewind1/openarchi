//! End-to-end headless CLI acceptance: a real subprocess, no window, no GPU and
//! no Unix socket. Each assertion is the observable protocol contract.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_openarchi-cli")
}

fn scratch(label: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("oa-cli-{label}-{}-{stamp}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch directory");
    root
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    answered: usize,
}

impl Session {
    fn start(project: &Path, extra: &[&str]) -> Self {
        let mut command = Command::new(binary());
        command
            .arg("serve-stdio")
            .arg("--project")
            .arg(project)
            .args(extra)
            // Prove the session needs no desktop display or socket configuration.
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("OPENARCHI_AUTOMATION_WRITE")
            .env_remove("OPENARCHI_AUTOMATION_PROJECT_DIR")
            .env_remove("OPENARCHI_AUTOMATION_JOURNAL_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("spawn openarchi-cli serve-stdio");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            answered: 0,
        }
    }

    fn send(&mut self, method: &str, params: Option<Value>) -> Value {
        let mut frame = json!({ "method": method });
        if let Some(params) = params {
            frame["params"] = params;
        }
        let line = serde_json::to_string(&frame).expect("request frame");
        writeln!(self.stdin, "{line}").expect("write request");
        self.stdin.flush().expect("flush request");
        let mut response = String::new();
        let read = self.stdout.read_line(&mut response).expect("read response");
        assert!(read > 0, "{method}: host closed stdout before answering");
        assert!(
            response.ends_with('\n'),
            "{method}: protocol line must end with a newline"
        );
        let value: Value = serde_json::from_str(&response)
            .unwrap_or_else(|error| panic!("{method}: non-JSON stdout line {response:?}: {error}"));
        self.answered += 1;
        value
    }

    fn result(&mut self, method: &str, params: Option<Value>) -> Value {
        let response = self.send(method, params);
        assert!(
            response.get("error").is_none(),
            "{method} failed: {response}"
        );
        response.get("result").cloned().unwrap_or(Value::Null)
    }

    fn target_and_revision(&mut self) -> (Value, u64) {
        let target = self.result("get_target", None)["target"].clone();
        let context = self.result("get_context", Some(target.clone()));
        let revision = context["revision"].as_u64().expect("revision");
        (target, revision)
    }

    fn finish(mut self) -> (ExitStatus, String) {
        drop(self.stdin);
        let mut stderr = String::new();
        if let Some(mut handle) = self.child.stderr.take() {
            use std::io::Read;
            let _ = handle.read_to_string(&mut stderr);
        }
        let status = self.child.wait().expect("wait for child");
        (status, stderr)
    }
}

fn batch() -> Value {
    json!({
        "version": 1,
        "creates": [
            {
                "name": "wall_1",
                "story": 0,
                "layer": 0,
                "material": "concrete",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 0.0, "y": 0.0},
                    "end": {"x": 6.0, "y": 0.0},
                    "thickness": 0.3,
                    "height": 3.2
                }
            },
            {
                "name": "slab_1",
                "story": 0,
                "layer": 0,
                "material": "concrete",
                "geometry": {
                    "type": "slab",
                    "outline": [
                        {"x": 0.0, "y": 0.0},
                        {"x": 6.0, "y": 0.0},
                        {"x": 6.0, "y": 4.0},
                        {"x": 0.0, "y": 4.0}
                    ],
                    "thickness": 0.2,
                    "elevation": 0.0
                }
            }
        ],
        "edits": []
    })
}

fn run_cli(args: &[&str]) -> (ExitStatus, String, String) {
    let output = Command::new(binary())
        .args(args)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .output()
        .expect("run openarchi-cli");
    (
        output.status,
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn headless_session_models_audits_quantifies_saves_and_reopens() {
    let root = scratch("session");
    let project = root.join("project");
    let mut session = Session::start(&project, &["--new"]);

    let (target, revision) = session.target_and_revision();
    assert_eq!(revision, 0, "a new project starts at revision 0");
    assert_eq!(
        target["project_id"].as_str().map(str::len),
        Some(64),
        "project identity is a 64-hex document identity"
    );

    let preview = session.result(
        "prepare_native_change",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "change": batch(),
        })),
    );
    assert_eq!(preview["changed_ids"].as_array().map(Vec::len), Some(2));
    let committed = session.result(
        "commit_change",
        Some(json!({
            "target": target,
            "preview_id": preview["preview_id"],
            "request_id": "p55a-batch-1",
        })),
    );
    assert_eq!(committed["status"], "committed");

    let (target, revision) = session.target_and_revision();
    assert_eq!(revision, 1, "one commit advances exactly one revision");

    let audit = session.result(
        "audit_model_geometry",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "profile": "standard",
        })),
    );
    assert_eq!(audit["status"], "ok");
    assert_eq!(audit["audited_elements"], 2);
    assert_eq!(audit["summary"]["error_count"], 0);
    assert_eq!(audit["summary"]["warning_count"], 0);
    assert!(audit["findings"].as_array().unwrap().is_empty());

    let page = session.result(
        "query_model",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "fields": ["id", "kind", "quantities"],
            "limit": 10,
        })),
    );
    let elements = page["elements"].as_array().unwrap();
    assert_eq!(elements.len(), 2);
    let wall = elements
        .iter()
        .find(|row| row["kind"] == "Wall")
        .expect("wall row");
    let volume = wall["quantities"]["material_volume_m3"]
        .as_f64()
        .expect("wall material volume");
    assert!((volume - 5.76).abs() < 1e-9, "wall volume {volume}");
    let slab = elements
        .iter()
        .find(|row| row["kind"] == "Slab")
        .expect("slab row");
    assert!(slab["quantities"]["material_volume_m3"].as_f64().unwrap() > 4.7);

    let saved = session.result(
        "save_project",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "filename": "saved.json",
        })),
    );
    assert_eq!(saved["status"], "saved");
    assert!(project.join("saved.json").is_file());

    let reopened = session.result(
        "reopen_project",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "filename": "saved.json",
        })),
    );
    assert_eq!(reopened["status"], "reopened");
    assert_eq!(reopened["revision"], 0);
    let (target, revision) = session.target_and_revision();
    assert_eq!(
        revision, 0,
        "a reopened document starts a fresh transaction log"
    );
    let page = session.result(
        "query_model",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "fields": ["id", "kind"],
            "limit": 10,
        })),
    );
    assert_eq!(
        page["elements"].as_array().unwrap().len(),
        2,
        "the saved JSON round trip preserves both elements"
    );

    let (status, stderr) = session.finish();
    assert!(status.success(), "EOF exits cleanly: {status} {stderr}");
    assert!(
        stderr.contains("headless serve-stdio"),
        "logs go to stderr: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn headless_rejects_invalid_frames_without_breaking_the_stream_and_refuses_overwrite() {
    let root = scratch("frames");
    let project = root.join("project");
    let mut session = Session::start(&project, &["--new"]);
    let bad = session.send("get_context", Some(json!({"nonsense": true})));
    assert_eq!(bad["error"]["code"], "INVALID_REQUEST");
    let unknown = session.send("not_a_method", Some(json!({})));
    assert_eq!(unknown["error"]["code"], "INVALID_REQUEST");
    let (target, revision) = session.target_and_revision();
    let _ = (target, revision);
    let (status, _) = session.finish();
    assert!(status.success());

    // `--new` never silently overwrites an existing model in the same scope.
    let (exit, stdout, _) = run_cli(&[
        "serve-stdio",
        "--project",
        project.to_str().unwrap(),
        "--new",
    ]);
    assert!(!exit.success());
    let value: Value = serde_json::from_str(stdout.trim()).expect("JSON error envelope");
    assert_eq!(value["error"]["code"], "PROJECT_EXISTS");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn audit_subcommand_reports_json_and_uses_documented_exit_codes() {
    let root = scratch("audit");
    let project = root.join("project");
    let mut session = Session::start(&project, &["--new"]);
    let (target, revision) = session.target_and_revision();
    let preview = session.result(
        "prepare_native_change",
        Some(json!({
            "target": target,
            "expected_revision": revision,
            "change": batch(),
        })),
    );
    session.result(
        "commit_change",
        Some(json!({
            "target": target,
            "preview_id": preview["preview_id"],
            "request_id": "p55a-audit-save",
        })),
    );
    let saved = session.result(
        "save_project",
        Some(json!({
            "target": target,
            "expected_revision": revision + 1,
            "filename": "model.openarchi.json",
        })),
    );
    assert_eq!(saved["status"], "saved");
    session.finish();

    let (status, stdout, _) = run_cli(&[
        "audit",
        "--project",
        project.to_str().unwrap(),
        "--profile",
        "standard",
    ]);
    assert!(status.success(), "clean audit exits 0: {status} {stdout}");
    let report: Value = serde_json::from_str(&stdout).expect("audit JSON");
    assert_eq!(report["result"]["summary"]["error_count"], 0);
    assert_eq!(report["result"]["audited_elements"], 2);

    let (status, stdout, _) = run_cli(&[
        "audit",
        "--project",
        project.to_str().unwrap(),
        "--profile",
        "unknown",
    ]);
    assert_eq!(status.code(), Some(2));
    let error: Value = serde_json::from_str(&stdout).expect("CLI error JSON");
    assert_eq!(error["error"]["code"], "CLI_INPUT_ERROR");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn eval_runner_reports_deterministic_summary_and_gate_status() {
    let root = scratch("eval");
    let spec = root.join("spec.json");
    std::fs::write(
        &spec,
        serde_json::to_vec_pretty(&json!({
            "project": "eval-project",
            "new": true,
            "steps": [
                {"method": "get_target"},
                {"method": "get_native_schema"}
            ],
            "audit_profile": "standard",
            "expect": {"errors": 0, "warnings": 0}
        }))
        .unwrap(),
    )
    .unwrap();
    let (status, stdout, stderr) = run_cli(&["eval", "--spec", spec.to_str().unwrap()]);
    assert!(
        status.success(),
        "clean eval passes: {status} {stdout} {stderr}"
    );
    let summary: Value = serde_json::from_str(&stdout).expect("eval JSON");
    assert_eq!(summary["status"], "pass");
    assert_eq!(summary["schema_version"], 1);
    assert_eq!(summary["steps"].as_array().unwrap().len(), 2);
    assert_eq!(summary["observed"]["error_count"], 0);
    assert_eq!(summary["audit"]["status"], "ok");
    assert!(
        root.join("eval-project")
            .join("model.openarchi.json")
            .is_file()
    );

    // A failing step aborts the run with exit 1 and an explicit gate status.
    let failing = root.join("failing.json");
    std::fs::write(
        &failing,
        serde_json::to_vec_pretty(&json!({
            "project": "eval-project",
            "steps": [{"method": "get_context", "params": {"bogus": 1}}],
            "expect": {"errors": 0, "warnings": 0}
        }))
        .unwrap(),
    )
    .unwrap();
    let (status, stdout, _) = run_cli(&["eval", "--spec", failing.to_str().unwrap()]);
    assert_eq!(status.code(), Some(1));
    let summary: Value = serde_json::from_str(&stdout).expect("eval JSON");
    assert_eq!(summary["status"], "fail");
    assert_eq!(summary["steps"][0]["error"], "INVALID_REQUEST");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn print_mcp_config_and_quickstart_are_copy_ready() {
    for client in ["claude", "codex", "cursor"] {
        let (status, stdout, stderr) = run_cli(&["print-mcp-config", "--client", client]);
        assert!(status.success(), "{client}: {stderr}");
        let value: Value = serde_json::from_str(&stdout).expect("config JSON");
        let key = if client == "codex" {
            "mcp_servers"
        } else {
            "mcpServers"
        };
        let server = &value[key]["openarchi"];
        let args = server["args"].as_array().expect("args array");
        assert!(
            args[0]
                .as_str()
                .unwrap()
                .ends_with("scripts/openarchi-mcp.py"),
            "{client}: {value}"
        );
        assert!(
            server["env"]["OPENARCHI_CLI_BIN"]
                .as_str()
                .unwrap()
                .ends_with("openarchi-cli")
        );
        assert_eq!(value["client"], client);
    }
    let (status, stdout, _) = run_cli(&["print-mcp-config", "--client", "unknown"]);
    assert_eq!(status.code(), Some(2));
    let error: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(error["error"]["code"], "CLI_INPUT_ERROR");

    let (status, stdout, _) = run_cli(&["audit", "--help"]);
    assert!(status.success(), "subcommand --help must work");
    assert!(
        stdout.contains("Exit codes: 0 clean, 1 findings"),
        "{stdout}"
    );

    let (status, stdout, _) = run_cli(&["quickstart"]);
    assert!(status.success());
    assert!(
        (1200..=3000).contains(&stdout.len()),
        "quickstart is a short guide, got {} bytes",
        stdout.len()
    );
    for needle in [
        "serve-stdio",
        "get_design_brief",
        "audit_model_geometry",
        "render_view_snapshot",
    ] {
        assert!(stdout.contains(needle), "quickstart mentions {needle}");
    }
    let (status, stdout, _) = run_cli(&["info"]);
    assert!(status.success());
    let value: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["kernel"], "openarchi-core");
}

#[test]
fn brief_and_control_pack_cli_subcommands_work_headlessly() {
    let root = scratch("brief-cp");
    let project_dir = root.join("proj");
    let out_dir = root.join("cp-out");
    std::fs::create_dir_all(&project_dir).unwrap();
    let model_path = project_dir.join("model.openarchi.json");

    {
        let mut session = Session::start(&project_dir, &["--new"]);
        let target = session.send("get_target", None)["result"]["target"].clone();
        let rev = session.send("get_context", Some(target.clone()))["result"]["revision"]
            .as_u64()
            .unwrap();
        let batch = json!({
            "version": 1,
            "creates": [{
                "name": "cli_wall",
                "story": 0,
                "layer": 0,
                "material": "concrete",
                "semantic_key": "cli.wall",
                "scope": "shell",
                "geometry": {
                    "type": "wall",
                    "start": {"x": 0.0, "y": 0.0},
                    "end": {"x": 6.0, "y": 0.0},
                    "thickness": 0.25,
                    "height": 3.0
                }
            }],
            "edits": []
        });
        let prep = session.send(
            "prepare_native_change",
            Some(json!({"target": target, "expected_revision": rev, "change": batch})),
        );
        let preview_id = prep["result"]["preview_id"].as_str().unwrap().to_owned();
        let com = session.send(
            "commit_change",
            Some(json!({"target": target, "preview_id": preview_id, "request_id": "cli-seed-1"})),
        );
        assert!(com.get("result").is_some(), "{com}");
        let sav = session.send(
            "save_project",
            Some(json!({"target": target, "expected_revision": rev + 1, "filename": "model.openarchi.json"})),
        );
        assert_eq!(sav["result"]["status"], "saved", "{sav}");
        drop(session.stdin);
        let _ = session.child.wait();
    }

    let (status, stdout, stderr) = run_cli(&[
        "brief",
        "--file",
        model_path.to_str().unwrap(),
        "--profile",
        "standard",
    ]);
    assert!(status.success(), "brief failed: {stderr}\n{stdout}");
    let brief_val: Value = serde_json::from_str(&stdout).unwrap();
    assert!(brief_val["result"]["bytes"].as_u64().unwrap() <= 4096);
    assert_eq!(
        brief_val["result"]["brief"]["governance"]["semantic_key_count"],
        1
    );

    let (status, stdout, stderr) = run_cli(&[
        "control-pack",
        "--file",
        model_path.to_str().unwrap(),
        "--view",
        "perspective_3d",
        "--output-dir",
        out_dir.to_str().unwrap(),
        "--prefix",
        "cli_",
        "--width",
        "480",
    ]);
    assert!(status.success(), "control-pack failed: {stderr}\n{stdout}");
    let cp_val: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(cp_val["result"]["files"].as_object().unwrap().len(), 4);
    for ch in ["shaded", "line", "depth", "id_mask"] {
        assert!(
            out_dir.join(format!("cli_{ch}.png")).is_file(),
            "missing {ch}"
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cli_export_ifc_writes_deterministic_handoff_file_and_receipt() {
    use openarchi_core::storage::ProjectStorage;
    let root = scratch("export-ifc");
    let model_path = root.join("model.openarchi.json");
    let out_ifc = root.join("handoff.ifc");

    let mut project = openarchi_core::model::Project::default();
    let wall_id = project.add(
        0,
        openarchi_core::model::Material::Concrete,
        openarchi_core::model::Shape::Wall {
            start: openarchi_core::model::Point::new(0.0, 0.0),
            end: openarchi_core::model::Point::new(6.0, 0.0),
            thickness: 0.24,
            height: 3.0,
        },
    );
    let el = project
        .elements
        .iter_mut()
        .find(|e| e.id == wall_id)
        .unwrap();
    el.semantic_key = Some("cmp.ext.wall_south".into());
    el.scope = Some("compiled".into());
    el.compiled_from = Some(openarchi_core::model::CompiledFrom {
        zone_keys: vec!["zone.lobby".into()],
        edge_id: "ext:zone.lobby:S:0:0..6000".into(),
    });
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(&project, &model_path, &identity)
        .unwrap();

    let (status, stdout, stderr) = run_cli(&[
        "export-ifc",
        "--file",
        model_path.to_str().unwrap(),
        "--output",
        out_ifc.to_str().unwrap(),
    ]);
    assert!(status.success(), "export-ifc failed: {stderr}\n{stdout}");
    let val: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(val["result"]["receipt"]["validation_passed"], true);
    assert!(
        val["result"]["receipt"]["handoff_notice"]
            .as_str()
            .unwrap()
            .contains("not a statutory")
    );
    let ifc_text = std::fs::read_to_string(&out_ifc).unwrap();
    assert!(ifc_text.contains("Pset_WallCommon"));
    assert!(ifc_text.contains("OpenArchi_DesignIntent"));
    assert!(ifc_text.contains("IFCBOOLEAN(.T.)"));
    openarchi_core::ifc_export::validate_ifc4_text(&ifc_text).expect("valid IFC4");

    // Re-export using the same filename must be byte-for-byte identical.
    let run2_dir = root.join("run2");
    std::fs::create_dir_all(&run2_dir).unwrap();
    let out_ifc_2 = run2_dir.join("handoff.ifc");
    let (status2, stdout2, stderr2) = run_cli(&[
        "export-ifc",
        "--file",
        model_path.to_str().unwrap(),
        "--output",
        out_ifc_2.to_str().unwrap(),
    ]);
    assert!(
        status2.success(),
        "export-ifc #2 failed: {stderr2}\n{stdout2}"
    );
    let ifc_text_2 = std::fs::read_to_string(&out_ifc_2).unwrap();
    assert_eq!(ifc_text, ifc_text_2, "IFC4 export must be deterministic");
    let _ = std::fs::remove_dir_all(&root);
}
