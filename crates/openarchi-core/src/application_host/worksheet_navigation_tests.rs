use super::ApplicationHost;
use super::worksheet_navigation::NavigateWorksheet;
use crate::{drawings::Worksheet, model::Project};
use serde_json::{Value, json};

fn host() -> ApplicationHost {
    let mut project = Project::default();
    project.drawings.worksheets.push(Worksheet {
        id: 1,
        name: "研究".into(),
    });
    project.drawings.worksheets.push(Worksheet {
        id: 2,
        name: "方案".into(),
    });
    ApplicationHost::new(project)
}

#[test]
fn worksheet_navigation_preserves_document_and_rejects_stale_or_active_input() {
    let mut host = host();
    let project = host.document.editor.project.clone();
    let context = host.context();
    let first = NavigateWorksheet {
        worksheet: Some(1),
        expected_context_revision: host.worksheet_context_revision(),
    };
    let effect = host.navigate_worksheet(context, &first).unwrap();
    assert_eq!(effect.active_worksheet, Some(1));
    assert_ne!(effect.context_revision, first.expected_context_revision);
    assert_eq!(host.context(), context);
    assert!(!host.document.editor.dirty());
    assert!(host.document.editor.undo.is_empty() && host.document.editor.redo.is_empty());
    assert_eq!(
        host.navigate_worksheet(context, &first).unwrap_err(),
        "CONTEXT_CONFLICT"
    );
    let second = NavigateWorksheet {
        worksheet: Some(2),
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.document.editor.anchor = Some(crate::model::Point::new(0., 0.));
    assert_eq!(
        host.navigate_worksheet(context, &second).unwrap_err(),
        "USER_INTERACTION_ACTIVE"
    );
    assert!(host.document.editor.anchor.is_some());
    host.document.editor.anchor = None;
    let absent = NavigateWorksheet {
        worksheet: Some(999),
        ..second.clone()
    };
    assert_eq!(
        host.navigate_worksheet(context, &absent).unwrap_err(),
        "WORKSHEET_NOT_FOUND"
    );
    host.navigate_worksheet(context, &second).unwrap();
    let leave = NavigateWorksheet {
        worksheet: None,
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.navigate_worksheet(context, &leave).unwrap();
    assert_eq!(host.document.editor.project, project);
    // Existing unsaved content also remains unsaved across navigation.
    host.document.editor.project.drawings.worksheets[0].name = "未保存".into();
    assert!(host.document.editor.dirty());
    let request = NavigateWorksheet {
        worksheet: Some(1),
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.navigate_worksheet(context, &request).unwrap();
    assert!(host.document.editor.dirty());
}

#[test]
fn worksheet_navigation_schema_requires_explicit_scope_and_context() {
    assert!(
        serde_json::from_value::<NavigateWorksheet>(json!({"expected_context_revision":"x"}))
            .is_err()
    );
    assert!(serde_json::from_value::<NavigateWorksheet>(json!({"worksheet":1})).is_err());
    assert!(
        serde_json::from_value::<NavigateWorksheet>(
            json!({"worksheet":null,"expected_context_revision":"x"})
        )
        .is_ok()
    );
    let schema = serde_json::to_value(schemars::schema_for!(NavigateWorksheet)).unwrap();
    assert!(
        schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("worksheet"))
    );
    assert!(
        schema["required"]
            .as_array()
            .unwrap()
            .contains(&json!("expected_context_revision"))
    );
    assert!(
        schema["properties"]["worksheet"]["type"]
            .as_array()
            .unwrap()
            .contains(&json!("null"))
    );
}

#[test]
fn legacy_source_worksheet_story_is_part_of_the_host_navigation_result() {
    let mut project = Project::default();
    project.drawings.pages.push(crate::drawings::SourcePage {
        id: 3,
        name: "source worksheet".into(),
        sha256: "0".repeat(64),
        path: "synthetic.png".into(),
        pixels: [10, 10],
        display_scale: [1., 1.],
        placement: None,
        linked_source: None,
    });
    project
        .drawings
        .regions
        .push(crate::drawings::DrawingRegion {
            id: 4,
            page: 3,
            story: 1,
            bounds: [0., 0., 10., 10.],
            calibration: None,
            revision: 0,
            needs_review: false,
            visible: true,
            opacity: 255,
        });
    project.validate().unwrap();
    let mut host = ApplicationHost::new(project);
    let revision = host.context().revision;
    let request = NavigateWorksheet {
        worksheet: Some(3),
        expected_context_revision: host.worksheet_context_revision(),
    };
    let effects = host.navigate_worksheet(host.context(), &request).unwrap();
    assert_eq!(host.document.editor.story, 1);
    assert_eq!(effects.context_revision, host.worksheet_context_revision());
    assert_eq!(host.context().revision, revision);
    assert!(!host.document.editor.dirty());
}

#[cfg(unix)]
#[test]
fn worksheet_navigation_real_cli_mcp_and_original_receipt_without_ui() {
    use std::{
        io::Write,
        path::Path,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    fn process(
        host: &mut ApplicationHost,
        endpoint: &mut crate::automation_ipc::Endpoint,
        root: &Path,
        socket: &Path,
        method: &str,
        params: Value,
        mcp: bool,
    ) -> Value {
        let receipt = root.join(format!(
            "request-{}.json",
            crate::storage::new_document_identity()
        ));
        // This unit test lives in the core crate, so climb to the repo root
        // (crates/openarchi-core -> crates -> <repo root>).
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("repo root above crates/openarchi-core");
        let mut command = Command::new("python3");
        let input = if mcp {
            command
                .arg(repo.join("scripts/openarchi-mcp.py"))
                .arg("--socket")
                .arg(socket);
            let request = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":method,"arguments":params}});
            // Preserve original request identity before dispatch, just as a caller must.
            let mut record = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&receipt)
                .unwrap();
            record
                .write_all(&serde_json::to_vec(&request).unwrap())
                .unwrap();
            record.sync_all().unwrap();
            std::fs::File::open(root).unwrap().sync_all().unwrap();
            format!(
                "{}\n{}\n{}\n",
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"worksheet-navigation-test","version":"1"}}}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                request
            )
        } else {
            command
                .arg(repo.join("scripts/openarchi-cli.py"))
                .arg("--socket")
                .arg(socket)
                .arg("call")
                .arg(method)
                .arg("--receipt")
                .arg(&receipt);
            params.to_string()
        };
        let stdout_path = receipt.with_extension("stdout.txt");
        let stderr_path = receipt.with_extension("stderr.txt");
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
            .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let start = Instant::now();
        loop {
            endpoint.poll_with_host(host, None);
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if start.elapsed() > Duration::from_secs(30) {
                child.kill().unwrap();
                panic!("navigation subprocess timeout: {}", root.display());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        child.wait().unwrap();
        let stdout = std::fs::read_to_string(&stdout_path).unwrap();
        assert!(
            !stdout.is_empty(),
            "{}",
            std::fs::read_to_string(&stderr_path).unwrap()
        );
        if mcp {
            let result: Value = stdout
                .lines()
                .map(|line| serde_json::from_str::<Value>(line).unwrap())
                .find(|v| v["id"] == 2)
                .unwrap();
            assert!(result.get("error").is_none(), "{result}");
            let body = &result["result"];
            if body["isError"] == true {
                body["structuredContent"].clone()
            } else {
                json!({"result":body["structuredContent"]})
            }
        } else {
            serde_json::from_str(&stdout).unwrap()
        }
    }
    let root = std::env::temp_dir().join(format!(
        "oa-nav-{}",
        &crate::storage::new_document_identity()[..12]
    ));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("ipc").join("app.sock");
    let mut host = host();
    let mut endpoint = crate::automation_ipc::Endpoint::bind_for_host(
        socket.clone(),
        true,
        Some(root.join("journal")),
        &mut host,
    )
    .unwrap();
    let target = host.operation_target();
    let initial = host.context();
    let invoke = |id: &str, scope: Value, token: String| json!({"target":target,"expected_revision":initial.revision,"request_id":id,"command_id":"view.worksheet","parameters":{"worksheet":scope,"expected_context_revision":token}});
    let first = invoke("nav-first", json!(1), host.worksheet_context_revision());
    let response = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "invoke_workbench_command",
        first.clone(),
        false,
    );
    assert_eq!(response["result"]["active_worksheet"], 1, "{response}");
    assert_eq!(response["result"]["model_changed"], false);
    assert_eq!(host.context(), initial);
    assert!(!host.document.editor.dirty());
    let second = invoke("nav-second", json!(2), host.worksheet_context_revision());
    let response2 = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "invoke_workbench_command",
        second,
        true,
    );
    assert_eq!(response2["result"]["active_worksheet"], 2, "{response2}");
    let original = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "get_workbench_operation",
        json!({"target":target,"request_id":"nav-first"}),
        false,
    );
    assert_eq!(original, response);
    // Same immutable request returns its original outcome without navigating again.
    assert_eq!(
        process(
            &mut host,
            &mut endpoint,
            &root,
            &socket,
            "invoke_workbench_command",
            first.clone(),
            false
        ),
        response
    );
    assert_eq!(
        host.document.editor.project.plan_options.active_worksheet,
        Some(2)
    );
    let stale = invoke(
        "nav-stale",
        json!(1),
        first["parameters"]["expected_context_revision"]
            .as_str()
            .unwrap()
            .into(),
    );
    assert_eq!(
        process(
            &mut host,
            &mut endpoint,
            &root,
            &socket,
            "invoke_workbench_command",
            stale,
            false
        )["error"]["code"],
        "CONTEXT_CONFLICT"
    );
    let mut missing = invoke("nav-missing", json!(1), host.worksheet_context_revision());
    missing["parameters"]
        .as_object_mut()
        .unwrap()
        .remove("expected_context_revision");
    assert_eq!(
        process(
            &mut host,
            &mut endpoint,
            &root,
            &socket,
            "invoke_workbench_command",
            missing,
            false
        )["error"]["code"],
        "INVALID_PARAMETERS"
    );
    host.set_remote_interaction_blocked(true);
    let blocked = invoke("nav-blocked", json!(1), host.worksheet_context_revision());
    assert_eq!(
        process(
            &mut host,
            &mut endpoint,
            &root,
            &socket,
            "invoke_workbench_command",
            blocked,
            false
        )["error"]["code"],
        "USER_INTERACTION_ACTIVE"
    );
    host.set_remote_interaction_blocked(false);
    let leave = invoke("nav-leave", Value::Null, host.worksheet_context_revision());
    assert_eq!(
        process(
            &mut host,
            &mut endpoint,
            &root,
            &socket,
            "invoke_workbench_command",
            leave,
            true
        )["result"]["active_worksheet"],
        Value::Null
    );
    assert_eq!(host.context(), initial);
    assert!(!host.document.editor.dirty());
    assert!(host.document.editor.undo.is_empty() && host.document.editor.redo.is_empty());

    let context = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "get_context",
        json!(target),
        false,
    )["result"]
        .clone();
    let create_sheet = json!({"target":target,"expected_revision":context["revision"],"expected_context_revision":context["context_revision"],"change":{"version":1,"edits":[{"operation":"worksheet","edit":{"action":"create","name":"CLI创建后直接绘图"}}]}});
    let prepared = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "prepare_native_change",
        create_sheet,
        false,
    );
    assert!(prepared.get("error").is_none(), "{prepared}");
    let committed = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "commit_change",
        json!({"target":target,"preview_id":prepared["result"]["preview_id"],"request_id":"nav-create-sheet"}),
        false,
    );
    assert!(committed.get("error").is_none(), "{committed}");
    let context = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "get_context",
        json!(target),
        false,
    )["result"]
        .clone();
    let worksheet = context["worksheets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["name"] == "CLI创建后直接绘图")
        .unwrap()["id"]
        .clone();
    let navigate = json!({"target":target,"expected_revision":context["revision"],"request_id":"nav-created-sheet","command_id":"view.worksheet","parameters":{"worksheet":worksheet,"expected_context_revision":context["context_revision"]}});
    let navigated = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "invoke_workbench_command",
        navigate,
        false,
    );
    assert_eq!(
        navigated["result"]["active_worksheet"], worksheet,
        "{navigated}"
    );
    let current = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "get_context",
        json!(target),
        false,
    )["result"]
        .clone();
    assert_eq!(current["revision"], context["revision"]);
    assert_ne!(current["context_revision"], context["context_revision"]);
    let layer = current["layers"]["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == 0)
        .unwrap()["id"]
        .clone();
    let text_change = json!({"version":1,"creates":[{"name":"note","story":current["active_story"],"layer":layer,"material":"plaster","geometry":{"type":"text","position":{"x":1.0,"y":2.0},"text":"工作表作用域回读","height":0.4}}]});
    let mut text_request = json!({"target":target,"expected_revision":current["revision"],"expected_context_revision":context["context_revision"],"change":text_change});
    let stale = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "prepare_native_change",
        text_request.clone(),
        false,
    );
    assert_eq!(stale["error"]["code"], "CONTEXT_CONFLICT", "{stale}");
    text_request
        .as_object_mut()
        .unwrap()
        .remove("expected_context_revision");
    let missing = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "prepare_native_change",
        text_request.clone(),
        false,
    );
    assert_eq!(missing["error"]["code"], "CONTEXT_REQUIRED", "{missing}");
    text_request["expected_context_revision"] = current["context_revision"].clone();
    let prepared = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "prepare_native_change",
        text_request,
        false,
    );
    assert!(prepared.get("error").is_none(), "{prepared}");
    let element = prepared["result"]["resolved_references"]["note"].clone();
    let leave = NavigateWorksheet {
        worksheet: None,
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.navigate_worksheet(host.context(), &leave).unwrap();
    let refused = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "commit_change",
        json!({"target":target,"preview_id":prepared["result"]["preview_id"],"request_id":"nav-stale-note"}),
        false,
    );
    // Commit checks the complete prepared baseline before its context token.
    // Navigation changes that baseline's scope without advancing revision;
    // its existing REVISION_CONFLICT refusal still prevents the stale write.
    assert_eq!(refused["error"]["code"], "REVISION_CONFLICT", "{refused}");
    assert!(
        !host
            .document
            .editor
            .project
            .elements
            .iter()
            .any(|e| json!(e.id) == element)
    );
    let return_to_sheet = NavigateWorksheet {
        worksheet: worksheet.as_u64(),
        expected_context_revision: host.worksheet_context_revision(),
    };
    host.navigate_worksheet(host.context(), &return_to_sheet)
        .unwrap();
    let committed = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "commit_change",
        json!({"target":target,"preview_id":prepared["result"]["preview_id"],"request_id":"nav-create-note"}),
        false,
    );
    assert!(committed.get("error").is_none(), "{committed}");
    let current = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "get_context",
        json!(target),
        false,
    )["result"]
        .clone();
    let queried = process(
        &mut host,
        &mut endpoint,
        &root,
        &socket,
        "query_model",
        json!({"target":target,"expected_revision":current["revision"],"ids":[element],"fields":["id","worksheet","shape"],"limit":10}),
        true,
    );
    assert_eq!(
        queried["result"]["elements"][0]["worksheet"], worksheet,
        "{queried}"
    );
    assert_eq!(
        queried["result"]["elements"][0]["shape"]["spec"]["geometry"]["text"],
        "工作表作用域回读"
    );
    let path = root.join("工作表绘图.openarchi.json");
    crate::storage::save_document(
        &host.document.editor.project,
        &path,
        host.document.editor.project_identity(),
    )
    .unwrap();
    let reopened = crate::editor::Editor::from_stored_document(&path).unwrap();
    // Runtime canvas scope is deliberately #[serde(skip)]; persisted worksheet
    // contents and element membership must survive, not the old window scope.
    assert!(reopened.project.plan_options.active_worksheet.is_none());
    assert_eq!(
        serde_json::to_value(&reopened.project).unwrap(),
        serde_json::to_value(&host.document.editor.project).unwrap()
    );
    assert_eq!(reopened.project.elements[0].worksheet, worksheet.as_u64());
}
