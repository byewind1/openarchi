//! Project surface attribute dialog: one list, name/colour/transparency and a
//! texture placeholder. OK commits one reversible `SetSurfaces` change.
use super::*;
use crate::surfaces::{SurfaceId, SurfaceLibrary};

pub struct SurfaceAttributesState {
    pub draft: SurfaceLibrary,
    pub selected: Option<SurfaceId>,
    pub error: String,
    texture_preview: Option<(String, Result<egui::TextureHandle, String>)>,
    import_cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    import_request: Option<crate::gsm::surface_catalog::Inspect>,
    import_result: Option<crate::gsm::surface_catalog::ResultSet>,
    import_worker:
        Option<std::sync::mpsc::Receiver<Result<crate::gsm::surface_catalog::ResultSet, String>>>,
}

impl SurfaceAttributesState {
    #[cfg(test)]
    pub(super) fn isolate_project_palette(&mut self) {
        self.import_cancel
            .store(true, std::sync::atomic::Ordering::Release);
        self.import_worker = None;
        self.import_request = None;
        self.import_result = None;
    }

    fn new(library: &SurfaceLibrary) -> Self {
        Self {
            draft: library.clone(),
            selected: library.surfaces.first().map(|surface| surface.id),
            error: String::new(),
            texture_preview: None,
            import_cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            import_request: Some(crate::gsm::surface_catalog::Inspect {
                action: crate::gsm::surface_catalog::Action::InstalledAll,
                ..Default::default()
            }),
            import_result: None,
            import_worker: None,
        }
    }
}

impl Drop for SurfaceAttributesState {
    fn drop(&mut self) {
        self.import_cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SurfaceDialogOutcome {
    None,
    Ok,
    Cancel,
}

fn surface_in_use(project: &crate::model::Project, id: SurfaceId) -> bool {
    use crate::zones::surfaces::ZoneSurface;
    // The custom value remains authored even while element attributes are used
    // or cutaway is disabled, so deleting it would leave a dangling reference.
    project.plan_options.cutaway.attributes.surface == id || project.elements.iter().any(|element| {
        element.material == id
            || element.wall_settings.as_ref().is_some_and(|settings| {
                [&settings.model.left_surface, &settings.model.right_surface, &settings.model.end_surface]
                    .iter()
                    .any(|reference| reference.id() == Some(id))
            })
            || matches!(&element.shape, crate::model::Shape::GsmObject { spec } if spec.material_bindings.values().any(|v|*v==id))
            || matches!(&element.shape, crate::model::Shape::Zone { spec } if matches!(spec.surface, ZoneSurface::Surface { id: other } if other == id))
            || element.slab_contour.as_ref().is_some_and(|contour| {
                contour
                    .edge_settings
                    .iter()
                    .any(|edge| edge.surface == Some(id))
            })
    })
}

impl AtelierApp {
    pub(crate) fn open_surface_attributes(&mut self) {
        self.surface_attributes = Some(SurfaceAttributesState::new(
            &self.host.document.editor.project.surfaces,
        ));
        if let Some(state) = &mut self.surface_attributes {
            state.import_result = self.gsm_ui.installed_surfaces.clone();
            Self::surface_start_import(state);
        }
        self.host.document.editor.status = self.language.translate("Surfaces").into();
    }

    pub(crate) fn surface_attributes_dialog(&mut self, ctx: &Context) {
        let Some(mut state) = self.surface_attributes.take() else {
            return;
        };
        let language = self.language;
        let project = self.host.document.editor.project.clone();
        let mut outcome = SurfaceDialogOutcome::None;
        let modal = Modal::new(Id::new("surface_attributes_dialog")).show(ctx, |ui| {
            ui.set_min_width(720.);
            ui.set_max_width(720.);
            ui.heading(language.translate("Surfaces"));
            ScrollArea::vertical()
                .id_salt("surface_dialog_content")
                .max_height((ctx.content_rect().height() - 150.).max(120.))
                .show(ui, |ui| {
                    ui.label(
                RichText::new(language.translate(
                    "One project table used by elements, wall faces, spaces and slab edges.",
                ))
                .color(Color32::from_rgb(150, 158, 162)),
            );
                    Self::surface_import_panel(ui, &mut state, language);
                    ui.separator();
                    ui.allocate_ui(
                        vec2(
                            706.,
                            if state
                                .import_result
                                .as_ref()
                                .is_some_and(|r| !r.members.is_empty())
                            {
                                260.
                            } else {
                                360.
                            },
                        ),
                        |ui| {
                            let full = ui.available_rect_before_wrap();
                            let left = Rect::from_min_size(full.min, vec2(268., full.height()));
                            let right = Rect::from_min_size(
                                full.min + vec2(278., 0.),
                                vec2(full.width() - 278., full.height()),
                            );
                            ui.painter().vline(
                                left.right() + 5.,
                                full.y_range(),
                                Stroke::new(
                                    1.,
                                    ui.visuals().widgets.noninteractive.bg_stroke.color,
                                ),
                            );
                            ui.scope_builder(
                                UiBuilder::new()
                                    .max_rect(left)
                                    .layout(Layout::top_down(Align::LEFT)),
                                |ui| Self::surface_list_panel(ui, &mut state, language),
                            );
                            ui.scope_builder(
                                UiBuilder::new()
                                    .max_rect(right)
                                    .layout(Layout::top_down(Align::LEFT)),
                                |ui| Self::surface_detail_panel(ui, &mut state, language, &project),
                            );
                        },
                    );
                });
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                outcome = SurfaceDialogOutcome::Cancel;
            }
            Self::surface_dialog_footer(ui, &mut state, language, &mut outcome);
        });
        match outcome {
            SurfaceDialogOutcome::Ok => {
                let library = state.draft.clone();
                match self.host.document.editor.set_surface_library(library) {
                    Ok(()) => {
                        self.host.document.editor.status = format!(
                            "{} {}",
                            language.translate("Surfaces"),
                            language.translate("updated")
                        );
                    }
                    Err(error) => {
                        state.error = error;
                        self.surface_attributes = Some(state);
                        return;
                    }
                }
            }
            SurfaceDialogOutcome::Cancel => {
                self.host.document.editor.status = format!(
                    "{} {}",
                    language.translate("Surfaces"),
                    language.translate("cancelled")
                );
            }
            SurfaceDialogOutcome::None => {
                self.surface_attributes = Some(state);
            }
        }
        if modal.should_close() && outcome == SurfaceDialogOutcome::None {
            self.surface_attributes = None;
        }
    }

    fn surface_import_panel(ui: &mut Ui, state: &mut SurfaceAttributesState, language: UiLanguage) {
        let zh = language == UiLanguage::SimplifiedChinese;
        let tr = |cn: &str, en: &str| if zh { cn.to_owned() } else { en.to_owned() };
        if let Some(worker) = &state.import_worker {
            match worker.try_recv() {
                Ok(result) => {
                    state.import_worker = None;
                    match result {
                        Ok(result) => {
                            if let Some(id) = &result.installed_id {
                                if let Some(p) = &mut state.import_request {
                                    p.action = crate::gsm::surface_catalog::Action::Installed {
                                        id: id.clone(),
                                    };
                                }
                            }
                            if let Some(candidate) = &result.selected {
                                match candidate.add_to(&mut state.draft) {
                                    Ok(id) => state.selected = Some(id),
                                    Err(e) => state.error = e,
                                }
                            }
                            state.import_result = Some(result);
                        }
                        Err(e) => state.error = e,
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    state.import_worker = None;
                    state.error = tr(
                        "材质导入意外中断，请重试；已有材质保留。",
                        "Surface import interrupted; existing surfaces retained.",
                    );
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ui
                    .ctx()
                    .request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        ui.horizontal(|ui| {
            let choose=ui.add_enabled(state.import_worker.is_none(),Button::new(tr("导入 Archicad 表面…", "Import Archicad surfaces…"))).clicked();
            let update=ui.add_enabled(state.import_worker.is_none(),Button::new(tr("从源更新…", "Update from source…"))).clicked();
            if choose || update {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Surface Catalog", &["libpack", "lcf", "gsm"])
                    .pick_file()
                {
                    let installations = crate::gsm::catalog::detect();
                    match installations.and_then(|v| {
                        v.into_iter()
                            .next()
                            .ok_or("SURFACE_CONVERTER_NOT_FOUND".into())
                    }) {
                        Ok(i) => {
                            let member = path
                                .extension()
                                .is_some_and(|x| x.eq_ignore_ascii_case("gsm"))
                                .then(|| path.file_name().unwrap().into());
                            state.import_request = Some(crate::gsm::surface_catalog::Inspect {
                                action: if update {crate::gsm::surface_catalog::Action::Update} else {crate::gsm::surface_catalog::Action::Install},
                                path,
                                converter: i.converter,
                                converter_sha256: i.converter_sha256,
                                query: String::new(),
                                member,
                                offset: 0,
                                limit: 40,
                            });
                            Self::surface_start_import(state);
                        }
                        Err(e) => state.error = e,
                    }
                }
            }
            if state.import_worker.is_some() {
                ui.spinner();
                ui.label(tr(
                    "首次整库导入可能需几分钟；完成后长期复用，取消可中止",
                    "First import may take minutes; reused permanently afterwards. Cancel stops import.",
                ));
            }
        });
        let mut read = false;
        if let Some(request) = &mut state.import_request
            && !matches!(
                request.action,
                crate::gsm::surface_catalog::Action::ListInstalled
            )
        {
            ui.horizontal(|ui| {
                ui.label(tr("搜索表面", "Search surfaces"));
                ui.text_edit_singleline(&mut request.query);
                if ui
                    .add_enabled(
                        state.import_worker.is_none(),
                        Button::new(tr("搜索", "Search")),
                    )
                    .clicked()
                {
                    request.offset = 0;
                    request.member = None;
                    read = true;
                }
            });
        }
        if let Some(result) = &state.import_result {
            if matches!(
                state.import_request.as_ref().map(|p| &p.action),
                Some(crate::gsm::surface_catalog::Action::ListInstalled)
            ) {
                for library in &result.libraries {
                    if ui
                        .add_enabled(
                            state.import_worker.is_none(),
                            Button::new(format!(
                                "{} — {} {} / {} {}",
                                library.name,
                                library.available,
                                tr("可用", "available"),
                                library.failed,
                                tr("其他或未支持条目", "other/unsupported entries")
                            )),
                        )
                        .clicked()
                    {
                        state.import_request = Some(crate::gsm::surface_catalog::Inspect {
                            action: crate::gsm::surface_catalog::Action::Installed {
                                id: library.id.clone(),
                            },
                            ..Default::default()
                        });
                        read = true;
                    }
                }
            } else if let Some(library) = result.libraries.first() {
                ui.small(format!(
                    "{} · {} {} / {} {}",
                    library.name,
                    library.available,
                    tr("可用", "available"),
                    library.failed,
                    tr("其他或未支持条目", "other/unsupported entries")
                ));
            }
            if let Some(e) = &result.member_error {
                ui.colored_label(Color32::from_rgb(224, 125, 105), e);
            }
            if let Some(candidate) = &result.selected {
                ui.label(&candidate.name);
                ui.small(tr("基本颜色与可用图片；纹理使用 OA 箱式投影，非完整 GDL UV／Cineware 效果。确认后才写入项目。","Basic color and available image; OA box projection, not full GDL UV/Cineware. OK commits to project."));
                ui.collapsing(tr("转换限制", "Conversion limitations"), |ui| {
                    for warning in &candidate.imported.limitations {
                        ui.small(warning);
                    }
                });
            }
            ScrollArea::vertical()
                .max_height(110.)
                .id_salt("surface_catalog_members")
                .show(ui, |ui| {
                    for member in &result.members {
                        if ui
                            .add_enabled(
                                state.import_worker.is_none(),
                                Button::new(
                                    member.file_stem().unwrap_or_default().to_string_lossy(),
                                ),
                            )
                            .on_hover_text(member.display().to_string())
                            .clicked()
                        {
                            if let Some(p) = &mut state.import_request {
                                p.member = Some(member.clone());
                                read = true;
                            }
                        }
                    }
                });
            ui.horizontal(|ui| {
                ui.label(format!("{} {}", result.total, tr("个条目", "entries")));
                if let Some(next) = result.next_offset {
                    if ui
                        .add_enabled(
                            state.import_worker.is_none(),
                            Button::new(tr("下一页", "Next")),
                        )
                        .clicked()
                    {
                        if let Some(p) = &mut state.import_request {
                            p.offset = next;
                            p.member = None;
                            read = true;
                        }
                    }
                }
            });
        }
        if read {
            Self::surface_start_import(state);
        }
    }
    fn surface_start_import(state: &mut SurfaceAttributesState) {
        let Some(request) = state.import_request.clone() else {
            return;
        };
        if state.import_worker.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        state.import_worker = Some(rx);
        state.import_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled = state.import_cancel.clone();
        std::thread::spawn(move || {
            let result = crate::gsm::surface_catalog::inspect(&request, &cancelled);
            let _ = tx.send(result);
        });
    }

    fn surface_list_panel(ui: &mut Ui, state: &mut SurfaceAttributesState, language: UiLanguage) {
        ui.vertical(|ui| {
            ui.set_width(268.);
            ui.label(RichText::new(language.translate("Surface")).strong());
            ui.add_space(4.);
            let ids: Vec<SurfaceId> = state.draft.surfaces.iter().map(|s| s.id).collect();
            ScrollArea::vertical()
                .id_salt("surface_attribute_list")
                .auto_shrink([false, false])
                .max_height(330.)
                .show(ui, |ui| {
                    for id in ids {
                        let Some(surface) = state.draft.surface(id) else {
                            continue;
                        };
                        let color =
                            Color32::from_rgb(surface.color[0], surface.color[1], surface.color[2]);
                        let selected = state.selected == Some(id);
                        let response = ui
                            .horizontal(|ui| {
                                let (rect, _) =
                                    ui.allocate_exact_size(vec2(15., 15.), Sense::hover());
                                ui.painter().rect_filled(rect, 2., color);
                                ui.selectable_label(selected, language.translate(&surface.name))
                            })
                            .inner;
                        if response.clicked() {
                            state.selected = Some(id);
                        }
                    }
                });
        });
    }

    fn surface_detail_panel(
        ui: &mut Ui,
        state: &mut SurfaceAttributesState,
        language: UiLanguage,
        project: &crate::model::Project,
    ) {
        ui.vertical(|ui| {
            ui.set_width(420.);
            let Some(id) = state.selected else {
                ui.label(language.translate("Select a surface"));
                return;
            };
            let Some(mut surface) = state.draft.surface(id).cloned() else {
                ui.label(language.translate("Select a surface"));
                return;
            };
            ui.add_space(4.);
            ui.horizontal(|ui| {
                ui.label(language.translate("Name"));
                ui.add_sized([260., 24.], TextEdit::singleline(&mut surface.name));
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.label(language.translate("Color"));
                ui.color_edit_button_srgb(&mut surface.color);
                ui.label(format!(
                    "#{:02X}{:02X}{:02X}",
                    surface.color[0], surface.color[1], surface.color[2]
                ));
            });
            ui.add_space(6.);
            ui.horizontal(|ui| {
                ui.label(language.translate("Transparency"));
                ui.add(Slider::new(&mut surface.transparency, 0..=100));
                ui.label("%");
            });
            ui.add_space(6.);
            if surface.imported.is_none() {
                ui.label(language.translate("Texture (placeholder)"));
                let mut texture = surface.texture.clone().unwrap_or_default();
                if ui
                    .add_sized([360., 24.], TextEdit::singleline(&mut texture))
                    .changed()
                {
                    let trimmed = texture.trim();
                    surface.texture = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                }
                ui.label(
                    RichText::new(language.translate(
                        "Texture names are stored only and do not affect rendering yet.",
                    ))
                    .color(Color32::from_rgb(150, 158, 162)),
                );
            } else if let Some(imported) = &surface.imported {
                if let Some(t) = &imported.texture {
                    let key = format!("{}:{}", imported.member_sha256, t.sha256);
                    if state
                        .texture_preview
                        .as_ref()
                        .is_none_or(|(k, _)| *k != key)
                    {
                        let result = (|| {
                            let bytes = crate::gsm::surface_catalog::hex_decode(&t.png_hex)?;
                            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                                .with_guessed_format()
                                .map_err(|e| e.to_string())?;
                            let mut limits = image::Limits::default();
                            limits.max_image_width = Some(512);
                            limits.max_image_height = Some(512);
                            limits.max_alloc = Some(4 * 1024 * 1024);
                            reader.limits(limits);
                            let rgba = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
                            let image = egui::ColorImage::from_rgba_unmultiplied(
                                [rgba.width() as usize, rgba.height() as usize],
                                rgba.as_raw(),
                            );
                            Ok(ui
                                .ctx()
                                .load_texture(&key, image, egui::TextureOptions::LINEAR))
                        })();
                        state.texture_preview = Some((key, result));
                    }
                    if let Some((_, result)) = &state.texture_preview {
                        match result {
                            Ok(handle) => {
                                ui.add(egui::Image::new((handle.id(), vec2(120., 80.))));
                            }
                            Err(e) => {
                                ui.colored_label(Color32::from_rgb(224, 125, 105), e);
                            }
                        }
                    }
                    ui.label(if language == UiLanguage::SimplifiedChinese {
                        format!("已嵌入贴图 · {} × {} mm", t.size_mm[0], t.size_mm[1])
                    } else {
                        format!("Embedded texture · {} × {} mm", t.size_mm[0], t.size_mm[1])
                    });
                }
                ui.small(if language == UiLanguage::SimplifiedChinese {
                    "来自 OA 本机库；保存后随项目保留。"
                } else {
                    "From OA local library; embedded when saved."
                });
            }
            ui.add_space(10.);
            ui.horizontal(|ui| {
                if ui.button(language.translate("New surface")).clicked() {
                    let id = state.draft.add(
                        language.translate("New surface").to_owned(),
                        [200, 200, 200],
                        0,
                    );
                    state.selected = Some(id);
                    return;
                }
                if ui.button(language.translate("Duplicate")).clicked() {
                    if let Some(copy) = state.draft.duplicate(id) {
                        state.selected = Some(copy);
                    }
                    return;
                }
                if ui.button(language.translate("Delete")).clicked() {
                    if surface_in_use(project, id) {
                        state.error = language
                            .translate("Surface is used by elements or 3D Cutaway")
                            .to_owned();
                    } else if let Err(error) = state.draft.remove(id) {
                        state.error = language.translate(&error).to_owned();
                    } else {
                        state.selected = state.draft.surfaces.first().map(|s| s.id);
                    }
                    return;
                }
            });
            ui.add_space(8.);
            if !state.error.is_empty() {
                ui.colored_label(Color32::from_rgb(224, 125, 105), &state.error);
            }
            if state.draft.surface(id) != Some(&surface) {
                if let Some(target) = state.draft.surface_mut(id) {
                    *target = surface;
                }
            }
        });
    }

    fn surface_dialog_footer(
        ui: &mut Ui,
        state: &mut SurfaceAttributesState,
        language: UiLanguage,
        outcome: &mut SurfaceDialogOutcome,
    ) {
        ui.add_space(8.);
        ui.separator();
        if !state.error.is_empty() {
            ui.colored_label(Color32::from_rgb(224, 125, 105), &state.error);
        }
        ui.horizontal(|ui| {
            ui.set_width(716.);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let ok = ui.add_sized(
                    [94., 30.],
                    Button::new(language.translate("OK")).fill(Color32::from_rgb(74, 160, 211)),
                );
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(Id::new("surface_attributes_ok"), ok.rect));
                if ok.clicked() {
                    *outcome = SurfaceDialogOutcome::Ok;
                }
                if ui.button(language.translate("Cancel")).clicked() {
                    *outcome = SurfaceDialogOutcome::Cancel;
                }
            });
        });
    }
}

#[cfg(test)]
mod cutaway_surface_reference_tests {
    use super::*;
    #[test]
    fn surface_import_content_keeps_confirmation_reachable_and_cancel_preserves_project() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let ctx = Context::default();
            AtelierApp::style(&ctx);
            let mut app = AtelierApp::from_renderer(None, "Surface import dialog".into());
            app.language = language;
            app.recovery_slot = None;
            app.host.document.editor = Editor::new(Project::default());
            let before = app.host.document.editor.project.clone();
            let mut state = SurfaceAttributesState::new(&before.surfaces);
            state.import_request = Some(crate::gsm::surface_catalog::Inspect {
                action: crate::gsm::surface_catalog::Action::Installed { id: "1".repeat(64) },
                ..Default::default()
            });
            state.import_result = Some(crate::gsm::surface_catalog::ResultSet {
                members: (0..40)
                    .map(|n| format!("Surface Catalog/a long category/material {n}.gsm").into())
                    .collect(),
                total: 851,
                next_offset: Some(40),
                selected: None,
                source_sha256: "2".repeat(64),
                cache_reused: true,
                installed_id: Some("1".repeat(64)),
                libraries: Vec::new(),
                member_error: Some("SURFACE_TEXTURE_MISSING_OR_AMBIGUOUS".into()),
            });
            state
                .draft
                .add("Unconfirmed imported material".into(), [10, 20, 30], 0);
            app.surface_attributes = Some(state);
            let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            for _ in 0..3 {
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(viewport),
                        focused: true,
                        ..Default::default()
                    },
                    |ui| app.surface_attributes_dialog(ui.ctx()),
                );
                output.textures_delta.clear();
            }
            let ok = ctx
                .data(|data| data.get_temp::<Rect>(Id::new("surface_attributes_ok")))
                .unwrap();
            assert!(viewport.contains_rect(ok), "{language:?}: {ok:?}");
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    focused: true,
                    events: vec![Event::Key {
                        key: Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                },
                |ui| app.surface_attributes_dialog(ui.ctx()),
            );
            output.textures_delta.clear();
            assert!(app.surface_attributes.is_none());
            assert_eq!(app.host.document.editor.project, before);
            assert!(app.host.document.editor.undo.is_empty());
        }
    }
    #[test]
    fn cutaway_custom_value_is_in_use_while_disabled_and_inherited() {
        let mut project = crate::model::Project::default();
        let id = project.surfaces.add("Cut surface".into(), [22, 44, 66], 0);
        assert!(!surface_in_use(&project, id));
        project.plan_options.cutaway.attributes.surface = id;
        assert!(!project.plan_options.cutaway.enabled);
        assert!(
            project
                .plan_options
                .cutaway
                .attributes
                .use_element_attributes
        );
        assert!(surface_in_use(&project, id));
    }
}
