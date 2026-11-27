use super::*;
use egui::epaint::ClippedShape;

pub(super) fn order_direction(name: &str) -> Option<i8> {
    match name {
        "Bring to Front" => Some(2),
        "Bring Forward" => Some(1),
        "Send Backward" => Some(-1),
        "Send to Back" => Some(-2),
        "Reset Default Order" => Some(0),
        _ => None,
    }
}
impl AtelierApp {
    pub(super) fn external_order_enabled(&self, name: &str) -> Option<bool> {
        order_direction(name)?;
        if let Some(cad) = self.cad_canvas_selected() {
            return Some(!cad.locked && !self.cad_canvas_edit_active());
        }
        if self.drawings_ui.canvas_selected {
            return Some(
                self.selected_drawing_source().is_some() && self.drawings_ui.mode.is_none(),
            );
        }
        None
    }
    pub(super) fn dispatch_external_order(&mut self, name: &str) -> bool {
        let Some(direction) = order_direction(name) else {
            return false;
        };
        let id = self.cad_canvas_selected().map(|u| u.id).or_else(|| {
            self.drawings_ui
                .canvas_selected
                .then(|| self.selected_drawing_source())
                .flatten()
        });
        let Some(id) = id else {
            return false;
        };
        let result =
            crate::drawings::reorder_external(&self.host.document.editor.project, id, direction)
                .and_then(|doc| self.set_drawings(doc));
        if let Err(error) = result {
            self.host.document.editor.status = error;
        }
        true
    }
    /// Capture each external placement once; replay it between the model's levels.
    /// The scratch paint list is emptied before egui renders, so there is no duplicate image.
    pub(super) fn prepare_external_display_shapes(
        &mut self,
        painter: &Painter,
        viewport: Rect,
    ) -> Vec<(u8, Vec<ClippedShape>)> {
        let scope = self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet;
        let story = self.host.document.editor.story;
        let doc = &self.host.document.editor.project.drawings;
        let mut objects: Vec<_> = doc
            .cad_underlays
            .iter()
            .filter(|u| u.visible_in_plan(scope))
            .map(|u| (u.id, true, crate::drawings::external_level(doc, u.id)))
            .chain(
                doc.pages
                    .iter()
                    .filter(|p| {
                        p.placement.as_ref().is_some_and(|v| {
                            v.visible
                                && v.worksheet == scope
                                && (scope.is_some() || v.story == story)
                        })
                    })
                    .map(|p| (p.id, false, crate::drawings::external_level(doc, p.id))),
            )
            .collect();
        if let Some(preview) = self.cad_canvas_copy_preview() {
            let original = self.cad_canvas_selected().map_or(preview.id, |u| u.id);
            objects.push((
                preview.id,
                true,
                crate::drawings::external_level(doc, original),
            ));
        }
        objects.sort_by_key(|o| std::cmp::Reverse(o.2));
        let layer = egui::LayerId::new(
            egui::Order::Background,
            Id::new("external_display_order_scratch"),
        );
        let mut scratch = painter.clone();
        scratch.set_layer_id(layer);
        let mut result = Vec::with_capacity(objects.len());
        for (id, cad, level) in objects {
            if cad {
                self.paint_cad_underlays_filtered(&scratch, viewport, None, Some(id));
            } else {
                self.paint_worksheet_source(&scratch, viewport, id);
            }
            let shapes = painter.ctx().graphics_mut(|g| {
                let list = g.entry(layer);
                let shapes = list.all_entries().cloned().collect();
                *list = Default::default();
                shapes
            });
            result.push((level, shapes));
        }
        result
    }
    pub(super) fn paint_external_display_shapes(painter: &Painter, shapes: Vec<ClippedShape>) {
        painter.ctx().graphics_mut(|g| {
            let list = g.entry(painter.layer_id());
            for s in shapes {
                list.add(s.clip_rect, s.shape);
            }
        });
    }
    pub(super) fn foremost_external_hit(&self, point: Point) -> Option<(u64, bool)> {
        let project = &self.host.document.editor.project;
        let scope = project.plan_options.active_worksheet;
        let cad = self.cad_canvas_hit(point);
        let mut images: Vec<_> = project
            .drawings
            .pages
            .iter()
            .filter(|p| {
                p.placement.as_ref().is_some_and(|v| {
                    v.visible
                        && v.worksheet == scope
                        && (scope.is_some() || v.story == self.host.document.editor.story)
                })
            })
            .collect();
        images.sort_by_key(|p| {
            std::cmp::Reverse(crate::drawings::external_level(&project.drawings, p.id))
        });
        let image = images
            .into_iter()
            .rev()
            .find(|page| {
                let pixel = page.pixel(point, self.worksheet_pixel_scale(page.id));
                let frame = page.placement.as_ref().and_then(|v| v.frame).unwrap_or([
                    0.,
                    0.,
                    page.pixels[0] as f64,
                    page.pixels[1] as f64,
                ]);
                pixel[0] >= frame[0]
                    && pixel[1] >= frame[1]
                    && pixel[0] <= frame[2]
                    && pixel[1] <= frame[3]
            })
            .map(|p| p.id);
        match (cad, image) {
            (Some(c), Some(i))
                if crate::drawings::external_level(&project.drawings, c)
                    < crate::drawings::external_level(&project.drawings, i) =>
            {
                Some((c, true))
            }
            (_, Some(i)) => Some((i, false)),
            (Some(c), None) => Some((c, true)),
            _ => None,
        }
    }
    /// Returns a foreign placement if it is visually above the foremost model hit.
    pub(super) fn external_hit_above_model(&self, external: u64, model: Option<u64>) -> bool {
        let project = &self.host.document.editor.project;
        let external_level = crate::drawings::external_level(&project.drawings, external);
        model
            .and_then(|id| project.elements.iter().find(|e| e.id == id))
            .is_none_or(|e| external_level < crate::display_order::level(project, e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawings::{self, DrawingPlacement};
    fn scene() -> (Context, AtelierApp, PathBuf, Point) {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "Drawing order test".into());
        app.recovery_slot = None;
        let root = std::env::temp_dir().join(format!(
            "oa-drawing-order-{}",
            storage::new_document_identity()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("source.png");
        image::RgbaImage::from_pixel(100, 100, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        let mut page = drawings::import(&path, &root.join("assets"), 1).unwrap();
        page.placement = Some(DrawingPlacement {
            worksheet: None,
            story: 0,
            origin: Point::new(-1., 1.),
            angle: 0.,
            visible: true,
            opacity: 255,
            frame: None,
        });
        let mut project = Project::default();
        project.drawings.pages.push(page);
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(-1., 0.5),
                end: Point::new(0., 0.5),
                thickness: 0.3,
                height: 3.,
            },
        );
        app.host.document.editor = Editor::new(project);
        app.host.document.editor.set_tool(Tool::Select);
        app.plan_center = Point::new(-0.5, 0.5);
        app.plan_scale = 100.;
        (ctx, app, root, Point::new(-0.5, 0.5))
    }
    fn frame(ctx: &Context, app: &mut AtelierApp) -> egui::FullOutput {
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| app.plan(ui));
            },
        );
        out.textures_delta.clear();
        out
    }
    fn mesh_order(out: &egui::FullOutput) -> (usize, usize) {
        let image = out.shapes.iter().position(|s|matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default())).expect("placed raster mesh");
        let wall = out.shapes.iter().position(|s|matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id == egui::TextureId::default() && !m.vertices.is_empty())).expect("wall fill mesh");
        (image, wall)
    }
    #[test]
    fn image_menu_order_changes_real_plan_paint_and_hit_undo_redo_without_touching_source() {
        let (ctx, mut app, root, point) = scene();
        let source = app.host.document.editor.project.drawings.pages[0].clone();
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }
        let (image, wall) = mesh_order(&frame(&ctx, &mut app));
        assert!(image < wall);
        let model = geometry::hit_plan(&app.host.document.editor.project, 0, point, 0.01);
        assert!(model.is_some());
        assert!(!app.external_hit_above_model(1, model));
        app.select_external_for_context(1, false);
        assert!(app.edit_command_enabled("Bring to Front"));
        let before = app.host.document.editor.project.clone();
        app.dispatch_edit("Bring to Front");
        assert!(app.external_hit_above_model(1, model));
        let (image, wall) = mesh_order(&frame(&ctx, &mut app));
        assert!(wall < image, "image must visually cover the wall");
        assert_eq!(app.host.document.editor.project.drawings.pages[0], source);
        let changed = app.host.document.editor.project.clone();
        app.host.document.editor.undo();
        assert_eq!(app.host.document.editor.project, before);
        let (image, wall) = mesh_order(&frame(&ctx, &mut app));
        assert!(image < wall);
        app.host.document.editor.redo();
        assert_eq!(app.host.document.editor.project, changed);
        app.dispatch_edit("Reset Default Order");
        assert!(
            !app.host
                .document
                .editor
                .project
                .drawings
                .external_display_order
                .contains_key(&1)
        );
        let snapshot = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        for _ in 0..8 {
            frame(&ctx, &mut app);
        }
        assert_eq!(app.host.document.editor.project, snapshot);
        assert_eq!(app.host.document.editor.revision, revision);
        std::fs::remove_dir_all(root).unwrap();
    }
}
