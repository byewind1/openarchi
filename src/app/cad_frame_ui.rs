// Transient canvas adapter over CadFrame::edited and the ordinary CAD command.
use super::wall_node_ui::WallPetCommand;
use crate::cad_frame::CadFrame;

#[derive(Clone, Copy, Debug)]
struct CadFrameHit {
    index: usize,
    node: bool,
    point: Point,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum CadFrameMode {
    Rectangle,
    Polygon,
    Contour(WallPetCommand),
}
struct CadFrameEdit {
    context: crate::application_host::CommandContext,
    original: Underlay,
    worksheet: Option<u64>,
    story: u32,
    frame: CadFrame,
    mode: CadFrameMode,
    hit: Option<CadFrameHit>,
    anchor: Option<Point>, // world coordinates, for the shared numeric tracker
    current: Option<Point>,
    points: crate::creation_input::PolygonCreationInput,
    candidate: Option<Underlay>,
    tracker: super::drag_tracker::DragTracker,
    palette_at: Pos2,
    palette: Option<Rect>,
    panel: Option<Rect>,
    error: String,
    navigation_press: bool,
    corner: f64, // world metres; converted only at the geometry boundary
}
impl CadFrameEdit {
    fn valid_context(&self, app: &AtelierApp) -> bool {
        self.context == app.host.context()
            && self.worksheet
                == app
                    .host
                    .document
                    .editor
                    .project
                    .plan_options
                    .active_worksheet
            && self.story == app.host.document.editor.story
            && matches!(app.view, View::Plan | View::Split)
            && app.host.document.editor.tool == Tool::Select
    }
    fn polygon_mode(&self) -> bool {
        matches!(
            self.mode,
            CadFrameMode::Polygon
                | CadFrameMode::Contour(
                    WallPetCommand::AddPolygon | WallPetCommand::SubtractPolygon
                )
        )
    }
    fn commands(&self) -> Vec<WallPetCommand> {
        use WallPetCommand::*;
        let mut commands = if self.hit.is_some_and(|h| h.node) {
            vec![MoveNode, Fillet, Chamfer, OffsetAll]
        } else {
            vec![InsertNode, Curve, Tangent, OffsetEdge, OffsetAll]
        };
        if let Some(hit) = self.hit
            && self.frame.arcs.get(hit.index).copied().flatten().is_some()
            && !hit.node
        {
            commands.insert(1, InsertArcNode);
        }
        if !self.frame.arcs.iter().any(Option::is_some) {
            commands.extend([AddPolygon, SubtractPolygon]);
        }
        commands
    }
}
impl AtelierApp {
    fn cad_frame_source_frame(&self, u: &Underlay) -> Option<CadFrame> {
        u.frame.clone().or_else(|| {
            self.host
                .document
                .editor
                .project
                .drawings
                .cad_sources
                .iter()
                .find(|s| s.id == u.source)?
                .report
                .bounds
                .map(CadFrame::rectangle)
        })
    }
    fn cad_frame_hit(&self, world: Point) -> Option<CadFrameHit> {
        let u = self.cad_canvas_selected()?;
        let frame = self.cad_frame_source_frame(u)?;
        let q = u.transform.native(world);
        let native = Point::new(q[0], q[1]);
        let tolerance = 6. / (self.plan_scale * u.transform.metres_per_unit);
        if let Some((index, &point)) = frame.points[..frame.points.len() - 1]
            .iter()
            .enumerate()
            .filter(|(_, p)| p.distance(native) <= tolerance)
            .min_by(|(_, a), (_, b)| a.distance(native).total_cmp(&b.distance(native)))
        {
            return Some(CadFrameHit {
                index,
                node: true,
                point,
            });
        }
        let (index, point, distance) = frame.geometry().ok()?.closest_boundary(native)?;
        (distance <= tolerance).then_some(CadFrameHit {
            index,
            node: false,
            point,
        })
    }
    fn cad_frame_new_edit(
        &self,
        original: Underlay,
        frame: CadFrame,
        mode: CadFrameMode,
        at: Pos2,
    ) -> CadFrameEdit {
        CadFrameEdit {
            context: self.host.context(),
            worksheet: self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            story: self.host.document.editor.story,
            original,
            frame,
            mode,
            hit: None,
            anchor: None,
            current: None,
            points: Default::default(),
            candidate: None,
            tracker: super::drag_tracker::DragTracker::for_cad(),
            palette_at: at,
            palette: None,
            panel: None,
            error: String::new(),
            navigation_press: false,
            corner: 0.1,
        }
    }
    fn cad_frame_begin_creation(&mut self, polygon: bool) {
        let Some(original) = self.cad_canvas_selected().cloned() else {
            return;
        };
        if original.locked {
            return;
        }
        let Some(frame) = self.cad_frame_source_frame(&original) else {
            return;
        };
        self.cad_ui.edit = None;
        self.cad_ui.frame_edit = Some(self.cad_frame_new_edit(
            original,
            frame,
            if polygon {
                CadFrameMode::Polygon
            } else {
                CadFrameMode::Rectangle
            },
            Pos2::ZERO,
        ));
        self.host.document.editor.status = if polygon {
            "Click polygon nodes; close the polygon to crop"
        } else {
            "Click two opposite corners to crop"
        }
        .into();
    }
    fn cad_frame_begin_contour(&mut self, hit: CadFrameHit, _world: Point, at: Pos2) {
        let Some(original) = self.cad_canvas_selected().cloned() else {
            return;
        };
        let Some(frame) = self.cad_frame_source_frame(&original) else {
            return;
        };
        let anchor = original.transform.world([hit.point.x, hit.point.y]);
        let mut edit = self.cad_frame_new_edit(
            original,
            frame,
            CadFrameMode::Contour(if hit.node {
                WallPetCommand::MoveNode
            } else {
                WallPetCommand::OffsetEdge
            }),
            at + vec2(20., 20.),
        );
        edit.hit = Some(hit);
        edit.anchor = Some(anchor);
        edit.current = Some(anchor);
        self.cad_ui.edit = None;
        self.cad_ui.frame_edit = Some(edit);
    }
    fn cad_frame_shortcuts(&mut self, ctx: &Context) -> bool {
        let Some(edit) = self.cad_ui.frame_edit.as_ref() else {
            return false;
        };
        if !edit.valid_context(self) {
            self.cad_ui.frame_edit = None;
            return false;
        }
        if self.navigation.mode != viewport_navigation::Mode::Edit || self.host.measurement.active()
        {
            return false;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            let edit = self.cad_ui.frame_edit.as_mut().unwrap();
            if !edit.tracker.cancel_input() {
                self.cad_ui.frame_edit = None;
                self.host.document.editor.status = "CAD frame edit cancelled".into();
            }
            return true;
        }
        if !ctx.text_edit_focused()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace))
        {
            let edit = self.cad_ui.frame_edit.as_mut().unwrap();
            if edit.polygon_mode() {
                edit.points.backtrack();
                edit.candidate = None;
                edit.tracker.cancel_input();
            }
        }
        true
    }
    fn cad_frame_candidate(
        &self,
        edit: &mut CadFrameEdit,
        include_cursor: bool,
    ) -> Result<(), String> {
        use crate::slab_geometry::SlabChange as C;
        use WallPetCommand::*;
        let to_native = |world: Point| {
            let q = edit.original.transform.native(world);
            Point::new(q[0], q[1])
        };
        let current = edit.current.ok_or("Choose a frame point")?;
        let frame = match edit.mode {
            CadFrameMode::Rectangle => {
                let a = to_native(edit.anchor.ok_or("Choose a frame point")?);
                let b = to_native(current);
                CadFrame::rectangle([a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y)])
            }
            CadFrameMode::Polygon | CadFrameMode::Contour(AddPolygon | SubtractPolygon) => {
                let mut points = edit.points.points().to_vec();
                if include_cursor && points.last().is_none_or(|p| p.distance(current) > 1e-10) {
                    points.push(current);
                }
                if points.len() < 3 {
                    return Err("CAD frame needs at least three nodes".into());
                }
                let mut native: Vec<_> = points.into_iter().map(to_native).collect();
                if edit.mode == CadFrameMode::Polygon {
                    if native.first() != native.last() {
                        native.push(native[0]);
                    }
                    CadFrame {
                        points: native,
                        arcs: vec![],
                    }
                } else {
                    let change = if edit.mode == CadFrameMode::Contour(AddPolygon) {
                        C::AddPolygon(native)
                    } else {
                        C::SubtractPolygon(native)
                    };
                    edit.frame.edited(
                        edit.hit.map_or(0, |h| h.index),
                        &change,
                        to_native(edit.anchor.unwrap()),
                        to_native(current),
                    )?
                }
            }
            CadFrameMode::Contour(command) => {
                let change = match command {
                    InsertNode => C::InsertNode,
                    InsertArcNode => C::InsertArcNode,
                    MoveNode => C::MoveNode,
                    Curve => C::Curve,
                    Tangent => C::Tangent,
                    OffsetEdge => C::OffsetEdge,
                    OffsetAll => C::OffsetAll,
                    Fillet => C::Fillet(edit.corner / edit.original.transform.metres_per_unit),
                    Chamfer => C::Chamfer(edit.corner / edit.original.transform.metres_per_unit),
                    _ => return Err("Unsupported CAD frame edit".into()),
                };
                edit.frame.edited(
                    edit.hit.ok_or("Choose a frame edge")?.index,
                    &change,
                    to_native(edit.anchor.unwrap()),
                    to_native(current),
                )?
            }
        };
        let request = self.cad_canvas_request(
            edit.original.clone(),
            CadAction::SetFrame { frame: Some(frame) },
        );
        edit.candidate = crate::cad_edit::preview(&self.host.document.editor.project, &request)?;
        edit.error.clear();
        Ok(())
    }
    fn cad_frame_confirm(&mut self, edit: &CadFrameEdit) -> Result<(), String> {
        let candidate = edit.candidate.as_ref().ok_or("Invalid CAD frame")?;
        self.cad_canvas_commit(self.cad_canvas_request(
            edit.original.clone(),
            CadAction::SetFrame {
                frame: candidate.frame.clone(),
            },
        ))
    }
    fn cad_frame_input(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &Response,
        interactive: bool,
    ) -> bool {
        let Some(mut edit) = self.cad_ui.frame_edit.take() else {
            return false;
        };
        if !edit.valid_context(self) {
            self.host.document.editor.status = "CAD edit context changed; preview cancelled".into();
            return true;
        }
        if edit.navigation_press {
            // The whole navigation press/release belongs to navigation even
            // when Space is released in the same event batch as the pointer.
            if !ui.input(|i| i.pointer.button_down(PointerButton::Primary)) {
                edit.navigation_press = false;
            }
            self.cad_ui.frame_edit = Some(edit);
            return true;
        }
        if !interactive
            || !ui.input(|i| i.focused)
            || self.navigation.mode != viewport_navigation::Mode::Edit
            || self.host.measurement.active()
            || ui.input(|i| {
                i.key_down(Key::Space)
                    || i.pointer.button_down(PointerButton::Secondary)
                    || i.pointer.button_down(PointerButton::Middle)
            })
        {
            edit.navigation_press = true;
            self.cad_ui.frame_edit = Some(edit);
            return true;
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let on_panel = pointer.is_some_and(|p| {
            edit.panel.is_some_and(|r| r.contains(p))
                || edit.palette.is_some_and(|r| r.contains(p))
                || edit.tracker.owns_pointer(p)
        });
        let clicked = response.clicked_by(PointerButton::Primary) && !on_panel;
        let mut enter = false;
        let mut valid = true;
        if let Some(pointer) = pointer {
            let raw = if on_panel || !rect.contains(pointer) {
                edit.current
                    .or(edit.anchor)
                    .unwrap_or_else(|| self.world(rect, pointer))
            } else {
                self.world(rect, pointer)
            };
            if let Some(anchor) = edit.anchor {
                let mut offset = Point::new(raw.x - anchor.x, raw.y - anchor.y);
                // Offset/curve distance is measured perpendicular to the touched
                // edge, matching the shared contour geometry's signed displacement.
                if matches!(
                    edit.mode,
                    CadFrameMode::Contour(
                        WallPetCommand::OffsetEdge
                            | WallPetCommand::OffsetAll
                            | WallPetCommand::Curve
                    )
                ) && let Some(hit) = edit.hit
                {
                    if let Ok(geometry) = edit.frame.geometry()
                        && let Some(native_normal) = geometry.edge_normal(hit.index, hit.point)
                    {
                        let (sin, cos) = edit.original.transform.angle.to_radians().sin_cos();
                        let normal = Point::new(
                            native_normal.x * cos - native_normal.y * sin,
                            native_normal.x * sin + native_normal.y * cos,
                        );
                        let distance = offset.x * normal.x + offset.y * normal.y;
                        offset = Point::new(normal.x * distance, normal.y * distance);
                    }
                }
                if ui.input(|i| i.modifiers.shift)
                    && matches!(edit.mode, CadFrameMode::Contour(WallPetCommand::MoveNode))
                {
                    if offset.x.abs() > offset.y.abs() {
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
                let events = if ui.ctx().text_edit_focused() {
                    vec![]
                } else {
                    ui.input(|i| i.events.clone())
                };
                let result = edit.tracker.update(
                    &events,
                    offset,
                    scale,
                    unit,
                    anchor,
                    self.host.document.editor.project.plan_options.user_origin,
                    true,
                    self.shortcut_overrides(),
                );
                enter = result.1;
                valid = result.2;
                edit.current = Some(Point::new(anchor.x + result.0.x, anchor.y + result.0.y));
                if let Err(error) = self.cad_frame_candidate(&mut edit, true) {
                    edit.error = error;
                    edit.candidate = None;
                }
            } else {
                edit.current = Some(raw);
            }
        }
        if valid && (clicked || enter) {
            if edit.polygon_mode() {
                if let Some(current) = edit.current {
                    let closed = edit.points.points().first().is_some_and(|first| {
                        self.screen(rect, *first)
                            .distance(self.screen(rect, current))
                            < 7.
                    }) && edit.points.points().len() >= 3;
                    let finish =
                        closed || response.double_clicked_by(PointerButton::Primary) || enter;
                    if finish {
                        if let Err(error) = self.cad_frame_candidate(&mut edit, !closed) {
                            edit.error = error;
                            edit.candidate = None;
                        } else if let Err(error) = self.cad_frame_confirm(&edit) {
                            edit.error = error;
                        } else {
                            return true;
                        }
                    } else if let Err(error) = edit.points.accept(current.into()) {
                        edit.error = error;
                    } else {
                        edit.anchor = Some(current);
                        edit.tracker = super::drag_tracker::DragTracker::for_cad();
                    }
                }
            } else if edit.anchor.is_none() {
                edit.anchor = edit.current;
            } else if let Err(error) = self.cad_frame_confirm(&edit) {
                edit.error = error;
            } else {
                return true;
            }
        }
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        self.cad_ui.frame_edit = Some(edit);
        true
    }
    fn paint_cad_frame_boundary(&self, ui: &Ui, rect: Rect, original: &Underlay) {
        let candidate = self.cad_canvas_preview_underlay(original.id);
        let u = candidate.as_ref().unwrap_or(original);
        let Some(frame) = self.cad_frame_source_frame(u) else {
            return;
        };
        let Ok(geometry) = frame.geometry() else {
            return;
        };
        let error = 0.35 / (self.plan_scale * u.transform.metres_per_unit);
        let mut path: Vec<_> = geometry
            .display_path_with_error(error)
            .into_iter()
            .map(|p| self.screen(rect, u.transform.world([p.x, p.y])))
            .collect();
        if let Some(first) = path.first().copied() {
            path.push(first);
        }
        let painter = ui.painter_at(rect);
        painter.add(egui::Shape::line(path, Stroke::new(1.5, ACCENT)));
        for p in frame.points.iter().take(frame.points.len() - 1) {
            painter.circle_filled(self.screen(rect, u.transform.world([p.x, p.y])), 3., ACCENT);
        }
    }
    fn paint_cad_frame_edit(&mut self, ui: &mut Ui, rect: Rect) {
        let Some(mut edit) = self.cad_ui.frame_edit.take() else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let mut refresh = false;
        if let CadFrameMode::Contour(command) = edit.mode {
            let commands = edit.commands();
            let (palette, chosen, _) = self.edit_pet_buttons(
                ui.ctx(),
                edit.palette_at,
                Some(command),
                false,
                &commands,
                &[],
            );
            edit.palette = Some(palette);
            if let Some(command) = chosen {
                edit.mode = CadFrameMode::Contour(command);
                edit.points = Default::default();
                edit.tracker = super::drag_tracker::DragTracker::for_cad();
                edit.candidate = None;
                edit.error.clear();
                refresh = true;
            }
        }
        let area = Area::new(Id::new("cad_frame_numeric"))
            .order(Order::Foreground)
            .fixed_pos(rect.left_top() + vec2(8., 8.))
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width((rect.width() - 32.).max(180.));
                    ui.label(self.language.translate("Edit CAD frame"));
                    ui.label(self.language.translate(if edit.polygon_mode() {
                        "Click polygon nodes; close the polygon to crop"
                    } else if edit.mode == CadFrameMode::Rectangle {
                        "Click two opposite corners to crop"
                    } else {
                        "Click to confirm; Escape to cancel"
                    }));
                    if matches!(
                        edit.mode,
                        CadFrameMode::Contour(WallPetCommand::Fillet | WallPetCommand::Chamfer)
                    ) {
                        ui.horizontal(|ui| {
                            ui.label(self.language.translate("Radius / distance"));
                            refresh |= ui
                                .add(
                                    DragValue::new(&mut edit.corner)
                                        .speed(0.01)
                                        .max_decimals(6)
                                        .suffix(" m"),
                                )
                                .changed();
                        });
                    }
                    if !edit.error.is_empty() {
                        ui.colored_label(
                            Color32::from_rgb(200, 60, 45),
                            self.language.translate(&edit.error),
                        );
                    }
                    ui.horizontal(|ui| {
                        confirm = ui
                            .add_enabled(
                                edit.candidate.is_some(),
                                Button::new(self.language.translate("Apply")),
                            )
                            .clicked();
                        cancel = ui.button(self.language.translate("Cancel")).clicked();
                    });
                });
            });
        if refresh && let Err(error) = self.cad_frame_candidate(&mut edit, true) {
            edit.error = error;
            edit.candidate = None;
        }
        edit.panel = Some(area.response.rect);
        self.cad_ui.palette_rect = Some(area.response.rect);
        if let Some(anchor) = edit.anchor
            && let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
        {
            let current = edit.current.unwrap_or(anchor);
            let offset = Point::new(current.x - anchor.x, current.y - anchor.y);
            let (scale, unit) = super::drag_tracker::DragTracker::unit(
                self.host
                    .document
                    .editor
                    .project
                    .plan_options
                    .dimension_style,
            );
            edit.tracker.paint(
                ui,
                rect,
                pointer,
                offset,
                scale,
                unit,
                self.language,
                0,
                true,
                self.shortcut_overrides(),
            );
        }
        if edit.polygon_mode() {
            let mut points = edit.points.points().to_vec();
            if let Some(current) = edit.current {
                points.push(current);
            }
            if points.len() > 1 {
                ui.painter_at(rect).add(egui::Shape::line(
                    points.into_iter().map(|p| self.screen(rect, p)).collect(),
                    Stroke::new(1.5, ACCENT),
                ));
            }
        }
        if confirm {
            if let Err(error) = self.cad_frame_confirm(&edit) {
                edit.error = error;
            } else {
                return;
            }
        }
        if !cancel {
            self.cad_ui.frame_edit = Some(edit);
        }
    }
}
