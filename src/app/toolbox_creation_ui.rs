//! Minimal parameter-first toolbox entry. Drafts are presentation state;
//! confirmation uses the same host/model command boundary as CLI and MCP.
use super::*;
use crate::drafting::{DraftingGeometry, DraftingSpec, DraftingStyle};

#[derive(Clone)]
pub(super) struct ElementCreationDraft {
    context: crate::application_host::CommandContext,
    element: Element,
    error: String,
}

impl AtelierApp {
    pub(super) fn void_opening_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::void_opening::VoidOpeningSpec,
        namespace: &str,
        id: u64,
    ) {
        use crate::void_opening::{VoidOrientation, VoidProfile};
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(ui, label("Center X", "中心 X"), &mut spec.position[0], " m");
        num(ui, label("Center Y", "中心 Y"), &mut spec.position[1], " m");
        num(ui, label("Center Z", "中心 Z"), &mut spec.position[2], " m");
        num(
            ui,
            label("Rotation", "旋转角"),
            &mut spec.rotation_degrees,
            "°",
        );
        num(
            ui,
            label("Extrusion length", "贯穿深度"),
            &mut spec.extrusion_length_m,
            " m",
        );
        ui.label(label("Orientation", "方向"));
        ComboBox::from_id_salt((namespace, "void_orientation", id))
            .selected_text(match spec.orientation {
                VoidOrientation::Horizontal => label("Horizontal", "水平"),
                VoidOrientation::Vertical => label("Vertical", "竖直"),
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut spec.orientation,
                    VoidOrientation::Horizontal,
                    label("Horizontal", "水平"),
                );
                ui.selectable_value(
                    &mut spec.orientation,
                    VoidOrientation::Vertical,
                    label("Vertical", "竖直"),
                );
            });
        ui.end_row();
        ui.label(label("Profile", "截面"));
        let is_rect = matches!(spec.profile, VoidProfile::Rectangular { .. });
        ComboBox::from_id_salt((namespace, "void_profile", id))
            .selected_text(if is_rect {
                label("Rectangular", "矩形")
            } else {
                label("Circular", "圆形")
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(is_rect, label("Rectangular", "矩形"))
                    .clicked()
                    && !is_rect
                {
                    spec.profile = VoidProfile::default();
                }
                if ui
                    .selectable_label(!is_rect, label("Circular", "圆形"))
                    .clicked()
                    && is_rect
                {
                    spec.profile = VoidProfile::Circular {
                        diameter_m: 0.8,
                        segments: 24,
                    };
                }
            });
        ui.end_row();
        match &mut spec.profile {
            VoidProfile::Rectangular { width_m, height_m } => {
                num(ui, label("Width", "宽度"), width_m, " m");
                num(ui, label("Height", "高度"), height_m, " m");
            }
            VoidProfile::Circular {
                diameter_m,
                segments,
            } => {
                num(ui, label("Diameter", "直径"), diameter_m, " m");
                ui.label(label("Segments", "分段数"));
                ui.add(DragValue::new(segments).range(8..=64));
                ui.end_row();
            }
        }
    }

    pub(super) fn wall_end_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::wall_end::WallEndSpec,
        namespace: &str,
        id: u64,
    ) {
        use crate::wall_end::{WallEndProfile, WallEndSide};
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(
            ui,
            label("Position X", "位置 X"),
            &mut spec.position.x,
            " m",
        );
        num(
            ui,
            label("Position Y", "位置 Y"),
            &mut spec.position.y,
            " m",
        );
        num(ui, label("Angle", "角度"), &mut spec.angle_degrees, "°");
        num(
            ui,
            label("Extension", "延伸长度"),
            &mut spec.extension_m,
            " m",
        );
        num(ui, label("Width", "宽度"), &mut spec.width_m, " m");
        num(ui, label("Height", "高度"), &mut spec.height_m, " m");
        num(
            ui,
            label("Bottom offset", "底部偏移"),
            &mut spec.bottom_offset,
            " m",
        );
        ui.label(label("Wall end side", "墙端侧"));
        ComboBox::from_id_salt((namespace, "wall_end_side", id))
            .selected_text(match spec.side {
                WallEndSide::Start => label("Start", "起点端"),
                WallEndSide::End => label("End", "终点端"),
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut spec.side, WallEndSide::Start, label("Start", "起点端"));
                ui.selectable_value(&mut spec.side, WallEndSide::End, label("End", "终点端"));
            });
        ui.end_row();
        ui.label(label("Profile", "端头样式"));
        ComboBox::from_id_salt((namespace, "wall_end_profile", id))
            .selected_text(match spec.profile {
                WallEndProfile::Rectangular => label("Rectangular", "矩形"),
                WallEndProfile::Chamfered => label("Chamfered", "倒角"),
                WallEndProfile::Rounded => label("Rounded", "圆弧"),
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut spec.profile,
                    WallEndProfile::Rectangular,
                    label("Rectangular", "矩形"),
                );
                ui.selectable_value(
                    &mut spec.profile,
                    WallEndProfile::Chamfered,
                    label("Chamfered", "倒角"),
                );
                ui.selectable_value(
                    &mut spec.profile,
                    WallEndProfile::Rounded,
                    label("Rounded", "圆弧"),
                );
            });
        ui.end_row();
    }

    pub(super) fn corner_window_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::corner_window::CornerWindowSpec,
    ) {
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(ui, label("Corner X", "转角 X"), &mut spec.corner.x, " m");
        num(ui, label("Corner Y", "转角 Y"), &mut spec.corner.y, " m");
        num(
            ui,
            label("Wing 1 angle", "翼1角度"),
            &mut spec.wing1_angle_degrees,
            "°",
        );
        num(
            ui,
            label("Wing 2 angle", "翼2角度"),
            &mut spec.wing2_angle_degrees,
            "°",
        );
        num(
            ui,
            label("Wing 1 length", "翼1长度"),
            &mut spec.wing1_length_m,
            " m",
        );
        num(
            ui,
            label("Wing 2 length", "翼2长度"),
            &mut spec.wing2_length_m,
            " m",
        );
        num(ui, label("Height", "高度"), &mut spec.height_m, " m");
        num(
            ui,
            label("Sill height", "窗台高度"),
            &mut spec.sill_height_m,
            " m",
        );
        num(
            ui,
            label("Frame width", "框宽"),
            &mut spec.frame_width_m,
            " m",
        );
        num(
            ui,
            label("Frame depth", "框深"),
            &mut spec.frame_depth_m,
            " m",
        );
        num(
            ui,
            label("Glass thickness", "玻璃厚度"),
            &mut spec.glass_thickness_m,
            " m",
        );
        ui.label(label("Corner post", "转角立柱"));
        ui.checkbox(&mut spec.corner_post, "");
        ui.end_row();
    }

    pub(super) fn skylight_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::skylight::SkylightSpec,
    ) {
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(ui, label("Center X", "中心 X"), &mut spec.center.x, " m");
        num(ui, label("Center Y", "中心 Y"), &mut spec.center.y, " m");
        num(ui, label("Width", "宽度"), &mut spec.width_m, " m");
        num(ui, label("Length", "长度"), &mut spec.length_m, " m");
        num(
            ui,
            label("Frame width", "框宽"),
            &mut spec.frame_width_m,
            " m",
        );
        num(
            ui,
            label("Frame depth", "框深"),
            &mut spec.frame_depth_m,
            " m",
        );
        num(
            ui,
            label("Glass thickness", "玻璃厚度"),
            &mut spec.glass_thickness_m,
            " m",
        );
        num(
            ui,
            label("Azimuth", "坡向方位角"),
            &mut spec.azimuth_degrees,
            "°",
        );
        num(ui, label("Pitch", "坡度角"), &mut spec.pitch_degrees, "°");
        num(
            ui,
            label("Elevation offset", "标高偏移"),
            &mut spec.elevation_offset_m,
            " m",
        );
    }

    pub(super) fn mesh_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::mesh_element::MeshSpec,
    ) {
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        ui.label(label("Skirt depth", "裙边厚度"));
        ui.add(
            DragValue::new(&mut spec.skirt_depth_m)
                .speed(0.05)
                .range(0.05..=200.)
                .suffix(" m"),
        );
        ui.end_row();
        ui.label(label("Boundary vertices", "边界顶点数"));
        ui.label(format!("{}", spec.boundary.len()));
        ui.end_row();
        for (i, pt) in spec.boundary.iter_mut().take(8).enumerate() {
            ui.label(format!("{} {}", label("Vertex Z", "顶点高程"), i + 1));
            ui.add(DragValue::new(&mut pt[2]).speed(0.05).suffix(" m"));
            ui.end_row();
        }
    }

    pub(super) fn shell_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::shell_element::ShellSpec,
        namespace: &str,
        id: u64,
    ) {
        use crate::shell_element::ShellGeometry;
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(ui, label("Origin X", "原点 X"), &mut spec.origin[0], " m");
        num(ui, label("Origin Y", "原点 Y"), &mut spec.origin[1], " m");
        num(ui, label("Origin Z", "原点 Z"), &mut spec.origin[2], " m");
        num(
            ui,
            label("Rotation", "旋转角"),
            &mut spec.rotation_degrees,
            "°",
        );
        num(
            ui,
            label("Thickness", "壳体厚度"),
            &mut spec.thickness_m,
            " m",
        );
        ui.label(label("Method", "构造方法"));
        let is_extruded = matches!(spec.geometry, ShellGeometry::Extruded { .. });
        ComboBox::from_id_salt((namespace, "shell_method", id))
            .selected_text(if is_extruded {
                label("Extruded", "拉伸壳")
            } else {
                label("Revolved", "旋转壳")
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(is_extruded, label("Extruded", "拉伸壳"))
                    .clicked()
                    && !is_extruded
                {
                    spec.geometry = ShellGeometry::default();
                }
                if ui
                    .selectable_label(!is_extruded, label("Revolved", "旋转壳"))
                    .clicked()
                    && is_extruded
                {
                    spec.geometry = ShellGeometry::Revolved {
                        profile: vec![[3.0, 0.0], [2.4, 1.5], [1.2, 2.5], [0.25, 2.9]],
                        start_angle_degrees: 0.0,
                        sweep_degrees: 180.0,
                        segments: 12,
                    };
                }
            });
        ui.end_row();
        match &mut spec.geometry {
            ShellGeometry::Extruded {
                extrusion_length_m, ..
            } => {
                num(
                    ui,
                    label("Extrusion length", "拉伸长度"),
                    extrusion_length_m,
                    " m",
                );
            }
            ShellGeometry::Revolved {
                start_angle_degrees,
                sweep_degrees,
                segments,
                ..
            } => {
                num(ui, label("Start angle", "起始角"), start_angle_degrees, "°");
                num(ui, label("Sweep angle", "扫掠角"), sweep_degrees, "°");
                ui.label(label("Segments", "分段数"));
                ui.add(DragValue::new(segments).range(4..=64));
                ui.end_row();
            }
        }
    }

    pub(super) fn curtain_wall_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::curtain_wall::CurtainWallSpec,
    ) {
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        num(ui, label("Start X", "起点 X"), &mut spec.start.x, " m");
        num(ui, label("Start Y", "起点 Y"), &mut spec.start.y, " m");
        num(ui, label("End X", "终点 X"), &mut spec.end.x, " m");
        num(ui, label("End Y", "终点 Y"), &mut spec.end.y, " m");
        num(
            ui,
            label("Bottom offset", "底部偏移"),
            &mut spec.bottom_offset,
            " m",
        );
        num(ui, label("Height", "高度"), &mut spec.height, " m");
        ui.label(label("Columns", "列数"));
        ui.add(
            DragValue::new(&mut spec.column_count).range(1..=crate::curtain_wall::MAX_DIVISIONS),
        );
        ui.end_row();
        ui.label(label("Rows", "行数"));
        ui.add(DragValue::new(&mut spec.row_count).range(1..=crate::curtain_wall::MAX_DIVISIONS));
        ui.end_row();
        num(
            ui,
            label("Boundary frame width", "边框宽度"),
            &mut spec.boundary_frame.width_m,
            " m",
        );
        num(
            ui,
            label("Boundary frame depth", "边框深度"),
            &mut spec.boundary_frame.depth_m,
            " m",
        );
        num(
            ui,
            label("Mullion width", "竖梃宽度"),
            &mut spec.mullion.width_m,
            " m",
        );
        num(
            ui,
            label("Mullion depth", "竖梃深度"),
            &mut spec.mullion.depth_m,
            " m",
        );
        num(
            ui,
            label("Transom width", "横梃宽度"),
            &mut spec.transom.width_m,
            " m",
        );
        num(
            ui,
            label("Transom depth", "横梃深度"),
            &mut spec.transom.depth_m,
            " m",
        );
        num(
            ui,
            label("Glass thickness", "玻璃厚度"),
            &mut spec.panel_thickness_m,
            " m",
        );
        ui.label(label("Corner mullion", "角部竖梃"));
        ui.horizontal(|ui| {
            ui.selectable_value(
                &mut spec.corner_mullion,
                crate::curtain_wall::CornerMullion::None,
                label("Standard", "标准角柱"),
            );
            ui.selectable_value(
                &mut spec.corner_mullion,
                crate::curtain_wall::CornerMullion::MiterGlass,
                label("Miter glass", "拼缝玻璃"),
            );
        });
        ui.end_row();
    }
    pub(super) fn lamp_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::lamp::LampSpec,
        namespace: &str,
        id: u64,
    ) {
        let label = |en: &'static str, zh: &'static str| {
            if language == UiLanguage::SimplifiedChinese {
                zh
            } else {
                en
            }
        };
        let num = |ui: &mut Ui, text: &str, value: &mut f64, suffix: &str| {
            ui.label(text);
            ui.add(DragValue::new(value).speed(0.01).suffix(suffix));
            ui.end_row();
        };
        let is_linear = matches!(spec.fixture, crate::lamp::LampFixture::LinearPendant { .. });
        ui.label(label("Fixture type", "灯具类型"));
        ui.horizontal(|ui| {
            if ui
                .selectable_label(!is_linear, label("Round pendant", "圆形吊灯"))
                .clicked()
                && is_linear
            {
                spec.fixture = crate::lamp::LampFixture::default();
            }
            if ui
                .selectable_label(is_linear, label("Linear pendant", "条形吊灯"))
                .clicked()
                && !is_linear
            {
                spec.fixture = crate::lamp::LampFixture::LinearPendant {
                    length_m: 1.6,
                    width_m: 0.25,
                    body_height_m: 0.16,
                    suspension_m: 0.6,
                    stem_diameter_m: 0.02,
                    canopy_diameter_m: 0.12,
                    canopy_height_m: 0.03,
                };
            }
        });
        ui.end_row();
        num(
            ui,
            label("Position X", "位置 X"),
            &mut spec.position.x,
            " m",
        );
        num(
            ui,
            label("Position Y", "位置 Y"),
            &mut spec.position.y,
            " m",
        );
        num(
            ui,
            label("Position Z (relative)", "位置 Z（相对楼层）"),
            &mut spec.position.z,
            " m",
        );
        num(
            ui,
            label("Rotation", "旋转角"),
            &mut spec.rotation_degrees,
            "°",
        );
        match &mut spec.fixture {
            crate::lamp::LampFixture::RoundPendant {
                diameter_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                num(ui, label("Body diameter", "灯体直径"), diameter_m, " m");
                num(ui, label("Body height", "灯体高度"), body_height_m, " m");
                num(
                    ui,
                    label("Suspension length", "吊杆长度"),
                    suspension_m,
                    " m",
                );
                num(
                    ui,
                    label("Stem diameter", "吊杆直径"),
                    stem_diameter_m,
                    " m",
                );
                num(
                    ui,
                    label("Canopy diameter", "顶盘直径"),
                    canopy_diameter_m,
                    " m",
                );
                num(
                    ui,
                    label("Canopy height", "顶盘高度"),
                    canopy_height_m,
                    " m",
                );
            }
            crate::lamp::LampFixture::LinearPendant {
                length_m,
                width_m,
                body_height_m,
                suspension_m,
                stem_diameter_m,
                canopy_diameter_m,
                canopy_height_m,
            } => {
                num(ui, label("Body length", "灯体长度"), length_m, " m");
                num(ui, label("Body width", "灯体宽度"), width_m, " m");
                num(ui, label("Body height", "灯体高度"), body_height_m, " m");
                num(
                    ui,
                    label("Suspension length", "吊杆长度"),
                    suspension_m,
                    " m",
                );
                num(
                    ui,
                    label("Stem diameter", "吊杆直径"),
                    stem_diameter_m,
                    " m",
                );
                num(
                    ui,
                    label("Canopy diameter", "顶盘直径"),
                    canopy_diameter_m,
                    " m",
                );
                num(
                    ui,
                    label("Canopy height", "顶盘高度"),
                    canopy_height_m,
                    " m",
                );
            }
        }
        ui.label(label("Light switch", "灯光开关"));
        ui.checkbox(&mut spec.is_on, label("On", "开启"));
        ui.end_row();
        num(
            ui,
            label("Luminous flux", "光通量"),
            &mut spec.luminous_flux_lm,
            " lm",
        );
        ui.label(label("Light RGB", "灯光颜色 RGB"));
        ui.horizontal(|ui| {
            for (channel, ch) in ["R", "G", "B"].into_iter().zip(&mut spec.light_rgb) {
                ui.push_id((namespace, id, channel), |ui| {
                    ui.label(channel);
                    ui.add(DragValue::new(ch).range(0..=255));
                });
            }
        });
        ui.end_row();
        ui.label(label("Lighting", "光照求解"));
        ui.label(label(
            "Stored light intent only; no illuminance or shadow calculation",
            "仅保存灯光意图，不计算照度或阴影",
        ));
        ui.end_row();
    }
    pub(super) fn railing_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut crate::railing::RailingSpec,
    ) {
        Self::number(ui, language, "Start X", &mut spec.start.x);
        Self::number(ui, language, "Start Y", &mut spec.start.y);
        Self::number(ui, language, "End X", &mut spec.end.x);
        Self::number(ui, language, "End Y", &mut spec.end.y);
        Self::number(ui, language, "Height", &mut spec.height);
        Self::number(ui, language, "Bottom offset", &mut spec.bottom_offset);
        Self::number(ui, language, "Maximum post spacing", &mut spec.post_spacing);
        Self::number(ui, language, "Post width", &mut spec.post_width);
        Self::number(ui, language, "Post depth", &mut spec.post_depth);
        Self::number(ui, language, "Rail width", &mut spec.rail_width);
        Self::number(ui, language, "Rail height", &mut spec.rail_height);
        for (index, height) in spec.rail_top_heights.iter_mut().enumerate() {
            Self::number(
                ui,
                language,
                &format!("{} {}", language.translate("Rail top height"), index + 1),
                height,
            );
        }
        ui.label(language.translate("Intermediate rails"));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    spec.rail_top_heights.len() < crate::railing::MAX_INTERMEDIATE_RAILS,
                    Button::new("+"),
                )
                .clicked()
            {
                let previous = spec.rail_top_heights.last().copied().unwrap_or(0.);
                spec.rail_top_heights.push((previous + spec.height) / 2.);
            }
            if ui
                .add_enabled(!spec.rail_top_heights.is_empty(), Button::new("−"))
                .clicked()
            {
                spec.rail_top_heights.pop();
            }
        });
        ui.end_row();
    }
    pub(super) fn open_drafting_parameters(&mut self, name: &str) -> bool {
        let p = self.plan_center;
        use crate::annotation::{AnnotationGeometry, AnnotationSpec};
        let annotation = match name {
            "Dimension" => Some(AnnotationGeometry::Linear {
                start: p,
                end: Point::new(p.x + 3., p.y),
                axis_degrees: 0.,
                offset_m: 0.5,
                source: None,
            }),
            "Level Dimension" => Some(AnnotationGeometry::Level {
                position: p,
                elevation_m: self
                    .host
                    .document
                    .editor
                    .project
                    .elevation(self.host.document.editor.story),
                datum_m: 0.,
            }),
            "Radial Dimension" => Some(AnnotationGeometry::Radial {
                center: p,
                radius_m: 1.,
                angle_degrees: 30.,
            }),
            "Angle Dimension" => Some(AnnotationGeometry::Angular {
                center: p,
                start_angle_degrees: 0.,
                end_angle_degrees: 90.,
                clockwise: false,
                arc_radius_m: 1.,
            }),
            "Label" => Some(AnnotationGeometry::Label {
                position: p,
                anchor: Point::new(p.x - 1., p.y - 1.),
                text: self.language.translate("Label").into(),
            }),
            _ => None,
        };
        if let Some(geometry) = annotation {
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Annotation {
                        spec: AnnotationSpec {
                            geometry,
                            ..Default::default()
                        },
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Opening" {
            let mut spec = crate::void_opening::VoidOpeningSpec::default();
            spec.position[0] = p.x;
            spec.position[1] = p.y;
            self.open_element_creation(Shape::VoidOpening { spec });
            return true;
        }
        if name == "Wall End" {
            let mut spec = crate::wall_end::WallEndSpec::default();
            spec.position = p;
            self.open_element_creation(Shape::WallEnd { spec });
            return true;
        }
        if name == "Corner-Window" {
            let mut spec = crate::corner_window::CornerWindowSpec::default();
            spec.corner = p;
            self.open_element_creation(Shape::CornerWindow { spec });
            return true;
        }
        if name == "Skylight" {
            let mut spec = crate::skylight::SkylightSpec::default();
            spec.center = p;
            self.open_element_creation(Shape::Skylight { spec });
            return true;
        }
        if name == "Mesh" {
            let mut spec = crate::mesh_element::MeshSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Mesh { spec });
            return true;
        }
        if name == "Shell" {
            let mut spec = crate::shell_element::ShellSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Shell { spec });
            return true;
        }
        if name == "Curtain Wall" {
            let mut spec = crate::curtain_wall::CurtainWallSpec::default();
            spec.start = p;
            spec.end = Point::new(p.x + 6., p.y);
            self.open_element_creation(Shape::CurtainWall { spec });
            return true;
        }
        if name == "Lamp" {
            let mut spec = crate::lamp::LampSpec::default();
            spec.position.x = p.x;
            spec.position.y = p.y;
            self.open_element_creation(Shape::Lamp { spec });
            return true;
        }
        if name == "Morph" {
            let mut spec = crate::morph::MorphSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Morph { spec });
            return true;
        }
        if name == "Grid Element" {
            let mut spec = crate::grid_element::GridElementSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::GridElement { spec },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Spline" {
            let mut spec = crate::spline::SplineSpec::default();
            spec.translate_unchecked(p);
            self.open_element_creation(Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Spline { spec },
                    style: Default::default(),
                    source_identity: None,
                },
            });
            return true;
        }
        if name == "Railing" {
            let mut spec = crate::railing::RailingSpec::default();
            spec.start = p;
            spec.end = Point::new(p.x + 3., p.y);
            self.open_element_creation(Shape::Railing { spec });
            return true;
        }
        let geometry = match name {
            "Text" => DraftingGeometry::Text {
                position: p,
                text: self.language.translate("Text").into(),
                height: 0.3,
                angle_degrees: 0.,
                width_factor: 1.,
            },
            "Line" => DraftingGeometry::Path {
                points: vec![p, Point::new(p.x + 2., p.y)],
                arcs: vec![],
            },
            "Arc / Circle" => DraftingGeometry::Path {
                points: vec![
                    Point::new(p.x + 1., p.y),
                    Point::new(p.x - 1., p.y),
                    Point::new(p.x + 1., p.y),
                ],
                arcs: vec![
                    Some(crate::model::ArcSegment {
                        radius: 1.,
                        clockwise: false,
                        large_arc: false,
                    });
                    2
                ],
            },
            "Fill" => DraftingGeometry::Fill {
                rings: vec![vec![
                    p,
                    Point::new(p.x + 2., p.y),
                    Point::new(p.x + 2., p.y + 2.),
                    Point::new(p.x, p.y + 2.),
                ]],
            },
            "Hotspot" => DraftingGeometry::Point { position: p },
            _ => return false,
        };
        self.open_element_creation(Shape::Drafting {
            spec: DraftingSpec {
                geometry,
                style: DraftingStyle {
                    fill_rgb: (name == "Fill").then_some([190, 200, 210]),
                    ..Default::default()
                },
                source_identity: None,
            },
        });
        true
    }
    fn open_element_creation(&mut self, shape: Shape) {
        if matches!(shape, Shape::Drafting { .. })
            && matches!(self.view, View::Model | View::Figure(_))
        {
            // Two-dimensional document elements need a visible creation result.
            // Reuse normal plan navigation without changing worksheet scope.
            self.dispatch_workbench(crate::workbench::WorkbenchCommand::Plan);
        }
        self.finish_measurement();
        self.drafting_ui.active = None;
        self.preview_tool = None;
        self.host.document.editor.set_tool(Tool::Select);
        let element = self.host.document.editor.creation_candidate(
            self.host.document.editor.material,
            crate::layers::ElementLayer(crate::layers::ARCHICAD_LAYER),
            shape,
        );
        self.element_creation = Some(ElementCreationDraft {
            context: self.host.context(),
            element,
            error: String::new(),
        });
    }

    pub(super) fn confirm_drafting_parameters(&mut self) -> Result<u64, String> {
        let draft = self
            .element_creation
            .as_ref()
            .ok_or("No element creation draft")?;
        let id = draft.element.id;
        self.host.dispatch(
            draft.context,
            crate::application_host::HostCommand::Apply {
                request_id: storage::new_document_identity(),
                commands: vec![crate::command::ModelCommand::AddElement {
                    element: draft.element.clone(),
                }],
            },
        )?;
        self.host.document.editor.set_selection(vec![id]);
        self.element_creation = None;
        self.host.document.editor.status = self.language.translate("Element created").into();
        Ok(id)
    }

    pub(super) fn drafting_parameters_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.element_creation.take() else {
            return;
        };
        let mut create = false;
        let mut cancel = false;
        let modal = Modal::new(Id::new("toolbox_drafting_parameters")).show(ctx, |ui| {
            ui.set_min_width(470.);
            ui.heading(format!(
                "{} · {}",
                self.language.translate("Create"),
                self.language.translate(draft.element.kind())
            ));
            ScrollArea::vertical().max_height(560.).show(ui, |ui| {
                Self::element_fields(
                    ui,
                    &mut draft.element,
                    &self.host.document.editor.project.stories,
                    "toolbox_create",
                    self.language,
                    &self.host.document.editor.project.surfaces,
                    None,
                    Some(&self.host.document.editor.project),
                );
            });
            if !draft.error.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &draft.error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                create = ui.button(self.language.translate("Create")).clicked();
                cancel = ui.button(self.language.translate("Cancel")).clicked();
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        self.element_creation = Some(draft);
        if create
            && let Err(error) = self.confirm_drafting_parameters()
            && let Some(draft) = &mut self.element_creation
        {
            draft.error = error;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbox_parameters_create_and_cmd_t_inspect_shared_drafting() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut app = AtelierApp::from_renderer(None, "Toolbox test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        for name in [
            "Text",
            "Line",
            "Arc / Circle",
            "Fill",
            "Hotspot",
            "Railing",
            "Morph",
            "Lamp",
            "Curtain Wall",
            "Opening",
            "Wall End",
            "Corner-Window",
            "Skylight",
            "Mesh",
            "Shell",
            "Spline",
            "Grid Element",
            "Dimension",
            "Level Dimension",
            "Radial Dimension",
            "Angle Dimension",
            "Label",
        ] {
            let before = app.host.document.editor.project.clone();
            app.view = View::Model;
            let revision = app.host.document.editor.revision;
            app.activate_named_tool(name);
            assert!(
                matches!(app.view, View::Plan)
                    || matches!(
                        name,
                        "Railing"
                            | "Morph"
                            | "Lamp"
                            | "Curtain Wall"
                            | "Opening"
                            | "Wall End"
                            | "Corner-Window"
                            | "Skylight"
                            | "Mesh"
                            | "Shell"
                    ),
                "{name}"
            );
            assert_eq!(app.host.document.editor.revision, revision);
            assert!(app.preview_tool.is_none());
            assert!(app.element_creation.is_some(), "{name}");
            assert_eq!(app.host.document.editor.project, before);
            let id = app.confirm_drafting_parameters().expect(name);
            assert_eq!(app.host.document.editor.selection_ids(), vec![id]);
            assert!(app.element_creation.is_none());
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 900.))),
                    focused: true,
                    events: vec![
                        Event::ModifiersChanged(Modifiers::COMMAND),
                        Event::Key {
                            key: Key::T,
                            physical_key: Some(Key::T),
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::COMMAND,
                        },
                    ],
                    ..Default::default()
                },
                |ui| {
                    app.shortcuts(ui.ctx());
                    app.element_settings_dialog(ui.ctx());
                },
            );
            output.textures_delta.clear();
            assert_eq!(
                app.element_settings.as_ref().map(|e| e.id),
                Some(id),
                "Cmd+T {name}"
            );
            assert!(if name == "Curtain Wall" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::CurtainWall { .. }
                )
            } else if name == "Opening" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::VoidOpening { .. }
                )
            } else if name == "Wall End" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::WallEnd { .. }
                )
            } else if name == "Corner-Window" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::CornerWindow { .. }
                )
            } else if name == "Skylight" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Skylight { .. }
                )
            } else if name == "Mesh" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Mesh { .. }
                )
            } else if name == "Shell" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Shell { .. }
                )
            } else if name == "Lamp" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Lamp { .. }
                )
            } else if name == "Morph" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Morph { .. }
                )
            } else if name == "Railing" {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Railing { .. }
                )
            } else {
                matches!(
                    app.element_settings.as_ref().unwrap().shape,
                    Shape::Drafting { .. }
                )
            });
            app.element_settings = None;
            // A second physical shortcut must release the first key and the
            // closed dialog's focus before opening the next selected element.
            let mut released = ctx.run_ui(
                RawInput {
                    events: vec![
                        Event::Key {
                            key: Key::T,
                            physical_key: Some(Key::T),
                            pressed: false,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        },
                        Event::ModifiersChanged(Modifiers::NONE),
                    ],
                    ..Default::default()
                },
                |ui| app.element_settings_dialog(ui.ctx()),
            );
            released.textures_delta.clear();
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Undo,
                )
                .unwrap();
            assert_eq!(app.host.document.editor.project, before);
            app.host
                .dispatch(
                    app.host.context(),
                    crate::application_host::HostCommand::Redo,
                )
                .unwrap();
            assert!(
                app.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .any(|e| e.id == id)
            );
        }
    }

    #[test]
    fn parameter_draft_rejects_intervening_model_changes_and_cancel_is_inert() {
        let mut app = AtelierApp::from_renderer(None, "Toolbox test".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        let before = app.host.document.editor.project.clone();
        app.activate_named_tool("Text");
        app.activate_named_tool("Arrow");
        assert!(app.element_creation.is_none());
        assert_eq!(app.host.document.editor.project, before);
        app.activate_named_tool("Text");
        app.host
            .document
            .editor
            .place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
            .unwrap();
        let changed = app.host.document.editor.project.clone();
        assert!(app.confirm_drafting_parameters().is_err());
        assert_eq!(app.host.document.editor.project, changed);
        assert!(app.element_creation.is_some());
    }
}
