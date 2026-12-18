//! Optional automatic architectural dimension tiers outside an orthogonal
//! plan grid. Everything is appended to the immutable captured scene, so the
//! switch-off path stays byte-identical. Model coordinates are view metres;
//! paper millimetres are converted through the saved drawing scale.
use super::{Layout, LayoutSource, Primitive, Scene, project_to_view, saved_view};
use crate::drafting::DraftingGeometry;
use crate::model::{Project, Shape};

const LINE_WIDTH_MM: f64 = 0.13;
const COLOR: [u8; 3] = [0, 0, 0];
const TEXT_MM: f64 = 2.5;
const INNER_MM: f64 = 7.0;
const OUTER_MM: f64 = 14.0;
const TICK_MM: f64 = 1.4;
const EDGE_GAP_MM: f64 = 1.2;
const CROP_MARGIN_MM: f64 = 1.5;
const TEXT_GAP_MM: f64 = 2.0;

#[derive(Clone, Copy)]
struct Axis {
    /// x for a vertical axis, y for a horizontal one, view metres.
    pos: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TierSide {
    Negative,
    Positive,
}

impl TierSide {
    /// +1 goes toward increasing view coordinates (top/right), -1 the other way.
    fn sign(self) -> f64 {
        match self {
            TierSide::Negative => -1.,
            TierSide::Positive => 1.,
        }
    }
}

pub fn append_grid_dimensions(
    project: &Project,
    layout: &Layout,
    scene: &mut Scene,
) -> Result<(), String> {
    let LayoutSource::SavedView { view_id } = layout.effective_source() else {
        return Ok(());
    };
    let view = saved_view(project, view_id)?;
    let angle = view.plan_options.orientation_degrees;
    let mut vertical = Vec::new();
    let mut horizontal = Vec::new();
    for element in &project.elements {
        if element.story != view.story || element.worksheet != view.worksheet {
            continue;
        }
        let Shape::Drafting { spec } = &element.shape else {
            continue;
        };
        let DraftingGeometry::GridElement { spec: grid } = &spec.geometry else {
            continue;
        };
        if grid.label.trim().is_empty() {
            continue;
        }
        let start = project_to_view(grid.start, angle);
        let end = project_to_view(grid.end, angle);
        let tolerance = 1e-2;
        if (start[0] - end[0]).abs() <= tolerance && (start[1] - end[1]).abs() > tolerance {
            vertical.push(Axis {
                pos: (start[0] + end[0]) * 0.5,
            });
        } else if (start[1] - end[1]).abs() <= tolerance && (start[0] - end[0]).abs() > tolerance {
            horizontal.push(Axis {
                pos: (start[1] + end[1]) * 0.5,
            });
        }
    }
    if vertical.len() < 2 && horizontal.len() < 2 {
        return Ok(());
    }
    let Some((bbox_min, bbox_max)) = content_bounds(scene) else {
        return Ok(());
    };
    if vertical.len() >= 2 {
        let mut axes = vertical;
        axes.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        dedupe(&mut axes);
        if axes.len() >= 2 {
            add_dimension_tier(scene, &axes, bbox_min, bbox_max, true)?;
        }
    }
    if horizontal.len() >= 2 {
        let mut axes = horizontal;
        axes.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        dedupe(&mut axes);
        if axes.len() >= 2 {
            add_dimension_tier(scene, &axes, bbox_min, bbox_max, false)?;
        }
    }
    Ok(())
}

fn dedupe(axes: &mut Vec<Axis>) {
    axes.dedup_by(|a, b| (a.pos - b.pos).abs() <= 1e-4);
}

fn content_bounds(scene: &Scene) -> Option<([f64; 2], [f64; 2])> {
    let mut min = [f64::INFINITY, f64::INFINITY];
    let mut max = [f64::NEG_INFINITY, f64::NEG_INFINITY];
    let mut seen = false;
    for primitive in &scene.primitives {
        if let Primitive::Path { rings, .. } = primitive {
            for ring in rings {
                for p in ring {
                    if !p[0].is_finite() || !p[1].is_finite() {
                        continue;
                    }
                    min[0] = min[0].min(p[0]);
                    min[1] = min[1].min(p[1]);
                    max[0] = max[0].max(p[0]);
                    max[1] = max[1].max(p[1]);
                    seen = true;
                }
            }
        }
    }
    seen.then_some((min, max))
}

/// Two tiers: adjacent axis spacing inside, overall extent outside. The chosen
/// side is the one with more room; tiers are clamped inside the saved crop.
fn add_dimension_tier(
    scene: &mut Scene,
    axes: &[Axis],
    bbox_min: [f64; 2],
    bbox_max: [f64; 2],
    vertical_axes: bool,
) -> Result<(), String> {
    let crop = scene.crop_m;
    let scale = f64::from(scene.scale);
    let mm = |value: f64| value * scale / 1000.;
    let paper_mm = |value: f64| value * 1000. / scale;
    let (space_neg, space_pos) = if vertical_axes {
        (bbox_min[1] - crop[1], crop[3] - bbox_max[1])
    } else {
        (bbox_min[0] - crop[0], crop[2] - bbox_max[0])
    };
    let side = if space_neg >= space_pos {
        TierSide::Negative
    } else {
        TierSide::Positive
    };
    let available = paper_mm(space_neg.max(space_pos)) - CROP_MARGIN_MM;
    if available < 6.0 {
        push_warning(
            scene,
            "Automatic grid dimensions were skipped: the saved crop leaves no room outside the drawing.",
        );
        return Ok(());
    }
    let (inner, outer) = if available >= OUTER_MM + 3.0 {
        (INNER_MM, OUTER_MM)
    } else {
        let inner = (available * 0.45).max(2.5);
        let outer = (available * 0.9).max(inner + 2.5);
        (inner, outer)
    };
    let base = if vertical_axes {
        if side == TierSide::Negative {
            bbox_min[1]
        } else {
            bbox_max[1]
        }
    } else if side == TierSide::Negative {
        bbox_min[0]
    } else {
        bbox_max[0]
    };
    let sign = side.sign();
    let line_at = |tier_mm: f64| base + sign * mm(tier_mm);
    let inner_line = line_at(inner);
    let outer_line = line_at(outer);
    let extension_start = base + sign * mm(EDGE_GAP_MM);
    let extension_end = line_at(outer + 2.0);
    let text_height = mm(TEXT_MM);
    let first = axes[0].pos;
    let last = axes[axes.len() - 1].pos;

    // Dimension lines span the outer axis centres.
    if vertical_axes {
        scene
            .primitives
            .push(path(vec![[first, inner_line], [last, inner_line]]));
        scene
            .primitives
            .push(path(vec![[first, outer_line], [last, outer_line]]));
        for (index, axis) in axes.iter().enumerate() {
            let edge = index == 0 || index + 1 == axes.len();
            scene.primitives.push(path(vec![
                [axis.pos, extension_start],
                [axis.pos, if edge { extension_end } else { inner_line }],
            ]));
            scene
                .primitives
                .push(slash(axis.pos, inner_line, mm(TICK_MM)));
            if edge {
                scene
                    .primitives
                    .push(slash(axis.pos, outer_line, mm(TICK_MM)));
            }
        }
        for pair in axes.windows(2) {
            let value = ((pair[1].pos - pair[0].pos) * 1000.).round() as i64;
            let text_y = inner_line - sign * mm(TEXT_GAP_MM);
            masked_text(
                scene,
                [(pair[0].pos + pair[1].pos) * 0.5, text_y],
                value.to_string(),
                text_height,
                0.,
            );
        }
        let total = ((last - first) * 1000.).round() as i64;
        let text_y = outer_line - sign * mm(TEXT_GAP_MM);
        masked_text(
            scene,
            [(first + last) * 0.5, text_y],
            total.to_string(),
            text_height,
            0.,
        );
    } else {
        scene
            .primitives
            .push(path(vec![[inner_line, first], [inner_line, last]]));
        scene
            .primitives
            .push(path(vec![[outer_line, first], [outer_line, last]]));
        for (index, axis) in axes.iter().enumerate() {
            let edge = index == 0 || index + 1 == axes.len();
            scene.primitives.push(path(vec![
                [extension_start, axis.pos],
                [if edge { extension_end } else { inner_line }, axis.pos],
            ]));
            scene
                .primitives
                .push(slash(inner_line, axis.pos, mm(TICK_MM)));
            if edge {
                scene
                    .primitives
                    .push(slash(outer_line, axis.pos, mm(TICK_MM)));
            }
        }
        for pair in axes.windows(2) {
            let value = ((pair[1].pos - pair[0].pos) * 1000.).round() as i64;
            let text_x = inner_line - sign * mm(TEXT_GAP_MM);
            masked_text(
                scene,
                [text_x, (pair[0].pos + pair[1].pos) * 0.5],
                value.to_string(),
                text_height,
                90.,
            );
        }
        let total = ((last - first) * 1000.).round() as i64;
        let text_x = outer_line - sign * mm(TEXT_GAP_MM);
        masked_text(
            scene,
            [text_x, (first + last) * 0.5],
            total.to_string(),
            text_height,
            90.,
        );
    }
    Ok(())
}

fn path(points: Vec<[f64; 2]>) -> Primitive {
    Primitive::Path {
        rings: vec![points],
        closed: false,
        line_rgb: COLOR,
        line_width_mm: LINE_WIDTH_MM,
        fill_rgb: None,
        clip_polygon_m: None,
    }
}

fn slash(x: f64, y: f64, half: f64) -> Primitive {
    path(vec![[x - half, y - half], [x + half, y + half]])
}

/// Dimension figures sit on a white mask so axis extension lines and the
/// dimension line itself never run through the digits.
fn masked_text(
    scene: &mut Scene,
    position_m: [f64; 2],
    value: String,
    height_m: f64,
    angle_degrees: f64,
) {
    let width = (value.chars().count() as f64 * 0.62 + 0.5) * height_m;
    let height = height_m * 1.3;
    let (half_w, half_h) = if angle_degrees.abs() > 45. {
        (height * 0.5, width * 0.5)
    } else {
        (width * 0.5, height * 0.5)
    };
    let [x, y] = position_m;
    scene.primitives.push(Primitive::Path {
        rings: vec![vec![
            [x - half_w, y - half_h],
            [x + half_w, y - half_h],
            [x + half_w, y + half_h],
            [x - half_w, y + half_h],
        ]],
        closed: true,
        line_rgb: [255, 255, 255],
        line_width_mm: 0.01,
        fill_rgb: Some([255, 255, 255]),
        clip_polygon_m: None,
    });
    scene
        .primitives
        .push(text(position_m, value, height_m, angle_degrees));
}

fn text(position_m: [f64; 2], value: String, height_m: f64, angle_degrees: f64) -> Primitive {
    Primitive::Text {
        position_m,
        text: value,
        height_m,
        angle_degrees,
        width_factor: 1.,
        anchor: crate::annotation::TextAnchor::Center,
        color: COLOR,
        clip_polygon_m: None,
    }
}

fn push_warning(scene: &mut Scene, message: &str) {
    if scene.warnings.len() < 64 && !scene.warnings.iter().any(|w| w == message) {
        scene.warnings.push(message.into());
    }
}
