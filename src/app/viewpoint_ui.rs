//! Toolbox parameter dialogs for Section, Elevation, Interior Elevation, Detail,
//! 3D Document and Placed Drawing over the shared ApplicationHost transaction.
use super::*;
use crate::{
    drawing_instance::{
        DrawingDestination, DrawingEdit, DrawingSource, DrawingUpdateMode, DrawingViewpointKind,
        PlacedDrawingSpec,
    },
    viewpoint_projections::{
        DetailMode, Document3dSpec, ElevationSpec, InteriorElevationGroupSpec, LookSide,
        SectionSpec, ViewpointEdit,
    },
};

#[derive(Clone)]
pub(super) enum ExtendedViewpointKind {
    Section(SectionSpec),
    Elevation(ElevationSpec),
    InteriorElevation(InteriorElevationGroupSpec),
    Detail(DetailMode),
    Document3d(Document3dSpec),
    Drawing(PlacedDrawingSpec),
}

#[derive(Clone)]
pub(super) struct Draft {
    context: crate::application_host::CommandContext,
    original_id_name: Option<(u64, String)>,
    pub name: String,
    pub payload: ExtendedViewpointKind,
    pub error: String,
}

impl AtelierApp {
    pub(super) fn open_extended_viewpoint_tool(&mut self, name: &str) -> bool {
        let payload = match name {
            "Section" => ExtendedViewpointKind::Section(SectionSpec::default()),
            "Elevation" => ExtendedViewpointKind::Elevation(ElevationSpec::default()),
            "Interior Elevation" => {
                ExtendedViewpointKind::InteriorElevation(InteriorElevationGroupSpec::default())
            }
            "Detail" => ExtendedViewpointKind::Detail(DetailMode::default()),
            "3D Document" => ExtendedViewpointKind::Document3d(Document3dSpec::default()),
            "Drawing" => {
                let vp = &self.host.document.editor.project.drawings.viewpoints;
                let source = if let Some(s) = vp.sections.first() {
                    DrawingSource::Viewpoint {
                        viewpoint_kind: DrawingViewpointKind::Section,
                        id: s.id,
                    }
                } else if let Some(e) = vp.elevations.first() {
                    DrawingSource::Viewpoint {
                        viewpoint_kind: DrawingViewpointKind::Elevation,
                        id: e.id,
                    }
                } else if let Some(c) = vp.cameras.first() {
                    DrawingSource::Viewpoint {
                        viewpoint_kind: DrawingViewpointKind::Camera,
                        id: c.id,
                    }
                } else if let Some(v) = self
                    .host
                    .document
                    .editor
                    .project
                    .drawings
                    .publication
                    .views
                    .first()
                {
                    DrawingSource::SavedView { view_id: v.id }
                } else if let Some(p) = self.host.document.editor.project.drawings.pages.first() {
                    DrawingSource::RasterPage { page_id: p.id }
                } else {
                    DrawingSource::Viewpoint {
                        viewpoint_kind: DrawingViewpointKind::Section,
                        id: 1,
                    }
                };
                ExtendedViewpointKind::Drawing(PlacedDrawingSpec {
                    source,
                    destination: DrawingDestination::ModelStory {
                        story: self.host.document.editor.story,
                    },
                    position: [self.plan_center.x, self.plan_center.y],
                    angle_degrees: 0.,
                    scale: 100.,
                    crop: None,
                    update_mode: DrawingUpdateMode::Automatic,
                })
            }
            _ => return false,
        };
        self.finish_measurement();
        self.preview_tool = None;
        self.drafting_ui.active = None;
        self.element_creation = None;
        self.host.document.editor.set_tool(Tool::Select);
        self.drawings_ui.viewpoint_ext_draft = Some(Draft {
            context: self.host.context(),
            original_id_name: None,
            name: self.language.translate(name).into(),
            payload,
            error: String::new(),
        });
        true
    }

    pub(super) fn apply_extended_viewpoint_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .drawings_ui
            .viewpoint_ext_draft
            .as_ref()
            .ok_or("No viewpoint draft")?
            .clone();
        if draft.context != self.host.context() {
            return Err("Document context changed".into());
        }
        let (cmd, affected) = match draft.payload {
            ExtendedViewpointKind::Section(spec) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => ViewpointEdit::UpdateSection {
                        id,
                        expected_name,
                        name: draft.name,
                        spec,
                    },
                    None => ViewpointEdit::CreateSection {
                        name: draft.name,
                        spec,
                    },
                };
                let (_, affected) =
                    crate::viewpoint_projections::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::ViewpointExt { edit },
                    affected,
                )
            }
            ExtendedViewpointKind::Elevation(spec) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => ViewpointEdit::UpdateElevation {
                        id,
                        expected_name,
                        name: draft.name,
                        spec,
                    },
                    None => ViewpointEdit::CreateElevation {
                        name: draft.name,
                        spec,
                    },
                };
                let (_, affected) =
                    crate::viewpoint_projections::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::ViewpointExt { edit },
                    affected,
                )
            }
            ExtendedViewpointKind::InteriorElevation(spec) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => ViewpointEdit::UpdateInteriorElevation {
                        id,
                        expected_name,
                        name: draft.name,
                        spec,
                    },
                    None => ViewpointEdit::CreateInteriorElevation {
                        name: draft.name,
                        spec,
                    },
                };
                let (_, affected) =
                    crate::viewpoint_projections::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::ViewpointExt { edit },
                    affected,
                )
            }
            ExtendedViewpointKind::Detail(mode) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => ViewpointEdit::UpdateDetail {
                        id,
                        expected_name,
                        name: draft.name,
                        mode,
                    },
                    None => ViewpointEdit::CreateDetail {
                        name: draft.name,
                        mode,
                    },
                };
                let (_, affected) =
                    crate::viewpoint_projections::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::ViewpointExt { edit },
                    affected,
                )
            }
            ExtendedViewpointKind::Document3d(spec) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => ViewpointEdit::UpdateDocument3d {
                        id,
                        expected_name,
                        name: draft.name,
                        spec,
                    },
                    None => ViewpointEdit::CreateDocument3d {
                        name: draft.name,
                        spec,
                    },
                };
                let (_, affected) =
                    crate::viewpoint_projections::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::ViewpointExt { edit },
                    affected,
                )
            }
            ExtendedViewpointKind::Drawing(spec) => {
                let edit = match draft.original_id_name {
                    Some((id, expected_name)) => DrawingEdit::Update {
                        id,
                        expected_name,
                        name: draft.name,
                        spec,
                    },
                    None => DrawingEdit::Create {
                        name: draft.name,
                        spec,
                    },
                };
                let (_, affected) =
                    crate::drawing_instance::apply(&self.host.document.editor.project, &edit)?;
                (
                    crate::command::ModelCommand::PlacedDrawing { edit },
                    affected,
                )
            }
        };
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![cmd],
            },
        )?;
        self.drawings_ui.viewpoint_ext_draft = None;
        affected.ok_or_else(|| "Viewpoint/Drawing identity missing".into())
    }

    pub(super) fn extended_viewpoint_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.drawings_ui.viewpoint_ext_draft.take() else {
            return;
        };
        let zh = self.language == UiLanguage::SimplifiedChinese;
        let label = |en: &'static str, z: &'static str| if zh { z } else { en };
        let mut apply = false;
        let mut cancel = false;
        let title_key = match draft.payload {
            ExtendedViewpointKind::Section(_) => "Section",
            ExtendedViewpointKind::Elevation(_) => "Elevation",
            ExtendedViewpointKind::InteriorElevation(_) => "Interior Elevation",
            ExtendedViewpointKind::Detail(_) => "Detail",
            ExtendedViewpointKind::Document3d(_) => "3D Document",
            ExtendedViewpointKind::Drawing(_) => "Drawing",
        };
        let modal = Modal::new(Id::new("viewpoint_ext_parameters")).show(ctx, |ui| {
            ui.set_min_width(440.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate(title_key),
                self.language.translate("Settings")
            ));
            egui::Grid::new("viewpoint_ext_fields")
                .num_columns(2)
                .spacing([10., 6.])
                .show(ui, |ui| {
                    ui.label(self.language.translate("Name"));
                    ui.text_edit_singleline(&mut draft.name);
                    ui.end_row();
                    let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
                        ui.label(text);
                        ui.add(DragValue::new(value).speed(0.1).suffix(suffix));
                        ui.end_row();
                    };
                    match &mut draft.payload {
                        ExtendedViewpointKind::Section(spec) => {
                            num(ui, label("Start X", "起点 X"), &mut spec.start.x, " m");
                            num(ui, label("Start Y", "起点 Y"), &mut spec.start.y, " m");
                            num(ui, label("End X", "终点 X"), &mut spec.end.x, " m");
                            num(ui, label("End Y", "终点 Y"), &mut spec.end.y, " m");
                            num(ui, label("Depth", "景深"), &mut spec.depth_m, " m");
                            num(ui, label("Z min", "底标高"), &mut spec.z_min_m, " m");
                            num(ui, label("Z max", "顶标高"), &mut spec.z_max_m, " m");
                            num(ui, label("Scale 1:", "比例 1:"), &mut spec.scale, "");
                            ui.label(label("Look side", "观察侧"));
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut spec.look_side,
                                    LookSide::Left,
                                    label("Left", "左侧"),
                                );
                                ui.selectable_value(
                                    &mut spec.look_side,
                                    LookSide::Right,
                                    label("Right", "右侧"),
                                );
                            });
                            ui.end_row();
                        }
                        ExtendedViewpointKind::Elevation(spec) => {
                            num(ui, label("Start X", "起点 X"), &mut spec.start.x, " m");
                            num(ui, label("Start Y", "起点 Y"), &mut spec.start.y, " m");
                            num(ui, label("End X", "终点 X"), &mut spec.end.x, " m");
                            num(ui, label("End Y", "终点 Y"), &mut spec.end.y, " m");
                            num(ui, label("Depth", "景深"), &mut spec.depth_m, " m");
                            num(ui, label("Z min", "底标高"), &mut spec.z_min_m, " m");
                            num(ui, label("Z max", "顶标高"), &mut spec.z_max_m, " m");
                            num(ui, label("Scale 1:", "比例 1:"), &mut spec.scale, "");
                        }
                        ExtendedViewpointKind::InteriorElevation(spec) => {
                            ui.label(label("Markers", "子立面数"));
                            ui.label(format!("{}", spec.markers.len()));
                            ui.end_row();
                            if let Some(first) = spec.markers.first_mut() {
                                num(
                                    ui,
                                    label("First marker depth", "首立面景深"),
                                    &mut first.depth_m,
                                    " m",
                                );
                                num(ui, label("Scale 1:", "比例 1:"), &mut first.scale, "");
                            }
                        }
                        ExtendedViewpointKind::Detail(mode) => {
                            let is_indep = matches!(mode, DetailMode::Independent { .. });
                            ui.label(label("Mode", "模式"));
                            ui.horizontal(|ui| {
                                if ui
                                    .selectable_label(
                                        !is_indep,
                                        label("Derived Plan", "派生平面裁切"),
                                    )
                                    .clicked()
                                    && is_indep
                                {
                                    *mode = DetailMode::default();
                                }
                                if ui
                                    .selectable_label(is_indep, label("Independent", "独立详图"))
                                    .clicked()
                                    && !is_indep
                                {
                                    *mode = DetailMode::Independent { scale: 20. };
                                }
                            });
                            ui.end_row();
                            match mode {
                                DetailMode::Independent { scale } => {
                                    num(ui, label("Scale 1:", "比例 1:"), scale, "");
                                }
                                DetailMode::DerivedPlan { crop_m, scale, .. } => {
                                    num(
                                        ui,
                                        label("Crop min X", "裁框最小 X"),
                                        &mut crop_m[0],
                                        " m",
                                    );
                                    num(
                                        ui,
                                        label("Crop min Y", "裁框最小 Y"),
                                        &mut crop_m[1],
                                        " m",
                                    );
                                    num(
                                        ui,
                                        label("Crop max X", "裁框最大 X"),
                                        &mut crop_m[2],
                                        " m",
                                    );
                                    num(
                                        ui,
                                        label("Crop max Y", "裁框最大 Y"),
                                        &mut crop_m[3],
                                        " m",
                                    );
                                    num(ui, label("Scale 1:", "比例 1:"), scale, "");
                                }
                            }
                        }
                        ExtendedViewpointKind::Document3d(spec) => {
                            num(
                                ui,
                                label("Vertical span", "竖向跨度"),
                                &mut spec.vertical_span_m,
                                " m",
                            );
                            num(ui, label("Scale 1:", "比例 1:"), &mut spec.scale, "");
                        }
                        ExtendedViewpointKind::Drawing(spec) => {
                            num(ui, label("Position X", "放置 X"), &mut spec.position[0], "");
                            num(ui, label("Position Y", "放置 Y"), &mut spec.position[1], "");
                            num(ui, label("Angle", "角度"), &mut spec.angle_degrees, "°");
                            num(ui, label("Scale 1:", "比例 1:"), &mut spec.scale, "");
                            ui.label(label("Update mode", "更新方式"));
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut spec.update_mode,
                                    DrawingUpdateMode::Automatic,
                                    label("Automatic", "自动"),
                                );
                                ui.selectable_value(
                                    &mut spec.update_mode,
                                    DrawingUpdateMode::Manual,
                                    label("Manual", "手动"),
                                );
                            });
                            ui.end_row();
                        }
                    }
                });
            if !draft.error.is_empty() {
                ui.add_space(6.);
                ui.colored_label(Color32::from_rgb(190, 50, 50), &draft.error);
            }
            ui.add_space(10.);
            ui.horizontal(|ui| {
                if ui.button(self.language.translate("Cancel")).clicked() {
                    cancel = true;
                }
                if ui.button(self.language.translate("OK")).clicked() {
                    apply = true;
                }
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        self.drawings_ui.viewpoint_ext_draft = Some(draft);
        if apply
            && let Err(e) = self.apply_extended_viewpoint_parameters()
            && let Some(draft) = &mut self.drawings_ui.viewpoint_ext_draft
        {
            draft.error = e;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch3_toolbox_viewpoints_and_drawing_create_undo_redo_cleanly() {
        let mut app = AtelierApp::from_renderer(None, "Viewpoint Batch3 test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        for name in [
            "Section",
            "Elevation",
            "Interior Elevation",
            "Detail",
            "3D Document",
            "Drawing",
        ] {
            let before = app.host.document.editor.project.clone();
            app.activate_named_tool(name);
            assert!(app.drawings_ui.viewpoint_ext_draft.is_some(), "{name}");
            let id = app.apply_extended_viewpoint_parameters().expect(name);
            assert!(id > 0, "{name}");
            assert!(app.drawings_ui.viewpoint_ext_draft.is_none(), "{name}");
            assert_ne!(app.host.document.editor.project, before, "{name}");
        }
        let vp = &app.host.document.editor.project.drawings.viewpoints;
        assert_eq!(vp.sections.len(), 1);
        assert_eq!(vp.elevations.len(), 1);
        assert_eq!(vp.interior_elevations.len(), 1);
        assert_eq!(vp.details.len(), 1);
        assert_eq!(vp.documents_3d.len(), 1);
        assert_eq!(vp.placed_drawings.len(), 1);

        // Undo Drawing -> 0 placed drawings, Redo -> 1 placed drawing
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Undo,
            )
            .unwrap();
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .drawings
                .viewpoints
                .placed_drawings
                .len(),
            0
        );
        app.host
            .dispatch(
                app.host.context(),
                crate::application_host::HostCommand::Redo,
            )
            .unwrap();
        assert_eq!(
            app.host
                .document
                .editor
                .project
                .drawings
                .viewpoints
                .placed_drawings
                .len(),
            1
        );
    }
}
