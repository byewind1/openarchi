#![cfg(unix)]
//! AX-S1 acceptance: transient write-authorization prompt, diagnostic opening
//! bounds, SDK semantic aliases.
use atelier_bim::{
    automation::ReadService,
    automation_change::{ChangeService, Prepare},
    editor::Editor,
    localization::UiLanguage,
    model::{Material, OpeningKind, Point, Project, Shape},
    model_service::BatchChange,
    wall_ui,
};

fn service_setup() -> (Editor, ChangeService, atelier_bim::automation::Target) {
    let editor = Editor::new(Project::default());
    let target = ReadService::new("ax-s1".into()).target(&editor);
    (editor, ChangeService::new("ax-s1".into(), false), target)
}

#[test]
fn read_only_refusal_records_one_shot_request_and_authorization_clears_it() {
    let (editor, mut service, target) = service_setup();
    let before = editor.project.clone();
    let revision = editor.revision;
    let session = editor.document_session();
    let project_id = editor.project_identity().to_owned();
    let request = || Prepare {
        target: target.clone(),
        expected_revision: revision,
        change: BatchChange::default(),
    };

    let denied = service.prepare(&editor, request());
    assert_eq!(denied["error"]["code"], "WRITE_NOT_AUTHORIZED");
    assert_eq!(
        service.write_request_pending(),
        Some((session, project_id.clone())),
        "only the read-only write attempt records the banner state"
    );
    assert_eq!(service.write_request_pending(), Some((session, project_id)));
    assert_eq!(editor.project, before);
    assert_eq!(editor.revision, revision);
    assert!(!editor.dirty());
    assert!(editor.undo.is_empty());

    // Ignore clears the transient prompt without granting anything.
    service.clear_write_request_pending();
    assert_eq!(service.write_request_pending(), None);
    assert!(!service.enabled());
    assert_eq!(
        service.prepare(&editor, request())["error"]["code"],
        "WRITE_NOT_AUTHORIZED"
    );
    assert!(service.write_request_pending().is_some());

    // The user's one-click native grant is the same ChangeService path.
    service.authorize_current(&editor);
    assert!(service.enabled());
    assert_eq!(
        service.write_request_pending(),
        None,
        "granting clears the pending prompt"
    );
    let after_grant = service.prepare(&editor, request());
    assert_ne!(
        after_grant["error"]["code"], "WRITE_NOT_AUTHORIZED",
        "the authorized attempt passes the write gate: {after_grant}"
    );
    assert_eq!(editor.project, before);
    assert_eq!(editor.revision, revision);
}

#[test]
fn opening_out_of_bounds_error_keeps_localizable_prefix_and_adds_exact_range() {
    let mut project = Project::default();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(2., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    let opening = project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Window,
            width: 1.,
            height: 1.,
            sill: 1.,
            offset: 3.,
        },
    );
    let name = project
        .elements
        .iter()
        .find(|element| element.id == opening)
        .unwrap()
        .name
        .clone();
    let error = project.validate().unwrap_err();
    assert!(
        error.starts_with(&format!("Opening {name} is outside its host wall")),
        "legacy prefix must stay intact: {error}"
    );
    for context in [
        "host wall length L=2.000 m",
        "center offset=3.000 m",
        "opening width w=1.000 m",
        "[w/2, L-w/2]=[0.500, 1.500] m",
    ] {
        assert!(error.contains(context), "missing {context}: {error}");
    }
    assert!(
        error.contains("is outside its host wall (host wall length"),
        "context is appended inside parentheses: {error}"
    );
    let chinese = wall_ui::localized_error(UiLanguage::SimplifiedChinese, &error);
    assert!(
        chinese.starts_with(&format!("洞口 {name} 超出宿主墙范围")),
        "existing localized suffix match must still work: {chinese}"
    );
    assert!(chinese.contains("host wall length L=2.000 m"));
}

#[test]
fn sdk_semantic_aliases_accept_legacy_match_equal_and_reject_conflicts() {
    let python = r#"
from openarchi import BuildContext, Proposal

snapshot = {"context": {"active_story": 0, "selection": [], "revision": 0}, "objects": []}
def proposal():
    return Proposal(BuildContext(snapshot, {}))

p = proposal()
p.slab.rectangle(key="slab_a", origin=(0, 0), width=4, depth=3, thickness=0.2, top_offset=0.0)
assert p.creates[-1]["geometry"]["elevation"] == 0.0
p.slab.polygon(key="slab_b", outline=[(0, 0), (2, 0), (2, 2), (0, 2)], thickness=0.2, elevation=0.25)
assert p.creates[-1]["geometry"]["elevation"] == 0.25
p.slab.rectangle(key="slab_equal", origin=(0, 0), width=1, depth=1, thickness=0.2,
                 top_offset=0.5, elevation=0.5)
assert p.creates[-1]["geometry"]["elevation"] == 0.5
p.wall.segment(key="wall", start=(0, 0), end=(4, 0), thickness=0.2, height=3.0)
p.opening.door(key="door", host="wall", center_offset=2.0)
assert p.creates[-1]["geometry"]["offset"] == 2.0
p.opening.window(key="window", host="wall", offset=1.5)
assert p.creates[-1]["geometry"]["offset"] == 1.5
p.opening.window(key="window_equal", host="wall", center_offset=1.0, offset=1.0)
assert p.creates[-1]["geometry"]["offset"] == 1.0

for call, needle in [
    (lambda q: q.slab.rectangle(key="bad", origin=(0, 0), width=1, depth=1, thickness=0.2,
                                top_offset=0.0, elevation=1.0), "top_offset conflicts with legacy elevation"),
    (lambda q: q.slab.polygon(key="bad", outline=[(0, 0), (1, 0), (1, 1)], thickness=0.2,
                              top_offset=0.0, elevation=1.0), "top_offset conflicts with legacy elevation"),
    (lambda q: q.opening.door(key="bad", host="wall", center_offset=1.0, offset=2.0),
     "center_offset conflicts with legacy offset"),
    (lambda q: q.opening.window(key="bad", host="wall", center_offset=1.0, offset=2.0),
     "center_offset conflicts with legacy offset"),
]:
    q = proposal()
    q.wall.segment(key="wall", start=(0, 0), end=(4, 0), thickness=0.2, height=3.0)
    try:
        call(q)
    except ValueError as error:
        assert needle in str(error), str(error)
    else:
        raise AssertionError("conflicting aliases must be rejected")

for method, phrase in [
    (Proposal.slab_rectangle, "相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高"),
    (Proposal.slab_polygon, "相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高"),
    (Proposal.opening_door, "窗/门中心沿墙起点距离，不是左边缘"),
    (Proposal.opening_window, "窗/门中心沿墙起点距离，不是左边缘"),
]:
    assert phrase in method.__doc__, method.__doc__
print("sdk-aliases-ok")
"#;
    let output = std::process::Command::new("python3")
        .arg("-c")
        .arg(python)
        .env(
            "PYTHONPATH",
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/python-sdk"),
        )
        .env("PYTHONUTF8", "1")
        .output()
        .expect("python3 is required for the SDK alias acceptance test");
    assert!(
        output.status.success(),
        "SDK alias scenario failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("sdk-aliases-ok"));
}
