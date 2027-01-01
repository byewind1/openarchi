//! Native canvas adapter for the shared cutaway document. Only confirmed typed
//! edits enter ApplicationHost; pointer previews own at most nine planes.
use super::*;
use crate::application_host::{CommandContext, HostCommand};
use crate::cutaway::{CutSurfaceAttributes, CutawayDocument, CutawayEdit, CuttingPlane};
use glam::DVec3;

mod menu;

const PLANE_COLOR: Color32 = Color32::from_rgb(158, 116, 211);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Definition {
    #[default]
    ThreePoints,
    Surface,
    Edge,
}
#[derive(Clone)]
enum Gesture {
    Offset {
        anchor: DVec3,
        normal: DVec3,
        initial: f64,
        origin: Pos2,
        baseline: f64,
        moving: bool,
        first_release: bool,
    },
    Custom {
        model: bool,
        points: Vec<DVec3>,
    },
    Rotate {
        base: CutawayDocument,
        axis: usize,
        direction: DVec3,
        axis_points: Vec<DVec3>,
        pick_axis: u8,
        pivot: DVec3,
        angle: f64,
        points: Vec<DVec3>,
    },
}
#[derive(Clone)]
struct Session {
    context: CommandContext,
    path: String,
    request: String,
    source: CutawayDocument,
    candidate: CutawayDocument,
    plane: u64,
    added: bool,
    ready: bool,
    model: bool,
    gesture: Gesture,
}
#[derive(Default)]
pub(super) struct CutawayUi {
    session: Option<Session>,
    selected: Option<u64>,
    definition: Definition,
    error: String,
    panel_rect: Option<Rect>,
    attribute_draft: Option<(CommandContext, CutSurfaceAttributes)>,
    bounds: Option<(CommandContext, [DVec3; 2])>,
    display_geometry: crate::cutaway_display::CutawayDisplayGeometry,
    context_open: bool,
    context_model: Option<bool>,
    last_model: bool,
}

fn plane_anchor(plane: &CuttingPlane, center: DVec3) -> DVec3 {
    let n = DVec3::from_array(plane.normal);
    center + n * (plane.offset_m - n.dot(center))
}
fn segment_distance(point: Pos2, [a, b]: [Pos2; 2]) -> f32 {
    let d = b - a;
    let t = if d.length_sq() > 0.001 {
        ((point - a).dot(d) / d.length_sq()).clamp(0., 1.)
    } else {
        0.
    };
    point.distance(a + d * t)
}

impl AtelierApp {
    pub(super) fn cutaway_preview(&self) -> Option<&CutawayDocument> {
        self.cutaway_ui.session.as_ref().map(|s| &s.candidate)
    }
    pub(super) fn cutaway_active(&self) -> bool {
        self.cutaway_ui.session.is_some()
    }
    fn cutaway_document(&self) -> &CutawayDocument {
        self.cutaway_preview()
            .unwrap_or(&self.host.document.editor.project.plan_options.cutaway)
    }
    fn cutaway_entry_allowed(&mut self) -> bool {
        if self.menu_gated()
            || self.pending_design_parameters()
            || self.workbench_pointer_active()
            || self.canvas_editing_owns_input()
            || self.mass_parameter_draft_active()
            || self.host.measurement.active()
        {
            let message = self
                .language
                .translate("Finish or cancel the current operation before editing cutting planes")
                .to_owned();
            self.host.document.editor.status = message.clone();
            self.cutaway_ui.error = message;
            return false;
        }
        true
    }
    pub(super) fn apply_cutaway_edit(&mut self, edit: CutawayEdit) -> bool {
        if !self.cutaway_entry_allowed() {
            return false;
        }
        self.cancel_cutaway();
        let result = edit
            .command_with_surfaces(
                &self.host.document.editor.project,
                &self
                    .host
                    .document
                    .editor
                    .surface_choices
                    .preview_library(&self.host.document.editor.project.surfaces),
            )
            .and_then(|command| {
                self.host
                    .dispatch(
                        self.host.context(),
                        HostCommand::Apply {
                            request_id: storage::new_document_identity(),
                            commands: vec![command],
                        },
                    )
                    .map(|_| ())
            });
        if let Err(error) = result {
            self.host.document.editor.status = error.clone();
            self.cutaway_ui.error = error;
            false
        } else {
            self.cutaway_ui.error.clear();
            true
        }
    }
    pub(super) fn cancel_cutaway(&mut self) {
        self.cutaway_ui.session = None;
        self.cutaway_ui.panel_rect = None;
    }
    pub(super) fn toggle_cutaway(&mut self) {
        let enabled = !self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled;
        self.apply_cutaway_edit(CutawayEdit::SetEnabled { enabled });
        if !enabled {
            self.cutaway_ui.selected = None;
        }
    }
    pub(super) fn toggle_cutaway_planes(&mut self) {
        let show = !self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .show_planes;
        self.apply_cutaway_edit(CutawayEdit::SetShowPlanes { show_planes: show });
        if !show {
            self.cutaway_ui.selected = None;
        }
    }
    pub(super) fn open_cutaway_attributes(&mut self) {
        if !self.cutaway_entry_allowed() {
            return;
        }
        self.cancel_cutaway();
        self.cutaway_ui.attribute_draft = Some((
            self.host.context(),
            self.host
                .document
                .editor
                .project
                .plan_options
                .cutaway
                .attributes
                .clone(),
        ));
    }
    pub(super) fn cutaway_menu(&mut self, ui: &mut Ui) {
        let enabled = self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled;
        if ui
            .selectable_label(enabled, self.language.translate("3D Cutaway"))
            .clicked()
        {
            self.toggle_cutaway();
            ui.close();
        }
        ui.menu_button(self.language.translate("3D Cutting Planes"), |ui| {
            self.cutaway_dropdown(ui)
        });
    }
    pub(super) fn cutaway_dropdown(&mut self, ui: &mut Ui) {
        let doc = self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .clone();
        if ui
            .add_enabled(
                doc.enabled
                    && doc.planes.len() < 9
                    && matches!(self.view, View::Plan | View::Model | View::Split),
                Button::new(self.language.translate("Create Custom Cutting Plane")),
            )
            .clicked()
        {
            self.start_custom_cutaway();
            ui.close();
        }
        if ui
            .add_enabled(
                doc.enabled && !doc.planes.is_empty(),
                Button::new(self.language.translate("Delete All Cutting Planes")),
            )
            .clicked()
        {
            self.apply_cutaway_edit(CutawayEdit::DeleteAll);
            ui.close();
        }
        if ui
            .add_enabled(
                doc.enabled,
                Button::selectable(
                    doc.show_planes,
                    self.language.translate("Show Cutting Planes"),
                ),
            )
            .clicked()
        {
            self.toggle_cutaway_planes();
            ui.close();
        }
        if ui
            .button(self.language.translate("Filter and Cut Elements in 3D…"))
            .clicked()
        {
            self.open_cutaway_attributes();
            ui.close();
        }
    }
    pub(super) fn cutaway_toolbar(&mut self, ui: &mut Ui) {
        let enabled = self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled;
        if ui
            .selectable_label(enabled, self.language.translate("3D Cutaway"))
            .clicked()
        {
            self.toggle_cutaway();
        }
        menu_ui::dropdown(ui, self.language.translate("3D Cutting Planes"), |ui| {
            self.cutaway_dropdown(ui)
        });
    }
    pub(super) fn start_custom_cutaway(&mut self) {
        if !matches!(self.view, View::Plan | View::Model | View::Split) {
            self.cutaway_ui.error = self
                .language
                .translate("Open a floor plan or 3D canvas to create cutting planes")
                .into();
            self.host.document.editor.status = self.cutaway_ui.error.clone();
            return;
        }
        if !self.cutaway_entry_allowed() {
            return;
        }
        if !self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled
            && !self.apply_cutaway_edit(CutawayEdit::SetEnabled { enabled: true })
        {
            return;
        }
        let source = self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .clone();
        if source.planes.len() >= 9 {
            self.cutaway_ui.error = self.language.translate("At most 9 cutting planes").into();
            return;
        }
        self.cutaway_ui.error.clear();
        let model =
            self.view == View::Model || (self.view == View::Split && self.cutaway_ui.last_model);
        self.cutaway_ui.session = Some(Session {
            context: self.host.context(),
            path: self.path.clone(),
            request: storage::new_document_identity(),
            plane: source.next_id,
            candidate: source.clone(),
            source,
            added: true,
            ready: false,
            model,
            gesture: Gesture::Custom {
                model,
                points: Vec::new(),
            },
        });
    }
    fn cutaway_bounds(&mut self) -> [DVec3; 2] {
        let context = self.host.context();
        if let Some((key, bounds)) = self.cutaway_ui.bounds
            && key == context
        {
            return bounds;
        }
        self.cutaway_ui.display_geometry = self
            .host
            .document
            .editor
            .with_geometry_read(crate::cutaway_display::collect_geometry)
            .unwrap_or_default();
        let [lo, hi] = self.cutaway_ui.display_geometry.bounds();
        self.cutaway_ui.bounds = Some((context, [lo, hi]));
        [lo, hi]
    }
    fn cutaway_screen(&self, r: Rect, point: DVec3, model: bool) -> Pos2 {
        if !model {
            return self.screen(r, Point::new(point.x, point.y));
        }
        let ndc = self
            .camera
            .matrix(r.aspect_ratio().into())
            .project_point3(point);
        pos2(
            r.left() + (ndc.x as f32 + 1.) * r.width() / 2.,
            r.top() + (1. - ndc.y as f32) * r.height() / 2.,
        )
    }
    fn cutaway_plan_point(&self, r: Rect, point: Pos2) -> DVec3 {
        let p = self.world(r, point);
        DVec3::new(
            p.x,
            p.y,
            self.host
                .document
                .editor
                .project
                .elevation(self.host.document.editor.story),
        )
    }
    fn cutaway_definition_hit(
        &self,
        r: Rect,
        pos: Pos2,
        cutaway: &CutawayDocument,
    ) -> Option<crate::cutaway_view::CutawayDefinitionHit> {
        let editor = &self.host.document.editor;
        let selected = editor.selection_ids();
        let ndc = [
            f64::from((pos.x - r.left()) / r.width() * 2. - 1.),
            f64::from(1. - (pos.y - r.top()) / r.height() * 2.),
        ];
        editor
            .with_geometry_read(|read| {
                self.camera.cutaway_definition_hit_cached_with_cutaway(
                    read,
                    ndc,
                    r.aspect_ratio().into(),
                    self.model_view_filter(&selected),
                    Some(cutaway),
                )
            })
            .ok()?
            .ok()
            .flatten()
    }
    fn cutaway_point(
        &self,
        r: Rect,
        pos: Pos2,
        model: bool,
        cutaway: &CutawayDocument,
    ) -> Option<DVec3> {
        if model {
            self.cutaway_definition_hit(r, pos, cutaway)
                .map(|hit| hit.position_m)
        } else {
            Some(self.cutaway_plan_point(r, pos))
        }
    }
    fn cutaway_plane_outline(
        &self,
        r: Rect,
        plane: &CuttingPlane,
        bounds: [DVec3; 2],
        model: bool,
    ) -> Vec<Pos2> {
        let n = DVec3::from_array(plane.normal);
        if !model {
            let z = self
                .host
                .document
                .editor
                .project
                .elevation(self.host.document.editor.story);
            let planar = DVec3::new(n.x, n.y, 0.);
            if planar.length_squared() < 1e-12 {
                return Vec::new();
            }
            let center = (bounds[0] + bounds[1]) * 0.5;
            let center = DVec3::new(center.x, center.y, z);
            let anchor =
                center + planar * ((plane.offset_m - n.dot(center)) / planar.length_squared());
            let tangent = DVec3::new(-n.y, n.x, 0.).normalize();
            let extent = ((bounds[1] - bounds[0]).length() * 1.2).max(self.camera.span);
            return vec![
                self.cutaway_screen(r, anchor - tangent * extent, false),
                self.cutaway_screen(r, anchor + tangent * extent, false),
            ];
        }
        self.cutaway_ui
            .display_geometry
            .rectangle(plane)
            .into_iter()
            .map(|p| self.cutaway_screen(r, p, true))
            .collect()
    }
    fn cutaway_plane_at(&self, r: Rect, pos: Pos2, bounds: [DVec3; 2], model: bool) -> Option<u64> {
        self.cutaway_document()
            .planes
            .iter()
            .filter_map(|plane| {
                let polygon = self.cutaway_plane_outline(r, plane, bounds, model);
                if polygon.len() < 2 {
                    return None;
                }
                let n = if model { polygon.len() } else { 1 };
                let distance = (0..n)
                    .map(|i| segment_distance(pos, [polygon[i], polygon[(i + 1) % polygon.len()]]))
                    .fold(f32::INFINITY, f32::min);
                (distance < 9.).then_some((plane.id, distance))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id)
    }
    fn cutaway_handles(r: Rect) -> [Rect; 4] {
        [
            Rect::from_center_size(pos2(r.center().x, r.top() + 30.), vec2(42., 20.)),
            Rect::from_center_size(pos2(r.right() - 30., r.center().y), vec2(20., 42.)),
            Rect::from_center_size(pos2(r.center().x, r.bottom() - 30.), vec2(42., 20.)),
            Rect::from_center_size(pos2(r.left() + 30., r.center().y), vec2(20., 42.)),
        ]
    }
    fn cutaway_handle_normal(&self, r: Rect, index: usize, model: bool) -> DVec3 {
        let outward = [vec2(0., -1.), vec2(1., 0.), vec2(0., 1.), vec2(-1., 0.)][index];
        if !model {
            let center = self.cutaway_plan_point(r, r.center());
            return (self.cutaway_plan_point(r, r.center() + outward * 100.) - center).normalize();
        }
        let center = self.camera.target;
        let at = self.cutaway_screen(r, center, true);
        [
            DVec3::X,
            DVec3::NEG_X,
            DVec3::Y,
            DVec3::NEG_Y,
            DVec3::Z,
            DVec3::NEG_Z,
        ]
        .into_iter()
        .max_by(|a, b| {
            let score = |axis: DVec3| {
                (self.cutaway_screen(r, center + axis, true) - at)
                    .normalized()
                    .dot(outward)
            };
            score(*a).total_cmp(&score(*b))
        })
        .unwrap_or(DVec3::Z)
    }
    fn start_cutaway_offset(
        &mut self,
        r: Rect,
        pos: Pos2,
        normal: DVec3,
        id: Option<u64>,
        model: bool,
    ) {
        if !self.cutaway_entry_allowed() {
            return;
        }
        let source = self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .clone();
        if id.is_none() && source.planes.len() >= 9 {
            self.cutaway_ui.error = self.language.translate("At most 9 cutting planes").into();
            return;
        }
        let bounds = self.cutaway_bounds();
        let center = (bounds[0] + bounds[1]) * 0.5;
        let mut candidate = source.clone();
        let plane = id.unwrap_or(source.next_id);
        let initial = if let Some(id) = id {
            source.planes.iter().find(|p| p.id == id).unwrap().offset_m
        } else {
            let far = DVec3::new(
                if normal.x >= 0. {
                    bounds[1].x
                } else {
                    bounds[0].x
                },
                if normal.y >= 0. {
                    bounds[1].y
                } else {
                    bounds[0].y
                },
                if normal.z >= 0. {
                    bounds[1].z
                } else {
                    bounds[0].z
                },
            );
            normal.dot(far)
        };
        if id.is_none() {
            candidate.planes.push(CuttingPlane {
                id: plane,
                normal: normal.to_array(),
                offset_m: initial,
            });
            candidate.next_id = plane.saturating_add(1);
        }
        let anchor = center + normal * (initial - normal.dot(center));
        let baseline = if model {
            self.mass_normal_pointer_distance(r, anchor, normal, pos, pos)
        } else {
            normal.dot(self.cutaway_plan_point(r, pos))
        };
        self.cutaway_ui.selected = Some(plane);
        self.cutaway_ui.error.clear();
        self.cutaway_ui.session = Some(Session {
            context: self.host.context(),
            path: self.path.clone(),
            request: storage::new_document_identity(),
            source,
            candidate,
            plane,
            added: id.is_none(),
            ready: false,
            model,
            gesture: Gesture::Offset {
                anchor,
                normal,
                initial,
                origin: pos,
                baseline,
                moving: true,
                first_release: true,
            },
        });
    }
    fn finalize_cutaway(&mut self) {
        if !self.cutaway_entry_allowed() {
            return;
        }
        let Some(session) = self
            .cutaway_ui
            .session
            .as_ref()
            .filter(|s| s.ready)
            .cloned()
        else {
            return;
        };
        if session.context != self.host.context()
            || session.path != self.path
            || session.source != self.host.document.editor.project.plan_options.cutaway
        {
            self.cutaway_ui.error = self
                .language
                .translate("Cutaway changed; preview cancelled")
                .into();
            self.cancel_cutaway();
            return;
        }
        let Some(plane) = session
            .candidate
            .planes
            .iter()
            .find(|p| p.id == session.plane)
        else {
            return;
        };
        let edit = if let Gesture::Rotate {
            base,
            direction,
            pivot,
            angle,
            ..
        } = &session.gesture
            && !session.added
            && *base == session.source
        {
            CutawayEdit::RotatePlane {
                id: session.plane,
                origin: pivot.to_array(),
                axis: direction.to_array(),
                angle_degrees: *angle,
            }
        } else if session.added {
            CutawayEdit::AddPlane {
                normal: plane.normal,
                offset_m: plane.offset_m,
            }
        } else {
            CutawayEdit::SetPlane {
                id: plane.id,
                normal: plane.normal,
                offset_m: plane.offset_m,
            }
        };
        let result = edit
            .command_with_surfaces(
                &self.host.document.editor.project,
                &self
                    .host
                    .document
                    .editor
                    .surface_choices
                    .preview_library(&self.host.document.editor.project.surfaces),
            )
            .and_then(|command| {
                self.host
                    .dispatch(
                        session.context,
                        HostCommand::Apply {
                            request_id: session.request,
                            commands: vec![command],
                        },
                    )
                    .map(|_| ())
            });
        match result {
            Ok(()) => {
                self.cancel_cutaway();
                self.cutaway_ui.error.clear();
            }
            Err(error) => self.cutaway_ui.error = error,
        }
    }
    pub(super) fn cutaway_shortcuts(&mut self, ctx: &Context) -> bool {
        if self.cutaway_ui.context_open
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            egui::Popup::close_all(ctx);
            self.cutaway_ui.context_open = false;
            self.cutaway_ui.context_model = None;
            return true;
        }
        if self.cutaway_ui.attribute_draft.is_some()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.cutaway_ui.attribute_draft = None;
            return true;
        }
        if self.cutaway_ui.session.as_ref().is_some_and(|s| {
            !matches!(self.view, View::Plan | View::Model | View::Split)
                || (self.view != View::Split && ((self.view == View::Model) != s.model))
        }) {
            self.cancel_cutaway();
            return true;
        }
        if self.cutaway_ui.session.is_some() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.cancel_cutaway();
                return true;
            }
            if !ctx.egui_wants_keyboard_input()
                && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
            {
                self.finalize_cutaway();
                return true;
            }
            return true;
        }
        if self.cutaway_ui.attribute_draft.is_some() {
            return true;
        }
        if let Some(id) = self.cutaway_ui.selected {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.cutaway_ui.selected = None;
                return true;
            }
            if !ctx.egui_wants_keyboard_input()
                && ctx.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::Delete)
                        || i.consume_key(Modifiers::NONE, Key::Backspace)
                })
            {
                self.apply_cutaway_edit(CutawayEdit::DeletePlane { id });
                self.cutaway_ui.selected = None;
                return true;
            }
        }
        false
    }
    fn define_cutaway_candidate(
        session: &mut Session,
        normal: DVec3,
        anchor: DVec3,
    ) -> Result<(), String> {
        if !normal.is_finite() || normal.length_squared() < 1e-16 || !anchor.is_finite() {
            return Err("Cutting plane needs three distinct non-collinear points".into());
        }
        let normal = normal.normalize();
        let plane = CuttingPlane {
            id: session.plane,
            normal: normal.to_array(),
            offset_m: normal.dot(anchor),
        };
        if let Some(existing) = session
            .candidate
            .planes
            .iter_mut()
            .find(|p| p.id == plane.id)
        {
            *existing = plane;
        } else {
            session.candidate.planes.push(plane);
            session.candidate.next_id = session.plane.saturating_add(1);
        }
        session.ready = true;
        Ok(())
    }
    fn cutaway_custom_click(&mut self, r: Rect, pos: Pos2, model: bool) {
        let hit = if model {
            self.cutaway_definition_hit(r, pos, self.cutaway_document())
        } else {
            None
        };
        let point = if model {
            hit.as_ref().map(|h| h.position_m)
        } else {
            Some(self.cutaway_plan_point(r, pos))
        };
        let Some(point) = point else {
            self.cutaway_ui.error = self
                .language
                .translate("Pick a model surface, edge or hotspot")
                .into();
            return;
        };
        let Some(mut session) = self.cutaway_ui.session.take() else {
            return;
        };
        let mut result = Ok(());
        if let Gesture::Custom { points, .. } = &mut session.gesture {
            if !model {
                points.push(point);
                if points.len() == 2 {
                    let delta = points[1] - points[0];
                    let normal = DVec3::new(delta.y, -delta.x, 0.);
                    let anchor = points[0];
                    result = Self::define_cutaway_candidate(&mut session, normal, anchor);
                    if result.is_ok() {
                        session.gesture = Gesture::Offset {
                            anchor,
                            normal: normal.normalize(),
                            initial: normal.normalize().dot(anchor),
                            origin: pos,
                            baseline: normal.normalize().dot(point),
                            moving: true,
                            first_release: false,
                        };
                    }
                }
            } else {
                match self.cutaway_ui.definition {
                    Definition::Surface => {
                        let normal = DVec3::from_array(hit.as_ref().unwrap().normal);
                        result = Self::define_cutaway_candidate(&mut session, normal, point);
                        if result.is_ok() {
                            let baseline =
                                self.mass_normal_pointer_distance(r, point, normal, pos, pos);
                            session.gesture = Gesture::Offset {
                                anchor: point,
                                normal,
                                initial: normal.dot(point),
                                origin: pos,
                                baseline,
                                moving: true,
                                first_release: false,
                            };
                        }
                    }
                    Definition::Edge => {
                        if points.is_empty() {
                            if let Some(edge) = hit.as_ref().and_then(|h| h.edge_m) {
                                points.extend(edge.map(DVec3::from_array));
                            } else {
                                result = Err(self
                                    .language
                                    .translate("Pick an edge of the model")
                                    .into());
                            }
                        } else {
                            let normal = (points[1] - points[0]).cross(point - points[0]);
                            let anchor = points[0];
                            result = Self::define_cutaway_candidate(&mut session, normal, anchor);
                        }
                    }
                    Definition::ThreePoints => {
                        points.push(point);
                        if points.len() == 3 {
                            let normal = (points[1] - points[0]).cross(points[2] - points[0]);
                            let anchor = points[0];
                            result = Self::define_cutaway_candidate(&mut session, normal, anchor);
                            if result.is_err()
                                && let Gesture::Custom { points, .. } = &mut session.gesture
                            {
                                points.pop();
                            }
                        }
                    }
                }
            }
        }
        if let Err(error) = result {
            self.cutaway_ui.error = error;
        } else {
            self.cutaway_ui.error.clear();
        }
        self.cutaway_ui.session = Some(session);
    }
    fn start_cutaway_rotation(&mut self, id: u64, model: bool) {
        if !self.cutaway_entry_allowed() {
            return;
        }
        // A context-menu operation continues the same unconfirmed plane.
        // Keep the original document/version/request for one final commit.
        let previous = self.cutaway_ui.session.take().filter(|s| s.plane == id);
        let source = previous
            .as_ref()
            .map(|s| s.source.clone())
            .unwrap_or_else(|| {
                self.host
                    .document
                    .editor
                    .project
                    .plan_options
                    .cutaway
                    .clone()
            });
        let base = previous
            .as_ref()
            .map(|s| s.candidate.clone())
            .unwrap_or_else(|| source.clone());
        let Some(original) = base.planes.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        let bounds = self.cutaway_bounds();
        let pivot = plane_anchor(&original, (bounds[0] + bounds[1]) * 0.5);
        self.cutaway_ui.session = Some(Session {
            context: self.host.context(),
            path: self.path.clone(),
            request: previous
                .as_ref()
                .map(|s| s.request.clone())
                .unwrap_or_else(storage::new_document_identity),
            candidate: base.clone(),
            source,
            plane: id,
            added: previous.as_ref().is_some_and(|s| s.added),
            ready: true,
            model,
            gesture: Gesture::Rotate {
                base,
                axis: 2,
                direction: DVec3::Z,
                axis_points: Vec::new(),
                pick_axis: 0,
                pivot,
                angle: 0.,
                points: Vec::new(),
            },
        });
    }
    fn update_cutaway_rotation(session: &mut Session) {
        if let Gesture::Rotate {
            base,
            direction,
            pivot,
            angle,
            ..
        } = &session.gesture
        {
            let edit = CutawayEdit::RotatePlane {
                id: session.plane,
                origin: pivot.to_array(),
                axis: direction.to_array(),
                angle_degrees: *angle,
            };
            match edit.apply(base) {
                Ok(candidate) => {
                    session.candidate = candidate;
                    session.ready = true;
                }
                Err(_) => {
                    session.ready = false;
                }
            }
        }
    }
    /// Resolves cutaway ownership before element selection/creation sees input.
    pub(super) fn cutaway_canvas_input(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
        model: bool,
    ) -> bool {
        if ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| r.contains(p))
        {
            self.cutaway_ui.last_model = model;
        }
        if self.cutaway_ui.session.as_ref().is_some_and(|s| {
            s.context != self.host.context()
                || s.path != self.path
                || s.source != self.host.document.editor.project.plan_options.cutaway
        }) {
            self.cancel_cutaway();
            self.cutaway_ui.error = self
                .language
                .translate("Cutaway changed; preview cancelled")
                .into();
        }
        if !self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled
        {
            return false;
        }
        if self.cutaway_ui.attribute_draft.is_some() {
            return true;
        }
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let panel = self
            .cutaway_ui
            .panel_rect
            .is_some_and(|panel| pointer.is_some_and(|p| panel.contains(p)));
        if panel && !self.cutaway_ui.context_open {
            return true;
        }
        let handles = Self::cutaway_handles(r);
        let shown = self.cutaway_document().show_planes;
        // Handles are real controls, with a stable input/accessibility identity.
        // A painter-only handle can lose the press to another canvas response.
        let mut owned_response = response.clone();
        let mut activated_handle = None;
        for (index, rect) in handles.iter().enumerate() {
            if !shown && index != 0 {
                continue;
            }
            let handle_response = ui.interact(
                *rect,
                Id::new(("cutaway_handle", model, index)),
                Sense::click_and_drag(),
            );
            handle_response.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    true,
                    if shown {
                        format!("{} {}", self.language.translate("Cutting Plane"), index + 1)
                    } else {
                        self.language.translate("Show Cutting Planes").into()
                    },
                )
            });
            if handle_response.clicked() {
                activated_handle = Some(index);
            }
            owned_response = owned_response.union(handle_response);
        }
        let response = &owned_response;

        if !shown {
            if activated_handle == Some(0) {
                self.toggle_cutaway_planes();
                return true;
            }
            return false;
        }
        let bounds = self.cutaway_bounds();
        let hit = pointer
            .filter(|p| r.contains(*p))
            .and_then(|p| self.cutaway_plane_at(r, p, bounds, model));
        let handle = pointer.and_then(|p| handles.iter().position(|h| h.contains(p)));
        if self.cutaway_context_menu(ui, response, hit, handle.is_some(), model) {
            return true;
        }
        if self.cutaway_ui.session.is_none() {
            if (ui.input(|i| i.pointer.primary_pressed() && !i.modifiers.any())
                && response.hovered())
                || activated_handle.is_some()
            {
                let pos = activated_handle
                    .map(|index| handles[index].center())
                    .or(pointer)
                    .unwrap();
                if let Some(index) = activated_handle.or(handle) {
                    let normal = self.cutaway_handle_normal(r, index, model);
                    self.start_cutaway_offset(r, pos, normal, None, model);
                    return true;
                }
                if let Some(id) = hit {
                    let normal = DVec3::from_array(
                        self.cutaway_document()
                            .planes
                            .iter()
                            .find(|p| p.id == id)
                            .unwrap()
                            .normal,
                    );
                    self.start_cutaway_offset(r, pos, normal, Some(id), model);
                    return true;
                }
            }
            if ui.input(|i| i.pointer.primary_pressed()) && response.hovered() {
                self.cutaway_ui.selected = None;
            }
            return false;
        }
        if self
            .cutaway_ui
            .session
            .as_ref()
            .is_some_and(|s| s.model != model)
        {
            return false;
        }
        let Some(pos) = pointer.filter(|p| r.contains(*p)) else {
            return true;
        };
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.cancel_cutaway();
            return true;
        }
        let mut session = self.cutaway_ui.session.take().unwrap();
        // The interaction owns its small preview while the UI session is borrowed.
        let visible_cutaway = session.candidate.clone();
        match &mut session.gesture {
            Gesture::Offset {
                anchor,
                normal,
                initial,
                origin,
                baseline,
                moving,
                first_release,
            } => {
                if *moving {
                    let value = if model {
                        self.mass_normal_pointer_distance(r, *anchor, *normal, *origin, pos)
                    } else {
                        normal.dot(self.cutaway_plan_point(r, pos))
                    };
                    if let Some(plane) = session
                        .candidate
                        .planes
                        .iter_mut()
                        .find(|p| p.id == session.plane)
                    {
                        plane.offset_m = *initial + value - *baseline;
                    }
                    let release = ui.input(|i| i.pointer.primary_released());
                    let moved = pos.distance(*origin) > 3.;
                    if release && (*first_release || response.clicked()) {
                        if !*first_release || moved {
                            if handle.is_some() {
                                let delete = (!session.added).then_some(session.plane);
                                if let Some(id) = delete {
                                    self.apply_cutaway_edit(CutawayEdit::DeletePlane { id });
                                }
                                return true;
                            }
                            *moving = false;
                            session.ready = true;
                        }
                        *first_release = false;
                    }
                } else if ui.input(|i| i.pointer.primary_pressed()) && hit == Some(session.plane) {
                    if let Some(plane) = session
                        .candidate
                        .planes
                        .iter()
                        .find(|p| p.id == session.plane)
                    {
                        *initial = plane.offset_m;
                    }
                    *origin = pos;
                    *baseline = if model {
                        self.mass_normal_pointer_distance(r, *anchor, *normal, pos, pos)
                    } else {
                        normal.dot(self.cutaway_plan_point(r, pos))
                    };
                    *moving = true;
                    *first_release = true;
                }
            }
            Gesture::Custom { .. } => {
                self.cutaway_ui.session = Some(session);
                if response.clicked() {
                    self.cutaway_custom_click(r, pos, model);
                }
                return true;
            }
            Gesture::Rotate {
                direction,
                axis_points,
                pick_axis,
                pivot,
                angle,
                points,
                ..
            } => {
                if response.clicked() && *pick_axis == 1 {
                    if let Some(edge) = self
                        .cutaway_definition_hit(r, pos, &visible_cutaway)
                        .and_then(|hit| hit.edge_m)
                    {
                        *pivot = DVec3::from_array(edge[0]);
                        *direction = DVec3::from_array(edge[1]) - *pivot;
                        *pick_axis = 0;
                        points.clear();
                        Self::update_cutaway_rotation(&mut session);
                    } else {
                        self.cutaway_ui.error =
                            self.language.translate("Pick an edge of the model").into();
                    }
                } else if response.clicked()
                    && let Some(point) = self.cutaway_point(r, pos, model, &visible_cutaway)
                {
                    if *pick_axis == 2 {
                        axis_points.push(point);
                        if axis_points.len() == 2 {
                            *pivot = axis_points[0];
                            *direction = axis_points[1] - axis_points[0];
                            *pick_axis = 0;
                            points.clear();
                            Self::update_cutaway_rotation(&mut session);
                        }
                    } else {
                        points.push(point);
                        if points.len() == 1 {
                            *pivot = point;
                        }
                        if points.len() >= 3 {
                            let axis_vec = direction.normalize_or_zero();
                            let from = (points[1] - *pivot).reject_from_normalized(axis_vec);
                            let to = (points[2] - *pivot).reject_from_normalized(axis_vec);
                            if from.length_squared() > 1e-12 && to.length_squared() > 1e-12 {
                                *angle = axis_vec
                                    .dot(from.cross(to))
                                    .atan2(from.dot(to))
                                    .to_degrees();
                                Self::update_cutaway_rotation(&mut session);
                            }
                        }
                    }
                }
            }
        }
        self.cutaway_ui.session = Some(session);
        true
    }
    pub(super) fn paint_cutaway(&mut self, ui: &mut Ui, r: Rect, model: bool) {
        if !self
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .enabled
        {
            return;
        }
        let bounds = self.cutaway_bounds();
        let doc = self.cutaway_document().clone();
        let painter = ui.painter_at(r);
        let handles = Self::cutaway_handles(r);
        let active = self
            .cutaway_ui
            .session
            .as_ref()
            .is_some_and(|s| s.model == model);
        if doc.show_planes {
            for plane in &doc.planes {
                let polygon = self.cutaway_plane_outline(r, plane, bounds, model);
                if polygon.len() < 2 {
                    continue;
                }
                let selected = self.cutaway_ui.selected == Some(plane.id);
                if model {
                    let mut mesh = egui::Mesh::default();
                    for pos in &polygon {
                        mesh.colored_vertex(
                            *pos,
                            Color32::from_rgba_unmultiplied(
                                151,
                                87,
                                193,
                                if selected { 24 } else { 8 },
                            ),
                        );
                    }
                    mesh.add_triangle(0, 1, 2);
                    mesh.add_triangle(0, 2, 3);
                    painter.add(egui::Shape::mesh(mesh));
                    painter.add(egui::Shape::closed_line(
                        polygon.clone(),
                        Stroke::new(
                            if selected { 1.6 } else { 0.9 },
                            if selected {
                                PLANE_COLOR
                            } else {
                                PLANE_COLOR.gamma_multiply(0.65)
                            },
                        ),
                    ));
                } else {
                    painter.line_segment(
                        [polygon[0], polygon[1]],
                        Stroke::new(
                            if selected { 1.6 } else { 0.9 },
                            if selected {
                                PLANE_COLOR
                            } else {
                                PLANE_COLOR.gamma_multiply(0.65)
                            },
                        ),
                    );
                }
                let center = polygon.iter().fold(Vec2::ZERO, |sum, p| sum + p.to_vec2())
                    / polygon.len() as f32;
                let label = format!("{} {}", self.language.translate("Cutting Plane"), plane.id);
                painter.text(
                    center.to_pos2(),
                    Align2::CENTER_CENTER,
                    label,
                    FontId::proportional(11.),
                    PLANE_COLOR,
                );
            }
            if active {
                let [lo, hi] = bounds;
                let corners = [
                    DVec3::new(lo.x, lo.y, lo.z),
                    DVec3::new(hi.x, lo.y, lo.z),
                    DVec3::new(hi.x, hi.y, lo.z),
                    DVec3::new(lo.x, hi.y, lo.z),
                    DVec3::new(lo.x, lo.y, hi.z),
                    DVec3::new(hi.x, lo.y, hi.z),
                    DVec3::new(hi.x, hi.y, hi.z),
                    DVec3::new(lo.x, hi.y, hi.z),
                ];
                if model {
                    for [a, b] in [
                        [0, 1],
                        [1, 2],
                        [2, 3],
                        [3, 0],
                        [4, 5],
                        [5, 6],
                        [6, 7],
                        [7, 4],
                        [0, 4],
                        [1, 5],
                        [2, 6],
                        [3, 7],
                    ] {
                        painter.line_segment(
                            [
                                self.cutaway_screen(r, corners[a], true),
                                self.cutaway_screen(r, corners[b], true),
                            ],
                            Stroke::new(0.75, PLANE_COLOR.gamma_multiply(0.35)),
                        );
                    }
                }
            } else if let Some(index) = ui
                .input(|i| i.pointer.hover_pos())
                .and_then(|p| handles.iter().position(|h| h.contains(p)))
                && doc.planes.len() < 9
            {
                let normal = self.cutaway_handle_normal(r, index, model);
                let center = (bounds[0] + bounds[1]) * 0.5;
                let plane = CuttingPlane {
                    id: 0,
                    normal: normal.to_array(),
                    offset_m: normal.dot(center),
                };
                let polygon = self.cutaway_plane_outline(r, &plane, bounds, model);
                if polygon.len() > 2 {
                    painter.add(egui::Shape::closed_line(
                        polygon,
                        Stroke::new(1., PLANE_COLOR),
                    ));
                } else if polygon.len() == 2 {
                    painter.line_segment([polygon[0], polygon[1]], Stroke::new(1., PLANE_COLOR));
                }
            }
        }
        for (index, rect) in handles.into_iter().enumerate() {
            if !doc.show_planes && index != 0 {
                continue;
            }
            let hovered = ui
                .input(|i| i.pointer.hover_pos())
                .is_some_and(|p| rect.contains(p));
            let color = if active && hovered {
                Color32::from_rgb(233, 111, 97)
            } else {
                PLANE_COLOR
            };
            painter.rect_filled(
                rect,
                6.,
                if hovered {
                    Color32::from_rgb(76, 64, 93)
                } else {
                    ui.visuals().window_fill().gamma_multiply(0.96)
                },
            );
            painter.rect_stroke(
                rect,
                6.,
                Stroke::new(if hovered { 1.5 } else { 0.8 }, color),
                StrokeKind::Inside,
            );
            let center = rect.center();
            let stroke = Stroke::new(1.35, color);
            if !doc.show_planes {
                // Original vector eye: independent of platform glyph coverage.
                let points = [
                    vec2(-8., 0.),
                    vec2(-4., -3.),
                    vec2(0., -4.),
                    vec2(4., -3.),
                    vec2(8., 0.),
                    vec2(4., 3.),
                    vec2(0., 4.),
                    vec2(-4., 3.),
                ];
                painter.add(egui::Shape::closed_line(
                    points.into_iter().map(|p| center + p).collect(),
                    stroke,
                ));
                painter.circle_filled(center, 2., PLANE_COLOR);
            } else if active {
                painter.rect_stroke(
                    Rect::from_center_size(center + vec2(0., 2.), vec2(8., 8.)),
                    1.,
                    stroke,
                    StrokeKind::Inside,
                );
                painter.line_segment([center + vec2(-5., -4.), center + vec2(5., -4.)], stroke);
                painter.line_segment([center + vec2(-2., -6.), center + vec2(2., -6.)], stroke);
                for x in [-1.5, 1.5] {
                    painter.line_segment([center + vec2(x, 0.), center + vec2(x, 4.)], stroke);
                }
            } else {
                let rotate = |p: Vec2| match index {
                    0 => p,
                    1 => vec2(-p.y, p.x),
                    2 => -p,
                    _ => vec2(p.y, -p.x),
                };
                painter.add(egui::Shape::line(
                    [vec2(-5., -2.), vec2(0., 3.), vec2(5., -2.)]
                        .into_iter()
                        .map(|p| center + rotate(p))
                        .collect(),
                    stroke,
                ));
            }
        }
        if !doc.show_planes {
            self.cutaway_ui.panel_rect = None;
            return;
        }
        if let Some(session) = self
            .cutaway_ui
            .session
            .as_ref()
            .filter(|s| s.model == model)
        {
            let points = match &session.gesture {
                Gesture::Custom { points, .. } | Gesture::Rotate { points, .. } => {
                    points.as_slice()
                }
                _ => &[],
            };
            for point in points {
                painter.circle_filled(self.cutaway_screen(r, *point, model), 4., PLANE_COLOR);
            }
            for pair in points.windows(2) {
                painter.line_segment(
                    [
                        self.cutaway_screen(r, pair[0], model),
                        self.cutaway_screen(r, pair[1], model),
                    ],
                    Stroke::new(1.5, PLANE_COLOR),
                );
            }
        }
        if self.cutaway_ui.context_open {
            self.cutaway_ui.panel_rect = None;
        } else {
            self.cutaway_controls(ui.ctx(), r, model);
        }
    }
    fn cutaway_controls(&mut self, ctx: &Context, r: Rect, model: bool) {
        if self
            .cutaway_ui
            .session
            .as_ref()
            .is_some_and(|s| s.model != model)
        {
            return;
        }
        let active = self
            .cutaway_ui
            .session
            .as_ref()
            .is_some_and(|s| s.model == model);
        let selected = self
            .cutaway_ui
            .selected
            .and_then(|id| self.cutaway_document().planes.iter().find(|p| p.id == id))
            .cloned();
        if !active && selected.is_none() && self.cutaway_ui.error.is_empty() {
            self.cutaway_ui.panel_rect = None;
            return;
        }
        let mut session = if active {
            self.cutaway_ui.session.take()
        } else {
            None
        };
        let mut confirm = false;
        let mut cancel = false;
        let mut offset = false;
        let mut rotate = false;
        let mut reverse = false;
        let mut delete = false;
        let language = self.language;
        let response = Area::new(Id::new(("cutaway-controls", model)))
            .order(Order::Foreground)
            .fixed_pos(r.left_top() + vec2(28., 48.))
            .constrain_to(r)
            .show(ctx, |ui| {
                Frame::popup(ui.style())
                    .corner_radius(8.)
                    .inner_margin(12.)
                    .stroke(Stroke::new(1., PLANE_COLOR.gamma_multiply(0.55)))
                    .show(ui, |ui| {
                        ui.set_width((r.width() - 50.).clamp(120., 276.));
                        ui.spacing_mut().item_spacing = vec2(8., 8.);
                        ui.horizontal(|ui| {
                            let (rect, _) = ui.allocate_exact_size(vec2(22., 22.), Sense::hover());
                            menu::PlaneIcon::Show.paint(ui.painter(), rect, PLANE_COLOR);
                            ui.label(RichText::new(language.translate("3D Cutaway")).strong());
                            if let Some(plane) = selected.as_ref() {
                                ui.label(RichText::new(format!("#{}", plane.id)).small().weak());
                            }
                        });
                        ui.separator();
                        ScrollArea::vertical()
                            .id_salt(("cutaway-controls-scroll", model))
                            .max_height((r.height() - 132.).max(48.))
                            .show(ui, |ui| {
                        if let Some(session) = &mut session {
                            match &mut session.gesture {
                                Gesture::Custom { model, points } => {
                                    if *model {
                                        ui.horizontal_wrapped(|ui| {
                                            for (method, label) in [
                                                (Definition::Surface, "Plane surface"),
                                                (Definition::Edge, "Edge and point"),
                                                (Definition::ThreePoints, "Three points"),
                                            ] {
                                                if ui.selectable_label(self.cutaway_ui.definition == method, language.translate(label)).clicked() {
                                                    self.cutaway_ui.definition = method;
                                                    points.clear();
                                                    session.candidate = session.source.clone();
                                                    session.ready = false;
                                                }
                                            }
                                        });
                                    }
                                    ui.label(language.translate(if *model { "Pick model points to define the cutting plane" } else { "Click two points to define the cutting line" }));
                                    ui.weak(format!("{}: {}", language.translate("Points"), points.len()));
                                }
                                Gesture::Offset { moving, .. } => {
                                    ui.weak(language.translate(if *moving { "Place Cutting Plane" } else { "Finalize Cutting Plane" }));
                                    if let Some(plane) = session.candidate.planes.iter_mut().find(|p| p.id == session.plane) {
                                        ui.horizontal(|ui| {
                                            ui.label(language.translate("Plane offset"));
                                            let response = ui.add(DragValue::new(&mut plane.offset_m).speed(0.01).fixed_decimals(3).suffix(" m"));
                                            if response.changed() || response.has_focus() { *moving = false; session.ready = true; }
                                        });
                                    }
                                }
                                Gesture::Rotate { axis, direction, axis_points, pick_axis, pivot, angle, points, .. } => {
                                    ui.label(language.translate("Rotate Cutting Plane"));
                                    let mut changed = false;
                                    ui.horizontal(|ui| {
                                        ui.label(language.translate("Rotation axis"));
                                        for (index, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                                            if ui.selectable_value(axis, index, label).clicked() {
                                                *direction = [DVec3::X, DVec3::Y, DVec3::Z][index];
                                                changed = true;
                                            }
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.add_enabled(model, Button::new(language.translate("Pick axis from edge"))).clicked() { *pick_axis=1; axis_points.clear(); points.clear(); }
                                        if ui.button(language.translate("Define axis with two points")).clicked() { *pick_axis=2; axis_points.clear(); points.clear(); }
                                    });
                                    if *pick_axis != 0 {
                                        ui.weak(language.translate(if *pick_axis == 1 { "Pick an edge of the model" } else { "Pick two distinct points for the rotation axis" }));
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(language.translate("Angle"));
                                        changed |= ui.add(DragValue::new(angle).speed(0.5).suffix(" °")).changed();
                                    });
                                    ui.collapsing(language.translate("Axis and pivot coordinates"), |ui| {
                                        Grid::new(("cutaway-axis-coordinates", model)).num_columns(2).spacing(vec2(12., 6.)).show(ui, |ui| {
                                            for (index, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                                                ui.label(format!("{} {label}", language.translate("Axis direction")));
                                                changed |= ui.add(DragValue::new(&mut direction[index]).speed(0.01).fixed_decimals(3)).changed();
                                                ui.end_row();
                                            }
                                            for (index, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                                                ui.label(format!("{} {label}", language.translate("Pivot")));
                                                changed |= ui.add(DragValue::new(&mut pivot[index]).speed(0.01).suffix(" m")).changed();
                                                ui.end_row();
                                            }
                                        });
                                    });
                                    ui.weak(language.translate(if model { "Pick model points for pivot, start and end; or enter axis and pivot coordinates" } else { "Or click pivot, start and end points on canvas" }));
                                    if changed { points.clear(); Self::update_cutaway_rotation(session); }
                                }
                            }
                            if session.ready {
                                ui.horizontal(|ui| {
                                    rotate = menu::PlaneIcon::Rotate.tool(ui, language.translate("Rotate Cutting Plane"));
                                    reverse = menu::PlaneIcon::Reverse.tool(ui, language.translate("Reverse Cutting Plane Direction"));
                                    delete = menu::PlaneIcon::Delete.tool(ui, language.translate("Delete Cutting Plane"));
                                });
                            }
                        } else if let Some(plane) = &selected {
                            if ui.button(format!("{}: {:.3} m", language.translate("Plane offset"), plane.offset_m)).clicked() { offset = true; }
                            ui.horizontal(|ui| {
                                rotate = menu::PlaneIcon::Rotate.tool(ui, language.translate("Rotate Cutting Plane"));
                                reverse = menu::PlaneIcon::Reverse.tool(ui, language.translate("Reverse Cutting Plane Direction"));
                                delete = menu::PlaneIcon::Delete.tool(ui, language.translate("Delete Cutting Plane"));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    cancel = ui.small_button(language.translate("Close")).clicked();
                                });
                            });
                        }
                        if !self.cutaway_ui.error.is_empty() {
                            ui.colored_label(ui.visuals().error_fg_color, &self.cutaway_ui.error);
                        }
                            });
                        if let Some(session) = &session {
                            ui.separator();
                            ui.horizontal_wrapped(|ui| {
                                confirm = ui.add_enabled(session.ready, Button::new(language.translate("Finalize")).fill(Color32::from_rgb(82, 64, 112)).min_size(vec2(112., 28.))).clicked();
                                cancel = ui.add(Button::new(language.translate("Cancel")).min_size(vec2(80., 28.))).clicked();
                            });
                        }
                    });
            });
        self.cutaway_ui.panel_rect = Some(response.response.rect);
        if active {
            self.cutaway_ui.session = session;
        }
        if cancel {
            self.cancel_cutaway();
            self.cutaway_ui.selected = None;
            self.cutaway_ui.error.clear();
        }
        if confirm {
            self.finalize_cutaway();
        }
        if let Some(plane) = selected {
            if offset {
                let bounds = self.cutaway_bounds();
                let anchor = plane_anchor(&plane, (bounds[0] + bounds[1]) * 0.5);
                let pos = self.cutaway_screen(r, anchor, model);
                self.start_cutaway_offset(
                    r,
                    pos,
                    DVec3::from_array(plane.normal),
                    Some(plane.id),
                    model,
                );
                if let Some(session) = &mut self.cutaway_ui.session {
                    session.ready = true;
                    if let Gesture::Offset { moving, .. } = &mut session.gesture {
                        *moving = false;
                    }
                }
            }
            if rotate {
                self.start_cutaway_rotation(plane.id, model);
            }
            if reverse {
                self.reverse_cutaway_selection(plane.id);
            }
            if delete {
                let added = self
                    .cutaway_ui
                    .session
                    .as_ref()
                    .is_some_and(|s| s.plane == plane.id && s.added);
                self.cancel_cutaway();
                if !added {
                    self.apply_cutaway_edit(CutawayEdit::DeletePlane { id: plane.id });
                }
                self.cutaway_ui.selected = None;
            }
        }
    }
    pub(super) fn cutaway_attributes_dialog(&mut self, ctx: &Context) {
        let Some((context, mut attributes)) = self.cutaway_ui.attribute_draft.take() else {
            return;
        };
        let mut open = true;
        let mut accept = false;
        let mut cancel = false;
        Window::new(self.language.translate("Filter and Cut Elements in 3D…")).id(Id::new("cutaway-attributes"))
            .open(&mut open).collapsible(false).resizable(false).show(ctx,|ui|{
                ui.label(RichText::new(self.language.translate("Cut Surface Display")).strong());
                ui.label(self.language.translate("This panel edits cut surfaces; story and marquee filters remain in the view controls"));
                ui.radio_value(&mut attributes.use_element_attributes,true,self.language.translate("Use Element Attributes"));
                ui.radio_value(&mut attributes.use_element_attributes,false,self.language.translate("Custom"));
                ui.add_enabled_ui(!attributes.use_element_attributes,|ui|{
                    surfaces_ui::surface_combo(ui,self.language,&self.host.document.editor.project.surfaces,&mut attributes.surface,"cutaway-surface");
                    ui.horizontal(|ui|{ui.label(self.language.translate("Cut edge pen"));ui.add(DragValue::new(&mut attributes.pen).range(1..=255));});
                });
                ui.label(self.language.translate("Composite layers are not shown by 3D Cutaway"));
                if !self.cutaway_ui.error.is_empty(){ui.colored_label(ui.visuals().error_fg_color,&self.cutaway_ui.error);}
                ui.horizontal(|ui|{accept=ui.button(self.language.translate("OK")).clicked();cancel=ui.button(self.language.translate("Cancel")).clicked();});
            });
        if accept {
            if context != self.host.context() {
                self.cutaway_ui.error = self
                    .language
                    .translate("Cutaway changed; preview cancelled")
                    .into();
            } else if self.apply_cutaway_edit(CutawayEdit::SetAttributes {
                attributes: attributes.clone(),
            }) {
                return;
            }
        }
        if open && !cancel {
            self.cutaway_ui.attribute_draft = Some((context, attributes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup(model: bool) -> (Context, AtelierApp) {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "Cutaway input test".into());
        app.recovery_slot = None;
        app.language = UiLanguage::English;
        app.host.document.editor = Editor::new(Project::default());
        app.host.document.editor.set_tool(Tool::Select);
        app.view = if model { View::Model } else { View::Plan };
        assert!(app.apply_cutaway_edit(CutawayEdit::SetEnabled { enabled: true }));
        (ctx, app)
    }
    fn frame(ctx: &Context, app: &mut AtelierApp, model: bool, events: Vec<Event>) -> FullOutput {
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                events,
                ..Default::default()
            },
            |ui| {
                app.shortcuts(ui.ctx());
                CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
                    if model {
                        app.model_view(ui)
                    } else {
                        app.plan(ui)
                    }
                });
            },
        );
        out.textures_delta.clear();
        out
    }
    fn pointer(ctx: &Context, app: &mut AtelierApp, model: bool, pos: Pos2, pressed: bool) {
        frame(
            ctx,
            app,
            model,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
    fn text_position(output: &FullOutput, label: &str) -> Option<Pos2> {
        fn walk(shape: &egui::Shape, label: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() / 2.)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| walk(s, label)),
                _ => None,
            }
        }
        output.shapes.iter().find_map(|s| walk(&s.shape, label))
    }
    fn open_plane_menu(ctx: &Context, app: &mut AtelierApp, model: bool, pos: Pos2) -> FullOutput {
        frame(ctx, app, model, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                ctx,
                app,
                model,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Secondary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        frame(ctx, app, model, vec![])
    }
    fn choose_plane_menu(
        ctx: &Context,
        app: &mut AtelierApp,
        model: bool,
        output: &FullOutput,
        label: &str,
    ) {
        let pos = text_position(output, label).unwrap_or_else(|| {
            panic!(
                "menu entry: {label}, open={}, popup={}, panel={:?}, selected={:?}",
                app.cutaway_ui.context_open,
                egui::Popup::is_any_open(ctx),
                app.cutaway_ui.panel_rect,
                app.cutaway_ui.selected
            )
        });
        pointer(ctx, app, model, pos, true);
        pointer(ctx, app, model, pos, false);
    }
    #[test]
    fn selected_plane_right_click_keeps_complete_menu_and_cancels_without_commit() {
        for model in [false, true] {
            let (ctx, mut app) = setup(model);
            app.apply_cutaway_edit(CutawayEdit::AddPlane {
                normal: [1., 0., 0.],
                offset_m: 0.,
            });
            frame(&ctx, &mut app, model, vec![]);
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
            let pos = pos2(400., 400.);
            if model {
                app.start_cutaway_offset(rect, pos, DVec3::X, Some(1), model);
            } else {
                // A real left press on the visible line starts the edit that used
                // to suppress the right-click menu altogether.
                let hit = app.cutaway_screen(rect, DVec3::ZERO, false) + vec2(0., 100.);
                frame(&ctx, &mut app, model, vec![Event::PointerMoved(hit)]);
                pointer(&ctx, &mut app, model, hit, true);
                pointer(&ctx, &mut app, model, hit, false);
            }
            assert!(app.cutaway_active());
            let before = app.host.document.editor.project.clone();
            let revision = app.host.document.editor.revision;
            let output = open_plane_menu(&ctx, &mut app, model, pos);
            let mut last_y = 0.;
            for label in [
                "Reverse Cutting Plane Direction",
                "Rotate Cutting Plane",
                "Delete Cutting Plane",
                "Show Cutting Planes",
                "Delete All Cutting Planes",
                "Create Custom Cutting Plane",
                "Cancel",
            ] {
                let p = text_position(&output, label)
                    .unwrap_or_else(|| panic!("missing {label}, model={model}"));
                assert!(p.y > last_y, "native menu order");
                last_y = p.y;
            }
            assert!(
                text_position(&output, "Tool Settings").is_none(),
                "element menu must not steal the popup"
            );
            assert_eq!(app.host.document.editor.project, before);
            frame(
                &ctx,
                &mut app,
                model,
                vec![Event::Key {
                    key: Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
            );
            assert!(app.cutaway_active(), "Esc dismisses only the menu");
            let output = open_plane_menu(&ctx, &mut app, model, pos);
            choose_plane_menu(&ctx, &mut app, model, &output, "Cancel");
            assert!(!app.cutaway_active());
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.document.editor.revision, revision);
        }
    }
    #[test]
    fn draft_plane_menu_reverse_rotate_and_delete_preserve_one_commit_boundary() {
        let (ctx, mut app) = setup(true);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let pos = pos2(400., 400.);
        frame(&ctx, &mut app, true, vec![]);
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        app.start_cutaway_offset(rect, pos, DVec3::Z, None, true);
        let session = app.cutaway_ui.session.as_mut().unwrap();
        session.ready = true;
        if let Gesture::Offset { moving, .. } = &mut session.gesture {
            *moving = false;
        }
        let original = session.candidate.planes[0].clone();
        let request = session.request.clone();
        let output = open_plane_menu(&ctx, &mut app, true, pos);
        choose_plane_menu(
            &ctx,
            &mut app,
            true,
            &output,
            "Reverse Cutting Plane Direction",
        );
        let session = app.cutaway_ui.session.as_ref().unwrap();
        assert_eq!(session.candidate.planes[0].normal, [0., 0., -1.]);
        assert_eq!(session.candidate.planes[0].offset_m, -original.offset_m);
        assert_eq!(app.host.document.editor.project, before);
        let output = open_plane_menu(&ctx, &mut app, true, pos);
        choose_plane_menu(&ctx, &mut app, true, &output, "Rotate Cutting Plane");
        let session = app.cutaway_ui.session.as_mut().unwrap();
        assert!(session.added);
        assert_eq!(session.request, request);
        if let Gesture::Rotate {
            direction,
            angle,
            pivot,
            ..
        } = &mut session.gesture
        {
            *direction = DVec3::X;
            *angle = 90.;
            *pivot = DVec3::ZERO;
        } else {
            panic!("rotation entry");
        }
        AtelierApp::update_cutaway_rotation(session);
        let expected = session.candidate.planes[0].clone();
        assert_eq!(app.host.document.editor.project, before);
        app.finalize_cutaway();
        assert_eq!(
            app.host.document.editor.project.plan_options.cutaway.planes[0],
            expected
        );
        assert_eq!(app.host.document.editor.revision, revision + 1);
        app.host
            .dispatch(app.host.context(), HostCommand::Undo)
            .unwrap();
        assert_eq!(app.host.document.editor.project, before);
        // A fresh unconfirmed plane can be deleted without a failed document edit.
        app.start_cutaway_offset(rect, pos, DVec3::Z, None, true);
        let revision = app.host.document.editor.revision;
        let output = open_plane_menu(&ctx, &mut app, true, pos);
        choose_plane_menu(&ctx, &mut app, true, &output, "Delete Cutting Plane");
        assert!(!app.cutaway_active());
        assert!(app.cutaway_ui.error.is_empty());
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.project, before);
        app.start_cutaway_offset(rect, pos, DVec3::Z, None, true);
        let output = open_plane_menu(&ctx, &mut app, true, pos);
        choose_plane_menu(&ctx, &mut app, true, &output, "Delete All Cutting Planes");
        assert!(!app.cutaway_active());
        assert!(app.cutaway_ui.error.is_empty());
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(app.host.document.editor.project, before);
    }

    #[test]
    fn cutaway_display_cache_refreshes_after_model_edits_but_not_camera_motion() {
        let (_ctx, mut app) = setup(true);
        let mut project = Project::default();
        let id = project.add(
            0,
            crate::model::Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 0.),
                max: Point::new(100., 4.),
                thickness: 0.2,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        );
        app.host.document.editor = Editor::new(project);
        let original = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        assert_eq!(app.cutaway_bounds()[1].x, 100.);
        for span in [10., 50., 1000.] {
            app.camera.span = span;
            assert_eq!(app.cutaway_bounds()[1].x, 100.);
        }
        assert_eq!(app.host.document.editor.project, original);
        assert_eq!(app.host.document.editor.revision, revision);
        let mut element = app
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .unwrap()
            .clone();
        if let Shape::Slab { max, .. } = &mut element.shape {
            max.x = 200.;
        }
        app.host
            .dispatch(
                app.host.context(),
                HostCommand::Apply {
                    request_id: "frame-model-update".into(),
                    commands: vec![crate::command::ModelCommand::UpdateElement { element }],
                },
            )
            .unwrap();
        assert_eq!(app.cutaway_bounds()[1].x, 200.);
        app.host
            .dispatch(app.host.context(), HostCommand::Undo)
            .unwrap();
        assert_eq!(app.cutaway_bounds()[1].x, 100.);
    }

    #[test]
    fn compact_cutaway_rotation_keeps_confirmation_visible_outside_parameter_scroll() {
        for language in [UiLanguage::English, UiLanguage::SimplifiedChinese] {
            let (ctx, mut app) = setup(true);
            app.language = language;
            app.apply_cutaway_edit(CutawayEdit::AddPlane {
                normal: [0., 0., 1.],
                offset_m: 2.,
            });
            app.start_cutaway_rotation(1, true);
            let rect = Rect::from_min_size(Pos2::ZERO, vec2(320., 240.));
            for index in 0..4 {
                let mut output = ctx.run_ui(
                    RawInput {
                        screen_rect: Some(rect),
                        time: Some(index as f64 / 60.),
                        ..Default::default()
                    },
                    |ui| app.cutaway_controls(ui.ctx(), rect, true),
                );
                output.textures_delta.clear();
                // Areas have an initial sizing pass; require all subsequent
                // frames to keep the real confirmation controls on screen.
                if index > 0 {
                    for key in ["Finalize", "Cancel"] {
                        let pos = text_position(&output, language.translate(key))
                            .expect("fixed confirmation footer");
                        assert!(rect.contains(pos), "{language:?} {key}: {pos:?}");
                    }
                    let panel = app.cutaway_ui.panel_rect.unwrap();
                    assert!(panel.height() <= rect.height(), "{panel:?}");
                }
            }
        }
    }

    #[test]
    fn cutaway_pointer_preview_cancel_and_finalize_keep_single_authority() {
        for (model, handle_index) in [false, true]
            .into_iter()
            .flat_map(|model| (0..4).map(move |index| (model, index)))
        {
            let (ctx, mut app) = setup(model);
            let handle =
                AtelierApp::cutaway_handles(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)))
                    [handle_index]
                    .center();
            frame(&ctx, &mut app, model, vec![]);
            let project = app.host.document.editor.project.clone();
            let revision = app.host.document.editor.revision;
            let undo = app.host.document.editor.undo.len();
            frame(&ctx, &mut app, model, vec![Event::PointerMoved(handle)]);
            pointer(&ctx, &mut app, model, handle, true);
            assert!(
                app.cutaway_active(),
                "handle press: {model}: {:?}",
                app.cutaway_ui.error
            );
            for y in [80., 120., 160., 210.] {
                frame(
                    &ctx,
                    &mut app,
                    model,
                    vec![Event::PointerMoved(pos2(400., y))],
                );
            }
            pointer(&ctx, &mut app, model, pos2(400., 210.), false);
            assert!(app.cutaway_active(), "{model}: {:?}", app.cutaway_ui.error);
            assert_eq!(app.cutaway_preview().unwrap().planes.len(), 1);
            assert_eq!(app.host.document.editor.project, project);
            assert_eq!(app.host.document.editor.revision, revision);
            assert_eq!(app.host.document.editor.undo.len(), undo);
            assert!(
                app.host.document.editor.project.guides.is_empty(),
                "guide tab stole cutaway input"
            );
            assert!(app.guide_ui.tab_drag.is_none());
            app.cancel_cutaway();
            assert_eq!(app.host.document.editor.project, project);
            frame(&ctx, &mut app, model, vec![Event::PointerMoved(handle)]);
            pointer(&ctx, &mut app, model, handle, true);
            frame(
                &ctx,
                &mut app,
                model,
                vec![Event::PointerMoved(pos2(400., 250.))],
            );
            pointer(&ctx, &mut app, model, pos2(400., 250.), false);
            let output = frame(&ctx, &mut app, model, vec![]);
            let finalize = text_position(&output, "Finalize").expect("real confirmation button");
            pointer(&ctx, &mut app, model, finalize, true);
            pointer(&ctx, &mut app, model, finalize, false);
            assert!(!app.cutaway_active(), "confirmation committed");
            assert_eq!(
                app.host
                    .document
                    .editor
                    .project
                    .plan_options
                    .cutaway
                    .planes
                    .len(),
                1
            );
            assert_eq!(app.host.document.editor.revision, revision + 1);
            assert_eq!(app.host.document.editor.undo.len(), undo + 1);
            assert_eq!(app.host.document.editor.project.elements, project.elements);
            app.host
                .dispatch(app.host.context(), HostCommand::Undo)
                .unwrap();
            assert_eq!(app.host.document.editor.project, project);
        }
    }
    #[test]
    fn cutaway_handles_accept_accessibility_clicks_without_a_mouse_position() {
        use egui::accesskit::{Action, ActionRequest, TreeId};
        let (ctx, mut app) = setup(true);
        ctx.enable_accesskit();
        let before = app.host.document.editor.project.clone();
        let out = frame(&ctx, &mut app, true, vec![]);
        let id = out
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find(|(_, n)| n.supports_action(Action::Click) && n.label() == Some("Cutting Plane 1"))
            .unwrap()
            .0;
        frame(
            &ctx,
            &mut app,
            true,
            vec![Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })],
        );
        assert!(app.cutaway_active());
        assert_eq!(app.host.document.editor.project, before);
        app.cancel_cutaway();
        app.toggle_cutaway_planes();
        let out = frame(&ctx, &mut app, true, vec![]);
        let id = out
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find(|(_, n)| {
                n.supports_action(Action::Click) && n.label() == Some("Show Cutting Planes")
            })
            .unwrap()
            .0;
        frame(
            &ctx,
            &mut app,
            true,
            vec![Event::AccessKitActionRequest(ActionRequest {
                action: Action::Click,
                target_tree: TreeId::ROOT,
                target_node: id,
                data: None,
            })],
        );
        assert!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .cutaway
                .show_planes
        );
    }
    #[test]
    fn cutaway_drafts_do_not_follow_an_unsupported_view_or_another_document() {
        let (ctx, mut app) = setup(false);
        app.start_custom_cutaway();
        assert!(app.cutaway_active());
        app.view = View::Figure(1);
        app.cutaway_shortcuts(&ctx);
        assert!(!app.cutaway_active());
        app.view = View::Plan;
        app.start_custom_cutaway();
        app.cutaway_ui.selected = Some(1);
        app.cutaway_ui.context_open = true;
        app.host.document.editor = Editor::new(Project::default());
        app.source_document_opened();
        assert!(!app.cutaway_active());
        assert!(app.cutaway_ui.selected.is_none());
        assert!(app.cutaway_ui.attribute_draft.is_none());
        assert!(!app.cutaway_ui.context_open);
        assert!(!app.host.document.editor.dirty());
    }
    #[test]
    fn cutaway_rotation_preview_and_confirmation_share_axis_angle_and_origin_validation() {
        let (_ctx, mut app) = setup(true);
        assert!(app.apply_cutaway_edit(CutawayEdit::AddPlane {
            normal: [0., 0., 1.],
            offset_m: 2.
        }));
        let before = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        app.start_cutaway_rotation(1, true);
        for (axis, pivot, angle) in [
            (DVec3::ZERO, DVec3::ZERO, 90.),
            (DVec3::X, DVec3::ZERO, 3601.),
            (DVec3::X, DVec3::new(100001., 0., 0.), 90.),
        ] {
            let session = app.cutaway_ui.session.as_mut().unwrap();
            if let Gesture::Rotate {
                direction,
                pivot: origin,
                angle: value,
                ..
            } = &mut session.gesture
            {
                *direction = axis;
                *origin = pivot;
                *value = angle;
            }
            AtelierApp::update_cutaway_rotation(session);
            assert!(!session.ready);
            app.finalize_cutaway();
            assert_eq!(app.host.document.editor.project, before);
            assert_eq!(app.host.document.editor.revision, revision);
        }
        let session = app.cutaway_ui.session.as_mut().unwrap();
        if let Gesture::Rotate {
            direction,
            pivot,
            angle,
            ..
        } = &mut session.gesture
        {
            *direction = DVec3::X;
            *pivot = DVec3::ZERO;
            *angle = 90.;
        }
        AtelierApp::update_cutaway_rotation(session);
        assert!(session.ready);
        let plane = &session.candidate.planes[0];
        assert!(
            plane.normal[0].abs() < 1e-12
                && (plane.normal[1] + 1.).abs() < 1e-12
                && plane.normal[2].abs() < 1e-12
        );
        assert!((plane.offset_m - 2.).abs() < 1e-12);
        app.finalize_cutaway();
        assert!(!app.cutaway_active());
        assert_eq!(app.host.document.editor.revision, revision + 1);
        assert_eq!(app.host.document.editor.project.elements, before.elements);
        app.host
            .dispatch(app.host.context(), HostCommand::Undo)
            .unwrap();
        assert_eq!(app.host.document.editor.project, before);
    }
    #[test]
    fn cutaway_draft_is_cancelled_on_revision_change_and_cannot_steal_creation() {
        let (ctx, mut app) = setup(false);
        app.start_custom_cutaway();
        assert!(app.cutaway_active());
        let source = app.host.document.editor.project.clone();
        app.host.document.editor.revision += 1;
        frame(&ctx, &mut app, false, vec![]);
        assert!(!app.cutaway_active());
        assert_eq!(app.host.document.editor.project, source);
        app.host.document.editor.set_tool(Tool::Wall);
        app.host.document.editor.click(Point::new(1., 1.), 0.01);
        let anchor = app.host.document.editor.anchor;
        app.start_custom_cutaway();
        assert!(!app.cutaway_active());
        assert_eq!(app.host.document.editor.anchor, anchor);
        assert!(app.host.document.editor.model_input_active());
        assert!(app.cutaway_ui.error.contains("Finish or cancel"));
    }
    #[test]
    fn cutaway_hide_preserves_planes_and_custom_plan_uses_two_points() {
        let (ctx, mut app) = setup(false);
        app.start_custom_cutaway();
        frame(&ctx, &mut app, false, vec![]);
        for pos in [pos2(400., 300.), pos2(650., 350.)] {
            pointer(&ctx, &mut app, false, pos, true);
            pointer(&ctx, &mut app, false, pos, false);
        }
        assert_eq!(app.cutaway_preview().unwrap().planes.len(), 1);
        let doc = app.host.document.editor.project.clone();
        app.cancel_cutaway();
        assert_eq!(app.host.document.editor.project, doc);
        assert!(app.apply_cutaway_edit(CutawayEdit::AddPlane {
            normal: [0., 0., 1.],
            offset_m: 2.
        }));
        let planes = app
            .host
            .document
            .editor
            .project
            .plan_options
            .cutaway
            .planes
            .clone();
        app.toggle_cutaway_planes();
        assert!(
            !app.host
                .document
                .editor
                .project
                .plan_options
                .cutaway
                .show_planes
        );
        assert_eq!(
            app.host.document.editor.project.plan_options.cutaway.planes,
            planes
        );
        let eye = AtelierApp::cutaway_handles(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.)))[0]
            .center();
        frame(&ctx, &mut app, false, vec![Event::PointerMoved(eye)]);
        pointer(&ctx, &mut app, false, eye, true);
        pointer(&ctx, &mut app, false, eye, false);
        assert!(
            app.host
                .document
                .editor
                .project
                .plan_options
                .cutaway
                .show_planes
        );
        assert_eq!(
            app.host.document.editor.project.plan_options.cutaway.planes,
            planes
        );
    }
    #[test]
    fn cutaway_split_custom_uses_the_last_hovered_canvas_and_rejects_figures() {
        let (ctx, mut app) = setup(false);
        app.view = View::Split;
        let mut out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                events: vec![Event::PointerMoved(pos2(600., 450.))],
                ..Default::default()
            },
            |ui| {
                let left = Rect::from_min_size(Pos2::ZERO, vec2(400., 600.));
                let right = Rect::from_min_size(pos2(400., 0.), vec2(400., 600.));
                ui.scope_builder(UiBuilder::new().max_rect(left), |ui| app.plan(ui));
                ui.scope_builder(UiBuilder::new().max_rect(right), |ui| app.model_view(ui));
            },
        );
        out.textures_delta.clear();
        assert!(app.cutaway_ui.last_model);
        app.start_custom_cutaway();
        assert!(app.cutaway_ui.session.as_ref().unwrap().model);
        app.cancel_cutaway();
        app.view = View::Figure(1);
        app.start_custom_cutaway();
        assert!(!app.cutaway_active());
        assert!(app.cutaway_ui.error.contains("Open a floor plan"));
    }
}
