//! Native input/paint adapter over the host's transient measurement service.
//! Picking remains in the canonical geometry queries; numeric drafts reuse the
//! precision tracker. This module never commits or saves project changes.
use super::*;
use crate::measurement::{MeasurementAction as Action, MeasurementSpace as Space};
use glam::DVec3;

pub(super) struct MeasurementUi {
    tracker: drag_tracker::DragTracker,
    events: Vec<Event>,
    panel: Option<Rect>,
    spatial_polar: bool,
    pointer_at_accept: Option<Pos2>,
    pointer_last: Option<Pos2>,
    numeric_z: f64,
    suspended_tool: Option<Tool>,
    model_snap: Option<DVec3>,
}
impl Default for MeasurementUi {
    fn default() -> Self {
        Self {
            tracker: drag_tracker::DragTracker::for_measurement(),
            events: vec![],
            panel: None,
            spatial_polar: false,
            pointer_at_accept: None,
            pointer_last: None,
            numeric_z: 0.,
            suspended_tool: None,
            model_snap: None,
        }
    }
}
impl AtelierApp {
    pub(super) fn finish_measurement(&mut self) {
        if self.host.measurement.active() {
            let _ = self.host.measure(self.host.context(), Action::Finish);
        }
        self.measurement_ui = Default::default();
    }
    pub(super) fn toggle_measurement(&mut self) {
        if self.host.measurement.active() {
            self.finish_measurement();
            return;
        }
        let space = match self.view {
            View::Plan => Space::Plan,
            View::Model => Space::Model,
            // Each pane needs its own input-plane contract; don't guess one.
            _ => {
                self.host.document.editor.status = self
                    .language
                    .translate("Measure in the plan or model view")
                    .into();
                return;
            }
        };
        self.measurement_ui = Default::default();
        let _ = self.host.measure(self.host.context(), Action::Begin(space));
        self.measurement_ui.suspended_tool = Some(self.host.document.editor.tool);
        self.host.document.editor.status = self
            .language
            .translate("Measure: click reference and subsequent points; double-click finishes")
            .into();
    }
    pub(super) fn measurement_shortcuts(&mut self, ctx: &Context) -> bool {
        let context = self.host.context();
        self.host
            .measurement
            .synchronize(context.session, context.revision);
        if !self.host.measurement.active() {
            return false;
        }
        if self.measurement_ui.suspended_tool != Some(self.host.document.editor.tool) {
            self.finish_measurement();
            return false;
        }
        self.measurement_ui.events.clear();
        if self.other_menu_gated() {
            return false;
        }
        if !ctx.input(|i| i.focused) {
            return true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            if !self.measurement_ui.tracker.cancel_input() {
                self.finish_measurement();
            }
            return true;
        }
        if !self.measurement_ui.tracker.has_input() {
            if !self.shortcut_overridden("tool.measure")
                && ctx.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::M)
                        || i.consume_key(Modifiers::SHIFT, Key::M)
                })
            {
                self.finish_measurement();
                return true;
            }
            if ctx.input(|i| i.key_pressed(Key::Backspace)) {
                // Observed in the current 3D command: ends the whole measure,
                // rather than silently mapping this to delete-last-point.
                self.finish_measurement();
                return true;
            }
            if ctx.input(|i| {
                [Key::V, Key::W, Key::L, Key::P, Key::S, Key::F2, Key::F3]
                    .iter()
                    .any(|k| i.key_pressed(*k))
            }) {
                self.finish_measurement();
                return false;
            }
        }
        if ctx.text_edit_focused() {
            return true;
        }
        // Never let measurement's coordinates fall through to drawing/selection
        // shortcuts. Consume these exactly once, even in a multi-pane layout.
        self.measurement_ui.events = ctx.input(|i| i.events.clone());
        ctx.input_mut(|i| {
            i.events.retain(|event| {
                !matches!(
                    event,
                    Event::Key { .. } | Event::Text(_) | Event::Paste(_) | Event::Ime(_)
                )
            })
        });
        true
    }
    fn measurement_apply(&mut self, action: Action) {
        if self.host.measure(self.host.context(), action).is_err() {
            self.host.document.editor.status = self
                .language
                .translate("Measurement point is unavailable")
                .into();
        }
    }
    pub(super) fn measurement_scope(&mut self, space: Space) -> bool {
        if self.host.measurement.active()
            && (self.host.measurement.space() != Some(space)
                || self.measurement_ui.suspended_tool != Some(self.host.document.editor.tool))
        {
            self.finish_measurement();
        }
        self.host.measurement.active()
    }
    pub(super) fn measurement_plan_input(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
        navigating: bool,
    ) {
        if self.host.measurement.space() != Some(Space::Plan) {
            return;
        }
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| r.contains(*p));
        let point = pointer.map(|p| {
            let raw = self.world_precise(r, p).model_point();
            let anchor = self
                .host
                .measurement
                .points()
                .last()
                .map(|p| Point::new(p.x, p.y))
                .unwrap_or(raw);
            let (point, _) = self.precise_drag_target(raw, anchor, ui.input(|i| i.modifiers.shift));
            DVec3::new(point.x, point.y, 0.)
        });
        self.measurement_canvas_input(ui, r, response, point, navigating);
    }
    pub(super) fn measurement_model_input(&mut self, ui: &mut Ui, r: Rect, response: &Response) {
        let middle = response.dragged_by(PointerButton::Middle);
        let orbit = middle && ui.input(|i| i.modifiers.shift);
        let pan = response.dragged_by(PointerButton::Secondary) || (middle && !orbit);
        let delta = ui.input(|i| i.pointer.delta());
        if orbit {
            self.camera.orbit_pixels(delta.x.into(), delta.y.into());
        }
        if pan {
            self.camera.pan_pixels(
                delta.x.into(),
                delta.y.into(),
                r.width().into(),
                r.height().into(),
            );
        }
        if response.hovered() {
            let scroll = self.canvas_scroll_delta(ui);
            self.camera.zoom_scroll(scroll.into());
        }
        let hit = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| r.contains(*p))
            .and_then(|pos| {
                self.host
                    .document
                    .editor
                    .model_input_hit(
                        &self.camera,
                        [
                            f64::from((pos.x - r.left()) / r.width() * 2. - 1.),
                            f64::from(1. - (pos.y - r.top()) / r.height() * 2.),
                        ],
                        [r.width().into(), r.height().into()],
                        if self.host.document.editor.snap {
                            6.
                        } else {
                            0.
                        },
                        self.model_view_filter(&self.host.document.editor.selection_ids()),
                    )
                    .ok()
                    .flatten()
            });
        self.measurement_ui.model_snap = hit.filter(|h| h.endpoint).map(|h| h.position_m);
        let point = hit.map(|h| h.position_m);
        // No surface hit has no inferred depth. Free-space editing-plane input
        // remains an explicit unimplemented contract until observed separately.
        self.measurement_canvas_input(ui, r, response, point, orbit || pan);
    }
    fn measurement_canvas_input(
        &mut self,
        ui: &mut Ui,
        _r: Rect,
        response: &Response,
        mut point: Option<DVec3>,
        navigating: bool,
    ) {
        if navigating || self.canvas_keyboard_blocked(ui) {
            return;
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if self.measurement_ui.tracker.has_input() && pointer == self.measurement_ui.pointer_last {
            point = self.host.measurement.cursor();
        }
        self.measurement_ui.pointer_last = pointer;
        if self.measurement_ui.pointer_at_accept.is_some()
            && pointer == self.measurement_ui.pointer_at_accept
        {
            point = self.host.measurement.cursor();
        } else {
            self.measurement_ui.pointer_at_accept = None;
        }
        let over_panel =
            pointer.is_some_and(|p| self.measurement_ui.panel.is_some_and(|r| r.contains(p)));
        if over_panel {
            point = self.host.measurement.cursor();
        }
        let anchor = self.host.measurement.points().last().copied();
        let events = std::mem::take(&mut self.measurement_ui.events);
        let mut numeric_confirm = false;
        let mut valid = true;
        if let Some(anchor) = anchor {
            let mut raw = point.or(self.host.measurement.cursor()).unwrap_or(anchor);
            let (scale, unit) = drag_tracker::DragTracker::unit(
                self.host
                    .document
                    .editor
                    .project
                    .plan_options
                    .dimension_style,
            );
            let overrides = self.shortcut_overrides().to_vec();
            let model = self.host.measurement.space() == Some(Space::Model);
            let mut events = events;
            for event in &mut events {
                if let Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } = event
                {
                    if !modifiers.any() {
                        if model && *key == Key::Tab {
                            let next =
                                (self.measurement_ui.tracker.active_field().unwrap_or(3) + 1) % 4;
                            *key = [Key::D, Key::A, Key::X, Key::Y][next];
                        }
                        let polar = match key {
                            Key::D | Key::R | Key::A => Some(true),
                            Key::X | Key::Y => Some(false),
                            _ => None,
                        };
                        if model
                            && let Some(polar) = polar
                            && polar != self.measurement_ui.spatial_polar
                        {
                            raw = self.host.measurement.cursor().unwrap_or(raw);
                            self.measurement_ui.numeric_z = raw.z - anchor.z;
                            self.measurement_ui.tracker =
                                drag_tracker::DragTracker::for_measurement();
                            self.measurement_ui.spatial_polar = polar;
                        }
                    }
                }
            }
            let slope = model && self.measurement_ui.spatial_polar;
            let delta = raw - anchor;
            let raw_offset = if slope {
                Point::new(delta.x.hypot(delta.y), delta.z)
            } else {
                Point::new(delta.x, delta.y)
            };
            let (offset, confirm, accepted) = self.measurement_ui.tracker.update(
                &events,
                raw_offset,
                scale,
                unit,
                if slope {
                    Point::default()
                } else {
                    Point::new(anchor.x, anchor.y)
                },
                None,
                !slope,
                &overrides,
            );
            numeric_confirm = confirm;
            valid = accepted;
            if self.measurement_ui.tracker.has_input() {
                point = Some(
                    anchor
                        + if slope {
                            crate::measurement::slope_plane_offset(delta, offset.x, offset.y)
                        } else {
                            DVec3::new(
                                offset.x,
                                offset.y,
                                if model {
                                    self.measurement_ui.numeric_z
                                } else {
                                    0.
                                },
                            )
                        },
                );
            }
        }
        self.measurement_apply(Action::Move(point));
        if !over_panel && response.double_clicked_by(PointerButton::Primary) {
            self.finish_measurement();
            return;
        }
        if valid
            && (numeric_confirm || (!over_panel && response.clicked_by(PointerButton::Primary)))
            && let Some(point) = point
        {
            self.measurement_apply(Action::Accept(point));
            self.measurement_ui.tracker = drag_tracker::DragTracker::for_measurement();
            self.measurement_ui.pointer_at_accept = pointer;
            self.measurement_ui.numeric_z = 0.;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
    }
    pub(super) fn paint_measurement(&mut self, ui: &mut Ui, r: Rect, model: bool) {
        let p = ui.painter_at(r);
        let project = |v: DVec3| -> Option<Pos2> {
            if !model {
                return Some(self.screen(r, Point::new(v.x, v.y)));
            }
            let clip = self.camera.matrix(r.aspect_ratio().into()) * v.extend(1.);
            if !clip.is_finite() || clip.w <= 0. {
                return None;
            }
            let q = clip.truncate() / clip.w;
            (q.z >= 0. && q.z <= 1.).then(|| {
                pos2(
                    r.left() + (q.x as f32 + 1.) * r.width() * 0.5,
                    r.top() + (1. - q.y as f32) * r.height() * 0.5,
                )
            })
        };
        let mut path = self.host.measurement.points().to_vec();
        if let Some(cursor) = self.host.measurement.cursor() {
            path.push(cursor);
        }
        for pair in path.windows(2) {
            if let (Some(a), Some(b)) = (project(pair[0]), project(pair[1])) {
                p.line_segment([a, b], Stroke::new(1.5, ACCENT));
            }
        }
        if !model && path.len() >= 3 {
            // Translate before the existing triangulator so large CAD origins
            // don't cancel away a small local fill. Never use a convex hull.
            let mut local: Vec<_> = path
                .iter()
                .map(|v| Point::new(v.x - path[0].x, v.y - path[0].y))
                .collect();
            local.dedup();
            if local.first() == local.last() {
                local.pop();
            }
            for triangle in geometry::triangulate_polygon(&local) {
                p.add(egui::Shape::convex_polygon(
                    triangle
                        .map(|v| self.screen(r, Point::new(v.x + path[0].x, v.y + path[0].y)))
                        .to_vec(),
                    Color32::from_rgba_unmultiplied(110, 120, 116, 45),
                    Stroke::NONE,
                ));
            }
            p.add(egui::Shape::closed_line(
                path.iter().filter_map(|v| project(*v)).collect(),
                Stroke::new(0.7, ACCENT.gamma_multiply(0.5)),
            ));
        }
        for &point in self.host.measurement.points() {
            if let Some(pos) = project(point) {
                p.circle_filled(pos, 3., ACCENT);
            }
        }
        if model && let Some(pos) = self.measurement_ui.model_snap.and_then(project) {
            p.rect_stroke(
                Rect::from_center_size(pos, vec2(10., 10.)),
                0.,
                Stroke::new(1.5, ACCENT),
                egui::StrokeKind::Outside,
            );
        }
        let Some(reading) = self.host.measurement.reading().ok().flatten() else {
            return;
        };
        let pointer = ui.input(|i| i.pointer.hover_pos()).unwrap_or(r.center());
        let size = vec2(270., if model { 174. } else { 151. });
        let origin = pos2(
            (pointer.x + 20.).min(r.right() - size.x).max(r.left()),
            (pointer.y + 22.).min(r.bottom() - size.y).max(r.top()),
        );
        let panel = self
            .measurement_ui
            .panel
            .filter(|old| {
                old.expand(8.).contains(pointer) || self.measurement_ui.tracker.has_input()
            })
            .unwrap_or(Rect::from_min_size(origin, size));
        let style = self
            .host
            .document
            .editor
            .project
            .plan_options
            .dimension_style;
        let length = |value: f64| style.format_signed_length(value);
        p.rect_filled(panel, 4., Color32::from_rgb(48, 61, 59));
        let mut rows = vec![
            ("Distance", length(reading.distance_m), Some(0)),
            (
                "Angle",
                format!(
                    "{:.2}°",
                    crate::measurement::measured_angle_deg(
                        if model { Space::Model } else { Space::Plan },
                        reading.delta_m
                    )
                ),
                Some(1),
            ),
            ("X coordinate", length(reading.delta_m.x), Some(2)),
            ("Y coordinate", length(reading.delta_m.y), Some(3)),
        ];
        if model {
            rows.insert(
                1,
                ("Projection distance", length(reading.xy_projection_m), None),
            );
            rows.push(("Z coordinate", length(reading.position_m.z), None));
        }
        if self.host.measurement.points().len() >= 2 {
            rows.push(("Cumulative distance", length(reading.cumulative_m), None));
        }
        if let Some(area) = reading.algebraic_plan_area_m2 {
            rows.push(("Measurement area", format!("{area:.2} m²"), None));
        }
        for (row, (label, live, field)) in rows.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                panel.min + vec2(8., 6. + row as f32 * 23.),
                vec2(panel.width() - 16., 22.),
            );
            let text = field
                .and_then(|i| self.measurement_ui.tracker.field_draft(i))
                .map(|d| d.text().to_owned())
                .unwrap_or(live);
            let active =
                field.is_some_and(|field| self.measurement_ui.tracker.field_draft(field).is_some());
            if active {
                p.rect_filled(rect, 2., ACCENT.gamma_multiply(0.45));
            }
            let response = ui
                .push_id(("measurement_field", row), |ui| {
                    ui.put(
                        rect,
                        egui::Label::new(
                            RichText::new(format!("{}: {text}", self.language.translate(label)))
                                .monospace()
                                .color(Color32::WHITE),
                        )
                        .sense(Sense::click()),
                    )
                })
                .inner;
            if let Some(field) = field
                && response.clicked()
            {
                if model && (field < 2) != self.measurement_ui.spatial_polar {
                    self.measurement_ui.numeric_z = reading.delta_m.z;
                    self.measurement_ui.tracker = drag_tracker::DragTracker::for_measurement();
                    self.measurement_ui.spatial_polar = field < 2;
                }
                self.measurement_ui.tracker.request_field(field);
            }
        }
        self.measurement_ui.panel = Some(panel);
    }
}
