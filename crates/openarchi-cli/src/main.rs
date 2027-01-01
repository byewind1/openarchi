//! Headless OpenArchi CLI: a kernel-side interface with no window, no GPU and
//! no Unix socket requirement. `serve-stdio` speaks the same newline-delimited
//! JSON contract as the desktop automation endpoint; the remaining commands are
//! one-shot helpers built on that same in-memory host.

use openarchi_core::application_host::ApplicationHost;
use openarchi_core::automation_transport::{HeadlessOptions, HeadlessTransport, write_frame};
use openarchi_core::project_repository::Repository;
use openarchi_core::storage::ProjectStorage;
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

    oadp-context (--file <model.openarchi.json> | --project <dir>) [--story <n>] [--format concise|detailed] [--max-bytes <n>]
        Print OADP architect design context (<=4KB concise default).

    oadp-audit (--file <model.openarchi.json> | --project <dir>) [--story <n>] [--rule-pack <json-file>]
        Run OADP 6-dimension architectural audit and print Steering Error JSON.

    oadp-view (--file <model.openarchi.json> | --project <dir>) --output <png> [--view plan|section|elevation|axonometric_cut] [--story <n>] [--crop-entities <k1,k2>] [--overlays <o1,o2>] [--resolution <WxH>]
        Render OADP annotated semantic review PNG with room labels, audit markers, locks, flow arrows, site envelope and scale.

    oadp-site (--file <model.openarchi.json> | --project <dir>) [--apply <json-file>] [--dry-run] [--idempotency-key <key>] [--json]
        Inspect site constraints/envelope summary, or validate/apply a SiteConstraints JSON via oa_define_site_envelope.

    oadp-compare (--files <a.json,b.json,...> | --file <a.json> --file <b.json> ...) [--baseline <name>]
        Read-only offline KPI comparison across 2+ project JSON files using the same metrics as oa_explore_branches(compare_kpis).

    oadp-compile (--file <model.openarchi.json> | --project <dir>) [--story <n>] [--zones <k1,k2>] [--wwr-north <f>] [--wwr-south <f>] [--wwr-east <f>] [--wwr-west <f>] [--no-slabs] [--dry-run] [--idempotency-key <key>] [--json]
        Compile closed orthogonal Zone elements into walls, WWR windows, flow/adjacent doors and optional slabs via oa_compile_zones_to_bim.

    export-ifc (--file <model.openarchi.json> | --project <dir>) --output <out.ifc> [--no-geometry]
        Export a deterministic IFC4 STEP-21 handoff model with Pset_WallCommon, OpenArchi_DesignIntent, and read-only audit receipt JSON.

    import-ifc (--file <in.ifc> | --ifc <in.ifc>) [--cli <path-to-openbim-ifc>] [--dry-run] [--output <out.openarchi.json>] [--json]
        Import an IFC file through the external openbim-ifc converter (AGPL-3.0-or-later OR Commercial; spawned as a separate process, never linked or downloaded). Emits the unified import receipt as readable text unless --json is supplied; writes a new project JSON unless --dry-run. Converter lookup: --cli, OPENARCHI_IFC_CLI, PATH.

    import-skp (--file <in.skp>) [--cli <path-to-openskp>] [--dry-run] [--output <out.openarchi.json>] [--json]
        Import a SketchUp .skp file through the external openskp converter (MIT; spawned as a separate process, never linked or downloaded). Native SketchUp polygon faces become editable ConceptMass envelopes; open sheets stay open (zero volume, excluded from GFA). Emits the unified import receipt as readable text unless --json is supplied; writes a new project JSON unless --dry-run. Converter lookup: --cli, OPENARCHI_SKP_CLI, PATH, ~/.cargo/bin/openskp.

    ifc-tree (--file <model.openarchi.json> | --project <dir>) [--json]
        Read the stored IFC semantic spatial hierarchy (Project→Site→Building→Storey→Space) without modifying the project.

    ifc-elements (--file <model.openarchi.json> | --project <dir>) [--type <IfcType>] [--json]
        List stored IFC semantic elements, optionally filtered by IFC entity type.

    ifc-properties (--file <model.openarchi.json> | --project <dir>) (--global-id <GlobalId> | --name <name>) [--json]
        Read one stored IFC semantic element's property sets and relationships.

    add-story (--file <model.openarchi.json> | --project <dir>) --name <name> --elevation <m> [--output <out.openarchi.json>]
        Append one story with an absolute elevation in metres; negative valley/basement levels and independent roof-only levels are supported. Writes the project back (or to --output) through ProjectStorage in one undoable model transaction.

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
        "OpenArchi headless quickstart (SDK v0.5.0)
==========================================
1. Start & orient in one read (<4KB)
   openarchi-cli serve-stdio --project ./my-project --new
   Call get_target, then get_design_brief (<=4096B summary of stories, grids,
   zones, semantic_keys, locks, branches, and open audit findings).

2. Or wire an MCP client in one step
   openarchi-cli print-mcp-config --client claude
   scripts/openarchi-mcp.py defaults to headless openarchi-cli (no socket/PYTHONPATH).

3. Governed modeling with SDK v0.5.0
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

    fn all_values(&self, name: &str) -> Vec<String> {
        self.values
            .iter()
            .filter(|(key, _)| key == name)
            .filter_map(|(_, value)| value.clone())
            .collect()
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
        openarchi_core::storage::default_storage()
            .save_document(&project, &path, &identity)
            .map_err(Failure::io)?;
    }
    Ok(path)
}

fn open_host_file(path: &Path) -> Result<ApplicationHost, Failure> {
    let (project, version, identity) = openarchi_core::storage::default_storage()
        .load_document(path)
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

fn receipt_human_text(title: &str, receipt: &openarchi_core::receipt::Receipt) -> String {
    let mut lines = Vec::new();
    lines.push(format!("OpenArchi {title}"));
    lines.push(format!(
        "operation_kind: {}",
        match receipt.operation_kind {
            openarchi_core::receipt::ReceiptOperationKind::Import => "import",
            openarchi_core::receipt::ReceiptOperationKind::ProposalApply => "proposal_apply",
        }
    ));
    if let Some(apply_id) = &receipt.apply_id {
        lines.push(format!("apply_id: {apply_id}"));
    }
    lines.push(format!("input_digest: {}", receipt.input_digest));
    lines.push(format!(
        "replay_fingerprint: {}",
        receipt.replay_fingerprint
    ));
    let (added, modified, removed) = receipt.affected.counts();
    lines.push(format!(
        "affected: added={added} modified={modified} removed={removed}"
    ));
    for (marker, items) in [
        ('+', &receipt.affected.added),
        ('~', &receipt.affected.modified),
        ('-', &receipt.affected.removed),
    ] {
        for item in items {
            lines.push(format!("  {marker} #{} {}", item.id, item.description));
        }
    }
    lines.push(format!(
        "property_diff: added={} modified={} removed={} changes={}",
        receipt.property_diff.added,
        receipt.property_diff.modified,
        receipt.property_diff.removed,
        receipt.property_diff.changes.len()
    ));
    for change in &receipt.property_diff.changes {
        let before = change
            .before
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .unwrap_or_else(|| "null".into());
        let after = change
            .after
            .as_ref()
            .map(|v| serde_json::to_string(v).unwrap_or_default())
            .unwrap_or_else(|| "null".into());
        lines.push(format!(
            "  #{} {}: {} -> {}",
            change.element_id, change.field, before, after
        ));
    }
    lines.push(format!(
        "undo_ref: in_undo_stack={} command_id={}",
        receipt.undo_ref.in_undo_stack,
        receipt.undo_ref.command_id.as_deref().unwrap_or("-")
    ));
    if let Some(loss) = &receipt.loss {
        lines.push(format!(
            "loss: semantic_usable={} geometry_only={} parameter_missing={}",
            loss.semantic_usable, loss.geometry_only, loss.parameter_missing
        ));
    } else {
        lines.push("loss: none".into());
    }
    lines.join("\n")
}

fn emit_receipt_result(args: &Args, title: &str, result: &Value) -> Result<(), Failure> {
    if args.flag("json") || result.get("receipt").is_none() {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({ "result": result })).unwrap_or_default()
        );
        return Ok(());
    }
    let receipt: openarchi_core::receipt::Receipt =
        serde_json::from_value(result["receipt"].clone())
            .map_err(|e| Failure::io(format!("result receipt could not be decoded: {e}")))?;
    let mut text = receipt_human_text(title, &receipt);
    if let Some(status) = result.get("status").and_then(Value::as_str) {
        text.push_str(&format!("\nstatus: {status}"));
    }
    if let Some(output) = result.get("output").and_then(Value::as_str) {
        text.push_str(&format!("\noutput: {output}"));
    }
    if let Some(path) = result.get("receipt_path").and_then(Value::as_str) {
        text.push_str(&format!("\nreceipt_path: {path}"));
    }
    println!("{text}");
    Ok(())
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
    let result = with_session(&project, config, new, |transport| {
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
                openarchi_core::runtime_temp::cleanup_session();
                break;
            }
            if frame.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let response = transport.handle_line(&frame);
            write_frame(&mut output, &response).map_err(|error| Failure::io(error.to_string()))?;
        }
        Ok(0)
    });
    openarchi_core::runtime_temp::cleanup_session();
    result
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

fn load_query_project(args: &Args) -> Result<openarchi_core::model::Project, Failure> {
    let (_, model_file) = resolve_project_and_file(args)?;
    let (project, _, _) = openarchi_core::storage::default_storage()
        .load_document(&model_file)
        .map_err(|error| Failure::io(format!("{}: {error}", model_file.display())))?;
    Ok(project)
}

fn print_spatial_nodes(
    lines: &mut Vec<String>,
    nodes: &[openarchi_core::ifc_semantic::IfcSpatialNode],
    depth: usize,
) {
    for node in nodes {
        lines.push(format!(
            "{}{} #{} {}",
            "  ".repeat(depth),
            node.entity_type,
            node.ifc_id
                .map_or_else(|| "-".to_owned(), |id| id.to_string()),
            node.name.as_deref().unwrap_or("-")
        ));
        print_spatial_nodes(lines, &node.children, depth + 1);
    }
}

fn ifc_tree(args: &Args) -> Result<i32, Failure> {
    let project = load_query_project(args)?;
    let layer = &project.ifc_semantics;
    if args.flag("json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "result": {
                    "spatial_node_count": layer.spatial_node_count(),
                    "spatial": layer.spatial,
                }
            }))
            .unwrap_or_default()
        );
    } else if layer.spatial.is_empty() {
        println!("IFC semantic layer is empty");
    } else {
        let mut lines = Vec::new();
        print_spatial_nodes(&mut lines, &layer.spatial, 0);
        println!("{}", lines.join("\n"));
    }
    Ok(0)
}

fn ifc_elements(args: &Args) -> Result<i32, Failure> {
    let project = load_query_project(args)?;
    let layer = &project.ifc_semantics;
    let filter = args
        .value("type")
        .map(|value| openarchi_core::ifc_import::canonical_type_name(&value));
    let elements: Vec<&openarchi_core::ifc_semantic::IfcSemanticElement> = layer
        .elements
        .iter()
        .filter(|element| {
            filter
                .as_deref()
                .is_none_or(|kind| element.entity_type == kind)
        })
        .collect();
    if args.flag("json") {
        let rows: Vec<Value> = elements
            .iter()
            .map(|element| {
                json!({
                    "ifc_id": element.ifc_id,
                    "global_id": element.global_id,
                    "entity_type": element.entity_type,
                    "name": element.name,
                    "property_set_count": element.property_sets.len(),
                    "property_count": element.property_sets.iter().map(|set| set.properties.len()).sum::<usize>(),
                    "brep_count": element.breps.len(),
                    "brep_face_count": element.breps.iter().map(|brep| brep.faces.len()).sum::<usize>(),
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "result": {"count": rows.len(), "elements": rows}
            }))
            .unwrap_or_default()
        );
    } else {
        for element in elements {
            println!(
                "#{} {} {} {}",
                element
                    .ifc_id
                    .map_or_else(|| "-".to_owned(), |id| id.to_string()),
                element.global_id.as_deref().unwrap_or("-"),
                element.entity_type,
                element.name.as_deref().unwrap_or("-")
            );
        }
    }
    Ok(0)
}

fn ifc_properties(args: &Args) -> Result<i32, Failure> {
    let project = load_query_project(args)?;
    let layer = &project.ifc_semantics;
    let element: &openarchi_core::ifc_semantic::IfcSemanticElement =
        match (args.value("global-id"), args.value("name")) {
            (Some(global_id), None) => layer.element_by_global_id(global_id.trim()),
            (None, Some(name)) => layer
                .elements
                .iter()
                .find(|element| element.name.as_deref() == Some(name.trim())),
            (Some(_), Some(_)) => {
                return Err(invalid_argument(
                    "pass either --global-id or --name, not both",
                ));
            }
            (None, None) => {
                return Err(invalid_argument("--global-id or --name is required"));
            }
        }
        .ok_or_else(|| Failure::io("IFC semantic element was not found".to_owned()))?;
    let relations: Vec<Value> = layer
        .relationships
        .iter()
        .filter(|relation| {
            relation.relating_id == element.ifc_id
                || element
                    .ifc_id
                    .is_some_and(|id| relation.related_ids.contains(&id))
        })
        .map(|relation| {
            json!({
                "kind": relation.kind,
                "global_id": relation.global_id,
                "relating_id": relation.relating_id,
                "related_ids": relation.related_ids,
            })
        })
        .collect();
    let brep_face_count: usize = element.breps.iter().map(|brep| brep.faces.len()).sum();
    if args.flag("json") {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "result": {
                    "ifc_id": element.ifc_id,
                    "global_id": element.global_id,
                    "entity_type": element.entity_type,
                    "name": element.name,
                    "property_sets": element.property_sets,
                    "brep_count": element.breps.len(),
                    "brep_face_count": brep_face_count,
                    "relations": relations,
                }
            }))
            .unwrap_or_default()
        );
    } else {
        println!("IFC type: {}", element.entity_type);
        println!("GlobalId: {}", element.global_id.as_deref().unwrap_or("-"));
        println!("Name: {}", element.name.as_deref().unwrap_or("-"));
        println!("Brep faces: {brep_face_count}");
        for set in &element.property_sets {
            println!("[{}]", set.name);
            for property in &set.properties {
                println!("  {}: {}", property.name, property.value);
            }
        }
        for relation in &relations {
            println!(
                "relation: {} relating={:?} related={:?}",
                relation["kind"].as_str().unwrap_or("-"),
                relation["relating_id"].as_u64(),
                relation["related_ids"]
            );
        }
    }
    Ok(0)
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

fn oadp_context(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let story = match args.value("story") {
        Some(raw) => Some(
            raw.parse::<u32>()
                .map_err(|_| invalid_argument("--story must be an integer"))?,
        ),
        None => None,
    };
    let format = args.value("format").unwrap_or_else(|| "concise".into());
    if !matches!(format.as_str(), "concise" | "detailed") {
        return Err(invalid_argument("--format must be concise or detailed"));
    }
    let max_bytes = match args.value("max-bytes") {
        Some(raw) => Some(
            raw.parse::<usize>()
                .map_err(|_| invalid_argument("--max-bytes must be an integer"))?,
        ),
        None => None,
    };
    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            let mut params = json!({
                "target": target,
                "expected_revision": revision,
                "response_format": format,
            });
            if let Some(s) = story {
                params["story_filter"] = json!(s);
            }
            if let Some(m) = max_bytes {
                params["max_bytes"] = json!(m);
            }
            Ok(call(transport, "oa_inspect_design_context", Some(params)))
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

fn oadp_audit(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let story = match args.value("story") {
        Some(raw) => Some(
            raw.parse::<u32>()
                .map_err(|_| invalid_argument("--story must be an integer"))?,
        ),
        None => None,
    };
    let rule_pack: Option<Value> = match args.value("rule-pack") {
        Some(path) => {
            let raw = std::fs::read(&path).map_err(|e| Failure::io(format!("{path}: {e}")))?;
            Some(
                serde_json::from_slice(&raw)
                    .map_err(|e| invalid_argument(format!("invalid rule pack JSON: {e}")))?,
            )
        }
        None => None,
    };
    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            let mut params = json!({
                "target": target,
                "expected_revision": revision,
            });
            if let Some(s) = story {
                params["story"] = json!(s);
            }
            if let Some(rp) = rule_pack {
                params["rule_pack"] = rp;
            }
            Ok(call(transport, "oa_audit_architecture", Some(params)))
        },
    )?;
    println!(
        "{}",
        serde_json::to_string_pretty(&response).unwrap_or_default()
    );
    if response.get("result").is_none() {
        return Ok(2);
    }
    let errs = response
        .pointer("/result/summary/error_count")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(if errs > 0 { 1 } else { 0 })
}

fn oadp_view(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let output = absolute(PathBuf::from(args.require("output")?));
    let view_type = args.value("view").unwrap_or_else(|| "plan".into());
    if !matches!(
        view_type.as_str(),
        "plan" | "section" | "elevation" | "axonometric_cut"
    ) {
        return Err(invalid_argument(
            "--view must be plan, section, elevation, or axonometric_cut",
        ));
    }
    let story = match args.value("story") {
        Some(raw) => raw
            .parse::<u32>()
            .map_err(|_| invalid_argument("--story must be an integer"))?,
        None => 0,
    };
    let crop: Option<Vec<String>> = args.value("crop-entities").map(|s| {
        s.split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect()
    });
    let overlays: Option<Vec<String>> = args.value("overlays").map(|s| {
        s.split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect()
    });
    let resolution = args.value("resolution");
    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            let mut params = json!({
                "target": target,
                "expected_revision": revision,
                "view_type": view_type,
                "story": story,
                "output_path": output.to_string_lossy(),
            });
            if let Some(c) = crop
                && !c.is_empty()
            {
                params["crop_to_entities"] = json!(c);
            }
            if let Some(o) = overlays
                && !o.is_empty()
            {
                params["overlays"] = json!(o);
            }
            if let Some(r) = resolution {
                params["resolution"] = json!(r);
            }
            Ok(call(transport, "oa_capture_annotated_view", Some(params)))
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

fn oadp_site(args: &Args) -> Result<i32, Failure> {
    let (project, model_file) = resolve_project_and_file(args)?;
    let dry_run = args.flag("dry-run");
    if let Some(apply_path) = args.value("apply") {
        let raw =
            std::fs::read(&apply_path).map_err(|e| Failure::io(format!("{apply_path}: {e}")))?;
        let input: Value = serde_json::from_slice(&raw)
            .map_err(|e| invalid_argument(format!("invalid site constraints JSON: {e}")))?;
        let plot_polygon: Vec<[f64; 2]> = serde_json::from_value(
            input
                .get("plot_polygon")
                .cloned()
                .ok_or_else(|| invalid_argument("site constraints JSON requires plot_polygon"))?,
        )
        .map_err(|e| invalid_argument(format!("invalid plot_polygon: {e}")))?;
        let north_angle_deg: Option<f64> = input
            .get("north_angle_deg")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()
            .map_err(|e| invalid_argument(format!("invalid north_angle_deg: {e}")))?;
        let setbacks = match input.get("setbacks") {
            Some(v) if !v.is_null() => serde_json::from_value(v.clone())
                .map_err(|e| invalid_argument(format!("invalid setbacks: {e}")))?,
            _ => Vec::new(),
        };
        let zoning_limits = serde_json::from_value(
            input
                .get("zoning_limits")
                .cloned()
                .ok_or_else(|| invalid_argument("site constraints JSON requires zoning_limits"))?,
        )
        .map_err(|e| invalid_argument(format!("invalid zoning_limits: {e}")))?;
        let source = serde_json::from_value(
            input
                .get("source")
                .cloned()
                .ok_or_else(|| invalid_argument("site constraints JSON requires source"))?,
        )
        .map_err(|e| invalid_argument(format!("invalid source: {e}")))?;
        let idempotency_key = if dry_run {
            args.value("idempotency-key")
        } else {
            Some(
                args.value("idempotency-key")
                    .unwrap_or_else(|| "cli-oadp-site".into()),
            )
        };
        let mut host = open_host_file(&model_file)?;
        let params = openarchi_core::oadp::site_envelope::DefineSiteEnvelopeParams {
            target: host.operation_target(),
            expected_revision: host.document.editor.revision,
            plot_polygon,
            north_angle_deg,
            setbacks,
            zoning_limits,
            source,
            dry_run,
            idempotency_key,
        };
        match openarchi_core::oadp::site_envelope::define_site_envelope(
            &mut host.document.editor,
            &params,
        ) {
            Ok(result) => {
                if !dry_run {
                    openarchi_core::storage::default_storage()
                        .save_document(
                            &host.document.editor.project,
                            &model_file,
                            host.document.editor.project_identity(),
                        )
                        .map_err(Failure::io)?;
                }
                emit_receipt_result(args, "OADP site envelope receipt", &result)?;
                return Ok(0);
            }
            Err(err) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&err.to_error_json()).unwrap_or_default()
                );
                return Ok(2);
            }
        }
    }

    let response = with_session_file(
        &project,
        &model_file,
        args.value("config-dir"),
        false,
        |transport| {
            let (target, revision) = target_and_revision(transport)?;
            Ok(call(
                transport,
                "oa_inspect_design_context",
                Some(json!({
                    "target": target,
                    "expected_revision": revision,
                    "scope": ["site", "kpis"],
                    "response_format": "detailed",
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

fn oadp_compare(args: &Args) -> Result<i32, Failure> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(list) = args.value("files") {
        for raw in list.split(',') {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                paths.push(absolute(PathBuf::from(trimmed)));
            }
        }
    }
    for raw in args.all_values("file") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            paths.push(absolute(PathBuf::from(trimmed)));
        }
    }
    if paths.len() < 2 {
        return Err(invalid_argument(
            "oadp-compare requires at least 2 project JSON paths via --files a.json,b.json or repeated --file",
        ));
    }
    let store = openarchi_core::storage::default_storage();
    let mut entries: Vec<(String, openarchi_core::model::Project)> =
        Vec::with_capacity(paths.len());
    for (idx, path) in paths.iter().enumerate() {
        let (project, _, _) = store
            .load_document(path)
            .map_err(|e| Failure::io(format!("{}: {e}", path.display())))?;
        let label = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_owned())
            .unwrap_or_else(|| format!("option_{idx}"));
        let unique_label = if entries.iter().any(|(existing, _)| existing == &label) {
            format!("{label}_{idx}")
        } else {
            label
        };
        entries.push((unique_label, project));
    }
    let baseline = args.value("baseline");
    match openarchi_core::oadp::branches::compare_projects(&entries, baseline.as_deref()) {
        Ok(result) => {
            emit_receipt_result(args, "OADP zone compile receipt", &result)?;
            Ok(0)
        }
        Err(err) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&err.to_error_json()).unwrap_or_default()
            );
            Ok(2)
        }
    }
}

fn oadp_compile(args: &Args) -> Result<i32, Failure> {
    let (_project, model_file) = resolve_project_and_file(args)?;
    let dry_run = args.flag("dry-run");
    let story = match args.value("story") {
        Some(raw) => Some(
            raw.parse::<u32>()
                .map_err(|_| invalid_argument("--story must be an integer"))?,
        ),
        None => None,
    };
    let zone_keys: Option<Vec<String>> = args.value("zones").map(|raw| {
        raw.split(',')
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect()
    });
    let parse_opt_f64 = |flag: &str| -> Result<Option<f64>, Failure> {
        match args.value(flag) {
            Some(raw) => raw
                .parse::<f64>()
                .map(Some)
                .map_err(|_| invalid_argument(format!("--{flag} must be a finite number"))),
            None => Ok(None),
        }
    };
    let wwr_n = parse_opt_f64("wwr-north")?;
    let wwr_s = parse_opt_f64("wwr-south")?;
    let wwr_e = parse_opt_f64("wwr-east")?;
    let wwr_w = parse_opt_f64("wwr-west")?;
    let facade_wwr_by_orientation =
        if wwr_n.is_some() || wwr_s.is_some() || wwr_e.is_some() || wwr_w.is_some() {
            Some(openarchi_core::oadp::compile::FacadeWwrByOrientation {
                north: wwr_n,
                south: wwr_s,
                east: wwr_e,
                west: wwr_w,
            })
        } else {
            None
        };
    let idempotency_key = if dry_run {
        args.value("idempotency-key")
    } else {
        Some(
            args.value("idempotency-key")
                .unwrap_or_else(|| "cli-oadp-compile".into()),
        )
    };
    let mut host = open_host_file(&model_file)?;
    let params = openarchi_core::oadp::compile::CompileZonesToBimParams {
        target: host.operation_target(),
        expected_revision: host.document.editor.revision,
        story,
        zone_keys,
        exterior_wall_thickness_m: 0.24,
        interior_wall_thickness_m: 0.12,
        wall_height_m: None,
        facade_wwr_by_orientation,
        generate_slabs: !args.flag("no-slabs"),
        slab_thickness_m: 0.20,
        door_width_m: 0.90,
        door_height_m: 2.10,
        window_sill_m: 0.90,
        window_height_m: 1.50,
        dry_run,
        idempotency_key,
    };
    match openarchi_core::oadp::compile::compile_zones_to_bim(&mut host.document.editor, &params) {
        Ok(result) => {
            if !dry_run {
                openarchi_core::storage::default_storage()
                    .save_document(
                        &host.document.editor.project,
                        &model_file,
                        host.document.editor.project_identity(),
                    )
                    .map_err(Failure::io)?;
            }
            let out = json!({ "result": result });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(0)
        }
        Err(err) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&err.to_error_json()).unwrap_or_default()
            );
            Ok(2)
        }
    }
}

fn add_story(args: &Args) -> Result<i32, Failure> {
    let (_project_dir, model_file) = resolve_project_and_file(args)?;
    let name = args.require("name")?;
    let raw_elevation = args.require("elevation")?;
    let elevation = raw_elevation
        .trim()
        .parse::<f64>()
        .map_err(|_| invalid_argument("--elevation must be a finite number in metres"))?;
    if !elevation.is_finite() || elevation.abs() > 10000. {
        return Err(invalid_argument(
            "--elevation must be a finite number within -10000..10000 m",
        ));
    }
    let output = args
        .value("output")
        .map(|raw| absolute(PathBuf::from(raw)))
        .unwrap_or_else(|| model_file.clone());
    let mut host = open_host_file(&model_file)?;
    let before = host.document.editor.project.clone();
    match host
        .document
        .editor
        .apply(openarchi_core::command::ModelCommand::AddStory { name, elevation })
    {
        Ok(_) => {
            let story = host
                .document
                .editor
                .project
                .stories
                .last()
                .cloned()
                .ok_or_else(|| Failure::io("Story was not appended"))?;
            openarchi_core::storage::default_storage()
                .save_document(
                    &host.document.editor.project,
                    &output,
                    host.document.editor.project_identity(),
                )
                .map_err(|e| Failure::io(format!("{}: {e}", output.display())))?;
            let out = json!({
                "result": {
                    "output": output.to_string_lossy(),
                    "story": story,
                    "revision_before": host.document.editor.revision.saturating_sub(1),
                    "revision_after": host.document.editor.revision,
                    "changed": host.document.editor.project != before,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(0)
        }
        Err(message) => {
            let out = json!({
                "error": {
                    "code": "INVALID_STORY",
                    "message": message,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(2)
        }
    }
}

fn import_ifc(args: &Args) -> Result<i32, Failure> {
    let source_raw = args
        .value("file")
        .or_else(|| args.value("ifc"))
        .ok_or_else(|| invalid_argument("import-ifc requires --file <in.ifc> or --ifc <in.ifc>"))?;
    let source = absolute(PathBuf::from(source_raw));
    let converter = args.value("cli").map(PathBuf::from);
    let dry_run = args.flag("dry-run");
    let run = match openarchi_core::ifc_import::import_ifc_file(
        &source,
        converter.as_deref(),
        std::time::Duration::from_secs(120),
        None,
        true,
    ) {
        Ok(run) => run,
        Err(error) => {
            let out = json!({
                "error": {
                    "code": error.code,
                    "message": error.message,
                    "download_url": error.download_url,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            return Ok(2);
        }
    };
    if run.receipt.status == "validation_failed" {
        emit_receipt_result(
            args,
            "IFC import receipt",
            &json!({
                "status": run.receipt.status,
                "receipt": run.receipt,
            }),
        )?;
        return Ok(1);
    }
    if dry_run {
        emit_receipt_result(
            args,
            "IFC import receipt",
            &json!({
                "dry_run": true,
                "receipt": run.receipt,
            }),
        )?;
        return Ok(0);
    }
    let output_path = match args.value("output") {
        Some(raw) => absolute(PathBuf::from(raw)),
        None => {
            let mut path = source.clone();
            path.set_extension("openarchi.json");
            path
        }
    };
    let Some(project) = run.project.as_ref() else {
        return Err(Failure::io("Import pipeline produced no project"));
    };
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(project, &output_path, &identity)
        .map_err(|e| Failure::io(format!("{}: {e}", output_path.display())))?;
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = output_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("import.openarchi.json");
    let stem = name
        .strip_suffix(".openarchi.json")
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(name);
    let receipt_path = parent.join(format!("{stem}.import-receipt.json"));
    std::fs::write(
        &receipt_path,
        serde_json::to_vec_pretty(&run.receipt).map_err(|e| Failure::io(e.to_string()))?,
    )
    .map_err(|e| Failure::io(format!("{}: {e}", receipt_path.display())))?;
    emit_receipt_result(
        args,
        "IFC import receipt",
        &json!({
            "status": run.receipt.status,
            "output": output_path.to_string_lossy(),
            "receipt_path": receipt_path.to_string_lossy(),
            "imported_ids": run.imported_ids,
            "receipt": run.receipt,
        }),
    )?;
    Ok(0)
}

fn import_skp(args: &Args) -> Result<i32, Failure> {
    let source_raw = args
        .value("file")
        .ok_or_else(|| invalid_argument("import-skp requires --file <in.skp>"))?;
    let source = absolute(PathBuf::from(source_raw));
    let converter = args.value("cli").map(PathBuf::from);
    let dry_run = args.flag("dry-run");
    let run = match openarchi_core::skp_import::import_skp_file(
        &source,
        converter.as_deref(),
        std::time::Duration::from_secs(120),
        None,
        true,
    ) {
        Ok(run) => run,
        Err(error) => {
            let out = json!({
                "error": {
                    "code": error.code,
                    "message": error.message,
                    "download_url": error.download_url,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            return Ok(2);
        }
    };
    if run.receipt.status == "failed" {
        emit_receipt_result(
            args,
            "SKP import receipt",
            &json!({
                "status": run.receipt.status,
                "receipt": run.receipt,
            }),
        )?;
        return Ok(1);
    }
    if dry_run {
        emit_receipt_result(
            args,
            "SKP import receipt",
            &json!({
                "dry_run": true,
                "receipt": run.receipt,
            }),
        )?;
        return Ok(0);
    }
    let output_path = match args.value("output") {
        Some(raw) => absolute(PathBuf::from(raw)),
        None => {
            let mut path = source.clone();
            path.set_extension("openarchi.json");
            path
        }
    };
    let Some(project) = run.project.as_ref() else {
        return Err(Failure::io("Import pipeline produced no project"));
    };
    let identity = openarchi_core::storage::new_document_identity();
    openarchi_core::storage::default_storage()
        .save_document(project, &output_path, &identity)
        .map_err(|e| Failure::io(format!("{}: {e}", output_path.display())))?;
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = output_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("import.openarchi.json");
    let stem = name
        .strip_suffix(".openarchi.json")
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(name);
    let receipt_path = parent.join(format!("{stem}.import-receipt.json"));
    std::fs::write(
        &receipt_path,
        serde_json::to_vec_pretty(&run.receipt).map_err(|e| Failure::io(e.to_string()))?,
    )
    .map_err(|e| Failure::io(format!("{}: {e}", receipt_path.display())))?;
    emit_receipt_result(
        args,
        "SKP import receipt",
        &json!({
            "status": run.receipt.status,
            "output": output_path.to_string_lossy(),
            "receipt_path": receipt_path.to_string_lossy(),
            "imported_ids": run.imported_ids,
            "mass_count": run.mass_count,
            "source_face_count": run.source_face_count,
            "max_face_vertices": run.max_face_vertices,
            "receipt": run.receipt,
        }),
    )?;
    Ok(0)
}

fn export_ifc(args: &Args) -> Result<i32, Failure> {
    let (_project_dir, model_file) = resolve_project_and_file(args)?;
    let (project, _ver, _id) = openarchi_core::storage::default_storage()
        .load_document(&model_file)
        .map_err(|e| Failure::io(format!("{}: {e}", model_file.display())))?;
    let output_path = absolute(PathBuf::from(args.require("output")?));
    let file_name = output_path
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_owned);
    let options = openarchi_core::ifc_export::IfcExportOptions {
        file_name,
        include_geometry: !args.flag("no-geometry"),
        ..Default::default()
    };
    match openarchi_core::ifc_export::export_project_to_ifc4_file(&project, &output_path, &options)
    {
        Ok(receipt) => {
            let out = json!({
                "result": {
                    "output": output_path.to_string_lossy(),
                    "receipt": receipt,
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(0)
        }
        Err(err) => {
            let out = json!({
                "error": {
                    "code": "IFC_EXPORT_FAILED",
                    "message": err.to_string(),
                }
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(2)
        }
    }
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
        "oadp-context" => oadp_context(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "story",
                "format",
                "max-bytes",
                "config-dir",
            ],
        )?),
        "oadp-audit" => oadp_audit(&Args::parse(
            rest,
            &["file", "project", "story", "rule-pack", "config-dir"],
        )?),
        "oadp-view" => oadp_view(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "output",
                "view",
                "story",
                "crop-entities",
                "overlays",
                "resolution",
                "config-dir",
            ],
        )?),
        "oadp-site" => oadp_site(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "apply",
                "dry-run",
                "idempotency-key",
                "config-dir",
                "json",
            ],
        )?),
        "oadp-compare" => oadp_compare(&Args::parse(rest, &["files", "file", "baseline"])?),
        "oadp-compile" => oadp_compile(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "story",
                "zones",
                "wwr-north",
                "wwr-south",
                "wwr-east",
                "wwr-west",
                "no-slabs",
                "dry-run",
                "idempotency-key",
                "config-dir",
                "json",
            ],
        )?),
        "export-ifc" => export_ifc(&Args::parse(
            rest,
            &["file", "project", "output", "no-geometry", "config-dir"],
        )?),
        "import-ifc" => import_ifc(&Args::parse(
            rest,
            &[
                "file",
                "ifc",
                "cli",
                "dry-run",
                "output",
                "config-dir",
                "json",
            ],
        )?),
        "import-skp" => import_skp(&Args::parse(
            rest,
            &["file", "cli", "dry-run", "output", "config-dir", "json"],
        )?),
        "ifc-tree" => ifc_tree(&Args::parse(rest, &["file", "project", "json"])?),
        "ifc-elements" => ifc_elements(&Args::parse(rest, &["file", "project", "type", "json"])?),
        "ifc-properties" => ifc_properties(&Args::parse(
            rest,
            &["file", "project", "global-id", "name", "json"],
        )?),
        "add-story" => add_story(&Args::parse(
            rest,
            &[
                "file",
                "project",
                "name",
                "elevation",
                "output",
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
    openarchi_core::runtime_temp::sweep_runtime_temp_on_startup("cli");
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
    openarchi_core::runtime_temp::cleanup_session();
    std::process::exit(code);
}
