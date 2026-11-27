//! Cubic-chain parameter drafts over the existing properties transaction.
//! Shared endpoints stay exact; generated display polylines are never edited.
use super::*;
use crate::spline::{MAX_SEGMENTS, SplineSpec};

fn caption(language: UiLanguage, english: &'static str, chinese: &'static str) -> &'static str {
    if language == UiLanguage::SimplifiedChinese {
        chinese
    } else {
        english
    }
}

fn point(ui: &mut Ui, name: &str, value: &mut Point) -> bool {
    let mut changed = false;
    for (axis, coordinate) in [("X", &mut value.x), ("Y", &mut value.y)] {
        let label = ui.label(format!("{name} {axis}"));
        changed |= ui
            .add(DragValue::new(coordinate).speed(0.01).suffix(" m"))
            .labelled_by(label.id)
            .changed();
        ui.end_row();
    }
    changed
}

fn set_node(spec: &mut SplineSpec, index: usize, node: usize, value: Point) {
    let count = spec.segments.len();
    match node {
        0 => {
            spec.segments[index].start = value;
            if index > 0 {
                spec.segments[index - 1].end = value;
            } else if spec.closed {
                spec.segments[count - 1].end = value;
            }
        }
        1 => spec.segments[index].control1 = value,
        2 => spec.segments[index].control2 = value,
        3 => {
            spec.segments[index].end = value;
            if index + 1 < count {
                spec.segments[index + 1].start = value;
            } else if spec.closed {
                spec.segments[0].start = value;
            }
        }
        _ => unreachable!("A cubic segment has four controls"),
    }
}

fn set_closed(spec: &mut SplineSpec, closed: bool) {
    spec.closed = closed;
    if closed && let Some(first) = spec.segments.first() {
        let start = first.start;
        spec.segments.last_mut().unwrap().end = start;
    }
}

fn split_segment(spec: &mut SplineSpec, index: usize) -> bool {
    if index >= spec.segments.len() || spec.segments.len() >= MAX_SEGMENTS {
        return false;
    }
    let parts = spec.segments[index].split();
    spec.segments.splice(index..=index, parts);
    true
}

fn remove_segment(spec: &mut SplineSpec, index: usize) -> bool {
    if spec.segments.len() <= 1 || index >= spec.segments.len() {
        return false;
    }
    spec.segments.remove(index);
    let count = spec.segments.len();
    if index > 0 && index < count {
        spec.segments[index].start = spec.segments[index - 1].end;
    }
    if spec.closed {
        if index == 0 {
            spec.segments[0].start = spec.segments[count - 1].end;
        } else {
            let first = spec.segments[0].start;
            spec.segments[count - 1].end = first;
        }
    }
    true
}

impl AtelierApp {
    pub(super) fn spline_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut SplineSpec,
        namespace: &str,
        id: u64,
    ) {
        let label = |en, zh| caption(language, en, zh);
        ui.label(label("Spline method", "样条方法"));
        ui.label("cubic_bezier");
        ui.end_row();
        ui.label(label("Closed chain", "闭合曲线"));
        let mut closed = spec.closed;
        if ui
            .checkbox(&mut closed, "")
            .on_hover_text(label(
                "Closing joins the last endpoint to the first start point.",
                "闭合时，将末段终点连接到首段起点。",
            ))
            .changed()
        {
            set_closed(spec, closed);
        }
        ui.end_row();
        ui.label(label("Cubic segments", "三次曲线段数"));
        ui.label(format!("{} / {MAX_SEGMENTS}", spec.segments.len()));
        ui.end_row();
        let mut action = None;
        ui.collapsing(label("Spline control points", "样条控制点"), |ui| {
            for index in 0..spec.segments.len() {
                ui.push_id(("spline_segment", namespace, id, index), |ui| {
                    ui.label(format!("{} {}", label("Segment", "曲线段"), index + 1));
                    Grid::new("points").num_columns(2).show(ui, |ui| {
                        let names = [label("Start", "起点"), label("First control", "控制点一"), label("Second control", "控制点二"), label("End", "终点")];
                        let mut controls = spec.segments[index].controls();
                        for node in 0..4 {
                            if point(ui, names[node], &mut controls[node]) { set_node(spec, index, node, controls[node]); }
                        }
                    });
                    ui.horizontal(|ui| {
                        if ui.add_enabled(spec.segments.len() < MAX_SEGMENTS, Button::new(label("Split segment", "拆分此段")))
                            .on_hover_text(label("Adds a segment while preserving the curve.", "增加一段，并保持原曲线形状。")).clicked() { action = Some((index, true)); }
                        if ui.add_enabled(spec.segments.len() > 1, Button::new(label("Delete segment", "删除此段")))
                            .on_hover_text(label("Joins the following start to the preceding endpoint; the curve changes.", "删除后连接相邻端点，曲线形状会改变。")).clicked() { action = Some((index, false)); }
                    });
                });
            }
        });
        ui.end_row();
        if let Some((index, split)) = action {
            if split {
                split_segment(spec, index);
            } else {
                remove_segment(spec, index);
            }
        }
        match spec.snapshot() {
            Ok(snapshot) => {
                ui.label(label("Estimated length", "估计曲线长度"));
                ui.label(format!("{:.6} m", snapshot.length_m));
                ui.end_row();
                ui.label(label("Numerical error allowance", "数值误差范围"));
                ui.label(format!("± {:.6} m", snapshot.length_error_bound_m))
                    .on_hover_text(label(
                        "Numerical estimate, not exact arc length.",
                        "数值估计，并非精确弧长。",
                    ));
                ui.end_row();
            }
            Err(reason) => {
                ui.label(label("Spline parameters", "样条参数"));
                ui.colored_label(
                    Color32::RED,
                    label(
                        "Invalid controls; check the values before applying.",
                        "控制点无效，请检查数值后应用。",
                    ),
                )
                .on_hover_text(reason);
                ui.end_row();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spline_parameter_edits_keep_shared_endpoints_and_closure() {
        let mut spec = SplineSpec::default();
        assert!(split_segment(&mut spec, 0));
        set_node(&mut spec, 0, 3, Point::new(2., 1.));
        assert_eq!(spec.segments[1].start, Point::new(2., 1.));
        set_node(&mut spec, 1, 0, Point::new(1., 1.));
        assert_eq!(spec.segments[0].end, Point::new(1., 1.));
        set_closed(&mut spec, true);
        set_node(&mut spec, 1, 3, Point::new(-1., 0.));
        assert_eq!(spec.segments[0].start, Point::new(-1., 0.));
        set_node(&mut spec, 0, 0, Point::new(-2., 0.));
        assert_eq!(spec.segments[1].end, Point::new(-2., 0.));
        spec.snapshot().unwrap();
        assert!(remove_segment(&mut spec, 0));
        assert_eq!(spec.segments[0].start, spec.segments[0].end);
        spec.snapshot().unwrap();
        assert!(!remove_segment(&mut spec, 0));
    }

    #[test]
    fn adding_segments_preserves_the_curve_and_removing_a_middle_segment_keeps_the_chain() {
        let mut spec = SplineSpec::default();
        let original = spec.segments[0];
        assert!(split_segment(&mut spec, 0));
        for step in 0..=20 {
            let t = f64::from(step) / 20.;
            let actual = if t <= 0.5 {
                spec.segments[0].evaluate(2. * t).unwrap()
            } else {
                spec.segments[1].evaluate(2. * t - 1.).unwrap()
            };
            assert!(actual.distance(original.evaluate(t).unwrap()) < 1e-12);
        }
        assert!(split_segment(&mut spec, 1));
        assert!(remove_segment(&mut spec, 1));
        assert_eq!(spec.segments[0].end, spec.segments[1].start);
        spec.snapshot().unwrap();
    }
}
