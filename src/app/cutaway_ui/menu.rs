//! Native menu presentation and dispatch; geometry stays in CutawayEdit.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum PlaneIcon {
    Reverse,
    Rotate,
    Delete,
    Show,
    DeleteAll,
    Custom,
    Cancel,
}

impl PlaneIcon {
    /// Original line icons, shared by the context menu and editing palette.
    pub(super) fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let c = rect.center();
        let stroke = Stroke::new(1.35, color);
        let line = |points: &[Vec2]| {
            painter.add(egui::Shape::line(
                points.iter().map(|p| c + *p).collect(),
                stroke,
            ));
        };
        if matches!(self, Self::Cancel) {
            let points = (0..8)
                .map(|i| {
                    let a = std::f32::consts::TAU * (i as f32 + 0.5) / 8.;
                    c + vec2(a.cos(), a.sin()) * 8.
                })
                .collect();
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
            painter.line_segment(
                [c + vec2(-4., 0.), c + vec2(4., 0.)],
                Stroke::new(1.5, PANEL),
            );
            return;
        }
        if matches!(self, Self::DeleteAll | Self::Show) {
            line(&[vec2(-3., -9.), vec2(-10., 0.), vec2(-3., 9.)]);
        }
        line(&[
            vec2(0., -9.),
            vec2(7., 0.),
            vec2(0., 9.),
            vec2(-7., 0.),
            vec2(0., -9.),
        ]);
        match self {
            Self::Reverse => {
                line(&[vec2(-4., -1.), vec2(4., -1.), vec2(1., -4.)]);
                line(&[vec2(4., 3.), vec2(-4., 3.), vec2(-1., 6.)]);
            }
            Self::Rotate => {
                line(&[vec2(4., 7.), vec2(8., 6.), vec2(11., 2.), vec2(10., -2.)]);
                line(&[vec2(7., -1.), vec2(10., -2.), vec2(12., 1.)]);
            }
            Self::Delete | Self::DeleteAll => {
                line(&[vec2(5., 3.), vec2(11., 9.)]);
                line(&[vec2(11., 3.), vec2(5., 9.)]);
            }
            Self::Show => {
                line(&[
                    vec2(-1., 5.),
                    vec2(4., 2.),
                    vec2(9., 5.),
                    vec2(4., 8.),
                    vec2(-1., 5.),
                ]);
                painter.circle_filled(c + vec2(4., 5.), 1.4, color);
            }
            Self::Custom => {
                line(&[
                    vec2(-2., 6.),
                    vec2(0., 1.),
                    vec2(8., -7.),
                    vec2(11., -4.),
                    vec2(3., 4.),
                    vec2(-2., 6.),
                ]);
            }
            Self::Cancel => unreachable!(),
        }
    }

    pub(super) fn tool(self, ui: &mut Ui, label: &str) -> bool {
        let response = ui.add(Button::new("").min_size(vec2(32., 28.)));
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, response.enabled(), label));
        self.paint(
            ui.painter(),
            Rect::from_center_size(response.rect.center(), vec2(22., 22.)),
            ui.style().interact(&response).fg_stroke.color,
        );
        response.on_hover_text(label).clicked()
    }

    fn row(self, ui: &mut Ui, label: &str, enabled: bool, checked: bool) -> Response {
        let icon_id = ui.make_persistent_id(("cutaway-menu-icon", label));
        let output = ui
            .add_enabled_ui(enabled, |ui| {
                Button::new((Atom::custom(icon_id, vec2(42., 22.)), label))
                    .min_size(vec2(ui.available_width().min(260.), 30.))
                    .wrap()
                    .atom_ui(ui)
            })
            .inner;
        let response = output.response.clone();
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::Button, response.enabled(), checked, label)
        });
        if let Some(rect) = output.rect(icon_id) {
            let color = if response.enabled() {
                if matches!(self, Self::Cancel) {
                    Color32::from_rgb(233, 111, 97)
                } else if response.hovered() {
                    ui.visuals().strong_text_color()
                } else {
                    PLANE_COLOR
                }
            } else {
                ui.visuals().weak_text_color()
            };
            self.paint(
                ui.painter(),
                Rect::from_center_size(rect.center() + vec2(7., 0.), vec2(24., 24.)),
                color,
            );
            if checked {
                let c = rect.left_center() + vec2(5., 0.);
                ui.painter().add(egui::Shape::line(
                    vec![c + vec2(-3., 0.), c + vec2(-1., 3.), c + vec2(4., -4.)],
                    Stroke::new(1.5, ui.visuals().text_color()),
                ));
            }
        }
        response
    }
}

impl AtelierApp {
    pub(super) fn reverse_cutaway_selection(&mut self, id: u64) {
        if let Some(session) = self.cutaway_ui.session.as_mut().filter(|s| s.plane == id) {
            let edit = CutawayEdit::ReversePlane { id };
            if let Ok(candidate) = edit.apply(&session.candidate) {
                session.candidate = candidate;
                match &mut session.gesture {
                    Gesture::Rotate { base, .. } => {
                        if let Ok(reversed) = edit.apply(base) {
                            *base = reversed;
                        }
                    }
                    Gesture::Offset {
                        normal,
                        initial,
                        baseline,
                        moving,
                        ..
                    } => {
                        *normal = -*normal;
                        *initial = -*initial;
                        *baseline = -*baseline;
                        *moving = false;
                    }
                    Gesture::Custom { .. } => {}
                }
            }
        } else {
            self.apply_cutaway_edit(CutawayEdit::ReversePlane { id });
        }
    }

    pub(super) fn cutaway_context_menu(
        &mut self,
        ui: &mut Ui,
        response: &Response,
        hit: Option<u64>,
        handle: bool,
        model: bool,
    ) -> bool {
        let in_canvas = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| response.rect.contains(p));
        let session_here = self
            .cutaway_ui
            .session
            .as_ref()
            .is_some_and(|s| s.model == model);
        if response.secondary_clicked()
            && (hit.is_some()
                || handle
                || ((session_here || self.cutaway_ui.selected.is_some()) && in_canvas))
        {
            if let Some(id) = hit {
                self.cutaway_ui.selected = Some(id);
            }
            if let Some(session) = self.cutaway_ui.session.as_mut()
                && let Gesture::Offset { moving, .. } = &mut session.gesture
            {
                *moving = false;
            }
            self.cutaway_ui.context_open = true;
            self.cutaway_ui.context_model = Some(model);
        }
        if !self.cutaway_ui.context_open || self.cutaway_ui.context_model != Some(model) {
            return false;
        }
        let doc = self.cutaway_document().clone();
        let selected = self
            .cutaway_ui
            .selected
            .filter(|id| doc.planes.iter().any(|p| p.id == *id));
        let language = self.language;
        let mut action = None;
        let menu = response.context_menu(|ui| {
            ui.set_max_width((ui.ctx().content_rect().width() - 32.).clamp(120., 380.));
            ScrollArea::vertical()
                .id_salt(("cutaway-context-scroll", model))
                .max_height((ui.ctx().content_rect().height() - 24.).max(80.))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.;
                    for (icon, label, enabled, checked) in [
                        (
                            PlaneIcon::Reverse,
                            "Reverse Cutting Plane Direction",
                            selected.is_some(),
                            false,
                        ),
                        (
                            PlaneIcon::Rotate,
                            "Rotate Cutting Plane",
                            selected.is_some(),
                            false,
                        ),
                        (
                            PlaneIcon::Delete,
                            "Delete Cutting Plane",
                            selected.is_some(),
                            false,
                        ),
                    ] {
                        if icon
                            .row(ui, language.translate(label), enabled, checked)
                            .clicked()
                        {
                            action = Some(icon);
                            ui.close();
                        }
                    }
                    ui.separator();
                    for (icon, label, enabled, checked) in [
                        (
                            PlaneIcon::Show,
                            "Show Cutting Planes",
                            true,
                            doc.show_planes,
                        ),
                        (
                            PlaneIcon::DeleteAll,
                            "Delete All Cutting Planes",
                            !doc.planes.is_empty(),
                            false,
                        ),
                        (
                            PlaneIcon::Custom,
                            "Create Custom Cutting Plane",
                            doc.planes.len() < 9,
                            false,
                        ),
                    ] {
                        if icon
                            .row(ui, language.translate(label), enabled, checked)
                            .clicked()
                        {
                            action = Some(icon);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if PlaneIcon::Cancel
                        .row(ui, language.translate("Cancel"), true, false)
                        .clicked()
                    {
                        action = Some(PlaneIcon::Cancel);
                        ui.close();
                    }
                });
        });
        if let Some(action) = action {
            self.cutaway_ui.context_open = false;
            self.cutaway_ui.context_model = None;
            match action {
                PlaneIcon::Reverse => {
                    if let Some(id) = selected {
                        self.reverse_cutaway_selection(id);
                    }
                }
                PlaneIcon::Rotate => {
                    if let Some(id) = selected {
                        self.start_cutaway_rotation(id, model);
                    }
                }
                PlaneIcon::Delete => {
                    if let Some(id) = selected {
                        let added = self
                            .cutaway_ui
                            .session
                            .as_ref()
                            .is_some_and(|s| s.plane == id && s.added);
                        self.cancel_cutaway();
                        if !added {
                            self.apply_cutaway_edit(CutawayEdit::DeletePlane { id });
                        }
                        self.cutaway_ui.selected = None;
                    }
                }
                PlaneIcon::Show => self.toggle_cutaway_planes(),
                PlaneIcon::DeleteAll => {
                    self.cancel_cutaway();
                    if !self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .cutaway
                        .planes
                        .is_empty()
                    {
                        self.apply_cutaway_edit(CutawayEdit::DeleteAll);
                    }
                    self.cutaway_ui.selected = None;
                }
                PlaneIcon::Custom => self.start_custom_cutaway(),
                PlaneIcon::Cancel => {
                    self.cancel_cutaway();
                    self.cutaway_ui.error.clear();
                }
            }
            return true;
        }
        if menu.is_some() {
            return true;
        }
        self.cutaway_ui.context_open = false;
        self.cutaway_ui.context_model = None;
        false
    }
}
