use super::*;
use crate::gsm::{
    self,
    catalog::{Catalogue, Inspect, Installation},
    instance::Instance,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
};

#[derive(Default)]
pub(super) struct GsmUi {
    installations: Vec<Installation>,
    startup_assets: Option<Receiver<LocalAssets>>,
    startup_error: String,
    pub(super) installed_surfaces: Option<gsm::surface_catalog::ResultSet>,
    catalogue: Option<Arc<Catalogue>>,
    worker: Option<Receiver<Result<Catalogue, String>>>,
    pending_source: Option<(u64, gsm::catalog::Registration, Option<PathBuf>)>,
    detection: Option<Receiver<Result<Vec<Installation>, String>>>,
    cancel: Option<Arc<AtomicBool>>,
    selected: Option<usize>,
    pub draft: Option<Instance>,
    result: Option<gsm::Evaluation>,
    preview_edges: Vec<[glam::DVec3; 2]>,
    error: String,
    search: String,
    show_auxiliary: bool,
    active: bool,
    admitted: bool,
    follow_pointer: bool,
    session: u64,
    parameters: Option<GsmParameterDraft>,
    manager: Option<GsmLibraryManager>,
    settings_preview_3d: bool,
    settings_tab: usize,
    settings_group: usize,
    object_preview: Option<ObjectPreview>,
    preview_renderer: Option<SceneRenderer>,
    thumbnails: std::collections::HashMap<String, egui::Mesh>,
    thumbnail_worker: Option<Receiver<(String, egui::Mesh)>>,
    settings_evaluation: Option<gsm::Evaluation>,
    cache_restore: Option<CachedLibraryRestore>,
    cache_restore_attempt: Option<(u64, gsm::catalog::Registration)>,
}
struct LocalAssets {
    objects: Result<(Catalogue, Vec<String>), String>,
    surfaces: Result<gsm::surface_catalog::ResultSet, String>,
}
struct CachedLibraryRestore {
    session: u64,
    source: gsm::catalog::Registration,
    cancelled: Arc<AtomicBool>,
    receiver: Receiver<Result<Option<Catalogue>, String>>,
}

#[cfg(test)]
mod tests {
    use super::*;
    include!("gsm_auxiliary_ui_tests.rs");
    include!("gsm_material_ui_tests.rs");
    #[test]
    fn startup_library_result_is_read_only_and_respects_explicit_catalogue() {
        let (ctx, mut app, _) = setup();
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let existing = app.gsm_ui.catalogue.clone();
        let (tx, rx) = mpsc::channel();
        app.gsm_ui.startup_assets = Some(rx);
        let candidate = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find_map(|e| {
                if let Shape::GsmObject { spec } = &e.shape {
                    Some((**spec).clone())
                } else {
                    None
                }
            })
            .unwrap();
        let catalogue = Catalogue {
            source: "local only".into(),
            entries: vec![gsm::catalog::Entry {
                path: "missing-source.gsm".into(),
                name: "Auto object".into(),
                instance: Some(candidate),
                error: None,
                warnings: vec![],
                parameter_rules: Default::default(),
            }],

            resident: Default::default(),
        };
        tx.send(LocalAssets {
            objects: Ok((catalogue, vec![])),
            surfaces: Err("test missing material library".into()),
        })
        .unwrap();
        app.gsm_poll(&ctx);
        assert!(app.gsm_ui.startup_assets.is_none());
        assert_eq!(app.host.document.editor.project, before);
        assert_eq!(app.host.document.editor.revision, revision);
        if let Some(old) = existing {
            assert!(Arc::ptr_eq(&old, app.gsm_ui.catalogue.as_ref().unwrap()));
        }
        assert_eq!(app.gsm_ui.startup_error, "test missing material library");
    }

    fn setup() -> (Context, AtelierApp, u64) {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "GSM interaction test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        let definition=gsm::parse_xml("Original table",r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000010"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length><Length Name="B"><Value>1</Value></Length><Length Name="height"><Value>0.8</Value></Length></Parameters></ParamSection><Script_3D><![CDATA[BLOCK A,B,height]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,A,B]]></Script_2D></Symbol>"#).unwrap();
        let instance = Instance {
            material_bindings: Default::default(),
            random_seed: 0,
            bundle: Arc::new(
                gsm::instance::Bundle::new(
                    definition,
                    Default::default(),
                    gsm::source::SourceIdentity {
                        path: "original-test.gsm".into(),
                        sha256: "authored-test".into(),
                        converter_path: "not-used".into(),
                        converter_sha256: "not-used".into(),
                        container: None,
                    },
                )
                .unwrap(),
            ),
            parameters: Default::default(),
            position: Point::default(),
            rotation_degrees: 0.,
            bottom_offset: 0.,
        };
        let id = app.host.document.editor.project.add(
            0,
            Material::Timber,
            Shape::GsmObject {
                spec: Box::new(instance),
            },
        );
        (ctx, app, id)
    }
    fn placement_frame(ctx: &Context, app: &mut AtelierApp, events: Vec<Event>) {
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                app.shortcuts(ui.ctx());
                CentralPanel::default().show(ui, |ui| {
                    let r = ui.available_rect_before_wrap();
                    let response = ui.allocate_rect(r, Sense::click());
                    app.gsm_canvas_input(ui, r, &response, true);
                    app.gsm_paint_preview(&ui.painter_at(r), r);
                });
            },
        );
        output.textures_delta.clear();
    }
    #[test]
    fn manager_cancel_restores_admission_and_late_worker_never_registers_source() {
        let (ctx, mut app, _) = setup();
        let before = app.host.document.editor.project.clone();
        let revision = app.host.context().revision;
        let old = Arc::new(Catalogue {
            source: "/explicit/old.gsm".into(),
            entries: vec![],

            resident: Default::default(),
        });
        app.gsm_ui.catalogue = Some(old.clone());
        *app.host.gsm_catalogue.lock().unwrap() = Some(old.clone());
        app.gsm_open_library_manager();
        let request = Inspect {
            path: "/explicit/new.gsm".into(),
            converter: "/explicit/LP_XMLConverter".into(),
            converter_sha256: "0".repeat(64),
            dependency_roots: vec![],
            offset: 0,
            limit: 20,
            include_instance: false,
            refresh: false,
        };
        let (tx, rx) = mpsc::channel();
        app.gsm_ui.worker = Some(rx);
        app.gsm_ui.cancel = Some(Arc::new(AtomicBool::new(false)));
        app.gsm_ui.pending_source = Some((app.host.context().session, (&request).into(), None));
        tx.send(Ok(Catalogue {
            source: request.path.clone(),
            entries: vec![],

            resident: Default::default(),
        }))
        .unwrap();
        app.gsm_poll(&ctx);
        assert_eq!(app.gsm_ui.manager.as_ref().unwrap().sources.len(), 1);
        assert_eq!(app.gsm_ui.catalogue.as_ref().unwrap().source, request.path);
        // Native Escape cancels the actual manager, not just a model transaction.
        for frame in 0..2 {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                    focused: true,
                    events: if frame == 1 {
                        vec![Event::Key {
                            key: Key::Escape,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        }]
                    } else {
                        vec![]
                    },
                    ..Default::default()
                },
                |ui| app.gsm_object_dialogs(ui.ctx()),
            );
            out.textures_delta.clear();
        }
        assert!(!app.gsm_manager_open());
        assert!(Arc::ptr_eq(app.gsm_ui.catalogue.as_ref().unwrap(), &old));
        assert!(Arc::ptr_eq(
            app.host.gsm_catalogue.lock().unwrap().as_ref().unwrap(),
            &old
        ));
        let (tx, rx) = mpsc::channel();
        app.gsm_ui.worker = Some(rx);
        app.gsm_ui.cancel = Some(Arc::new(AtomicBool::new(true)));
        app.gsm_ui.pending_source = Some((app.host.context().session, (&request).into(), None));
        tx.send(Ok(Catalogue {
            source: request.path,
            entries: vec![],

            resident: Default::default(),
        }))
        .unwrap();
        app.gsm_poll(&ctx);
        assert!(Arc::ptr_eq(
            app.host.gsm_catalogue.lock().unwrap().as_ref().unwrap(),
            &old
        ));
        assert_eq!(app.host.document.editor.project, before);
        assert_eq!(app.host.context().revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
    }
    #[test]
    fn cached_library_restoration_is_readonly_and_ignores_changed_project_or_cancelled_result() {
        let (ctx, mut app, _) = setup();
        let path = PathBuf::from("/explicit/saved-library.libpack");
        app.host.document.editor.project.gsm_libraries = vec![gsm::catalog::Registration {
            path: path.clone(),
            converter: "/explicit/converter".into(),
            converter_sha256: "0".repeat(64),
            dependency_roots: vec![],
        }];
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let session = app.host.context().session;
        for (target, cancelled, stale_source, expected) in [
            (session + 1, false, false, false),
            (session, true, false, false),
            (session, false, true, false),
            (session, false, false, true),
        ] {
            let (tx, receiver) = mpsc::channel();
            let mut source = app.host.document.editor.project.gsm_libraries[0].clone();
            if stale_source {
                source.converter_sha256 = "1".repeat(64);
            }
            app.gsm_ui.cache_restore = Some(CachedLibraryRestore {
                session: target,
                source,
                cancelled: Arc::new(AtomicBool::new(cancelled)),
                receiver,
            });
            tx.send(Ok(Some(Catalogue {
                source: path.clone(),
                entries: vec![],

                resident: Default::default(),
            })))
            .unwrap();
            app.gsm_poll(&ctx);
            assert_eq!(app.gsm_ui.catalogue.is_some(), expected);
            assert_eq!(app.host.gsm_catalogue.lock().unwrap().is_some(), expected);
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.document.editor.revision, revision);
            assert!(app.host.document.editor.undo.is_empty());
        }
        let external = Arc::new(Catalogue {
            source: "/explicit/remote-library".into(),
            entries: vec![],

            resident: Default::default(),
        });
        app.gsm_ui.catalogue = None;
        *app.host.gsm_catalogue.lock().unwrap() = Some(external.clone());
        let (tx, receiver) = mpsc::channel();
        app.gsm_ui.cache_restore = Some(CachedLibraryRestore {
            session,
            source: app.host.document.editor.project.gsm_libraries[0].clone(),
            cancelled: Arc::new(AtomicBool::new(false)),
            receiver,
        });
        tx.send(Ok(Some(Catalogue {
            source: path,
            entries: vec![],

            resident: Default::default(),
        })))
        .unwrap();
        app.gsm_poll(&ctx);
        assert!(
            Arc::ptr_eq(app.gsm_ui.catalogue.as_ref().unwrap(), &external),
            "late cache restoration must not replace a newer CLI admission"
        );
        assert_eq!(app.host.document.editor.project, before);
    }
    #[test]
    fn cached_library_manager_cancel_preserves_restored_baseline_and_cancels_pending_lookup() {
        for ready in [false, true] {
            let (ctx, mut app, _) = setup();
            let source = gsm::catalog::Registration {
                path: "/explicit/saved.libpack".into(),
                converter: "/explicit/converter".into(),
                converter_sha256: "0".repeat(64),
                dependency_roots: vec![],
            };
            app.host.document.editor.project.gsm_libraries = vec![source.clone()];
            let before = app.host.document.editor.project.clone();
            app.gsm_ui.manager = Some(GsmLibraryManager {
                context: app.host.context(),
                sources: vec![source.clone()],
                search: String::new(),
                accepted_catalogue: None,
                installed: Vec::new(),
            });
            let (tx, receiver) = mpsc::channel();
            let cancelled = Arc::new(AtomicBool::new(false));
            app.gsm_ui.cache_restore = Some(CachedLibraryRestore {
                session: app.host.context().session,
                source: source.clone(),
                cancelled: cancelled.clone(),
                receiver,
            });
            app.gsm_ui.cache_restore_attempt = Some((app.host.context().session, source.clone()));
            if ready {
                tx.send(Ok(Some(Catalogue {
                    source: source.path.clone(),
                    entries: vec![],

                    resident: Default::default(),
                })))
                .unwrap();
                app.gsm_poll(&ctx);
                assert!(
                    app.gsm_ui
                        .manager
                        .as_ref()
                        .unwrap()
                        .accepted_catalogue
                        .is_some()
                );
            }
            // Establish the modal layer before delivering its dismissal key.
            for _ in 0..2 {
                let mut warm = ctx.run_ui(
                    RawInput {
                        focused: true,
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                        ..Default::default()
                    },
                    |ui| app.gsm_object_dialogs(ui.ctx()),
                );
                warm.textures_delta.clear();
            }
            let mut out = ctx.run_ui(
                RawInput {
                    focused: true,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                    events: vec![Event::Key {
                        key: Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| app.gsm_object_dialogs(ui.ctx()),
            );
            out.textures_delta.clear();
            assert!(app.gsm_ui.manager.is_none());
            assert_eq!(app.gsm_ui.catalogue.is_some(), ready);
            if !ready {
                assert!(cancelled.load(Ordering::Acquire));
                assert!(app.gsm_ui.cache_restore_attempt.is_none());
            }
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }
    #[test]
    fn large_library_parameter_list_keeps_placement_and_prepare_reachable_bilingual() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            for size in [vec2(1000., 800.), vec2(800., 600.)] {
                let (ctx, mut app, id) = setup();
                app.language = language;
                let Shape::GsmObject { spec } = &app
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .unwrap()
                    .shape
                else {
                    panic!()
                };
                let mut draft = (**spec).clone();
                let mut definition = draft.bundle.definition().clone();
                for n in 0..256 {
                    let mut parameter = definition.parameters[0].clone();
                    parameter.name = format!("extra_{n}");
                    parameter.description = "A lengthy optional library parameter description that must wrap inside the panel".into();
                    definition.parameters.push(parameter);
                }
                draft.bundle = Arc::new(
                    gsm::instance::Bundle::new(
                        definition,
                        draft.bundle.macros().clone(),
                        draft.bundle.source().clone(),
                    )
                    .unwrap(),
                );
                app.host
                    .object_tool
                    .sync_document(app.host.context().session);
                app.host.object_tool.defaults = Some(gsm::tool::Defaults {
                    instance: draft,
                    story: 0,
                });
                app.gsm_activate_object_tool();
                app.gsm_open_object_settings();
                let before = app.host.document.editor.project.clone();
                let revision = app.host.document.editor.revision;
                let viewport = Rect::from_min_size(Pos2::ZERO, size);
                for _ in 0..3 {
                    let mut output = ctx.run_ui(
                        RawInput {
                            screen_rect: Some(viewport),
                            ..Default::default()
                        },
                        |ui| {
                            app.gsm_object_dialogs(ui.ctx());
                        },
                    );
                    output.textures_delta.clear();
                }
                for key in [Id::new("gsm_settings_ok"), Id::new("gsm_settings_cancel")] {
                    let rect = ctx
                        .data(|data| data.get_temp::<Rect>(key))
                        .expect("visible object settings confirmation control");
                    assert!(
                        viewport.contains_rect(rect),
                        "{language:?} {size:?}: {rect:?}"
                    );
                }
                assert_eq!(app.host.document.editor.project, before);
                assert_eq!(app.host.document.editor.revision, revision);
                assert!(app.host.document.editor.undo.is_empty());
            }
        }
    }
    #[test]
    fn option_pickup_preview_cancel_and_confirm_use_real_parameters_and_one_transaction() {
        let (ctx, mut app, id) = setup();
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        app.execute_transfer(false, Some(id));
        assert!(app.gsm_ui.active);
        assert_eq!(app.host.document.editor.tool, Tool::Object);
        for i in 0..20 {
            placement_frame(
                &ctx,
                &mut app,
                vec![Event::PointerMoved(pos2(300. + i as f32, 300.))],
            );
        }
        assert_eq!(app.host.document.editor.project, before);
        assert_eq!(app.host.document.editor.revision, revision);
        assert!(app.host.document.editor.undo.is_empty());
        placement_frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.gsm_ui.active);
        assert_eq!(app.host.document.editor.project, before);
        app.execute_transfer(false, Some(id));
        app.gsm_ui.follow_pointer = false;
        let d = app.gsm_ui.draft.as_mut().unwrap();
        d.parameters.insert("height".into(), 1.2);
        d.position = Point::new(4., 2.);
        app.gsm_evaluate_draft();
        for pressed in [true, false] {
            placement_frame(
                &ctx,
                &mut app,
                vec![
                    Event::PointerMoved(pos2(500., 400.)),
                    Event::PointerButton {
                        pos: pos2(500., 400.),
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.gsm_ui.active);
        assert_eq!(app.host.document.editor.tool, Tool::Object);
        assert_eq!(app.host.document.editor.selection_ids().len(), 1);
        placement_frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.gsm_ui.active);
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        assert_eq!(app.host.document.editor.undo.len(), 1);
        let objects = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| matches!(e.shape, Shape::GsmObject { .. }))
            .collect::<Vec<_>>();
        assert_eq!(objects.len(), 2);
        let Shape::GsmObject { spec } = &objects[1].shape else {
            unreachable!()
        };
        assert_eq!(spec.parameters["height"], 1.2);
        assert_eq!(spec.position, Point::new(4., 2.));
        assert_eq!(
            objects[0],
            before.elements.iter().find(|e| e.id == id).unwrap()
        );
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project, before);
    }
    #[test]
    fn selected_object_parameters_are_visible_in_model_in_both_languages() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app, id) = setup();
            app.language = language;
            app.host.document.editor.set_selection(vec![id]);
            app.host.document.editor.tool = Tool::Select;
            app.all_stories = true;
            for _ in 0..2 {
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| {
                        CentralPanel::default().show(ui, |ui| {
                            let r = ui.available_rect_before_wrap();
                            assert!(app.gsm_model_parameters(ui, r).is_some());
                        });
                    },
                );
                output.textures_delta.clear();
            }
            assert!(
                ctx.data(|d| d.get_temp::<Rect>(Id::new(("gsm_numeric", "height"))))
                    .is_some()
            );
            assert!(app.gsm_ui.parameters.is_some());
            assert!(app.host.document.editor.undo.is_empty());
            assert!(app.gsm_parameters_preview().is_none());
        }
    }
    #[test]
    fn model_pointer_placement_uses_story_plane_and_does_not_commit_hover() {
        let (ctx, mut app, id) = setup();
        app.view = View::Model;
        app.execute_transfer(false, Some(id));
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        let r = Rect::from_min_max(pos2(8., 8.), pos2(992., 792.));
        let ndc = app
            .camera
            .matrix(r.aspect_ratio().into())
            .project_point3(glam::DVec3::new(6., 3., 0.));
        let point = pos2(
            r.left() + (ndc.x as f32 + 1.) * r.width() / 2.,
            r.top() + (1. - ndc.y as f32) * r.height() / 2.,
        );
        let frame = |app: &mut AtelierApp, events| {
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(ui.ctx());
                    CentralPanel::default().show(ui, |ui| app.model_view(ui));
                },
            );
            out.textures_delta.clear();
        };
        for _ in 0..4 {
            frame(&mut app, vec![Event::PointerMoved(point)]);
        }
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.project, before);
        assert!(app.host.document.editor.undo.is_empty());
        for pressed in [true, false] {
            frame(
                &mut app,
                vec![
                    Event::PointerMoved(point),
                    Event::PointerButton {
                        pos: point,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(app.gsm_ui.active);
        assert_eq!(app.host.document.editor.tool, Tool::Object);
        frame(
            &mut app,
            vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!app.gsm_ui.active);
        assert_eq!(app.host.document.editor.tool, Tool::Select);
        assert_eq!(
            app.host.document.editor.project.elements.len(),
            before.elements.len() + 1
        );
        assert_eq!(app.host.document.editor.undo.len(), 1);
        let Shape::GsmObject { spec } = &app
            .host
            .document
            .editor
            .project
            .elements
            .last()
            .unwrap()
            .shape
        else {
            panic!()
        };
        assert!(spec.position.distance(Point::new(6., 3.)) < 0.05);
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project, before);
    }
}
struct GsmParameterDraft {
    source: Element,
    draft: Element,
    context: crate::application_host::CommandContext,
    error: String,
    preview: Option<Arc<Project>>,
    evaluation: Option<gsm::Evaluation>,
}
impl Drop for GsmUi {
    fn drop(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Release);
        }
        if let Some(job) = &self.cache_restore {
            job.cancelled.store(true, Ordering::Release);
        }
    }
}
impl AtelierApp {
    pub(super) fn gsm_interaction_active(&self) -> bool {
        self.gsm_ui.active || self.gsm_parameter_editing()
    }
    pub(super) fn gsm_parameter_editing(&self) -> bool {
        self.gsm_ui
            .parameters
            .as_ref()
            .is_some_and(|s| s.draft != s.source)
    }
    pub(super) fn gsm_cancel_insertion(&mut self) {
        self.gsm_ui.active = false;
        self.gsm_ui.parameters = None;
    }
    /// Shared presentation adapter for the inspector and selected-object 3D panel.
    pub(super) fn gsm_instance_fields(
        ui: &mut Ui,
        language: UiLanguage,
        d: &mut Instance,
        evaluation: Option<&gsm::Evaluation>,
        library: &crate::surfaces::SurfaceLibrary,
    ) -> bool {
        let parameters = Self::gsm_object_parameter_fields(ui, language, d, evaluation, library);
        Self::gsm_placement_fields(ui, language, d) || parameters
    }
    fn gsm_object_parameter_fields(
        ui: &mut Ui,
        language: UiLanguage,
        d: &mut Instance,
        evaluation: Option<&gsm::Evaluation>,
        library: &crate::surfaces::SurfaceLibrary,
    ) -> bool {
        Self::gsm_object_parameter_group(ui, language, d, evaluation, library, None)
    }
    fn gsm_object_parameter_group(
        ui: &mut Ui,
        language: UiLanguage,
        d: &mut Instance,
        evaluation: Option<&gsm::Evaluation>,
        library: &crate::surfaces::SurfaceLibrary,
        group: Option<usize>,
    ) -> bool {
        // The general element-settings adapter has no placement draft. Cache
        // only parameter metadata by immutable definition identity + inputs;
        // never re-execute scripts on an unchanged repaint.
        let cached = if evaluation.is_none() {
            let id = Id::new(("gsm_parameter_rules", d.bundle.identity()));
            let key = crate::automation_journal::canonical_hash(&(
                &d.parameters,
                &d.material_bindings,
                d.random_seed,
            ))
            .unwrap_or_default();
            let old = ui
                .ctx()
                .data(|data| data.get_temp::<(String, Option<Arc<gsm::Evaluation>>)>(id));
            if old.as_ref().is_some_and(|(k, _)| *k == key) {
                old.and_then(|(_, v)| v)
            } else {
                let value = d
                    .evaluate()
                    .ok()
                    .map(|r| {
                        Arc::new(gsm::Evaluation {
                            effective_parameters: r.effective_parameters,
                            parameter_rules: r.parameter_rules,
                            warnings: r.warnings,
                            ..Default::default()
                        })
                    })
                    .or_else(|| old.and_then(|(_, v)| v));
                ui.ctx()
                    .data_mut(|data| data.insert_temp(id, (key, value.clone())));
                value
            }
        } else {
            None
        };
        let evaluation = evaluation.or(cached.as_deref());
        let zh = language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        let mut changed = false;
        for p in &d.bundle.definition().parameters {
            let name = p.name.to_ascii_lowercase();
            let category = if p.kind == "Material" {
                2
            } else if p.kind == "Length" || p.kind == "Angle" {
                0
            } else if p.value.is_some() {
                1
            } else {
                3
            };
            if group.is_some_and(|g| g != category) {
                continue;
            }
            let rule = evaluation.and_then(|e| e.parameter_rules.get(&name));
            if rule.is_some_and(|r| r.hidden) {
                continue;
            }
            ui.label(format!(
                "{} · {}{}",
                p.description,
                p.name,
                if p.kind == "Length" {
                    " (m)"
                } else if p.kind == "Angle" {
                    " (°)"
                } else {
                    ""
                }
            ));
            if p.kind == "Material" && p.array.is_none() {
                let mut selected = d.material_bindings.get(&name).copied().unwrap_or_default();
                ui.add_enabled_ui(
                    !rule.is_some_and(|r| {
                        r.locked
                            || !r.choices.is_empty()
                            || r.minimum.is_some()
                            || r.maximum.is_some()
                    }),
                    |ui| {
                        let unbound = tr("默认材质未解析", "Default surface unresolved");
                        let response = super::surface_picker_ui::picker_label(
                            ui,
                            language,
                            library,
                            &mut selected,
                            ("gsm_material", d.bundle.identity(), &name),
                            if d.material_bindings.contains_key(&name) {
                                None
                            } else {
                                Some(&unbound)
                            },
                            Some(&tr("恢复默认", "Restore default")),
                        );
                        ui.ctx().data_mut(|data| {
                            data.insert_temp(Id::new(("gsm_material_combo", &name)), response.rect)
                        });
                        if response.changed() {
                            if selected.0 == 0 {
                                d.material_bindings.remove(&name);
                            } else {
                                d.material_bindings.insert(name.clone(), selected);
                            }
                            changed = true;
                        }
                    },
                );
            } else if let Some(default) = p.value {
                let mut value = d
                    .parameters
                    .get(&name)
                    .copied()
                    .or_else(|| evaluation.and_then(|e| e.effective_parameters.get(&name).copied()))
                    .unwrap_or(default);
                let response = ui
                    .add_enabled_ui(!rule.is_some_and(|r| r.locked), |ui| {
                        if let Some(r) = rule.filter(|r| !r.choices.is_empty() && !r.custom) {
                            let label = |index: usize, v: &serde_json::Value| {
                                r.choice_labels
                                    .get(index)
                                    .cloned()
                                    .unwrap_or_else(|| v.to_string())
                            };
                            let text = r
                                .choices
                                .iter()
                                .enumerate()
                                .find(|(_, v)| v.as_f64() == Some(value))
                                .map(|(i, v)| label(i, v))
                                .unwrap_or_else(|| value.to_string());
                            let mut response = ComboBox::from_id_salt(("gsm_enum", &name))
                                .selected_text(text)
                                .show_ui(ui, |ui| {
                                    let mut changed = false;
                                    for (i, v) in r.choices.iter().enumerate() {
                                        if let Some(n) = v.as_f64() {
                                            changed |= ui
                                                .selectable_value(&mut value, n, label(i, v))
                                                .changed();
                                        }
                                    }
                                    changed
                                });
                            if response.inner == Some(true) {
                                response.response.mark_changed();
                            }
                            response.response
                        } else if p.kind == "Boolean" {
                            let mut flag = value != 0.;
                            let response = ui.checkbox(&mut flag, "");
                            if response.changed() {
                                value = if flag { 1. } else { 0. };
                            }
                            response
                        } else {
                            ui.add(
                                egui::DragValue::new(&mut value).speed(if p.kind == "Integer" {
                                    1.
                                } else {
                                    0.01
                                }),
                            )
                        }
                    })
                    .inner;
                if rule.is_some_and(|r| r.locked) {
                    ui.small(tr(
                        "由当前对象选项控制",
                        "Controlled by current object options",
                    ));
                }
                response.widget_info(|| WidgetInfo::labeled(WidgetType::DragValue, true, &p.name));
                ui.ctx().data_mut(|data| {
                    data.insert_temp(Id::new(("gsm_numeric", &p.name)), response.rect)
                });
                if response.changed() {
                    d.parameters.insert(name, value);
                    changed = true;
                }
            } else {
                ui.label(format!(
                    "{} · {} · {}",
                    p.raw_value,
                    p.kind,
                    tr("暂不可编辑", "read only")
                ));
            }
            ui.end_row();
        }
        changed
    }
    fn gsm_placement_fields(ui: &mut Ui, language: UiLanguage, d: &mut Instance) -> bool {
        let zh = language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        let mut changed = false;
        for (label, value) in [
            ("X (m)".to_owned(), &mut d.position.x),
            ("Y (m)".to_owned(), &mut d.position.y),
            (tr("角度 (°)", "Angle (°)"), &mut d.rotation_degrees),
            (
                tr("楼层上高程 (m)", "Elevation above story (m)"),
                &mut d.bottom_offset,
            ),
        ] {
            ui.label(&label);
            let response = ui.add(egui::DragValue::new(value).speed(0.01));
            ui.ctx().data_mut(|data| {
                data.insert_temp(Id::new(("gsm_placement", &label)), response.rect)
            });
            changed |= response.changed();
            ui.end_row();
        }
        changed
    }
    pub(super) fn gsm_parameters_preview(&self) -> Option<Arc<Project>> {
        self.gsm_ui
            .parameters
            .as_ref()
            .and_then(|s| s.preview.clone())
    }
    pub(super) fn gsm_model_parameters(&mut self, ui: &mut Ui, r: Rect) -> Option<Rect> {
        let ids = self.host.document.editor.selection_ids();
        let source = (ids.len() == 1
            && !self.gsm_ui.active
            && self.host.document.editor.tool == Tool::Select)
            .then(|| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == ids[0] && matches!(e.shape, Shape::GsmObject { .. }))
                    .cloned()
            })
            .flatten();
        let Some(source) = source else {
            self.gsm_ui.parameters = None;
            return None;
        };
        if !self
            .model_view_filter(&ids)
            .includes(&self.host.document.editor.project, &source)
        {
            self.gsm_ui.parameters = None;
            return None;
        }
        let context = self.host.context();
        let mut state = self
            .gsm_ui
            .parameters
            .take()
            .filter(|s| s.context == context && s.source == source)
            .unwrap_or_else(|| GsmParameterDraft {
                source: source.clone(),
                draft: source.clone(),
                context,
                error: String::new(),
                preview: None,
                evaluation: if let Shape::GsmObject { spec } = &source.shape {
                    spec.evaluate().ok()
                } else {
                    None
                },
            });
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn } else { en }.to_owned();
        let locked = self.host.document.editor.locked_element(source.id);
        let mut changed = false;
        let mut confirm = false;
        let mut cancel = ui.input(|i| i.key_pressed(Key::Escape));
        let area = Area::new(Id::new("gsm_model_parameters"))
            .order(Order::Foreground)
            .fixed_pos(r.min + vec2(12., 40.))
            .constrain_to(r)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(280.);
                    ui.strong(format!("GSM · {} #{}", source.name, source.id));
                    ui.add_enabled_ui(!locked, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(240.)
                            .show(ui, |ui| {
                                Grid::new("gsm_model_values")
                                    .num_columns(2)
                                    .max_col_width(190.)
                                    .show(ui, |ui| {
                                        if let Shape::GsmObject { spec } = &mut state.draft.shape {
                                            changed = Self::gsm_instance_fields(
                                                ui,
                                                self.language,
                                                spec,
                                                state.evaluation.as_ref(),
                                                &self.host.document.editor.project.surfaces,
                                            );
                                        }
                                    });
                            });
                        ui.horizontal(|ui| {
                            let response = ui.add_enabled(
                                state.error.is_empty() && state.draft != state.source,
                                Button::new(tr("确认修改", "Confirm changes")),
                            );
                            ui.ctx().data_mut(|data| {
                                data.insert_temp(Id::new("gsm_confirm_parameters"), response.rect)
                            });
                            confirm = response.clicked();
                            cancel |= ui.button(tr("取消修改", "Cancel changes")).clicked();
                        });
                    });
                    if state
                        .evaluation
                        .as_ref()
                        .is_some_and(|e| !e.warnings.is_empty())
                    {
                        ui.colored_label(
                            Color32::YELLOW,
                            tr(
                                "部分属性或项目环境尚未适配",
                                "Some attributes or project context remain unbound",
                            ),
                        );
                    }
                    if locked {
                        ui.label(tr("构件已锁定", "Element is locked"));
                    }
                    if !state.error.is_empty() {
                        ui.colored_label(Color32::LIGHT_RED, &state.error);
                    }
                });
            });
        if changed {
            if let Shape::GsmObject { spec } = &state.draft.shape {
                match spec.evaluate() {
                    Ok(evaluation) => {
                        state.evaluation = Some(evaluation);
                        state.error.clear();
                        let mut p = self.host.document.editor.project.clone();
                        p.surfaces = self
                            .host
                            .document
                            .editor
                            .surface_choices
                            .preview_library(&p.surfaces);
                        if let Some(e) = p.elements.iter_mut().find(|e| e.id == source.id) {
                            *e = state.draft.clone();
                        }
                        state.preview = Some(Arc::new(p));
                    }
                    Err(e) => {
                        state.error = e;
                        state.preview = None;
                    }
                }
            }
        }
        if confirm && !locked && state.error.is_empty() {
            match self.host.dispatch(
                context,
                crate::application_host::HostCommand::Apply {
                    request_id: crate::storage::new_document_identity(),
                    commands: vec![crate::command::ModelCommand::UpdateElement {
                        element: state.draft.clone(),
                    }],
                },
            ) {
                Ok(_) => {
                    self.host.document.editor.status = tr(
                        "GSM 参数已更新，二维与三维同步",
                        "GSM parameters updated in 2D and 3D",
                    );
                    return Some(area.response.rect);
                }
                Err(e) => state.error = e,
            }
        }
        if !cancel {
            self.gsm_ui.parameters = Some(state);
        }
        Some(area.response.rect)
    }
    fn gsm_start_load(&mut self, path: PathBuf) {
        let Some(tool) = self.gsm_ui.installations.first() else {
            self.gsm_ui.error = "请先检测 Archicad 图库工具".into();
            return;
        };
        let request = Inspect {
            path,
            converter: tool.converter.clone(),
            converter_sha256: tool.converter_sha256.clone(),
            dependency_roots: tool.shared_dependencies.clone(),
            offset: 0,
            limit: 20,
            include_instance: false,
            refresh: false,
        };
        self.gsm_start_request(request, None);
    }
    fn gsm_start_request(&mut self, request: Inspect, relocate: Option<PathBuf>) {
        if let Some(job) = self.gsm_ui.cache_restore.take() {
            job.cancelled.store(true, Ordering::Release);
        }
        self.gsm_ui.pending_source =
            Some((self.host.context().session, (&request).into(), relocate));
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        std::thread::spawn(move || {
            let _ = tx.send(gsm::catalog::inspect(&request, &flag));
        });
        self.gsm_ui.worker = Some(rx);
        self.gsm_ui.cancel = Some(cancel);
        self.gsm_ui.error.clear();
    }
    fn gsm_evaluate_draft(&mut self) {
        let Some(d) = &self.gsm_ui.draft else {
            return;
        };
        match d.evaluate() {
            Ok(result) => {
                let triangles = result
                    .triangles_m
                    .iter()
                    .map(|tri| tri.map(glam::DVec3::from_array))
                    .collect::<Vec<_>>();
                self.gsm_ui.preview_edges = gsm::instance::feature_edges(&triangles);
                self.gsm_ui.preview_edges.extend(
                    result
                        .model_lines_m
                        .iter()
                        .map(|line| line.map(glam::DVec3::from_array)),
                );
                self.gsm_ui.result = Some(result);
                self.gsm_ui.error.clear();
            }
            Err(error) => self.gsm_ui.error = error,
        }
    }
    pub(super) fn gsm_pick_up(&mut self, id: u64) -> bool {
        let Some(element) = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
        else {
            return false;
        };
        let Shape::GsmObject { spec } = &element.shape else {
            return false;
        };
        let mut draft = (**spec).clone();
        let set = &self.host.document.editor.project.transfer_settings;
        if !set.allows(crate::transfer::GROUP_GEOMETRY) {
            let old = self
                .gsm_ui
                .draft
                .as_ref()
                .filter(|old| old.bundle.identity() == draft.bundle.identity());
            draft.parameters = old.map(|s| s.parameters.clone()).unwrap_or_default();
            draft.rotation_degrees = old.map_or(0., |s| s.rotation_degrees);
            draft.bottom_offset = old.map_or(0., |s| s.bottom_offset);
        }
        if set.allows(crate::transfer::GROUP_MATERIAL_LAYER) {
            self.host.document.editor.material = element.material;
            self.host.document.editor.wall_layer = element.layer;
        }
        self.gsm_ui.draft = Some(draft);
        self.gsm_ui.admitted = true;
        self.gsm_ui.active = true;
        self.gsm_ui.follow_pointer = true;
        self.gsm_ui.session = self.host.context().session;
        self.host
            .object_tool
            .sync_document(self.host.context().session);
        self.host.object_tool.defaults = Some(gsm::tool::Defaults {
            instance: self.gsm_ui.draft.clone().unwrap(),
            story: self.host.document.editor.story,
        });
        self.host.object_tool.generation = self.host.object_tool.generation.wrapping_add(1);
        self.gsm_activate_object_tool();
        self.host.document.editor.status = "已吸取 GSM 参数，点击放置新实例；Esc 取消".into();
        true
    }
    fn gsm_confirm(&mut self) {
        if !self.gsm_ui.error.is_empty() {
            return;
        }
        let Some(instance) = self.gsm_ui.draft.clone() else {
            return;
        };
        if self.gsm_ui.session != self.host.context().session {
            self.gsm_ui.active = false;
            self.gsm_ui.error = "项目已切换，请重新准备插入".into();
            return;
        }
        let editor = &self.host.document.editor;
        let mut element = editor.creation_candidate(
            editor.material,
            editor.wall_layer,
            Shape::GsmObject {
                spec: Box::new(instance.clone()),
            },
        );
        element.id = 0;
        element.name = instance.bundle.definition().name.clone();
        let batch = crate::model_service::BatchChange {
            version: 1,
            creates: vec![crate::model_service::NamedElement {
                name: "gsm_object".into(),
                template: crate::model_service::ElementTemplate {
                    element,
                    host: None,
                },
            }],
            edits: Vec::new(),
        };
        let context = self.host.context();
        let result =
            self.host
                .apply_batch_change(context, &crate::storage::new_document_identity(), &batch);
        match result {
            Ok(receipt) => {
                self.gsm_ui.active = false;
                self.host.document.editor.set_selection(receipt.changed_ids);
                self.gsm_restore_object_defaults();
                self.host.document.editor.status = "GSM 对象已放入项目".into();
            }
            Err(e) => self.gsm_ui.error = e,
        }
    }
    pub(super) fn gsm_start_local_assets(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.gsm_ui.startup_assets = Some(rx);
        std::thread::spawn(move || {
            let cancelled = AtomicBool::new(false);
            let objects = gsm::catalog::restore_installed(&cancelled);
            let surfaces = gsm::surface_catalog::inspect(
                &gsm::surface_catalog::Inspect {
                    action: gsm::surface_catalog::Action::InstalledAll,
                    ..Default::default()
                },
                &cancelled,
            );
            let _ = tx.send(LocalAssets { objects, surfaces });
        });
    }
    fn gsm_poll(&mut self, ctx: &Context) {
        if let Some(worker) = &self.gsm_ui.startup_assets {
            match worker.try_recv() {
                Ok(assets) => {
                    self.gsm_ui.startup_assets = None;
                    match assets.objects {
                        Ok((catalogue, errors)) => {
                            if let Ok(mut shared) = self.host.gsm_catalogue.lock()
                                && shared.is_none()
                                && !catalogue.entries.is_empty()
                            {
                                *shared = Some(Arc::new(catalogue));
                            }
                            if !errors.is_empty() {
                                self.gsm_ui.startup_error = errors.join("\n");
                            }
                        }
                        Err(e) => self.gsm_ui.startup_error = e,
                    }
                    match assets.surfaces {
                        Ok(value) => self.gsm_ui.installed_surfaces = Some(value),
                        Err(e) => self.gsm_ui.startup_error = e,
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100))
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.gsm_ui.startup_assets = None;
                    self.gsm_ui.startup_error = "LOCAL_LIBRARY_STARTUP_INTERRUPTED".into();
                }
            }
        }

        if let Some(job) = &self.gsm_ui.cache_restore {
            match job.receiver.try_recv() {
                Ok(result) => {
                    let job = self.gsm_ui.cache_restore.take().unwrap();
                    if !job.cancelled.load(Ordering::Acquire)
                        && job.session == self.host.context().session
                        && self.gsm_ui.worker.is_none()
                        && self.gsm_ui.catalogue.is_none()
                        && self
                            .host
                            .document
                            .editor
                            .project
                            .gsm_libraries
                            .iter()
                            .any(|s| *s == job.source)
                        && let Ok(Some(catalogue)) = result
                    {
                        let value = Arc::new(catalogue);
                        if let Ok(mut shared) = self.host.gsm_catalogue.lock()
                            && shared.is_none()
                        {
                            *shared = Some(value.clone());
                            if let Some(manager) = &mut self.gsm_ui.manager {
                                manager.accepted_catalogue = Some(value.clone());
                            }
                            self.gsm_ui.catalogue = Some(value);
                            self.gsm_ui.selected = None;
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100))
                }
                Err(mpsc::TryRecvError::Disconnected) => self.gsm_ui.cache_restore = None,
            }
        }
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        self.host
            .object_tool
            .sync_document(self.host.context().session);
        if let Some(rx) = &self.gsm_ui.detection {
            match rx.try_recv() {
                Ok(result) => {
                    match result {
                        Ok(v) => self.gsm_ui.installations = v,
                        Err(e) => self.gsm_ui.error = e,
                    };
                    self.gsm_ui.detection = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                Err(_) => {
                    self.gsm_ui.detection = None;
                    self.gsm_ui.error = "检测任务中断".into();
                }
            }
        }
        if let Some(rx) = &self.gsm_ui.worker {
            match rx.try_recv() {
                Ok(result) => {
                    if self
                        .gsm_ui
                        .cancel
                        .as_ref()
                        .is_some_and(|c| c.load(Ordering::Acquire))
                    {
                        self.gsm_ui.worker = None;
                        self.gsm_ui.cancel = None;
                        self.gsm_ui.pending_source = None;
                        return;
                    }
                    match result {
                        Ok(v) => {
                            if let Some((session, source, relocate)) =
                                self.gsm_ui.pending_source.take()
                            {
                                if session != self.host.context().session {
                                    self.gsm_ui.worker = None;
                                    self.gsm_ui.cancel = None;
                                    self.gsm_ui.error = tr(
                                        "项目已切换，请重新载入图库",
                                        "Project changed; reload the library",
                                    );
                                    return;
                                }
                                let mut sources = self
                                    .gsm_ui
                                    .manager
                                    .as_ref()
                                    .map(|m| m.sources.clone())
                                    .unwrap_or_else(|| {
                                        self.host.document.editor.project.gsm_libraries.clone()
                                    });
                                if let Some(old) = relocate {
                                    sources.retain(|s| s.path != old);
                                }
                                if let Some(old) =
                                    sources.iter_mut().find(|s| s.path == source.path)
                                {
                                    *old = source;
                                } else {
                                    sources.push(source);
                                }
                                // Loading is read-only. Only Library Manager confirmation
                                // may persist its staged registrations.
                                if let Some(manager) = &mut self.gsm_ui.manager {
                                    manager.sources = sources;
                                }
                            }
                            let v = Arc::new(v);
                            if let Ok(mut shared) = self.host.gsm_catalogue.lock() {
                                let merged = gsm::catalog::merge_resident(shared.take(), v.clone());
                                *shared = Some(merged);
                            }
                            self.gsm_ui.catalogue = Some(v);
                            self.gsm_ui.selected = None;
                        }
                        Err(e) => self.gsm_ui.error = e,
                    };
                    self.gsm_ui.worker = None;
                    self.gsm_ui.cancel = None;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
                Err(_) => {
                    self.gsm_ui.worker = None;
                    self.gsm_ui.error = "加载任务中断".into();
                }
            }
        }
        if let Ok(shared) = self.host.gsm_catalogue.lock() {
            if let Some(c) = shared.as_ref() {
                if self
                    .gsm_ui
                    .catalogue
                    .as_ref()
                    .is_none_or(|old| !Arc::ptr_eq(old, c))
                {
                    self.gsm_ui.catalogue = Some(c.clone());
                    self.gsm_ui.selected = None;
                }
            }
        }
    }
    pub(super) fn gsm_library_contents(&mut self, ui: &mut Ui) {
        self.gsm_poll(ui.ctx());
        let zh = self.language == UiLanguage::SimplifiedChinese;
        ui.strong(if zh {
            "对象与图库"
        } else {
            "Objects and libraries"
        });
        if ui
            .button(if zh {
                "对象默认设置…"
            } else {
                "Object Default Settings…"
            })
            .clicked()
        {
            self.gsm_activate_object_tool();
            self.gsm_open_object_settings();
        }
        if ui
            .button(if zh {
                "图库管理器…"
            } else {
                "Library Manager…"
            })
            .clicked()
        {
            self.gsm_open_library_manager();
        }
        ui.small(if zh {
            "从工具箱“对象”放置；双击打开设置。"
        } else {
            "Place with the Object tool; double-click for settings."
        });
        ui.separator();
    }
    /// Consumes placement gestures before the regular selection tool. Only a
    /// confirmed click submits a shared native transaction; preview never writes.
    pub(super) fn gsm_canvas_input(
        &mut self,
        ui: &Ui,
        rect: Rect,
        response: &Response,
        interactive: bool,
    ) -> bool {
        if !self.gsm_ui.active {
            return false;
        }
        if self.gsm_ui.session != self.host.context().session
            || self.host.document.editor.tool != Tool::Object
        {
            self.gsm_ui.active = false;
            return false;
        }
        if ui.input(|i| i.modifiers.shift || i.modifiers.alt) {
            return false;
        }
        if interactive
            && response.hovered()
            && self.gsm_ui.follow_pointer
            && let Some(pos) = response.hover_pos()
        {
            let raw = self.world(rect, pos);
            let (q, _) = self.target(raw, false);
            if let Some(d) = &mut self.gsm_ui.draft {
                d.position = q;
            }
        }
        if interactive
            && response.clicked()
            && !ui.input(|i| i.modifiers.alt || i.key_down(Key::Space))
        {
            self.gsm_confirm();
        }
        true
    }
    pub(super) fn gsm_placing(&self) -> bool {
        self.gsm_ui.active
    }
    pub(super) fn gsm_model_input(
        &mut self,
        ui: &Ui,
        r: Rect,
        response: &Response,
        interactive: bool,
    ) -> bool {
        if !self.gsm_ui.active {
            return false;
        }
        if self.gsm_ui.session != self.host.context().session
            || self.host.document.editor.tool != Tool::Object
        {
            self.gsm_ui.active = false;
            return false;
        }
        if ui.input(|i| i.modifiers.alt || i.modifiers.shift) {
            return false;
        }
        let mut position_valid = !self.gsm_ui.follow_pointer;
        if interactive
            && response.hovered()
            && self.gsm_ui.follow_pointer
            && let Some(pos) = response.hover_pos()
        {
            let z = self
                .host
                .document
                .editor
                .project
                .elevation(self.host.document.editor.story)
                + self.gsm_ui.draft.as_ref().map_or(0., |d| d.bottom_offset);
            if let Some(raw) = Self::screen_to_ground(&self.camera, r, pos, z) {
                let (q, _) = self.target(raw, false);
                if let Some(d) = &mut self.gsm_ui.draft {
                    d.position = q;
                    position_valid = true;
                }
            }
        }
        if interactive
            && position_valid
            && response.clicked_by(PointerButton::Primary)
            && !ui.input(|i| i.key_down(Key::Space))
        {
            self.gsm_confirm();
        }
        true
    }
    pub(super) fn gsm_paint_model_preview(&self, painter: &Painter, r: Rect) {
        if !self.gsm_ui.active {
            return;
        }
        let Some(d) = &self.gsm_ui.draft else {
            return;
        };
        let base = self
            .host
            .document
            .editor
            .project
            .elevation(self.host.document.editor.story);
        let t = d.transform(base);
        let matrix = self.camera.matrix(r.aspect_ratio().into());
        let screen = |p: glam::DVec3| {
            let clip = matrix * t.transform_point3(p).extend(1.);
            if !clip.is_finite() || clip.w <= 0. {
                return None;
            }
            let q = clip.truncate() / clip.w;
            if q.z < 0. || q.z > 1. {
                return None;
            }
            Some(pos2(
                r.left() + (q.x as f32 + 1.) * r.width() / 2.,
                r.top() + (1. - q.y as f32) * r.height() / 2.,
            ))
        };
        let stroke = Stroke::new(
            1.5,
            if self.gsm_ui.error.is_empty() {
                Color32::from_rgb(10, 155, 130)
            } else {
                Color32::LIGHT_RED
            },
        );
        for [a, b] in &self.gsm_ui.preview_edges {
            if let (Some(a), Some(b)) = (screen(*a), screen(*b)) {
                painter.line_segment([a, b], stroke);
            }
        }
    }
    pub(super) fn gsm_paint_preview(&self, painter: &Painter, rect: Rect) {
        if !self.gsm_ui.active {
            return;
        }
        if let (Some(d), Some(result)) = (&self.gsm_ui.draft, &self.gsm_ui.result) {
            if !d.position.finite() || !d.rotation_degrees.is_finite() {
                return;
            }
            let t = d.transform(0.);
            let stroke = Stroke::new(
                1.5,
                if self.gsm_ui.error.is_empty() {
                    Color32::from_rgb(10, 155, 130)
                } else {
                    Color32::LIGHT_RED
                },
            );
            for [a, b] in &result.plan_lines_m {
                let screen = |p: [f64; 2]| {
                    let p = t.transform_point3(glam::DVec3::new(p[0], p[1], 0.));
                    self.screen(rect, Point::new(p.x, p.y))
                };
                painter.line_segment([screen(*a), screen(*b)], stroke);
            }
        }
    }
}

include!("object_library_ui.rs");

include!("object_preview_ui.rs");
