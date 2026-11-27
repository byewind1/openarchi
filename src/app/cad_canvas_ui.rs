include!("cad_frame_ui.rs");
// Canvas adapter for the typed CAD placement service. Drafts own one placement only.
use crate::cad_edit::{CadAction, CadEdit, CadEditContext};

#[derive(Clone, Copy, Debug, PartialEq)]
enum CadCanvasMode {
    Move(bool),
    Rotate,
    Scale,
}
struct CadCanvasEdit {
    context: crate::application_host::CommandContext,
    original: Underlay,
    worksheet: Option<u64>,
    story: u32,
    mode: CadCanvasMode,
    points: Vec<Point>,
    candidate: Option<Underlay>,
    action: Option<CadAction>,
    tracker: super::drag_tracker::DragTracker,
    direct: bool,
    value: f64,
    panel: Option<Rect>,
}
impl AtelierApp {
    pub(super) fn select_external_for_context(&mut self, id: u64, cad: bool) {
        self.host.document.editor.set_selection(vec![]);
        if cad {
            self.cad_ui.selected = Some(id);
            self.cad_ui.canvas_selected = true;
            self.drawings_ui.canvas_selected = false;
        } else {
            self.cancel_cad_canvas_selection();
            self.select_drawing(id);
            self.drawings_ui.canvas_selected = true;
        }
    }
    pub(super) fn cad_canvas_edit_active(&self) -> bool {
        self.cad_ui.edit.is_some() || self.cad_ui.frame_edit.is_some()
    }
    pub(super) fn cancel_cad_canvas_selection(&mut self) {
        self.cad_ui.edit = None;
        self.cad_ui.frame_edit = None;
        self.cad_ui.canvas_selected = false;
        self.cad_ui.palette_rect = None;
    }
    pub(super) fn cad_canvas_selected(&self) -> Option<&Underlay> {
        self.cad_ui
            .canvas_selected
            .then_some(self.cad_ui.selected)
            .flatten()
            .and_then(|id| {
                self.host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_underlays
                    .iter()
                    .find(|u| u.id == id)
            })
            .filter(|u| {
                u.visible_in_plan(
                    self.host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet,
                )
            })
    }
    pub(super) fn cad_canvas_request(&self, original: Underlay, action: CadAction) -> CadEdit {
        CadEdit {
            id: original.id,
            expected: original,
            context: Some(CadEditContext {
                active_worksheet: self
                    .host
                    .document
                    .editor
                    .project
                    .plan_options
                    .active_worksheet,
            }),
            action,
        }
    }
    pub(super) fn cad_canvas_commit(&mut self, edit: CadEdit) -> Result<(), String> {
        let candidate = crate::cad_edit::preview(&self.host.document.editor.project, &edit)?;
        if candidate.as_ref() == Some(&edit.expected) {
            return Ok(());
        }
        let next = candidate.as_ref().map(|u| u.id);
        self.host
            .dispatch(
                self.host.context(),
                crate::application_host::HostCommand::Apply {
                    request_id: storage::new_document_identity(),
                    commands: vec![crate::command::ModelCommand::CadEdit { edit }],
                },
            )
            .map_err(|e| e.to_string())?;
        self.cad_ui.selected = next;
        self.cad_ui.canvas_selected = next.is_some();
        self.cad_ui.draft = None;
        self.host.document.editor.status = "CAD placement updated".into();
        Ok(())
    }
    fn cad_canvas_begin(&mut self, mode: CadCanvasMode) {
        let Some(original) = self.cad_canvas_selected().cloned() else {
            return;
        };
        if original.locked {
            self.host.document.editor.status = "CAD placement is locked".into();
            return;
        }
        self.cad_ui.edit = Some(CadCanvasEdit {
            context: self.host.context(),
            original,
            worksheet: self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            story: self.host.document.editor.story,
            mode,
            points: vec![],
            candidate: None,
            action: None,
            tracker: super::drag_tracker::DragTracker::for_cad(),
            direct: false,
            value: if mode == CadCanvasMode::Scale { 1. } else { 0. },
            panel: None,
        });
        self.host.document.editor.status = if matches!(mode, CadCanvasMode::Move(_)) {
            "Enter Drag Reference Point"
        } else {
            "Choose transformation base point"
        }
        .into();
    }
    pub(super) fn cad_canvas_shortcuts(&mut self, ctx: &Context) -> bool {
        if self.cad_frame_shortcuts(ctx) {
            return true;
        }
        if self.reshape_session.is_some() {
            return false;
        }
        if self.drawings_ui.open
            && self.cad_ui.placement.is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.close_external_drawing();
            return true;
        }
        if self.cad_ui.placement.is_some() {
            return if self.navigation.mode == viewport_navigation::Mode::Edit {
                self.cad_placement_shortcuts(ctx)
            } else {
                false
            };
        }
        if self.cad_ui.explode.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.cad_ui.explode = None;
            }
            return true;
        }
        if self.navigation.mode != viewport_navigation::Mode::Edit || self.host.measurement.active()
        {
            return false;
        }

        if self.cad_ui.edit.as_ref().is_some_and(|e| {
            e.context != self.host.context()
                || e.worksheet
                    != self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet
                || e.story != self.host.document.editor.story
        }) || !matches!(self.view, View::Plan | View::Split)
        {
            self.cad_ui.edit = None;
        }
        if ctx.text_edit_focused() {
            return false;
        }
        if let Some(edit) = &mut self.cad_ui.edit {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                if !edit.tracker.cancel_input() {
                    self.cad_ui.edit = None;
                    self.host.document.editor.status = "CAD edit cancelled".into();
                }
            }
            return true;
        }
        if self.cad_ui.canvas_selected
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.cad_ui.canvas_selected = false;
            return true;
        }
        false
    }
    pub(super) fn cad_canvas_command_enabled(&self, name: &str) -> Option<bool> {
        if let Some(enabled) = self.external_order_enabled(name) {
            return Some(enabled);
        }
        let u = self.cad_canvas_selected()?;
        if self.cad_ui.frame_edit.is_some() && !matches!(name, "Undo" | "Redo") {
            return Some(false);
        }
        Some(match name {
            "Undo" | "Redo" | "Select All" => return None,
            "Lock" => !u.locked,
            "Unlock" => u.locked,
            "Tool Settings" => true,
            "Drag"
            | "Drag a Copy"
            | "Rotate"
            | "Quick Rotate Clockwise"
            | "Quick Rotate Counter-Clockwise"
            | "Resize…"
            | "Delete"
            | "Explode into Current View"
            | "Crop with rectangle"
            | "Crop with polygon"
            | "Restore full drawing" => !u.locked && !self.cad_canvas_edit_active(),
            _ => false,
        })
    }
    pub(super) fn cad_canvas_dispatch(&mut self, name: &str) -> bool {
        if self.dispatch_external_order(name) {
            return true;
        }
        let Some(original) = self.cad_canvas_selected().cloned() else {
            return false;
        };
        match name {
            "Crop with rectangle" => self.cad_frame_begin_creation(false),
            "Crop with polygon" => self.cad_frame_begin_creation(true),
            "Restore full drawing" => {
                let request =
                    self.cad_canvas_request(original, CadAction::SetFrame { frame: None });
                if let Err(e) = self.cad_canvas_commit(request) {
                    self.host.document.editor.status = e;
                }
            }
            "Drag" => self.cad_canvas_begin(CadCanvasMode::Move(false)),
            "Drag a Copy" => self.cad_canvas_begin(CadCanvasMode::Move(true)),
            "Rotate" => self.cad_canvas_begin(CadCanvasMode::Rotate),
            "Resize…" => self.start_reshape("Resize…"),
            "Lock"
            | "Unlock"
            | "Delete"
            | "Quick Rotate Clockwise"
            | "Quick Rotate Counter-Clockwise" => {
                let action = match name {
                    "Lock" | "Unlock" => CadAction::SetLocked {
                        locked: name == "Lock",
                    },
                    "Delete" => CadAction::Delete,
                    _ => CadAction::Rotate {
                        base: original.transform.xy,
                        angle_degrees: if name == "Quick Rotate Clockwise" {
                            -90.
                        } else {
                            90.
                        },
                    },
                };
                let request = self.cad_canvas_request(original, action);
                if let Err(e) = self.cad_canvas_commit(request) {
                    self.host.document.editor.status = e;
                }
            }
            "Tool Settings" => {
                self.cad_ui.settings = true;
                self.cad_ui.draft = None;
            }
            "Explode into Current View" => self.cad_explode_begin(),
            _ => return false,
        }
        true
    }
    pub(super) fn cad_canvas_hit(&self, point: Point) -> Option<u64> {
        let project = &self.host.document.editor.project;
        let scope = project.plan_options.active_worksheet;
        let mut underlays: Vec<_> = project.drawings.cad_underlays.iter().collect();
        underlays.sort_by_key(|u| {
            std::cmp::Reverse(crate::drawings::external_level(&project.drawings, u.id))
        });
        underlays.into_iter().rev().find_map(|u| {
            if !u.visible_in_plan(scope) {
                return None;
            }
            let source_bounds = project
                .drawings
                .cad_sources
                .iter()
                .find(|s| s.id == u.source)?
                .report
                .bounds;
            let p = u.transform.native(point);
            let native = Point::new(p[0], p[1]);
            let tolerance = 6. / (self.plan_scale * u.transform.metres_per_unit);
            if let Some(frame) = &u.frame {
                return frame
                    .geometry()
                    .ok()?
                    .contains(native, tolerance)
                    .then_some(u.id);
            }
            let b = source_bounds?;
            (p[0] >= b[0] - tolerance
                && p[0] <= b[2] + tolerance
                && p[1] >= b[1] - tolerance
                && p[1] <= b[3] + tolerance)
                .then_some(u.id)
        })
    }
    pub(super) fn cad_canvas_input(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &Response,
        interactive: bool,
    ) -> bool {
        if self.cad_ui.frame_edit.is_some() {
            return self.cad_frame_input(ui, rect, response, interactive);
        }
        if self.reshape_session.is_some() {
            return false;
        }
        if self.cad_ui.placement.is_some() {
            return self.cad_placement_input(ui, rect, response, interactive);
        }
        if self.cad_ui.explode.is_some() {
            return true;
        }
        if self.host.document.editor.tool != Tool::Select
            || !matches!(self.view, View::Plan | View::Split)
        {
            self.cad_ui.edit = None;
            self.cad_ui.canvas_selected = false;
            return false;
        }
        if let Some(mut edit) = self.cad_ui.edit.take() {
            if edit.context != self.host.context()
                || edit.worksheet
                    != self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet
                || edit.story != self.host.document.editor.story
            {
                self.host.document.editor.status =
                    "CAD edit context changed; preview cancelled".into();
                return true;
            }
            if !interactive {
                self.cad_ui.edit = Some(edit);
                return true;
            }
            if !ui.input(|i| i.focused) {
                self.cad_ui.edit = Some(edit);
                return true;
            }
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let on_panel = pointer.is_some_and(|p| {
                edit.panel.is_some_and(|r| r.contains(p)) || edit.tracker.owns_pointer(p)
            });
            let raw = pointer.map(|p| self.world(rect, p));
            let clicked = response.clicked_by(PointerButton::Primary) && !on_panel;
            if edit.points.is_empty() {
                if clicked && let Some(point) = raw {
                    edit.points.push(point);
                }
            } else if let Some(point) = raw {
                let base = edit.points[0];
                let mut offset = Point::new(point.x - base.x, point.y - base.y);
                if on_panel {
                    offset = edit.candidate.as_ref().map_or(Point::default(), |u| {
                        Point::new(
                            u.transform.xy.x - edit.original.transform.xy.x,
                            u.transform.xy.y - edit.original.transform.xy.y,
                        )
                    });
                }

                if ui.input(|i| i.modifiers.shift) && matches!(edit.mode, CadCanvasMode::Move(_)) {
                    if offset.x.abs() >= offset.y.abs() {
                        offset.y = 0.;
                    } else {
                        offset.x = 0.;
                    }
                }
                let (scale, unit) = super::drag_tracker::DragTracker::unit(
                    self.host
                        .document
                        .editor
                        .project
                        .plan_options
                        .dimension_style,
                );
                let (offset, enter, valid) = if matches!(edit.mode, CadCanvasMode::Move(_)) {
                    edit.tracker.update(
                        &if ui.ctx().text_edit_focused() {
                            Vec::new()
                        } else {
                            ui.input(|i| i.events.clone())
                        },
                        offset,
                        scale,
                        unit,
                        base,
                        self.host.document.editor.project.plan_options.user_origin,
                        true,
                        self.shortcut_overrides(),
                    )
                } else {
                    (offset, false, true)
                };
                let action = match edit.mode {
                    CadCanvasMode::Move(copy) => Some(CadAction::Move { offset, copy }),
                    CadCanvasMode::Rotate if edit.points.len() >= 2 && !on_panel => {
                        let reference = edit.points[1];
                        edit.value = ((point.y - base.y).atan2(point.x - base.x)
                            - (reference.y - base.y).atan2(reference.x - base.x))
                        .to_degrees();
                        Some(CadAction::Rotate {
                            base,
                            angle_degrees: edit.value,
                        })
                    }
                    CadCanvasMode::Scale if edit.points.len() >= 2 && !on_panel => {
                        edit.value =
                            point.distance(base) / edit.points[1].distance(base).max(1e-12);
                        Some(CadAction::Scale {
                            base,
                            factor: edit.value,
                        })
                    }
                    CadCanvasMode::Rotate => Some(CadAction::Rotate {
                        base,
                        angle_degrees: edit.value,
                    }),
                    CadCanvasMode::Scale => Some(CadAction::Scale {
                        base,
                        factor: edit.value,
                    }),
                };
                let ready = matches!(edit.mode, CadCanvasMode::Move(_)) || edit.points.len() >= 2;
                if let Some(action) = action {
                    let request = self.cad_canvas_request(edit.original.clone(), action.clone());
                    match crate::cad_edit::preview(&self.host.document.editor.project, &request) {
                        Ok(candidate) => {
                            edit.candidate = candidate;
                            edit.action = Some(action);
                        }
                        Err(error) => {
                            edit.action = None;
                            edit.candidate = None;
                            self.host.document.editor.status = error;
                        }
                    }
                }
                let release = edit.direct
                    && !on_panel
                    && ui.input(|i| i.pointer.button_released(PointerButton::Primary))
                    && rect.contains(pointer.unwrap());
                if valid
                    && ready
                    && (clicked || enter || release)
                    && let Some(action) = edit.action.clone()
                {
                    let request = self.cad_canvas_request(edit.original.clone(), action);
                    if let Err(error) = self.cad_canvas_commit(request) {
                        self.host.document.editor.status = error;
                        self.cad_ui.edit = Some(edit);
                    }
                    return true;
                }
                if clicked && !ready && point.distance(base) > 1e-8 {
                    edit.points.push(point);
                }
            }
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            self.cad_ui.edit = Some(edit);
            return true;
        }
        if !interactive || self.canvas_keyboard_blocked(ui) {
            return false;
        }
        let pointer = ui.input(|i| i.pointer.press_origin().or_else(|| i.pointer.hover_pos()));
        let blocked =
            pointer.is_some_and(|p| self.cad_ui.palette_rect.is_some_and(|r| r.contains(p)));
        if blocked {
            return self.cad_ui.canvas_selected;
        }
        let gesture = response.clicked_by(PointerButton::Primary)
            || response.drag_started_by(PointerButton::Primary);
        if !gesture || ui.input(|i| i.modifiers.alt || i.modifiers.command || i.modifiers.shift) {
            return false;
        }
        let Some(pos) = pointer else {
            return false;
        };
        let point = self.world(rect, pos);
        if self.cad_ui.canvas_selected
            && self.cad_canvas_selected().is_some_and(|u| !u.locked)
            && let Some(hit) = self.cad_frame_hit(point)
        {
            self.cad_frame_begin_contour(hit, point, pos);
            return true;
        }
        let model_hit = geometry::hit_plan(
            &self.host.document.editor.project,
            self.host.document.editor.story,
            point,
            6. / self.plan_scale,
        );
        let external = self
            .foremost_external_hit(point)
            .filter(|(id, _)| self.external_hit_above_model(*id, model_hit));
        let Some((id, true)) = external else {
            self.cad_ui.canvas_selected = false;
            return false;
        };
        self.cad_ui.selected = Some(id);
        self.cad_ui.canvas_selected = true;
        self.drawings_ui.canvas_selected = false;
        self.host.document.editor.set_selection(vec![]);
        if response.drag_started_by(PointerButton::Primary)
            && self.cad_canvas_selected().is_some_and(|u| !u.locked)
        {
            self.cad_canvas_begin(CadCanvasMode::Move(false));
            if let Some(edit) = &mut self.cad_ui.edit {
                edit.points.push(point);
                edit.direct = true;
            }
        }
        true
    }
    pub(super) fn cad_canvas_preview_underlay(&self, id: u64) -> Option<Underlay> {
        if let Some(edit) = &self.cad_ui.frame_edit
            && edit.original.id == id
            && edit.valid_context(self)
        {
            return edit.candidate.clone();
        }
        self.cad_ui
            .edit
            .as_ref()
            .filter(|e| {
                e.original.id == id
                    && e.mode != CadCanvasMode::Move(true)
                    && e.context == self.host.context()
                    && e.story == self.host.document.editor.story
                    && e.worksheet
                        == self
                            .host
                            .document
                            .editor
                            .project
                            .plan_options
                            .active_worksheet
            })
            .and_then(|e| e.candidate.clone())
    }
    pub(super) fn cad_canvas_preview_transform(&self, id: u64) -> Option<Transform> {
        self.cad_ui
            .edit
            .as_ref()
            .filter(|e| {
                e.context == self.host.context()
                    && e.original.id == id
                    && e.mode != CadCanvasMode::Move(true)
                    && e.worksheet
                        == self
                            .host
                            .document
                            .editor
                            .project
                            .plan_options
                            .active_worksheet
                    && e.story == self.host.document.editor.story
            })
            .and_then(|e| e.candidate.as_ref())
            .map(|u| u.transform.clone())
    }
    pub(super) fn cad_canvas_copy_preview(&self) -> Option<&Underlay> {
        self.cad_ui
            .edit
            .as_ref()
            .filter(|e| {
                e.mode == CadCanvasMode::Move(true)
                    && e.context == self.host.context()
                    && e.worksheet
                        == self
                            .host
                            .document
                            .editor
                            .project
                            .plan_options
                            .active_worksheet
                    && e.story == self.host.document.editor.story
            })
            .and_then(|e| e.candidate.as_ref())
    }
    pub(super) fn paint_cad_canvas_overlay(&mut self, ui: &mut Ui, rect: Rect) {
        if self.cad_ui.placement.is_some() {
            self.paint_cad_placement(ui, rect);
            return;
        }
        if self.navigation.mode != viewport_navigation::Mode::Edit
            || self.reshape_session.is_some()
            || self.measurement_scope(crate::measurement::MeasurementSpace::Plan)
            || self.cad_ui.explode.is_some()
        {
            self.cad_ui.palette_rect = None;
            return;
        }
        let Some(original) = self.cad_canvas_selected().cloned() else {
            self.cad_ui.palette_rect = None;
            return;
        };
        self.paint_cad_frame_boundary(ui, rect, &original);
        if self.cad_ui.frame_edit.is_some() {
            self.paint_cad_frame_edit(ui, rect);
            return;
        }
        if let Some(mut edit) = self.cad_ui.edit.take() {
            let language = self.language;
            let mut confirm = false;
            let mut cancel = false;
            let area = Area::new(Id::new("cad_edit_numeric"))
                .order(Order::Foreground)
                .fixed_pos(rect.left_top() + vec2(8., 8.))
                .show(ui.ctx(), |ui| {
                    Frame::popup(ui.style()).show(ui, |ui| {
                        ui.label(language.translate("Edit CAD placement"));
                        ui.label(language.translate(if edit.points.is_empty() {
                            "Choose transformation base point"
                        } else if edit.points.len() == 1
                            && !matches!(edit.mode, CadCanvasMode::Move(_))
                        {
                            "Choose reference direction or enter a value"
                        } else {
                            "Click to confirm; Escape to cancel"
                        }));
                        if edit.mode == CadCanvasMode::Rotate || edit.mode == CadCanvasMode::Scale {
                            let label = if edit.mode == CadCanvasMode::Rotate {
                                "Rotation (°)"
                            } else {
                                "Scale factor"
                            };
                            ui.horizontal(|ui| {
                                let label = ui.label(language.translate(label));
                                ui.add(DragValue::new(&mut edit.value).speed(0.1).max_decimals(6))
                                    .labelled_by(label.id);
                            });
                            ui.horizontal(|ui| {
                                confirm = ui
                                    .add_enabled(
                                        !edit.points.is_empty()
                                            && edit.value.is_finite()
                                            && (edit.mode != CadCanvasMode::Scale
                                                || edit.value > 0.),
                                        Button::new(language.translate("Apply")),
                                    )
                                    .clicked();
                                cancel = ui.button(language.translate("Cancel")).clicked();
                            });
                        } else {
                            cancel = ui.button(language.translate("Cancel")).clicked();
                        }
                    });
                });
            edit.panel = Some(area.response.rect);
            if let Some(base) = edit.points.first().copied() {
                let action = match edit.mode {
                    CadCanvasMode::Rotate => Some(CadAction::Rotate {
                        base,
                        angle_degrees: edit.value,
                    }),
                    CadCanvasMode::Scale => Some(CadAction::Scale {
                        base,
                        factor: edit.value,
                    }),
                    _ => None,
                };
                if let Some(action) = action {
                    let request = self.cad_canvas_request(edit.original.clone(), action.clone());
                    match crate::cad_edit::preview(&self.host.document.editor.project, &request) {
                        Ok(candidate) => {
                            edit.candidate = candidate;
                            edit.action = Some(action);
                        }
                        Err(error) => {
                            edit.candidate = None;
                            edit.action = None;
                            self.host.document.editor.status = error;
                        }
                    }
                }
            }
            if let Some(base) = edit.points.first().copied() {
                ui.painter_at(rect).circle_stroke(
                    self.screen(rect, base),
                    5.,
                    Stroke::new(1.5, ACCENT),
                );
                if matches!(edit.mode, CadCanvasMode::Move(_))
                    && let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
                {
                    let (scale, unit) = super::drag_tracker::DragTracker::unit(
                        self.host
                            .document
                            .editor
                            .project
                            .plan_options
                            .dimension_style,
                    );
                    let offset = edit.candidate.as_ref().map_or(Point::default(), |u| {
                        Point::new(
                            u.transform.xy.x - edit.original.transform.xy.x,
                            u.transform.xy.y - edit.original.transform.xy.y,
                        )
                    });
                    edit.tracker.paint(
                        ui,
                        rect,
                        pointer,
                        offset,
                        scale,
                        unit,
                        language,
                        u8::from(edit.mode == CadCanvasMode::Move(true)),
                        true,
                        self.shortcut_overrides(),
                    );
                }
                if confirm {
                    let action = if edit.mode == CadCanvasMode::Rotate {
                        CadAction::Rotate {
                            base,
                            angle_degrees: edit.value,
                        }
                    } else {
                        CadAction::Scale {
                            base,
                            factor: edit.value,
                        }
                    };
                    let request = self.cad_canvas_request(edit.original.clone(), action);
                    if let Err(error) = self.cad_canvas_commit(request) {
                        self.host.document.editor.status = error;
                        self.cad_ui.edit = Some(edit);
                    }
                    return;
                }
            }
            if !cancel {
                self.cad_ui.edit = Some(edit);
            }
            return;
        }
        let mut command = None;
        let area = Area::new(Id::new("cad_canvas_controls"))
            .order(Order::Foreground)
            .fixed_pos(rect.left_top() + vec2(8., 8.))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width((rect.width() - 32.).clamp(180., 560.));
                    ui.label(self.language.translate("CAD drawing selected"));
                    if original.locked {
                        ui.label(self.language.translate("CAD placement is locked"));
                    }
                    ui.horizontal_wrapped(|ui| {
                        for label in [
                            if original.locked { "Unlock" } else { "Lock" },
                            "Drag",
                            "Rotate",
                            "Resize…",
                            "Drag a Copy",
                            "Explode into Current View",
                            "Crop with rectangle",
                            "Crop with polygon",
                            "Restore full drawing",
                            "Delete",
                        ] {
                            if ui
                                .add_enabled(
                                    self.cad_canvas_command_enabled(label).unwrap_or(false),
                                    Button::new(self.language.translate(label)),
                                )
                                .clicked()
                            {
                                command = Some(label);
                            }
                        }
                    });
                });
            });
        self.cad_ui.palette_rect = Some(area.response.rect);
        if let Some(command) = command {
            self.cad_canvas_dispatch(command);
        }
    }
}
