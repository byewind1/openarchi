//! Placed raster Figure creation and Cmd+T parameter settings over figure planner.
use super::*;
use crate::figure::FigureParameters;

#[derive(Clone)]
pub(super) struct Draft {
    context: crate::application_host::CommandContext,
    pub editing_page_id: Option<u64>,
    pub source_page_id: Option<u64>,
    pub expected_sha256: String,
    pub parameters: FigureParameters,
    pub error: String,
}

impl AtelierApp {
    pub(super) fn open_figure_creation(&mut self) {
        self.finish_measurement();
        self.preview_tool = None;
        self.drafting_ui.active = None;
        self.element_creation = None;
        self.host.document.editor.set_tool(Tool::Select);
        let first_source = self
            .host
            .document
            .editor
            .project
            .drawings
            .pages
            .first()
            .cloned();
        let story = self.host.document.editor.story;
        let worksheet = self
            .host
            .document
            .editor
            .project
            .plan_options
            .active_worksheet;
        let origin = self.plan_center;
        self.drawings_ui.figure_param_draft = Some(Draft {
            context: self.host.context(),
            editing_page_id: None,
            source_page_id: first_source.as_ref().map(|p| p.id),
            expected_sha256: first_source
                .as_ref()
                .map(|p| p.sha256.clone())
                .unwrap_or_default(),
            parameters: FigureParameters {
                name: self.language.translate("Figure").into(),
                story,
                worksheet,
                origin_m: [origin.x, origin.y],
                angle_degrees: 0.,
                size_m: [4., 3.],
                visible: true,
                opacity: 255,
                frame_pixels: None,
            },
            error: String::new(),
        });
    }

    pub(super) fn open_selected_figure_settings(&mut self) -> bool {
        if self.view != View::Plan || !self.drawings_ui.canvas_selected {
            return false;
        }
        let Some(page_id) = self.drawings_ui.source else {
            return false;
        };
        let project = &self.host.document.editor.project;
        let Some(page) = project.drawings.pages.iter().find(|p| p.id == page_id) else {
            return false;
        };
        let Some(placement) = &page.placement else {
            return false;
        };
        let Ok(scale) = project.drawings.image_base_scale(page.id) else {
            return false;
        };
        self.drawings_ui.figure_param_draft = Some(Draft {
            context: self.host.context(),
            editing_page_id: Some(page.id),
            source_page_id: Some(page.id),
            expected_sha256: page.sha256.clone(),
            parameters: FigureParameters {
                name: page.name.clone(),
                story: placement.story,
                worksheet: placement.worksheet,
                origin_m: [placement.origin.x, placement.origin.y],
                angle_degrees: placement.angle,
                size_m: page.size_m(scale),
                visible: placement.visible,
                opacity: placement.opacity,
                frame_pixels: placement.frame,
            },
            error: String::new(),
        });
        true
    }

    pub(super) fn apply_figure_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .drawings_ui
            .figure_param_draft
            .as_ref()
            .ok_or("No figure draft")?
            .clone();
        if draft.context != self.host.context() {
            return Err("Document context changed".into());
        }
        let plan = if let Some(page_id) = draft.editing_page_id {
            crate::figure::update(
                &self.host.document.editor.project,
                page_id,
                &draft.expected_sha256,
                &draft.parameters,
            )?
        } else {
            let source_id = draft
                .source_page_id
                .ok_or("Select an imported project image source first")?;
            let page = self
                .host
                .document
                .editor
                .project
                .drawings
                .pages
                .iter()
                .find(|p| p.id == source_id)
                .ok_or("Selected source image no longer exists")?
                .clone();
            let cache_dir = {
                #[cfg(test)]
                {
                    self.drawings_ui.cache_override.clone()
                }
                #[cfg(not(test))]
                {
                    None::<std::path::PathBuf>
                }
            }
            .or_else(|| {
                std::env::var_os("OPENARCHI_DRAWING_ASSETS_DIR").map(std::path::PathBuf::from)
            })
            .or_else(|| crate::platform::config_dir().map(|c| c.join("drawing-assets")))
            .unwrap_or_else(|| std::env::temp_dir().join("openarchi-drawing-assets"));
            let admitted = crate::figure_admission::from_registered_page(
                &page,
                &draft.expected_sha256,
                &cache_dir,
            )?;
            crate::figure::create(
                &self.host.document.editor.project,
                &admitted.page(),
                &draft.parameters,
            )?
        };
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::SetDrawings {
                    document: plan.document,
                }],
            },
        )?;
        self.drawings_ui.figure_param_draft = None;
        self.drawings_ui.source = Some(plan.page_id);
        self.drawings_ui.canvas_selected = true;
        Ok(plan.page_id)
    }

    pub(super) fn figure_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.drawings_ui.figure_param_draft.take() else {
            return;
        };
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let label = |en: &'static str, z: &'static str| if zh { z } else { en };
        let mut apply = false;
        let mut cancel = false;
        let sources: Vec<(u64, String, String)> = self
            .host
            .document
            .editor
            .project
            .drawings
            .pages
            .iter()
            .map(|p| (p.id, p.name.clone(), p.sha256.clone()))
            .collect();
        let modal = Modal::new(Id::new("figure_parameters")).show(ctx, |ui| {
            ui.set_min_width(440.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate("Figure"),
                self.language.translate("Settings")
            ));
            if draft.editing_page_id.is_none() {
                if sources.is_empty() {
                    ui.label(label(
                        "No project source images yet. Import a PNG/JPEG via Drawing Manager first.",
                        "当前工程暂无源图片，请先通过图纸管理器导入 PNG/JPEG 图片。",
                    ));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(label("Source image:", "源图片："));
                        for (id, name, sha) in &sources {
                            if ui
                                .selectable_label(
                                    draft.source_page_id == Some(*id),
                                    format!("#{id} {name}"),
                                )
                                .clicked()
                            {
                                draft.source_page_id = Some(*id);
                                draft.expected_sha256 = sha.clone();
                                draft.error.clear();
                            }
                        }
                    });
                }
                ui.separator();
            }
            egui::Grid::new("figure_fields")
                .num_columns(2)
                .spacing([10., 6.])
                .show(ui, |ui| {
                    ui.label(self.language.translate("Name"));
                    ui.text_edit_singleline(&mut draft.parameters.name);
                    ui.end_row();
                    ui.label(label("Origin X", "原点 X"));
                    ui.add(DragValue::new(&mut draft.parameters.origin_m[0]).speed(0.1).suffix(" m"));
                    ui.end_row();
                    ui.label(label("Origin Y", "原点 Y"));
                    ui.add(DragValue::new(&mut draft.parameters.origin_m[1]).speed(0.1).suffix(" m"));
                    ui.end_row();
                    ui.label(label("Width", "宽度"));
                    ui.add(DragValue::new(&mut draft.parameters.size_m[0]).speed(0.05).suffix(" m"));
                    ui.end_row();
                    ui.label(label("Height", "高度"));
                    ui.add(DragValue::new(&mut draft.parameters.size_m[1]).speed(0.05).suffix(" m"));
                    ui.end_row();
                    ui.label(label("Rotation", "旋转角"));
                    ui.add(DragValue::new(&mut draft.parameters.angle_degrees).speed(1.0).suffix("°"));
                    ui.end_row();
                    ui.label(label("Visible", "可见"));
                    ui.checkbox(&mut draft.parameters.visible, "");
                    ui.end_row();
                    ui.label(label("Opacity", "不透明度"));
                    ui.add(DragValue::new(&mut draft.parameters.opacity).range(0..=255));
                    ui.end_row();
                });
            if !draft.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &draft.error);
            }
            ui.horizontal(|ui| {
                apply = ui
                    .button(self.language.translate(if draft.editing_page_id.is_some() {
                        "OK"
                    } else {
                        "Create"
                    }))
                    .clicked();
                cancel = ui.button(self.language.translate("Cancel")).clicked();
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        self.drawings_ui.figure_param_draft = Some(draft);
        if apply
            && let Err(error) = self.apply_figure_parameters()
            && let Some(draft) = &mut self.drawings_ui.figure_param_draft
        {
            draft.error = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample_png() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            4,
            image::Rgb([40, 110, 180]),
        ));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn figure_tool_create_cmd_t_update_and_undo_redo() {
        let sandbox = std::env::temp_dir().join(format!(
            "oa-figure-ui-{}",
            crate::storage::new_document_identity()
        ));
        std::fs::create_dir_all(&sandbox).unwrap();
        let bytes = sample_png();
        let sha = crate::drawings::digest(&bytes);
        let src_path = sandbox.join("plan.png");
        std::fs::write(&src_path, &bytes).unwrap();
        let mut project = Project::default();
        project.drawings.pages.push(crate::drawings::SourcePage {
            id: 1,
            name: "底图".into(),
            sha256: sha.clone(),
            path: src_path,
            pixels: [8, 4],
            display_scale: [1., 1.],
            placement: None,
            linked_source: None,
        });
        let mut app = AtelierApp::from_renderer(None, "Figure test".into());
        app.recovery_slot = None;
        app.drawings_ui.cache_override = Some(sandbox.join("assets"));
        app.host.document.editor = Editor::new(project);
        let baseline = app.host.document.editor.project.clone();

        app.activate_named_tool("Figure");
        assert!(app.preview_tool.is_none());
        assert!(app.drawings_ui.figure_param_draft.is_some());
        {
            let draft = app.drawings_ui.figure_param_draft.as_mut().unwrap();
            draft.parameters.name = "放置图".into();
            draft.parameters.size_m = [6., 3.];
        }
        let placed_id = app.apply_figure_parameters().unwrap();
        assert_eq!(app.host.document.editor.project.drawings.pages.len(), 2);
        assert!(app.open_selected_figure_settings());
        {
            let draft = app.drawings_ui.figure_param_draft.as_mut().unwrap();
            draft.parameters.size_m = [8., 4.];
            draft.parameters.angle_degrees = 45.;
        }
        assert_eq!(app.apply_figure_parameters().unwrap(), placed_id);
        let updated = app
            .host
            .document
            .editor
            .project
            .drawings
            .pages
            .iter()
            .find(|p| p.id == placed_id)
            .unwrap();
        assert_eq!(updated.placement.as_ref().unwrap().angle, 45.);
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Undo,
            )
            .unwrap();
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Undo,
            )
            .unwrap();
        assert_eq!(app.host.document.editor.project, baseline);
        let _ = std::fs::remove_dir_all(&sandbox);
    }
}
