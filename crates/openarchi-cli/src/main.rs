//! Headless OpenArchi CLI: a kernel-side interface with no window, no GPU and
//! no Unix socket requirement. `serve-stdio` speaks the same newline-delimited
//! JSON contract as the desktop automation endpoint; the remaining commands are
//! one-shot helpers built on that same in-memory host.

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport, write_frame};
use openarchi_core::project_repository::Repository;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

const MODEL_FILE: &str = "model.openarchi.json";

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn help() -> String {
    format!(
        "openarchi-cli {version}

Headless interface to the OpenArchi kernel. Never opens a window, GPU context or
Unix socket. Logs go to stderr; protocol and report JSON go to stdout.

USAGE:
    openarchi-cli <COMMAND> [OPTIONS]

COMMANDS:
    serve-stdio [--project <dir>] [--config-dir <dir>] [--new]
        Read one JSON request per stdin line and answer one JSON response per
        stdout line. Graceful shutdown on stdin EOF. Writes are enabled for this
        explicitly local process; the journal lives under --config-dir.

    audit --project <dir> [--profile core|standard] [--strict]
        Open the project headlessly, run audit_model_geometry and print the JSON
        report. Exit codes: 0 clean, 1 findings (errors; with --strict also
        warnings), 2 invalid invocation or host error.

    eval --spec <json-file> [--config-dir <dir>]
        Minimal in-memory evaluation runner: project or empty project, ordered
        IPC steps, an optional audit profile and 0-error/0-warning gates. Prints
        a deterministic JSON summary. Exit 0 pass, 1 gate failure, 2 error.

    brief (--file <model.openarchi.json> | --project <dir>) [--profile core|standard] [--max-bytes <n>]
        Print a bounded <=4KB Design Brief JSON for cold-start orientation.

    control-pack (--file <model.openarchi.json> | --project <dir>) --output-dir <dir> [--view perspective_3d|cutaway_axon|axon_3d|elevation|section] [--prefix <str>] [--width <px>] [--story <n>] [--azimuth <deg>] [--elevation <deg>]
        Export pixel-aligned Control Pack PNGs (shaded/line/depth/id_mask) and legend JSON.

    print-mcp-config [--client claude|codex|cursor]
        Print a copy-paste MCP configuration block with absolute local paths.

    quickstart
        Print the short golden-path guide shared with the MCP instructions.

    info                          Kernel name and model schema version
    help | -h | --help            This help text
    -V | --version                Version information

PROJECT LAYOUT:
    --project <dir> holds {model_file}. `--new` creates an empty project there and
    refuses to overwrite an existing model. save_project/reopen_project are bounded
    to that directory by file name only.
",
        version = version(),
        model_file = MODEL_FILE
    )
}

fn quickstart() -> String {
    format!(
        "OpenArchi headless quickstart (SDK v0.4.0)
==========================================
1. Start & orient in one read (<4KB)
   openarchi-cli serve-stdio --project ./my-project --new
   Call get_target, then get_design_brief (<=4096B summary of stories, grids,
   zones, semantic_keys, locks, branches, and open audit findings).

2. Or wire an MCP client in one step
   openarchi-cli print-mcp-config --client claude
   scripts/openarchi-mcp.py defaults to headless openarchi-cli (no socket/PYTHONPATH).

3. Governed modeling with SDK v0.4.0
   from openarchi import ...
   Assign semantic_key and scope (allowed_scopes on batch), never mutate
   manual_lock=true elements, and explore options via manage_branches
   (fork -> switch -> edit -> diff -> commit). Run scripts via run_modeling_script.

4. Audit & fix hints
   audit_model_geometry(profile=standard) checks 12 rules; follow fix_hint on
   errors and governance rejections.

5. Control Pack & visual review
   render_view_snapshot(view=arch_review|cutaway_axon) or pass control_pack to
   export pixel-aligned shaded, line, depth, id_mask PNGs + legend JSON.

6. Save cleanly
   save_project writes to base branch only; non-base branches must switch or
   commit first.

Environment:
   OPENARCHI_CLI_BIN   absolute openarchi-cli path used by the Python bridge
   OPENARCHI_REPO_ROOT repository root used by print-mcp-config/eval scripts
   OPENARCHI_SDK_PATH  override the bundled tools/python-sdk directory
"
    )
}

fn info() -> String {
    json!({
        "kernel": "openarchi-core",
        "schema_version": openarchi_core::precision::MODEL_SCHEMA_VERSION,
        "geometry_policy_version": openarchi_core::precision::GEOMETRY_POLICY_VERSION,
        "cli_version": version(),
        "transport": "headless-stdio+unix-socket",
    })
    .to_string()
}

struct Failure {
    code: &'static str,
    message: String,
    exit: i32,
}

impl Failure {
    fn usage(message: impl Into<String>) -> Self {
        Self {
            code: "CLI_INPUT_ERROR",
            message: message.into(),
            exit: 2,
        }
    }
    fn io(message: impl Into<String>) -> Self {
        Self {
            code: "CLI_IO_ERROR",
            message: message.into(),
            exit: 2,
        }
    }
}

fn invalid_argument(message: impl Into<String>) -> Failure {
    Failure::usage(message)
}

/// Parsed `--flag value` pairs for one subcommand.
struct Args {
    values: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(raw: &[String], allowed: &[&str]) -> Result<Self, Failure> {
        let mut values: Vec<(String, Option<String>)> = Vec::new();
        let mut index = 0;
        while index < raw.len() {
            let item = &raw[index];
            if let Some(name) = item.strip_prefix("--") {
                let (name, inline) = match name.split_once('=') {
                    Some((name, value)) => (name.to_string(), Some(value.to_string())),
                    None => (name.to_string(), None),
                };
                if !allowed.contains(&name.as_str()) {
                    return Err(invalid_argument(format!("unknown option --{name}")));
                }
                let value = match inline {
                    Some(value) => Some(value),
                    None if index + 1 < raw.len() && !raw[index + 1].starts_with("--") => {
                        index += 1;
                        Some(raw[index].clone())
                    }
                    None => None,
                };
                values.push((name, value));
            } else if item.starts_with('-') && item != "-" {
                return Err(invalid_argument(format!("unknown option {item}")));
            } else {
                return Err(invalid_argument(format!("unexpected argument {item}")));
            }
            index += 1;
        }
        Ok(Self { values })
    }

    fn flag(&self, name: &str) -> bool {
        self.values.iter().any(|(key, _)| key == name)
    }

    fn value(&self, name: &str) -> Option<String> {
        self.values
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.clone())
    }

    fn require(&self, name: &str) -> Result<String, Failure> {
        self.value(name)
            .ok_or_else(|| invalid_argument(format!("--{name} is required")))
    }
}

fn model_path(dir: &Path) -> PathBuf {
    dir.join(MODEL_FILE)
}

fn load_or_create(dir: &Path, new: bool) -> Result<PathBuf, Failure> {
    let path = model_path(dir);
    std::fs::create_dir_all(dir).map_err(|error| Failure::io(error.to_string()))?;
    if new && path.exists() {
        return Err(Failure {
            code: "PROJECT_EXISTS",
            message: format!("{} already exists; refusing --new", path.display()),
            exit: 2,
        });
    }
    if !path.exists() {
        let project = openarchi_core::model::Project::default();
        let identity = openarchi_core::storage::new_document_identity();
        openarchi_core::storage::save_document(&project, &path, &identity)
            .map_err(|error| Failure::io(error))?;
    }
    Ok(path)
}

fn open_host_file(path: &Path) -> Result<ApplicationHost, Failure> {
    let (project, version, identity) = openarchi_core::storage::load_document(path)
        .map_err(|error| Failure::io(format!("{}: {error}", path.display())))?;
    let mut host = ApplicationHost::new(project);
    if let Some(identity) = identity {
        host.document
            .editor
            .adopt_document_identity(identity)
            .map_err(Failure::io)?;
    }
    host.document.editor.bind_file_generation(version.token());
    host.document
        .editor
        .bind_file_path(Some(path.to_path_buf()));
    Ok(host)
}

fn resolve_project_and_file(args: &Args) -> Result<(PathBuf, PathBuf), Failure> {
    match (args.value("file"), args.value("project")) {
        (Some(_), Some(_)) => Err(invalid_argument(
            "pass either --file or --project, not both",
        )),
        (Some(file), None) => {
            let model_file = absolute(PathBuf::from(file));
            let dir = model_file
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            Ok((dir, model_file))
        }
        (None, Some(project)) => {
            let dir = absolute(PathBuf::from(project));
            let model_file = model_path(&dir);
            Ok((dir, model_file))
        }
        (None, None) => Err(invalid_argument("--file or --project is required")),
    }
}

fn with_session_file<T>(
    project: &Path,
    model_file: &Path,
    config: Option<String>,
    new: bool,
    run: impl FnOnce(&mut HeadlessTransport<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    if new {
        load_or_create(project, true)?;
    } else if !model_file.is_file() {
        return Err(Failure::io(format!(
            "{}: model file does not exist",
            model_file.display()
        )));
    }
    let mut host = open_host_file(model_file)?;
    let repository = Repository::open(project).ok();
    let options = HeadlessOptions {
        write_enabled: true,
        journal_directory: Some(config_root(project, config).join("automation-journal")),
        file_root: Some(absolute(project)),
    };
    let mut transport = HeadlessTransport::attach(&mut host, repository.as_ref(), options)
        .map_err(|error| Failure {
            code: "TRANSPORT_UNAVAILABLE",
            message: error.to_string(),
            exit: 2,
        })?;
    transport.bind_file(model_file.to_path_buf());
    run(&mut transport)
}

fn with_session<T>(
    project: &Path,
    config: Option<String>,
    new: bool,
    run: impl FnOnce(&mut HeadlessTransport<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let document = load_or_create(project, new)?;
    with_session_file(project, &document, config, false, run)
}

fn call(transport: &mut HeadlessTransport<'_>, method: &str, params: Option<Value>) -> Value {
    let mut frame = json!({"method": method});
    if let Some(params) = params {
        frame["params"] = params;
    }
    let line = serde_json::to_vec(&frame).unwrap_or_default();
    transport.handle_line(&line)
}

fn target_and_revision(transport: &mut HeadlessTransport<'_>) -> Result<(Value, u64), Failure> {
    let target = call(transport, "get_target", None)
        .get("result")
        .and_then(|value| value.get("target").cloned())
        .ok_or_else(|| invalid_argument("get_target failed on the headless host"))?;
    let context = call(transport, "get_context", Some(target.clone()));
    let revision = context
        .get("result")
        .and_then(|value| value.get("revision"))
        .and_then(Value::as_u64)
        .ok_or_else(|| invalid_argument("get_context failed on the headless host"))?;
    Ok((target, revision))
}

fn serve_stdio(args: &Args) -> Result<i32, Failure> {
    let project = absolute(PathBuf::from(
        args.value("project").unwrap_or_else(|| ".".into()),
    ));
    let config = args.value("config-dir");
    let new = args.flag("new");
    eprintln!(
        "openarchi-cli: headless serve-stdio project={} writes=on",
        project.display()
    );
    with_session(&project, config, new, |transport| {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        let mut input = BufReader::new(stdin.lock());
        let mut output = stdout.lock();
        let mut frame = Vec::new();
        loop {
            frame.clear();
            let read = input
                .read_until(b'\n', &mut frame)
                .map_err(|error| Failure::io(error.to_string()))?;
            if read == 0 {
                break;
            }
            if frame.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let response = transport.handle_line(&frame);
            write_frame(&mut output, &response).map_err(|error| Failure::io(error.to_string()))?;
        }
        Ok(0)
    })
}

fn audit(args: &Args) -> Result<i32, Failure> {
    let project = absolute(PathBuf::from(args.require("project")?));
    let profile = args.value("profile").unwrap_or_else(|| "standard".into());
    if !matches!(profile.as_str(), "core" | "standard") {
        return Err(invalid_argument("--profile must be core or standard"));
    }
    let strict = args.flag("strict");
    let report = with_session(&project, args.value("config-dir"), false, |transport| {
        let (target, revision) = target_and_revision(transport)?;
        Ok(call(
            transport,
            "audit_model_geometry",
            Some(json!({
                "target": target,
                "expected_revision": revision,
                "profile": profile,
            })),
        ))
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    let Some(result) = report.get("result") else {
        return Ok(2);
    };
    let summary = &result["summary"];
    let errors = summary["error_count"].as_u64().unwrap_or(0);
    let warnings = summary["warning_count"].as_u64().unwrap_or(0);
    if errors > 0 || (strict && warnings > 0) {
        Ok(1)
    } else {
        Ok(0)
    }
}

fn eval(args: &Args) -> Result<i32, Failure> {
    let spec_path = absolute(PathBuf::from(args.require("spec")?));
    let raw = std::fs::read(&spec_path)
        .map_err(|error| Failure::io(format!("{}: {error}", spec_path.display())))?;
    let spec: Value = serde_json::from_slice(&raw)
        .map_err(|error| invalid_argument(format!("invalid eval spec: {error}")))?;
    let project_value = spec
        .get("project")
        .and_then(Value::as_str)
        .map(PathBuf::from);
    let base = spec_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let project = absolute(match project_value {
        Some(path) if path.is_absolute() => path,
        Some(path) => base.join(path),
        None => base.join("eval-project"),
    });
    let new = spec.get("new").and_then(Value::as_bool).unwrap_or(false);
    let profile = spec
        .get("audit_profile")
        .and_then(Value::as_str)
        .unwrap_or("standard")
        .to_string();
    if !matches!(profile.as_str(), "core" | "standard") {
        return Err(invalid_argument("audit_profile must be core or standard"));
    }
    let expect_errors = spec
        .pointer("/expect/errors")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let expect_warnings = spec
        .pointer("/expect/warnings")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let steps: Vec<Value> = spec
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let (summary, exit) = with_session(&project, args.value("config-dir"), new, |transport| {
        let mut log = Vec::new();
        let mut failed = false;
        for step in &steps {
            let method = step.get("method").and_then(Value::as_str);
            let Some(method) = method else {
                log.push(json!({"method": null, "ok": false, "error": "MISSING_METHOD"}));
                failed = true;
                continue;
            };
            let params = step.get("params").cloned();
            let response = call(transport, method, params);
            let error = response
                .get("error")
                .and_then(|value| value.get("code"))
                .cloned();
            if error.is_some() {
                failed = true;
            }
            log.push(json!({"method": method, "ok": error.is_none(), "error": error}));
            if failed {
                break;
            }
        }
        let mut audit_report = Value::Null;
        let mut counts = (0u64, 0u64);
        if !failed && spec.get("audit_profile").is_some() {
            let (target, revision) = target_and_revision(transport)?;
            let report = call(
                transport,
                "audit_model_geometry",
                Some(json!({
                    "target": target,
                    "expected_revision": revision,
                    "profile": profile,
                })),
            );
            counts = (
                report
                    .pointer("/result/summary/error_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                report
                    .pointer("/result/summary/warning_count")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
            );
            audit_report = report
                .get("result")
                .cloned()
                .unwrap_or_else(|| report.clone());
        }
        let context = call(transport, "get_context", None);
        let revision = context
            .pointer("/result/revision")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let gates_ok = !failed && counts.0 <= expect_errors && counts.1 <= expect_warnings;
        let summary = json!({
            "schema_version": 1,
            "spec": spec_path.to_string_lossy(),
            "project": project.to_string_lossy(),
            "new": new,
            "steps": log,
            "audit_profile": if spec.get("audit_profile").is_some() { Value::String(profile.clone()) } else { Value::Null },
            "audit": audit_report,
            "observed": {"error_count": counts.0, "warning_count": counts.1},
            "expect": {"errors": expect_errors, "warnings": expect_warnings},
            "revision": revision,
            "status": if gates_ok { "pass" } else { "fail" },
        });
        Ok((summary, if gates_ok { 0 } else { 1 }))
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&summary).unwrap_or_default()
    );
    Ok(exit)
}

fn repo_root() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("OPENARCHI_REPO_ROOT") {
        let root = PathBuf::from(root);
        if root.join("scripts/openarchi-mcp.py").exists() {
            return Some(root);
        }
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        candidates.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    for start in candidates {
        for ancestor in start.ancestors() {
            if ancestor.join("scripts/openarchi-mcp.py").exists() {
                return Some(ancestor.to_path_buf());
            }
        }
    }
    None
}

fn cli_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| std::path::absolute(&path).ok())
        .unwrap_or_else(|| PathBuf::from("openarchi-cli"))
}

fn config_root(project: &Path, explicit: Option<String>) -> PathBuf {
    explicit
        .map(PathBuf::from)
        .unwrap_or_else(|| project.join(".openarchi"))
}

fn absolute(path: impl AsRef<Path>) -> PathBuf {
    std::path::absolute(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf())
}

fn brief(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let profile = args.value("profile").unwrap_or_else(|| "standard".into());
    if !matches!(profile.as_str(), "core" | "standard") {
        return Err(invalid_argument("--profile must be core or standard"));
    }
    let max_bytes = match args.value("max-bytes") {
        Some(raw) => raw
            .parse::<usize>()
            .map_err(|_| invalid_argument("--max-bytes must be an integer in 512..=16384"))?,
        None => 4096,
    };
    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            Ok(call(
                transport,
                "get_design_brief",
                Some(json!({
                    "target": target,
                    "expected_revision": revision,
                    "audit_profile": profile,
                    "max_bytes": max_bytes,
                })),
            ))
        },
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&response).unwrap_or_default()
    );
    Ok(if response.get("result").is_some() {
        0
    } else {
        2
    })
}

fn control_pack(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let output_dir = absolute(PathBuf::from(args.require("output-dir")?));
    let view_kind = args
        .value("view")
        .unwrap_or_else(|| "perspective_3d".into());
    let prefix = args.value("prefix");
    let width = match args.value("width") {
        Some(raw) => Some(
            raw.parse::<u32>()
                .map_err(|_| invalid_argument("--width must be an integer in 320..=2000"))?,
        ),
        None => None,
    };
    let story = match args.value("story") {
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| invalid_argument("--story must be an integer"))?,
        None => 0,
    };
    let azimuth_deg = match args.value("azimuth") {
        Some(raw) => raw
            .parse::<f64>()
            .map_err(|_| invalid_argument("--azimuth must be numeric degrees"))?,
        None => -135.0,
    };
    let elevation_deg = match args.value("elevation") {
        Some(raw) => raw
            .parse::<f64>()
            .map_err(|_| invalid_argument("--elevation must be numeric degrees"))?,
        None => 22.0,
    };

    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            let view = match view_kind.as_str() {
                "perspective_3d" => {
                    let query = call(
                        transport,
                        "query_model",
                        Some(json!({
                            "target": target,
                            "expected_revision": revision,
                            "fields": ["bounds"],
                            "limit": 100
                        })),
                    );
                    let mut min = [f64::INFINITY; 3];
                    let mut max = [f64::NEG_INFINITY; 3];
                    if let Some(elements) =
                        query.pointer("/result/elements").and_then(Value::as_array)
                    {
                        for el in elements {
                            if let (Some(bmin), Some(bmax)) = (
                                el.pointer("/bounds/min").and_then(Value::as_array),
                                el.pointer("/bounds/max").and_then(Value::as_array),
                            ) && bmin.len() == 3
                                && bmax.len() == 3
                            {
                                for i in 0..3 {
                                    if let (Some(lo), Some(hi)) =
                                        (bmin[i].as_f64(), bmax[i].as_f64())
                                    {
                                        min[i] = min[i].min(lo);
                                        max[i] = max[i].max(hi);
                                    }
                                }
                            }
                        }
                    }
                    let (cx, cy, cz, radius) = if min[0].is_finite() && max[0].is_finite() {
                        let dx = (max[0] - min[0]).max(4.0);
                        let dy = (max[1] - min[1]).max(4.0);
                        let dz = (max[2] - min[2]).max(3.0);
                        (
                            0.5 * (min[0] + max[0]),
                            0.5 * (min[1] + max[1]),
                            0.45 * (min[2] + max[2]),
                            (dx * dx + dy * dy + dz * dz).sqrt() * 0.95,
                        )
                    } else {
                        (0.0, 0.0, 1.5, 18.0)
                    };
                    let az = azimuth_deg.to_radians();
                    let el = elevation_deg.to_radians().clamp(0.05, 1.45);
                    let horiz = radius * el.cos();
                    json!({
                        "kind": "perspective_3d",
                        "eye_m": [cx + horiz * az.cos(), cy + horiz * az.sin(), cz + radius * el.sin()],
                        "target_m": [cx, cy, cz],
                        "fov_deg": 40.0
                    })
                }
                "cutaway_axon" => {
                    let az = azimuth_deg.to_radians();
                    json!({
                        "kind": "cutaway_axon",
                        "story": story,
                        "view_direction": [-az.cos(), -az.sin(), -0.8]
                    })
                }
                "axon_3d" => json!({"kind": "axon_3d"}),
                "elevation" => json!({"kind": "elevation", "direction": "south"}),
                "section" => json!({"kind": "section", "cut_x": 0.0, "look_positive": true}),
                other => {
                    return Err(invalid_argument(format!(
                        "--view '{other}' must be perspective_3d, cutaway_axon, axon_3d, elevation or section"
                    )));
                }
            };
            let mut params = json!({
                "target": target,
                "expected_revision": revision,
                "view": view,
                "control_pack": {
                    "output_dir": output_dir.to_string_lossy(),
                    "prefix": prefix.unwrap_or_default()
                }
            });
            if let Some(w) = width {
                params["max_width"] = json!(w);
            }
            Ok(call(transport, "render_view_snapshot", Some(params)))
        },
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&response).unwrap_or_default()
    );
    Ok(if response.get("result").is_some() {
        0
    } else {
        2
    })
}

fn print_mcp_config(args: &Args) -> Result<i32, Failure> {
    let client = args.value("client").unwrap_or_else(|| "claude".into());
    if !matches!(client.as_str(), "claude" | "codex" | "cursor") {
        return Err(invalid_argument("--client must be claude, codex or cursor"));
    }
    let root = repo_root().ok_or_else(|| Failure {
        code: "MCP_SCRIPT_NOT_FOUND",
        message: "cannot locate scripts/openarchi-mcp.py; set OPENARCHI_REPO_ROOT".into(),
        exit: 2,
    })?;
    let script = root.join("scripts/openarchi-mcp.py");
    let python = std::env::var("OPENARCHI_PYTHON").unwrap_or_else(|_| "python3".into());
    let cli = cli_binary();
    let server = json!({
        "command": python,
        "args": [script.to_string_lossy()],
        "env": {"OPENARCHI_CLI_BIN": cli.to_string_lossy()},
    });
    let key = if client == "codex" {
        "mcp_servers"
    } else {
        "mcpServers"
    };
    let mut document = json!({ key: {"openarchi": server.clone()} });
    document["client"] = Value::String(client.clone());
    document["notes"] = json!(if client == "codex" {
        "Add this block to ~/.codex/config.toml as TOML: [mcp_servers.openarchi] command/args/env. The JSON above lists the same values."
    } else {
        "Paste the mcpServers block into the client's MCP settings. The bridge defaults to this headless CLI; pass --socket only to join a running desktop instance."
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&document).unwrap_or_default()
    );
    Ok(0)
}

fn run() -> Result<i32, Failure> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = raw.first() else {
        println!("{}", help());
        return Ok(0);
    };
    let rest = &raw[1..];
    // `--help` is valid on every subcommand; the single help text documents all
    // of them, including the audit/eval exit-code contract.
    if rest.iter().any(|item| item == "-h" || item == "--help") {
        println!("{}", help());
        return Ok(0);
    }
    match command.as_str() {
        "help" | "-h" | "--help" => {
            println!("{}", help());
            Ok(0)
        }
        "-V" | "--version" => {
            println!("openarchi-cli {}", version());
            Ok(0)
        }
        "info" => {
            println!("{}", info());
            Ok(0)
        }
        "quickstart" => {
            print!("{}", quickstart());
            Ok(0)
        }
        "serve-stdio" => serve_stdio(&Args::parse(rest, &["project", "config-dir", "new"])?),
        "audit" => audit(&Args::parse(
            rest,
            &["project", "profile", "strict", "config-dir"],
        )?),
        "brief" => brief(&Args::parse(
            rest,
            &["file", "project", "profile", "max-bytes", "config-dir"],
        )?),
        "control-pack" => control_pack(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "view",
                "output-dir",
                "prefix",
                "width",
                "story",
                "azimuth",
                "elevation",
                "config-dir",
            ],
        )?),
        "eval" => eval(&Args::parse(rest, &["spec", "config-dir"])?),
        "print-mcp-config" => print_mcp_config(&Args::parse(rest, &["client"])?),
        other => Err(invalid_argument(format!(
            "unknown command '{other}'\n\n{}",
            help()
        ))),
    }
}

fn main() {
    let code = match run() {
        Ok(code) => code,
        Err(failure) => {
            let error = json!({
                "error": {"code": failure.code, "message": failure.message},
            });
            println!("{}", serde_json::to_string(&error).unwrap_or_default());
            failure.exit
        }
    };
    std::io::stdout().flush().ok();
    std::process::exit(code);
}
