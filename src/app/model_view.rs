use super::*;

impl AtelierApp {
    pub(super) fn show_geometry_diagnostics(
        ui: &mut Ui,
        r: Rect,
        diagnostics: &[crate::derived_geometry::GeometryDiagnostic],
        language: UiLanguage,
    ) {
        if let Some(diagnostic) = diagnostics.first() {
            let message = language
                .translate("Geometry display errors: {count}")
                .replace("{count}", &diagnostics.len().to_string());
            let reason = language.geometry_diagnostic_message(diagnostic);
            ui.scope_builder(egui::UiBuilder::new().max_rect(r.shrink(8.)), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width((r.width() - 32.).clamp(80., 480.));
                    ui.label(egui::RichText::new(message).color(ui.visuals().error_fg_color));
                    ui.label(reason);
                });
            });
        }
    }

    pub(super) fn model_view_filter<'a>(
        &'a self,
        selected: &'a [u64],
    ) -> geometry::ModelViewFilter<'a> {
        geometry::ModelViewFilter {
            story: if self.all_stories {
                None
            } else {
                Some(self.host.document.editor.story)
            },
            selected,
            selection_only: self.show_marquee_3d
                && !selected.is_empty()
                && self.host.document.editor.marquee.is_none(),
            marquee: if self.show_marquee_3d {
                self.host.document.editor.marquee.as_ref()
            } else {
                None
            },
            outside_marquee: self.marquee_outside,
        }
    }
    pub(super) fn paint_design_intent_overlays_3d(&self, p: &Painter, r: Rect) {
        let project = &self.host.document.editor.project;
        let overlays = project.plan_options.design_intent_overlays;
        if project.plan_options.active_worksheet.is_some() || !overlays.any_enabled() {
            return;
        }
        let story = self.host.document.editor.story;
        let base_z = project.elevation(story);
        let matrix = self.camera.matrix(r.aspect_ratio().into());
        let project_pt = |x: f64, y: f64, z: f64| -> Option<Pos2> {
            let ndc = matrix.project_point3(glam::DVec3::new(x, y, z));
            (ndc.is_finite() && (-1.0..=1.0).contains(&ndc.z)).then(|| {
                pos2(
                    f64::from(r.left()) + (ndc.x + 1.0) * 0.5 * f64::from(r.width()),
                    f64::from(r.top()) + (1.0 - ndc.y) * 0.5 * f64::from(r.height()),
                )
            })
        };
        let draw_dashed = |a: Pos2, b: Pos2, stroke: Stroke, dash: f32, gap: f32| {
            let len = a.distance(b).max(1.0);
            let dir = (b - a) / len;
            let mut offset = 0.0;
            while offset < len {
                let end = (offset + dash).min(len);
                p.line_segment([a + dir * offset, a + dir * end], stroke);
                offset += dash + gap;
            }
        };
        let draw_poly = |ring: &[[f64; 2]], z: f64, stroke: Stroke, dashed: bool| {
            let n = ring.len();
            if n < 3 {
                return;
            }
            for i in 0..n {
                let a = ring[i];
                let b = ring[(i + 1) % n];
                if let (Some(sa), Some(sb)) = (project_pt(a[0], a[1], z), project_pt(b[0], b[1], z))
                {
                    if dashed {
                        draw_dashed(sa, sb, stroke, 7.0, 4.0);
                    } else {
                        p.line_segment([sa, sb], stroke);
                    }
                }
            }
        };

        if overlays.show_site_envelope {
            if let Some(sc) = &project.site_constraints {
                draw_poly(
                    &sc.plot_polygon,
                    base_z + 0.05,
                    Stroke::new(2.0, Color32::from_rgb(220, 38, 38)),
                    true,
                );
                if let Ok(env) = sc.derive_buildable_envelope() {
                    draw_poly(
                        &env.buildable_footprint,
                        base_z + 0.08,
                        Stroke::new(1.8, Color32::from_rgb(2, 132, 199)),
                        true,
                    );
                }
            } else if let Some(boundary) = &project.site.boundary {
                draw_poly(
                    &boundary.imported_outline_m,
                    base_z + 0.05,
                    Stroke::new(2.0, Color32::from_rgb(220, 38, 38)),
                    true,
                );
            }
        }

        if overlays.show_human_locks {
            let lock_stroke = Stroke::new(2.0, Color32::from_rgb(200, 30, 30));
            for lock in &project.design_locks.locks {
                if lock.owner != openarchi_core::governance::LockOwner::Human {
                    continue;
                }
                if let openarchi_core::governance::LockTarget::Region {
                    story: lock_story,
                    polygon,
                } = &lock.target
                {
                    if lock_story.is_some_and(|s| s != story) || polygon.len() < 3 {
                        continue;
                    }
                    draw_poly(polygon, base_z + 0.1, lock_stroke, true);
                    for corner in polygon {
                        if let (Some(lo), Some(hi)) = (
                            project_pt(corner[0], corner[1], base_z + 0.1),
                            project_pt(corner[0], corner[1], base_z + 2.8),
                        ) {
                            p.line_segment([lo, hi], Stroke::new(1.1, lock_stroke.color));
                        }
                    }
                }
            }
        }

        if overlays.show_flow_and_adjacency && !project.program_graph.relations.is_empty() {
            let zone_center = |token: &str| -> Option<[f64; 2]> {
                if token == "site_entry" {
                    if let Some(sc) = &project.site_constraints
                        && sc.plot_polygon.len() >= 2
                    {
                        let a = sc.plot_polygon[0];
                        let b = sc.plot_polygon[1];
                        return Some([0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])]);
                    }
                    return None;
                }
                for el in &project.elements {
                    if el.story != story {
                        continue;
                    }
                    let Shape::Zone { spec } = &el.shape else {
                        continue;
                    };
                    if spec.outline.is_empty() {
                        continue;
                    }
                    let stripped = el
                        .semantic_key
                        .as_deref()
                        .and_then(|s| s.strip_prefix("zone:").or_else(|| s.strip_prefix("zone.")));
                    if el.semantic_key.as_deref() == Some(token)
                        || stripped == Some(token)
                        || el.name == token
                        || format!("zone:{}", el.id) == token
                    {
                        let (sx, sy) = spec
                            .outline
                            .iter()
                            .fold((0.0, 0.0), |acc, pt| (acc.0 + pt.x, acc.1 + pt.y));
                        let n = spec.outline.len() as f64;
                        return Some([sx / n, sy / n]);
                    }
                }
                None
            };
            let z_link = base_z + 1.2;
            for rel in &project.program_graph.relations {
                let (Some(a), Some(b)) = (zone_center(&rel.from), zone_center(&rel.to)) else {
                    continue;
                };
                let (Some(sa), Some(sb)) = (
                    project_pt(a[0], a[1], z_link),
                    project_pt(b[0], b[1], z_link),
                ) else {
                    continue;
                };
                match rel.kind {
                    crate::program::RelationKind::Flow => {
                        let color = Color32::from_rgb(37, 99, 235);
                        p.line_segment([sa, sb], Stroke::new(2.2, color));
                        let delta = sb - sa;
                        let len = delta.length().max(1.0);
                        let dir = delta / len;
                        let perp = vec2(-dir.y, dir.x);
                        let tip = sa + delta * 0.68;
                        p.add(egui::Shape::convex_polygon(
                            vec![
                                tip,
                                tip - dir * 10.0 + perp * 5.0,
                                tip - dir * 10.0 - perp * 5.0,
                            ],
                            color,
                            Stroke::NONE,
                        ));
                    }
                    crate::program::RelationKind::Adjacent => {
                        p.line_segment([sa, sb], Stroke::new(2.0, Color32::from_rgb(5, 150, 105)));
                    }
                    crate::program::RelationKind::Separated => {
                        draw_dashed(
                            sa,
                            sb,
                            Stroke::new(1.8, Color32::from_rgb(217, 119, 6)),
                            6.0,
                            4.0,
                        );
                    }
                }
            }
        }

        if overlays.show_daylight_depth {
            let mut daylight_pts: Vec<[f64; 2]> = Vec::new();
            for el in &project.elements {
                match &el.shape {
                    Shape::Opening {
                        host_wall,
                        kind:
                            openarchi_core::model::OpeningKind::Window
                            | openarchi_core::model::OpeningKind::Void,
                        offset,
                        ..
                    } if el.story == story => {
                        if let Some(host) = project.elements.iter().find(|e| e.id == *host_wall)
                            && let Shape::Wall { start, end, .. } = host.shape
                        {
                            let len = start.distance(end);
                            if len > 1e-6 {
                                let t = offset / len;
                                daylight_pts.push([
                                    start.x + (end.x - start.x) * t,
                                    start.y + (end.y - start.y) * t,
                                ]);
                            }
                        }
                    }
                    Shape::CurtainWall { spec } if el.story == story => {
                        daylight_pts.push([
                            0.5 * (spec.start.x + spec.end.x),
                            0.5 * (spec.start.y + spec.end.y),
                        ]);
                    }
                    Shape::Skylight { spec } if el.story == story || el.story == story + 1 => {
                        daylight_pts.push([spec.center.x, spec.center.y]);
                    }
                    _ => {}
                }
            }
            for el in &project.elements {
                if el.story != story {
                    continue;
                }
                let Shape::Zone { spec } = &el.shape else {
                    continue;
                };
                if spec.outline.len() < 3 {
                    continue;
                }
                let max_depth = (2.5 * spec.height).max(7.5);
                let ring: Vec<[f64; 2]> = spec.outline.iter().map(|pt| [pt.x, pt.y]).collect();
                let furthest = spec
                    .outline
                    .iter()
                    .map(|v| {
                        daylight_pts
                            .iter()
                            .map(|s| (v.x - s[0]).hypot(v.y - s[1]))
                            .fold(f64::INFINITY, f64::min)
                    })
                    .fold(0.0_f64, f64::max);
                let is_warn = daylight_pts.is_empty() || furthest > max_depth + 1e-3;
                let color = if is_warn {
                    Color32::from_rgb(234, 88, 12)
                } else {
                    Color32::from_rgb(245, 158, 11)
                };
                draw_poly(&ring, base_z + 0.12, Stroke::new(1.8, color), is_warn);
            }
            for s in &daylight_pts {
                if let Some(sp) = project_pt(s[0], s[1], base_z + 1.4) {
                    p.circle_filled(sp, 3.5, Color32::from_rgb(245, 158, 11));
                }
            }
        }

        if overlays.show_structural_skeleton {
            let mut sorted_stories = project.stories.clone();
            sorted_stories.sort_by(|a, b| a.elevation.total_cmp(&b.elevation));
            let lower_story = sorted_stories
                .windows(2)
                .find(|w| w[1].id == story)
                .map(|w| w[0].id);
            let max_span_m = project
                .program_graph
                .structural_intent
                .as_ref()
                .and_then(|s| s.max_span_m)
                .unwrap_or(9.0);
            let indigo = Color32::from_rgb(67, 56, 202);
            let alert = Color32::from_rgb(220, 38, 38);
            let supported_below = |center: Point| -> bool {
                let Some(lid) = lower_story else {
                    return true;
                };
                project.elements.iter().any(|e| {
                    if e.story != lid || e.worksheet.is_some() || e.scope.as_deref() == Some("site")
                    {
                        return false;
                    }
                    match &e.shape {
                        Shape::Column { center: lc, .. } => center.distance(*lc) <= 0.35,
                        Shape::Wall {
                            start,
                            end,
                            thickness,
                            ..
                        } if e.material == openarchi_core::model::Material::Concrete
                            || *thickness >= 0.18
                            || e.scope.as_deref() == Some("structure") =>
                        {
                            let vx = end.x - start.x;
                            let vy = end.y - start.y;
                            let len2 = vx * vx + vy * vy;
                            let t = if len2 <= 1e-12 {
                                0.0
                            } else {
                                (((center.x - start.x) * vx + (center.y - start.y) * vy) / len2)
                                    .clamp(0.0, 1.0)
                            };
                            (center.x - (start.x + t * vx)).hypot(center.y - (start.y + t * vy))
                                <= 0.35
                        }
                        _ => false,
                    }
                })
            };
            for el in &project.elements {
                if el.story != story || el.worksheet.is_some() {
                    continue;
                }
                match &el.shape {
                    Shape::Drafting { spec } => {
                        if let openarchi_core::drafting::DraftingGeometry::GridElement {
                            spec: gspec,
                        } = &spec.geometry
                            && let (Some(sa), Some(sb)) = (
                                project_pt(gspec.start.x, gspec.start.y, base_z + 0.04),
                                project_pt(gspec.end.x, gspec.end.y, base_z + 0.04),
                            )
                        {
                            draw_dashed(
                                sa,
                                sb,
                                Stroke::new(1.0, Color32::from_rgb(99, 102, 241)),
                                7.0,
                                4.0,
                            );
                        }
                    }
                    Shape::Beam {
                        start,
                        end,
                        top_offset,
                        ..
                    } => {
                        let span = start.distance(*end);
                        let color = if span > max_span_m + 1e-3 {
                            alert
                        } else {
                            indigo
                        };
                        let z = base_z + 3.0 + top_offset;
                        if let (Some(sa), Some(sb)) =
                            (project_pt(start.x, start.y, z), project_pt(end.x, end.y, z))
                        {
                            p.line_segment([sa, sb], Stroke::new(2.2, color));
                        }
                    }
                    Shape::Column {
                        center,
                        height,
                        bottom_offset,
                        ..
                    } => {
                        let color = if supported_below(*center) {
                            indigo
                        } else {
                            alert
                        };
                        if let (Some(lo), Some(hi)) = (
                            project_pt(center.x, center.y, base_z + bottom_offset),
                            project_pt(center.x, center.y, base_z + bottom_offset + height),
                        ) {
                            p.line_segment([lo, hi], Stroke::new(2.2, color));
                            p.circle_filled(lo, 3.0, color);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Single guard for snapshot reuse and static-buffer reuse: a preview
    /// project or a live in-place drag/draft changes the rendered Project
    /// without advancing the editor revision.
    fn authoritative_geometry_unchanged(&self, preview_active: bool) -> bool {
        !preview_active
            && self.drag.is_none()
            && self
                .wall_edit
                .as_ref()
                .is_none_or(|edit| edit.drag.is_none())
            && self.guide_ui.drag.is_none()
            && self.guide_ui.erase_before.is_none()
    }
    pub(super) fn model_view(&mut self, ui: &mut Ui) {
        let r = ui.available_rect_before_wrap();
        let camera_before_interaction = self.camera.clone();
        // Per-frame transfer cursor feedback; re-set below when active. The
        // bitmap cursor is sticky in egui output, so clear it every frame.
        self.transfer_hover = None;
        self.transfer_cursor = None;
        // Hover is owned by this frame, including frames where selection,
        // measurement or another control skips the push/pull input adapter.
        self.clear_mass_push_pull_hover();
        let response = ui.allocate_rect(r, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, "3D model canvas"));
        let cutaway_busy = self.measured_cutaway_input(ui, r, &response, true);
        let selection_owner = Id::new("model_canvas_selection");
        let measuring = self.measurement_scope(crate::measurement::MeasurementSpace::Model);
        let mass_controls = if cutaway_busy || measuring || self.reshape_session.is_some() {
            None
        } else {
            self.gsm_model_parameters(ui, r)
                .or_else(|| self.mass_edge_hover_controls(ui, r))
                .or_else(|| self.mass_model_parameters(ui, r))
        };
        let over_mass_controls = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| mass_controls.is_some_and(|r| r.contains(p)));
        let strict_selection = self.canvas_pick_strict(ui, selection_owner)
            || self.canvas_keyboard_blocked(ui)
            || self.reshape_session.is_some();
        let surface_busy =
            !cutaway_busy && !self.gsm_placing() && self.mass_surface_input(ui, r, &response);
        let mass_push_pull_busy = if self.gsm_placing()
            || cutaway_busy
            || surface_busy
            || measuring
            || (strict_selection && !self.mass_push_pull_active())
        {
            false
        } else {
            self.mass_push_pull_input(ui, r, &response, over_mass_controls)
        };
        let navigating = cutaway_busy
            || (!surface_busy
                && !mass_push_pull_busy
                && !over_mass_controls
                && self.navigation_canvas(ui, r, &response, viewport_navigation::Pane::Model));
        let gsm_busy = !navigating
            && !measuring
            && self.gsm_model_input(ui, r, &response, !over_mass_controls && !strict_selection);
        let mut candidate_paths = Vec::new();
        let (
            pointer_drag_active,
            placing_3d_marquee,
            hovered_model_hit,
            shift_middle_orbit,
            model_pan,
            orbiting,
        ) = if navigating {
            (false, false, None, false, false, false)
        } else if gsm_busy {
            (false, false, None, false, false, false)
        } else if measuring {
            self.measurement_model_input(ui, r, &response);
            (false, false, None, false, false, false)
        } else {
            let opening_edit_active = if strict_selection && self.opening_resize.is_none() {
                false
            } else {
                self.opening_model_input(ui, r, &response)
            };
            let pointer_drag_active = self.pointer_drag.is_some()
                || opening_edit_active
                || mass_push_pull_busy
                || surface_busy
                || self.reshape_session.is_some();
            if !over_mass_controls
                && self.wall_insert.is_none()
                && !pointer_drag_active
                && self.host.document.editor.tool == Tool::Select
                && !ui.input(|i| i.modifiers.shift)
                && !self.canvas_pick_strict(ui, selection_owner)
                && !self.trim_modifier_active(ui.ctx())
                && response.drag_started_by(PointerButton::Primary)
                && let Some(pos) = ui.input(|i| i.pointer.press_origin())
                && (!ui.input(|i| i.modifiers.alt)
                    || self.selected_object_model_hit(r, pos).is_some())
            {
                if ui.input(|i| i.modifiers.alt) {
                    if let Some((id, point, z)) = self.selected_object_model_hit(r, pos) {
                        self.start_object_pet(id, point, pos, Some(z), true);
                    }
                } else if let Some(hit) = self.selected_mass_model_hit(r, pos) {
                    self.start_mass_model_pet(hit, pos, true);
                } else if let Some((id, point, z)) = self.selected_object_model_hit(r, pos) {
                    self.start_object_pet(id, point, pos, Some(z), true);
                } else if let Some((origin, ids, z)) = self.selected_wall_junction_model(r, pos) {
                    self.start_wall_junction(origin, ids, pos, Some(z), true);
                } else if let Some((id, None, point, z)) = self.selected_wall_model_edge(r, pos) {
                    self.open_wall_edit(id, None, pos);
                    self.set_wall_edit_hit(point, Some(z));
                    self.start_wall_insert();
                    if let Some(edit) = &mut self.wall_insert {
                        edit.canvas_drag = true;
                    }
                }
            }
            let wall_insert_active = self.wall_insert.is_some();
            let over_wall_palette = ui.input(|i| i.pointer.hover_pos()).is_some_and(|pos| {
                self.wall_edit_palette_rect
                    .is_some_and(|rect| rect.contains(pos))
            });
            let placing_3d_marquee = self.host.document.editor.tool == Tool::Marquee;
            let base_z = self
                .host
                .document
                .editor
                .project
                .elevation(self.host.document.editor.story);
            let hovered_model_hit = response.interact_pointer_pos().and_then(|pos| {
                self.host
                    .document
                    .editor
                    .pick_model(
                        &self.camera,
                        [
                            ((pos.x - r.left()) / r.width() * 2. - 1.).into(),
                            f64::from(1. - (pos.y - r.top()) / r.height() * 2.),
                        ],
                        r.aspect_ratio().into(),
                        self.model_view_filter(&self.host.document.editor.selection_ids()),
                    )
                    .unwrap_or_else(|diagnostic| {
                        self.host.document.editor.status =
                            crate::geometry_validation::compatibility_message(&diagnostic);
                        None
                    })
            });
            if placing_3d_marquee
                && self.marquee_geometry == MarqueeGeometry::Rectangle
                && (!pointer_drag_active && response.drag_started_by(PointerButton::Primary))
                && let Some(pos) = ui.input(|i| i.pointer.press_origin())
            {
                self.marquee_3d_preview = Some((pos, pos));
            }
            if placing_3d_marquee
                && self.marquee_geometry == MarqueeGeometry::Rectangle
                && (!pointer_drag_active && response.dragged_by(PointerButton::Primary))
                && let (Some((start, _)), Some(pos)) =
                    (self.marquee_3d_preview, response.interact_pointer_pos())
            {
                self.marquee_3d_preview = Some((start, pos));
            }
            if placing_3d_marquee
                && self.marquee_geometry == MarqueeGeometry::Rectangle
                && (!pointer_drag_active && response.drag_stopped())
                && let Some((a, b)) = self.marquee_3d_preview.take()
                && a.distance(b) > 5.
            {
                let points: Option<Vec<Point>> = [
                    pos2(a.x, a.y),
                    pos2(b.x, a.y),
                    pos2(b.x, b.y),
                    pos2(a.x, b.y),
                ]
                .into_iter()
                .map(|pos| Self::screen_to_ground(&self.camera, r, pos, base_z))
                .collect();
                if let Some(points) = points {
                    self.place_3d_marquee(points, base_z);
                } else {
                    self.host.document.editor.status =
                        "Marquee base must be below the perspective horizon".into();
                }
            }
            if placing_3d_marquee && self.marquee_geometry != MarqueeGeometry::Rectangle {
                self.marquee_3d_cursor = ui
                    .input(|i| i.pointer.hover_pos())
                    .filter(|pos| r.contains(*pos));
            }
            if placing_3d_marquee
                && self.marquee_geometry != MarqueeGeometry::Rectangle
                && (!pointer_drag_active && response.clicked_by(PointerButton::Primary))
                && let Some(pos) = response.interact_pointer_pos()
            {
                if let Some(point) = Self::screen_to_ground(&self.camera, r, pos, base_z) {
                    self.marquee_points.push(point);
                    self.marquee_3d_points.push(pos);
                    match self.marquee_geometry {
                        MarqueeGeometry::Polygon => {}
                        MarqueeGeometry::RotatedRectangle if self.marquee_points.len() == 3 => {
                            let vertices = geometry::rotated_rectangle_polygon(
                                self.marquee_points[0],
                                self.marquee_points[1],
                                self.marquee_points[2],
                            );
                            if let Some(vertices) = vertices {
                                self.place_3d_marquee(vertices, base_z);
                            } else {
                                self.marquee_points.clear();
                                self.marquee_3d_points.clear();
                                self.host.document.editor.status =
                                    "Rotated rectangle needs non-zero sides".into();
                            }
                        }
                        _ => {}
                    }
                } else {
                    self.host.document.editor.status =
                        "Marquee base must be below the perspective horizon".into();
                }
            }
            if placing_3d_marquee
                && self.marquee_geometry == MarqueeGeometry::Polygon
                && (!pointer_drag_active && response.clicked_by(PointerButton::Secondary))
            {
                if self.marquee_points.len() >= 3 {
                    self.place_3d_marquee(self.marquee_points.clone(), base_z);
                } else {
                    self.marquee_points.clear();
                    self.marquee_3d_points.clear();
                    self.marquee_3d_cursor = None;
                    self.host.document.editor.status =
                        "3D Marquee polygon needs at least three points".into();
                }
            }
            let middle_dragging = ui.input(|i| {
                i.pointer.button_down(PointerButton::Middle)
                    && i.pointer.delta().length_sq() > 0.
                    && i.pointer.hover_pos().is_some_and(|pos| r.contains(pos))
            });
            let shift_middle_orbit = ui.input(|i| {
                i.modifiers.shift
                    && i.pointer.button_down(PointerButton::Middle)
                    && i.pointer.press_origin().is_some_and(|pos| r.contains(pos))
                    && i.pointer.hover_pos().is_some_and(|pos| r.contains(pos))
            });
            let orbiting = shift_middle_orbit && !opening_edit_active;
            let box_allowed = !self.canvas_keyboard_blocked(ui)
                && !self.host.document.editor.model_input_active()
                && !over_mass_controls
                && !wall_insert_active
                && !over_wall_palette
                && !pointer_drag_active
                && !placing_3d_marquee
                && !orbiting
                && !self.pick_armed
                && !self.inject_armed
                && !ui.input(|i| i.modifiers.alt);

            let selection_owner = Id::new("model_canvas_selection");
            if let Some(b) = self.selection_drag(ui, r, &response, selection_owner, box_allowed) {
                let ndc = |p: Pos2| {
                    Point::new(
                        f64::from((p.x - r.left()) / r.width() * 2. - 1.),
                        f64::from(1. - (p.y - r.top()) / r.height() * 2.),
                    )
                };
                let selected = self.host.document.editor.selection_ids();
                match self.host.document.editor.model_box_selection(
                    &self.camera,
                    r.aspect_ratio().into(),
                    ndc(b.start),
                    ndc(b.end),
                    b.end.x >= b.start.x,
                    self.model_view_filter(&selected),
                ) {
                    Ok(ids) => {
                        let visible = self
                            .host
                            .document
                            .editor
                            .model_selection_paths(
                                &self.camera,
                                r.aspect_ratio().into(),
                                self.model_view_filter(&selected),
                            )
                            .unwrap_or_default();
                        let scope = self.canvas_selection_scope(
                            &visible.iter().map(|p| p.id).collect::<Vec<_>>(),
                        );
                        self.apply_scoped_canvas_selection(
                            ids,
                            ui.input(|i| i.modifiers.shift),
                            &scope,
                        );
                    }
                    Err(d) => {
                        self.host.document.editor.status =
                            crate::geometry_validation::compatibility_message(&d)
                    }
                }
            }
            if orbiting {
                let d = ui.input(|i| i.pointer.delta());
                self.camera.orbit_pixels(d.x.into(), d.y.into());
            }
            let model_pan = !opening_edit_active
                && (response.dragged_by(PointerButton::Secondary)
                    || (middle_dragging && !ui.input(|i| i.modifiers.shift)));
            if model_pan {
                let delta = ui.input(|i| i.pointer.delta());
                self.camera.pan_pixels(
                    delta.x.into(),
                    delta.y.into(),
                    r.width().into(),
                    r.height().into(),
                );
            }
            if response.hovered() && !opening_edit_active {
                let scroll = self.canvas_scroll_delta(ui);
                self.camera.zoom_scroll(scroll.into());
            }
            // Parameter transfer cursor in 3D: armed one-shot modes, or holding
            // Option (+Cmd to inject) over the canvas, show the eyedropper or
            // syringe primed over the element the click would act on. The glyph
            // is painted after the model render; the OS cursor is hidden.
            let transfer_mode = if self.pick_armed {
                Some(crate::transfer_cursor::TransferCursor::PickUp)
            } else if self.inject_armed {
                Some(crate::transfer_cursor::TransferCursor::Inject)
            } else if response.hovered() && ui.input(|i| i.modifiers.alt) {
                Some(if ui.input(|i| i.modifiers.command) {
                    crate::transfer_cursor::TransferCursor::Inject
                } else {
                    crate::transfer_cursor::TransferCursor::PickUp
                })
            } else {
                None
            };
            let transfer_cursor_active = !over_mass_controls
                && !wall_insert_active
                && !over_wall_palette
                && !orbiting
                && !pointer_drag_active
                && transfer_mode.is_some()
                && !model_pan
                && !middle_dragging
                && response.hovered();
            if let Some(kind) = transfer_mode.filter(|_| transfer_cursor_active) {
                let primed = self.transfer_hover_state(kind, hovered_model_hit);
                if let Some(pos) = ui
                    .input(|i| i.pointer.hover_pos())
                    .filter(|pos| r.contains(*pos))
                {
                    self.transfer_cursor = Some((kind, primed, pos));
                }
                ui.ctx().set_cursor_icon(CursorIcon::None);
            }
            let selected = self.host.document.editor.selection_ids();
            let candidate_enabled = !over_mass_controls
                && !wall_insert_active
                && !over_wall_palette
                && !pointer_drag_active
                && !orbiting
                && !model_pan
                && !placing_3d_marquee
                && !transfer_cursor_active
                && !self.trim_modifier_active(ui.ctx());
            if candidate_enabled && (response.hovered() || response.is_pointer_button_down_on()) {
                candidate_paths = self
                    .host
                    .document
                    .editor
                    .model_selection_paths(
                        &self.camera,
                        r.aspect_ratio().into(),
                        self.model_view_filter(&selected),
                    )
                    .unwrap_or_default();
                for path in &mut candidate_paths {
                    for q in &mut path.points {
                        q.x = f64::from(r.left()) + (q.x + 1.) * 0.5 * f64::from(r.width());
                        q.y = f64::from(r.top()) + (1. - q.y) * 0.5 * f64::from(r.height());
                    }
                }
            }
            let candidate_scope = self
                .canvas_selection_scope(&candidate_paths.iter().map(|p| p.id).collect::<Vec<_>>());
            let hits = if candidate_enabled && self.canvas_selection_context(ui) {
                ui.input(|i| i.pointer.hover_pos())
                    .filter(|p| r.contains(*p))
                    .and_then(|pos| {
                        self.host
                            .document
                            .editor
                            .model_pick_candidates(
                                &self.camera,
                                [
                                    f64::from((pos.x - r.left()) / r.width() * 2. - 1.),
                                    f64::from(1. - (pos.y - r.top()) / r.height() * 2.),
                                ],
                                r.aspect_ratio().into(),
                                self.model_view_filter(&selected),
                                self.canvas_surface_selection(ui),
                                12. / f64::from(r.width().min(r.height()).max(1.)),
                            )
                            .ok()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let selection_consumed = self.canvas_candidate_input(
                ui,
                r,
                &response,
                selection_owner,
                hits,
                &candidate_scope,
                candidate_enabled,
            );
            if (!over_mass_controls
                && !wall_insert_active
                && !over_wall_palette
                && !pointer_drag_active
                && response.clicked_by(PointerButton::Primary))
                && !selection_consumed
                && (transfer_cursor_active || self.canvas_selection_context(ui))
                && !self.canvas_keyboard_blocked(ui)
                && self.host.document.editor.tool != Tool::Marquee
                && let Some(pos) = response.interact_pointer_pos()
            {
                let hit = self
                    .host
                    .document
                    .editor
                    .pick_model(
                        &self.camera,
                        [
                            ((pos.x - r.left()) / r.width() * 2. - 1.).into(),
                            f64::from(1. - (pos.y - r.top()) / r.height() * 2.),
                        ],
                        r.aspect_ratio().into(),
                        self.model_view_filter(&self.host.document.editor.selection_ids()),
                    )
                    .unwrap_or_else(|diagnostic| {
                        self.host.document.editor.status =
                            crate::geometry_validation::compatibility_message(&diagnostic);
                        None
                    });
                // Parameter transfer works in any view: Option picks up,
                // Option+Cmd injects, armed one-shot modes consume the click.
                let alt_click = ui.input(|i| i.modifiers.alt);
                if alt_click || self.pick_armed || self.inject_armed {
                    let inject = if alt_click {
                        ui.input(|i| i.modifiers.command)
                    } else {
                        self.inject_armed
                    };
                    self.pick_armed = false;
                    self.inject_armed = false;
                    self.execute_transfer(inject, hit);
                } else if self.host.document.editor.tool == Tool::Select
                    && !ui.input(|i| i.modifiers.shift)
                    && let Some(hit) = self.selected_mass_model_hit(r, pos)
                {
                    self.start_mass_model_pet(hit, pos, false);
                } else if self.host.document.editor.tool == Tool::Select
                    && !ui.input(|i| i.modifiers.shift)
                    && let Some((id, point, z)) = self.selected_object_model_hit(r, pos)
                {
                    self.start_object_pet(id, point, pos, Some(z), false);
                } else if self.host.document.editor.tool == Tool::Select
                    && !ui.input(|i| i.modifiers.shift)
                    && let Some((origin, ids, z)) = self.selected_wall_junction_model(r, pos)
                {
                    self.start_wall_junction(origin, ids, pos, Some(z), false);
                } else if self.host.document.editor.tool == Tool::Select
                    && !ui.input(|i| i.modifiers.shift)
                    && let Some((id, None, point, z)) = self.selected_wall_model_edge(r, pos)
                {
                    self.open_wall_edit(id, None, pos);
                    self.set_wall_edit_hit(point, Some(z));
                    self.start_wall_insert();
                } else {
                    self.wall_edit = None;
                    self.wall_edit_palette_rect = None;
                    self.commit_canvas_candidate(ui, selection_owner, &candidate_scope);
                }
            }
            (
                pointer_drag_active,
                placing_3d_marquee,
                hovered_model_hit,
                shift_middle_orbit,
                model_pan,
                orbiting,
            )
        };
        let opening_preview = self
            .mass_surface_preview()
            .or_else(|| self.opening_preview_project())
            .or_else(|| self.mass_edge_preview())
            .or_else(|| self.mass_push_pull_preview())
            .or_else(|| self.mass_parameters_preview());
        let script_candidate = self.script_preview_id.as_ref().and_then(|id| {
            self.host
                .operations
                .borrow()
                .script_preview(&self.host.document.editor, id)
        });
        let model_hover = self
            .transfer_hover
            .or_else(|| self.canvas_hover_id(selection_owner));
        let cutaway_preview = self.cutaway_preview().cloned();
        let gsm_preview = self.gsm_parameters_preview();
        let camera_interacting = self.camera.yaw != camera_before_interaction.yaw
            || self.camera.pitch != camera_before_interaction.pitch
            || self.camera.span != camera_before_interaction.span
            || self.camera.target != camera_before_interaction.target;
        let preview_active =
            opening_preview.is_some() || gsm_preview.is_some() || script_candidate.is_some();
        let reuse_geometry = self.authoritative_geometry_unchanged(preview_active);
        if let Some(renderer) = &mut self.renderer {
            let scale = ui.ctx().pixels_per_point();
            let selected = self.host.document.editor.selection_ids();
            let selection_only = self.show_marquee_3d
                && !selected.is_empty()
                && self.host.document.editor.marquee.is_none();
            if let Some(project) = opening_preview
                .as_ref()
                .or_else(|| gsm_preview.as_deref())
                .or_else(|| script_candidate.as_ref().map(|c| c.project()))
            {
                let result =
                    self.host
                        .document
                        .editor
                        .with_preview_geometry_read(project, |read| {
                            renderer.render_cached_with_cutaway_interactive(
                                project,
                                &selected,
                                model_hover,
                                &self.camera,
                                [(r.width() * scale) as u32, (r.height() * scale) as u32],
                                if self.all_stories {
                                    None
                                } else {
                                    Some(self.host.document.editor.story)
                                },
                                if self.show_marquee_3d && !selection_only {
                                    self.host.document.editor.marquee.as_ref()
                                } else {
                                    None
                                },
                                self.marquee_outside,
                                selection_only,
                                read,
                                cutaway_preview.as_ref(),
                                camera_interacting,
                            )
                        });
                if let Err(diagnostic) = result {
                    renderer.render_with_cutaway(
                        project,
                        &selected,
                        model_hover,
                        &self.camera,
                        [(r.width() * scale) as u32, (r.height() * scale) as u32],
                        if self.all_stories {
                            None
                        } else {
                            Some(self.host.document.editor.story)
                        },
                        if self.show_marquee_3d && !selection_only {
                            self.host.document.editor.marquee.as_ref()
                        } else {
                            None
                        },
                        self.marquee_outside,
                        selection_only,
                        cutaway_preview.as_ref(),
                    );
                    renderer.diagnostics.insert(0, diagnostic);
                }
            } else {
                let mut render = |read: &mut crate::derivation_cache::GeometryRead<'_>| {
                    renderer.render_cached_with_cutaway_interactive(
                        &self.host.document.editor.project,
                        &selected,
                        model_hover,
                        &self.camera,
                        [(r.width() * scale) as u32, (r.height() * scale) as u32],
                        if self.all_stories {
                            None
                        } else {
                            Some(self.host.document.editor.story)
                        },
                        if self.show_marquee_3d && !selection_only {
                            self.host.document.editor.marquee.as_ref()
                        } else {
                            None
                        },
                        self.marquee_outside,
                        selection_only,
                        read,
                        cutaway_preview.as_ref(),
                        camera_interacting,
                    );
                };
                let result = if reuse_geometry {
                    self.host
                        .document
                        .editor
                        .with_unchanged_geometry_read(&mut render)
                } else {
                    self.host.document.editor.with_geometry_read(&mut render)
                };
                if let Err(diagnostic) = result {
                    renderer.render_with_cutaway(
                        &self.host.document.editor.project,
                        &selected,
                        model_hover,
                        &self.camera,
                        [(r.width() * scale) as u32, (r.height() * scale) as u32],
                        if self.all_stories {
                            None
                        } else {
                            Some(self.host.document.editor.story)
                        },
                        if self.show_marquee_3d && !selection_only {
                            self.host.document.editor.marquee.as_ref()
                        } else {
                            None
                        },
                        self.marquee_outside,
                        selection_only,
                        cutaway_preview.as_ref(),
                    );
                    renderer.diagnostics.insert(0, diagnostic);
                }
            }
            if let Some(delay) = renderer.interaction_refine_delay() {
                ui.ctx().request_repaint_after(delay);
            }
            ui.painter().image(
                renderer.texture,
                r,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            Self::show_geometry_diagnostics(ui, r, &renderer.diagnostics, self.language);
        } else {
            ui.painter().rect_filled(r, 0., LINE);
        }
        let p = ui.painter_at(r);
        self.gsm_paint_model_preview(&p, r);
        if !cutaway_busy {
            self.canvas_context_menu(ui, &response, &candidate_paths, true);
        }
        self.paint_canvas_candidate(ui, r, selection_owner, &candidate_paths);
        self.paint_opening_handles(ui, r);
        self.paint_mass_model_handles(ui, r);
        let selected = self.host.document.editor.selection_ids();
        let filter = self.model_view_filter(&selected);
        for wall in self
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
            if matches!(wall.shape, Shape::Wall { .. }) {
                let Some((_, top)) =
                    crate::wall_solid::vertical_range(&self.host.document.editor.project, wall)
                else {
                    continue;
                };
                let path = crate::wall_geometry::reference_path(wall);
                if filter.clip_area().is_none() {
                    let points = path
                        .into_iter()
                        .filter_map(|point| self.wall_project_point(r, point, top))
                        .collect();
                    Self::paint_selected_wall_path(&p, points);
                } else {
                    for pair in path.windows(2) {
                        for [a, b] in filter.reference_segments(pair[0], pair[1], top) {
                            if let (Some(a), Some(b)) = (
                                self.wall_project_point(r, a, top),
                                self.wall_project_point(r, b, top),
                            ) {
                                p.line_segment(
                                    [a, b],
                                    Stroke::new(WALL_REFERENCE_LINE_WIDTH, WALL_REFERENCE_LINE),
                                );
                            }
                        }
                    }
                    for point in path.first().into_iter().chain(path.last()) {
                        if filter.contains_anchor(*point, top)
                            && let Some(handle) = self.wall_project_point(r, *point, top)
                        {
                            p.rect_filled(
                                Rect::from_center_size(
                                    handle,
                                    Vec2::splat(WALL_REFERENCE_HANDLE_SIZE),
                                ),
                                0.,
                                Color32::BLACK,
                            );
                        }
                    }
                }
            }
        }
        // The transfer tool glyph is the pointer while the mode is active.
        if let Some((kind, primed, pos)) = self.transfer_cursor {
            match kind {
                crate::transfer_cursor::TransferCursor::PickUp => {
                    crate::transfer_cursor::paint_pick_up(&p, pos, primed);
                }
                crate::transfer_cursor::TransferCursor::Inject => {
                    crate::transfer_cursor::paint_inject(&p, pos, primed);
                }
            }
        }
        if let Some((a, b)) = self.marquee_3d_preview {
            let rect = Rect::from_two_pos(a, b);
            p.rect_filled(rect, 0., Color32::from_rgba_unmultiplied(49, 136, 177, 25));
            p.rect_stroke(rect, 0., Stroke::new(1.5, ACCENT), StrokeKind::Inside);
        }
        if self.show_marquee_3d
            && let Some(area) = &self.host.document.editor.marquee
        {
            let (bottom, top) = area.z_range.unwrap_or_else(|| {
                let mut lo = f64::INFINITY;
                let mut hi = f64::NEG_INFINITY;
                let gsm_ids = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .filter(|e| matches!(e.shape, Shape::GsmObject { .. }))
                    .map(|e| e.id)
                    .collect::<Vec<_>>();
                let cached = self
                    .host
                    .document
                    .editor
                    .geometry_batch(&gsm_ids, None)
                    .ok();
                for element in &self.host.document.editor.project.elements {
                    let corners = if matches!(element.shape, Shape::GsmObject { .. }) {
                        cached
                            .as_ref()
                            .and_then(|b| b.source(element.id).ok())
                            .and_then(|h| h.source.display_bounds())
                            .map(|b| b.to_vec())
                            .unwrap_or_default()
                    } else {
                        geometry::corners(&self.host.document.editor.project, element).to_vec()
                    };
                    for corner in corners {
                        lo = lo.min(corner.z);
                        hi = hi.max(corner.z);
                    }
                }
                if lo.is_finite() && hi.is_finite() {
                    (lo, hi)
                } else {
                    (0., self.marquee_height)
                }
            });
            let matrix = self.camera.matrix(r.aspect_ratio().into());
            let screen_point = |point: Point, z: f64| {
                let ndc = matrix.project_point3(glam::DVec3::new(point.x, point.y, z));
                ndc.is_finite().then(|| {
                    pos2(
                        f64::from(r.left()) + (ndc.x + 1.) * 0.5 * f64::from(r.width()),
                        f64::from(r.top()) + (1. - ndc.y) * 0.5 * f64::from(r.height()),
                    )
                })
            };
            let base: Vec<_> = area
                .vertices
                .iter()
                .filter_map(|point| screen_point(*point, bottom))
                .collect();
            let cap: Vec<_> = area
                .vertices
                .iter()
                .filter_map(|point| screen_point(*point, top))
                .collect();
            if base.len() == area.vertices.len() && cap.len() == area.vertices.len() {
                for i in 0..base.len() {
                    let next = (i + 1) % base.len();
                    p.line_segment([base[i], base[next]], Stroke::new(1.7, ACCENT));
                    p.line_segment(
                        [cap[i], cap[next]],
                        Stroke::new(1.2, Color32::from_rgb(114, 193, 224)),
                    );
                    p.line_segment(
                        [base[i], cap[i]],
                        Stroke::new(1.1, Color32::from_rgb(114, 193, 224)),
                    );
                }
            }
        }
        if !self.marquee_3d_points.is_empty() {
            let mut preview = self.marquee_3d_points.clone();
            if let Some(cursor) = self.marquee_3d_cursor.filter(|pos| r.contains(*pos)) {
                preview.push(cursor);
                if self.marquee_geometry == MarqueeGeometry::RotatedRectangle && preview.len() >= 3
                {
                    preview = vec![
                        self.marquee_3d_points[0],
                        self.marquee_3d_points[1],
                        cursor,
                        self.marquee_3d_points[0],
                    ];
                }
            }
            if self.marquee_geometry == MarqueeGeometry::Polygon && preview.len() >= 3 {
                p.add(egui::Shape::closed_line(preview, Stroke::new(1.5, ACCENT)));
            } else if preview.len() >= 2 {
                p.add(egui::Shape::line(preview, Stroke::new(1.5, ACCENT)));
            }
            for point in &self.marquee_3d_points {
                p.circle_filled(*point, 3.5, Color32::WHITE);
                p.circle_stroke(*point, 3.5, Stroke::new(1., ACCENT));
            }
        }
        self.paint_design_intent_overlays_3d(&p, r);
        p.text(
            // Keep this caption clear of the floating surface capsule, which
            // occupies canvas.left_top() + (8, 8) with ~28px height.
            r.left_top() + vec2(18., 46.),
            Align2::LEFT_TOP,
            self.language.translate("3D  /  PERSPECTIVE"),
            FontId::proportional(12.),
            Color32::from_rgb(91, 109, 106),
        );
        p.text(
            r.left_bottom() + vec2(18., -18.),
            Align2::LEFT_BOTTOM,
            self.language.translate(if placing_3d_marquee {
                "3D Marquee · draw base; right-click closes polygon · depth from Info Box · Shift+middle-drag orbits"
            } else {
                "Shift + middle-drag to orbit · Right-drag to pan · Scroll to zoom"
            }),
            FontId::proportional(10.),
            Color32::from_rgb(100, 115, 109),
        );
        let c = r.right_top() + vec2(-37., 45.);
        for (delta, color, label) in [
            (vec2(22., 8.), Color32::from_rgb(166, 90, 70), "X"),
            (vec2(-18., 12.), ACCENT, "Y"),
            (vec2(0., -22.), Color32::from_rgb(86, 115, 159), "Z"),
        ] {
            p.line_segment([c, c + delta], Stroke::new(1.5, color));
            p.text(
                c + delta * 1.3,
                Align2::CENTER_CENTER,
                label,
                FontId::monospace(10.),
                color,
            );
        }
        self.paint_cutaway(ui, r, true);
        if cutaway_busy {
            return;
        }
        if measuring {
            self.paint_measurement(ui, r, true);
            if navigating {
                self.navigation_overlay(ui, r, viewport_navigation::Pane::Model);
            }
            return;
        }
        if navigating {
            self.navigation_overlay(ui, r, viewport_navigation::Pane::Model);
            return;
        }
        if self.reshape_session.is_some() {
            self.reshape_navigation_input(ui, model_pan || shift_middle_orbit);
            if !model_pan && !shift_middle_orbit {
                self.reshape_model_canvas(ui, r, &response);
            }
            return;
        }
        if self.wall_insert_canvas(ui, r, &response, true) {
            return;
        }
        self.wall_edit_palette(ui.ctx(), true);
        if !over_mass_controls && !mass_push_pull_busy && !surface_busy {
            self.pointer_drag_canvas(ui, r, &response, true);
        }
        if !over_mass_controls
            && !pointer_drag_active
            && response.hovered()
            && self.transfer_cursor.is_none()
        {
            let feedback = if shift_middle_orbit || model_pan {
                CursorFeedback::Dragging
            } else if placing_3d_marquee {
                CursorFeedback::Drawing
            } else if self.host.document.editor.tool == Tool::Select && hovered_model_hit.is_some()
            {
                CursorFeedback::Selectable
            } else {
                CursorFeedback::Empty
            };
            ui.ctx().set_cursor_icon(feedback.icon());
        }
        self.paint_mass_push_pull(ui, r);
        self.paint_mass_surface(ui, r);
        self.paint_mass_edge_hover(ui, r);
        // Paint last so the navigation cursor wins over generic hover/drag feedback.
        self.paint_selection_box(&p, selection_owner);
        if orbiting
            && let Some(pos) = ui
                .input(|i| i.pointer.hover_pos())
                .filter(|p| r.contains(*p))
        {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            crate::transfer_cursor::paint_orbit(&p, pos);
        }
    }
}
