//! Persistent named Camera viewpoints dialog over the shared host transaction.
use super::*;
use crate::viewpoints::{CameraEdit, CameraSpec, Projection, SavedCamera};

#[derive(Clone)]
pub(super) struct Draft {
    context: crate::application_host::CommandContext,
    original: Option<SavedCamera>,
    pub name: String,
    pub spec: CameraSpec,
    pub error: String,
}

impl AtelierApp {
    pub(super) fn open_camera_creation(&mut self) {
        self.finish_measurement();
        self.preview_tool = None;
        self.drafting_ui.active = None;
        self.element_creation = None;
        self.host.document.editor.set_tool(Tool::Select);
        let spec = CameraSpec::from_legacy(&self.camera, 16. / 9.).unwrap_or_default();
        self.drawings_ui.camera_draft = Some(Draft {
            context: self.host.context(),
            original: None,
            name: self.language.translate("Camera").into(),
            spec,
            error: String::new(),
        });
    }

    pub(super) fn open_active_camera_settings(&mut self) -> bool {
        if self.view != View::Model {
            return false;
        }
        let Some(camera) = self
            .host
            .document
            .editor
            .project
            .drawings
            .viewpoints
            .cameras
            .last()
            .cloned()
        else {
            return false;
        };
        self.drawings_ui.camera_draft = Some(Draft {
            context: self.host.context(),
            name: camera.name.clone(),
            spec: camera.spec.clone(),
            original: Some(camera),
            error: String::new(),
        });
        true
    }

    pub(super) fn apply_camera_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .drawings_ui
            .camera_draft
            .as_ref()
            .ok_or("No camera draft")?
            .clone();
        if draft.context != self.host.context() {
            return Err("Document context changed".into());
        }
        let edit = match draft.original {
            Some(c) => CameraEdit::Update {
                id: c.id,
                expected_name: c.name,
                name: draft.name,
                spec: draft.spec,
            },
            None => CameraEdit::Create {
                name: draft.name,
                spec: draft.spec,
            },
        };
        let (_, affected) = crate::viewpoints::apply(&self.host.document.editor.project, &edit)?;
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::Camera { edit }],
            },
        )?;
        self.drawings_ui.camera_draft = None;
        affected.ok_or_else(|| "Camera identity missing".into())
    }

    pub(super) fn camera_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.drawings_ui.camera_draft.take() else {
            return;
        };
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let label = |en: &'static str, z: &'static str| if zh { z } else { en };
        let mut apply = false;
        let mut cancel = false;
        let mut capture = false;
        let existing: Vec<SavedCamera> = self
            .host
            .document
            .editor
            .project
            .drawings
            .viewpoints
            .cameras
            .clone();
        let modal = Modal::new(Id::new("camera_parameters")).show(ctx, |ui| {
            ui.set_min_width(440.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate("Camera"),
                self.language.translate("Settings")
            ));
            if !existing.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(label("Saved cameras:", "已保存相机："));
                    if ui
                        .selectable_label(draft.original.is_none(), label("+ New", "+ 新建"))
                        .clicked()
                    {
                        draft.original = None;
                        draft.name = self.language.translate("Camera").into();
                        draft.error.clear();
                    }
                    for cam in &existing {
                        let is_selected = draft.original.as_ref().is_some_and(|o| o.id == cam.id);
                        if ui
                            .selectable_label(is_selected, format!("#{} {}", cam.id, cam.name))
                            .clicked()
                        {
                            draft.original = Some(cam.clone());
                            draft.name = cam.name.clone();
                            draft.spec = cam.spec.clone();
                            draft.error.clear();
                        }
                    }
                });
                ui.separator();
            }
            egui::Grid::new("camera_fields")
                .num_columns(2)
                .spacing([10., 6.])
                .show(ui, |ui| {
                    ui.label(self.language.translate("Name"));
                    ui.text_edit_singleline(&mut draft.name);
                    ui.end_row();
                    let mut vec3_row = |title: &str, v: &mut [f64; 3], suffix: &str| {
                        ui.label(title);
                        ui.horizontal(|ui| {
                            for (axis, item) in ["X", "Y", "Z"].into_iter().zip(v.iter_mut()) {
                                ui.push_id((title, axis), |ui| {
                                    ui.label(axis);
                                    ui.add(DragValue::new(item).speed(0.1).suffix(suffix));
                                });
                            }
                        });
                        ui.end_row();
                    };
                    vec3_row(
                        label("Eye (m)", "视点位置 (m)"),
                        &mut draft.spec.eye_m,
                        " m",
                    );
                    vec3_row(
                        label("Target (m)", "目标点 (m)"),
                        &mut draft.spec.target_m,
                        " m",
                    );
                    vec3_row(label("Up hint", "上方向提示"), &mut draft.spec.up, "");
                    let is_ortho = matches!(draft.spec.projection, Projection::Orthographic { .. });
                    ui.label(label("Projection", "投影方式"));
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(!is_ortho, label("Perspective", "透视"))
                            .clicked()
                            && is_ortho
                        {
                            draft.spec.projection = Projection::Perspective {
                                vertical_fov_degrees: 45.,
                            };
                        }
                        if ui
                            .selectable_label(is_ortho, label("Orthographic", "正交"))
                            .clicked()
                            && !is_ortho
                        {
                            draft.spec.projection = Projection::Orthographic {
                                vertical_span_m: 20.,
                            };
                        }
                    });
                    ui.end_row();
                    match &mut draft.spec.projection {
                        Projection::Perspective {
                            vertical_fov_degrees,
                        } => {
                            ui.label(label("Vertical FOV", "竖向视场角"));
                            ui.add(
                                DragValue::new(vertical_fov_degrees)
                                    .speed(0.5)
                                    .range(1.0..=175.0)
                                    .suffix("°"),
                            );
                            ui.end_row();
                        }
                        Projection::Orthographic { vertical_span_m } => {
                            ui.label(label("Vertical span", "正交竖向范围"));
                            ui.add(
                                DragValue::new(vertical_span_m)
                                    .speed(0.2)
                                    .range(0.0001..=1_000_000.0)
                                    .suffix(" m"),
                            );
                            ui.end_row();
                        }
                    }
                    ui.label(label("Near plane", "近裁面"));
                    ui.add(
                        DragValue::new(&mut draft.spec.near_m)
                            .speed(0.05)
                            .suffix(" m"),
                    );
                    ui.end_row();
                    ui.label(label("Far plane", "远裁面"));
                    ui.add(
                        DragValue::new(&mut draft.spec.far_m)
                            .speed(1.0)
                            .suffix(" m"),
                    );
                    ui.end_row();
                });
            if ui
                .button(label("Capture current 3D view", "捕获当前三维视角"))
                .clicked()
            {
                capture = true;
            }
            if !draft.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &draft.error);
            }
            ui.horizontal(|ui| {
                apply = ui
                    .button(self.language.translate(if draft.original.is_some() {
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
        if capture {
            match CameraSpec::from_legacy(&self.camera, 16. / 9.) {
                Ok(spec) => {
                    draft.spec = spec;
                    draft.error.clear();
                }
                Err(error) => draft.error = error,
            }
        }
        self.drawings_ui.camera_draft = Some(draft);
        if apply
            && let Err(error) = self.apply_camera_parameters()
            && let Some(draft) = &mut self.drawings_ui.camera_draft
        {
            draft.error = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_tool_create_cmd_t_update_cancel_and_undo_redo() {
        let mut app = AtelierApp::from_renderer(None, "Camera test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        let baseline = app.host.document.editor.project.clone();
        app.activate_named_tool("Camera");
        assert!(app.preview_tool.is_none());
        assert!(app.drawings_ui.camera_draft.is_some());
        assert_eq!(app.host.document.editor.project, baseline);
        {
            let draft = app.drawings_ui.camera_draft.as_mut().unwrap();
            draft.name = "入口透视".into();
            draft.spec.eye_m = [12., -10., 4.];
            draft.spec.target_m = [0., 0., 1.6];
        }
        let id = app.apply_camera_parameters().unwrap();
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .drawings
                .viewpoints
                .cameras
                .len(),
            1
        );
        assert_eq!(
            app.host.document.editor.project.drawings.viewpoints.cameras[0].id,
            id
        );
        app.view = View::Model;
        assert!(app.open_active_camera_settings());
        {
            let draft = app.drawings_ui.camera_draft.as_mut().unwrap();
            draft.name = "正交立面相机".into();
            draft.spec.projection = Projection::Orthographic {
                vertical_span_m: 15.,
            };
        }
        assert_eq!(app.apply_camera_parameters().unwrap(), id);
        assert!(matches!(
            app.host.document.editor.project.drawings.viewpoints.cameras[0]
                .spec
                .projection,
            Projection::Orthographic {
                vertical_span_m
            } if (vertical_span_m - 15.).abs() < 1e-9
        ));
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Undo,
            )
            .unwrap();
        assert_eq!(
            app.host.document.editor.project.drawings.viewpoints.cameras[0].name,
            "入口透视"
        );
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Undo,
            )
            .unwrap();
        assert_eq!(app.host.document.editor.project, baseline);
    }
}
