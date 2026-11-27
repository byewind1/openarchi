// Derived object previews; the existing renderer owns GPU materials and depth.
struct ObjectPreview {
    project: Project,
    camera: Camera,
    points: Vec<glam::DVec3>,
    aspect: f64,
    cache: crate::derivation_cache::DerivationCache,
}
fn object_thumbnail(result: &gsm::Evaluation) -> egui::Mesh {
    let projection = |p: [f64; 3]| [p[0] - p[1], (p[0] + p[1]) * 0.45 - p[2], p[0] + p[1] + p[2]];
    let mut triangles: Vec<_> = result
        .triangles_m
        .iter()
        .map(|t| t.map(projection))
        .collect();
    triangles.sort_by(|a, b| {
        a.iter()
            .map(|p| p[2])
            .sum::<f64>()
            .total_cmp(&b.iter().map(|p| p[2]).sum::<f64>())
    });
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in triangles.iter().flatten() {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-9);
    let mut mesh = egui::Mesh::default();
    for tri in triangles {
        let a = glam::DVec3::from_array(tri[1]) - glam::DVec3::from_array(tri[0]);
        let b = glam::DVec3::from_array(tri[2]) - glam::DVec3::from_array(tri[0]);
        let shade = (0.55 + 0.4 * a.cross(b).normalize_or_zero().z.abs()) as f32;
        let color = Color32::from_rgb(
            (155. * shade) as u8,
            (180. * shade) as u8,
            (193. * shade) as u8,
        );
        let first = mesh.vertices.len() as u32;
        for p in tri {
            mesh.colored_vertex(
                pos2(
                    (0.5 + (p[0] - (lo[0] + hi[0]) * 0.5) / span * 0.88) as f32,
                    (0.5 + (p[1] - (lo[1] + hi[1]) * 0.5) / span * 0.88) as f32,
                ),
                color,
            );
        }
        mesh.add_triangle(first, first + 1, first + 2);
    }
    mesh
}
impl AtelierApp {
    fn object_thumbnail_ui(&mut self, ui: &mut Ui, instance: Option<&Instance>) {
        let (rect, _) = ui.allocate_exact_size(vec2(58., 58.), Sense::hover());
        ui.painter()
            .rect_filled(rect, 4., Color32::from_rgb(35, 41, 47));
        if !ui.is_rect_visible(rect) {
            return;
        }
        let Some(instance) = instance else { return };
        let key = instance.bundle.identity().to_owned();
        if let Some(worker) = &self.gsm_ui.thumbnail_worker {
            if let Ok((key, mesh)) = worker.try_recv() {
                self.gsm_ui.thumbnails.insert(key, mesh);
                self.gsm_ui.thumbnail_worker = None;
            }
        }
        if let Some(mesh) = self.gsm_ui.thumbnails.get(&key) {
            let mut mesh = mesh.clone();
            for v in &mut mesh.vertices {
                v.pos = rect.min + v.pos.to_vec2() * rect.width();
            }
            ui.painter().add(egui::Shape::mesh(mesh));
        } else if self.gsm_ui.thumbnail_worker.is_none() {
            let instance = instance.clone();
            let (tx, rx) = mpsc::channel();
            let ctx = ui.ctx().clone();
            self.gsm_ui.thumbnail_worker = Some(rx);
            std::thread::spawn(move || {
                let mesh = instance
                    .evaluate()
                    .map(|r| object_thumbnail(&r))
                    .unwrap_or_default();
                let _ = tx.send((key, mesh));
                ctx.request_repaint();
            });
        }
    }
    fn object_preview_ui(&mut self, ui: &mut Ui, height: f32) {
        let zh = self.language == UiLanguage::SimplifiedChinese;
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut self.gsm_ui.settings_preview_3d,
                true,
                if zh { "三维预览" } else { "3D Preview" },
            );
            ui.selectable_value(
                &mut self.gsm_ui.settings_preview_3d,
                false,
                if zh { "二维符号" } else { "2D Symbol" },
            );
        });
        if !self.gsm_ui.settings_preview_3d {
            Self::gsm_settings_preview(
                ui,
                self.gsm_ui.settings_evaluation.as_ref(),
                false,
                vec2(ui.available_width(), height),
            );
            return;
        }
        if self.gsm_ui.preview_renderer.is_none() {
            self.gsm_ui.preview_renderer =
                self.renderer.as_ref().map(SceneRenderer::preview_renderer);
        }
        let size = vec2(ui.available_width().max(80.), height.max(80.));
        let (rect, response) = ui.allocate_exact_size(size, Sense::drag());
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("object_preview_rect"), rect));
        if let Some(preview) = &mut self.gsm_ui.object_preview {
            let aspect = size.x as f64 / size.y as f64;
            if (preview.aspect - aspect).abs() > 1e-6 {
                preview.camera.fit_points(&preview.points, aspect);
                preview.aspect = aspect;
            }
            if response.dragged() {
                let d = ui.input(|i| i.pointer.delta());
                preview.camera.orbit_pixels(d.x as f64, d.y as f64);
            }
            if response.hovered() {
                preview
                    .camera
                    .zoom_scroll(ui.input(|i| i.smooth_scroll_delta.y) as f64);
            }
            if let Some(renderer) = &mut self.gsm_ui.preview_renderer {
                if let Ok(mut read) = preview.cache.read(&preview.project, 0, 0) {
                    let scale = ui.ctx().pixels_per_point();
                    renderer.render_cached(
                        &preview.project,
                        &[],
                        None,
                        &preview.camera,
                        [(size.x * scale) as u32, (size.y * scale) as u32],
                        None,
                        None,
                        false,
                        false,
                        &mut read,
                    );
                }
                ui.painter().image(
                    renderer.texture,
                    rect,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            } else if let Some(result) = &self.gsm_ui.settings_evaluation {
                let mut mesh = object_thumbnail(result);
                for v in &mut mesh.vertices {
                    v.pos = rect.min + vec2(v.pos.x * rect.width(), v.pos.y * rect.height());
                }
                ui.painter().add(egui::Shape::mesh(mesh));
            }
            if ui
                .button(if zh {
                    "适合窗口 / 恢复角度"
                } else {
                    "Fit / reset view"
                })
                .clicked()
            {
                preview.camera = Camera::default();
                if let Some(r) = &self.gsm_ui.settings_evaluation {
                    preview.camera.fit_points(
                        &r.triangles_m
                            .iter()
                            .flatten()
                            .copied()
                            .map(glam::DVec3::from_array)
                            .collect::<Vec<_>>(),
                        size.x as f64 / size.y as f64,
                    );
                }
            }
        }
        ui.small(if zh {
            "拖动旋转 · 滚轮缩放"
        } else {
            "Drag to orbit · Scroll to zoom"
        });
    }
}

#[cfg(test)]
mod resource_preview_tests {
    use super::*;
    #[test]
    fn object_preview_orbit_is_derived_and_keeps_recovery_snapshot() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = super::super::gsm_navigation_tests::fixture();
        let root = std::env::temp_dir().join(format!(
            "oa-object-preview-{}",
            storage::new_document_identity()
        ));
        app.initialize_recovery(&root);
        app.runtime_metrics = Some(super::super::runtime_metrics::RuntimeMetrics::for_test(
            root.join("metrics.json"),
        ));
        let frame = |app: &mut AtelierApp, events, time| {
            let started = std::time::Instant::now();
            let mut out = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000., 800.))),
                    events,
                    focused: true,
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    app.gsm_object_dialogs(ui.ctx());
                    app.autosave_recovery(ui.ctx());
                },
            );
            out.textures_delta.clear();
            started.elapsed().as_secs_f64() * 1000.
        };
        frame(&mut app, vec![], 1.);
        app.finish_recovery_write(true);
        let snapshot = app.recovery_slot.as_ref().unwrap().snapshot().to_owned();
        let bytes = std::fs::read(&snapshot).unwrap();
        let original = app.host.document.editor.project.clone();
        let revision = app.host.document.editor.revision;
        app.gsm_open_object_settings();
        for n in 0..3 {
            frame(&mut app, vec![], 2. + n as f64 * 0.03);
        }
        let preview = app.gsm_ui.object_preview.as_ref().unwrap();
        assert_eq!(preview.project.elements[0].material, Material::Timber);
        assert_eq!(preview.project.elements[0].worksheet, None);
        let matrix = preview.camera.matrix(preview.aspect);
        for point in &preview.points {
            let ndc = matrix.project_point3(*point);
            assert!(
                ndc.x.abs() < 1. && ndc.y.abs() < 1.,
                "preview must frame the whole object: {ndc:?}"
            );
        }
        let calls = gsm::evaluation_calls();
        let counts = app.runtime_metrics.as_ref().unwrap().recovery_counts();
        let yaw = app.gsm_ui.object_preview.as_ref().unwrap().camera.yaw;
        let p = ctx
            .data(|d| d.get_temp::<Rect>(Id::new("object_preview_rect")))
            .unwrap()
            .center();
        frame(
            &mut app,
            vec![
                Event::PointerMoved(p),
                Event::PointerButton {
                    pos: p,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            3.,
        );
        let mut times = Vec::new();
        for n in 1..21 {
            times.push(frame(
                &mut app,
                vec![Event::PointerMoved(p + vec2(n as f32 * 2., n as f32))],
                3. + n as f64 * 0.03,
            ));
        }
        frame(
            &mut app,
            vec![Event::PointerButton {
                pos: p + vec2(40., 20.),
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            4.,
        );
        assert_ne!(app.gsm_ui.object_preview.as_ref().unwrap().camera.yaw, yaw);
        assert_eq!(gsm::evaluation_calls(), calls);
        assert_eq!(
            app.runtime_metrics.as_ref().unwrap().recovery_counts(),
            counts
        );
        assert_eq!(app.host.document.editor.project, original);
        assert_eq!(app.host.document.editor.revision, revision);
        assert_eq!(std::fs::read(&snapshot).unwrap(), bytes);
        std::fs::write(root.join("preview-measurement.json"),serde_json::to_vec_pretty(&serde_json::json!({"frames":20,"cpu_ms":times,"new_gdl_evaluations":0,"recovery_writes":0,"snapshot_unchanged":true,"gpu_measured":false})).unwrap()).unwrap();
        app.recovery_slot = None;
    }
}
