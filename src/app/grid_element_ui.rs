//! Native grid-axis parameter drafts. The existing properties transaction owns
//! confirmation, validation and history; no generated circles or text are saved.
use super::*;
use crate::grid_element::GridElementSpec;

fn caption(language: UiLanguage, en: &'static str, zh: &'static str) -> &'static str {
    if language == UiLanguage::SimplifiedChinese {
        zh
    } else {
        en
    }
}
fn number(ui: &mut Ui, label: &str, value: &mut f64) {
    let label = ui.label(label);
    ui.add(DragValue::new(value).speed(0.01).suffix(" m"))
        .labelled_by(label.id);
    ui.end_row();
}
impl AtelierApp {
    pub(super) fn grid_element_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut GridElementSpec,
        namespace: &str,
        id: u64,
    ) {
        let label = |en, zh| caption(language, en, zh);
        for (name, point) in [
            (label("Start", "起点"), &mut spec.start),
            (label("End", "终点"), &mut spec.end),
        ] {
            number(ui, &format!("{name} X"), &mut point.x);
            number(ui, &format!("{name} Y"), &mut point.y);
        }
        let title = ui.label(label("Grid label", "轴号"));
        ui.add(
            TextEdit::singleline(&mut spec.label)
                .id(Id::new(("grid_label", namespace, id)))
                .char_limit(crate::grid_element::MAX_LABEL_CHARS)
                .desired_width(180.),
        )
        .labelled_by(title.id);
        ui.end_row();
        ui.label(label("Start marker", "起点轴号标记"));
        ui.checkbox(&mut spec.marker_start, "");
        ui.end_row();
        ui.label(label("End marker", "终点轴号标记"));
        ui.checkbox(&mut spec.marker_end, "");
        ui.end_row();
        number(
            ui,
            label("Marker radius", "轴号圆圈半径"),
            &mut spec.radius_m,
        );
        number(
            ui,
            label("Label text height", "轴号文字高度"),
            &mut spec.text_height_m,
        );
        ui.label(label("Line pattern", "线型"));
        ui.label(label("Solid", "实线"));
        ui.end_row();
        if let Ok(snapshot) = spec.snapshot() {
            ui.label(label("Axis length between centers", "轴线中心间长度"));
            ui.label(format!("{:.6} m", snapshot.baseline_length_m));
            ui.end_row();
            ui.label(label("Visible axis length", "可见轴线长度"));
            ui.label(format!("{:.6} m", snapshot.visible_axis_length_m));
            ui.end_row();
        }
    }
}
