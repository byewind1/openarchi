//! Native 2D drawing presentation and parameter drafts over the shared model commands.
use super::*;
use crate::drafting::{DraftingGeometry, DraftingSnapshot, DraftingSpec};
use crate::transfer::TransferType;

#[derive(Default)]
pub(super) struct DraftingUi {
    pub active: Option<DraftingCreation>,
    defaults: std::collections::BTreeMap<TransferType, DraftingPreset>,
}
#[derive(Clone)]
struct DraftingPreset {
    spec: DraftingSpec,
    material: Material,
    layer: crate::layers::ElementLayer,
}
#[derive(Clone)]
pub(super) struct DraftingCreation {
    context: crate::application_host::CommandContext,
    worksheet: Option<u64>,
    story: u32,
    kind: TransferType,
    preset: DraftingPreset,
    input: crate::creation_input::PolygonCreationInput,
}

impl AtelierApp {
    pub(super) fn drafting_selection_type(&self) -> Option<TransferType> {
        self.drafting_ui.active.as_ref().map(|active| active.kind)
    }
    pub(super) fn activate_drafting_pickup(&mut self, id: u64) {
        let Some(source) = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
        else {
            return;
        };
        let picked = crate::transfer::apply_pick_up_defaults(
            source,
            &self.host.document.editor.project.transfer_settings,
        );
        let Some(parameters) = picked.drafting else {
            self.drafting_ui.active = None;
            return;
        };
        let geometry = match parameters.kind {
            TransferType::DraftingText => DraftingGeometry::Text {
                position: Point::default(),
                text: self.language.translate("Text").into(),
                height: 1.,
                angle_degrees: 0.,
                width_factor: 1.,
            },
            TransferType::DraftingPath => DraftingGeometry::Path {
                points: Vec::new(),
                arcs: Vec::new(),
            },
            TransferType::DraftingFill => DraftingGeometry::Fill { rings: Vec::new() },
            TransferType::DraftingPoint => DraftingGeometry::Point {
                position: Point::default(),
            },
            _ => return,
        };
        let preset = self
            .drafting_ui
            .defaults
            .entry(parameters.kind)
            .or_insert(DraftingPreset {
                spec: DraftingSpec {
                    geometry,
                    style: Default::default(),
                    source_identity: None,
                },
                material: Material::Plaster,
                layer: crate::layers::ElementLayer(crate::layers::ARCHICAD_LAYER),
            });
        if let Some(material) = picked.material {
            preset.material = material;
        }
        if let Some(layer) = picked.layer {
            preset.layer = layer;
        }
        if let Some(style) = parameters.style {
            preset.spec.style = style;
        }
        if let DraftingGeometry::Text {
            text,
            height,
            angle_degrees,
            width_factor,
            ..
        } = &mut preset.spec.geometry
        {
            if let Some(metrics) = parameters.text_geometry {
                *height = metrics.height;
                *angle_degrees = metrics.angle_degrees;
                *width_factor = metrics.width_factor;
            }
            if let Some(content) = parameters.text {
                *text = content;
            }
        }
        let preset = preset.clone();
        self.cancel_cad_canvas_selection();
        self.drafting_ui.active = Some(DraftingCreation {
            context: self.host.context(),
            worksheet: self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet,
            story: self.host.document.editor.story,
            kind: parameters.kind,
            preset,
            input: Default::default(),
        });
        self.host.document.editor.status = self
            .language
            .translate(
                "Create drawing primitive · click to place; Enter finishes a path; Esc cancels",
            )
            .into();
    }

    fn drafting_creation_spec(session: &DraftingCreation, cursor: Option<Point>) -> DraftingSpec {
        let mut spec = session.preset.spec.clone();
        spec.source_identity = None;
        match &mut spec.geometry {
            DraftingGeometry::Text { position, .. } | DraftingGeometry::Point { position } => {
                if let Some(point) = cursor.or_else(|| session.input.points().last().copied()) {
                    *position = point;
                }
            }
            DraftingGeometry::Path { points, arcs } => {
                *points = session
                    .input
                    .with_cursor(cursor)
                    .iter()
                    .map(|p| p.model_point())
                    .collect();
                arcs.clear();
            }
            DraftingGeometry::Fill { rings } => {
                *rings = vec![
                    session
                        .input
                        .with_cursor(cursor)
                        .iter()
                        .map(|p| p.model_point())
                        .collect(),
                ];
            }
            // Annotations and splines use their typed toolbox/CLI parameters.
            // The legacy primitive pickup session never rewrites their geometry.
            DraftingGeometry::Annotation { .. }
            | DraftingGeometry::Spline { .. }
            | DraftingGeometry::GridElement { .. } => {}
        }
        spec
    }

    fn commit_drafting_creation(&mut self) {
        let Some(session) = self.drafting_ui.active.clone() else {
            return;
        };
        let enough = match session.kind {
            TransferType::DraftingPath => session.input.points().len() >= 2,
            TransferType::DraftingFill => session.input.points().len() >= 3,
            _ => !session.input.points().is_empty(),
        };
        if !enough {
            self.host.document.editor.status = self
                .language
                .translate("Add enough drawing points before finishing")
                .into();
            return;
        }
        let spec = Self::drafting_creation_spec(&session, None);
        let mut element = self.host.document.editor.creation_candidate(
            session.preset.material,
            session.preset.layer,
            Shape::Drafting { spec },
        );
        element.story = session.story;
        element.worksheet = session.worksheet;
        let id = element.id;
        match self.host.dispatch(
            session.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::AddElement { element }],
            },
        ) {
            Ok(_) => {
                self.host.document.editor.set_selection(vec![id]);
                let context = self.host.context();
                if let Some(active) = &mut self.drafting_ui.active {
                    active.context = context;
                    active.input = Default::default();
                }
                self.host.document.editor.status =
                    self.language.translate("Drawing primitive created").into();
            }
            Err(error) => self.host.document.editor.status = error,
        }
    }

    pub(super) fn drafting_creation_shortcuts(&mut self, ctx: &Context) -> bool {
        if self.navigation.mode != viewport_navigation::Mode::Edit || self.host.measurement.active()
        {
            return false;
        }

        if self.drafting_ui.active.as_ref().is_some_and(|session| {
            session.context != self.host.context()
                || session.story != self.host.document.editor.story
                || session.worksheet
                    != self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .active_worksheet
                || !matches!(self.view, View::Plan | View::Split)
                || self.host.document.editor.tool != Tool::Select
        }) {
            self.drafting_ui.active = None;
        }
        if self.drafting_ui.active.is_none()
            || ctx.text_edit_focused()
            || !ctx.input(|i| i.focused)
            || egui::Popup::is_any_open(ctx)
            || self.drawing_ime_owns_input(ctx)
        {
            return false;
        }
        // Explicit activation can also leave drawing; Escape cancels accepted
        // points first, or exits the creation session when it is idle.
        if ctx.input(|i| i.modifiers.is_none()) {
            for (key, action) in [
                (Key::V, Some("tool.select")),
                (Key::W, Some("tool.wall")),
                (Key::L, None),
                (Key::P, None),
            ] {
                if ctx.input(|i| i.key_pressed(key))
                    && action.is_none_or(|a| !self.shortcut_overridden(a))
                {
                    self.drafting_ui.active = None;
                    return false;
                }
            }
        }
        if ctx.input(|i| i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt) {
            return false;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            let has_points = !self
                .drafting_ui
                .active
                .as_ref()
                .unwrap()
                .input
                .points()
                .is_empty();
            if has_points {
                self.drafting_ui.active.as_mut().unwrap().input = Default::default();
            } else {
                self.drafting_ui.active = None;
                self.host.document.editor.set_tool(Tool::Select);
            }
            self.clear_drawing_feedback();
            ctx.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Escape);
            });
            if has_points {
                self.host.document.editor.status =
                    self.language.translate("Drawing creation cancelled").into();
            }
            return true;
        }
        if ctx.input(|i| i.key_pressed(Key::Backspace)) {
            self.drafting_ui.active.as_mut().unwrap().input.backtrack();
            return true;
        }
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            self.commit_drafting_creation();
            return true;
        }
        true
    }

    pub(super) fn drafting_creation_canvas(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &Response,
    ) -> bool {
        let Some(session) = self.drafting_ui.active.as_ref() else {
            return false;
        };
        if session.context != self.host.context()
            || session.story != self.host.document.editor.story
            || session.worksheet
                != self
                    .host
                    .document
                    .editor
                    .project
                    .plan_options
                    .active_worksheet
            || self.host.document.editor.tool != Tool::Select
        {
            self.drafting_ui.active = None;
            return false;
        }
        if ui.input(|i| i.modifiers.alt) {
            return false;
        }
        if self.canvas_keyboard_blocked(ui) {
            return true;
        }
        let cursor = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p))
            .map(|p| {
                self.target(self.world(rect, p), ui.input(|i| i.modifiers.shift))
                    .0
            });
        if let Some(cursor) = cursor {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            if response.clicked_by(PointerButton::Primary) {
                let session = self.drafting_ui.active.as_mut().unwrap();
                let close = session.kind == TransferType::DraftingFill
                    && session.input.points().len() >= 3
                    && session.input.points()[0].distance(cursor) <= 8. / self.plan_scale;
                let double = response.double_clicked_by(PointerButton::Primary);
                if !close
                    && session
                        .input
                        .points()
                        .last()
                        .is_none_or(|p| p.distance(cursor) > crate::drafting::MINIMUM_EDGE_M)
                {
                    if let Err(error) = session.input.accept(cursor.into()) {
                        self.host.document.editor.status = error;
                        return true;
                    }
                }
                if close
                    || double
                    || matches!(
                        session.kind,
                        TransferType::DraftingText | TransferType::DraftingPoint
                    )
                {
                    self.commit_drafting_creation();
                }
            }
        }
        true
    }

    pub(super) fn paint_drafting_creation(&mut self, ui: &Ui, rect: Rect) {
        if self.navigation.mode != viewport_navigation::Mode::Edit
            || self.measurement_scope(crate::measurement::MeasurementSpace::Plan)
        {
            return;
        }
        let Some(session) = self.drafting_ui.active.as_ref() else {
            return;
        };
        if ui.input(|i| i.modifiers.alt) {
            return;
        }
        let Some(cursor) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| rect.contains(*p))
            .map(|p| {
                self.target(self.world(rect, p), ui.input(|i| i.modifiers.shift))
                    .0
            })
        else {
            return;
        };
        let spec = Self::drafting_creation_spec(session, Some(cursor));
        if let Ok(geometry) =
            spec.snapshot(self.host.document.editor.project.elevation(session.story))
        {
            self.paint_drafting_snapshot(&ui.painter_at(rect), rect, &spec, &geometry, false, None);
        } else {
            let points = session
                .input
                .with_cursor(Some(cursor))
                .iter()
                .map(|p| self.screen(rect, p.model_point()))
                .collect();
            ui.painter_at(rect)
                .add(egui::Shape::line(points, Stroke::new(1.2, ACCENT)));
        }
    }

    pub(super) fn paint_drafting_snapshot(
        &self,
        painter: &Painter,
        rect: Rect,
        spec: &DraftingSpec,
        geometry: &DraftingSnapshot,
        selected: bool,
        reference_pivot: Option<Point>,
    ) {
        let reference = reference_pivot.is_some();
        let screen = |point| {
            self.screen(
                rect,
                reference_pivot.map_or(point, |pivot| self.trace.transform(point, pivot)),
            )
        };
        let color = |rgb, fill: bool| {
            let rgb = if reference {
                self.trace.reference_color.unwrap_or(rgb)
            } else {
                rgb
            };
            let alpha = if reference {
                if fill {
                    ((u16::from(self.trace.reference_opacity) * 42) / 100) as u8
                } else {
                    self.trace.reference_opacity
                }
            } else {
                255
            };
            Self::plan_color(rgb).gamma_multiply(f32::from(alpha) / 255.)
        };
        let line = if selected {
            ACCENT
        } else {
            color(spec.style.line_rgb, false)
        };
        let stroke = Stroke::new(
            if selected {
                2.
            } else {
                self.plan_pen_px(spec.style.line_width_mm)
            },
            line,
        );
        // Only native Text keeps its historic layout box in plan_paths.
        // Annotation paths contain actual markers/leaders, never text boxes.
        if !matches!(spec.geometry, DraftingGeometry::Text { .. }) {
            if !geometry.plan_triangles.is_empty()
                && !(reference && self.trace.transparent_fills)
                && let Some(rgb) = spec.style.fill_rgb
            {
                let fill = if selected {
                    Color32::from_rgb(195, 225, 218)
                } else {
                    color(rgb, true)
                };
                let mut mesh = egui::Mesh::default();
                for triangle in &geometry.plan_triangles {
                    let start = mesh.vertices.len() as u32;
                    for point in triangle {
                        mesh.colored_vertex(screen(*point), fill);
                    }
                    mesh.add_triangle(start, start + 1, start + 2);
                }
                painter.add(egui::Shape::mesh(mesh));
            }
            for path in &geometry.plan_paths {
                if path.len() >= 2 {
                    painter.add(egui::Shape::line(
                        path.iter().copied().map(screen).collect(),
                        stroke,
                    ));
                }
            }
            if let DraftingGeometry::Point { position } = spec.geometry {
                let center = screen(position);
                for delta in [vec2(3., 0.), vec2(0., 3.)] {
                    painter.line_segment([center - delta, center + delta], stroke);
                }
            }
        } else if selected {
            for path in &geometry.plan_paths {
                painter.add(egui::Shape::line(
                    path.iter().copied().map(screen).collect(),
                    stroke,
                ));
            }
        }
        // Plain text and every annotation label share one glyph path, including
        // Trace transforms, plan orientation, width and reference opacity.
        for run in &geometry.text_runs {
            let target_height = run.height * self.plan_scale;
            if target_height.is_finite() && target_height >= 0.25 {
                // Rasterise bounded glyphs, then scale their mesh to the authored world size.
                let font_size = target_height.clamp(1., 256.) as f32;
                let mut galley =
                    painter.layout_no_wrap(run.text.clone(), FontId::proportional(font_size), line);
                if run.width_factor != 1. {
                    let factor = run.width_factor as f32;
                    let galley = std::sync::Arc::make_mut(&mut galley);
                    galley.rect.min.x *= factor;
                    galley.rect.max.x *= factor;
                    galley.mesh_bounds.min.x *= factor;
                    galley.mesh_bounds.max.x *= factor;
                    for row in &mut galley.rows {
                        row.pos.x *= factor;
                        let row = std::sync::Arc::make_mut(&mut row.row);
                        row.size.x *= factor;
                        row.visuals.mesh_bounds.min.x *= factor;
                        row.visuals.mesh_bounds.max.x *= factor;
                        for vertex in &mut row.visuals.mesh.vertices {
                            vertex.pos.x *= factor;
                        }
                    }
                }
                let scale = (target_height / f64::from(font_size)) as f32;
                let angle = -(run.angle_degrees
                    + self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .normalized_orientation()
                    + if reference {
                        self.trace.rotation_deg
                    } else {
                        0.
                    })
                .to_radians() as f32;
                let local_offset = match run.anchor {
                    crate::annotation::TextAnchor::LeftBottom => vec2(0., galley.size().y * scale),
                    crate::annotation::TextAnchor::RightBottom => {
                        vec2(-galley.size().x * scale, galley.size().y * scale)
                    }
                    crate::annotation::TextAnchor::Center => {
                        // Use the actual rasterized glyph mesh, including width
                        // scaling and multiline layout, rather than character count.
                        let center = if galley.mesh_bounds.is_finite() {
                            galley.mesh_bounds.center()
                        } else {
                            galley.rect.center()
                        };
                        center.to_vec2() * scale
                    }
                };
                let offset = egui::emath::Rot2::from_angle(angle) * local_offset;
                let mut shape = egui::epaint::TextShape::new(Pos2::ZERO, galley, line);
                shape.transform(egui::emath::TSTransform::from_scaling(scale));
                shape.pos = screen(run.position) - offset;
                shape.angle = angle;
                painter.add(shape);
            }
        }

        if selected {
            for point in &geometry.edit_nodes {
                painter.rect_filled(
                    Rect::from_center_size(screen(*point), Vec2::splat(5.)),
                    0.,
                    Color32::BLACK,
                );
            }
        }
    }

    /// Edits only the existing element parameter draft. Apply/Cancel and validation
    /// stay in the shared properties/dialog transaction; no project writes occur here.
    pub(super) fn drafting_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut DraftingSpec,
        namespace: &str,
        id: u64,
        project: Option<&crate::model::Project>,
    ) {
        ui.label(language.translate("Drawing line color"));
        ui.color_edit_button_srgb(&mut spec.style.line_rgb);
        ui.end_row();
        let label = ui.label(language.translate("Drawing line width"));
        ui.add(
            DragValue::new(&mut spec.style.line_width_mm)
                .speed(0.01)
                .suffix(" mm"),
        )
        .labelled_by(label.id);
        ui.end_row();
        if matches!(spec.geometry, DraftingGeometry::Fill { .. }) {
            let mut filled = spec.style.fill_rgb.is_some();
            ui.label(language.translate("Fill color enabled"));
            if ui.checkbox(&mut filled, "").changed() {
                spec.style.fill_rgb = filled.then_some(spec.style.line_rgb);
            }
            ui.end_row();
            if let Some(color) = &mut spec.style.fill_rgb {
                ui.label(language.translate("Drawing fill color"));
                ui.color_edit_button_srgb(color);
                ui.end_row();
            }
        }
        match &mut spec.geometry {
            DraftingGeometry::Text {
                position,
                text,
                height,
                angle_degrees,
                width_factor,
            } => {
                let label = ui.label(language.translate("Text content"));
                ui.add(
                    TextEdit::multiline(text)
                        .id(Id::new(("drafting_text", namespace, id)))
                        .desired_rows(2)
                        .desired_width(220.),
                )
                .labelled_by(label.id);
                ui.end_row();
                Self::number(ui, language, "Text anchor X", &mut position.x);
                Self::number(ui, language, "Text anchor Y", &mut position.y);
                Self::number(ui, language, "Text height", height);
                let label = ui.label(language.translate("Text rotation"));
                ui.add(DragValue::new(angle_degrees).speed(0.1).suffix("°"))
                    .labelled_by(label.id);
                ui.end_row();
                let label = ui.label(language.translate("Text width factor"));
                ui.add(DragValue::new(width_factor).speed(0.01))
                    .labelled_by(label.id);
                ui.end_row();
            }
            DraftingGeometry::Path { points, arcs } => {
                ui.collapsing(language.translate("Drawing path nodes"), |ui| {
                    Grid::new(("drafting_path_nodes", namespace, id))
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (index, point) in points.iter_mut().enumerate() {
                                Self::number(
                                    ui,
                                    language,
                                    &format!("{} {} X", language.translate("Node"), index + 1),
                                    &mut point.x,
                                );
                                Self::number(
                                    ui,
                                    language,
                                    &format!("{} {} Y", language.translate("Node"), index + 1),
                                    &mut point.y,
                                );
                            }
                            for (index, arc) in arcs.iter_mut().enumerate() {
                                if let Some(arc) = arc {
                                    ui.label(format!(
                                        "{} {}",
                                        language.translate("Arc"),
                                        index + 1
                                    ));
                                    ui.end_row();
                                    Self::number(ui, language, "Arc radius", &mut arc.radius);
                                    ui.label(language.translate("Clockwise"));
                                    ui.checkbox(&mut arc.clockwise, "");
                                    ui.end_row();
                                    ui.label(language.translate("Large arc"));
                                    ui.checkbox(&mut arc.large_arc, "");
                                    ui.end_row();
                                }
                            }
                        });
                });
                ui.end_row();
            }
            DraftingGeometry::Fill { rings } => {
                ui.collapsing(language.translate("Drawing fill rings"), |ui| {
                    Grid::new(("drafting_fill_nodes", namespace, id))
                        .num_columns(2)
                        .show(ui, |ui| {
                            for (ring, points) in rings.iter_mut().enumerate() {
                                for (index, point) in points.iter_mut().enumerate() {
                                    Self::number(
                                        ui,
                                        language,
                                        &format!(
                                            "{} {} · {} {} X",
                                            language.translate("Ring"),
                                            ring + 1,
                                            language.translate("Node"),
                                            index + 1
                                        ),
                                        &mut point.x,
                                    );
                                    Self::number(
                                        ui,
                                        language,
                                        &format!(
                                            "{} {} · {} {} Y",
                                            language.translate("Ring"),
                                            ring + 1,
                                            language.translate("Node"),
                                            index + 1
                                        ),
                                        &mut point.y,
                                    );
                                }
                            }
                        });
                });
                ui.end_row();
            }
            DraftingGeometry::GridElement { spec } => {
                Self::grid_element_fields(ui, language, spec, namespace, id);
            }
            DraftingGeometry::Spline { spec } => {
                Self::spline_fields(ui, language, spec, namespace, id);
            }
            DraftingGeometry::Annotation { spec } => {
                Self::annotation_fields(ui, language, spec, namespace, id, project);
            }
            DraftingGeometry::Point { position } => {
                Self::number(ui, language, "Drawing point X", &mut position.x);
                Self::number(ui, language, "Drawing point Y", &mut position.y);
            }
        }
    }
}

#[cfg(test)]
#[path = "drafting_ui_tests.rs"]
mod tests;

#[cfg(test)]
mod centered_text_tests {
    use super::*;

    #[test]
    fn centered_grid_glyphs_keep_marker_centers_in_rotated_plan_and_trace() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "Centered grid test".into());
        app.recovery_slot = None;
        app.plan_scale = 40.;
        app.plan_center = Point::new(4., 0.);
        app.host
            .document
            .editor
            .project
            .plan_options
            .orientation_degrees = 37.;
        app.trace.rotation_deg = 23.;
        app.trace.offset = Point::new(1., 2.);
        app.trace.reference_color = Some([80, 30, 120]);
        app.trace.reference_opacity = 100;
        let spec = DraftingSpec {
            geometry: DraftingGeometry::GridElement {
                spec: crate::grid_element::GridElementSpec::default(),
            },
            style: Default::default(),
            source_identity: None,
        };
        let geometry = spec.snapshot(0.).unwrap();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.));
        for reference in [false, true] {
            let pivot = reference.then_some(Point::default());
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ui| {
                    app.paint_drafting_snapshot(
                        &ui.painter_at(rect),
                        rect,
                        &spec,
                        &geometry,
                        false,
                        pivot,
                    );
                },
            );
            output.textures_delta.clear();
            let text: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        Some(text)
                    } else {
                        None
                    }
                })
                .collect();
            assert_eq!(text.len(), geometry.text_runs.len());
            for (text, run) in text.iter().zip(&geometry.text_runs) {
                assert_eq!(run.anchor, crate::annotation::TextAnchor::Center);
                let position = pivot.map_or(run.position, |p| app.trace.transform(run.position, p));
                let expected = app.screen(rect, position);
                assert!(text.visual_bounding_rect().center().distance(expected) < 0.01);
                let angle = -(37_f32 + if reference { 23. } else { 0. }).to_radians();
                assert!((text.angle - angle).abs() < 1e-6);
                if reference {
                    assert_eq!(
                        text.fallback_color,
                        AtelierApp::plan_color([80, 30, 120]).gamma_multiply(100. / 255.)
                    );
                }
            }
        }
    }
}
