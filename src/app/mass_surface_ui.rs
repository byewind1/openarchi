//! Face-cut gesture adapter. Only transient choices and candidates live here;
//! confirmed cuts use the typed reshape service and the common undo boundary.
use super::*;
use crate::concept_mass::{MassEdge, surface};
use glam::DVec3 as V;
#[derive(Default)]
pub(super) struct MassSurfaceEdit {
    session: Option<Session>,
}
#[derive(Clone, Copy, Debug)]
struct BoundarySnap {
    face: usize,
    point: V,
    node: bool,
}
struct Session {
    source: Element,
    path: String,
    revision: u64,
    edge: Option<MassEdge>,
    face: Option<usize>,
    first: Option<V>,
    line: Option<[V; 2]>,
    candidate: Result<Element, String>,
    text: String,
    numeric: bool,
    tracker: Option<Rect>,
    last_pointer: Option<Pos2>,
    hover_face: Option<usize>,
    popup_at: Option<Pos2>,
    snap: Option<BoundarySnap>,
}
impl AtelierApp {
    pub(super) fn mass_surface_active(&self) -> bool {
        self.mass_surface.session.is_some()
    }
    pub(super) fn cancel_mass_surface(&mut self) {
        self.mass_surface = Default::default();
    }
    pub(super) fn start_mass_surface(&mut self, source: Element, edge: Option<MassEdge>) {
        self.cancel_mass_push_pull();
        self.mass_parameters = None;
        self.mass_surface.session = Some(Session {
            source,
            path: self.path.clone(),
            revision: self.host.document.editor.revision,
            edge,
            face: None,
            first: None,
            line: None,
            candidate: Err("Select a planar face".into()),
            text: String::new(),
            numeric: false,
            tracker: None,
            last_pointer: None,
            hover_face: None,
            popup_at: None,
            snap: None,
        });
    }
    #[cfg(test)]
    pub(super) fn mass_surface_snap_state(&self) -> Option<(V, bool)> {
        self.mass_surface
            .session
            .as_ref()?
            .snap
            .map(|s| (s.point, s.node))
    }
    #[cfg(test)]
    pub(super) fn mass_surface_first_point(&self) -> Option<V> {
        self.mass_surface.session.as_ref()?.first
    }
    pub(super) fn mass_surface_confirmation_rect(&self) -> Option<Rect> {
        self.mass_surface
            .session
            .as_ref()
            .filter(|s| s.numeric)
            .and_then(|s| s.tracker)
    }
    pub(super) fn mass_surface_preview(&self) -> Option<Project> {
        let s = self.mass_surface.session.as_ref()?;
        let e = s.candidate.as_ref().ok()?;
        let mut p = self.host.document.editor.project.clone();
        *p.elements.iter_mut().find(|e| e.id == s.source.id)? = e.clone();
        Some(p)
    }
    /// Use the nearest visible hit from the common picker, then resolve its
    /// planar partition. Hidden objects and distant faces cannot activate it.
    fn mass_surface_pick(&self, r: Rect, pos: Pos2, id: u64) -> Option<(usize, V)> {
        let (source, _, at) = self.mass_face_pick(r, pos)?;
        if source.id != id {
            return None;
        }
        let handle = self.host.document.editor.geometry_source(source.id).ok()?;
        let crate::derivation_cache::GeometrySource::ConceptMass(g) = handle.source.as_ref() else {
            return None;
        };
        let faces = g.mass_faces.as_ref()?;
        faces.iter().enumerate().find_map(|(i, f)| {
            let n = f.normal();
            (f.triangles.iter().any(|[a, b, c]| {
                geometry::ray_triangle(at + n * 0.01, -n, *a, *b, *c)
                    .is_some_and(|t| (t - 0.01).abs() < 1e-5)
            }))
            .then_some((i, at))
        })
    }
    /// Screen-pixel tolerance, shared scene visibility and exact 3D stations.
    /// Endpoint priority is deliberate: a nearby edge cannot steal a node snap.
    fn mass_surface_snap(
        &self,
        r: Rect,
        pos: Pos2,
        faces: &[surface::PlanarFace],
        preferred: Option<usize>,
        id: u64,
    ) -> Option<BoundarySnap> {
        if !r.contains(pos) || !self.host.document.editor.snap {
            return None;
        }
        let inv = self.camera.matrix(r.aspect_ratio().into()).inverse();
        let x = f64::from((pos.x - r.left()) / r.width() * 2. - 1.);
        let y = f64::from(1. - (pos.y - r.top()) / r.height() * 2.);
        let origin = inv.project_point3(V::new(x, y, 0.));
        let ray = (inv.project_point3(V::new(x, y, 0.99)) - origin).normalize();
        let ids = self.host.document.editor.selection_ids();
        let filter = self.model_view_filter(&ids);
        let visible = |point: V| {
            filter.contains_anchor(Point::new(point.x, point.y), point.z)
                && self.mass_model_point_visible(r, point, id)
        };
        let screen = |p: V| self.wall_project_point(r, Point::new(p.x, p.y), p.z);
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for (face, f) in faces
            .iter()
            .enumerate()
            .filter(|(i, _)| preferred.is_none_or(|p| *i == p))
        {
            let facing = f.normal().dot(ray);
            if preferred.is_none() && facing >= -1e-6 {
                continue;
            }
            for &point in f.outer.iter().chain(f.holes.iter().flatten()) {
                if let Some(p) = screen(point) {
                    let distance = p.distance(pos);
                    if distance <= 8. && visible(point) {
                        nodes.push((
                            distance,
                            facing,
                            BoundarySnap {
                                face,
                                point,
                                node: true,
                            },
                        ));
                    }
                }
            }
            for [a, b] in f.edges() {
                let (Some(pa), Some(pb)) = (screen(a), screen(b)) else {
                    continue;
                };
                if pa.distance(pb) < 1. {
                    continue;
                }
                let (distance, _) = crate::reshape::distance_segment(
                    Point::new(pos.x.into(), pos.y.into()),
                    Point::new(pa.x.into(), pa.y.into()),
                    Point::new(pb.x.into(), pb.y.into()),
                );
                if distance > 8. {
                    continue;
                }
                let u = (b - a).normalize();
                let dot = u.dot(ray);
                let w = a - origin;
                let den = 1. - dot * dot;
                if den < 1e-10 {
                    continue;
                }
                let station = ((dot * ray.dot(w) - u.dot(w)) / den).clamp(0., a.distance(b));
                let point = a + u * station;
                if let Some(p) = screen(point) {
                    let distance = p.distance(pos);
                    if distance <= 8. && visible(point) {
                        edges.push((
                            distance,
                            facing,
                            BoundarySnap {
                                face,
                                point,
                                node: false,
                            },
                        ));
                    }
                }
            }
        }
        let best = |items: Vec<(f32, f64, BoundarySnap)>| {
            items
                .into_iter()
                .min_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
                .map(|p| p.2)
        };
        best(nodes).or_else(|| best(edges))
    }
    fn mass_surface_plane_point(&self, r: Rect, pos: Pos2, o: V, n: V) -> Option<V> {
        if !r.contains(pos) {
            return None;
        }
        let inv = self.camera.matrix(r.aspect_ratio().into()).inverse();
        let x = f64::from((pos.x - r.left()) / r.width() * 2. - 1.);
        let y = f64::from(1. - (pos.y - r.top()) / r.height() * 2.);
        let a = inv.project_point3(V::new(x, y, 0.));
        let d = (inv.project_point3(V::new(x, y, 0.99)) - a).normalize();
        let den = d.dot(n);
        if den.abs() < 1e-8 {
            return None;
        }
        let t = (o - a).dot(n) / den;
        (t >= 0.).then_some(a + d * t)
    }
    pub(super) fn mass_surface_input(&mut self, ui: &mut Ui, r: Rect, response: &Response) -> bool {
        #[cfg(test)]
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("mass_surface_canvas_rect"), r));
        let Some(mut s) = self.mass_surface.session.take() else {
            return false;
        };
        let valid = s.path == self.path
            && s.revision == self.host.document.editor.revision
            && self.host.document.editor.tool == Tool::Select
            && self.navigation.mode == viewport_navigation::Mode::Edit
            && !self.host.document.editor.locked_element(s.source.id)
            && self
                .host
                .document
                .editor
                .selection_ids()
                .contains(&s.source.id)
            && self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| *e == s.source);
        if !valid || ui.input(|i| i.key_pressed(Key::Escape)) {
            ui.ctx()
                .memory_mut(|m| m.surrender_focus(Id::new("mass_surface_offset")));
            return true;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        let base = self.host.document.editor.project.elevation(s.source.story);
        let handle = self.host.document.editor.geometry_source(s.source.id).ok();
        let faces = handle.as_ref().and_then(|h| match h.source.as_ref() {
            crate::derivation_cache::GeometrySource::ConceptMass(g) => g.mass_faces.as_ref(),
            _ => None,
        });
        let pos = ui.input(|i| i.pointer.hover_pos());
        let popup_at = *s
            .popup_at
            .get_or_insert(pos.unwrap_or(r.center()) + vec2(22., 20.));
        let over = s.edge.is_some()
            && s.tracker
                .is_some_and(|r| pos.is_some_and(|p| r.contains(p)));
        let click = response.clicked_by(PointerButton::Primary)
            && !over
            && !ui.input(|i| i.modifiers.any());
        let mut confirm = false;
        s.hover_face = None;
        if s.face.is_none() {
            s.snap = None;
        }
        if let Some(pos) = pos.filter(|_| !over) {
            if s.face.is_none() {
                let hit = self.mass_surface_pick(r, pos, s.source.id);
                let snap = faces.and_then(|faces| {
                    self.mass_surface_snap(r, pos, faces, hit.map(|h| h.0), s.source.id)
                });
                s.snap = snap;
                if let Some((face, at)) = snap.map(|s| (s.face, s.point)).or(hit) {
                    let allowed = s.edge.is_none_or(|edge| {
                        surface::copied_edge_line(&s.source, face, edge, 0.).is_ok()
                    });
                    if !allowed {
                        s.snap = None;
                    }
                    if allowed {
                        s.hover_face = Some(face);
                        if click {
                            s.face = Some(face);
                            if s.edge.is_none() {
                                s.first = Some(at - V::Z * base);
                            }
                        }
                    }
                }
            } else if !s.numeric && (s.last_pointer != Some(pos) || click) {
                s.last_pointer = Some(pos);
                let face = s.face.unwrap();
                if let Some(f) = faces.and_then(|f| f.get(face)) {
                    let snap = faces.and_then(|faces| {
                        self.mass_surface_snap(r, pos, faces, Some(face), s.source.id)
                    });
                    s.snap = snap;
                    let point = snap.map(|s| s.point).or_else(|| {
                        if s.edge.is_none() {
                            self.mass_surface_pick(r, pos, s.source.id)
                                .filter(|(i, _)| *i == face)
                                .map(|(_, p)| p)
                        } else {
                            self.mass_surface_plane_point(r, pos, f.outer[0], f.normal())
                        }
                    });
                    if let Some(mut at) = point {
                        at -= V::Z * base;
                        let line = if let Some(edge) = s.edge {
                            surface::copied_edge_line(&s.source, face, edge, 0.)
                                .ok()
                                .and_then(|[a, b]| {
                                    let dir = f.normal().cross((b - a).normalize());
                                    let distance = (at - a).dot(dir);
                                    s.text = format!("{distance:.3}");
                                    surface::copied_edge_line(&s.source, face, edge, distance).ok()
                                })
                        } else {
                            s.first.map(|first| [first, at])
                        };
                        if let Some(line) = line {
                            s.line = Some(line);
                            s.candidate = surface::split_face(&s.source, face, line);
                        }
                        if click {
                            confirm = s.candidate.is_ok();
                        }
                    }
                }
            }
        }

        let area = Area::new(Id::new("mass_surface_tracker"))
            .interactable(s.edge.is_some())
            .movable(false)
            .order(Order::Foreground)
            .fixed_pos(popup_at)
            .constrain_to(r)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(260.);
                    ui.strong(self.language.translate(if s.edge.is_some() {
                        "Copy edge to split face"
                    } else {
                        "Split face with line"
                    }));
                    ui.label(self.language.translate(if s.face.is_none() {
                        "Select a planar face"
                    } else if s.edge.is_none() {
                        "Choose the second point; the line extends to the face boundary"
                    } else {
                        "Move within the face or enter an offset"
                    }));
                    if s.edge.is_some() && s.face.is_some() {
                        ui.horizontal(|ui| {
                            let field = ui.add(
                                TextEdit::singleline(&mut s.text)
                                    .id(Id::new("mass_surface_offset"))
                                    .desired_width(100.),
                            );
                            ui.label("m");
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("mass_surface_offset_rect"), field.rect)
                            });
                            if field.has_focus() {
                                s.numeric = true;
                            }
                        });
                    }
                    if s.face.is_some() {
                        if let Err(e) = &s.candidate {
                            ui.colored_label(Color32::LIGHT_RED, self.language.translate(e));
                        }
                    }
                    if let Some(snap) = s.snap {
                        ui.colored_label(
                            ACCENT,
                            self.language.translate(if snap.node {
                                "Node snap"
                            } else {
                                "Edge snap"
                            }),
                        );
                    }
                    ui.label(
                        self.language
                            .translate("Enter / click outside: confirm · Esc: cancel"),
                    );
                });
            })
            .response
            .rect;
        s.tracker = Some(area);
        if s.numeric && s.edge.is_some() {
            s.candidate = s
                .text
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|d| d.is_finite())
                .ok_or("Invalid edit parameters".to_owned())
                .and_then(|distance| {
                    let line = surface::copied_edge_line(
                        &s.source,
                        s.face.unwrap(),
                        s.edge.unwrap(),
                        distance,
                    )?;
                    s.line = Some(line);
                    surface::split_face(&s.source, s.face.unwrap(), line)
                });
        }
        confirm |= ui.input(|i| i.key_pressed(Key::Enter))
            || std::mem::take(&mut self.mass_panel_input.outside_confirmation);
        if confirm
            && s.candidate.is_ok()
            && let (Some(face), Some(line)) = (s.face, s.line)
        {
            match self.host.document.editor.reshape(
                crate::reshape::ReshapeCommand::MassSurfaceCut {
                    id: s.source.id,
                    face,
                    line: line.map(|v| v + V::Z * base),
                },
            ) {
                Ok(()) => {
                    self.host.document.editor.status = "Concept mass face split".into();
                    ui.ctx()
                        .memory_mut(|m| m.surrender_focus(Id::new("mass_surface_offset")));
                    return true;
                }
                Err(e) => {
                    s.candidate = Err(e);
                }
            }
        }
        if confirm && s.candidate.is_err() && s.numeric {
            ui.ctx()
                .memory_mut(|m| m.request_focus(Id::new("mass_surface_offset")));
        }
        if s.snap.is_some() && !over {
            ui.ctx()
                .set_cursor_icon(crate::cursor::CursorFeedback::SnapTarget.icon());
        }
        self.mass_surface.session = Some(s);
        true
    }
    pub(super) fn paint_mass_surface(&self, ui: &Ui, r: Rect) {
        let Some(s) = &self.mass_surface.session else {
            return;
        };
        if let Some(i) = s.face.or(s.hover_face) {
            if let Ok(h) = self.host.document.editor.geometry_source(s.source.id) {
                if let crate::derivation_cache::GeometrySource::ConceptMass(g) = h.source.as_ref() {
                    if let Some(f) = g.mass_faces.as_ref().and_then(|f| f.get(i)) {
                        self.paint_surface_face(ui, r, f);
                    }
                }
            }
        }
        if let Some(snap) = s.snap {
            if let Some(p) =
                self.wall_project_point(r, Point::new(snap.point.x, snap.point.y), snap.point.z)
            {
                let painter = ui.painter_at(r);
                if snap.node {
                    painter.rect_stroke(
                        Rect::from_center_size(p, vec2(9., 9.)),
                        0.,
                        Stroke::new(2., ACCENT),
                        StrokeKind::Outside,
                    );
                } else {
                    painter.circle_stroke(p, 5., Stroke::new(2., ACCENT));
                }
                painter.text(
                    p + vec2(12., -13.),
                    Align2::LEFT_BOTTOM,
                    self.language
                        .translate(if snap.node { "Node snap" } else { "Edge snap" }),
                    FontId::proportional(12.),
                    ACCENT,
                );
            }
        }
        if let Some(line) = s.line {
            let base = self.host.document.editor.project.elevation(s.source.story);
            let projected =
                line.map(|p| self.wall_project_point(r, Point::new(p.x, p.y), p.z + base));
            if let [Some(a), Some(b)] = projected {
                let painter = ui.painter_at(r);
                painter.line_segment([a, b], Stroke::new(2., ACCENT));
                for p in [a, b] {
                    painter.circle_stroke(p, 4., Stroke::new(1.5, ACCENT));
                }
            }
        }
    }
    fn paint_surface_face(&self, ui: &Ui, r: Rect, f: &surface::PlanarFace) {
        for [a, b] in f.edges() {
            if let (Some(a), Some(b)) = (
                self.wall_project_point(r, Point::new(a.x, a.y), a.z),
                self.wall_project_point(r, Point::new(b.x, b.y), b.z),
            ) {
                ui.painter_at(r)
                    .line_segment([a, b], Stroke::new(2., ACCENT));
            }
        }
    }
}
