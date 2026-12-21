use openarchi_core::{
    command::ModelCommand,
    drawings::{self, Calibration, DrawingDocument, DrawingPlacement},
    editor::Editor,
    model::{ModelAdapter, Point, Project},
    storage::{self, JsonAdapter},
};
use std::path::PathBuf;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "oa-image-resize-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory).unwrap();
        image::RgbaImage::from_pixel(400, 200, image::Rgba([80, 120, 160, 255]))
            .save(directory.join("original.png"))
            .unwrap();
        Self(directory)
    }

    fn document(&self) -> DrawingDocument {
        let mut page =
            drawings::import(&self.0.join("original.png"), &self.0.join("assets"), 1).unwrap();
        page.placement = Some(DrawingPlacement {
            worksheet: None,
            story: 0,
            origin: Point::new(500_000., 4_060_000.),
            angle: 37.,
            visible: true,
            opacity: 180,
            frame: Some([40., 20., 300., 180.]),
        });
        let mut document = DrawingDocument {
            pages: vec![page],
            ..Default::default()
        };
        document.add_region(1, 0, [0., 0., 400., 200.]).unwrap();
        document.regions[0]
            .calibrate(Calibration {
                points: [[0., 0.], [100., 0.]],
                distance_mm: 1000.,
            })
            .unwrap();
        document.add_region(1, 0, [20., 10., 180., 190.]).unwrap();
        document
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn near(a: Point, b: Point) {
    assert!(a.distance(b) < 1e-8, "{a:?} != {b:?}");
}

#[test]
fn image_resize_preserves_all_nine_anchors_rotated_crop_and_calibration() {
    let fixture = Fixture::new();
    let document = fixture.document();
    let original = document.pages[0].clone();
    let source_bytes = drawings::verified_bytes(&original).unwrap();
    for x in [0., 0.5, 1.] {
        for y in [0., 0.5, 1.] {
            let mut resized = document.clone();
            let anchor_pixel = [400. * x, 200. * y];
            let old_anchor = original.world(anchor_pixel, 0.01);
            resized.resize_image(1, [8., 3.], [x, y]).unwrap();
            let page = &resized.pages[0];
            assert_eq!(page.size_m(0.01), [8., 3.]);
            assert_eq!(page.display_scale, [2., 1.5]);
            near(page.world(anchor_pixel, 0.01), old_anchor);
            for pixel in [[0., 0.], [400., 200.], [40., 180.], [151.25, 79.5]] {
                let restored = page.pixel(page.world(pixel, 0.01), 0.01);
                assert!((restored[0] - pixel[0]).abs() < 1e-7);
                assert!((restored[1] - pixel[1]).abs() < 1e-7);
            }
            assert_eq!(
                page.placement.as_ref().unwrap().frame,
                original.placement.as_ref().unwrap().frame
            );
            assert_eq!(page.pixels, original.pixels);
            assert_eq!(page.sha256, original.sha256);
            assert_eq!(page.path, original.path);
            assert_eq!(drawings::verified_bytes(page).unwrap(), source_bytes);
            assert_eq!(resized.image_base_scale(1).unwrap(), 0.01);
            for (before, after) in document.regions.iter().zip(&resized.regions) {
                assert_eq!(after.calibration, before.calibration);
                assert_eq!(after.bounds, before.bounds);
                assert_eq!(after.revision, before.revision + 1);
                assert!(after.needs_review);
            }
            resized.validate(&Project::default().stories).unwrap();
        }
    }
}

#[test]
fn image_resize_invalid_values_or_revision_exhaustion_leave_everything_unchanged() {
    let fixture = Fixture::new();
    let document = fixture.document();
    for size in [
        [0., 1.],
        [-1., 2.],
        [f64::NAN, 2.],
        [1., f64::INFINITY],
        [1e6, 1.],
        [1e-10, 1.],
    ] {
        let mut invalid = document.clone();
        assert!(invalid.resize_image(1, size, [0.5, 0.5]).is_err());
        assert_eq!(invalid, document);
    }
    for anchor in [[-0.1, 0.5], [0.5, 1.1], [f64::NAN, 0.]] {
        let mut invalid = document.clone();
        assert!(invalid.resize_image(1, [8., 3.], anchor).is_err());
        assert_eq!(invalid, document);
    }
    let mut exhausted = document.clone();
    exhausted.regions[1].revision = u64::MAX;
    let before = exhausted.clone();
    assert!(exhausted.resize_image(1, [8., 3.], [0.5, 0.5]).is_err());
    assert_eq!(exhausted, before);
    let mut unchanged = document.clone();
    unchanged.resize_image(1, [4., 2.], [0.5, 0.5]).unwrap();
    assert_eq!(unchanged, document);
    let mut legacy = document.clone();
    legacy.pages[0].placement = None;
    let before = legacy.clone();
    assert_eq!(
        legacy.resize_image(1, [8., 3.], [0., 0.]).unwrap_err(),
        "Place the image before resizing"
    );
    assert_eq!(legacy, before);
    near(
        legacy.pages[0].world([100., 50.], 0.01),
        Point::new(1., -0.5),
    );
}

#[test]
fn image_resize_shared_history_format_guard_and_portable_reopen() {
    let fixture = Fixture::new();
    let mut project = Project::default();
    project.drawings = fixture.document();
    let legacy_bytes = JsonAdapter.export(&project).unwrap();
    let old_json: serde_json::Value = serde_json::from_slice(&legacy_bytes).unwrap();
    assert_ne!(old_json["schema_version"], 40);
    assert!(
        old_json["drawings"]["pages"][0]
            .get("display_scale")
            .is_none()
    );
    assert_eq!(JsonAdapter.import(&legacy_bytes).unwrap(), project);
    let mut tiny_legacy = project.clone();
    tiny_legacy.drawings.regions[0]
        .calibration
        .as_mut()
        .unwrap()
        .distance_mm = 1e-9;
    let tiny_bytes = JsonAdapter.export(&tiny_legacy).unwrap();
    assert_eq!(JsonAdapter.import(&tiny_bytes).unwrap(), tiny_legacy);

    let mut document = project.drawings.clone();
    document.resize_image(1, [8., 3.], [0.5, 0.5]).unwrap();
    let mut editor = Editor::new(project.clone());
    editor
        .apply(ModelCommand::SetDrawings { document })
        .unwrap();
    let accepted = editor.project.clone();
    editor.undo();
    assert_eq!(editor.project, project);
    editor.redo();
    assert_eq!(editor.project, accepted);
    let bytes = JsonAdapter.export(&accepted).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema_version"], 40);
    assert_eq!(JsonAdapter.import(&bytes).unwrap(), accepted);
    value["schema_version"] = serde_json::json!(39);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&value).unwrap())
            .is_err()
    );
    let mut false_marker = old_json.clone();
    false_marker["schema_version"] = serde_json::json!(40);
    assert!(
        JsonAdapter
            .import(&serde_json::to_vec(&false_marker).unwrap())
            .is_err()
    );

    let path = fixture.0.join("resized.openarchi.json");
    storage::save(&accepted, &path).unwrap();
    let reopened = storage::load(&path).unwrap();
    assert_eq!(reopened.drawings.pages[0].display_scale, [2., 1.5]);
    assert_eq!(reopened.drawings.regions, accepted.drawings.regions);
    assert_eq!(
        drawings::verified_bytes(&reopened.drawings.pages[0]).unwrap(),
        drawings::verified_bytes(&accepted.drawings.pages[0]).unwrap()
    );
    near(
        reopened.drawings.pages[0].world([200., 100.], 0.01),
        project.drawings.pages[0].world([200., 100.], 0.01),
    );
    let mut invalid = accepted.clone();
    invalid.drawings.pages[0].display_scale = [1., 0.];
    assert!(JsonAdapter.export(&invalid).is_err());
}

#[test]
fn image_uniform_scale_preview_and_commit_allow_external_pivot_without_source_changes() {
    let fixture = Fixture::new();
    let mut document = fixture.document();
    document.pages[0].display_scale = [2., 0.5];
    let initial = document.clone();
    let proposal = drawings::WorksheetProposal {
        placement: initial.pages[0].placement.clone(),
        target_worksheet: None,
        target_story: 0,
        worksheet: 1,
        source_sha256: initial.pages[0].sha256.clone(),
        region: initial.regions[0].id,
        region_revision: initial.regions[0].revision,
        scale_revision: initial.regions[0].revision,
        project_revision: 0,
        polylines: vec![vec![[50., 30.], [100., 80.]]],
    };
    let mut proposal_project = Project::default();
    proposal_project.drawings = initial.clone();
    proposal.validate(&proposal_project, 0).unwrap();
    let pivot = Point::new(499_980., 4_060_030.);
    let preview = initial.pages[0].scaled_about(1.5, pivot, 0.01).unwrap();
    assert_eq!(document, initial);
    for pixel in [[0., 0.], [400., 200.], [151.25, 79.5]] {
        let original = initial.pages[0].world(pixel, 0.01);
        let expected = Point::new(
            pivot.x + (original.x - pivot.x) * 1.5,
            pivot.y + (original.y - pivot.y) * 1.5,
        );
        near(preview.world(pixel, 0.01), expected);
    }
    document.scale_image_about(1, 1.5, pivot).unwrap();
    proposal_project.drawings = document.clone();
    assert!(proposal.validate(&proposal_project, 0).is_err());
    assert_eq!(document.pages[0], preview);
    assert_eq!(document.pages[0].display_scale, [3., 0.75]);
    for (before, after) in initial.regions.iter().zip(&document.regions) {
        assert_eq!(after.calibration, before.calibration);
        assert_eq!(after.revision, before.revision + 1);
        assert!(after.needs_review);
    }
    let accepted = document.clone();
    document.scale_image_about(1, 1., pivot).unwrap();
    assert_eq!(document, accepted);
    for factor in [0., -1., f64::NAN, f64::INFINITY, 1e10, 1e-20] {
        assert!(document.scale_image_about(1, factor, pivot).is_err());
        assert_eq!(document, accepted);
    }
    assert!(
        document
            .scale_image_about(1, 2., Point::new(f64::NAN, 0.))
            .is_err()
    );
    assert_eq!(document, accepted);
}
