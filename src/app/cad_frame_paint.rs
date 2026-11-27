//! Screen-space clipping of tessellated CAD display against its shared frame.
//! Glyph UVs and premultiplied colors are interpolated at each new boundary.
//! This is derived display data; source geometry and frame authority stay native.
use super::*;
use egui::epaint::{Mesh, Vertex};

pub(super) struct FrameMeshClipper {
    triangles: Vec<([Point; 3], Rect)>,
}

impl FrameMeshClipper {
    pub(super) fn new(mut polygon: Vec<Point>) -> Self {
        use geo::TriangulateEarcut;
        if polygon.first() == polygon.last() {
            polygon.pop();
        }
        if polygon.len() < 3 {
            return Self { triangles: vec![] };
        }
        let polygon = geo::Polygon::new(
            geo::LineString::from(
                polygon
                    .into_iter()
                    .map(|point| (point.x, point.y))
                    .collect::<Vec<_>>(),
            ),
            vec![],
        );
        let triangles = polygon
            .earcut_triangles()
            .into_iter()
            .filter_map(|triangle| {
                let triangle = triangle
                    .to_array()
                    .map(|point| Point::new(point.x, point.y));
                if cross(triangle[0], triangle[1], triangle[2]).abs() < 1e-12 {
                    return None;
                }
                let rect = Rect::from_points(&triangle.map(|point| pos2(point.x, point.y)));
                Some((triangle, rect))
            })
            .collect();
        Self { triangles }
    }

    pub(super) fn clip(&self, mesh: &Mesh) -> Mesh {
        let mut clipped = Mesh::with_texture(mesh.texture_id);
        for indices in mesh.indices.chunks_exact(3) {
            let input: [Vertex; 3] =
                std::array::from_fn(|index| mesh.vertices[indices[index] as usize]);
            let input_bounds = Rect::from_points(&input.map(|vertex| vertex.pos));
            for (triangle, bounds) in &self.triangles {
                if !bounds.intersects(input_bounds) {
                    continue;
                }
                let mut polygon = input.to_vec();
                let winding = cross(triangle[0], triangle[1], triangle[2]).signum();
                for edge in 0..3 {
                    polygon = clip_edge(polygon, triangle[edge], triangle[(edge + 1) % 3], winding);
                    if polygon.len() < 3 {
                        break;
                    }
                }
                if polygon.len() < 3 {
                    continue;
                }
                let base = clipped.vertices.len() as u32;
                for index in 1..polygon.len() - 1 {
                    let points = [polygon[0].pos, polygon[index].pos, polygon[index + 1].pos];
                    if cross(
                        screen_point(points[0]),
                        screen_point(points[1]),
                        screen_point(points[2]),
                    )
                    .abs()
                        > 1e-9
                    {
                        clipped.indices.extend([
                            base,
                            base + index as u32,
                            base + index as u32 + 1,
                        ]);
                    }
                }
                clipped.vertices.extend(polygon);
            }
        }
        clipped
    }

    /// Keep glyph UVs in texels until egui's final tessellation. Font atlases
    /// can grow later in this same pass, so a prematurely normalized Mesh would
    /// point at the wrong glyph rows after another label causes atlas growth.
    pub(super) fn clip_text(
        &self,
        mut shape: egui::epaint::TextShape,
        context: &Context,
    ) -> egui::epaint::TextShape {
        use egui::emath::{GuiRounding as _, Rot2};
        let origin = if context.options(|options| options.tessellation_options.round_text_to_pixels)
        {
            shape.pos.round_to_pixels(context.pixels_per_point())
        } else {
            shape.pos
        };
        let rotation = Rot2::from_angle(shape.angle);
        let inverse = rotation.inverse();
        let mut galley = (*shape.galley).clone();
        galley.num_vertices = 0;
        galley.num_indices = 0;
        galley.mesh_bounds = Rect::NOTHING;
        for placed in &mut galley.rows {
            let row_origin = origin + rotation * placed.pos.to_vec2();
            let mut mesh = placed.visuals.mesh.clone();
            for vertex in &mut mesh.vertices {
                vertex.pos = row_origin + rotation * vertex.pos.to_vec2();
            }
            let mut mesh = self.clip(&mesh);
            for vertex in &mut mesh.vertices {
                vertex.pos = (inverse * (vertex.pos - row_origin)).to_pos2();
            }
            let bounds = mesh.calc_bounds();
            galley.num_vertices += mesh.vertices.len();
            galley.num_indices += mesh.indices.len();
            galley.mesh_bounds = galley
                .mesh_bounds
                .union(bounds.translate(placed.pos.to_vec2()));
            let row = std::sync::Arc::make_mut(&mut placed.row);
            row.visuals.mesh_bounds = bounds;
            row.visuals.glyph_index_start = 0;
            row.visuals.glyph_vertex_range = 0..mesh.vertices.len();
            row.visuals.mesh = mesh;
        }
        shape.galley = std::sync::Arc::new(galley);
        shape
    }
}

fn screen_point(position: Pos2) -> Point {
    Point::new(f64::from(position.x), f64::from(position.y))
}

fn cross(a: Point, b: Point, p: Point) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

fn clip_edge(vertices: Vec<Vertex>, a: Point, b: Point, winding: f64) -> Vec<Vertex> {
    let mut result = Vec::new();
    let Some(mut previous) = vertices.last().copied() else {
        return result;
    };
    let distance = |vertex: Vertex| cross(a, b, screen_point(vertex.pos)) * winding;
    let mut previous_distance = distance(previous);
    for current in vertices {
        let current_distance = distance(current);
        let previous_inside = previous_distance >= 0.;
        let current_inside = current_distance >= 0.;
        if previous_inside != current_inside {
            let ratio = (previous_distance / (previous_distance - current_distance)).clamp(0., 1.);
            result.push(interpolate(previous, current, ratio));
        }
        if current_inside {
            result.push(current);
        }
        previous = current;
        previous_distance = current_distance;
    }
    result
}

fn interpolate(a: Vertex, b: Vertex, ratio: f64) -> Vertex {
    let color_a = a.color.to_array();
    let color_b = b.color.to_array();
    let color = std::array::from_fn::<_, 4, _>(|channel| {
        (f64::from(color_a[channel])
            + (f64::from(color_b[channel]) - f64::from(color_a[channel])) * ratio)
            .round()
            .clamp(0., 255.) as u8
    });
    Vertex {
        pos: a.pos + (b.pos - a.pos) * ratio as f32,
        uv: a.uv + (b.uv - a.uv) * ratio as f32,
        color: Color32::from_rgba_premultiplied(color[0], color[1], color[2], color[3]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle_mesh() -> Mesh {
        let mut mesh = Mesh::with_texture(egui::TextureId::Managed(42));
        for pos in [
            pos2(0., 0.),
            pos2(100., 0.),
            pos2(100., 100.),
            pos2(0., 100.),
        ] {
            mesh.vertices.push(Vertex {
                pos,
                uv: pos2(pos.x / 100., pos.y / 100.),
                color: Color32::from_rgba_premultiplied(80, 40, 20, 160),
            });
        }
        mesh.indices = vec![0, 1, 2, 0, 2, 3];
        mesh
    }
    fn area(mesh: &Mesh) -> f64 {
        mesh.indices
            .chunks_exact(3)
            .map(|indices| {
                let points = indices
                    .iter()
                    .map(|index| mesh.vertices[*index as usize].pos)
                    .collect::<Vec<_>>();
                cross(
                    screen_point(points[0]),
                    screen_point(points[1]),
                    screen_point(points[2]),
                )
                .abs()
                    / 2.
            })
            .sum()
    }

    #[test]
    fn cad_frame_mesh_clip_preserves_uv_colors_and_partial_triangles() {
        let mesh = rectangle_mesh();
        let clipper = FrameMeshClipper::new(vec![
            Point::new(25., 25.),
            Point::new(75., 25.),
            Point::new(75., 75.),
            Point::new(25., 75.),
        ]);
        let clipped = clipper.clip(&mesh);
        assert_eq!(clipped.texture_id, mesh.texture_id);
        assert!((area(&clipped) - 2500.).abs() < 1e-3);
        for vertex in clipped.vertices {
            assert!((25. - 1e-8..=75. + 1e-8).contains(&vertex.pos.x));
            assert!((25. - 1e-8..=75. + 1e-8).contains(&vertex.pos.y));
            assert!((vertex.uv.x - vertex.pos.x / 100.).abs() < 1e-6);
            assert!((vertex.uv.y - vertex.pos.y / 100.).abs() < 1e-6);
            assert_eq!(vertex.color, mesh.vertices[0].color);
        }
    }

    #[test]
    fn cad_frame_mesh_clip_keeps_concave_notch_empty_instead_of_aabb_scissor() {
        let clipper = FrameMeshClipper::new(vec![
            Point::new(0., 0.),
            Point::new(80., 0.),
            Point::new(80., 20.),
            Point::new(20., 20.),
            Point::new(20., 80.),
            Point::new(0., 80.),
        ]);
        let clipped = clipper.clip(&rectangle_mesh());
        assert!((area(&clipped) - 2800.).abs() < 1e-3);
        for indices in clipped.indices.chunks_exact(3) {
            let center = indices
                .iter()
                .map(|index| clipped.vertices[*index as usize].pos.to_vec2())
                .fold(egui::Vec2::ZERO, |a, b| a + b)
                / 3.;
            assert!(center.x <= 20. + 1e-4 || center.y <= 20. + 1e-4);
        }
    }

    #[test]
    fn cad_frame_text_anchor_outside_still_shows_partial_glyphs_after_rotated_survey_projection() {
        let ctx = Context::default();
        AtelierApp::style(&ctx);
        let mut app = AtelierApp::from_renderer(None, "CAD frame text".into());
        app.recovery_slot = None;
        app.host.document.editor = Editor::new(Project::default());
        app.host
            .document
            .editor
            .project
            .plan_options
            .orientation_degrees = 13.;
        let transform = cad::Transform {
            anchor: [500_000., 4_060_000.],
            metres_per_unit: 1.,
            xy: Point::new(17., 29.),
            angle: 37.,
            elevation: 0.,
        };
        app.plan_center = transform.xy;
        app.plan_scale = 50.;
        let mut data = cad::Data {
            version: 3,
            source_sha256: String::new(),
            primitives: vec![cad::Primitive {
                identity: "partial-text".into(),
                layer: "text".into(),
                points: vec![transform.anchor],
                endpoints: vec![],
                text: Some(cad::Text {
                    value: "MMMM".into(),
                    height: 1.,
                    angle: 10.,
                }),
                fill: false,
                display_levels: vec![],
            }],
            exact_primitives: vec![],
            exact_complete: false,
            exact_losses: Default::default(),
            exact_warnings: Default::default(),
            report: Default::default(),
            index: Default::default(),
        };
        data.rebuild_index();
        let frame = crate::cad_frame::CadFrame {
            points: vec![
                Point::new(500_001., 4_059_997.),
                Point::new(500_002., 4_059_997.),
                Point::new(500_002., 4_060_003.),
                Point::new(500_001., 4_060_003.),
                Point::new(500_001., 4_059_997.),
            ],
            arcs: vec![],
        };
        let viewport = Rect::from_min_size(Pos2::ZERO, vec2(800., 600.));
        let color = Color32::from_gray(80);
        let paint = |frame: Option<&crate::cad_frame::CadFrame>| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(viewport),
                    ..Default::default()
                },
                |ui| {
                    app.paint_cad_data_with_frame(
                        &ui.painter_at(viewport),
                        viewport,
                        &data,
                        &transform,
                        color,
                        None,
                        frame,
                    );
                },
            );
            output.textures_delta.clear();
            ctx.tessellate(output.shapes, output.pixels_per_point)
                .into_iter()
                .filter_map(|primitive| {
                    if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                        Some(mesh)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        paint(None);
        let full = paint(None);
        let clipped = paint(Some(&frame));
        let full_area = full.iter().map(area).sum::<f64>();
        let clipped_area = clipped.iter().map(area).sum::<f64>();
        assert!(
            clipped_area > 1.,
            "an outside text anchor must not hide the glyph parts inside the frame"
        );
        assert!(
            clipped_area < full_area * 0.8,
            "the text must be physically cut, not just anchor-filtered"
        );
        let geometry = frame.geometry().unwrap();
        assert!(!geometry.contains(Point::new(transform.anchor[0], transform.anchor[1]), 0.));
        for mesh in clipped {
            for index in mesh.indices {
                let vertex = mesh.vertices[index as usize];
                let native = transform.native(app.world(viewport, vertex.pos));
                assert!(
                    geometry.contains(Point::new(native[0], native[1]), 1e-5),
                    "glyph triangle escaped true rotated frame: {native:?}"
                );
            }
        }
    }

    #[test]
    fn cad_frame_clipped_glyph_uvs_wait_for_later_font_atlas_growth() {
        let context = Context::default();
        let clipper = FrameMeshClipper::new(vec![
            Point::new(20., 0.),
            Point::new(40., 0.),
            Point::new(40., 100.),
            Point::new(20., 100.),
        ]);
        let mut expected_texel_y = 0.0_f32;
        let mut before_size = [0, 0];
        let mut after_size = [0, 0];
        let mut output = context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800., 600.))),
                ..Default::default()
            },
            |ui| {
                let galley = ui.painter().layout_no_wrap(
                    "MMMM".into(),
                    FontId::proportional(50.),
                    Color32::WHITE,
                );
                let shape = egui::epaint::TextShape::new(Pos2::ZERO, galley, Color32::WHITE);
                let shape = clipper.clip_text(shape, &context);
                expected_texel_y = shape
                    .galley
                    .rows
                    .iter()
                    .flat_map(|row| row.visuals.mesh.vertices.iter())
                    .map(|vertex| vertex.uv.y)
                    .fold(0., f32::max);
                ui.painter().add(shape);
                before_size = context.fonts(|fonts| fonts.font_image_size());
                let later_text = (33..=126)
                    .map(|code| char::from_u32(code).unwrap())
                    .collect::<String>();
                let _ = ui.painter().layout_no_wrap(
                    later_text,
                    FontId::proportional(128.),
                    Color32::WHITE,
                );
                after_size = context.fonts(|fonts| fonts.font_image_size());
            },
        );
        output.textures_delta.clear();
        assert!(expected_texel_y > 0.);
        assert!(
            after_size[1] > before_size[1],
            "test must actually expand the atlas: {before_size:?} -> {after_size:?}"
        );
        let maximum_uv_y = context
            .tessellate(output.shapes, output.pixels_per_point)
            .into_iter()
            .filter_map(|primitive| {
                if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                    Some(
                        mesh.vertices
                            .into_iter()
                            .map(|vertex| vertex.uv.y)
                            .fold(0., f32::max),
                    )
                } else {
                    None
                }
            })
            .fold(0., f32::max);
        assert!((maximum_uv_y * after_size[1] as f32 - expected_texel_y).abs() < 1e-3);
    }
}
