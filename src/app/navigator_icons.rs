//! Original navigator map glyphs and compact map-tab presentation.
//! Shared 24-unit geometry serves navigator tabs and existing tree/tool icons.
use super::*;

type Path = &'static [[f32; 2]];

const ICON_0: &[Path] = &[
    &[
        [2.5, 20.0],
        [2.5, 10.0],
        [8.5, 3.5],
        [17.0, 5.2],
        [22.0, 11.5],
        [22.0, 20.0],
        [2.5, 20.0],
    ],
    &[[2.5, 10.0], [12.5, 11.5], [22.0, 11.5]],
    &[[8.5, 3.5], [12.5, 11.5], [12.5, 20.0]],
];

const ICON_1: &[Path] = &[
    &[
        [2.0, 2.0],
        [22.0, 2.0],
        [22.0, 22.0],
        [2.0, 22.0],
        [2.0, 2.0],
    ],
    &[
        [5.0, 18.5],
        [5.0, 11.0],
        [10.0, 6.0],
        [16.0, 7.5],
        [19.0, 12.0],
        [19.0, 18.5],
        [5.0, 18.5],
    ],
    &[[5.0, 11.0], [12.5, 12.0], [19.0, 12.0]],
    &[[10.0, 6.0], [12.5, 12.0], [12.5, 18.5]],
];

const ICON_2: &[Path] = &[
    &[
        [2.5, 20.5],
        [2.5, 8.0],
        [9.0, 2.5],
        [9.0, 15.0],
        [2.5, 20.5],
        [22.0, 20.5],
        [22.0, 7.5],
        [9.0, 7.5],
    ],
    &[[14.0, 20.5], [14.0, 15.5], [22.0, 15.5]],
    &[[14.0, 18.0], [22.0, 18.0]],
];

const ICON_3: &[Path] = &[
    &[
        [3.0, 2.5],
        [16.0, 2.5],
        [16.0, 16.0],
        [3.0, 16.0],
        [3.0, 2.5],
    ],
    &[[5.5, 6.5], [13.5, 6.5]],
    &[
        [18.5, 5.5],
        [19.0, 5.5],
        [19.0, 19.0],
        [6.0, 19.0],
        [6.0, 18.0],
    ],
    &[
        [21.5, 8.5],
        [22.0, 8.5],
        [22.0, 22.0],
        [9.0, 22.0],
        [9.0, 21.0],
    ],
];

pub(super) fn paint(painter: &Painter, rect: Rect, name: &str, color: Color32) -> bool {
    let paths = match name {
        "Project Map" => ICON_0,
        "View Map" => ICON_1,
        "Layout Book" => ICON_2,
        "Publisher" => ICON_3,
        _ => return false,
    };
    let side = rect.width().min(rect.height());
    let origin = rect.center() - egui::vec2(side, side) * 0.5;
    let stroke = Stroke::new(1.3, color);
    for path in paths {
        painter.add(egui::Shape::line(
            path.iter()
                .map(|point| origin + egui::vec2(point[0], point[1]) * (side / 24.0))
                .collect(),
            stroke,
        ));
    }
    true
}

pub(super) fn tab(ui: &mut Ui, name: &str, tip: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(30.0, 28.0), Sense::click());
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Button, response.enabled(), selected, tip)
    });
    let fill = if response.is_pointer_button_down_on() {
        Some(Color32::from_rgb(91, 92, 91))
    } else if selected {
        Some(Color32::from_rgb(112, 113, 113))
    } else if response.hovered() {
        Some(Color32::from_rgb(72, 73, 73))
    } else {
        None
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(0.5),
            4.0,
            Stroke::new(1.0, Color32::from_rgb(174, 170, 164)),
            StrokeKind::Inside,
        );
    }
    let color = if selected || response.hovered() {
        Color32::from_rgb(239, 232, 223)
    } else {
        Color32::from_rgb(206, 201, 195)
    };
    let glyph = Rect::from_center_size(rect.center(), egui::vec2(19.0, 19.0));
    if !paint(ui.painter(), glyph, name, color) {
        AtelierApp::paint_tool_icon(ui.painter(), glyph, name, color);
    }
    response.on_hover_text(tip)
}

pub(super) fn separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(3.0, 22.0), Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.center().x, rect.top() + 3.0),
            egui::pos2(rect.center().x, rect.bottom() - 3.0),
        ],
        Stroke::new(1.0, Color32::from_rgb(83, 84, 83)),
    );
}
