// Object adapters for the existing Resize dialog and three-point canvas session.
// Only immutable placements are retained; a document edit is prepared on commit.
impl AtelierApp {
    pub(super) fn numeric_image_resize_preview(&self) -> Option<crate::drawings::SourcePage> {
        if !self.drawings_ui.settings
            || self.drawings_ui.placement_base_revision != Some(self.host.document.editor.revision)
        {
            return None;
        }
        let (id, placement) = self.drawings_ui.placement_draft.as_ref()?;
        if placement.worksheet
            != self
                .host
                .document
                .editor
                .project
                .plan_options
                .active_worksheet
            || (placement.worksheet.is_none() && placement.story != self.host.document.editor.story)
        {
            return None;
        }
        let mut page = self
            .host
            .document
            .editor
            .project
            .drawings
            .pages
            .iter()
            .find(|page| page.id == *id)?
            .clone();
        page.placement = Some(placement.clone());
        page.resized_to(
            [
                self.drawings_ui.size_mm / 1000.,
                self.drawings_ui.size_height_mm / 1000.,
            ],
            self.drawings_ui.resize_anchor.map(|v| v as f64 / 2.),
            self.worksheet_pixel_scale(*id),
        )
        .ok()
    }

    pub(super) fn paint_image_resize_preview(&self, ui: &Ui, rect: Rect) {
        let Some(page) = self.numeric_image_resize_preview() else {
            return;
        };
        let base_scale = self.worksheet_pixel_scale(page.id);
        let frame = page.placement.as_ref().and_then(|p| p.frame).unwrap_or([
            0.,
            0.,
            page.pixels[0] as f64,
            page.pixels[1] as f64,
        ]);
        let path = [
            [frame[0], frame[1]],
            [frame[2], frame[1]],
            [frame[2], frame[3]],
            [frame[0], frame[3]],
            [frame[0], frame[1]],
        ]
        .map(|pixel| self.screen(rect, page.world(pixel, base_scale)))
        .to_vec();
        ui.painter_at(rect)
            .add(egui::Shape::line(path, Stroke::new(2., ACCENT)));
    }

    fn selected_resize_target(&self) -> Option<ResizeTarget> {
        if self.view == View::Model {
            return None;
        }
        if let Some(cad) = self.cad_canvas_selected().filter(|cad| !cad.locked) {
            return Some(ResizeTarget::Cad(cad.clone()));
        }
        if !self.drawings_ui.canvas_selected || self.drawings_ui.mode.is_some() {
            return None;
        }
        let id = self.selected_drawing_source()?;
        let drawings = &self.host.document.editor.project.drawings;
        let page = drawings.pages.iter().find(|page| page.id == id)?;
        let placement = page.placement.as_ref()?;
        if !placement.visible
            || placement.worksheet
                != self
                    .host
                    .document
                    .editor
                    .project
                    .plan_options
                    .active_worksheet
            || (placement.worksheet.is_none() && placement.story != self.host.document.editor.story)
        {
            return None;
        }
        Some(ResizeTarget::Image(
            page.clone(),
            drawings.image_base_scale(id).ok()?,
        ))
    }

    pub(super) fn begin_image_resize(&mut self) {
        self.drawings_ui.canvas_selected = true;
        if self.reshape_enabled("Resize…") {
            self.start_reshape("Resize…");
        } else {
            self.drawings_ui.error = "Place the image before resizing".into();
        }
    }

    fn resize_target_outline(
        &self,
        target: &ResizeTarget,
        origin: Point,
        factor: f64,
    ) -> Result<Vec<Point>, String> {
        match target {
            ResizeTarget::Image(page, base_scale) => {
                let page = page.scaled_about(factor, origin, *base_scale)?;
                let b = page.placement.as_ref().and_then(|p| p.frame).unwrap_or([
                    0.,
                    0.,
                    page.pixels[0] as f64,
                    page.pixels[1] as f64,
                ]);
                Ok([
                    [b[0], b[1]],
                    [b[2], b[1]],
                    [b[2], b[3]],
                    [b[0], b[3]],
                    [b[0], b[1]],
                ]
                .map(|pixel| page.world(pixel, *base_scale))
                .to_vec())
            }
            ResizeTarget::Cad(original) => {
                let edit = self.cad_canvas_request(
                    original.clone(),
                    crate::cad_edit::CadAction::Scale {
                        base: origin,
                        factor,
                    },
                );
                let page = crate::cad_edit::preview(&self.host.document.editor.project, &edit)?
                    .ok_or("Select a source page")?;
                if let Some(frame) = &page.frame {
                    let mut points: Vec<_> = frame
                        .geometry()?
                        .display_path_with_error(
                            0.35 / (self.plan_scale * page.transform.metres_per_unit),
                        )
                        .into_iter()
                        .map(|p| page.transform.world([p.x, p.y]))
                        .collect();
                    if let Some(first) = points.first().copied() {
                        points.push(first);
                    }
                    return Ok(points);
                }
                let b = self
                    .host
                    .document
                    .editor
                    .project
                    .drawings
                    .cad_sources
                    .iter()
                    .find(|source| source.id == page.source)
                    .and_then(|source| source.report.bounds)
                    .ok_or("CAD drawing contains no displayable geometry")?;
                Ok([
                    [b[0], b[1]],
                    [b[2], b[1]],
                    [b[2], b[3]],
                    [b[0], b[3]],
                    [b[0], b[1]],
                ]
                .map(|p| page.transform.world(p))
                .to_vec())
            }
        }
    }

    fn commit_resize_target(
        &mut self,
        target: ResizeTarget,
        origin: Point,
        factor: f64,
    ) -> Result<(), String> {
        match target {
            ResizeTarget::Image(page, _) => {
                let mut drawings = self.host.document.editor.project.drawings.clone();
                if drawings.pages.iter().find(|p| p.id == page.id) != Some(&page) {
                    return Err("Project changed; reopen this command".into());
                }
                drawings.scale_image_about(page.id, factor, origin)?;
                self.set_drawings(drawings)?;
                self.drawings_ui.placement_draft = None;
            }
            ResizeTarget::Cad(page) => {
                let edit = self.cad_canvas_request(
                    page,
                    crate::cad_edit::CadAction::Scale {
                        base: origin,
                        factor,
                    },
                );
                self.cad_canvas_commit(edit)?;
            }
        }
        self.host.document.editor.status = "Edit applied".into();
        Ok(())
    }

    fn resize_target_canvas(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        response: &Response,
        mut session: ReshapeSession,
        point: Point,
        pos: Pos2,
    ) -> bool {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        let origin = session.anchor.unwrap_or(point);
        let factor = if session.graphical {
            session
                .reference
                .map(|reference| origin.distance(point) / origin.distance(reference))
        } else {
            Some(session.scale)
        };
        let mut valid = false;
        if let Some(factor) = factor {
            match self.resize_target_outline(session.target.as_ref().unwrap(), origin, factor) {
                Ok(points) => {
                    session.error.clear();
                    valid = true;
                    ui.painter_at(rect).add(egui::Shape::line(
                        points.into_iter().map(|p| self.screen(rect, p)).collect(),
                        Stroke::new(2., ACCENT),
                    ));
                    ui.painter_at(rect).text(
                        pos + vec2(18., 18.),
                        Align2::LEFT_TOP,
                        format!("{:.2}%", factor * 100.),
                        FontId::proportional(14.),
                        INK,
                    );
                }
                Err(error) => session.error = error,
            }
        }
        if let Some(anchor) = session.anchor {
            let painter = ui.painter_at(rect);
            painter.line_segment([self.screen(rect, anchor), pos], Stroke::new(1.5, ACCENT));
            painter.circle_stroke(self.screen(rect, anchor), 4., Stroke::new(1.5, ACCENT));
            if let Some(reference) = session.reference {
                painter.line_segment(
                    [self.screen(rect, anchor), self.screen(rect, reference)],
                    Stroke::new(1., MUTED),
                );
            }
        }
        let click =
            response.clicked_by(PointerButton::Primary) && !ui.input(|i| i.key_down(Key::Space));
        if click {
            if session.graphical && session.anchor.is_none() {
                session.anchor = Some(point);
                self.host.document.editor.status =
                    "Click the reference distance point · Escape cancels".into();
            } else if session.graphical && session.reference.is_none() {
                if origin.distance(point) > 1e-8 {
                    session.reference = Some(point);
                    self.host.document.editor.status =
                        "Click the new distance point · Escape cancels".into();
                }
            } else if valid {
                match self.commit_resize_target(
                    session.target.clone().unwrap(),
                    origin,
                    factor.unwrap(),
                ) {
                    Ok(()) => return true,
                    Err(error) => session.error = error,
                }
            }
        }
        if !session.error.is_empty() {
            self.host.document.editor.status = session.error.clone();
        }
        self.reshape_session = Some(session);
        true
    }
}
