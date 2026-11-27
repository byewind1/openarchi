// Pending external CAD placement: immutable source and one transform, never a Project.
struct CadPlacementUi {
    context: crate::application_host::CommandContext,
    worksheet: Option<u64>,
    story: u32,
    source: Source,
    transform: Transform,
    fit_pending: bool,
    panel: Option<Rect>,
    // Only a fresh canvas press/release with an unchanged viewport may place.
    press: Option<(Point, f64, f64)>,
}
impl AtelierApp {
    pub(super) fn cad_confirm(&mut self) -> Result<(), String> {
        if self.cad_ui.update_source.is_some() {
            return self.cad_commit_import();
        }
        let (context, worksheet, source) = self
            .cad_ui
            .preview
            .as_ref()
            .ok_or("CAD preview unavailable")?;
        if !self.cad_ui.unit_confirmed || !self.cad_ui.partial {
            return Err("Confirm drawing units and partial import coverage".into());
        }
        if *context != self.host.context()
            || *worksheet
                != self
                    .host
                    .document
                    .editor
                    .project
                    .plan_options
                    .active_worksheet
        {
            return Err("Drawing preview is stale; preview the file again".into());
        }
        self.cad_ui.transform.validate()?;
        if source.report.bounds.is_none()
            || source.data.as_ref().is_none_or(|d| d.primitives.is_empty())
        {
            return Err("CAD drawing contains no displayable geometry".into());
        }
        let (context, worksheet, source) = self.cad_ui.preview.take().unwrap();
        self.finish_measurement();
        self.drafting_ui.active = None;
        self.pointer_drag = None;
        self.reshape_session = None;
        self.wall_insert = None;
        self.host.document.editor.set_tool(Tool::Select);
        self.view = View::Plan;
        self.cad_ui.edit = None;
        self.cad_ui.canvas_selected = false;
        self.cad_ui.selected = None;
        self.cad_ui.palette_rect = None;
        self.cad_ui.settings = false;
        self.cad_ui.open = false;
        self.drawings_ui.open = false;
        self.drawings_ui.manager = false;
        self.drawings_ui.fit_pending = None;
        self.cad_ui.placement = Some(CadPlacementUi {
            context,
            worksheet,
            story: self.host.document.editor.story,
            source,
            transform: self.cad_ui.transform.clone(),
            fit_pending: true,
            panel: None,
            press: None,
        });
        self.host.document.editor.status =
            "Click to place CAD drawing; Enter places at project origin; Esc cancels".into();
        Ok(())
    }
    fn cad_validate_placement(&mut self) {
        if self.cad_ui.placement.as_ref().is_some_and(|p| {
            p.context != self.host.context()
                || p.worksheet
                    != self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet
                || p.story != self.host.document.editor.story
                || !matches!(self.view, View::Plan | View::Split)
                || self.host.document.editor.tool != Tool::Select
        }) {
            self.cad_ui.placement = None;
            self.host.document.editor.status =
                "Drawing preview is stale; preview the file again".into();
        }
    }
    fn cad_place_at(&mut self, point: Point) -> Result<(), String> {
        let mut pending = self
            .cad_ui
            .placement
            .take()
            .ok_or("CAD preview unavailable")?;
        pending.transform.xy = point;
        self.cad_ui.transform = pending.transform.clone();
        self.cad_ui.preview = Some((pending.context, pending.worksheet, pending.source.clone()));
        let viewport = (self.plan_center, self.plan_scale);
        match self.cad_commit_import() {
            Ok(()) => {
                self.cad_ui.settings = false;
                self.drawings_ui.fit_pending = None;
                (self.plan_center, self.plan_scale) = viewport;
                self.host.document.editor.status = "CAD drawing placed".into();
                Ok(())
            }
            Err(error) => {
                self.cad_ui.preview = None;
                pending.press = None;
                self.cad_ui.placement = Some(pending);
                Err(error)
            }
        }
    }
    fn cad_placement_shortcuts(&mut self, ctx: &Context) -> bool {
        self.cad_validate_placement();
        if self.cad_ui.placement.is_none() {
            return false;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.cad_ui.placement = None;
            self.host.document.editor.status =
                "CAD placement cancelled; drawing was not imported".into();
            return true;
        }
        if !ctx.text_edit_focused()
            && ctx.input(|i| {
                i.focused
                    && !i.pointer.any_down()
                    && !i.is_scrolling()
                    && i.events.iter().any(|e| {
                        matches!(e,
                Event::Key { key: Key::Enter, pressed: true, repeat: false, modifiers, .. }
                if *modifiers == Modifiers::NONE)
                    })
            })
        {
            ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Enter);
            });
            if let Err(error) = self.cad_place_at(Point::default()) {
                self.host.document.editor.status = error;
            }
        }
        true
    }
    fn cad_placement_input(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &Response,
        interactive: bool,
    ) -> bool {
        self.cad_validate_placement();
        let Some(mut pending) = self.cad_ui.placement.take() else {
            return true;
        };
        if pending.fit_pending {
            let b = pending.source.report.bounds.unwrap();
            let points = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
                .map(|p| pending.transform.world(p));
            self.fit_plan_points_in_viewport(points.to_vec(), rect.size());
            pending.fit_pending = false;
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let blocked = pointer.is_some_and(|p| pending.panel.is_some_and(|r| r.contains(p)));
        let scrolling = ui.input(|i| {
            i.is_scrolling()
                || i.events
                    .iter()
                    .any(|e| matches!(e, Event::MouseWheel { .. } | Event::Zoom(_)))
        });
        let allowed = interactive
            && !blocked
            && !scrolling
            && response.contains_pointer()
            && !egui::Popup::is_any_open(ui.ctx())
            && ui.input(|i| {
                i.focused
                    && !i.key_down(Key::Space)
                    && !i.pointer.button_down(PointerButton::Middle)
                    && !i.pointer.button_down(PointerButton::Secondary)
                    && i.modifiers == Modifiers::NONE
            });
        let viewport = (
            self.plan_center,
            self.plan_scale,
            self.host
                .document
                .editor
                .project
                .plan_options
                .normalized_orientation(),
        );
        if !allowed || pending.press.is_some_and(|p| p != viewport) {
            pending.press = None;
        }
        if allowed {
            if let Some(p) = pointer {
                if ui.input(|i| i.events.iter().any(|e| matches!(e, Event::PointerMoved(_)))) {
                    pending.transform.xy = self.world(rect, p);
                }
                if ui.input(|i| i.pointer.button_pressed(PointerButton::Primary)) {
                    pending.press = Some(viewport);
                }
                if response.clicked_by(PointerButton::Primary) && pending.press == Some(viewport) {
                    self.cad_ui.placement = Some(pending);
                    if let Err(error) = self.cad_place_at(self.world(rect, p)) {
                        self.host.document.editor.status = error;
                    }
                    return true;
                }
            }
        }
        if ui.input(|i| i.pointer.button_released(PointerButton::Primary)) {
            pending.press = None;
        }
        self.cad_ui.placement = Some(pending);
        if allowed {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        true
    }
    fn paint_cad_placement(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(pending) = &self.cad_ui.placement else {
            return;
        };
        let painter = ui.painter_at(rect);
        if let Some(data) = &pending.source.data {
            self.paint_cad_data(&painter, rect, data, &pending.transform, ACCENT, None);
        }
        let b = pending.source.report.bounds.unwrap();
        let frame = [
            [b[0], b[1]],
            [b[2], b[1]],
            [b[2], b[3]],
            [b[0], b[3]],
            [b[0], b[1]],
        ]
        .map(|p| self.screen(rect, pending.transform.world(p)))
        .to_vec();
        painter.add(egui::Shape::line(frame, Stroke::new(1.5, ACCENT)));
        let anchor = self.screen(rect, pending.transform.xy);
        painter.circle_stroke(anchor, 5., Stroke::new(1.5, ACCENT));
        painter.line_segment(
            [anchor - vec2(9., 0.), anchor + vec2(9., 0.)],
            Stroke::new(1., ACCENT),
        );
        painter.line_segment(
            [anchor - vec2(0., 9.), anchor + vec2(0., 9.)],
            Stroke::new(1., ACCENT),
        );
        let language = self.language;
        let mut cancel = false;
        let area = Area::new(Id::new("cad_placement_controls"))
            .order(Order::Foreground)
            .fixed_pos(rect.left_top() + vec2(8., 8.))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width((rect.width() - 32.).clamp(180., 440.));
                    ui.strong(language.translate("Place CAD drawing"));
                    ui.label(&pending.source.name);
                    ui.label(language.translate(
                        "Click to place CAD drawing; Enter places at project origin; Esc cancels",
                    ));
                    ui.label(
                        language.translate(if pending.transform.anchor == [b[0], b[1]] {
                            "Insertion point: lower-left content corner"
                        } else {
                            "Custom drawing insertion point"
                        }),
                    );
                    cancel = ui.button(language.translate("Cancel")).clicked();
                });
            });
        if cancel {
            self.cad_ui.placement = None;
            self.host.document.editor.status =
                "CAD placement cancelled; drawing was not imported".into();
        } else if let Some(pending) = &mut self.cad_ui.placement {
            pending.panel = Some(area.response.rect);
        }
    }
}
