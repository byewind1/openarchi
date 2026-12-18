//! Concept-envelope adapters to the shared contour editor and property service.
//! The project remains authoritative; this module owns only a parameter draft.
use super::*;

#[derive(Clone)]
pub(super) struct MassParameters {
    source: Element,
    draft: Element,
    popup_at: Pos2,
    popup_rect: Option<Rect>,
    focused: bool,
    values: [String; 2],
    edited: bool,
    valid: bool,
}
#[derive(Default)]
pub(super) struct MassPanelInput {
    pub(super) outside_confirmation: bool,
    pub(super) suppress_primary_until_release: bool,
}
impl AtelierApp {
    pub(super) fn mass_parameter_editing(&self) -> bool {
        self.mass_parameters
            .as_ref()
            .is_some_and(|s| s.edited || s.focused)
    }
    pub(super) fn cancel_mass_parameters(&mut self, ctx: &Context) {
        self.mass_parameters = None;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }
    /// Route one outside click to the active mass panel before background UI
    /// receives either half. Geometry validation/commit remains in each adapter.
    pub(super) fn mass_panel_raw_input(&mut self, raw: &mut egui::RawInput) {
        self.mass_panel_input.outside_confirmation = false;
        let rect = self
            .mass_surface_confirmation_rect()
            .or_else(|| self.mass_push_pull_confirmation_rect())
            .or_else(|| {
                self.mass_parameters
                    .as_ref()
                    .filter(|s| s.edited || s.focused)
                    .and_then(|s| s.popup_rect)
            })
            .or_else(|| self.mass_edge_confirmation_rect());
        raw.events.retain(|event| {
            let Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            } = event
            else {
                return true;
            };
            if *pressed
                && raw.focused
                && !modifiers.any()
                && rect.is_some_and(|r| !r.contains(*pos))
            {
                self.mass_panel_input.outside_confirmation = true;
                self.mass_panel_input.suppress_primary_until_release = true;
            }
            if self.mass_panel_input.suppress_primary_until_release {
                if !pressed {
                    self.mass_panel_input.suppress_primary_until_release = false;
                }
                false
            } else {
                true
            }
        });
    }
    pub(super) fn mass_parameter_draft_active(&self) -> bool {
        self.mass_surface_active()
            || self.mass_push_pull_active()
            || self
                .mass_parameters
                .as_ref()
                .is_some_and(|s| s.edited || s.draft != s.source)
    }
    fn mass_model_point_visible_with_read(
        &self,
        r: Rect,
        p: glam::DVec3,
        id: u64,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
        filter: crate::geometry::ModelViewFilter<'_>,
    ) -> bool {
        let aspect: f64 = r.aspect_ratio().into();
        let q = self.camera.matrix(aspect).project_point3(p);
        let tolerance = (self.camera.span / f64::from(r.height()) * 2.).max(1e-5);
        let mut any = false;
        // Adjacent faces meet exactly on the edge; sample a half-pixel band so
        // floating-point ray misses on that common boundary cannot pick its back face.
        for delta in [
            [0., 0.],
            [1. / f64::from(r.width()), 0.],
            [-1. / f64::from(r.width()), 0.],
            [0., 1. / f64::from(r.height())],
            [0., -1. / f64::from(r.height())],
        ] {
            if let Some(hit) = self
                .camera
                .surface_hit_in_view_cached(read, [q.x + delta[0], q.y + delta[1]], aspect, filter)
                .ok()
                .flatten()
            {
                any = true;
                if hit.element_id == id && hit.position_m.distance(p) < tolerance {
                    return true;
                }
            }
        }
        !any
    }
    pub(super) fn mass_model_point_visible(&self, r: Rect, p: glam::DVec3, id: u64) -> bool {
        let ids = self.host.document.editor.selection_ids();
        let filter = self.model_view_filter(&ids);
        self.host
            .document
            .editor
            .with_geometry_read(|read| {
                self.mass_model_point_visible_with_read(r, p, id, read, filter)
            })
            .unwrap_or(true)
    }
    pub(super) fn mass_edge_anchor(
        &self,
        r: Rect,
        id: u64,
        edge: crate::concept_mass::MassEdge,
        pos: Pos2,
    ) -> Option<glam::DVec3> {
        let e = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)?;
        let Shape::ConceptMass { spec } = &e.shape else {
            return None;
        };
        let mut candidates: Vec<(f64, glam::DVec3)> =
            crate::concept_mass::deformation::edge_segments(
                spec,
                self.host.document.editor.project.elevation(e.story),
            )
            .into_iter()
            .filter(|(candidate, _)| *candidate == edge)
            .filter_map(|(_, [a, b])| {
                let pa = self.wall_project_point(r, Point::new(a.x, a.y), a.z)?;
                let pb = self.wall_project_point(r, Point::new(b.x, b.y), b.z)?;
                let (distance, _) = crate::reshape::distance_segment(
                    Point::new(pos.x.into(), pos.y.into()),
                    Point::new(pa.x.into(), pa.y.into()),
                    Point::new(pb.x.into(), pb.y.into()),
                );
                if distance > 8. {
                    return None;
                }
                let direction = (b - a).normalize();
                let q = a + direction
                    * self
                        .mass_normal_pointer_distance(r, a, direction, pa, pos)
                        .clamp(0., a.distance(b));
                Some((distance, q))
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let ids = self.host.document.editor.selection_ids();
        let filter = self.model_view_filter(&ids);
        self.host
            .document
            .editor
            .with_geometry_read(|read| {
                candidates
                    .into_iter()
                    .find(|(_, q)| self.mass_model_point_visible_with_read(r, *q, id, read, filter))
                    .map(|(_, q)| q)
            })
            .ok()
            .flatten()
    }
    pub(super) fn selected_mass_model_hit(
        &self,
        r: Rect,
        pos: Pos2,
    ) -> Option<(u64, Option<usize>, Option<usize>, Point, f64)> {
        let ids = self.host.document.editor.selection_ids();
        if ids.is_empty() {
            return None;
        }
        let selected: std::collections::HashSet<u64> = ids.iter().copied().collect();
        let filter = self.model_view_filter(&ids);
        let mut nodes = vec![];
        let mut edges = vec![];
        for element in self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                selected.contains(&e.id)
                    && !self.host.document.editor.locked_element(e.id)
                    && filter.includes(&self.host.document.editor.project, e)
                    && self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .element_visible(e, &self.host.document.editor.project.layers)
            })
        {
            let Shape::ConceptMass { spec } = &element.shape else {
                continue;
            };
            let base = self.host.document.editor.project.elevation(element.story);
            let controls = crate::concept_mass::deformation::control_points(spec, base);
            for (index, pair) in controls.iter().enumerate() {
                for &p in pair {
                    if let Some(at) = self.wall_project_point(r, Point::new(p.x, p.y), p.z) {
                        let dist = pos.distance(at);
                        if dist <= 8. && filter.contains_anchor(Point::new(p.x, p.y), p.z) {
                            nodes.push((dist, element.id, index, p));
                        }
                    }
                }
            }
            for (edge, [a, b]) in crate::concept_mass::deformation::edge_segments(spec, base) {
                let (Some(pa), Some(pb)) = (
                    self.wall_project_point(r, Point::new(a.x, a.y), a.z),
                    self.wall_project_point(r, Point::new(b.x, b.y), b.z),
                ) else {
                    continue;
                };
                let (d, _) = crate::reshape::distance_segment(
                    Point::new(pos.x.into(), pos.y.into()),
                    Point::new(pa.x.into(), pa.y.into()),
                    Point::new(pb.x.into(), pb.y.into()),
                );
                if d > 8. {
                    continue;
                }
                let direction = (b - a).normalize();
                let q = a + direction
                    * self
                        .mass_normal_pointer_distance(r, a, direction, pa, pos)
                        .clamp(0., a.distance(b));
                if filter.contains_anchor(Point::new(q.x, q.y), q.z) {
                    edges.push((
                        d,
                        element.id,
                        crate::concept_mass::deformation::edge_id(spec, edge),
                        q,
                    ));
                }
            }
        }
        if nodes.is_empty() && edges.is_empty() {
            return None;
        }
        nodes.sort_by(|a, b| a.0.total_cmp(&b.0));
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.host
            .document
            .editor
            .with_geometry_read(|read| {
                for (_, id, index, p) in nodes {
                    if self.mass_model_point_visible_with_read(r, p, id, read, filter) {
                        return Some((id, Some(index), None, Point::new(p.x, p.y), p.z));
                    }
                }
                for (_, id, index, q) in edges {
                    if self.mass_model_point_visible_with_read(r, q, id, read, filter) {
                        return Some((id, None, Some(index), Point::new(q.x, q.y), q.z));
                    }
                }
                None
            })
            .ok()
            .flatten()
    }
    pub(super) fn start_mass_model_pet(
        &mut self,
        hit: (u64, Option<usize>, Option<usize>, Point, f64),
        at: Pos2,
        dragging: bool,
    ) {
        let (id, node, edge, q, z) = hit;
        let source = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id);
        let mass_edge = source.and_then(|e| {
            if let Shape::ConceptMass { spec } = &e.shape {
                edge.and_then(|id| crate::concept_mass::deformation::edge_from_id(spec, id))
            } else {
                None
            }
        });
        let deformed = source.is_some_and(
            |e| matches!(&e.shape,Shape::ConceptMass{spec} if spec.is_locally_edited()),
        );
        let upper = source.and_then(|e| {
            if let Shape::ConceptMass { spec } = &e.shape {
                node.map(|i| {
                    let points = crate::concept_mass::deformation::control_points(
                        spec,
                        self.host.document.editor.project.elevation(e.story),
                    );
                    (points[i][1].z - z).abs() < (points[i][0].z - z).abs()
                })
            } else {
                None
            }
        });
        let edge = mass_edge.map(|e| e.index).or(edge);
        self.start_polyline_pet(id, node, edge, at, q, false);
        if let Some(edit) = &mut self.wall_insert {
            edit.set_model_plane(z, dragging);
            edit.set_mass_deformed(deformed);
            if let Some(upper) = upper {
                edit.set_mass_local_node(upper, q, deformed);
            }
            if let Some(edge) = mass_edge {
                edit.set_mass_edge(edge, q);
                if dragging || edge.kind == crate::concept_mass::EdgeKind::Vertical {
                    edit.choose_mass_edge(super::wall_node_ui::WallPetCommand::MassEdgeHorizontal);
                }
            }
            self.host.document.editor.status = edit.command.label().into();
        }
    }
    pub(super) fn paint_mass_model_handles(&self, ui: &Ui, r: Rect) {
        let ids = self.host.document.editor.selection_ids();
        if ids.is_empty() {
            return;
        }
        let selected: std::collections::HashSet<u64> = ids.iter().copied().collect();
        let filter = self.model_view_filter(&ids);
        let clip_rect = r.expand(6.);
        let painter = ui.painter_at(r);
        for e in self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                selected.contains(&e.id)
                    && filter.includes(&self.host.document.editor.project, e)
                    && self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .element_visible(e, &self.host.document.editor.project.layers)
            })
        {
            let Shape::ConceptMass { spec } = &e.shape else {
                continue;
            };
            if spec.is_locally_edited() {
                for pair in crate::concept_mass::deformation::control_points(
                    spec,
                    self.host.document.editor.project.elevation(e.story),
                ) {
                    for q in pair {
                        if filter.contains_anchor(Point::new(q.x, q.y), q.z)
                            && let Some(at) = self.wall_project_point(r, Point::new(q.x, q.y), q.z)
                            && clip_rect.contains(at)
                        {
                            painter.rect_filled(
                                Rect::from_center_size(at, vec2(5., 5.)),
                                0.,
                                ACCENT,
                            );
                        }
                    }
                }
                continue;
            }
            let base = self.host.document.editor.project.elevation(e.story) + spec.bottom_offset;
            let clipped = filter.clip_area().is_some();
            for z in [base, base + spec.height] {
                for ring in crate::slab_geometry::rings(e) {
                    let path = crate::slab_geometry::ring_path(&ring);
                    if !clipped {
                        let projected: Option<Vec<Pos2>> = path
                            .iter()
                            .map(|pt| self.wall_project_point(r, *pt, z))
                            .collect();
                        if let Some(pts) = projected {
                            if pts.len() >= 2 && pts.iter().any(|pt| clip_rect.contains(*pt)) {
                                painter.add(egui::epaint::PathShape::closed_line(
                                    pts,
                                    Stroke::new(1.5, ACCENT),
                                ));
                            }
                        } else {
                            for i in 0..path.len() {
                                if let (Some(a), Some(b)) = (
                                    self.wall_project_point(r, path[i], z),
                                    self.wall_project_point(r, path[(i + 1) % path.len()], z),
                                ) {
                                    painter.line_segment([a, b], Stroke::new(1.5, ACCENT));
                                }
                            }
                        }
                    } else {
                        for i in 0..path.len() {
                            for [a, b] in
                                filter.reference_segments(path[i], path[(i + 1) % path.len()], z)
                            {
                                if let (Some(a), Some(b)) = (
                                    self.wall_project_point(r, a, z),
                                    self.wall_project_point(r, b, z),
                                ) {
                                    painter.line_segment([a, b], Stroke::new(1.5, ACCENT));
                                }
                            }
                        }
                    }
                    for q in ring.points {
                        if filter.contains_anchor(q, z)
                            && let Some(at) = self.wall_project_point(r, q, z)
                            && clip_rect.contains(at)
                        {
                            painter.rect_filled(
                                Rect::from_center_size(at, Vec2::splat(6.)),
                                0.,
                                ACCENT,
                            );
                        }
                    }
                }
            }
        }
    }
    pub(super) fn mass_parameters_preview(&self) -> Option<Project> {
        let state = self.mass_parameters.as_ref()?;
        if !state.valid || state.draft == state.source {
            return None;
        }
        let Shape::ConceptMass { spec } = &state.draft.shape else {
            return None;
        };
        spec.validate().ok()?;
        let mut project = self.host.document.editor.project.clone();
        let e = project.elements.iter_mut().find(|e| **e == state.source)?;
        *e = state.draft.clone();
        Some(project)
    }
    /// Returns the overlay rectangle; fields remain transient until confirmation.
    pub(super) fn mass_model_parameters(&mut self, ui: &mut Ui, r: Rect) -> Option<Rect> {
        if self.mass_surface_active() || self.mass_push_pull_active() || self.wall_insert.is_some()
        {
            return None;
        }
        let ids = self.host.document.editor.selection_ids();
        let source = (ids.len() == 1
            && self.wall_insert.is_none()
            && self.host.document.editor.tool == Tool::Select)
            .then(|| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == ids[0] && matches!(e.shape, Shape::ConceptMass { .. }))
                    .cloned()
            })
            .flatten();
        let Some(source) = source else {
            self.mass_parameters = None;
            return None;
        };
        if !self
            .model_view_filter(&ids)
            .includes(&self.host.document.editor.project, &source)
            || !self
                .host
                .document
                .editor
                .project
                .plan_options
                .element_visible(&source, &self.host.document.editor.project.layers)
        {
            self.mass_parameters = None;
            return None;
        }
        if self.host.document.editor.locked_element(source.id) || !ui.input(|i| i.focused) {
            self.mass_parameters = None;
            return None;
        }
        let pointer = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| r.contains(*p));
        let hovering_face = pointer
            .and_then(|p| self.mass_face_pick(r, p))
            .is_some_and(|(e, _, _)| e.id == source.id);
        let retained = self.mass_parameters.as_ref().filter(|s| s.source == source);
        let reaching_popup = retained.is_some_and(|s| {
            pointer.is_some_and(|p| {
                s.popup_rect.is_some_and(|rect| {
                    rect.expand(8.).contains(p)
                        || Rect::from_two_pos(s.popup_at - vec2(22., 20.), rect.center())
                            .expand(12.)
                            .contains(p)
                })
            })
        });
        let editing = retained.is_some_and(|s| s.edited || s.draft != s.source || s.focused);
        if !hovering_face && !reaching_popup && !editing {
            self.mass_parameters = None;
            return None;
        }
        let popup_at = pointer.unwrap_or(r.center()) + vec2(22., 20.);
        let mut state = self
            .mass_parameters
            .take()
            .filter(|s| s.source == source)
            .unwrap_or(MassParameters {
                source: source.clone(),
                draft: source.clone(),
                popup_at,
                popup_rect: None,
                focused: false,
                values: match &source.shape {
                    Shape::ConceptMass { spec } => [
                        spec.envelope_height().to_string(),
                        spec.envelope_bottom().to_string(),
                    ],
                    _ => unreachable!(),
                },
                edited: false,
                valid: true,
            });
        let language = self.language;
        let locked = self.host.document.editor.locked_element(source.id);
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let outside = std::mem::take(&mut self.mass_panel_input.outside_confirmation);
        let mut controls_focused = false;
        let area = Area::new(Id::new("mass_model_parameters"))
            .default_size(vec2(240., 150.))
            .order(Order::Foreground)
            .fixed_pos(state.popup_at)
            .constrain_to(r)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_width(226.);
                    ui.strong(format!(
                        "{} #{}",
                        language.translate("Concept mass"),
                        source.id
                    ));
                    ui.add_enabled_ui(!locked, |ui| {
                        let toggle = ui.add_enabled(
                            !state.edited && state.draft == state.source,
                            Button::new(language.translate("Push/Pull face")),
                        );
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(Id::new("mass_push_pull_toggle"), toggle.rect)
                        });
                        if toggle.clicked() {
                            self.mass_push_pull.enabled = !self.mass_push_pull.enabled;
                        }
                        let cut = ui.button(language.translate("Split face with line"));
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new("mass_surface_draw"), cut.rect));
                        if cut.clicked() {
                            self.start_mass_surface(source.clone(), None);
                        }
                        Grid::new("mass_model_values")
                            .num_columns(2)
                            .show(ui, |ui| {
                                for (label, text) in ["Height", "Bottom offset"]
                                    .into_iter()
                                    .zip(&mut state.values)
                                {
                                    ui.label(language.translate(label));
                                    let response = ui
                                        .horizontal(|ui| {
                                            let response = ui.add(
                                                TextEdit::singleline(text)
                                                    .id(Id::new(("mass_model_numeric", label)))
                                                    .desired_width(100.),
                                            );
                                            response.widget_info(|| {
                                                WidgetInfo::labeled(
                                                    WidgetType::TextEdit,
                                                    true,
                                                    language.translate(label),
                                                )
                                            });
                                            ui.label("m");
                                            response
                                        })
                                        .inner;
                                    state.edited |= response.changed();
                                    controls_focused |= response.has_focus()
                                        || response.is_pointer_button_down_on();
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(
                                            Id::new(("mass_model_value", label)),
                                            response.rect,
                                        )
                                    });
                                    ui.end_row();
                                }
                            });
                        let parsed: Option<Vec<f64>> = state
                            .values
                            .iter()
                            .map(|text| text.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
                            .collect();
                        let result = parsed
                            .ok_or_else(|| "Invalid edit parameters".to_owned())
                            .and_then(|values| {
                                let Shape::ConceptMass { spec } = &mut state.draft.shape else {
                                    unreachable!()
                                };
                                spec.set_envelope(values[0], values[1])
                            });
                        state.valid = result.is_ok();
                        if let Err(error) = result {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                language.translate(&error),
                            );
                        }
                        ui.label(
                            language.translate("Enter or click outside to confirm · Esc cancels"),
                        );
                    });
                    if locked {
                        ui.label(language.translate("Selection contains locked elements"));
                    }
                });
            });
        if (outside || (enter && (state.edited || state.focused || controls_focused)))
            && state.valid
            && !locked
        {
            let result = if state.draft == state.source {
                Ok(())
            } else {
                self.host
                    .document
                    .editor
                    .apply(crate::command::ModelCommand::UpdateElement {
                        element: state.draft.clone(),
                    })
                    .map(|_| ())
            };
            match result {
                Ok(_) => {
                    if state.draft != state.source {
                        self.host.document.editor.status =
                            "Properties updated · Both views synchronized".into();
                        self.draft_id = None;
                    }
                    self.cancel_mass_parameters(ui.ctx());
                    return Some(area.response.rect);
                }
                Err(error) => self.host.document.editor.status = error,
            }
        }
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("mass_model_popup"), area.response.rect));
        state.popup_rect = Some(area.response.rect);
        state.focused = controls_focused;
        self.mass_parameters = Some(state);
        Some(area.response.rect)
    }
}
