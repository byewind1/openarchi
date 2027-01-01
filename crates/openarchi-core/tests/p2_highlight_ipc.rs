#![cfg(unix)]
//! P2 acceptance: the read-only audit highlight helper over the real Unix IPC
//! endpoint. No write authorization is enabled for the whole scenario.

use openarchi_core::{
    application_host::ApplicationHost,
    automation_ipc::Endpoint,
    model::{Material, Point, Project, Shape},
    storage,
};
use std::{
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn wait_for_child(
    endpoint: &mut Endpoint,
    host: &mut ApplicationHost,
    child: &mut std::process::Child,
    timeout: Duration,
) -> std::process::ExitStatus {
    let start = Instant::now();
    loop {
        endpoint.poll_with_host(host, None);
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            panic!("P2 highlight IPC scenario timed out");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn p2_audit_highlight_and_highlight_elements_select_through_existing_selection() {
    let root = std::env::temp_dir().join(format!(
        "oa-p2-highlight-{}",
        &storage::new_document_identity()[..14]
    ));
    std::fs::create_dir_all(&root).unwrap();
    let socket = root.join("ipc/app.sock");

    let mut project = Project::default();
    // Two identical slabs trip OVERLAPPING_ELEMENTS; no write path is involved.
    for _ in 0..2 {
        project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 0.),
                max: Point::new(4., 4.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
    }
    let mut host = ApplicationHost::new(project);
    let revision = host.document.editor.revision;
    let dirty = host.document.editor.dirty();
    let undo = host.document.editor.undo.len();
    let redo = host.document.editor.redo.len();
    let before_project = host.document.editor.project.clone();
    let mut endpoint = Endpoint::bind_application(socket.clone(), &mut host).unwrap();

    let script = root.join("highlight_scenario.py");
    std::fs::write(
        &script,
        r#"
import json, socket, sys, time
sock, out = sys.argv[1], sys.argv[2]
def call(method, params=None):
    frame = {'method': method}
    if params is not None:
        frame['params'] = params
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.connect(sock)
        s.sendall((json.dumps(frame, separators=(',', ':')) + '\n').encode())
        with s.makefile('rb') as reader:
            line = reader.readline()
    value = json.loads(line)
    assert 'result' in value or 'error' in value, value
    return value
target = call('get_target')['result']['target']
ctx = call('get_context', target)['result']
assert ctx['selection'] == [], ctx
rev = ctx['revision']
audit = call('audit_model_geometry', {
    'target': target, 'expected_revision': rev, 'highlight_findings': True})
assert audit.get('result', {}).get('status') == 'issues_found', audit
findings = audit['result']['findings']
ids = []
for finding in findings:
    for element_id in finding['element_ids']:
        if element_id not in ids:
            ids.append(element_id)
assert len(ids) >= 2, ids
# The host applies the pending highlight on the next poll; wait for it and
# confirm the read-only selection is visible without a revision change.
time.sleep(0.05)
ctx2 = call('get_context', target)['result']
assert sorted(ctx2['selection']) == sorted(ids), (ctx2['selection'], ids)
assert ctx2['revision'] == rev, (ctx2['revision'], rev)
# Explicit highlight_elements command: 1..=256 unique existing ids.
one = ids[0]
highlight = call('highlight_elements', {
    'target': target, 'expected_revision': rev, 'element_ids': [one]})
assert highlight['result']['status'] == 'highlighted', highlight
assert highlight['result']['element_ids'] == [one], highlight
ctx3 = call('get_context', target)['result']
assert ctx3['selection'] == [one], ctx3
# Invalid ids are rejected atomically and leave the selection untouched.
bad = call('highlight_elements', {
    'target': target, 'expected_revision': rev, 'element_ids': [999999999]})
assert bad.get('error', {}).get('code') == 'INVALID_HIGHLIGHT_REQUEST', bad
after_bad = call('get_context', target)['result']
assert after_bad['selection'] == [one], after_bad
open(out, 'w').write(json.dumps({'ids': ids, 'revision': rev}))
print(json.dumps({'status': 'passed', 'ids': ids, 'revision': rev}))
"#,
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o600)).unwrap();
    let stdout_path = root.join("stdout.txt");
    let stderr_path = root.join("stderr.txt");
    let mut child = Command::new("python3")
        .arg(&script)
        .arg(&socket)
        .arg(root.join("result.json"))
        .stdout(Stdio::from(std::fs::File::create(&stdout_path).unwrap()))
        .stderr(Stdio::from(std::fs::File::create(&stderr_path).unwrap()))
        .spawn()
        .unwrap();
    let status = wait_for_child(
        &mut endpoint,
        &mut host,
        &mut child,
        Duration::from_secs(120),
    );
    let stdout = std::fs::read_to_string(&stdout_path).unwrap_or_default();
    let stderr = std::fs::read_to_string(&stderr_path).unwrap_or_default();
    assert!(
        status.success(),
        "P2 highlight IPC failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("\"status\": \"passed\""), "{stdout}");
    // Selection is volatile: no model, revision, dirty flag or history change.
    assert_eq!(host.document.editor.revision, revision);
    assert_eq!(host.document.editor.dirty(), dirty);
    assert_eq!(host.document.editor.undo.len(), undo);
    assert_eq!(host.document.editor.redo.len(), redo);
    assert_eq!(host.document.editor.project, before_project);
    assert_eq!(host.document.editor.selection_ids().len(), 1);
    let _ = std::fs::remove_dir_all(&root);
}
