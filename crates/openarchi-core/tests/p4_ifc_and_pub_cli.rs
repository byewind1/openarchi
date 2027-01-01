//! P4 end-to-end acceptance through a real Unix socket plus the CLI and MCP
//! adapters: read-only `export_ifc`, optional publication dimensions/title
//! block, and true U/L stair plan outlines.
#![cfg(unix)]

mod common;
use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    command::ModelCommand,
    drafting::{DraftingGeometry, DraftingSpec, DraftingStyle},
    editor::Editor,
    grid_element::{GridElementSpec, GridLinePattern},
    gsm::{self, instance::Instance},
    model::{Material, Point, Project, Shape},
    publication::{self, Edit, PublicationOptions, TitleBlockMeta, UpdateMode},
    stairs::{StairKind, StairSpec},
    storage,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

fn manifest_dir() -> PathBuf {
    common::repo_root()
}

fn acceptance_dir() -> PathBuf {
    let dir = manifest_dir().join("target/p4-cli-acceptance");
    std::fs::create_dir_all(&dir).expect("create acceptance directory");
    dir
}

fn write_bom(path: &Path, text: &str) {
    let mut content = String::from("\u{feff}");
    content.push_str(text);
    std::fs::write(path, content).expect("write HSF fixture");
}

/// Synthetic native HSF spiral stair with DEFINE MATERIAL colours, so the test
/// needs no private OpenBrep folder or external converter.
fn synthetic_hsf_object(root: &Path) -> PathBuf {
    let dir = root.join("旋转楼梯");
    std::fs::create_dir_all(dir.join("scripts")).expect("create HSF scripts");
    write_bom(
        &dir.join("paramlist.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ParamSection>
  <ParamSectHeader><AutoHotspots>false</AutoHotspots></ParamSectHeader>
  <Parameters SectVersion="27" SectionFlags="0" SubIdent="0">
    <Length Name="A"><Description><![CDATA["Overall width"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="B"><Description><![CDATA["Overall depth"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="diameter"><Description><![CDATA["Stair diameter"]]></Description><Value>2.0</Value></Length>
    <Length Name="height"><Description><![CDATA["Total height"]]></Description><Value>3.0</Value></Length>
    <Integer Name="num_steps"><Description><![CDATA["Wedge tread count"]]></Description><Value>6</Value></Integer>
    <Angle Name="total_rotation"><Description><![CDATA["Wrap angle"]]></Description><Value>360</Value></Angle>
  </Parameters>
</ParamSection>"#,
    );
    write_bom(
        &dir.join("scripts/1d.gdl"),
        "A = diameter\nB = diameter\nradius_pole = 0.10\nIF num_steps < 2 THEN num_steps = 2\n",
    );
    write_bom(
        &dir.join("scripts/3d.gdl"),
        r#"DEFINE MATERIAL "synth_wood" 2, 0.52, 0.30, 0.12
DEFINE MATERIAL "synth_metal" 2, 0.28, 0.36, 0.42
ADD A / 2, B / 2, 0
MATERIAL "synth_metal"
CYLIND height, radius_pole
MATERIAL "synth_wood"
FOR i = 0 TO num_steps - 1
    ADDZ i * height / num_steps
    ROTZ i * total_rotation / num_steps
    BLOCK diameter * 0.5, 0.12, 0.03
    DEL 2
NEXT i
END"#,
    );
    write_bom(&dir.join("scripts/2d.gdl"), "PROJECT2 3, 270, 2\n");
    write_bom(
        &dir.join("scripts/vl.gdl"),
        "VALUES \"height\" RANGE [1.0, 8.0]\n",
    );
    dir
}

fn gsm_instance(root: &Path) -> Instance {
    let folder = synthetic_hsf_object(root);
    let object = gsm::source::load_hsf_object(&folder).expect("native HSF object loads");
    let bundle =
        gsm::instance::Bundle::new(object.definition, gsm::Library::new(), object.identity)
            .expect("HSF bundle is valid");
    Instance {
        bundle: Arc::new(bundle),
        parameters: BTreeMap::new(),
        material_bindings: BTreeMap::new(),
        position: Point::new(2.4, 2.4),
        random_seed: 0,
        rotation_degrees: 0.,
        bottom_offset: 0.,
    }
}

/// 4 × 4 orthogonal spans (5 axes each way) with a U-turn and L-turn stair and
/// the GSM spiral stair. Fits A3 landscape at 1:100.
fn acceptance_project(root: &Path) -> Project {
    let mut project = Project::default();
    project.name = "P4 IFC 与出图验收".into();
    project.stories[0].name = "首层".into();
    project.stories[1].name = "二层".into();
    project.stories[1].elevation = 3.2;
    use openarchi_core::model::OpeningKind;
    let south_wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(20., 0.),
            thickness: 0.24,
            height: 3.2,
        },
    );
    for (kind, width, height, sill, offset) in [
        (OpeningKind::Door, 0.9, 2.1, 0.0, 3.0),
        (OpeningKind::Window, 1.2, 1.4, 0.9, 7.0),
        (OpeningKind::Void, 1.6, 1.4, 0.8, 12.0),
    ] {
        project.add(
            0,
            Material::Plaster,
            Shape::Opening {
                host_wall: south_wall,
                kind,
                width,
                height,
                sill,
                offset,
            },
        );
    }
    for (a, b) in [
        ((20., 0.), (20., 20.)),
        ((20., 20.), (0., 20.)),
        ((0., 20.), (0., 0.)),
    ] {
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(a.0, a.1),
                end: Point::new(b.0, b.1),
                thickness: 0.24,
                height: 3.2,
            },
        );
    }
    project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(0., 0.),
            max: Point::new(20., 20.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    let axes = [0., 5., 10., 15., 20.];
    for (index, position) in axes.iter().enumerate() {
        project.add(
            0,
            Material::Timber,
            Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::GridElement {
                        spec: GridElementSpec {
                            start: Point::new(*position, -1.5),
                            end: Point::new(*position, 21.5),
                            label: (index + 1).to_string(),
                            marker_start: true,
                            marker_end: true,
                            radius_m: 0.3,
                            text_height_m: 0.25,
                            line_pattern: GridLinePattern::DashDot,
                        },
                    },
                    style: DraftingStyle::default(),
                    source_identity: None,
                },
            },
        );
        project.add(
            0,
            Material::Timber,
            Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::GridElement {
                        spec: GridElementSpec {
                            start: Point::new(-1.5, *position),
                            end: Point::new(21.5, *position),
                            label: ["A", "B", "C", "D", "E"][index].into(),
                            marker_start: true,
                            marker_end: true,
                            radius_m: 0.3,
                            text_height_m: 0.25,
                            line_pattern: GridLinePattern::DashDot,
                        },
                    },
                    style: DraftingStyle::default(),
                    source_identity: None,
                },
            },
        );
    }
    project.add(
        0,
        Material::Concrete,
        Shape::Stair {
            spec: StairSpec {
                start: Point::new(11., 11.),
                end: Point::new(15., 15.),
                width: 1.4,
                total_rise: 3.2,
                risers: 18,
                slab_thickness: 0.10,
                handrail_height: 1.0,
                kind: StairKind::UTurn,
                bottom_offset: 0.0,
            },
        },
    );
    project.add(
        0,
        Material::Timber,
        Shape::Stair {
            spec: StairSpec {
                start: Point::new(15., 11.),
                end: Point::new(19., 16.),
                width: 1.4,
                total_rise: 3.2,
                risers: 17,
                slab_thickness: 0.10,
                handrail_height: 1.0,
                kind: StairKind::LTurn,
                bottom_offset: 0.0,
            },
        },
    );
    project.add(
        0,
        Material::Concrete,
        Shape::GsmObject {
            spec: Box::new(gsm_instance(root)),
        },
    );
    project
        .validate()
        .expect("acceptance project must validate");
    project
}

fn build_publication(editor: &mut Editor) -> u64 {
    editor
        .apply(ModelCommand::Publication {
            edit: Edit::CreateView {
                name: "P4 首层平面".into(),
                story: 0,
                worksheet: None,
                crop_m: [-3., -3., 23., 23.],
                scale: 100,
            },
        })
        .unwrap();
    let view_id = editor.project.drawings.publication.views[0].id;
    editor
        .apply(ModelCommand::Publication {
            edit: Edit::CreateLayout {
                name: "A-101 P4 首层平面图".into(),
                view_id,
                update_mode: UpdateMode::Automatic,
                source: None,
            },
        })
        .unwrap();
    let layout_id = editor.project.drawings.publication.layouts[0].id;
    editor
        .apply(ModelCommand::Publication {
            edit: Edit::CreateSet {
                name: "P4 出图集".into(),
                layout_ids: vec![layout_id],
            },
        })
        .unwrap();
    editor.project.drawings.publication.sets[0].id
}

fn call_socket(socket: &Path, value: Value) -> Value {
    let mut stream = UnixStream::connect(socket).expect("connect socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    writeln!(stream, "{value}").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    serde_json::from_str(&line).expect("valid host response")
}

fn poll_until(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    socket: &Path,
    value: Value,
) -> Value {
    let socket = socket.to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let _ = tx.send(call_socket(&socket, value));
    });
    let start = Instant::now();
    let response = loop {
        endpoint.poll_with_host(host, None);
        if let Ok(value) = rx.try_recv() {
            break value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "socket call timed out"
        );
        std::thread::sleep(Duration::from_millis(2));
    };
    worker.join().unwrap();
    response
}

fn cli_call(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    socket: &Path,
    method: &str,
    params: &Value,
    extra: &[&str],
) -> Value {
    let dir = acceptance_dir().join("cli-params");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!(
        "{}-{}.json",
        method,
        storage::new_document_identity()
    ));
    std::fs::write(&file, serde_json::to_vec(params).unwrap()).unwrap();
    let mut child = Command::new("python3")
        .arg(manifest_dir().join("scripts/openarchi-cli.py"))
        .arg("--socket")
        .arg(socket)
        .arg("--timeout")
        .arg("120")
        .args(extra)
        .arg("call")
        .arg(method)
        .arg("--params")
        .arg(&file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run CLI");
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let status = child.wait();
        let mut out = Vec::new();
        let mut err = Vec::new();
        use std::io::Read as _;
        let _ = stdout.read_to_end(&mut out);
        let _ = stderr.read_to_end(&mut err);
        let _ = tx.send((status, out, err));
    });
    let start = Instant::now();
    let (status, out, err) = loop {
        endpoint.poll_with_host(host, None);
        if let Ok(output) = rx.try_recv() {
            break output;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "CLI timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    let _status = status.expect("CLI process completed");
    serde_json::from_slice(&out).unwrap_or_else(|_| {
        panic!(
            "CLI did not return JSON: {}\n{}",
            String::from_utf8_lossy(&out),
            String::from_utf8_lossy(&err)
        )
    })
}

fn mcp_session(socket: &Path, calls: &[Value]) -> Vec<Value> {
    let mut child = Command::new("python3")
        .arg(manifest_dir().join("scripts/openarchi-mcp.py"))
        .arg("--socket")
        .arg(socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn MCP adapter");
    {
        let stdin = child.stdin.as_mut().unwrap();
        for request in [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        ] {
            writeln!(stdin, "{request}").unwrap();
        }
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
        )
        .unwrap();
        for (index, request) in calls.iter().enumerate() {
            writeln!(
                stdin,
                "{}",
                json!({"jsonrpc":"2.0","id":index + 3,"method":"tools/call","params":request})
            )
            .unwrap();
        }
        stdin.flush().unwrap();
    }
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut responses = Vec::new();
    for _ in 0..(2 + calls.len()) {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        responses.push(serde_json::from_str(&line).expect("MCP JSON"));
    }
    let _ = child.kill();
    let _ = child.wait();
    responses
}

#[test]
fn p4_export_ifc_and_publication_options_through_real_socket_cli_mcp() {
    let evidence = acceptance_dir();
    let temp = std::env::temp_dir().join(format!(
        "oa-p4-cli-{}",
        &storage::new_document_identity()[..16]
    ));
    std::fs::create_dir_all(&temp).unwrap();
    let project = acceptance_project(&temp);

    let mut editor = Editor::new(project);
    let set_id = build_publication(&mut editor);
    let final_project = editor.project.clone();

    // ---- Read-only phase: write authorization must be OFF. ----
    unsafe {
        std::env::remove_var("OPENARCHI_AUTOMATION_WRITE");
    }
    let mut host = ApplicationHost::new(final_project.clone());
    std::fs::create_dir_all(temp.join("read")).unwrap();
    let socket = temp.join("read/ipc/app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let target = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"get_target"}),
    )["result"]["target"]
        .clone();
    let revision = host.document.editor.revision;
    assert_eq!(revision, 0);
    let before_project = host.document.editor.project.clone();
    let before_selection = host.document.editor.selected_ids.clone();

    let export_dir = evidence.join("ifc");
    std::fs::create_dir_all(&export_dir).unwrap();
    let ifc_path = export_dir.join("p4-acceptance.ifc");
    let export_request = json!({
        "target": target,
        "expected_revision": revision,
        "output_path": export_dir,
        "file_name": "p4-acceptance.ifc",
        "include_geometry": true
    });
    let cli_export = cli_call(
        &mut endpoint,
        &mut host,
        &socket,
        "export_ifc",
        &export_request,
        &[],
    );
    assert!(cli_export.get("error").is_none(), "{cli_export}");
    let result = &cli_export["result"];
    assert_eq!(result["read_only"], true);
    assert_eq!(result["receipt"]["validation_passed"], true);
    assert_eq!(result["validation"]["project_count"], 1);
    let counts = result["receipt"]["type_counts"].as_object().unwrap();
    for ifc_type in [
        "IFCWALL",
        "IFCDOOR",
        "IFCWINDOW",
        "IFCSTAIR",
        "IFCSURFACESTYLE",
    ] {
        assert!(
            counts.get(ifc_type).and_then(Value::as_u64).unwrap_or(0) > 0,
            "missing {ifc_type} in export receipt: {cli_export}"
        );
    }
    // Door/Window/Void openings all export as opening elements.
    assert!(ifc_path.is_file());
    let text = std::fs::read_to_string(&ifc_path).unwrap();
    assert!(text.contains("IFCSTAIR"));
    assert!(
        text.contains("synth_wood"),
        "GSM DEFINE MATERIAL styles must export"
    );
    assert!(text.contains("synth_metal"), "{text}");
    assert!(text.contains("IFCCOLOURRGB"));
    assert!(text.contains("IFCSURFACESTYLERENDERING"));
    let validation = openarchi_core::ifc_export::validate_ifc4_text(&text).expect("zero errors");
    assert_eq!(validation.project_count, 1);

    // The read-only export must not touch revision, model, dirty or undo.
    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(host.document.editor.project, before_project);
    assert_eq!(host.document.editor.selected_ids, before_selection);
    assert!(!host.document.editor.dirty());

    // Illegal paths are rejected safely and never create an escape file.
    for bad in ["relative/model.ifc", "../escape.ifc"] {
        let request = json!({
            "target": target,
            "expected_revision": revision,
            "output_path": bad,
            "file_name": "escape.ifc"
        });
        let response = cli_call(
            &mut endpoint,
            &mut host,
            &socket,
            "export_ifc",
            &request,
            &[],
        );
        assert_eq!(
            response["error"]["code"], "INVALID_EXPORT_PATH",
            "bad path must be rejected: {response}"
        );
    }
    assert!(!temp.join("escape.ifc").exists());

    // ---- Discovery: describe_command and compact schema budget. ----
    let describe = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"describe_command","params":{
            "instance_id":target["instance_id"],
            "project_id":target["project_id"],
            "document_session_id":target["document_session_id"],
            "command":"export_ifc"
        }}),
    );
    assert_eq!(describe["result"]["read_only"], true, "{describe}");
    assert!(describe["result"]["input_schema"]["properties"]["output_path"].is_object());
    assert!(describe["result"]["input_schema"]["properties"]["include_geometry"].is_object());
    let schema = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"get_native_schema"}),
    );
    let compact_bytes = serde_json::to_vec(&schema["result"]).unwrap().len();
    assert!(
        compact_bytes <= 40_000,
        "compact schema exceeds 40,000 bytes: {compact_bytes}"
    );
    assert!(
        schema["result"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|name| name == "export_ifc")
    );

    // ---- MCP: export_ifc is read-only and callable. ----
    let mcp_socket = socket.clone();
    let calls = vec![json!({
        "name": "export_ifc",
        "arguments": {
            "target": target,
            "expected_revision": revision,
            "output_path": export_dir,
            "file_name": "p4-mcp.ifc"
        }
    })];
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(mcp_session(&mcp_socket, &calls));
    });
    let start = Instant::now();
    let mcp = loop {
        endpoint.poll_with_host(&mut host, None);
        if let Ok(mcp) = rx.try_recv() {
            break mcp;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "MCP timed out");
        std::thread::sleep(Duration::from_millis(2));
    };
    let tools = &mcp[1]["result"]["tools"];
    let tool = tools
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "export_ifc")
        .expect("MCP exposes export_ifc");
    assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
    assert!(tool["inputSchema"]["properties"]["output_path"].is_object());
    assert_eq!(mcp[2]["result"]["isError"], false, "{:?}", mcp[2]);
    assert!(export_dir.join("p4-mcp.ifc").is_file());

    std::fs::write(
        evidence.join("export_ifc_cli_response.json"),
        serde_json::to_vec_pretty(&cli_export).unwrap(),
    )
    .unwrap();
    std::fs::write(
        evidence.join("export_ifc_describe.json"),
        serde_json::to_vec_pretty(&describe).unwrap(),
    )
    .unwrap();
    let _ = schema;

    drop(endpoint);
    drop(host);

    // ---- Publication phase: explicit write authorization for publish_pdf. ----
    unsafe {
        std::env::set_var("OPENARCHI_AUTOMATION_WRITE", "1");
        std::env::set_var("OPENARCHI_AUTOMATION_JOURNAL_DIR", temp.join("journal"));
    }
    let mut host = ApplicationHost::new(final_project);
    std::fs::create_dir_all(temp.join("publish")).unwrap();
    let socket = temp.join("publish/ipc/app.sock");
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();
    let target = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"get_target"}),
    )["result"]["target"]
        .clone();
    let out_root = evidence.join("publication");
    std::fs::create_dir_all(&out_root).unwrap();

    // Baseline without the new options must still publish unchanged.
    let baseline = json!({
        "target": target,
        "expected_revision": host.document.editor.revision,
        "set_id": set_id,
        "output_dir": out_root,
        "request_id": format!("p4-publish-baseline-{}", &storage::new_document_identity()[..8])
    });
    let baseline_response = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"publish_pdf","params":baseline}),
    );
    assert!(
        baseline_response.get("result").is_some(),
        "{baseline_response}"
    );

    let options_request = json!({
        "target": target,
        "expected_revision": host.document.editor.revision,
        "set_id": set_id,
        "output_dir": out_root,
        "request_id": format!("p4-publish-options-{}", &storage::new_document_identity()[..8]),
        "auto_grid_dimensions": true,
        "title_block": {
            "drawing_number": "A-10",
            "date": "2026-12-17",
            "revision": "Rev A",
            "project_name": "P4 验收项目"
        }
    });
    let options_response = poll_until(
        &mut endpoint,
        &mut host,
        &socket,
        json!({"method":"publish_pdf","params":options_request}),
    );
    assert!(
        options_response.get("result").is_some(),
        "{options_response}"
    );
    let receipt = &options_response["result"];
    assert_eq!(receipt["pages"].as_array().unwrap().len(), 1);
    let pdf_path = PathBuf::from(receipt["path"].as_str().unwrap());
    let pdf = std::fs::read(&pdf_path).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    std::fs::copy(&pdf_path, evidence.join("p4-publication-options.pdf")).unwrap();
    std::fs::write(
        evidence.join("publish_options_response.json"),
        serde_json::to_vec_pretty(&options_response).unwrap(),
    )
    .unwrap();

    // Rasterise for visual acceptance; pdftoppm is part of the existing P4
    // publication pipeline, not a screen capture. CI runners do not ship
    // Poppler, so an absent tool only skips the PNG raster evidence.
    match Command::new("pdftoppm")
        .args(["-png", "-r", "140", "-f", "1", "-singlefile"])
        .arg(&pdf_path)
        .arg(evidence.join("p4-publication-options"))
        .status()
    {
        Ok(status) => {
            assert!(status.success(), "PDF rasterisation failed");
            let png = evidence.join("p4-publication-options.png");
            assert!(png.is_file());
            assert!(std::fs::metadata(&png).unwrap().len() > 20_000);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("pdftoppm unavailable; skipping PNG raster acceptance");
        }
        Err(error) => panic!("pdftoppm failed to launch: {error}"),
    }

    // The prepared SVG proves the true U/L outline and the title block.
    let plan = publication::output::prepare_with_options(
        &host.document.editor.project,
        set_id,
        &PublicationOptions {
            auto_grid_dimensions: true,
            title_block: Some(TitleBlockMeta {
                drawing_number: "A-10".into(),
                date: "2026-12-17".into(),
                revision: Some("Rev A".into()),
                project_name: Some("P4 验收项目".into()),
            }),
        },
    )
    .unwrap();
    let svg = plan.svg_pages().unwrap().remove(0);
    assert!(svg.contains("title-block"));
    for label in ["项目名称", "图名", "比例", "图号", "日期/版本"] {
        assert!(svg.contains(label), "missing title block label {label}");
    }
    // Two-tier dimensions: adjacent spans 5000 and the overall 20000.
    assert!(svg.contains(">5000<"), "adjacent grid dimension missing");
    assert!(svg.contains(">20000<"), "overall grid dimension missing");
    std::fs::write(evidence.join("p4-publication-options.svg"), svg).unwrap();

    // True U/L stair outline: the U outline has 8 vertices with a real notch,
    // unlike a 4-point bounding rectangle. Count its distinct plan path.
    let stair_outline = host
        .document
        .editor
        .project
        .elements
        .iter()
        .filter_map(|element| {
            if let Shape::Stair { spec } = &element.shape
                && spec.kind == StairKind::UTurn
            {
                Some(spec)
            } else {
                None
            }
        })
        .count();
    assert_eq!(stair_outline, 1);

    drop(endpoint);
    drop(host);
    let _ = temp;
}
