// Integration coverage for display consumers; analytic edge/domain tests live
// in tests/cad_frame.rs. Included in cad_ui::tests to reuse its real DXF fixture.
fn cad_crop_bounds(points: &[Point]) -> [f64; 4] {
    points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)],
    )
}

#[test]
fn cad_crop_fit_trace_and_model_segments_share_rotated_native_frame() {
    let (_ctx, mut app, root, worksheet) = trace_fixture(UiLanguage::English);
    let source_bounds = app.host.document.editor.project.drawings.cad_sources[0]
        .report
        .bounds;
    let arc = Some(crate::model::ArcSegment {
        radius: 600.,
        clockwise: false,
        large_arc: false,
    });
    let frame = crate::cad_frame::CadFrame {
        points: vec![
            Point::new(49_400., 70_000.),
            Point::new(50_600., 70_000.),
            Point::new(49_400., 70_000.),
        ],
        arcs: vec![arc, arc],
    };
    let mut document = app.host.document.editor.project.drawings.clone();
    document.cad_underlays[0].frame = Some(frame.clone());
    document.cad_underlays[0].show_plan = true;
    app.set_drawings(document).unwrap();
    let underlay = app.host.document.editor.project.drawings.cad_underlays[0].clone();
    let expected = [4.4, 3.4, 5.6, 4.6]; // circle radius 600 source mm = 0.6m
    for (a, b) in cad_crop_bounds(&app.worksheet_content_points(worksheet, false))
        .into_iter()
        .zip(expected)
    {
        assert!((a - b).abs() < 1e-9, "visible bounds {a} != {b}");
    }
    assert!(
        app.trace_worksheet_pivot(worksheet)
            .distance(underlay.transform.xy)
            < 1e-9
    );
    app.enter_worksheet(worksheet);
    app.drawings_ui.fit_pending = None;
    app.view = View::Plan;
    app.navigation_fit();
    assert!(app.plan_center.distance(underlay.transform.xy) < 1e-9);
    assert!(
        app.plan_scale > 100.,
        "Fit must ignore the larger original source bounds"
    );
    app.host.document.editor.switch_worksheet(None);
    app.choose_trace_reference(crate::trace::TraceReference::Worksheet(worksheet));
    app.trace.offset = Point::new(7., -11.);
    app.trace.rotation_deg = 37.;
    let pivot = app.trace_worksheet_pivot(worksheet);
    let inside = app
        .trace
        .transform(underlay.transform.world([50_000., 70_000.]), pivot);
    let outside = app
        .trace
        .transform(underlay.transform.world([53_000., 71_000.]), pivot);
    assert!(app.trace_cad_snap(inside, 0.01).unwrap().distance(inside) < 1e-9);
    assert!(
        app.trace_cad_snap(outside, 0.01).is_none(),
        "cropped endpoints cannot snap through Trace"
    );
    let actual = cad_crop_bounds(&app.worksheet_content_points(worksheet, true));
    let transformed = app.trace.cad_transform(&underlay.transform, pivot);
    let expected = cad_crop_bounds(&frame.geometry().unwrap().world_extrema(&transformed));
    for (a, b) in actual.into_iter().zip(expected) {
        assert!(
            (a - b).abs() < 1e-9,
            "Trace must recompute rotated curve extrema: {actual:?} {expected:?}"
        );
    }
    let data = app.host.document.editor.project.drawings.cad_sources[0]
        .data
        .as_ref()
        .unwrap();
    let segments: Vec<_> = underlay.model_segments(data).collect();
    assert!(!segments.is_empty());
    let geometry = frame.geometry().unwrap();
    let mut reaches_clip_boundary = false;
    for segment in segments {
        for vertex in segment {
            assert_eq!(vertex.z, underlay.transform.elevation);
            let p = underlay.transform.native(Point::new(vertex.x, vertex.y));
            let p = Point::new(p[0], p[1]);
            assert!(geometry.contains(p, 1e-6));
            reaches_clip_boundary |= (p.distance(Point::new(50_000., 70_000.)) - 600.).abs() < 1e-6;
        }
    }
    assert!(
        reaches_clip_boundary,
        "3D segments must end at the real crop intersection"
    );
    assert_eq!(
        app.host.document.editor.project.drawings.cad_sources[0]
            .report
            .bounds,
        source_bounds
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cad_crop_trace_raster_pivot_retains_independent_image_stretch() {
    let (_ctx, mut app, root, worksheet) = trace_fixture(UiLanguage::English);
    let path = root.join("pivot.png");
    image::RgbaImage::from_pixel(400, 200, image::Rgba([50, 100, 150, 255]))
        .save(&path)
        .unwrap();
    let mut document = app.host.document.editor.project.drawings.clone();
    document.cad_underlays.clear();
    let id = document.next_id().unwrap();
    let mut page = crate::drawings::import(&path, &root.join("images"), id).unwrap();
    page.display_scale = [2., 0.5];
    page.placement = Some(crate::drawings::DrawingPlacement {
        worksheet: Some(worksheet),
        story: 0,
        origin: Point::new(500_000., 4_060_000.),
        angle: 37.,
        visible: true,
        opacity: 180,
        frame: Some([40., 20., 300., 180.]),
    });
    let expected = page.world([170., 100.], 0.01);
    document.pages.push(page);
    app.set_drawings(document).unwrap();
    assert!(app.trace_worksheet_pivot(worksheet).distance(expected) < 1e-8);
    std::fs::remove_dir_all(root).unwrap();
}

/// CPU input/layout and final tessellation, with normal recovery enabled. This
/// intentionally does not stand in for native event delivery or GPU measurement.
#[test]
#[ignore = "requires explicit private CAD project and output; CPU/recovery measurement only"]
fn cad_crop_real_project_recovery_navigation_measurement() {
    let path = PathBuf::from(
        std::env::var("OPENARCHI_CAD_FRAME_PROJECT").expect("explicit project required"),
    );
    let output = PathBuf::from(
        std::env::var("OPENARCHI_CAD_FRAME_OUTPUT").expect("explicit output required"),
    );
    let ctx = Context::default();
    AtelierApp::style(&ctx);
    crate::fonts::install_cjk(&ctx);
    let mut app = AtelierApp::from_renderer(None, "CAD crop recovery measurement".into());
    app.host.document.editor = Editor::from_stored_document(&path).unwrap();
    app.reset_worksheet_session();
    app.view = View::Plan;
    app.host.document.editor.set_tool(Tool::Select);
    let requested_worksheet = std::env::var("OPENARCHI_CAD_FRAME_WORKSHEET")
        .ok()
        .map(|s| s.parse::<u64>().unwrap());
    let mut document = app.host.document.editor.project.drawings.clone();
    let index = document
        .cad_underlays
        .iter()
        .position(|u| requested_worksheet.is_none_or(|id| u.worksheet == id))
        .expect("project must contain a CAD underlay");
    let source = document
        .cad_sources
        .iter()
        .find(|s| s.id == document.cad_underlays[index].source)
        .unwrap();
    assert!(
        source.data.is_some(),
        "real source cache must be loaded before timing"
    );
    let source_hash = source.original.sha256.clone();
    let source_bounds = source.report.bounds.expect("source bounds");
    let primitive_count = source.data.as_ref().unwrap().primitives.len();
    let chosen = if let Ok(json) = std::env::var("OPENARCHI_CAD_FRAME_BOUNDS") {
        Some(crate::cad_frame::CadFrame::rectangle(
            serde_json::from_str::<[f64; 4]>(&json).unwrap(),
        ))
    } else {
        document.cad_underlays[index].frame.clone()
    };
    let frame = chosen.unwrap_or_else(|| {
        let b = source_bounds;
        let (dx, dy) = ((b[2] - b[0]) * 0.25, (b[3] - b[1]) * 0.25);
        crate::cad_frame::CadFrame::rectangle([b[0] + dx, b[1] + dy, b[2] - dx, b[3] - dy])
    });
    frame.geometry().unwrap();
    let worksheet = document.cad_underlays[index].worksheet;
    document.cad_underlays[index].frame = Some(frame.clone());
    document.cad_underlays[index].locked = false;
    // One confirmed, undoable and intentionally unsaved setup change. All later
    // candidate frames stay transient and never enter this document snapshot.
    document.cad_underlays[index].fade = document.cad_underlays[index].fade.wrapping_add(1);
    app.set_drawings(document).unwrap();
    app.open_worksheet(worksheet);
    app.drawings_ui.fit_pending = None;
    app.cad_ui.settings = false;
    app.trace.enabled = false;
    app.navigation_fit();
    app.persist_trace_state(true);
    let recovery_root = output.parent().unwrap().join(format!(
        "cad-crop-recovery-{}",
        storage::new_document_identity()
    ));
    app.initialize_recovery(&recovery_root);
    assert!(app.recovery_slot.is_some() && !app.recovery_open);
    for _ in 0..4 {
        frame_for_cad_crop_measurement(&ctx, &mut app, vec![]);
    }
    app.finish_recovery_write(true);
    let snapshot_path = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
    let snapshot_before = app.recovery_slot.as_ref().unwrap().read().unwrap().unwrap();
    assert_eq!(
        snapshot_before.drawings.cad_underlays,
        app.host.document.editor.project.drawings.cad_underlays
    );
    let snapshot_before_hash = crate::drawings::digest(&std::fs::read(&snapshot_path).unwrap());
    let committed = app.host.document.editor.project.drawings.cad_underlays[index].clone();
    // Workspace warmup restores the saved creation tool. Establish the real
    // Select/CAD-selection preconditions afterwards, before entering crop mode.
    app.host.document.editor.set_tool(Tool::Select);
    app.cad_ui.selected = Some(committed.id);
    app.cad_ui.canvas_selected = true;
    let history = app.host.document.editor.undo.len();
    let revision = app.host.document.editor.revision;
    let viewport = app.workbench.panel_rects["view.canvas"];
    let start = viewport.center();
    let native_bounds = frame.geometry().unwrap().bounds;
    app.cad_frame_begin_creation(false);
    let mut edit = app
        .cad_ui
        .frame_edit
        .take()
        .expect("normal selected CAD crop entry");
    edit.anchor = Some(
        committed
            .transform
            .world([native_bounds[0], native_bounds[1]]),
    );
    edit.current = Some(
        committed
            .transform
            .world([native_bounds[2], native_bounds[3]]),
    );
    app.cad_frame_candidate(&mut edit, false).unwrap();
    app.cad_ui.frame_edit = Some(edit);
    let mut rows = vec![];
    let mut previous_attempt = app.last_recovery_save;
    for stage in ["preview", "right_pan", "wheel"] {
        if stage == "right_pan" {
            frame_for_cad_crop_measurement(
                &ctx,
                &mut app,
                vec![
                    Event::PointerMoved(start),
                    Event::PointerButton {
                        pos: start,
                        button: PointerButton::Secondary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let before_center = app.plan_center;
        let before_scale = app.plan_scale;
        let mut input_ms = vec![];
        let mut tessellation_ms = vec![];
        let mut writes = 0;
        for n in 1..=15 {
            let pointer = start + vec2(n as f32 * 2., n as f32);
            let mut events = vec![Event::PointerMoved(pointer)];
            if stage == "wheel" {
                events.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    phase: egui::TouchPhase::Move,
                    delta: vec2(0., 3.),
                    modifiers: Modifiers::NONE,
                });
            }
            let t = std::time::Instant::now();
            let out = frame_for_cad_crop_measurement(&ctx, &mut app, events);
            assert_cad_crop_measurement_draft(&app, &format!("{stage} frame {n}"));
            input_ms.push(t.elapsed().as_secs_f64() * 1000.);
            let t = std::time::Instant::now();
            let _ = ctx.tessellate(out.shapes, out.pixels_per_point);
            tessellation_ms.push(t.elapsed().as_secs_f64() * 1000.);
            if app.last_recovery_save != previous_attempt {
                writes += 1;
                previous_attempt = app.last_recovery_save;
            }
        }
        assert_eq!(
            app.host.document.editor.revision, revision,
            "preview/navigation cannot revise committed model"
        );
        assert_eq!(app.host.document.editor.undo.len(), history);
        if stage == "right_pan" {
            assert!(
                app.plan_center.distance(before_center) > 1e-8,
                "right pan must move the view"
            );
        }
        if stage == "wheel" {
            assert_ne!(
                app.plan_scale, before_scale,
                "wheel must zoom while frame preview is active"
            );
        }
        assert_eq!(writes, 0, "continuous {stage} must not write recovery");
        input_ms.sort_by(f64::total_cmp);
        tessellation_ms.sort_by(f64::total_cmp);
        rows.push(serde_json::json!({"stage":stage,"frames":15,"input_layout_median_ms":input_ms[7],"input_layout_max_ms":input_ms[14],"final_tessellation_median_ms":tessellation_ms[7],"final_tessellation_max_ms":tessellation_ms[14],"recovery_write_attempts":writes}));
        let release = if stage == "right_pan" {
            vec![Event::PointerButton {
                pos: start + vec2(30., 15.),
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }]
        } else {
            vec![]
        };
        frame_for_cad_crop_measurement(&ctx, &mut app, release);
        assert_cad_crop_measurement_draft(&app, &format!("{stage} release"));
        let mut release_writes = usize::from(app.last_recovery_save != previous_attempt);
        previous_attempt = app.last_recovery_save;
        for frame_index in 0..180 {
            frame_for_cad_crop_measurement(&ctx, &mut app, vec![]);
            assert_cad_crop_measurement_draft(&app, &format!("{stage} settled {frame_index}"));
            if app.last_recovery_save != previous_attempt {
                release_writes += 1;
                previous_attempt = app.last_recovery_save;
            }
        }
        app.finish_recovery_write(true);
        assert!(
            release_writes <= 1,
            "one settled viewport should need at most one coalesced snapshot, got {release_writes}"
        );
        let recovered = app.recovery_slot.as_ref().unwrap().read().unwrap().unwrap();
        assert_eq!(
            recovered.drawings.cad_underlays,
            app.host.document.editor.project.drawings.cad_underlays,
            "unconfirmed crop must never enter recovery"
        );
        assert_eq!(recovered.drawings.regions, snapshot_before.drawings.regions);
        assert_eq!(
            recovered.drawings.worksheets,
            snapshot_before.drawings.worksheets
        );
        // Recovery has its own portable asset paths. Compare immutable source
        // identities separately, rather than mistaking the copied paths for edits.
        assert_eq!(
            recovered
                .drawings
                .cad_sources
                .iter()
                .map(|s| (&s.id, &s.original.sha256, &s.report))
                .collect::<Vec<_>>(),
            snapshot_before
                .drawings
                .cad_sources
                .iter()
                .map(|s| (&s.id, &s.original.sha256, &s.report))
                .collect::<Vec<_>>()
        );
        assert_eq!(recovered.elements, snapshot_before.elements);
        assert_eq!(
            recovered.trace.viewport.as_ref().unwrap().center,
            app.plan_center
        );
        assert_eq!(
            recovered.trace.viewport.as_ref().unwrap().scale,
            app.plan_scale
        );
        rows.push(serde_json::json!({"stage":format!("{stage}_settled"),"recovery_write_attempts":release_writes,"snapshot_geometry_unchanged":true,"viewport_independently_read_back":true}));
    }
    assert!(
        app.cad_ui.frame_edit.is_some(),
        "navigation must preserve crop draft"
    );
    assert_eq!(
        app.host.document.editor.project.drawings.cad_underlays[index],
        committed
    );
    assert_eq!(
        app.host
            .document
            .editor
            .project
            .drawings
            .cad_sources
            .iter()
            .find(|s| s.id == committed.source)
            .unwrap()
            .report
            .bounds,
        Some(source_bounds)
    );
    assert!(app.host.document.editor.dirty());
    assert!(app.recovery_error.is_empty(), "{}", app.recovery_error);
    let report = serde_json::json!({"project":path,"source_sha256":source_hash,"worksheet":worksheet,"primitive_count":primitive_count,"frame":frame,"recovery_enabled":true,"existing_unsaved_edit":true,"recovery_snapshot":snapshot_path,"snapshot_before_sha256":snapshot_before_hash,"snapshot_after_sha256":crate::drawings::digest(&std::fs::read(&snapshot_path).unwrap()),"rows":rows,"scope":"headless real project CPU input/layout including normal recovery scheduling + final tessellation; draft prepared through the real frame adapter, pointer movement/right-pan/wheel use ordinary workspace input; GPU submission, native OS input latency and visual cursor smoothness are not measured"});
    std::fs::write(&output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
}

fn frame_for_cad_crop_measurement(
    ctx: &Context,
    app: &mut AtelierApp,
    events: Vec<Event>,
) -> egui::FullOutput {
    let mut out = ctx.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1500., 1200.))),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| app.workspace(ui),
    );
    out.textures_delta.clear();
    out
}

fn assert_cad_crop_measurement_draft(app: &AtelierApp, stage: &str) {
    assert!(
        app.cad_ui.frame_edit.is_some(),
        "crop draft cleared at {stage}; status={}; context={:?}; tool={:?}; view={:?}; selected={:?}; canvas_selected={}; settings={}; active_worksheet={:?}; recovery_open={}",
        app.host.document.editor.status,
        app.host.context(),
        app.host.document.editor.tool,
        app.view,
        app.cad_ui.selected,
        app.cad_ui.canvas_selected,
        app.cad_ui.settings,
        app.host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet,
        app.recovery_open
    );
}
