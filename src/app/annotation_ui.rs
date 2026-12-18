//! Parameter drafts for static annotations. Apply/Cancel and model validation
//! remain in the existing element-properties transaction.
use super::*;
use crate::annotation::{AnnotationGeometry, AnnotationMeasurement, AnnotationSpec};

fn caption(language: UiLanguage, english: &'static str, chinese: &'static str) -> &'static str {
    if language == UiLanguage::SimplifiedChinese {
        chinese
    } else {
        english
    }
}

fn number(ui: &mut Ui, label: &str, value: &mut f64, suffix: &str) {
    let label = ui.label(label);
    ui.add(DragValue::new(value).speed(0.01).suffix(suffix))
        .labelled_by(label.id);
    ui.end_row();
}

fn point(ui: &mut Ui, label: &str, value: &mut Point) {
    number(ui, &format!("{label} X"), &mut value.x, " m");
    number(ui, &format!("{label} Y"), &mut value.y, " m");
}

impl AtelierApp {
    pub(super) fn annotation_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut AnnotationSpec,
        namespace: &str,
        id: u64,
        project: Option<&crate::model::Project>,
    ) {
        let label = |en, zh| caption(language, en, zh);
        ui.label(label("Annotation mode", "标注模式"));
        ui.label(match spec.mode {
            crate::annotation::AnnotationMode::Associative => {
                label("Associative · follows the linked wall", "关联 · 跟随所连墙")
            }
            crate::annotation::AnnotationMode::Static => {
                label("Static · explicit values", "静态 · 显式数值")
            }
        })
        .on_hover_text(label(
            "Associative linear dimensions resolve wall endpoints live; static values use the authored parameters only.",
            "关联线性尺寸实时解析墙端点；静态数值只使用所填参数。",
        ));
        ui.end_row();
        ui.label(label("Annotation type", "标注类型"));
        ui.label(match &spec.geometry {
            AnnotationGeometry::Linear { .. } => label("Linear dimension", "线性尺寸"),
            AnnotationGeometry::Level { .. } => label("Level dimension", "标高"),
            AnnotationGeometry::Radial { .. } => label("Radial dimension", "半径尺寸"),
            AnnotationGeometry::Angular { .. } => label("Angular dimension", "角度尺寸"),
            AnnotationGeometry::Label { .. } => label("Label", "标签"),
        });
        ui.end_row();
        number(
            ui,
            label("Text height", "文字高度"),
            &mut spec.text_height_m,
            " m",
        );
        number(
            ui,
            label("Marker size", "标记大小"),
            &mut spec.marker_size_m,
            " m",
        );
        for (title, value) in [
            (
                label("Length decimal places", "长度小数位数"),
                &mut spec.length_decimals,
            ),
            (
                label("Angle decimal places", "角度小数位数"),
                &mut spec.angle_decimals,
            ),
        ] {
            let title = ui.label(title);
            ui.add(DragValue::new(value).range(0..=6))
                .labelled_by(title.id);
            ui.end_row();
        }
        let mut bind_to: Option<(u64, crate::model::Element)> = None;
        let mut detach = false;
        match &mut spec.geometry {
            AnnotationGeometry::Linear {
                start,
                end,
                axis_degrees,
                offset_m,
                source,
            } => {
                point(ui, label("Start", "起点"), start);
                point(ui, label("End", "终点"), end);
                number(
                    ui,
                    label("Measurement axis", "测量轴方向"),
                    axis_degrees,
                    "°",
                );
                number(ui, label("Dimension offset", "尺寸线偏移"), offset_m, " m");
                // Explicit bind/detach to one wall's reference endpoints; no
                // guessed host, no mouse rebinding in this slice. Actions are
                // applied after the geometry borrow ends.
                if let Some(project) = project {
                    ui.label(label("Wall ID", "墙编号"));
                    let id_key = Id::new(("annotation_bind_wall", namespace, id));
                    let mut typed = ui.ctx().data_mut(|d| {
                        d.get_temp::<u64>(id_key)
                            .unwrap_or(source.map(|s| s[0].element).unwrap_or(0))
                    });
                    ui.add(DragValue::new(&mut typed).range(0..=u64::MAX));
                    ui.ctx().data_mut(|d| d.insert_temp(id_key, typed));
                    ui.end_row();
                    let host = project
                        .elements
                        .iter()
                        .find(|e| e.id == typed && matches!(e.shape, Shape::Wall { .. }));
                    let bind_button = ui
                        .add_enabled(
                            host.is_some() && typed > 0,
                            egui::Button::new(label("Bind to wall", "关联到墙")),
                        )
                        .on_disabled_hover_text(label(
                            "Enter an existing wall ID to bind",
                            "请输入已存在的墙编号再关联",
                        ));
                    let bind_rect = bind_button.rect;
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(Id::new(("annotation_bind", namespace, id)), bind_rect);
                    });
                    if bind_button.clicked()
                        && let Some(host) = host
                    {
                        bind_to = Some((typed, host.clone()));
                    }
                    if source.is_some() {
                        let detach_button = ui.button(label("Detach", "解除关联"));
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                Id::new(("annotation_detach", namespace, id)),
                                detach_button.rect,
                            );
                        });
                        if detach_button.clicked() {
                            detach = true;
                        }
                    }
                }
            }
            AnnotationGeometry::Level {
                position,
                elevation_m,
                datum_m,
            } => {
                point(ui, label("Position", "位置"), position);
                number(ui, label("Elevation", "标高值"), elevation_m, " m");
                number(ui, label("Reference datum", "参考基准"), datum_m, " m");
            }
            AnnotationGeometry::Radial {
                center,
                radius_m,
                angle_degrees,
            } => {
                point(ui, label("Center", "圆心"), center);
                number(ui, label("Radius", "半径"), radius_m, " m");
                number(
                    ui,
                    label("Radius direction", "半径方向"),
                    angle_degrees,
                    "°",
                );
            }
            AnnotationGeometry::Angular {
                center,
                start_angle_degrees,
                end_angle_degrees,
                clockwise,
                arc_radius_m,
            } => {
                point(ui, label("Center", "角顶点"), center);
                number(
                    ui,
                    label("Start direction", "起始方向"),
                    start_angle_degrees,
                    "°",
                );
                number(
                    ui,
                    label("End direction", "终止方向"),
                    end_angle_degrees,
                    "°",
                );
                ui.label(label("Clockwise", "顺时针"));
                ui.checkbox(clockwise, "");
                ui.end_row();
                number(
                    ui,
                    label("Dimension arc radius", "尺寸圆弧半径"),
                    arc_radius_m,
                    " m",
                );
            }
            AnnotationGeometry::Label {
                position,
                anchor,
                text,
            } => {
                point(ui, label("Text position", "文字位置"), position);
                point(ui, label("Leader anchor", "引线锚点"), anchor);
                let title = ui.label(label("Label text", "标签内容"));
                ui.add(
                    TextEdit::multiline(text)
                        .id(Id::new(("annotation_text", namespace, id)))
                        .desired_rows(3)
                        .desired_width(220.),
                )
                .labelled_by(title.id);
                ui.end_row();
            }
        }
        if let Ok(derived) = spec.derive()
            && let Some(measurement) = derived.measurement
        {
            ui.label(label("Measured value", "测量结果"));
            ui.label(match measurement {
                AnnotationMeasurement::Metres(value) => {
                    format!(
                        "{value:.precision$} m",
                        precision = usize::from(spec.length_decimals)
                    )
                }
                AnnotationMeasurement::Degrees(value) => {
                    format!(
                        "{value:.precision$}°",
                        precision = usize::from(spec.angle_decimals)
                    )
                }
            });
            ui.end_row();
        }
        if let Some(project) = project {
            if let Some((wall_id, host)) = bind_to
                && let Some(points) =
                    crate::geometry::wall_reference_line(&host).map(|(a, b)| [a, b])
            {
                crate::annotation::bind_linear(spec, wall_id, points);
            }
            if detach {
                let points = crate::annotation::resolve_linear_source(project, spec)
                    .ok()
                    .flatten();
                if let Some(points) = points {
                    crate::annotation::detach_linear(spec, points);
                } else {
                    spec.mode = crate::annotation::AnnotationMode::Static;
                    if let AnnotationGeometry::Linear { source, .. } = &mut spec.geometry {
                        *source = None;
                    }
                }
            }
        }
    }
}
