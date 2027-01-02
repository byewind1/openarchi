//! One selector for all project surface consumers. IO is bounded background
//! work; the UI only stages an immutable resource choice in its document session.
use super::*;
use crate::{
    surface_selection::Choices,
    surfaces::{Surface, SurfaceId, SurfaceLibrary},
};
use std::sync::{Arc, Mutex, mpsc};
#[derive(Clone)]
struct Scope {
    key: String,
    choices: Choices,
}
#[derive(Default)]
struct Picker {
    query: String,
    query_changed: Option<std::time::Instant>,
    project_only: bool,
    offset: usize,
    next: Option<usize>,
    rows: Vec<crate::gsm::surface_catalog::Candidate>,
    error: String,
    worker: Option<mpsc::Receiver<Result<Page, String>>>,
    cancel: Option<Arc<std::sync::atomic::AtomicBool>>,
}
struct Page {
    rows: Vec<crate::gsm::surface_catalog::Candidate>,
    next: Option<usize>,
}
#[cfg(test)]
thread_local! {
    static TEST_EMPTY_INSTALLED_PAGE: std::cell::Cell<bool> =
        const { std::cell::Cell::new(false) };
}
impl Drop for Picker {
    fn drop(&mut self) {
        if let Some(c) = &self.cancel {
            c.store(true, std::sync::atomic::Ordering::Release)
        }
    }
}
impl Picker {
    fn load(&mut self, ctx: &Context) {
        if let Some(c) = &self.cancel {
            c.store(true, std::sync::atomic::Ordering::Release)
        }
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.cancel = Some(stop.clone());
        #[cfg(test)]
        if TEST_EMPTY_INSTALLED_PAGE.with(|flag| flag.replace(false)) {
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(Ok(Page {
                rows: Vec::new(),
                next: None,
            }));
            self.worker = Some(rx);
            self.error.clear();
            return;
        }
        let query = self.query.clone();
        let offset = self.offset;
        let ctx = ctx.clone();
        let (tx, rx) = mpsc::channel();
        self.worker = Some(rx);
        self.error.clear();
        std::thread::spawn(move || {
            let result = (|| {
                let mut request = crate::gsm::surface_catalog::Inspect {
                    action: crate::gsm::surface_catalog::Action::InstalledAll,
                    query,
                    offset,
                    limit: 24,
                    ..Default::default()
                };
                let page = crate::gsm::surface_catalog::inspect(&request, &stop)?;
                let mut rows = Vec::new();
                for member in page.members {
                    if stop.load(std::sync::atomic::Ordering::Acquire) {
                        return Err("GSM_CANCELLED".into());
                    }
                    request.member = Some(member);
                    let r = crate::gsm::surface_catalog::inspect(&request, &stop)?;
                    if let Some(c) = r.selected {
                        rows.push(c)
                    }
                }
                Ok(Page {
                    rows,
                    next: page.next_offset,
                })
            })();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}
pub(super) fn bind(ctx: &Context, editor: &crate::editor::Editor, object_generation: u64) {
    let key = format!(
        "{}:{}:{:?}:{}",
        editor.document_session(),
        editor.revision,
        editor.selection_ids(),
        object_generation
    );
    ctx.data_mut(|d| {
        d.insert_temp(
            Id::new("surface_choice_scope"),
            Scope {
                key,
                choices: editor.surface_choices.clone(),
            },
        )
    });
}
pub(super) fn choices(ctx: &Context) -> Option<Choices> {
    ctx.data(|d| d.get_temp::<Scope>(Id::new("surface_choice_scope")))
        .map(|s| s.choices)
}
pub(super) fn surface(ctx: &Context, library: &SurfaceLibrary, id: SurfaceId) -> Option<Surface> {
    library
        .surface(id)
        .cloned()
        .or_else(|| choices(ctx)?.display_surface(id, library))
}
pub(super) fn swatch(ui: &mut Ui, s: &Surface, size: Vec2) {
    let texture = s.imported.as_ref().and_then(|i| i.texture.as_ref());
    if let Some(t) = texture {
        let id = Id::new(("surface_swatch", &t.sha256));
        let cached = ui
            .ctx()
            .data(|d| d.get_temp::<Option<egui::TextureHandle>>(id));
        let handle = cached.unwrap_or_else(|| {
            let handle = (|| {
                let bytes = crate::gsm::surface_catalog::hex_decode(&t.png_hex).ok()?;
                let rgba = image::load_from_memory(&bytes)
                    .ok()?
                    .thumbnail(64, 64)
                    .into_rgba8();
                Some(ui.ctx().load_texture(
                    format!("surface-{}", t.sha256),
                    egui::ColorImage::from_rgba_unmultiplied(
                        [rgba.width() as usize, rgba.height() as usize],
                        rgba.as_raw(),
                    ),
                    egui::TextureOptions::LINEAR,
                ))
            })();
            ui.ctx().data_mut(|d| d.insert_temp(id, handle.clone()));
            handle
        });
        if let Some(handle) = handle {
            ui.add(egui::Image::new((handle.id(), size)));
            return;
        }
    }
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        3.,
        Color32::from_rgb(s.color[0], s.color[1], s.color[2]),
    );
}
pub(super) fn picker(
    ui: &mut Ui,
    language: UiLanguage,
    library: &SurfaceLibrary,
    value: &mut SurfaceId,
    salt: impl std::hash::Hash + std::fmt::Debug,
) -> Response {
    picker_label(ui, language, library, value, salt, None, None)
}
pub(super) fn picker_label(
    ui: &mut Ui,
    language: UiLanguage,
    library: &SurfaceLibrary,
    value: &mut SurfaceId,
    salt: impl std::hash::Hash + std::fmt::Debug,
    override_label: Option<&str>,
    inherit_label: Option<&str>,
) -> Response {
    let zh = language == UiLanguage::SimplifiedChinese;
    let tr = |a: &str, b: &str| if zh { a.to_owned() } else { b.to_owned() };
    let scope = ui
        .ctx()
        .data(|d| d.get_temp::<Scope>(Id::new("surface_choice_scope")));
    let current = surface(ui.ctx(), library, *value);
    let label = current
        .as_ref()
        .map(|s| language.translate(&s.name).to_owned())
        .unwrap_or_else(|| tr("选择材质", "Choose surface"));
    let id = ui.make_persistent_id(("surface_picker", salt, scope.as_ref().map(|s| &s.key)));
    let popup_id = id.with("popup");
    let state = ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_insert_with::<Arc<Mutex<Picker>>>(id, Default::default)
            .clone()
    });
    let open_key = Id::new("surface_picker_open_popup");
    let mut open = ui.ctx().data(|d| d.get_temp::<Id>(open_key)) == Some(popup_id)
        && egui::Popup::is_id_open(ui.ctx(), popup_id);
    if ui.ctx().data(|d| d.get_temp::<Id>(open_key)) == Some(popup_id) && !open {
        // Another surface closed popups (Popup::close_all) this frame.
        ui.ctx().data_mut(|d| d.remove::<Id>(open_key));
    }
    let mut response = ui.add(
        Button::new(format!("■ {}", override_label.unwrap_or(&label)))
            .truncate()
            .min_size(vec2(150., ui.spacing().interact_size.y)),
    );
    if response.clicked() {
        if open {
            ui.ctx().data_mut(|d| d.remove::<Id>(open_key));
            egui::Popup::close_id(ui.ctx(), popup_id);
            open = false;
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(open_key, popup_id));
            egui::Popup::open_id(ui.ctx(), popup_id);
            open = true;
        }
    }
    let mut changed = false;
    if open {
        // Keep egui's popup registry in sync so other panels know a popup is open.
        egui::Popup::open_id(ui.ctx(), popup_id);
        // Measure content against the 360 px cap on every frame instead of
        // inheriting the popup's first-frame size: async surface rows and the
        // project tab can grow or shrink the list after the popup has opened.
        let anchor = response.rect.left_bottom() + vec2(0., 6.);
        let area = egui::Area::new(popup_id)
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain(true)
            .sense(egui::Sense::click())
            .default_size(vec2(330., 400.));
        let area_response = area.show(ui.ctx(), |ui| {
            ui.set_width(330.);
            ui.set_max_height(400.);
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(330.);
                egui::ScrollArea::vertical()
                    .id_salt(("surface_picker_scroll", id))
                    .max_height(360.0)
                    .show(ui, |ui| {
                        if let Some(label) = inherit_label
                            && ui.selectable_label(value.0 == 0, label).clicked()
                        {
                            *value = SurfaceId(0);
                            changed = true;
                        }
                        let Ok(mut state) = state.lock() else { return };
                        let mut search = false;
                        ui.horizontal(|ui| {
                            let r = ui.add(
                                TextEdit::singleline(&mut state.query)
                                    .hint_text(tr("搜索材质…", "Search surfaces…"))
                                    .desired_width(220.),
                            );
                            if r.changed() {
                                state.query_changed = Some(std::time::Instant::now());
                            }
                            search = ui.button(tr("搜索", "Search")).clicked()
                                || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                        });
                        ui.horizontal(|ui| {
                            search |= ui
                                .selectable_value(
                                    &mut state.project_only,
                                    false,
                                    tr("全部已安装", "All installed"),
                                )
                                .changed();
                            let tab = ui.selectable_value(
                                &mut state.project_only,
                                true,
                                tr("本项目", "This project"),
                            );
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("surface_project_tab"), tab.rect)
                            });
                            search |= tab.changed();
                        });
                        if let Some(worker) = &state.worker {
                            match worker.try_recv() {
                                Ok(result) => {
                                    state.worker = None;
                                    match result {
                                        Ok(p) => {
                                            state.rows = p.rows;
                                            state.next = p.next
                                        }
                                        Err(e) => state.error = e,
                                    }
                                }
                                Err(mpsc::TryRecvError::Disconnected) => {
                                    state.worker = None;
                                    state.error = "SURFACE_WORKER_STOPPED".into()
                                }
                                _ => {}
                            }
                        }
                        if let Some(at) = state.query_changed {
                            if at.elapsed() >= std::time::Duration::from_millis(250) {
                                search = true;
                                state.query_changed = None;
                            } else {
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_millis(250));
                            }
                        }
                        if search {
                            state.offset = 0;
                            state.rows.clear();
                            state.next = None;
                            if !state.project_only {
                                state.load(ui.ctx())
                            }
                        }
                        if !state.project_only
                            && state.worker.is_none()
                            && state.rows.is_empty()
                            && state.error.is_empty()
                            && state.cancel.is_none()
                        {
                            state.load(ui.ctx())
                        }
                        {
                            let query = state.query.to_lowercase();
                            let mut project_rows = |ui: &mut Ui| {
                                for s in library
                                    .surfaces
                                    .iter()
                                    .filter(|s| s.name.to_lowercase().contains(&query))
                                {
                                    ui.horizontal(|ui| {
                                        swatch(ui, s, vec2(30., 24.));
                                        let row = ui.selectable_label(
                                            *value == s.id,
                                            language.translate(&s.name),
                                        );
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(
                                                Id::new(("surface_choice", s.id.0)),
                                                row.rect,
                                            )
                                        });
                                        if row.clicked() {
                                            *value = s.id;
                                            changed = true;
                                        }
                                    });
                                }
                            };
                            if state.project_only || !query.is_empty() {
                                project_rows(ui);
                            } else {
                                ui.collapsing(tr("本项目材质", "Project surfaces"), |ui| {
                                    project_rows(ui)
                                });
                            }
                            if !state.project_only {
                                ui.separator();
                                for c in &state.rows {
                                    let s = Surface {
                                        id: SurfaceId(0),
                                        name: c.name.clone(),
                                        color: c.color,
                                        transparency: c.transparency,
                                        texture: None,
                                        imported: Some(c.imported.clone()),
                                    };
                                    ui.horizontal(|ui| {
                                        swatch(ui, &s, vec2(30., 24.));
                                        if ui
                                            .selectable_label(false, &c.name)
                                            .on_hover_text(&c.imported.source_path)
                                            .clicked()
                                            && let Some(scope) = &scope
                                        {
                                            match scope.choices.admit(c.clone(), library) {
                                                Ok(id) => {
                                                    *value = id;
                                                    changed = true;
                                                }
                                                Err(e) => {
                                                    ui.colored_label(Color32::LIGHT_RED, e);
                                                }
                                            }
                                        }
                                    });
                                }
                            }
                        }
                        if state.worker.is_some() {
                            ui.spinner();
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(80));
                        }
                        if !state.error.is_empty() {
                            ui.colored_label(Color32::LIGHT_RED, &state.error);
                        }
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    state.offset > 0 && state.worker.is_none(),
                                    Button::new(tr("上一页", "Previous")),
                                )
                                .clicked()
                            {
                                state.offset = state.offset.saturating_sub(24);
                                state.load(ui.ctx())
                            }
                            if let Some(next) = state.next
                                && ui
                                    .add_enabled(
                                        state.worker.is_none(),
                                        Button::new(tr("下一页", "Next")),
                                    )
                                    .clicked()
                            {
                                state.offset = next;
                                state.load(ui.ctx())
                            }
                        });
                    });
            });
        });
        let pointer = ui.ctx().input(|i| i.pointer.interact_pos());
        let clicked_outside = ui.ctx().input(|i| i.pointer.any_click())
            && pointer.is_some_and(|p| {
                !area_response.response.rect.contains(p) && !response.rect.contains(p)
            });
        if changed
            || clicked_outside
            || ui.ctx().input(|i| i.key_pressed(Key::Escape))
            || area_response.response.should_close()
        {
            ui.ctx().data_mut(|d| d.remove::<Id>(open_key));
            egui::Popup::close_id(ui.ctx(), popup_id);
        }
    }
    if changed {
        response.mark_changed()
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(
        ctx: &Context,
        library: &SurfaceLibrary,
        value: &mut SurfaceId,
        events: Vec<Event>,
    ) -> (Response, egui::FullOutput) {
        let mut response = None;
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 700.))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                CentralPanel::default().show(ui, |ui| {
                    response = Some(picker(
                        ui,
                        UiLanguage::English,
                        library,
                        value,
                        "height-test",
                    ));
                });
            },
        );
        output.textures_delta.clear();
        (response.unwrap(), output)
    }

    #[test]
    fn short_list_popup_does_not_reserve_tall_blank_space_or_collapse() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        ctx.global_style_mut(|style| style.animation_time = 0.);
        let library = SurfaceLibrary::template();
        let mut value = SurfaceId::Concrete;
        let (response, _) = frame(&ctx, &library, &mut value, vec![]);
        let center = response.rect.center();
        frame(
            &ctx,
            &library,
            &mut value,
            vec![Event::PointerMoved(center)],
        );
        frame(
            &ctx,
            &library,
            &mut value,
            vec![Event::PointerButton {
                pos: center,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        frame(
            &ctx,
            &library,
            &mut value,
            vec![Event::PointerButton {
                pos: center,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let (_, out) = frame(&ctx, &library, &mut value, vec![]);
        let mut popup_heights: Vec<f32> = out
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect)
                    if rect.rect.width() >= 300. && rect.rect.width() <= 360. =>
                {
                    Some(rect.rect.height())
                }
                _ => None,
            })
            .collect();
        popup_heights.sort_by(|a, b| a.total_cmp(b));
        assert!(
            popup_heights.iter().any(|height| *height < 260.),
            "short surface list kept a tall empty popup: {popup_heights:?}"
        );
        assert!(
            popup_heights.iter().any(|height| *height > 90.),
            "surface list collapsed under egui 0.36: {popup_heights:?}"
        );
    }

    fn click_at(
        ctx: &Context,
        library: &SurfaceLibrary,
        value: &mut SurfaceId,
        pos: Pos2,
    ) -> (Response, egui::FullOutput) {
        frame(ctx, library, value, vec![Event::PointerMoved(pos)]);
        let (response, _) = frame(
            ctx,
            library,
            value,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let (_, press_release) = frame(
            ctx,
            library,
            value,
            vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        let (_, settled) = frame(ctx, library, value, vec![]);
        let _ = press_release;
        (response, settled)
    }

    fn collect_rects(shape: &egui::Shape, out: &mut Vec<Rect>) {
        match shape {
            egui::Shape::Rect(rect) => out.push(rect.rect),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect_rects(shape, out);
                }
            }
            _ => {}
        }
    }

    fn popup_heights(out: &egui::FullOutput) -> Vec<f32> {
        let mut rects = Vec::new();
        for clipped in &out.shapes {
            collect_rects(&clipped.shape, &mut rects);
        }
        let mut heights: Vec<f32> = rects
            .into_iter()
            .filter(|rect| rect.width() >= 300. && rect.width() <= 360.)
            .map(|rect| rect.height())
            .collect();
        heights.sort_by(|a, b| a.total_cmp(b));
        heights
    }

    #[test]
    fn fast_empty_installed_worker_project_rows_grow_are_clickable_and_short_stays_compact() {
        TEST_EMPTY_INSTALLED_PAGE.with(|flag| flag.set(true));
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let library = SurfaceLibrary::template();
        let mut value = SurfaceId::Concrete;
        let (response, _) = frame(&ctx, &library, &mut value, vec![]);
        let center = response.rect.center();
        let (_, press_release) = {
            frame(
                &ctx,
                &library,
                &mut value,
                vec![Event::PointerMoved(center)],
            );
            frame(
                &ctx,
                &library,
                &mut value,
                vec![Event::PointerButton {
                    pos: center,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
            );
            let opened = frame(
                &ctx,
                &library,
                &mut value,
                vec![Event::PointerButton {
                    pos: center,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            // Let the injected fast empty worker deliver its result.
            let _ = frame(&ctx, &library, &mut value, vec![]);
            opened
        };
        let _ = press_release;
        let tab = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("surface_project_tab")))
            .expect("project tab after popup open");
        click_at(&ctx, &library, &mut value, tab.center());
        let (_, grown) = frame(&ctx, &library, &mut value, vec![]);
        let heights = popup_heights(&grown);
        assert!(
            heights.iter().any(|h| *h >= 300.),
            "project rows must grow the popup, got {heights:?}"
        );
        let third = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("surface_choice", SurfaceId::Timber.0))))
            .expect("third project row");
        let fourth = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("surface_choice", SurfaceId::Greenery.0))))
            .expect("fourth project row");
        click_at(&ctx, &library, &mut value, third.center());
        assert_eq!(value, SurfaceId::Timber);
        // Reopen: project-only state persists, so the fourth row is directly visible.
        let (response, _) = frame(&ctx, &library, &mut value, vec![]);
        click_at(&ctx, &library, &mut value, response.rect.center());
        let fourth = ctx
            .data(|d| d.get_temp::<Rect>(Id::new(("surface_choice", SurfaceId::Greenery.0))))
            .unwrap_or(fourth);
        click_at(&ctx, &library, &mut value, fourth.center());
        assert_eq!(value, SurfaceId::Greenery);

        // A genuinely short list still uses only its content height.
        let short_ctx = Context::default();
        AtelierApp::style(&short_ctx);
        let short = SurfaceLibrary {
            surfaces: vec![SurfaceLibrary::template().surfaces[0].clone()],
            next_id: 2,
        };
        let mut short_value = short.surfaces[0].id;
        let (response, _) = frame(&short_ctx, &short, &mut short_value, vec![]);
        click_at(&short_ctx, &short, &mut short_value, response.rect.center());
        let tab = short_ctx
            .data(|d| d.get_temp::<Rect>(Id::new("surface_project_tab")))
            .expect("project tab");
        click_at(&short_ctx, &short, &mut short_value, tab.center());
        let (_, compact) = frame(&short_ctx, &short, &mut short_value, vec![]);
        let heights = popup_heights(&compact);
        assert!(
            heights.iter().any(|h| *h > 90. && *h < 220.),
            "short list must not reserve tall blank space, got {heights:?}"
        );
        TEST_EMPTY_INSTALLED_PAGE.with(|flag| flag.set(false));
    }
}
