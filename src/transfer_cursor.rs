//! In-canvas cursor glyphs for parameter transfer and drawing tools.
//!
//! These follow the app's proven pencil-cursor pattern: hide the OS cursor
//! (`CursorIcon::None`) and paint the tool glyph at the pointer every frame.
//! Unlike an OS cursor bitmap this is visible on every platform, tracks the
//! snap position, and shows up in screenshots.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferCursor {
    /// Eyedropper: pick up parameters.
    PickUp,
    /// Syringe: inject parameters.
    Inject,
}

const INK: Color32 = Color32::from_rgb(28, 32, 38);
const BODY: Color32 = Color32::from_rgb(240, 242, 246);
const LIQUID: Color32 = Color32::from_rgb(64, 190, 255);

fn halo_line(painter: &Painter, a: Pos2, b: Pos2, width: f32) {
    painter.line_segment([a, b], Stroke::new(width + 2.4, INK));
    painter.line_segment([a, b], Stroke::new(width, BODY));
}

/// Compact pipette with a tapered glass tube, collar and rounded rubber grip.
/// Its actual tip remains the pointer hotspot; blue liquid indicates a valid source.
pub fn paint_pick_up(painter: &Painter, pos: Pos2, primed: bool) {
    let axis = vec2(1., -1.).normalized();
    let across = vec2(1., 1.).normalized();
    let at = |length: f32, width: f32| pos + axis * length + across * width;
    let ink = Color32::from_rgb(45, 53, 60);
    let keyline = Color32::from_rgba_unmultiplied(255, 255, 255, 235);
    let tube = vec![
        at(0., 0.),
        at(4., -1.6),
        at(13., -1.6),
        at(13., 1.6),
        at(4., 1.6),
    ];
    painter.add(Shape::convex_polygon(
        tube.clone(),
        BODY,
        Stroke::new(2.4, keyline),
    ));
    painter.add(Shape::convex_polygon(tube, BODY, Stroke::new(0.9, ink)));
    // Capsule grip: a restrained solid silhouette instead of an oversized circle.
    let mut grip = Vec::with_capacity(26);
    for i in 0..=12 {
        let angle = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.;
        grip.push(at(18.5 + 2.8 * angle.cos(), 2.8 * angle.sin()));
    }
    for i in 0..=12 {
        let angle = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / 12.;
        grip.push(at(15. + 2.8 * angle.cos(), 2.8 * angle.sin()));
    }
    painter.add(Shape::convex_polygon(grip, ink, Stroke::new(0.8, keyline)));
    painter.line_segment([at(13., -3.4), at(13., 3.4)], Stroke::new(2.8, keyline));
    painter.line_segment([at(13., -3.4), at(13., 3.4)], Stroke::new(1.2, ink));
    if primed {
        // Keep liquid above the glass fill, inside the fine tube outline.
        painter.line_segment([at(4., 0.), at(10., 0.)], Stroke::new(1.4, LIQUID));
    }
}

/// Syringe with its needle tip at `pos`. `primed` fills the tip half of the
/// barrel with liquid.
pub fn paint_inject(painter: &Painter, pos: Pos2, primed: bool) {
    halo_line(painter, pos, pos + vec2(7., -7.), 1.3);
    // Hollow barrel: dark halo, white wall, dark interior.
    painter.line_segment(
        [pos + vec2(8., -8.), pos + vec2(19., -19.)],
        Stroke::new(8.6, INK),
    );
    painter.line_segment(
        [pos + vec2(8., -8.), pos + vec2(19., -19.)],
        Stroke::new(6., BODY),
    );
    painter.line_segment(
        [pos + vec2(9., -9.), pos + vec2(18., -18.)],
        Stroke::new(3.6, INK),
    );
    // Flange at the barrel base, plunger rod and head.
    halo_line(painter, pos + vec2(15.5, -4.5), pos + vec2(4.5, -15.5), 1.2);
    halo_line(painter, pos + vec2(20., -20.), pos + vec2(25., -25.), 1.6);
    halo_line(
        painter,
        pos + vec2(22.5, -27.5),
        pos + vec2(27.5, -22.5),
        2.,
    );
    // Keep the fill above the barrel walls and dark interior outline.
    if primed {
        let a = pos + vec2(10., -10.);
        let b = pos + vec2(14.5, -14.5);
        painter.line_segment([a, b], Stroke::new(4.2, INK));
        painter.line_segment([a, b], Stroke::new(2.8, LIQUID));
    }
}

/// AC29's simple crosshair for drawing tools, centred on the snap point.
pub fn paint_crosshair(painter: &Painter, pos: Pos2) {
    let inner = 1.5;
    let outer = 8.;
    for (a, b) in [
        (pos + vec2(0., -outer), pos + vec2(0., inner)),
        (pos + vec2(0., -inner), pos + vec2(0., outer)),
        (pos + vec2(-outer, 0.), pos + vec2(inner, 0.)),
        (pos + vec2(-inner, 0.), pos + vec2(outer, 0.)),
    ] {
        painter.line_segment([a, b], Stroke::new(2.2, INK));
        painter.line_segment([a, b], Stroke::new(1., BODY));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, RawInput};

    fn painted_shapes(paint: impl FnOnce(&Painter)) -> Vec<eframe::egui::epaint::ClippedShape> {
        let ctx = Context::default();
        let mut paint = Some(paint);
        let mut output = ctx.run_ui(RawInput::default(), |ui| {
            paint.take().expect("paint exactly once")(ui.painter());
        });
        output.textures_delta.clear();
        output.shapes
    }

    fn line_color(shape: &eframe::egui::Shape) -> Option<Color32> {
        match shape {
            Shape::LineSegment { stroke, .. } => Some(stroke.color),
            _ => None,
        }
    }

    #[test]
    fn primed_pickup_liquid_is_painted_over_the_eyedropper_body() {
        let shapes = painted_shapes(|painter| paint_pick_up(painter, Pos2::ZERO, true));
        let body = shapes
            .iter()
            .position(|clipped| matches!(&clipped.shape, Shape::Path(path) if path.fill == BODY))
            .expect("eyedropper body");
        let liquid = shapes
            .iter()
            .position(|clipped| line_color(&clipped.shape) == Some(LIQUID))
            .expect("visible liquid fill");
        assert!(liquid > body, "liquid must be layered over the body");
    }

    #[test]
    fn drawing_crosshair_is_simple_and_has_no_square_frame() {
        let shapes = painted_shapes(|painter| paint_crosshair(painter, Pos2::ZERO));
        assert_eq!(
            shapes.len(),
            8,
            "four fine crosshair arms with contrast halos"
        );
        assert!(
            shapes
                .iter()
                .all(|clipped| !matches!(clipped.shape, Shape::Rect(_)))
        );
    }
}

/// Shared original spatial-orbit glyph: two tilted tracks with tangent arrows.
/// Toolbar and cursor use the same geometry, independent of camera/model state.
fn orbit_tracks(center: Pos2, size: f32) -> Vec<(Vec<Pos2>, [Pos2; 3])> {
    let tilt = -0.48_f32;
    let rotate = |v: Vec2| {
        vec2(
            v.x * tilt.cos() - v.y * tilt.sin(),
            v.x * tilt.sin() + v.y * tilt.cos(),
        )
    };
    [(0.43, 0.20, 0.45), (0.20, 0.43, 3.55)]
        .into_iter()
        .map(|(rx, ry, start)| {
            let at = |t: f32| center + rotate(vec2(rx * t.cos(), ry * t.sin())) * size;
            // Keep the complete track visible: the former 5.10-radian arc left
            // a large opening on the horizontal track's right-hand side.
            let points = (0..=48)
                .map(|i| at(start + std::f32::consts::TAU * i as f32 / 48.))
                .collect();
            let t = start + 5.10;
            let tip = at(t);
            let tangent = rotate(vec2(-rx * t.sin(), ry * t.cos())).normalized();
            let across = vec2(-tangent.y, tangent.x);
            let base = tip - tangent * (size * 0.19);
            (
                points,
                [
                    tip,
                    base + across * (size * 0.10),
                    base - across * (size * 0.10),
                ],
            )
        })
        .collect()
}

fn paint_orbit_tracks(painter: &Painter, center: Pos2, size: f32, ink: Color32, halo: bool) {
    let tracks = orbit_tracks(center, size);
    if halo {
        for (points, arrow) in &tracks {
            painter.add(Shape::line(
                points.clone(),
                Stroke::new(3.8, Color32::WHITE),
            ));
            painter.add(Shape::convex_polygon(
                arrow.to_vec(),
                Color32::WHITE,
                Stroke::new(2.4, Color32::WHITE),
            ));
        }
    }
    for (points, arrow) in tracks {
        painter.add(Shape::line(points, Stroke::new(1.35, ink)));
        painter.add(Shape::convex_polygon(arrow.to_vec(), ink, Stroke::NONE));
    }
}

/// Space-orbit toolbar glyph, also used in compact navigation menus.
pub fn paint_orbit_icon(painter: &Painter, rect: Rect, ink: Color32) {
    paint_orbit_tracks(
        painter,
        rect.center(),
        rect.width().min(rect.height()),
        ink,
        false,
    );
}

/// Pointer hotspot stays at the center; blue tracks indicate a held rotate drag.
pub fn paint_orbit_state(painter: &Painter, pos: Pos2, dragging: bool) {
    let ink = if dragging {
        Color32::from_rgb(22, 126, 171)
    } else {
        INK
    };
    paint_orbit_tracks(painter, pos, 24., ink, true);
    painter.circle_filled(pos, 2.8, Color32::WHITE);
    painter.circle_filled(pos, 1.2, ink);
}

/// Temporary Shift+middle orbit has the same active feedback as explicit orbit.
pub fn paint_orbit(painter: &Painter, pos: Pos2) {
    paint_orbit_state(painter, pos, true);
}
