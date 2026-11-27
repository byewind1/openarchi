//! Passive 3D edge affordance. Owns hover layout only; active edits and model
//! writes use the shared pet palette and typed MassEdgeMove service.
use super::wall_node_ui::WallPetCommand as C;
use super::*;
#[derive(Clone)]
struct Hover {
    source: Element,
    path: String,
    revision: u64,
    hit: (u64, Option<usize>, Option<usize>, Point, f64),
    anchor: Pos2,
    at: Pos2,
    rect: Option<Rect>,
}
impl AtelierApp {
    /// Magnetic rigid-edge coincidence. Intent follows the active axis; screen
    /// proximity alone cannot pull an unrelated edge or change its length.
    pub(super) fn mass_edge_merge_translation(
        &self,
        r: Rect,
        id: u64,
        edge: crate::concept_mass::MassEdge,
        delta: glam::DVec3,
        vertical: bool,
        model: bool,
        held: Option<[glam::DVec3; 2]>,
    ) -> Option<(glam::DVec3, [glam::DVec3; 2])> {
        use glam::DVec3 as V;
        if !self.host.document.editor.snap || !delta.is_finite() || delta.length() < 1e-9 {
            return None;
        }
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
        let segments = crate::concept_mass::deformation::edge_segments(
            spec,
            self.host.document.editor.project.elevation(e.story),
        );
        let source: Vec<_> = segments
            .iter()
            .filter(|(k, _)| *k == edge)
            .map(|(_, v)| *v)
            .collect();
        if source.len() != 1 {
            return None;
        }
        let [a, b] = source[0];
        let screen = |p: V| {
            if model {
                self.wall_project_point(r, Point::new(p.x, p.y), p.z)
            } else {
                Some(self.screen(r, Point::new(p.x, p.y)))
            }
        };
        let mut candidates = Vec::new();
        for (other, [x, y]) in segments {
            if other == edge {
                continue;
            }
            for [x, y] in [[x, y], [y, x]] {
                let shift = x - a;
                if shift.length() < 1e-6
                    || (b + shift).distance(y) > 1e-6
                    || (vertical && shift.truncate().length() > 1e-6)
                    || (!vertical && shift.z.abs() > 1e-6)
                {
                    continue;
                }
                if delta.dot(shift) / shift.length_squared() < 0.5 {
                    continue;
                }
                let score = if !model && vertical {
                    (delta.z - shift.z).abs() as f32 * self.plan_scale as f32
                } else {
                    let (Some(pa), Some(pb), Some(px), Some(py)) =
                        (screen(a + delta), screen(b + delta), screen(x), screen(y))
                    else {
                        continue;
                    };
                    pa.distance(px).max(pb.distance(py))
                };
                let threshold = if held.is_some_and(|[p, q]| {
                    (p.distance(x) < 1e-6 && q.distance(y) < 1e-6)
                        || (p.distance(y) < 1e-6 && q.distance(x) < 1e-6)
                }) {
                    12.
                } else {
                    8.
                };
                if score > threshold
                    || (model && !self.mass_model_point_visible(r, (x + y) * 0.5, id))
                {
                    continue;
                }
                candidates.push((score, shift, [x, y]));
            }
        }
        candidates
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, d, t)| (d, t))
    }
    pub(super) fn mass_edge_hover_controls(&mut self, ui: &mut Ui, r: Rect) -> Option<Rect> {
        let id = Id::new("mass_edge_hover_state");
        let clear = |ctx: &Context| ctx.data_mut(|d| d.remove::<Hover>(id));
        if self.host.document.editor.tool != Tool::Select
            || self.navigation.mode != viewport_navigation::Mode::Edit
            || self.wall_insert.is_some()
            || self.mass_surface_active()
            || self.mass_push_pull_active()
            || self.mass_parameter_editing()
            || !ui.input(|i| i.focused)
            || ui.input(|i| {
                i.modifiers.any()
                    || i.pointer.button_down(PointerButton::Middle)
                    || i.pointer.button_down(PointerButton::Secondary)
            })
        {
            clear(ui.ctx());
            return None;
        }
        let Some(pointer) = ui.input(|i| i.pointer.hover_pos()) else {
            clear(ui.ctx());
            return None;
        };
        let retained = ui.ctx().data(|d| d.get_temp::<Hover>(id)).filter(|h| {
            h.path == self.path
                && h.revision == self.host.document.editor.revision
                && self
                    .host
                    .document
                    .editor
                    .selection_ids()
                    .contains(&h.source.id)
                && !self.host.document.editor.locked_element(h.source.id)
                && self.host.document.editor.project.elements.iter().any(|e| {
                    *e == h.source
                        && self
                            .host
                            .document
                            .editor
                            .project
                            .plan_options
                            .element_visible(e, &self.host.document.editor.project.layers)
                })
        });
        let reaching = retained.as_ref().is_some_and(|h| {
            h.rect.is_some_and(|rect| {
                rect.expand(8.).contains(pointer)
                    || Rect::from_two_pos(h.anchor, rect.max)
                        .union(rect)
                        .expand(12.)
                        .contains(pointer)
            })
        });
        let hit = if r.contains(pointer) && !reaching {
            self.selected_mass_model_hit(r, pointer)
                .filter(|(_, node, edge, _, _)| node.is_none() && edge.is_some())
        } else {
            None
        };
        let mut state = if let Some(hit) = hit {
            if let Some(h) = retained.filter(|h| h.hit.0 == hit.0 && h.hit.2 == hit.2) {
                h
            } else {
                let source = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == hit.0)?
                    .clone();
                Hover {
                    source,
                    path: self.path.clone(),
                    revision: self.host.document.editor.revision,
                    hit,
                    anchor: pointer,
                    at: pointer + vec2(22., 20.),
                    rect: None,
                }
            }
        } else if reaching {
            retained?
        } else {
            clear(ui.ctx());
            return None;
        };
        self.mass_parameters = None;
        let mut chosen = None;
        let mut copy_cut = false;
        let output = Area::new(Id::new("mass_edge_hover_panel"))
            .order(Order::Foreground)
            .default_size(vec2(206., 110.))
            .fixed_pos(state.at)
            .constrain_to(r)
            .show(ui.ctx(), |ui| {
                Frame::popup(ui.style()).inner_margin(7.).show(ui, |ui| {
                    ui.set_width(196.);
                    ui.strong(self.language.translate("Edit mass edge"));
                    for (key, command) in [
                        ("mass_edge_horizontal", C::MassEdgeHorizontal),
                        ("mass_edge_vertical", C::MassEdgeVertical),
                    ] {
                        let response = ui.button(self.language.translate(command.label()));
                        ui.ctx()
                            .data_mut(|d| d.insert_temp(Id::new(key), response.rect));
                        if response.clicked() {
                            chosen = Some(command);
                        }
                    }
                    let straight = if let Shape::ConceptMass { spec } = &state.source.shape {
                        state
                            .hit
                            .2
                            .and_then(|i| crate::concept_mass::deformation::edge_from_id(spec, i))
                            .is_some_and(|e| {
                                crate::concept_mass::deformation::edge_segments(spec, 0.)
                                    .iter()
                                    .filter(|(x, _)| *x == e)
                                    .count()
                                    == 1
                            })
                    } else {
                        false
                    };
                    let copy = ui
                        .add_enabled(
                            straight,
                            Button::new(self.language.translate("Copy edge to split face")),
                        )
                        .on_disabled_hover_text(
                            self.language.translate("Select a straight boundary edge"),
                        );
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(Id::new("mass_surface_copy"), copy.rect));
                    copy_cut = copy.clicked();
                    let vertical = if let Shape::ConceptMass { spec } = &state.source.shape {
                        state
                            .hit
                            .2
                            .and_then(|id| crate::concept_mass::deformation::edge_from_id(spec, id))
                            .is_some_and(|edge| {
                                edge.kind == crate::concept_mass::EdgeKind::Vertical
                            })
                    } else {
                        false
                    };
                    let more = ui.add_enabled(
                        !vertical,
                        egui::Button::new(self.language.translate("More edge edits…")),
                    );
                    if more.clicked() {
                        chosen = Some(C::InsertNode);
                    }
                });
            });
        state.rect = Some(output.response.rect);
        if copy_cut {
            if let Shape::ConceptMass { spec } = &state.source.shape {
                let edge = state
                    .hit
                    .2
                    .and_then(|i| crate::concept_mass::deformation::edge_from_id(spec, i));
                if edge.is_some() {
                    self.start_mass_surface(state.source.clone(), edge);
                }
            }
            clear(ui.ctx());
        } else if let Some(command) = chosen {
            self.start_mass_model_pet(state.hit, state.anchor, false);
            if let Some(edit) = &mut self.wall_insert {
                edit.choose_mass_edge(command);
            }
            self.host.document.editor.status = command.label().into();
            clear(ui.ctx());
        } else {
            ui.ctx().data_mut(|d| d.insert_temp(id, state));
        }
        Some(output.response.rect)
    }
    pub(super) fn paint_mass_edge_hover(&self, ui: &Ui, r: Rect) {
        let Some(h) = ui
            .ctx()
            .data(|d| d.get_temp::<Hover>(Id::new("mass_edge_hover_state")))
        else {
            return;
        };
        let Shape::ConceptMass { spec } = &h.source.shape else {
            return;
        };
        let Some(edge) = h
            .hit
            .2
            .and_then(|e| crate::concept_mass::deformation::edge_from_id(spec, e))
        else {
            return;
        };
        let painter = ui.painter_at(r);
        for (e, [a, b]) in crate::concept_mass::deformation::edge_segments(
            spec,
            self.host.document.editor.project.elevation(h.source.story),
        ) {
            if e == edge
                && let (Some(a), Some(b)) = (
                    self.wall_project_point(r, Point::new(a.x, a.y), a.z),
                    self.wall_project_point(r, Point::new(b.x, b.y), b.z),
                )
            {
                painter.line_segment([a, b], Stroke::new(2.5, ACCENT));
            }
        }
        if ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| p.distance(h.anchor) < 10.)
        {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
    }
}
