use super::*;
use crate::reshape::{self, ReshapeCommand};
include!("resize_targets_ui.rs");
#[cfg(test)]
mod resize_target_ui_tests;
pub(super) const COMMANDS: &[&str] = &[
    "Trim",
    "Magic Wand",
    "Adjust",
    "Intersect",
    "Fillet/Chamfer…",
    "Resize…",
    "Trim Elements to Roof/Shell",
];
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ReshapeSession {
    pub name: String,
    ids: Vec<u64>,
    revision: u64,
    anchor: Option<Point>,
    reference: Option<Point>,
    pub dialog: bool,
    graphical: bool,
    scale: f64,
    thickness: bool,
    text: bool,
    radius: f64,
    chamfer: bool,
    error: String,
    target: Option<ResizeTarget>,
    scope: (u32, Option<u64>),
    navigation_press: bool,
    model_space: Option<bool>,
}
#[derive(Clone, Debug, PartialEq)]
enum ResizeTarget {
    Image(crate::drawings::SourcePage, f64),
    Cad(crate::cad_reference::Underlay),
}
impl ReshapeSession {
    fn new(name: &str, ids: Vec<u64>, revision: u64) -> Self {
        Self {
            name: name.into(),
            ids,
            revision,
            anchor: None,
            reference: None,
            dialog: matches!(name, "Resize…" | "Fillet/Chamfer…"),
            graphical: true,
            scale: 1.,
            thickness: true,
            text: true,
            radius: 0.25,
            chamfer: false,
            error: String::new(),
            target: None,
            scope: (0, None),
            navigation_press: false,
            model_space: None,
        }
    }
}
impl AtelierApp {
    pub(super) fn reshape_navigation_input(&mut self, ui: &Ui, pan: bool) {
        if ui.input(|i| i.pointer.primary_down() && (pan || i.key_down(Key::Space))) {
            if let Some(session) = self.reshape_session.as_mut() {
                session.navigation_press = true;
            }
        }
    }
    fn trim_command_down(ctx: &Context) -> bool {
        ctx.input(|i| {
            i.modifiers.mac_cmd && !i.modifiers.alt && !i.modifiers.shift && !i.modifiers.ctrl
        })
    }
    pub(super) fn trim_modifier_active(&self, ctx: &Context) -> bool {
        (Self::trim_command_down(ctx) || self.trim_shortcut_gesture)
            && self.reshape_session.is_none()
            && self.edit_dialog.is_none()
            && self.pointer_drag.is_none()
            && self.drag.is_none()
            && !self.trace.pointer_mode_active()
            && !self.orientation_pick_active
            && self.rotated_grid_tool.is_none()
            && !self.pick_armed
            && !self.inject_armed
    }
    pub(super) fn reshape_enabled(&self, name: &str) -> bool {
        if name == "Trim Elements to Roof/Shell" || (self.view == View::Model && name != "Resize…")
        {
            return false;
        }
        if self.reshape_session.is_some()
            || self.edit_dialog.is_some()
            || self.pointer_drag.is_some()
        {
            return false;
        }
        if name == "Resize…" && self.selected_resize_target().is_some() {
            return !self.cad_canvas_edit_active() && self.drawings_ui.mode.is_none();
        }
        if name == "Trim" {
            return true;
        }
        if name == "Magic Wand" {
            return matches!(
                self.host.document.editor.tool,
                Tool::Wall | Tool::Slab | Tool::Polyline
            );
        }
        let ids = self.host.document.editor.selection_ids();
        if ids.is_empty()
            || ids
                .iter()
                .any(|id| self.host.document.editor.locked_element(*id))
        {
            return false;
        }
        if !self.host.document.editor.project.edit_state.suspend_groups
            && self
                .host
                .document
                .editor
                .project
                .edit_state
                .groups
                .iter()
                .any(|g| g.iter().any(|id| ids.contains(id)))
        {
            return false;
        }
        let es: Vec<_> = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| ids.contains(&e.id))
            .collect();
        let paths: Vec<_> = es
            .iter()
            .filter_map(|e| reshape::straight_path(e))
            .collect();
        let hosted =
            self.host.document.editor.project.elements.iter().any(
                |e| matches!(e.shape,Shape::Opening{host_wall,..} if ids.contains(&host_wall)),
            );
        match name {
            "Resize…" => es.iter().all(|e| !matches!(e.shape, Shape::Opening { .. })),
            "Adjust" => !hosted && paths.len() == ids.len(),
            "Intersect" => {
                !hosted && ids.len() == 2 && paths.len() == 2 && paths.iter().all(|p| p.len() == 2)
            }
            "Fillet/Chamfer…" => {
                !hosted
                    && paths.len() == ids.len()
                    && ((ids.len() == 1 && paths[0].len() > 2)
                        || (ids.len() == 2
                            && paths.iter().all(|p| p.len() == 2)
                            && es[0].kind() == es[1].kind()))
            }
            _ => false,
        }
    }
    pub(super) fn reshape_tip(&self, name: &str) -> String {
        let detail = match name {
            "Trim" => {
                "Hold Cmd and click a straight wall or polyline segment to trim; release Cmd to exit"
            }
            "Magic Wand" => {
                "Choose Wall, Slab or Polyline; trace straight edges or enclosed regions"
            }
            "Adjust" => "Select straight walls or polylines, then click an edge or draw a boundary",
            "Intersect" => {
                "Select two straight walls or two-node lines; grouped elements require Suspend Groups"
            }
            "Fillet/Chamfer…" => {
                "Two straight lines or polyline corners; walls support Chamfer only"
            }
            "Resize…" => "Set a ratio or define it graphically, then click a fixed point",
            _ => "Associative roof/shell trimming is not implemented yet",
        };
        format!(
            "{}\n{}",
            self.language.translate(name),
            self.language.translate(detail)
        )
    }
    pub(super) fn reshape_toolbar(&mut self, ui: &mut Ui) {
        for &name in COMMANDS {
            let enabled = self.reshape_enabled(name);
            let selected = self
                .reshape_session
                .as_ref()
                .is_some_and(|s| s.name == name);
            let tip = self.reshape_tip(name);
            let response = ui
                .add_enabled_ui(enabled, |ui| {
                    let (r, response) = ui.allocate_exact_size(vec2(28., 28.), Sense::click());
                    #[cfg(test)]
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(Id::new(("reshape_button", name)), r));
                    response.widget_info(|| {
                        WidgetInfo::labeled(
                            WidgetType::Button,
                            enabled,
                            self.language.translate(name),
                        )
                    });
                    if response.hovered() || selected {
                        ui.painter().rect_filled(r, 3., PANEL_ALT);
                    }
                    Self::paint_tool_icon(
                        ui.painter(),
                        r.shrink(5.),
                        name,
                        if enabled { INK } else { MUTED },
                    );
                    response
                })
                .inner
                .on_hover_text(&tip)
                .on_disabled_hover_text(&tip);
            if response.clicked() {
                self.dispatch_edit(name);
            }
        }
    }
    pub(super) fn start_reshape(&mut self, name: &str) {
        self.wall_edit = None;

        self.disarm_transfer();
        self.host.document.editor.cancel_wall_draft();
        self.host.document.editor.cancel_polyline();
        self.host.document.editor.anchor = None;
        if name == "Intersect" {
            if let Err(e) = self
                .host
                .document
                .editor
                .reshape(ReshapeCommand::Intersect {
                    ids: self.host.document.editor.selection_ids(),
                })
            {
                self.host.document.editor.status = e;
            }
            return;
        }
        let mut session = ReshapeSession::new(
            name,
            self.host.document.editor.selection_ids(),
            self.host.document.editor.revision,
        );
        session.scope = (
            self.host.document.editor.story,
            self.host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
        );
        if name == "Resize…" {
            session.target = self.selected_resize_target();
            self.drawings_ui.settings = false;
            self.drawings_ui.manager = false;
        }
        self.reshape_session = Some(session);
        self.host.document.editor.status = match name {
            "Trim" => "Click the segment to trim · Escape cancels",
            "Magic Wand" => "Hover an edge or enclosed region, then click · Escape cancels",
            "Adjust" => "Click a boundary edge or two points · Escape cancels",
            _ => "Set reshape parameters",
        }
        .into();
    }
    pub(super) fn reshape_dialog(&mut self, ctx: &Context) {
        let Some(mut s) = self.reshape_session.take() else {
            return;
        };
        if !s.dialog {
            self.reshape_session = Some(s);
            return;
        }
        let mut ok = false;
        let mut cancel = false;
        let lang = self.language;
        let wall = s.ids.iter().any(|id| {
            self.host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| e.id == *id && matches!(e.shape, Shape::Wall { .. }))
        });
        if wall && s.name == "Fillet/Chamfer…" {
            s.chamfer = true;
        }
        let modal = Modal::new(Id::new("reshape_parameters")).show(ctx, |ui| {
            ui.set_width(450.);
            ui.heading(lang.translate(&s.name));
            ui.separator();
            if s.name == "Resize…" {
                ui.checkbox(&mut s.graphical, lang.translate("Define graphically"));
                ui.add_enabled_ui(!s.graphical, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(lang.translate("Scale factor"));
                        ui.add(
                            DragValue::new(&mut s.scale)
                                .speed(0.01)
                                .range(0.001..=1000.),
                        );
                        ui.label(format!("{:.1}%", s.scale * 100.));
                    });
                });
                if s.target.is_none() {
                    ui.checkbox(
                        &mut s.thickness,
                        lang.translate("Resize wall thickness/height and beam/column sections"),
                    );
                    ui.checkbox(&mut s.text, lang.translate("Resize text entities"));
                }
                ui.label(
                    lang.translate(if matches!(self.view, View::Model | View::Split) {
                        "Pick resize points on the active floor plane"
                    } else {
                        "After OK, click the fixed point in the plan"
                    }),
                );
            } else {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!wall, |ui| {
                        ui.radio_value(&mut s.chamfer, false, lang.translate("Fillet"));
                    });
                    ui.radio_value(&mut s.chamfer, true, lang.translate("Chamfer"));
                });
                ui.horizontal(|ui| {
                    ui.label(lang.translate("Radius"));
                    ui.add(DragValue::new(&mut s.radius).speed(0.01).suffix(" m"));
                });
                ui.label(lang.translate(
                    "Polyline: apply to all corners; radius is limited by adjacent edges",
                ));
                if wall {
                    ui.label(lang.translate("Curved walls are not supported; choose Chamfer"));
                }
            }
            if !s.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, lang.translate(&s.error));
            }
            ui.separator();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let response = ui.button(lang.translate("OK"));
                #[cfg(test)]
                ui.ctx()
                    .data_mut(|data| data.insert_temp(Id::new("reshape_ok"), response.rect));
                ok = response.clicked();
                cancel = ui.button(lang.translate("Cancel")).clicked();
            });
        });
        if cancel || modal.should_close() {
            self.host.document.editor.status = "Reshape cancelled".into();
            return;
        }
        if ok {
            if s.name == "Trim" {
                // Each cut (including after undo) resolves against the current model.
                s.revision = self.host.document.editor.revision;
            }
            if s.revision != self.host.document.editor.revision {
                s.error = "Project changed; reopen this command".into();
            } else if s.name == "Resize…" {
                s.dialog = false;
                self.host.document.editor.status = "Click the fixed point · Escape cancels".into();
            } else {
                match self.host.document.editor.reshape(ReshapeCommand::Corner {
                    ids: s.ids.clone(),
                    radius: s.radius,
                    chamfer: s.chamfer,
                }) {
                    Ok(()) => return,
                    Err(e) => s.error = e,
                }
            }
        }
        self.reshape_session = Some(s);
    }
    pub(super) fn reshape_canvas(&mut self, ui: &mut Ui, r: Rect, response: &Response) -> bool {
        self.reshape_canvas_in_space(ui, r, response, false)
    }
    pub(super) fn reshape_model_canvas(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
    ) -> bool {
        self.reshape_canvas_in_space(ui, r, response, true)
    }
    fn reshape_canvas_in_space(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
        model: bool,
    ) -> bool {
        let cmd_trim = !model && self.trim_modifier_active(ui.ctx());
        let magic_transient = !model
            && !cmd_trim
            && !self.canvas_editing_owns_input()
            && !self.canvas_keyboard_blocked(ui)
            && self.canvas_pick_idle()
            && !ui.input(|i| {
                i.modifiers.shift || i.modifiers.alt || i.modifiers.command || i.modifiers.ctrl
            })
            && self.reshape_session.is_none()
            && self.edit_dialog.is_none()
            && self.pointer_drag.is_none()
            && self.host.document.editor.anchor.is_none()
            && self.host.document.editor.wall_points.is_empty()
            && self.host.document.editor.polyline_points.is_empty()
            && ui.input(|i| i.key_down(Key::Space))
            && matches!(
                self.host.document.editor.tool,
                Tool::Wall | Tool::Slab | Tool::Polyline
            );
        let transient = cmd_trim || magic_transient;
        if cmd_trim {
            if response.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
                self.trim_shortcut_gesture = true;
            }
            if ui.input(|i| i.pointer.primary_released() || !i.focused) {
                self.trim_shortcut_gesture = false;
            }
            // Swallow a release belonging to Trim even if Cmd was released first.
            if !Self::trim_command_down(ui.ctx()) {
                return true;
            }
        }
        if magic_transient {
            self.start_reshape("Magic Wand");
        }
        let session = if cmd_trim {
            Some(ReshapeSession::new(
                "Trim",
                self.host.document.editor.selection_ids(),
                self.host.document.editor.revision,
            ))
        } else {
            self.reshape_session.take()
        };
        let Some(mut s) = session else {
            return false;
        };
        if s.navigation_press && ui.input(|i| i.pointer.primary_released()) {
            s.navigation_press = false;
            self.reshape_session = Some(s);
            return true;
        }
        if s.dialog {
            self.reshape_session = Some(s);
            return true;
        }
        if s.name == "Trim" {
            // Each cut (including after undo) resolves against the current model.
            s.revision = self.host.document.editor.revision;
        }
        if s.revision != self.host.document.editor.revision {
            self.host.document.editor.status = "Project changed; reopen this command".into();
            return true;
        }
        if s.name == "Resize…"
            && s.scope
                != (
                    self.host.document.editor.story,
                    self.host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet,
                )
        {
            self.host.document.editor.status = "Project changed; reopen this command".into();
            return true;
        }
        let Some(pos) = response.hover_pos().filter(|p| r.contains(*p)) else {
            if !transient {
                self.reshape_session = Some(s);
            }
            return true;
        };
        if s.model_space.is_some_and(|space| space != model) || (model && s.target.is_some()) {
            self.reshape_session = Some(s);
            return true;
        }
        let elevation = self
            .host
            .document
            .editor
            .project
            .elevation(self.host.document.editor.story);
        let point = if model {
            let Some(point) = Self::screen_to_ground(&self.camera, r, pos, elevation) else {
                self.reshape_session = Some(s);
                return true;
            };
            point
        } else {
            self.world(r, pos)
        };
        let screen = |point: Point| {
            if model {
                let q = self
                    .camera
                    .matrix(r.aspect_ratio().into())
                    .project_point3(glam::DVec3::new(point.x, point.y, elevation));
                pos2(
                    f64::from(r.left()) + (q.x + 1.) * f64::from(r.width()) * 0.5,
                    f64::from(r.top()) + (1. - q.y) * f64::from(r.height()) * 0.5,
                )
            } else {
                self.screen(r, point)
            }
        };
        if s.target.is_some() {
            return self.resize_target_canvas(ui, r, response, s, point, pos);
        }
        let tolerance = 7. / self.plan_scale;
        if matches!(s.name.as_str(), "Trim" | "Magic Wand") {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            Self::paint_tool_icon(
                ui.painter(),
                Rect::from_min_size(pos + vec2(3., 3.), vec2(22., 22.)),
                &s.name,
                INK,
            );
        } else {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        let edge = reshape::edge_at(
            &self.host.document.editor.project,
            self.host.document.editor.story,
            point,
            tolerance,
            if s.name == "Adjust" { &s.ids } else { &[] },
        );
        let mut command = None;
        let mut preview = None;
        let mut error = None;
        match s.name.as_str() {
            "Trim" => {
                if let Some((id, _, _)) = edge {
                    command = Some(ReshapeCommand::Trim {
                        id,
                        point,
                        story: self.host.document.editor.story,
                    });
                }
            }
            "Adjust" => {
                let boundary = s
                    .anchor
                    .map(|a| (a, point))
                    .or_else(|| edge.map(|(_, a, b)| (a, b)));
                if let Some((a, b)) = boundary {
                    command = Some(ReshapeCommand::Adjust {
                        ids: s.ids.clone(),
                        a,
                        b,
                    });
                    ui.painter_at(r)
                        .line_segment([screen(a), screen(b)], Stroke::new(2., ACCENT));
                }
            }
            "Resize…" => {
                if let Some(origin) = s.anchor {
                    let scale = if s.graphical {
                        s.reference
                            .map(|reference| origin.distance(point) / origin.distance(reference))
                            .unwrap_or(1.)
                    } else {
                        s.scale
                    };
                    if !s.graphical || s.reference.is_some() {
                        command = Some(ReshapeCommand::Resize {
                            ids: s.ids.clone(),
                            origin,
                            scale,
                            thickness: s.thickness,
                            text: s.text,
                        });
                    }
                    ui.painter_at(r)
                        .line_segment([screen(origin), pos], Stroke::new(1.5, ACCENT));
                } else if !s.graphical {
                    command = Some(ReshapeCommand::Resize {
                        ids: s.ids.clone(),
                        origin: point,
                        scale: s.scale,
                        thickness: s.thickness,
                        text: s.text,
                    });
                }
            }
            "Magic Wand" => {
                match reshape::trace(
                    &self.host.document.editor.project,
                    self.host.document.editor.story,
                    &s.ids,
                    point,
                    tolerance,
                ) {
                    Ok(path) => preview = Some(vec![path]),
                    Err(e) => error = Some(e),
                }
            }
            _ => {}
        }
        if let Some(c) = &command {
            match self
                .host
                .document
                .editor
                .preview_reshape(c)
                .and_then(|(p, ids)| {
                    self.host.document.editor.preview_plan_paths(
                        &p,
                        &ids,
                        self.host.document.editor.story,
                    )
                }) {
                Ok(paths) => preview = Some(paths),
                Err(e) => error = Some(e),
            }
        }
        if let Some(paths) = preview {
            for path in paths {
                for w in path.windows(2) {
                    ui.painter_at(r)
                        .line_segment([screen(w[0]), screen(w[1])], Stroke::new(2.5, ACCENT));
                }
            }
        }
        if response.clicked_by(PointerButton::Primary) {
            if s.name == "Magic Wand" {
                match self.host.document.editor.magic_wand(point, tolerance) {
                    Ok(()) => return true,
                    Err(e) => self.host.document.editor.status = e,
                }
            } else if s.name == "Adjust" && s.anchor.is_none() && edge.is_none() {
                s.anchor = Some(point);
                self.host.document.editor.status =
                    "Click the second boundary point · Escape cancels".into();
            } else if s.name == "Resize…" && s.graphical && s.anchor.is_none() {
                s.anchor = Some(point);
                s.model_space = Some(model);
                self.host.document.editor.status =
                    "Click the reference distance point · Escape cancels".into();
            } else if s.name == "Resize…" && s.graphical && s.reference.is_none() {
                if s.anchor.unwrap().distance(point) > 0.01 {
                    s.reference = Some(point);
                    self.host.document.editor.status =
                        "Click the new distance point · Escape cancels".into();
                }
            } else if let Some(c) = command {
                match self.host.document.editor.reshape(c) {
                    Ok(()) => {
                        if s.name == "Trim" && !transient {
                            s.revision = self.host.document.editor.revision;
                            self.reshape_session = Some(s);
                        }
                        return true;
                    }
                    Err(e) => self.host.document.editor.status = e,
                }
            } else {
                self.host.document.editor.status =
                    error.unwrap_or_else(|| "Click a supported edge".into());
            }
        }
        // Modifier modes exist only for this frame; explicit toolbar/menu modes persist.
        if !transient {
            self.reshape_session = Some(s);
        }
        true
    }
}
