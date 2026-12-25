//! Native wgpu offscreen scene. The depth-tested texture is composited by egui.
use crate::{
    derived_geometry::GeometryDiagnostic, editor::MarqueeArea, geometry::Camera, model::*,
};
use eframe::{
    egui,
    egui_wgpu::{RenderState, wgpu},
};
use wgpu::util::DeviceExt;
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct GpuVertex {
    position: [f32; 3],
    color: [f32; 3],
    uv: [f32; 2],
    texture_layer: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Vertex {
    position: [f64; 3],
    color: [f32; 3],
    uv: [f32; 2],
    texture_layer: f32,
}

fn gpu_vertices(vertices: &[Vertex], origin: glam::DVec3) -> Vec<GpuVertex> {
    vertices
        .iter()
        .map(|v| GpuVertex {
            position: crate::precision::RenderOrigin(origin)
                .position(glam::DVec3::from_array(v.position)),
            color: v.color,
            uv: v.uv,
            texture_layer: v.texture_layer,
        })
        .collect()
}

fn vertex(p: glam::DVec3, color: [f32; 3]) -> Vertex {
    Vertex {
        position: p.to_array(),
        color,
        uv: [0.; 2],
        texture_layer: 0.,
    }
}

fn push_triangle(
    out: &mut Vec<Vertex>,
    a: glam::DVec3,
    b: glam::DVec3,
    c: glam::DVec3,
    color: [f32; 3],
) {
    out.extend([vertex(a, color), vertex(b, color), vertex(c, color)]);
}

/// Extrude the same arbitrary wall display polygon used by the plan. A junction
/// can contribute two cap edges through its hub, so a four-corner prism loses
/// geometry. Keep all individual cap faces: at unequal elevations they may be
/// exposed, while the same-level merged path removes internal faces beforehand.
fn append_wall_polygon_prism(
    outline: &[Point],
    bottom: f64,
    top: f64,
    base: [f32; 3],
    edge: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> bool {
    let Ok(mesh) = crate::wall_solid::polygon_surface(outline, bottom, top) else {
        return false;
    };
    for [a, b, c] in mesh.triangles {
        let n = (b - a).cross(c - a).normalize();
        let shade = if n.z > 0.999 {
            1.
        } else if n.z < -0.999 {
            0.48
        } else {
            0.73
        };
        push_triangle(vertices, a, b, c, base.map(|v| v * shade));
    }
    for [a, b] in mesh.edges {
        lines.extend([vertex(a, edge), vertex(b, edge)]);
    }
    true
}

#[cfg(test)]
fn append_slab_prism(
    e: &Element,
    bottom: f64,
    top: f64,
    base: [f32; 3],
    library: &crate::surfaces::SurfaceLibrary,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let story_base = top - crate::slab_geometry::contour(e).elevation;
    let geometry = crate::slab_geometry::derive(e, story_base)?;
    append_slab_snapshot(&geometry, top, base, library, vertices, lines);
    let _ = bottom;
    Ok(())
}
fn append_slab_snapshot(
    geometry: &crate::slab_geometry::DerivedSlab,
    top: f64,
    base: [f32; 3],
    library: &crate::surfaces::SurfaceLibrary,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    let _ = top;
    for [a, b, c] in &geometry.caps {
        let nz = (*b - *a).cross(*c - *a).normalize_or_zero().z;
        let color = if nz > 1e-8 {
            base
        } else {
            base.map(|x| x * if nz < -1e-8 { 0.48 } else { 0.73 })
        };
        push_triangle(vertices, *a, *b, *c, color);
    }
    for (setting, q) in &geometry.sides {
        let side = setting
            .surface
            .map_or(base, |m| library.color(m))
            .map(|x| x * 0.73);
        push_triangle(vertices, q[0], q[1], q[2], side);
        push_triangle(vertices, q[0], q[2], q[3], side);
    }
    let edge = base.map(|x| x * 0.48);
    for [a, b] in &geometry.edges {
        lines.extend([vertex(*a, edge), vertex(*b, edge)]);
    }
}

fn wall_level_groups(project: &Project, walls: &[&Element]) -> Vec<(f64, f64, Vec<usize>)> {
    let mut groups: Vec<(f64, f64, Vec<usize>)> = Vec::new();
    for (index, wall) in walls.iter().enumerate() {
        let Some((bottom, top)) = crate::wall_solid::vertical_range(project, wall) else {
            continue;
        };
        if let Some((_, _, indices)) = groups
            .iter_mut()
            .find(|(low, high, _)| (bottom - *low).abs() <= 1e-4 && (top - *high).abs() <= 1e-4)
        {
            indices.push(index);
        } else {
            groups.push((bottom, top, vec![index]));
        }
    }
    groups
}

/// Draws connected, coplanar walls as one extruded perimeter. Actual bottom/top
/// levels (including wall offsets) determine whether walls can share this mesh.
fn append_joined_wall_prism(
    bottom: f64,
    top: f64,
    base: [f32; 3],
    outline: Vec<Point>,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> bool {
    append_wall_polygon_prism(
        &outline,
        bottom,
        top,
        base,
        base.map(|x| x * 0.42),
        vertices,
        lines,
    )
}

/// CPU consumer of the same checked source/clip results used by queries and
/// picking. Exhaustive matching prevents a future shape falling back to a box.
fn append_element_checked(
    project: &Project,
    element: &Element,
    clip: Option<&MarqueeArea>,
    base: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
    walls: &mut crate::wall_solid::WallQuery<'_>,
) -> Result<(), GeometryDiagnostic> {
    use crate::derivation_cache::GeometrySource as S;
    let source = match &element.shape {
        Shape::GsmObject { .. } => S::GsmObject(crate::gsm::instance::derive(
            element,
            project.elevation(element.story),
        )?),
        Shape::Morph { .. } => S::Morph(crate::morph::derive(project, element)?),
        Shape::Drafting { .. } => S::Drafting(crate::drafting::derive(project, element)?),
        Shape::ConceptMass { .. } => S::ConceptMass(crate::concept_mass::derive(
            element,
            project.elevation(element.story),
        )?),
        Shape::Zone { .. } => S::Zone(crate::zones::derive(
            element,
            project.elevation(element.story),
        )?),
        Shape::Wall { .. } => S::Wall(walls.wall(element.id)?.clone()),
        Shape::Opening { .. } => S::Opening(walls.opening(element.id)?),
        Shape::Slab { .. } => S::Slab(crate::slab_geometry::derive(
            element,
            project.elevation(element.story),
        )?),
        Shape::Roof { .. } => S::Roof(crate::roof_geometry::derive(
            element,
            project.elevation(element.story),
        )?),
        Shape::Column { .. } => S::Column(crate::column_geometry::derive(project, element)?),
        Shape::Beam { .. } => S::Beam(crate::beam_geometry::derive(project, element)?),
        Shape::Stair { .. } => S::Stair(crate::stair_geometry::derive(project, element)?),
        Shape::Ramp { .. } => S::Ramp(crate::ramp_geometry::derive(project, element)?),
        Shape::VoidOpening { .. } => S::VoidOpening(crate::void_opening::derive(project, element)?),
        Shape::WallEnd { .. } => S::WallEnd(crate::wall_end::derive(project, element)?),
        Shape::CornerWindow { .. } => {
            S::CornerWindow(crate::corner_window::derive(project, element)?)
        }
        Shape::Skylight { .. } => S::Skylight(crate::skylight::derive(project, element)?),
        Shape::Mesh { .. } => S::Mesh(crate::mesh_element::derive(project, element)?),
        Shape::Shell { .. } => S::Shell(crate::shell_element::derive(project, element)?),
        Shape::CurtainWall { .. } => S::CurtainWall(crate::curtain_wall::derive(project, element)?),
        Shape::Lamp { .. } => S::Lamp(crate::lamp::derive(project, element)?),
        Shape::Railing { .. } => S::Railing(crate::railing::derive(project, element)?),
        Shape::Polyline { .. } => S::Polyline(crate::polyline_geometry::derive(project, element)?),
    };
    append_source_checked(
        &source,
        clip,
        base,
        &project.surfaces,
        Some(element.material),
        vertices,
        lines,
    )
}
// Display adaptation only. Wall geometry and its joins remain authoritative.
fn wall_has_surface_attributes(p: &Project, e: &Element) -> bool {
    e.wall_settings
        .as_ref()
        .is_some_and(|s| s.model.override_surfaces)
        || p.surfaces
            .surface(e.material)
            .is_some_and(|s| s.imported.is_some())
}
fn apply_wall_surface_attributes(p: &Project, e: &Element, vertices: &mut [Vertex]) {
    let Shape::Wall { start, end, .. } = e.shape else {
        return;
    };
    if !wall_has_surface_attributes(p, e) {
        return;
    }
    let direction = glam::DVec3::new(end.x - start.x, end.y - start.y, 0.).normalize_or_zero();
    let left = glam::DVec3::new(-direction.y, direction.x, 0.);
    let bottom = crate::wall_solid::vertical_range(p, e).map_or(p.elevation(e.story), |v| v.0);
    for triangle in vertices.chunks_exact_mut(3) {
        let points = [
            glam::DVec3::from_array(triangle[0].position),
            glam::DVec3::from_array(triangle[1].position),
            glam::DVec3::from_array(triangle[2].position),
        ];
        let normal = (points[1] - points[0])
            .cross(points[2] - points[0])
            .normalize_or_zero();
        let mut id = e.material;
        if let Some(settings) = &e.wall_settings
            && settings.model.override_surfaces
            && e.wall_contour.is_none()
        {
            let model = &settings.model;
            let surface = if normal.dot(left) > 0.5 {
                &model.left_surface
            } else if normal.dot(left) < -0.5 {
                &model.right_surface
            } else {
                &model.end_surface
            };
            id = surface.id().unwrap_or(e.material);
        }
        let Some(surface) = p.surfaces.surface(id) else {
            continue;
        };
        let color = surface.rgb_f32();
        let shade = if normal.z > 0.999 {
            1.
        } else if normal.z < -0.999 {
            0.55
        } else {
            0.65 + 0.2 * normal.dot(glam::DVec3::new(0.6, -0.8, 0.)).abs() as f32
        };
        for (v, point) in triangle.iter_mut().zip(points) {
            v.color = color.map(|c| c * shade);
            if let Some(image) = surface.imported.as_ref().and_then(|s| s.texture.as_ref()) {
                let relative = point - glam::DVec3::new(start.x, start.y, bottom);
                let uv = if normal.z.abs() > 0.5 {
                    [relative.dot(direction), relative.dot(left)]
                } else if normal.dot(direction).abs() > 0.5 {
                    [relative.dot(left), relative.z]
                } else {
                    [relative.dot(direction), relative.z]
                };
                v.uv = [
                    (uv[0] * 1000. / image.size_mm[0] as f64) as f32,
                    (uv[1] * 1000. / image.size_mm[1] as f64) as f32,
                ];
                v.texture_layer = texture_layer(&p.surfaces, id);
                v.color = [shade; 3];
            }
        }
    }
}
fn append_source_checked(
    source: &crate::derivation_cache::GeometrySource,
    clip: Option<&MarqueeArea>,
    base: [f32; 3],
    library: &crate::surfaces::SurfaceLibrary,
    fallback: Option<Material>,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    use crate::derivation_cache::GeometrySource as S;
    let id = source.identity().element_id;
    let xy = clip.map(|a| a.vertices.as_slice());
    let z = clip.and_then(|a| a.z_range);
    crate::geometry_validation::validate_clip_context(xy, z)
        .map_err(|m| GeometryDiagnostic::error(id, "INVALID_VIEW_CLIP", "clipping", m))?;
    match source {
        S::GsmObject(g) => {
            if g.triangle_materials.len() != g.mesh.triangles.len() {
                return Err(GeometryDiagnostic::error(
                    id,
                    "GSM_MATERIAL_ALIGNMENT",
                    "materials",
                    "GSM face/material count mismatch",
                ));
            }
            if xy.is_none() && z.is_none() {
                for (tri, material) in g.mesh.triangles.iter().zip(&g.triangle_materials) {
                    // Evaluation-local DEFINE MATERIAL colours keep their
                    // synthetic SurfaceId on the derived snapshot; resolve
                    // them before falling back to a project surface.
                    let custom = material.and_then(|m| {
                        g.custom_materials
                            .iter()
                            .find(|material| material.surface == m)
                    });
                    let surface = material.and_then(|m| library.surface(m)).or_else(|| {
                        fallback
                            .and_then(|m| library.surface(m))
                            .filter(|s| s.imported.is_some())
                    });
                    let color = custom
                        .map(|c| {
                            [
                                c.color[0].clamp(0., 1.) as f32,
                                c.color[1].clamp(0., 1.) as f32,
                                c.color[2].clamp(0., 1.) as f32,
                            ]
                        })
                        .or_else(|| surface.map(|s| s.rgb_f32()))
                        .unwrap_or(base);
                    let start = vertices.len();
                    append_lit_surfaces(&[*tri], &[], color, MeshStyle::Section, vertices, lines);
                    if let Some(surface) = surface {
                        if let Some(image) =
                            surface.imported.as_ref().and_then(|i| i.texture.as_ref())
                        {
                            let layer = texture_layer(library, surface.id);
                            let local = g.texture_inverse;
                            let points = tri.map(|p| local.transform_point3(p));
                            let normal = (points[1] - points[0]).cross(points[2] - points[0]).abs();
                            for (v, p) in vertices[start..].iter_mut().zip(points) {
                                let uv = if normal.z >= normal.x && normal.z >= normal.y {
                                    [p.x, p.y]
                                } else if normal.x >= normal.y {
                                    [p.y, p.z]
                                } else {
                                    [p.x, p.z]
                                };
                                v.uv = [
                                    (uv[0] * 1000. / image.size_mm[0] as f64) as f32,
                                    (uv[1] * 1000. / image.size_mm[1] as f64) as f32,
                                ];
                                v.texture_layer = layer;
                                // Basic image supplies albedo; vertex color carries light only.
                                let shade = v
                                    .color
                                    .iter()
                                    .zip(color)
                                    .find_map(|(v, c)| (c > 0.).then_some(*v / c))
                                    .unwrap_or(1.);
                                v.color = [shade; 3];
                            }
                        }
                    }
                }
                append_lit_surfaces(
                    &[],
                    &g.mesh.edges,
                    base,
                    MeshStyle::Section,
                    vertices,
                    lines,
                );
            } else if g.triangle_materials.iter().any(Option::is_some) {
                return Err(GeometryDiagnostic::error(
                    id,
                    "GSM_MATERIAL_CLIP_UNVERIFIED",
                    "materials",
                    "Attributed GSM marquee clipping is not yet verified",
                ));
            } else {
                let mesh = g.clipped(xy, z)?;
                append_lit_mesh(&mesh, base, MeshStyle::Section, vertices, lines);
            }
        }
        S::Polyline(_) | S::Drafting(_) => {}
        S::Opening(g) => {
            for (role, part) in &g.geometry.joinery {
                let mesh = part.clipped(xy, z).map_err(|m| {
                    GeometryDiagnostic::error(id, "OPENING_CLIP_FAILED", "joinery", m)
                })?;
                let color = match role {
                    crate::opening_joinery::PartRole::Frame => [0.72, 0.70, 0.64],
                    crate::opening_joinery::PartRole::Leaf => [0.62, 0.43, 0.27],
                };
                append_lit_mesh(&mesh, color, MeshStyle::Wall, vertices, lines);
            }
            if let Some(pane) = &g.geometry.pane {
                let clipped;
                let mesh = if clip.is_none() {
                    &pane.mesh
                } else {
                    clipped = pane.clipped(xy, z).map_err(|m| {
                        GeometryDiagnostic::error(id, "OPENING_CLIP_FAILED", "clipping", m)
                    })?;
                    &clipped
                };
                for &[a, b, c] in &mesh.triangles {
                    push_triangle(vertices, a, b, c, [0.55, 0.74, 0.82]);
                }
            }
        }
        S::Wall(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|m| {
                    GeometryDiagnostic::error(id, "WALL_CLIP_FAILED", "clipping", m)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Wall, vertices, lines);
        }
        S::ConceptMass(g) | S::Slab(g) | S::Zone(g) => {
            if let Some(area) = clip {
                let mesh = g.clipped(&area.vertices, z)?;
                for (triangles, shade) in [(mesh.top, 1.), (mesh.bottom, 0.48), (mesh.sides, 0.73)]
                {
                    for [a, b, c] in triangles {
                        push_triangle(vertices, a, b, c, base.map(|v| v * shade));
                    }
                }
                for [a, b] in mesh.edges {
                    lines.extend([
                        vertex(a, base.map(|v| v * 0.48)),
                        vertex(b, base.map(|v| v * 0.48)),
                    ]);
                }
            } else {
                append_slab_snapshot(g, g.bounds[1].z, base, library, vertices, lines);
            }
        }
        S::Roof(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.clipped(xy, z)?.mesh;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Roof, vertices, lines);
        }
        S::Beam(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.clipped(xy, z)?.mesh;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::Column(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.clipped(xy, z)?.mesh;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::Morph(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = crate::cutaway_view::clip_morph_mesh(&g.geometry, xy, z).map_err(
                    |message| {
                        GeometryDiagnostic::error(id, "MORPH_CLIP_FAILED", "clipping", message)
                    },
                )?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::VoidOpening(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "VOID_OPENING_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(
                mesh,
                [0.85_f32, 0.48, 0.22],
                MeshStyle::Section,
                vertices,
                lines,
            );
        }
        S::WallEnd(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "WALL_END_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::CornerWindow(g) => {
            let glass = [0.62_f32, 0.78, 0.88];
            for component in &g.geometry.components {
                let clipped;
                let mesh = if clip.is_none() {
                    &component.mesh
                } else {
                    clipped = component.clipped(xy, z).map_err(|message| {
                        GeometryDiagnostic::error(
                            id,
                            "CORNER_WINDOW_CLIP_FAILED",
                            "clipping",
                            message,
                        )
                    })?;
                    &clipped
                };
                let color = match component.material_role {
                    crate::corner_window::MaterialRole::Frame => base,
                    crate::corner_window::MaterialRole::Glass => glass,
                };
                append_lit_mesh(mesh, color, MeshStyle::Section, vertices, lines);
            }
        }
        S::Skylight(g) => {
            let glass = [0.62_f32, 0.78, 0.88];
            for component in &g.geometry.components {
                let clipped;
                let mesh = if clip.is_none() {
                    &component.mesh
                } else {
                    clipped = component.clipped(xy, z).map_err(|message| {
                        GeometryDiagnostic::error(id, "SKYLIGHT_CLIP_FAILED", "clipping", message)
                    })?;
                    &clipped
                };
                let color = match component.material_role {
                    crate::skylight::MaterialRole::Frame => base,
                    crate::skylight::MaterialRole::Glass => glass,
                };
                append_lit_mesh(mesh, color, MeshStyle::Section, vertices, lines);
            }
        }
        S::Mesh(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "MESH_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::Shell(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "SHELL_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::CurtainWall(g) => {
            let frame_color = g
                .geometry
                .frame_surface
                .and_then(|id| library.surface(id))
                .map_or(base, |surface| surface.rgb_f32());
            let panel_color = g
                .geometry
                .panel_surface
                .and_then(|id| library.surface(id))
                .map_or(base, |surface| surface.rgb_f32());
            for component in &g.geometry.components {
                let clipped;
                let mesh = if clip.is_none() {
                    &component.mesh
                } else {
                    clipped = component.clipped(xy, z).map_err(|message| {
                        GeometryDiagnostic::error(
                            id,
                            "CURTAIN_WALL_CLIP_FAILED",
                            "clipping",
                            message,
                        )
                    })?;
                    &clipped
                };
                let color = match component.material_role {
                    crate::curtain_wall::MaterialRole::Frame => frame_color,
                    crate::curtain_wall::MaterialRole::Glass => panel_color,
                };
                append_lit_mesh(mesh, color, MeshStyle::Section, vertices, lines);
            }
        }
        S::Lamp(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "LAMP_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::Railing(g) => {
            let clipped;
            let mesh = if clip.is_none() {
                &g.geometry.mesh
            } else {
                clipped = g.geometry.clipped(xy, z).map_err(|message| {
                    GeometryDiagnostic::error(id, "RAILING_CLIP_FAILED", "clipping", message)
                })?;
                &clipped
            };
            append_lit_mesh(mesh, base, MeshStyle::Section, vertices, lines);
        }
        S::Stair(g) => {
            let clipped;
            let (triangles, edges, handrails): (
                &[[glam::DVec3; 3]],
                &[[glam::DVec3; 2]],
                &[[glam::DVec3; 2]],
            ) = if clip.is_none() {
                (
                    &g.geometry.source.triangles,
                    &g.geometry.source.edges,
                    &g.geometry.source.handrails,
                )
            } else {
                clipped = g.clipped(xy, z)?.geometry;
                (
                    &clipped.mesh.triangles,
                    &clipped.mesh.edges,
                    &clipped.handrails,
                )
            };
            append_lit_surfaces(triangles, edges, base, MeshStyle::Stair, vertices, lines);
            for &[a, b] in handrails {
                lines.extend([vertex(a, [0.16, 0.22, 0.22]), vertex(b, [0.16, 0.22, 0.22])]);
            }
        }
        S::Ramp(g) => {
            if clip.is_none() {
                append_lit_surfaces(
                    &g.geometry.source.triangles,
                    &g.geometry.source.edges,
                    base,
                    MeshStyle::Stair,
                    vertices,
                    lines,
                );
            } else {
                let clipped = g.clipped(xy, z)?;
                append_lit_surfaces(
                    &clipped.mesh.triangles,
                    &clipped.mesh.edges,
                    base,
                    MeshStyle::Stair,
                    vertices,
                    lines,
                );
            }
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
enum MeshStyle {
    Wall,
    Roof,
    Section,
    Stair,
}
fn append_lit_mesh(
    mesh: &crate::derived_geometry::SurfaceMesh,
    base: [f32; 3],
    style: MeshStyle,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    append_lit_surfaces(&mesh.triangles, &mesh.edges, base, style, vertices, lines);
}
fn append_lit_surfaces(
    triangles: &[[glam::DVec3; 3]],
    edges: &[[glam::DVec3; 2]],
    base: [f32; 3],
    style: MeshStyle,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    for &[a, b, c] in triangles {
        let n = (b - a).cross(c - a).normalize();
        let shade = match style {
            MeshStyle::Wall => {
                if n.z > 0.999 {
                    1.
                } else if n.z < -0.999 {
                    0.55
                } else {
                    0.65 + 0.2 * n.dot(glam::DVec3::new(0.6, -0.8, 0.)).abs() as f32
                }
            }
            MeshStyle::Roof => 1.,
            MeshStyle::Stair => 0.82,
            MeshStyle::Section => {
                (0.55 + 0.45 * n.dot(glam::DVec3::new(0.3, -0.4, 0.866)).max(0.)) as f32
            }
        };
        push_triangle(vertices, a, b, c, base.map(|v| v * shade));
    }
    let shade = match style {
        MeshStyle::Wall => 0.42,
        MeshStyle::Stair => 0.45,
        _ => 0.48,
    };
    for &[a, b] in edges {
        lines.extend([
            vertex(a, base.map(|v| v * shade)),
            vertex(b, base.map(|v| v * shade)),
        ]);
    }
}

// Legacy test entry points delegate to the actual checked consumer. Panes retain
// the host selection convention used by these older render fixtures.
#[cfg(test)]
fn append_wall_with_openings(
    project: &Project,
    wall: &Element,
    _openings: &[&Element],
    clip: Option<&MarqueeArea>,
    base: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    let mut query = crate::wall_solid::WallQuery::new(project);
    append_element_checked(project, wall, clip, base, vertices, lines, &mut query).unwrap();
    for e in &project.elements {
        if matches!(e.shape,Shape::Opening{host_wall,..} if host_wall==wall.id) {
            append_element_checked(project, e, clip, base, vertices, lines, &mut query).unwrap();
        }
    }
}
#[cfg(test)]
fn append_contour_wall(
    project: &Project,
    wall: &Element,
    base: [f32; 3],
    clip: Option<&MarqueeArea>,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    append_wall_with_openings(project, wall, &[], clip, base, vertices, lines);
}
#[cfg(test)]
fn append_clipped_prism(
    project: &Project,
    element: &Element,
    marquee: &MarqueeArea,
    base: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    let mut query = crate::wall_solid::WallQuery::new(project);
    append_element_checked(
        project,
        element,
        Some(marquee),
        base,
        vertices,
        lines,
        &mut query,
    )
    .unwrap();
}
#[cfg(test)]
fn append_column_snapshot(
    solid: &crate::column_geometry::ColumnSnapshot,
    clip: Option<&MarqueeArea>,
    base: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) {
    let mesh = solid
        .clipped(
            clip.map(|a| a.vertices.as_slice()),
            clip.and_then(|a| a.z_range),
        )
        .unwrap();
    append_lit_mesh(&mesh, base, MeshStyle::Section, vertices, lines);
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct CpuScene {
    vertices: Vec<Vertex>,
    translucent_vertices: Vec<Vertex>,
    lines: Vec<Vertex>,
    grid_vertices: usize,
    pub diagnostics: Vec<GeometryDiagnostic>,
}
impl CpuScene {
    /// Actual displayed model geometry; construction-grid padding is never a fit target.
    pub fn framing_points(&self) -> impl Iterator<Item = glam::DVec3> + '_ {
        self.vertices
            .iter()
            .chain(self.translucent_vertices.iter())
            .chain(self.lines.iter().skip(self.grid_vertices))
            .map(|v| glam::DVec3::from_array(v.position))
            .filter(|p| p.is_finite())
    }
    /// Deterministic evidence for headless comparisons of the actual CPU output.
    /// This does not measure GPU rendering or participate in cache identity.
    pub fn content_fingerprint(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut hash = Sha256::new();
        for list in [&self.vertices, &self.translucent_vertices, &self.lines] {
            hash.update((list.len() as u64).to_le_bytes());
            for vertex in list {
                for value in vertex.position {
                    hash.update(value.to_le_bytes());
                }
                if vertex.texture_layer != 0. {
                    hash.update(vertex.texture_layer.to_le_bytes());
                    for v in vertex.uv {
                        hash.update(v.to_le_bytes());
                    }
                }
                for value in vertex.color {
                    hash.update(value.to_le_bytes());
                }
            }
        }
        hash.update(format!("{:?}", self.diagnostics).as_bytes());
        hash.finalize().into()
    }
    pub fn triangle_count(&self) -> usize {
        self.vertices.len() / 3
    }
    pub fn translucent_triangle_count(&self) -> usize {
        self.translucent_vertices.len() / 3
    }
    pub fn line_count(&self) -> usize {
        self.lines.len() / 2
    }
}
#[derive(Clone, Copy)]
pub struct SceneView<'a> {
    pub selected: &'a [u64],
    pub hovered: Option<u64>,
    pub story: Option<u32>,
    pub marquee: Option<&'a MarqueeArea>,
    pub outside_marquee: bool,
    pub selection_only: bool,
}
pub fn prepare_scene(
    p: &Project,
    view: SceneView<'_>,
    cached: Option<&mut crate::derivation_cache::GeometryRead<'_>>,
) -> CpuScene {
    prepare_scene_with_cutaway(p, view, cached, None)
}
pub fn prepare_scene_with_cutaway(
    p: &Project,
    view: SceneView<'_>,
    mut cached: Option<&mut crate::derivation_cache::GeometryRead<'_>>,
    cutaway_override: Option<&crate::cutaway::CutawayDocument>,
) -> CpuScene {
    let cutaway = cutaway_override.unwrap_or(&p.plan_options.cutaway);
    if let Err(message) = cutaway.validate() {
        return CpuScene {
            diagnostics: vec![GeometryDiagnostic::error(
                0,
                "INVALID_CUTAWAY",
                "cutaway",
                message,
            )],
            ..Default::default()
        };
    }
    if cached
        .as_deref()
        .is_some_and(|read| !read.matches_project(p))
    {
        return CpuScene {
            diagnostics: vec![GeometryDiagnostic::error(
                0,
                "GEOMETRY_READ_PROJECT_MISMATCH",
                "geometry",
                "Geometry read belongs to a different Project",
            )],
            ..Default::default()
        };
    }
    let SceneView {
        selected,
        hovered,
        story,
        marquee,
        outside_marquee,
        selection_only,
    } = view;
    let mut diagnostics = Vec::new();
    let valid_view = match crate::geometry_validation::validate_clip_context(
        marquee.map(|a| a.vertices.as_slice()),
        marquee.and_then(|a| a.z_range),
    ) {
        Ok(()) => true,
        Err(message) => {
            diagnostics.push(GeometryDiagnostic::error(
                0,
                "INVALID_VIEW_CLIP",
                "clipping",
                message,
            ));
            false
        }
    };
    let mut vertices = vec![];
    let mut translucent_vertices = vec![];
    let mut zone_lines = vec![];
    let mut lines = vec![];
    let zone_display = p.plan_options.zone_3d_display;
    // Construction grid on the ground plane, derived from the same
    // settings as the floor plan (rotation, cycle and colors).
    let grid = &p.grid_settings;
    if grid.show_construction_grid {
        let mut min_u = f64::INFINITY;
        let mut max_u = f64::NEG_INFINITY;
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        let mut base_z = f64::INFINITY;
        for element in p
            .elements
            .iter()
            .filter(|element| story.is_none_or(|story_id| element.story == story_id))
        {
            for corner in crate::geometry::element_footprint(p, element) {
                let local = grid.local_point(corner);
                min_u = min_u.min(local.x);
                max_u = max_u.max(local.x);
                min_v = min_v.min(local.y);
                max_v = max_v.max(local.y);
            }
        }
        for value in p.stories.iter().filter_map(|item| {
            story
                .is_none_or(|story_id| item.id == story_id)
                .then_some(item.elevation)
        }) {
            base_z = base_z.min(value);
        }
        if !min_u.is_finite() {
            (min_u, max_u, min_v, max_v) = (-10.0, 25.0, -10.0, 25.0);
        }
        if !base_z.is_finite() {
            base_z = 0.0;
        }
        let pad = ((max_u - min_u).max(max_v - min_v) * 0.25).clamp(5.0, 40.0);
        let z = base_z - 0.02;
        let line_rgb = |main: bool| {
            let color = grid.line_color(main);
            let mut rgb = [
                color[0] as f32 / 255.0,
                color[1] as f32 / 255.0,
                color[2] as f32 / 255.0,
            ];
            if !main {
                for channel in &mut rgb {
                    *channel += (0.97 - *channel) * 0.55;
                }
            }
            rgb
        };
        for line in grid.lines_in_local(min_u - pad, max_u + pad, min_v - pad, max_v + pad) {
            let color = line_rgb(line.main);
            lines.push(Vertex {
                uv: [0.; 2],
                texture_layer: 0.,
                position: [line.start.x, line.start.y, z],
                color,
            });
            lines.push(Vertex {
                uv: [0.; 2],
                texture_layer: 0.,
                position: [line.end.x, line.end.y, z],
                color,
            });
        }
    }
    let grid_line_count = lines.len();
    let mut wall_queries = crate::wall_solid::WallQuery::new(p);
    let mut merged_wall_ids = Vec::new();
    let walls_with_openings: std::collections::HashSet<u64> = p
        .elements
        .iter()
        .filter_map(|element| match element.shape {
            Shape::Opening { host_wall, .. } => Some(host_wall),
            _ => None,
        })
        .collect();
    let join_3d_display = marquee.is_none()
        && !outside_marquee
        && !selection_only
        && cutaway.active_planes().is_empty();
    let stories: Vec<u32> = story.map_or_else(
        || p.stories.iter().map(|item| item.id).collect(),
        |id| vec![id],
    );
    for story_id in stories {
        if !valid_view {
            continue;
        }
        // Wall joins are physical geometry and must not depend on the
        // material batches used for colors and surfaces. Compute one
        // footprint set for every wall on the story first.
        let story_walls: Vec<_> = p
            .elements
            .iter()
            .filter(|element| {
                element.story == story_id
                    && matches!(element.shape, Shape::Wall { .. })
                    && element.wall_contour.is_none()
            })
            .collect();
        let wall_context = if let Some(read) = cached.as_deref() {
            read.wall_context(story_id)
        } else {
            wall_queries.context(story_id).ok()
        };
        let Some(wall_context) = wall_context else {
            continue;
        };
        let story_polygons_by_id = &wall_context.joined_footprints;
        let mut materials: Vec<Material> = story_walls.iter().map(|e| e.material).collect();
        materials.sort();
        materials.dedup();
        for material in materials {
            let walls: Vec<_> = story_walls
                .iter()
                .copied()
                .filter(|element| element.material == material)
                .filter(|element| crate::geometry::model_element_layer_visible(p, element))
                .collect();
            if walls.is_empty() {
                continue;
            }
            if join_3d_display
                && !walls.iter().any(|wall| {
                    selected.contains(&wall.id)
                        || hovered == Some(wall.id)
                        || walls_with_openings.contains(&wall.id)
                        || wall_has_surface_attributes(p, wall)
                })
            {
                for (bottom, top, indices) in wall_level_groups(p, &walls) {
                    if indices.len() < 2 {
                        continue;
                    }
                    let polygons: Vec<_> = indices
                        .iter()
                        .map(|index| story_polygons_by_id[&walls[*index].id].clone())
                        .collect();
                    let outlines = crate::geometry::wall_outline_paths_from_segments(
                        crate::geometry::wall_polygon_outline_segments(&polygons),
                    );
                    // A single closed loop is the common connected L/T
                    // junction case. Groups with separate loops or holes
                    // retain per-element geometry.
                    if outlines.len() == 1
                        && outlines[0].len() > 3
                        && outlines[0][0].distance(*outlines[0].last().unwrap()) <= 1e-3
                    {
                        if append_joined_wall_prism(
                            bottom,
                            top,
                            p.surfaces.color(material),
                            outlines.into_iter().next().unwrap(),
                            &mut vertices,
                            &mut lines,
                        ) {
                            merged_wall_ids.extend(indices.iter().map(|index| walls[*index].id));
                        }
                    }
                }
            }
        }
    }
    let filter = crate::geometry::ModelViewFilter {
        story,
        selected,
        selection_only,
        marquee,
        outside_marquee,
    };
    for e in &p.elements {
        if !valid_view {
            continue;
        }
        let included = if let Some(read) = cached.as_deref_mut() {
            let opening_host = if let Shape::Opening { host_wall, .. } = e.shape {
                Some(host_wall)
            } else {
                None
            };
            let eligible_filter = if opening_host.is_some() {
                crate::geometry::ModelViewFilter {
                    selection_only: false,
                    ..filter
                }
            } else {
                filter
            };
            match read.model_includes_valid_clip(e.id, eligible_filter) {
                Ok(included) => {
                    included
                        && (opening_host.is_none()
                            || !selection_only
                            || selected.contains(&e.id)
                            || opening_host.is_some_and(|host| selected.contains(&host)))
                }
                Err(d) => {
                    diagnostics.push(d);
                    false
                }
            }
        } else {
            if let Shape::Opening { host_wall, .. } = e.shape {
                crate::geometry::ModelViewFilter {
                    selection_only: false,
                    ..filter
                }
                .includes(p, e)
                    && (!selection_only
                        || selected.contains(&e.id)
                        || selected.contains(&host_wall))
            } else {
                filter.includes(p, e)
            }
        };
        if !included {
            continue;
        }
        if join_3d_display && merged_wall_ids.contains(&e.id) {
            continue;
        }
        let is_zone = matches!(e.shape, Shape::Zone { .. });
        if is_zone && zone_display == crate::view_settings::Zone3dDisplayMode::Hidden {
            continue;
        }
        let base = if is_zone {
            let color = crate::zones::surfaces::zone_display_color(p, e);
            if hovered == Some(e.id) {
                color.map(|v| v * 0.8 + 0.2)
            } else if selected.contains(&e.id) {
                color.map(|v| v * 0.9 + 0.1)
            } else {
                color
            }
        } else if hovered == Some(e.id) {
            [0.55, 0.8, 1.]
        } else if selected.contains(&e.id) {
            [0.31, 0.70, 0.70]
        } else {
            crate::zones::surfaces::element_color(p, e)
        };
        let clip = marquee.filter(|_| !outside_marquee && !selection_only);
        let starts = (vertices.len(), lines.len());
        let zone_starts = (translucent_vertices.len(), zone_lines.len());
        if is_zone {
            let mut z_verts = Vec::new();
            let mut z_edges = Vec::new();
            let z_result = if let Some(read) = cached.as_deref_mut() {
                read.source(e.id).and_then(|handle| {
                    append_source_checked(
                        &handle.source,
                        clip,
                        base,
                        &p.surfaces,
                        Some(e.material),
                        &mut z_verts,
                        &mut z_edges,
                    )
                })
            } else {
                append_element_checked(
                    p,
                    e,
                    clip,
                    base,
                    &mut z_verts,
                    &mut z_edges,
                    &mut wall_queries,
                )
            };
            let z_result = z_result.and_then(|()| {
                apply_cutaway_vertices(
                    p,
                    cutaway,
                    e.id,
                    base,
                    (0, 0),
                    false,
                    &mut z_verts,
                    &mut z_edges,
                )
            });
            match z_result {
                Ok(()) => {
                    let edge_rgb = base.map(|v| (v * 0.55).clamp(0.08, 0.72));
                    for v in &mut z_edges {
                        v.color = edge_rgb;
                    }
                    if zone_display == crate::view_settings::Zone3dDisplayMode::Translucent {
                        translucent_vertices.extend(z_verts);
                    }
                    zone_lines.extend(z_edges);
                }
                Err(diagnostic) => {
                    translucent_vertices.truncate(zone_starts.0);
                    zone_lines.truncate(zone_starts.1);
                    diagnostics.push(diagnostic);
                }
            }
            continue;
        }
        let cut_opening =
            !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::Opening { .. });
        let cut_railing =
            !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::Railing { .. });
        let cut_lamp = !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::Lamp { .. });
        let cut_curtain_wall =
            !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::CurtainWall { .. });
        let cut_corner_window =
            !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::CornerWindow { .. });
        let cut_skylight =
            !cutaway.active_planes().is_empty() && matches!(e.shape, Shape::Skylight { .. });
        let result = if let Some(read) = cached.as_deref_mut() {
            read.source(e.id).and_then(|handle| {
                if cut_opening
                    && let crate::derivation_cache::GeometrySource::Opening(g) =
                        handle.source.as_ref()
                {
                    return append_cut_opening(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        &mut vertices,
                        &mut lines,
                    );
                }
                if cut_railing
                    && let crate::derivation_cache::GeometrySource::Railing(g) =
                        handle.source.as_ref()
                {
                    return append_cut_railing(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        base,
                        &mut vertices,
                        &mut lines,
                    );
                }
                if cut_curtain_wall
                    && let crate::derivation_cache::GeometrySource::CurtainWall(g) =
                        handle.source.as_ref()
                {
                    return append_cut_curtain_wall(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        base,
                        &mut vertices,
                        &mut lines,
                    );
                }
                if cut_corner_window
                    && let crate::derivation_cache::GeometrySource::CornerWindow(g) =
                        handle.source.as_ref()
                {
                    return append_cut_corner_window(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        base,
                        &mut vertices,
                        &mut lines,
                    );
                }
                if cut_skylight
                    && let crate::derivation_cache::GeometrySource::Skylight(g) =
                        handle.source.as_ref()
                {
                    return append_cut_skylight(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        base,
                        &mut vertices,
                        &mut lines,
                    );
                }
                if cut_lamp
                    && let crate::derivation_cache::GeometrySource::Lamp(g) = handle.source.as_ref()
                {
                    return append_cut_lamp(
                        p,
                        cutaway,
                        e.id,
                        &g.geometry,
                        clip,
                        base,
                        &mut vertices,
                        &mut lines,
                    );
                }
                append_source_checked(
                    &handle.source,
                    clip,
                    base,
                    &p.surfaces,
                    Some(e.material),
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_opening {
            wall_queries.opening(e.id).and_then(|g| {
                append_cut_opening(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_railing {
            crate::railing::derive(p, e).and_then(|g| {
                append_cut_railing(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    base,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_curtain_wall {
            crate::curtain_wall::derive(p, e).and_then(|g| {
                append_cut_curtain_wall(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    base,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_corner_window {
            crate::corner_window::derive(p, e).and_then(|g| {
                append_cut_corner_window(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    base,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_skylight {
            crate::skylight::derive(p, e).and_then(|g| {
                append_cut_skylight(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    base,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else if cut_lamp {
            crate::lamp::derive(p, e).and_then(|g| {
                append_cut_lamp(
                    p,
                    cutaway,
                    e.id,
                    &g.geometry,
                    clip,
                    base,
                    &mut vertices,
                    &mut lines,
                )
            })
        } else {
            append_element_checked(
                p,
                e,
                clip,
                base,
                &mut vertices,
                &mut lines,
                &mut wall_queries,
            )
        };
        let result = result.and_then(|()| {
            if matches!(e.shape, Shape::Wall { .. }) {
                apply_wall_surface_attributes(p, e, &mut vertices[starts.0..]);
            }
            if cut_opening || cut_railing || cut_lamp {
                Ok(())
            } else {
                apply_cutaway_vertices(
                    p,
                    cutaway,
                    e.id,
                    base,
                    starts,
                    true,
                    &mut vertices,
                    &mut lines,
                )
            }
        });
        if let Err(diagnostic) = result {
            vertices.truncate(starts.0);
            lines.truncate(starts.1);
            diagnostics.push(diagnostic);
        }
    }
    if valid_view && !selection_only && p.plan_options.active_worksheet.is_none() {
        if let Some(terrain) = &p.site.terrain {
            let result = (|| {
                terrain.geometry.validate()?;
                if outside_marquee && let Some(area) = marquee {
                    let inside = terrain.geometry.faces.iter().all(|&f| {
                        terrain.geometry.triangle(f).is_ok_and(|v| {
                            let xy = v.map(|p| Point::new(p[0], p[1]));
                            crate::geometry::path_fully_inside_polygon(&xy, true, &area.vertices)
                                && area.z_range.is_none_or(|(lo, hi)| {
                                    v.iter().all(|p| p[2] >= lo && p[2] <= hi)
                                })
                        })
                    });
                    if inside {
                        return Ok::<(), String>(());
                    }
                }
                let clip = marquee.filter(|_| !outside_marquee);
                let mesh = terrain.geometry.mesh(
                    clip.map(|a| a.vertices.as_slice()),
                    clip.and_then(|a| a.z_range),
                )?;
                let starts = (vertices.len(), lines.len());
                append_lit_mesh(
                    &mesh,
                    [0.49, 0.57, 0.38],
                    MeshStyle::Section,
                    &mut vertices,
                    &mut lines,
                );
                apply_cutaway_vertices(
                    p,
                    cutaway,
                    0,
                    [0.49, 0.57, 0.38],
                    starts,
                    false,
                    &mut vertices,
                    &mut lines,
                )
                .map_err(|d| d.message)?;
                Ok(())
            })();
            if let Err(message) = result {
                diagnostics.push(GeometryDiagnostic::error(
                    0,
                    "TERRAIN_DISPLAY_INVALID",
                    "terrain",
                    message,
                ));
            }
        }
    }
    apply_model_style(
        p.plan_options.model_3d_style,
        &mut vertices,
        &mut lines,
        grid_line_count,
    );
    if p.plan_options.model_3d_style == crate::view_settings::Model3dStyle::Wireframe {
        translucent_vertices.clear();
    }
    // Keep explicit Zone boundary lines visible even in Shaded mode when the
    // user opted into Wireframe or Translucent Zones.
    lines.extend(zone_lines);
    CpuScene {
        vertices,
        translucent_vertices,
        lines,
        grid_vertices: grid_line_count,
        diagnostics,
    }
}

/// Clip the exact colored triangles already emitted by the shared source
/// adapters. Input face colors survive; only new caps receive cut attributes.
fn apply_cutaway_vertices(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    element_color: [f32; 3],
    starts: (usize, usize),
    cap: bool,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let planes = cutaway.active_planes();
    if planes.is_empty() {
        return Ok(());
    }
    let triangles: Vec<_> = vertices[starts.0..]
        .chunks_exact(3)
        .map(|t| [0, 1, 2].map(|i| glam::DVec3::from_array(t[i].position)))
        .collect();
    let edges = lines[starts.1..]
        .chunks_exact(2)
        .map(|e| {
            [
                glam::DVec3::from_array(e[0].position),
                glam::DVec3::from_array(e[1].position),
            ]
        })
        .collect();
    let source_vertices: Vec<_> = vertices[starts.0..]
        .chunks_exact(3)
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let line_colors: Vec<_> = lines[starts.1..]
        .chunks_exact(2)
        .map(|e| e[0].color)
        .collect();
    let clipped = crate::cutaway_geometry::clip_mesh(
        &crate::derived_geometry::SurfaceMesh { triangles, edges },
        planes,
        cap,
    );
    vertices.truncate(starts.0);
    lines.truncate(starts.1);
    let clipped = clipped
        .map_err(|m| GeometryDiagnostic::error(id, "CUTAWAY_DISPLAY_INVALID", "cutaway", m))?;
    let cap_color = if cutaway.attributes.use_element_attributes {
        element_color
    } else {
        project.surfaces.color(cutaway.attributes.surface)
    };
    for triangle in clipped.triangles {
        let [a, b, c] = triangle.points;
        match triangle.source {
            crate::cutaway_geometry::SurfaceOrigin::Input(index) => {
                let source = &source_vertices[index];
                for point in [a, b, c] {
                    vertices.push(clipped_material_vertex(point, source));
                }
            }
            crate::cutaway_geometry::SurfaceOrigin::Cap(_) => {
                push_triangle(vertices, a, b, c, cap_color)
            }
        }
    }
    let edge_color = if cutaway.attributes.use_element_attributes {
        element_color.map(|c| c * 0.42)
    } else {
        cut_pen_color(cutaway.attributes.pen)
    };
    for ([a, b], source) in clipped.edges.into_iter().zip(clipped.edge_sources) {
        let color = match source {
            crate::cutaway_geometry::SurfaceOrigin::Input(index) => line_colors[index],
            crate::cutaway_geometry::SurfaceOrigin::Cap(_) => edge_color,
        };
        lines.extend([vertex(a, color), vertex(b, color)]);
    }
    Ok(())
}

/// Clip-generated points stay on their original face. Interpolate its UVs in
/// object-space projection rather than resetting the texture at the cut line.
fn clipped_material_vertex(point: glam::DVec3, source: &[Vertex; 3]) -> Vertex {
    let [a, b, c] = source.map(|v| glam::DVec3::from_array(v.position));
    let (u, v, w) = (b - a, c - a, point - a);
    let (uu, uv, vv, wu, wv) = (u.dot(u), u.dot(v), v.dot(v), w.dot(u), w.dot(v));
    let determinant = uu * vv - uv * uv;
    let mut result = vertex(point, source[0].color);
    if determinant.abs() > f64::MIN_POSITIVE {
        let beta = (vv * wu - uv * wv) / determinant;
        let gamma = (uu * wv - uv * wu) / determinant;
        let alpha = 1. - beta - gamma;
        result.uv = std::array::from_fn(|i| {
            (alpha * f64::from(source[0].uv[i])
                + beta * f64::from(source[1].uv[i])
                + gamma * f64::from(source[2].uv[i])) as f32
        });
        result.texture_layer = source[0].texture_layer;
    }
    result
}

// Original indexed palette until OpenArchi has a project-wide pen table.
// These are explicit OpenArchi colors, not Archicad project attribute values.
fn cut_pen_color(pen: u16) -> [f32; 3] {
    const COLORS: [[f32; 3]; 8] = [
        [0.08, 0.08, 0.08],
        [0.75, 0.12, 0.12],
        [0.12, 0.5, 0.18],
        [0.12, 0.28, 0.8],
        [0.65, 0.18, 0.65],
        [0.1, 0.6, 0.65],
        [0.75, 0.55, 0.1],
        [0.45, 0.45, 0.45],
    ];
    COLORS[usize::from(pen.saturating_sub(1)) % COLORS.len()]
}

/// Closed joinery pieces and an open glass sheet have different cap semantics.
/// A sheet must never make otherwise valid window frames disappear.
fn append_cut_opening(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    opening: &crate::opening_geometry::OpeningSnapshot,
    clip: Option<&MarqueeArea>,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|a| a.vertices.as_slice());
    let z = clip.and_then(|a| a.z_range);
    for (role, part) in &opening.joinery {
        let mesh = part
            .clipped(xy, z)
            .map_err(|m| GeometryDiagnostic::error(id, "OPENING_CLIP_FAILED", "cutaway", m))?;
        let color = match role {
            crate::opening_joinery::PartRole::Frame => [0.72, 0.70, 0.64],
            crate::opening_joinery::PartRole::Leaf => [0.62, 0.43, 0.27],
        };
        let starts = (vertices.len(), lines.len());
        append_lit_mesh(&mesh, color, MeshStyle::Wall, vertices, lines);
        apply_cutaway_vertices(project, cutaway, id, color, starts, true, vertices, lines)?;
    }
    if let Some(pane) = &opening.pane {
        let mesh = pane
            .clipped(xy, z)
            .map_err(|m| GeometryDiagnostic::error(id, "OPENING_CLIP_FAILED", "cutaway", m))?;
        let starts = (vertices.len(), lines.len());
        let color = [0.55, 0.74, 0.82];
        for [a, b, c] in mesh.triangles {
            push_triangle(vertices, a, b, c, color);
        }
        let cap = pane.representation == crate::opening_geometry::PaneRepresentation::DisplayBox;
        apply_cutaway_vertices(project, cutaway, id, color, starts, cap, vertices, lines)?;
    }
    Ok(())
}
/// Railing members can intersect. Apply cuts to each member so cap generation
/// never treats the combined overlapping mesh as a single closed solid.
fn append_cut_corner_window(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    cw: &crate::corner_window::CornerWindowSnapshot,
    clip: Option<&MarqueeArea>,
    color: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|area| area.vertices.as_slice());
    let z = clip.and_then(|area| area.z_range);
    let glass = [0.62_f32, 0.78, 0.88];
    for component in &cw.components {
        let mesh = component.clipped(xy, z).map_err(|message| {
            GeometryDiagnostic::error(id, "CORNER_WINDOW_CLIP_FAILED", "cutaway", message)
        })?;
        let starts = (vertices.len(), lines.len());
        let part_color = match component.material_role {
            crate::corner_window::MaterialRole::Frame => color,
            crate::corner_window::MaterialRole::Glass => glass,
        };
        append_lit_mesh(&mesh, part_color, MeshStyle::Section, vertices, lines);
        apply_cutaway_vertices(
            project, cutaway, id, part_color, starts, true, vertices, lines,
        )?;
    }
    Ok(())
}

fn append_cut_skylight(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    sk: &crate::skylight::SkylightSnapshot,
    clip: Option<&MarqueeArea>,
    color: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|area| area.vertices.as_slice());
    let z = clip.and_then(|area| area.z_range);
    let glass = [0.62_f32, 0.78, 0.88];
    for component in &sk.components {
        let mesh = component.clipped(xy, z).map_err(|message| {
            GeometryDiagnostic::error(id, "SKYLIGHT_CLIP_FAILED", "cutaway", message)
        })?;
        let starts = (vertices.len(), lines.len());
        let part_color = match component.material_role {
            crate::skylight::MaterialRole::Frame => color,
            crate::skylight::MaterialRole::Glass => glass,
        };
        append_lit_mesh(&mesh, part_color, MeshStyle::Section, vertices, lines);
        apply_cutaway_vertices(
            project, cutaway, id, part_color, starts, true, vertices, lines,
        )?;
    }
    Ok(())
}

fn append_cut_curtain_wall(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    curtain_wall: &crate::curtain_wall::CurtainWallSnapshot,
    clip: Option<&MarqueeArea>,
    color: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|area| area.vertices.as_slice());
    let z = clip.and_then(|area| area.z_range);
    let frame_color = curtain_wall
        .frame_surface
        .and_then(|id| project.surfaces.surface(id))
        .map_or(color, |surface| surface.rgb_f32());
    let panel_color = curtain_wall
        .panel_surface
        .and_then(|id| project.surfaces.surface(id))
        .map_or(color, |surface| surface.rgb_f32());
    for component in &curtain_wall.components {
        let mesh = component.clipped(xy, z).map_err(|message| {
            GeometryDiagnostic::error(id, "CURTAIN_WALL_CLIP_FAILED", "cutaway", message)
        })?;
        let starts = (vertices.len(), lines.len());
        let part_color = match component.material_role {
            crate::curtain_wall::MaterialRole::Frame => frame_color,
            crate::curtain_wall::MaterialRole::Glass => panel_color,
        };
        append_lit_mesh(&mesh, part_color, MeshStyle::Section, vertices, lines);
        apply_cutaway_vertices(
            project, cutaway, id, part_color, starts, true, vertices, lines,
        )?;
    }
    Ok(())
}

fn append_cut_lamp(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    lamp: &crate::lamp::LampSnapshot,
    clip: Option<&MarqueeArea>,
    color: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|area| area.vertices.as_slice());
    let z = clip.and_then(|area| area.z_range);
    for component in &lamp.components {
        let mesh = component.clipped(xy, z).map_err(|message| {
            GeometryDiagnostic::error(id, "LAMP_CLIP_FAILED", "cutaway", message)
        })?;
        let starts = (vertices.len(), lines.len());
        append_lit_mesh(&mesh, color, MeshStyle::Section, vertices, lines);
        apply_cutaway_vertices(project, cutaway, id, color, starts, true, vertices, lines)?;
    }
    Ok(())
}

fn append_cut_railing(
    project: &Project,
    cutaway: &crate::cutaway::CutawayDocument,
    id: u64,
    railing: &crate::railing::RailingSnapshot,
    clip: Option<&MarqueeArea>,
    color: [f32; 3],
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
) -> Result<(), GeometryDiagnostic> {
    let xy = clip.map(|area| area.vertices.as_slice());
    let z = clip.and_then(|area| area.z_range);
    for component in &railing.components {
        let mesh = component.clipped(xy, z).map_err(|message| {
            GeometryDiagnostic::error(id, "RAILING_CLIP_FAILED", "cutaway", message)
        })?;
        let starts = (vertices.len(), lines.len());
        append_lit_mesh(&mesh, color, MeshStyle::Section, vertices, lines);
        apply_cutaway_vertices(project, cutaway, id, color, starts, true, vertices, lines)?;
    }
    Ok(())
}

#[cfg(test)]
mod railing_display_tests {
    use super::*;

    #[test]
    fn railing_render_cut_caps_each_member_and_keeps_the_low_gap_open() {
        let project = Project::default();
        let spec = crate::railing::RailingSpec {
            rail_top_heights: vec![0.5],
            ..Default::default()
        };
        let railing = crate::railing::snapshot(&spec, 0.).unwrap();
        let cutaway = crate::cutaway::CutawayDocument {
            enabled: true,
            planes: vec![crate::cutaway::CuttingPlane::new(1, [1., 0., 0.], 1.5).unwrap()],
            next_id: 2,
            ..Default::default()
        };
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_cut_railing(
            &project,
            &cutaway,
            1,
            &railing,
            None,
            [0.5; 3],
            &mut vertices,
            &mut lines,
        )
        .unwrap();
        let expected: usize = railing
            .components
            .iter()
            .map(|component| {
                crate::cutaway_geometry::clip_mesh(component.mesh(), cutaway.active_planes(), true)
                    .unwrap()
                    .triangles
                    .len()
            })
            .sum();
        assert_eq!(vertices.len(), expected * 3);
        assert!(!vertices.is_empty() && !lines.is_empty());
        assert!(
            vertices
                .iter()
                .all(|vertex| vertex.position[0] <= 1.5 + 1e-9)
        );
        let origin = glam::DVec3::new(0.5, -1., 0.2);
        assert!(vertices.chunks_exact(3).all(|triangle| {
            let [a, b, c] = [0, 1, 2].map(|i| glam::DVec3::from_array(triangle[i].position));
            crate::geometry::ray_triangle(origin, glam::DVec3::Y, a, b, c).is_none()
        }));
    }
}

#[cfg(test)]
mod morph_display_tests {
    use super::*;

    #[test]
    fn morph_render_emits_actual_shell_and_cutaway_keeps_the_tunnel() {
        let mut project = Project::default();
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Morph {
                spec: crate::cutaway_view::morph_tube_test_spec(),
            },
        );
        let element = project.elements.iter().find(|e| e.id == id).unwrap();
        let source = crate::derivation_cache::GeometrySource::Morph(
            crate::morph::derive(&project, element).unwrap(),
        );
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_source_checked(
            &source,
            None,
            [0.5; 3],
            &project.surfaces,
            Some(element.material),
            &mut vertices,
            &mut lines,
        )
        .unwrap();
        assert_eq!(vertices.len() / 3, 32);
        let cutaway = crate::cutaway::CutawayDocument {
            enabled: true,
            planes: vec![crate::cutaway::CuttingPlane::new(1, [0., 0., 1.], 1.).unwrap()],
            next_id: 2,
            ..Default::default()
        };
        apply_cutaway_vertices(
            &project,
            &cutaway,
            id,
            [0.5; 3],
            (0, 0),
            true,
            &mut vertices,
            &mut lines,
        )
        .unwrap();
        let mesh = crate::derived_geometry::SurfaceMesh {
            triangles: vertices
                .chunks_exact(3)
                .map(|v| [0, 1, 2].map(|i| glam::DVec3::from_array(v[i].position)))
                .collect(),
            edges: vec![],
        };
        assert!(
            (crate::derived_geometry::inspect_closed_surface(&mesh.triangles)
                .unwrap()
                .signed_volume_m3
                - 12.)
                .abs()
                < 1e-8
        );
        assert_eq!(
            crate::morph::ray_hit_mesh(&mesh, glam::DVec3::new(2., 2., 3.), -glam::DVec3::Z)
                .unwrap(),
            None
        );
    }
}
fn apply_model_style(
    style: crate::view_settings::Model3dStyle,
    vertices: &mut Vec<Vertex>,
    lines: &mut Vec<Vertex>,
    grid_lines: usize,
) {
    match style {
        crate::view_settings::Model3dStyle::Wireframe => vertices.clear(),
        crate::view_settings::Model3dStyle::Shaded => lines.truncate(grid_lines),
        crate::view_settings::Model3dStyle::ShadedWithEdges => {}
    }
}

#[derive(Clone, Copy, Default, Debug, serde::Serialize)]
pub struct SceneCacheStats {
    pub hits: usize,
    pub builds: usize,
}
/// One bounded last-view result. Source geometry and view/style identity remain
/// separate; changing a presentation setting never invalidates source solids.
pub struct CpuSceneCache {
    enabled: bool,
    key: Option<[u8; 32]>,
    scene: CpuScene,
    stats: SceneCacheStats,
}
impl Default for CpuSceneCache {
    fn default() -> Self {
        Self {
            enabled: true,
            key: None,
            scene: CpuScene::default(),
            stats: SceneCacheStats::default(),
        }
    }
}
impl CpuSceneCache {
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.key = None;
    }
    pub fn stats(&self) -> SceneCacheStats {
        self.stats
    }
    /// Bounded comparison of authored prisms from the authoritative project.
    /// Ignores the active-option filter: both complete candidate versions are
    /// visible. The default call has no selection tint. No second Project.
    pub fn prepare_comparison(
        &mut self,
        p: &Project,
        ids: &[u64],
        read: &mut crate::derivation_cache::GeometryRead<'_>,
    ) -> &CpuScene {
        self.prepare_comparison_selected(p, ids, &[], read)
    }
    pub fn prepare_comparison_selected(
        &mut self,
        p: &Project,
        ids: &[u64],
        selected: &[u64],
        read: &mut crate::derivation_cache::GeometryRead<'_>,
    ) -> &CpuScene {
        let invalid = |id, message: String| {
            GeometryDiagnostic::error(id, "COMPARISON_SOURCE_INVALID", "comparison", message)
        };
        let key = (|| {
            if !read.matches_project(p) {
                return Err(invalid(
                    0,
                    "Geometry read belongs to a different Project".into(),
                ));
            }
            if ids.is_empty() || ids.len() > 32 || ids.windows(2).any(|w| w[0] >= w[1]) {
                return Err(invalid(
                    0,
                    "Candidate 3D preview needs 1–32 unique ascending object IDs".into(),
                ));
            }
            let mut inputs = Vec::with_capacity(ids.len());
            for id in ids {
                let e = p
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .ok_or_else(|| invalid(*id, "Comparison object is missing".into()))?;
                if !matches!(e.shape, Shape::ConceptMass { .. } | Shape::Zone { .. }) {
                    return Err(invalid(
                        *id,
                        "Candidate 3D preview supports concept masses and Zones only".into(),
                    ));
                }
                inputs.push((
                    *id,
                    read.source(*id)?.identity.input_fingerprint,
                    e.material,
                ));
            }
            crate::derived_geometry::input_fingerprint(
                &(
                    "candidate_comparison_selection_v2",
                    selected,
                    inputs,
                    p.plan_options.model_3d_style,
                    &p.plan_options.cutaway,
                    &p.surfaces.readback(),
                ),
                0.,
            )
            .map_err(|m| invalid(0, m))
        })();
        let key = match key {
            Ok(key) => key,
            Err(d) => {
                self.key = None;
                self.scene = CpuScene {
                    diagnostics: vec![d],
                    ..Default::default()
                };
                return &self.scene;
            }
        };
        if self.enabled && self.key == Some(key) {
            self.stats.hits += 1;
            return &self.scene;
        }
        let mut scene = CpuScene::default();
        for id in ids {
            let e = p
                .elements
                .iter()
                .find(|e| e.id == *id)
                .expect("validated comparison object");
            let starts = (scene.vertices.len(), scene.lines.len());
            let result = read.source(*id).and_then(|g| {
                append_source_checked(
                    &g.source,
                    None,
                    if selected.contains(id) {
                        [0.18, 0.68, 0.40]
                    } else {
                        crate::zones::surfaces::element_color(p, e)
                    },
                    &p.surfaces,
                    Some(e.material),
                    &mut scene.vertices,
                    &mut scene.lines,
                )
            });
            let result = result.and_then(|()| {
                apply_cutaway_vertices(
                    p,
                    &p.plan_options.cutaway,
                    *id,
                    crate::zones::surfaces::element_color(p, e),
                    starts,
                    true,
                    &mut scene.vertices,
                    &mut scene.lines,
                )
            });
            if let Err(d) = result {
                scene.diagnostics.push(d);
            }
        }
        apply_model_style(
            p.plan_options.model_3d_style,
            &mut scene.vertices,
            &mut scene.lines,
            0,
        );
        if !scene.diagnostics.is_empty() {
            scene.vertices.clear();
            scene.lines.clear();
        }
        self.scene = scene;
        self.key = Some(key);
        self.stats.builds += 1;
        &self.scene
    }
    /// Frozen review scene: derives source geometry straight from snapshot
    /// elements through the same shared per-shape derivations as the live
    /// cache. Nothing reads the live project, so history views cannot drift.
    pub fn prepare_review_frozen(
        &mut self,
        snapshot_key: &str,
        elements: &[Element],
        base_z: f64,
        selected: &[u64],
        surfaces: &crate::surfaces::SurfaceLibrary,
        style: crate::view_settings::Model3dStyle,
    ) -> &CpuScene {
        let invalid = |message: String| {
            GeometryDiagnostic::error(0, "REVIEW_SOURCE_INVALID", "review", message)
        };
        let key = match crate::derived_geometry::input_fingerprint(
            &(snapshot_key, selected, style, surfaces.readback()),
            0.,
        ) {
            Ok(k) => k,
            Err(m) => {
                self.key = None;
                self.scene = CpuScene {
                    diagnostics: vec![invalid(m)],
                    ..Default::default()
                };
                return &self.scene;
            }
        };
        if self.enabled && self.key == Some(key) {
            self.stats.hits += 1;
            return &self.scene;
        }
        let mut scene = CpuScene::default();
        for e in elements {
            let fallback = surfaces.color(e.material);
            let color = match &e.shape {
                Shape::Zone { spec } => spec.surface.color(surfaces, fallback),
                _ => fallback,
            };
            let derived = match &e.shape {
                Shape::ConceptMass { .. } => crate::concept_mass::derive(e, base_z)
                    .map(crate::derivation_cache::GeometrySource::ConceptMass),
                Shape::Zone { .. } => crate::zones::derive(e, base_z)
                    .map(crate::derivation_cache::GeometrySource::Zone),
                _ => Err(invalid(format!(
                    "Element {} is not a review domain object",
                    e.id
                ))),
            };
            let result = derived.and_then(|source| {
                append_source_checked(
                    &source,
                    None,
                    if selected.contains(&e.id) {
                        [0.18, 0.68, 0.40]
                    } else {
                        color
                    },
                    surfaces,
                    Some(e.material),
                    &mut scene.vertices,
                    &mut scene.lines,
                )
            });
            if let Err(d) = result {
                scene.diagnostics.push(d);
            }
        }
        apply_model_style(style, &mut scene.vertices, &mut scene.lines, 0);
        if !scene.diagnostics.is_empty() {
            scene.vertices.clear();
            scene.lines.clear();
        }
        self.scene = scene;
        self.key = Some(key);
        self.stats.builds += 1;
        &self.scene
    }
    pub fn prepare(
        &mut self,
        p: &Project,
        view: SceneView<'_>,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
    ) -> &CpuScene {
        self.prepare_with_cutaway(p, view, read, None)
    }
    pub fn prepare_with_cutaway(
        &mut self,
        p: &Project,
        view: SceneView<'_>,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
        cutaway: Option<&crate::cutaway::CutawayDocument>,
    ) -> &CpuScene {
        if !read.matches_project(p) {
            self.key = None;
            self.scene = CpuScene {
                diagnostics: vec![GeometryDiagnostic::error(
                    0,
                    "GEOMETRY_READ_PROJECT_MISMATCH",
                    "geometry",
                    "Geometry read belongs to a different Project",
                )],
                ..Default::default()
            };
            return &self.scene;
        }
        let styles: Vec<_> = p
            .elements
            .iter()
            .map(|e| {
                (
                    &e.layer,
                    e.material,
                    e.worksheet,
                    e.renovation,
                    e.design_option,
                    e.wall_settings.as_ref().map(|s| &s.model),
                )
            })
            .collect();
        let stories: Vec<_> = p.stories.iter().map(|s| (s.id, s.elevation)).collect();
        let clip = view.marquee.map(|m| {
            (
                &m.vertices,
                m.z_range,
                m.story,
                m.scope == crate::editor::MarqueeScope::AllStories,
            )
        });
        let key = crate::derived_geometry::input_fingerprint(
            &(
                read.input_keys(),
                crate::column_clip::CLIP_ALGORITHM_VERSION,
                styles,
                stories,
                &p.layers,
                &p.grid_settings,
                &p.site.terrain.as_ref().map(|t| &t.geometry),
                &p.plan_options,
                cutaway,
                &p.surfaces.readback(),
                &p.design_options,
                (
                    view.selected,
                    view.hovered,
                    view.story,
                    clip,
                    view.outside_marquee,
                    view.selection_only,
                ),
            ),
            0.,
        );
        let key = match key {
            Ok(key) => key,
            Err(message) => {
                self.key = None;
                self.scene = CpuScene {
                    diagnostics: vec![GeometryDiagnostic::error(
                        0,
                        "SCENE_INPUT_IDENTITY",
                        "display",
                        message,
                    )],
                    ..Default::default()
                };
                return &self.scene;
            }
        };
        if self.enabled && self.key == Some(key) {
            self.stats.hits += 1;
            return &self.scene;
        }
        self.scene = prepare_scene_with_cutaway(p, view, Some(read), cutaway);
        self.key = Some(key);
        self.stats.builds += 1;
        &self.scene
    }
}
fn material_key(
    library: &crate::surfaces::SurfaceLibrary,
) -> Vec<(
    crate::surfaces::SurfaceId,
    std::sync::Arc<crate::surfaces::ImportedSurface>,
)> {
    library
        .surfaces
        .iter()
        .filter_map(|s| {
            s.imported
                .as_ref()
                .filter(|i| i.texture.is_some())
                .map(|i| (s.id, i.clone()))
        })
        .collect()
}
fn texture_layer(library: &crate::surfaces::SurfaceLibrary, id: crate::surfaces::SurfaceId) -> f32 {
    library
        .surfaces
        .iter()
        .filter(|s| s.imported.as_ref().is_some_and(|i| i.texture.is_some()))
        .position(|s| s.id == id)
        .map_or(0., |i| (i + 1) as f32)
}
fn material_bind(
    state: &RenderState,
    layout: &wgpu::BindGroupLayout,
    key: &[(
        crate::surfaces::SurfaceId,
        std::sync::Arc<crate::surfaces::ImportedSurface>,
    )],
) -> Result<wgpu::BindGroup, String> {
    if key.len() > 128 {
        return Err("SURFACE_GPU_TEXTURE_LIMIT".into());
    }
    let layers = key.len() as u32 + 1;
    let texture = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Embedded surface images"),
        size: wgpu::Extent3d {
            width: 256,
            height: 256,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for layer in 0..layers {
        let bytes = if layer == 0 {
            vec![255; 256 * 256 * 4]
        } else {
            let image = key[layer as usize - 1]
                .1
                .texture
                .as_ref()
                .ok_or("SURFACE_IMAGE_MISSING")?;
            let bytes = crate::gsm::surface_catalog::hex_decode(&image.png_hex)?;
            let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(512);
            limits.max_image_height = Some(512);
            limits.max_alloc = Some(4 * 1024 * 1024);
            reader.limits(limits);
            let image = reader.decode().map_err(|e| e.to_string())?;
            image
                .resize_exact(256, 256, image::imageops::FilterType::Triangle)
                .to_rgba8()
                .into_raw()
        };
        state.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024),
                rows_per_image: Some(256),
            },
            wgpu::Extent3d {
                width: 256,
                height: 256,
                depth_or_array_layers: 1,
            },
        );
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let sampler = state.device.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    Ok(state.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Material textures"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&sampler),
            },
        ],
    }))
}
pub struct SceneRenderer {
    scene: CpuSceneCache,
    cad: CadGpuCache,
    state: RenderState,
    pipeline: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    cad_xray: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    material_bind: wgpu::BindGroup,
    material_layout: wgpu::BindGroupLayout,
    material_key: Vec<(
        crate::surfaces::SurfaceId,
        std::sync::Arc<crate::surfaces::ImportedSurface>,
    )>,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    multisample: wgpu::TextureView,
    pub texture: egui::TextureId,
    pub diagnostics: Vec<GeometryDiagnostic>,
    size: [u32; 2],
}
impl SceneRenderer {
    pub(crate) fn preview_renderer(&self) -> Self {
        Self::new(self.state.clone())
    }
    pub fn new(state: RenderState) -> Self {
        let device = &state.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("OpenArchi scene"),
            source: wgpu::ShaderSource::Wgsl(include_str!("scene.wgsl").into()),
        });
        let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Camera"),
            contents: bytemuck::cast_slice(&glam::Mat4::IDENTITY.to_cols_array()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let cad_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("CAD camera"),
            contents: bytemuck::cast_slice(&glam::Mat4::IDENTITY.to_cols_array()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let cad_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("CAD camera"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: cad_uniform.as_entire_binding(),
            }],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Surface images"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let material_bind =
            material_bind(&state, &material_layout, &[]).expect("white material image");
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let make = |topology, write, bias, compare, fragment_entry, blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("Architectural mesh"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: 36,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x2,3=>Float32],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(write),
                    depth_compare: Some(compare),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState {
                        constant: bias,
                        slope_scale: 0.,
                        clamp: 0.,
                    },
                }),
                multisample: wgpu::MultisampleState {
                    count: 4,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment_entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = make(
            wgpu::PrimitiveTopology::TriangleList,
            true,
            1,
            wgpu::CompareFunction::LessEqual,
            "fs_main",
            None,
        );
        let translucent = make(
            wgpu::PrimitiveTopology::TriangleList,
            false,
            -2,
            wgpu::CompareFunction::LessEqual,
            "fs_translucent",
            Some(wgpu::BlendState::ALPHA_BLENDING),
        );
        let lines = make(
            wgpu::PrimitiveTopology::LineList,
            false,
            0,
            wgpu::CompareFunction::LessEqual,
            "fs_main",
            None,
        );
        let cad_xray = make(
            wgpu::PrimitiveTopology::LineList,
            false,
            0,
            wgpu::CompareFunction::Always,
            "fs_main",
            None,
        );
        let (color, depth, multisample) = Self::targets(device, [2, 2]);
        let texture = state.renderer.write().register_native_texture(
            device,
            &color,
            wgpu::FilterMode::Linear,
        );
        Self {
            scene: CpuSceneCache::default(),
            cad: CadGpuCache {
                key: None,
                lines: [None, None],
                count: [0, 0],
                origin: glam::DVec3::ZERO,
                uniform: cad_uniform,
                bind: cad_bind,
            },
            state,
            pipeline,
            translucent,
            lines,
            cad_xray,
            uniform,
            bind,
            material_bind,
            material_layout,
            material_key: Vec::new(),
            color,
            depth,
            multisample,
            texture,
            diagnostics: Vec::new(),
            size: [2, 2],
        }
    }
    fn targets(
        d: &wgpu::Device,
        size: [u32; 2],
    ) -> (wgpu::TextureView, wgpu::TextureView, wgpu::TextureView) {
        let make = |format, usage, sample_count| {
            d.create_texture(&wgpu::TextureDescriptor {
                label: Some("Scene target"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
            .create_view(&Default::default())
        };
        (
            make(
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | if cfg!(test) {
                        wgpu::TextureUsages::COPY_SRC
                    } else {
                        wgpu::TextureUsages::empty()
                    },
                1,
            ),
            make(
                wgpu::TextureFormat::Depth32Float,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
                4,
            ),
            make(
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
                4,
            ),
        )
    }
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        p: &Project,
        selected: &[u64],
        hovered: Option<u64>,
        camera: &Camera,
        size: [u32; 2],
        story: Option<u32>,
        marquee: Option<&MarqueeArea>,
        outside_marquee: bool,
        selection_only: bool,
    ) {
        self.render_geometry(
            p,
            selected,
            hovered,
            camera,
            size,
            story,
            marquee,
            outside_marquee,
            selection_only,
            None,
            None,
            None,
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub fn render_cached(
        &mut self,
        p: &Project,
        selected: &[u64],
        hovered: Option<u64>,
        camera: &Camera,
        size: [u32; 2],
        story: Option<u32>,
        marquee: Option<&MarqueeArea>,
        outside_marquee: bool,
        selection_only: bool,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
    ) {
        self.render_geometry(
            p,
            selected,
            hovered,
            camera,
            size,
            story,
            marquee,
            outside_marquee,
            selection_only,
            Some(read),
            None,
            None,
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_cutaway(
        &mut self,
        p: &Project,
        selected: &[u64],
        hovered: Option<u64>,
        camera: &Camera,
        size: [u32; 2],
        story: Option<u32>,
        marquee: Option<&MarqueeArea>,
        outside_marquee: bool,
        selection_only: bool,
        cutaway: Option<&crate::cutaway::CutawayDocument>,
    ) {
        self.render_geometry(
            p,
            selected,
            hovered,
            camera,
            size,
            story,
            marquee,
            outside_marquee,
            selection_only,
            None,
            None,
            cutaway,
        );
    }
    #[allow(clippy::too_many_arguments)]
    pub fn render_cached_with_cutaway(
        &mut self,
        p: &Project,
        selected: &[u64],
        hovered: Option<u64>,
        camera: &Camera,
        size: [u32; 2],
        story: Option<u32>,
        marquee: Option<&MarqueeArea>,
        outside_marquee: bool,
        selection_only: bool,
        read: &mut crate::derivation_cache::GeometryRead<'_>,
        cutaway: Option<&crate::cutaway::CutawayDocument>,
    ) {
        self.render_geometry(
            p,
            selected,
            hovered,
            camera,
            size,
            story,
            marquee,
            outside_marquee,
            selection_only,
            Some(read),
            None,
            cutaway,
        );
    }
    /// An independent texture on the same device and the same rendering code.
    pub fn sibling(&self) -> Self {
        Self::new(self.state.clone())
    }
    pub fn render_comparison(
        &mut self,
        p: &Project,
        ids: &[u64],
        selected: &[u64],
        camera: &Camera,
        size: [u32; 2],
        read: &mut crate::derivation_cache::GeometryRead<'_>,
    ) {
        self.render_geometry(
            p,
            selected,
            None,
            camera,
            size,
            None,
            None,
            false,
            false,
            Some(read),
            Some(ids),
            None,
        );
    }
    /// Frozen review rendering: same pipelines and camera math as the live
    /// viewport, but the scene derives only from snapshot elements. No CAD
    /// overlay, no cutaway: a history view never edits or hides live geometry.
    #[allow(clippy::too_many_arguments)]
    pub fn render_review_frozen(
        &mut self,
        snapshot_key: &str,
        elements: &[Element],
        base_z: f64,
        selected: &[u64],
        surfaces: &crate::surfaces::SurfaceLibrary,
        style: crate::view_settings::Model3dStyle,
        camera: &Camera,
        size: [u32; 2],
    ) {
        let size = [size[0].clamp(2, 4096), size[1].clamp(2, 4096)];
        let key = material_key(surfaces);
        if self.material_key.len() != key.len()
            || self
                .material_key
                .iter()
                .zip(&key)
                .any(|((a, x), (b, y))| a != b || !std::sync::Arc::ptr_eq(x, y))
        {
            match material_bind(&self.state, &self.material_layout, &key) {
                Ok(bind) => {
                    self.material_bind = bind;
                    self.material_key = key;
                }
                Err(message) => {
                    self.diagnostics = vec![GeometryDiagnostic::error(
                        0,
                        "SURFACE_TEXTURE_GPU_FAILED",
                        "materials",
                        message,
                    )];
                    return;
                }
            }
        }
        let d = &self.state.device;
        if size != self.size {
            (self.color, self.depth, self.multisample) = Self::targets(d, size);
            self.state
                .renderer
                .write()
                .update_egui_texture_from_wgpu_texture(
                    d,
                    &self.color,
                    wgpu::FilterMode::Linear,
                    self.texture,
                );
            self.size = size;
        }
        let origin = camera.target;
        let mut local_camera = camera.clone();
        local_camera.target = glam::DVec3::ZERO;
        self.state.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(
                &local_camera
                    .matrix(size[0] as f64 / size[1] as f64)
                    .as_mat4()
                    .to_cols_array(),
            ),
        );
        let scene = self.scene.prepare_review_frozen(
            snapshot_key,
            elements,
            base_z,
            selected,
            surfaces,
            style,
        );
        self.diagnostics = scene.diagnostics.clone();
        let vertices = &scene.vertices;
        let lines = &scene.lines;
        let gpu_triangles = gpu_vertices(vertices, origin);
        let gpu_lines = gpu_vertices(lines, origin);
        let vb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Review frozen triangles"),
            contents: bytemuck::cast_slice(&gpu_triangles),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let lb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Review frozen edges"),
            contents: bytemuck::cast_slice(&gpu_lines),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let mut encoder = d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Review frozen viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.multisample,
                    depth_slice: None,
                    resolve_target: Some(&self.color),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.89,
                            g: 0.90,
                            b: 0.88,
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &self.material_bind, &[]);
            if !vertices.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..vertices.len() as u32, 0..1);
            }
            if !lines.is_empty() {
                pass.set_pipeline(&self.lines);
                pass.set_vertex_buffer(0, lb.slice(..));
                pass.draw(0..lines.len() as u32, 0..1);
            }
        }
        self.state.queue.submit([encoder.finish()]);
    }
    #[allow(clippy::too_many_arguments)]
    fn render_geometry(
        &mut self,
        p: &Project,
        selected: &[u64],
        hovered: Option<u64>,
        camera: &Camera,
        size: [u32; 2],
        story: Option<u32>,
        marquee: Option<&MarqueeArea>,
        outside_marquee: bool,
        selection_only: bool,
        cached: Option<&mut crate::derivation_cache::GeometryRead<'_>>,
        comparison_ids: Option<&[u64]>,
        cutaway_override: Option<&crate::cutaway::CutawayDocument>,
    ) {
        let size = [size[0].clamp(2, 4096), size[1].clamp(2, 4096)];
        let key = material_key(&p.surfaces);
        if self.material_key.len() != key.len()
            || self
                .material_key
                .iter()
                .zip(&key)
                .any(|((a, x), (b, y))| a != b || !std::sync::Arc::ptr_eq(x, y))
        {
            match material_bind(&self.state, &self.material_layout, &key) {
                Ok(bind) => {
                    self.material_bind = bind;
                    self.material_key = key;
                }
                Err(message) => {
                    self.diagnostics = vec![GeometryDiagnostic::error(
                        0,
                        "SURFACE_TEXTURE_GPU_FAILED",
                        "materials",
                        message,
                    )];
                    return;
                }
            }
        }
        let d = &self.state.device;
        if size != self.size {
            (self.color, self.depth, self.multisample) = Self::targets(d, size);
            self.state
                .renderer
                .write()
                .update_egui_texture_from_wgpu_texture(
                    d,
                    &self.color,
                    wgpu::FilterMode::Linear,
                    self.texture,
                );
            self.size = size;
        }
        let origin = camera.target;
        let mut local_camera = camera.clone();
        local_camera.target = glam::DVec3::ZERO;
        self.state.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(
                &local_camera
                    .matrix(size[0] as f64 / size[1] as f64)
                    .as_mat4()
                    .to_cols_array(),
            ),
        );
        let view = SceneView {
            selected,
            hovered,
            story,
            marquee,
            outside_marquee,
            selection_only,
        };
        let uncached;
        let scene = if let Some(read) = cached {
            if let Some(ids) = comparison_ids {
                self.scene
                    .prepare_comparison_selected(p, ids, selected, read)
            } else {
                self.scene
                    .prepare_with_cutaway(p, view, read, cutaway_override)
            }
        } else {
            uncached = prepare_scene_with_cutaway(p, view, None, cutaway_override);
            &uncached
        };
        self.diagnostics = scene.diagnostics.clone();
        let vertices = &scene.vertices;
        let translucent_vertices = &scene.translucent_vertices;
        let lines = &scene.lines;
        let gpu_triangles = gpu_vertices(vertices, origin);
        let gpu_translucent = gpu_vertices(translucent_vertices, origin);
        let gpu_lines = gpu_vertices(lines, origin);
        let vb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Scene triangles"),
            contents: bytemuck::cast_slice(&gpu_triangles),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let tvb = (!gpu_translucent.is_empty()).then(|| {
            d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Scene translucent zones"),
                contents: bytemuck::cast_slice(&gpu_translucent),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        let lb = d.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Scene edges"),
            contents: bytemuck::cast_slice(&gpu_lines),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.cad.prepare(
            &self.state,
            p,
            camera,
            size,
            comparison_ids.is_none(),
            cutaway_override.unwrap_or(&p.plan_options.cutaway),
        );
        let mut encoder = d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Model viewport"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.multisample,
                    depth_slice: None,
                    resolve_target: Some(&self.color),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.89,
                            g: 0.90,
                            b: 0.88,
                            a: 1.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.bind, &[]);
            pass.set_bind_group(1, &self.material_bind, &[]);
            if !vertices.is_empty() {
                pass.set_pipeline(&self.pipeline);
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.draw(0..vertices.len() as u32, 0..1);
            }
            if let Some(tvb) = &tvb {
                pass.set_pipeline(&self.translucent);
                pass.set_vertex_buffer(0, tvb.slice(..));
                pass.draw(0..translucent_vertices.len() as u32, 0..1);
            }
            if !lines.is_empty() {
                pass.set_pipeline(&self.lines);
                pass.set_vertex_buffer(0, lb.slice(..));
                pass.draw(0..lines.len() as u32, 0..1);
            }
            for group in 0..2 {
                if let Some(buffer) = &self.cad.lines[group] {
                    pass.set_bind_group(0, &self.cad.bind, &[]);
                    pass.set_pipeline(if group == 0 {
                        &self.lines
                    } else {
                        &self.cad_xray
                    });
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..self.cad.count[group], 0..1);
                }
            }
        }
        self.state.queue.submit([encoder.finish()]);
    }
}

impl Drop for SceneRenderer {
    fn drop(&mut self) {
        self.state.renderer.write().free_texture(&self.texture);
    }
}

#[cfg(test)]
mod clipping_tests {
    use super::*;
    use crate::{
        editor::MarqueeScope,
        model::{Material, Point, Shape},
    };

    #[test]
    fn cutaway_interpolates_texture_coordinates_without_restarting_projection() {
        let mut source = [
            vertex(glam::DVec3::ZERO, [0.8, 0.7, 0.6]),
            vertex(glam::DVec3::X * 4., [0.8, 0.7, 0.6]),
            vertex(glam::DVec3::Y * 2., [0.8, 0.7, 0.6]),
        ];
        source[0].uv = [2., 3.];
        source[1].uv = [6., 3.];
        source[2].uv = [2., 5.];
        for v in &mut source {
            v.texture_layer = 7.;
        }
        let clipped = clipped_material_vertex(glam::DVec3::new(1., 0.5, 0.), &source);
        assert_eq!(clipped.uv, [3., 3.5]);
        assert_eq!(clipped.texture_layer, 7.);
        assert_eq!(clipped.color, source[0].color);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires native Metal GPU access; run explicitly with --ignored"]
    fn metal_scene_survives_empty_project_story_and_selection_then_draws_again() {
        use std::{
            future::Future,
            sync::Arc,
            task::{Context, Poll, Wake, Waker},
            time::{Duration, Instant},
        };
        struct ThreadWake(std::thread::Thread);
        impl Wake for ThreadWake {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let config = eframe::egui_wgpu::WgpuConfiguration::default();
        let mut future = std::pin::pin!(RenderState::create(
            &config,
            &instance,
            None,
            Default::default()
        ));
        let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
        let mut context = Context::from_waker(&waker);
        let deadline = Instant::now() + Duration::from_secs(20);
        let state = loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(result) => break result.expect("Metal scene test needs a working GPU"),
                Poll::Pending => {
                    assert!(Instant::now() < deadline, "Metal device creation timed out");
                    std::thread::park_timeout(Duration::from_millis(10));
                }
            }
        };
        let mut renderer = SceneRenderer::new(state);
        let mut populated = Project::default();
        populated.add(
            0,
            Material::Concrete,
            Shape::Column {
                center: Point::default(),
                section: crate::column::ColumnSection::Rectangular {
                    width: 0.4,
                    depth: 0.4,
                },
                height: 3.,
                bottom_offset: 0.,
                axis_rotation: 0.,
                inclination: None,
                plan: Default::default(),
            },
        );
        let empty = Project::default();
        let mut slab_editor = crate::editor::Editor::new(Project::default());
        slab_editor
            .place_slab_contour(crate::model::SlabContour {
                points: vec![
                    Point::new(0., 0.),
                    Point::new(3., 4.),
                    Point::new(7., 1.),
                    Point::new(4., -3.),
                ],
                ..Default::default()
            })
            .unwrap();
        let mut grid_only = Project::default();
        grid_only.grid_settings.show_construction_grid = true;
        for (project, story, selection_only) in [
            (&populated, None, false),
            (&slab_editor.project, None, false),
            (&empty, None, false),
            (&populated, Some(1), false),
            (&populated, None, true),
            (&grid_only, None, false),
            (&populated, None, false),
        ] {
            renderer.render(
                project,
                &[],
                None,
                &Camera::default(),
                [64, 64],
                story,
                None,
                false,
                selection_only,
            );
            renderer
                .state
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: Some(Duration::from_secs(10)),
                })
                .expect("Scene submission must complete without GPU validation errors");
        }
        if let Some(folder) = std::env::var_os("OPENARCHI_MATERIAL_OUTPUT") {
            let folder = std::path::PathBuf::from(folder);
            let project =
                crate::storage::load(&folder.join("真实桌子分材质.openarchi.json")).unwrap();
            let editor = crate::editor::Editor::new(project);
            let mut camera = Camera::default();
            let points = prepare_scene(
                &editor.project,
                SceneView {
                    selected: &[],
                    hovered: None,
                    story: None,
                    marquee: None,
                    outside_marquee: false,
                    selection_only: false,
                },
                None,
            )
            .framing_points()
            .collect::<Vec<_>>();
            assert!(camera.fit_points(&points, 1.));
            editor
                .with_geometry_read(|read| {
                    renderer.render_cached(
                        &editor.project,
                        &[],
                        None,
                        &camera,
                        [512, 512],
                        None,
                        None,
                        false,
                        false,
                        read,
                    )
                })
                .unwrap();
            let activity = crate::gsm::source::activity();
            let evals = crate::gsm::evaluation_calls();
            let start = Instant::now();
            for _ in 0..10 {
                camera.yaw += 0.01;
                editor
                    .with_geometry_read(|read| {
                        renderer.render_cached(
                            &editor.project,
                            &[],
                            None,
                            &camera,
                            [512, 512],
                            None,
                            None,
                            false,
                            false,
                            read,
                        )
                    })
                    .unwrap();
            }
            assert_eq!(crate::gsm::evaluation_calls(), evals);
            let after = crate::gsm::source::activity();
            assert_eq!(after.conversions_started, activity.conversions_started);
            assert_eq!(after.extractions_started, activity.extractions_started);
            assert!(
                renderer.diagnostics.is_empty(),
                "{:?}",
                renderer.diagnostics
            );
            let d = &renderer.state.device;
            let buffer = d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Material proof readback"),
                size: 512 * 512 * 4,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = d.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: renderer.color.texture(),
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(512 * 4),
                        rows_per_image: Some(512),
                    },
                },
                wgpu::Extent3d {
                    width: 512,
                    height: 512,
                    depth_or_array_layers: 1,
                },
            );
            renderer.state.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer.slice(..).map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            d.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(10)),
            })
            .unwrap();
            rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
            let bytes = buffer.slice(..).get_mapped_range().unwrap();
            image::save_buffer(
                folder.join("真实桌子Metal离屏预览.png"),
                &bytes,
                512,
                512,
                image::ColorType::Rgba8,
            )
            .unwrap();
            drop(bytes);
            buffer.unmap();
            std::fs::write(folder.join("Metal材质预览验证.json"),serde_json::to_vec_pretty(&serde_json::json!({"native_window":false,"gpu":"Metal","frames":10,"elapsed_ms":start.elapsed().as_secs_f64()*1000.,"gdl_evaluations_after_warmup":0,"source_activity_before":activity,"source_activity_after":after,"material_images":renderer.material_key.len(),"recovery":"not exercised by offscreen renderer"})).unwrap()).unwrap();
        }
    }

    #[test]
    fn clipped_opening_wall_preserves_holes_glazing_and_cut_cap_area() {
        for kind in [OpeningKind::Door, OpeningKind::Window] {
            let mut e = crate::editor::Editor::new(Project::default());
            e.thickness = 0.2;
            e.place_wall_segments(vec![(Point::new(0., 0.), Point::new(6., 0.))])
                .unwrap();
            let host = e.project.elements[0].id;
            e.place_opening_on_wall(
                kind,
                host,
                3.,
                crate::model::OpeningDefaults {
                    width: 2.,
                    height: 2.1,
                    sill: 0.,
                },
            )
            .unwrap();
            let wall = &e.project.elements[0];
            let openings = vec![&e.project.elements[1]];
            for shape in 0..3 {
                let polygon = match shape {
                    0 => vec![
                        Point::new(1., -1.),
                        Point::new(5., -1.),
                        Point::new(5., 1.),
                        Point::new(1., 1.),
                    ],
                    1 => vec![
                        Point::new(1., -1.),
                        Point::new(5., -1.),
                        Point::new(5., 1.),
                        Point::new(4.5, 1.),
                        Point::new(4.5, 0.),
                        Point::new(1., 0.),
                    ],
                    _ => vec![
                        Point::new(2.5, 0.05),
                        Point::new(3.5, 0.05),
                        Point::new(3.5, 0.09),
                        Point::new(2.5, 0.09),
                    ],
                };
                let area = MarqueeArea {
                    vertices: polygon,
                    story: 0,
                    scope: MarqueeScope::AllStories,
                    z_range: Some((0.5, 1.5)),
                };
                let mut vertices = Vec::new();
                let mut lines = Vec::new();
                append_wall_with_openings(
                    &e.project,
                    wall,
                    &openings,
                    Some(&area),
                    [1.; 3],
                    &mut vertices,
                    &mut lines,
                );
                if shape == 2 {
                    assert!(
                        vertices.is_empty(),
                        "clip wholly within the hole, away from glazing"
                    );
                    assert!(lines.is_empty());
                    continue;
                }
                let mut cap_area = 0.;
                for tri in vertices.chunks_exact(3) {
                    let points: Vec<_> = tri
                        .iter()
                        .map(|v| glam::DVec3::from_array(v.position))
                        .collect();
                    assert!(points.iter().all(|p| p.z >= 0.5 - 1e-5
                        && p.z <= 1.5 + 1e-5
                        && p.x >= 1. - 1e-5
                        && p.x <= 5. + 1e-5));
                    let center = (points[0] + points[1] + points[2]) / 3.;
                    if center.x > 2. + 1e-5 && center.x < 4. - 1e-5 {
                        let jamb = (center.x <= 2.05001 || center.x >= 3.94999)
                            && center.y.abs() <= 0.04001;
                        let fitting = if kind == OpeningKind::Window {
                            center.y.abs() <= 0.00801
                        } else {
                            (2.02999..=2.07001).contains(&center.x) && center.y >= 0.03999
                        };
                        assert!(
                            jamb || fitting,
                            "only native joinery or glazing may occupy the wall void: {center:?}"
                        );
                    }
                    if points.iter().all(|p| (p.z - 1.5).abs() < 1e-5) {
                        cap_area += (points[1] - points[0])
                            .cross(points[2] - points[0])
                            .length()
                            * 0.5;
                    }
                }
                let expected = if shape == 0 { 0.4 } else { 0.25 }
                    + if kind == OpeningKind::Window {
                        if shape == 0 { 0.0384 } else { 0.0192 }
                    } else {
                        if shape == 0 { 0.0464 } else { 0.004 }
                    };
                assert!(
                    (cap_area - expected).abs() < 1e-5,
                    "cap {cap_area}, expected {expected}"
                );
            }
        }
    }

    #[test]
    fn circular_column_marquee_clips_real_disk_and_height() {
        let mut editor = crate::editor::Editor::new(Project::default());
        editor
            .place_column_section(
                Point::default(),
                crate::column::ColumnSection::Circular { diameter: 2. },
                3.,
            )
            .unwrap();
        let area = MarqueeArea {
            vertices: vec![
                Point::new(0., -2.),
                Point::new(2., -2.),
                Point::new(2., 2.),
                Point::new(0., 2.),
            ],
            story: 0,
            scope: MarqueeScope::AllStories,
            z_range: Some((0.5, 2.5)),
        };
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_clipped_prism(
            &editor.project,
            &editor.project.elements[0],
            &area,
            [1.; 3],
            &mut vertices,
            &mut lines,
        );
        assert!(!vertices.is_empty());
        let mut cap_area = 0.;
        for tri in vertices.chunks_exact(3) {
            let p: Vec<_> = tri
                .iter()
                .map(|v| glam::DVec3::from_array(v.position))
                .collect();
            assert!(p.iter().all(|v| v.x >= -1e-5
                && v.x * v.x + v.y * v.y <= 1.00001
                && v.z >= 0.5
                && v.z <= 2.5));
            if p.iter().all(|v| (v.z - 2.5).abs() < 1e-5) {
                cap_area += (p[1] - p[0]).cross(p[2] - p[0]).length() / 2.;
            }
        }
        assert!((cap_area - std::f64::consts::PI / 2.).abs() < 0.003);
    }

    #[test]
    fn slab_concave_prism_cap_area_matches_model_without_bounding_box_fill() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Slab {
                min: Point::new(0., 0.),
                max: Point::new(4., 3.),
                thickness: 0.3,
            },
        );
        crate::slab_geometry::insert_node(&mut project.elements[0], 2, Point::new(2., 2.)).unwrap();
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_slab_prism(
            &project.elements[0],
            -0.3,
            0.,
            [1.; 3],
            &project.surfaces,
            &mut vertices,
            &mut lines,
        )
        .unwrap();
        let top_area: f64 = vertices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|v| v.position[2] == 0.))
            .map(|t| {
                let a = glam::DVec3::from_array(t[0].position);
                let b = glam::DVec3::from_array(t[1].position);
                let c = glam::DVec3::from_array(t[2].position);
                (b - a).cross(c - a).length() * 0.5
            })
            .sum();
        assert!((top_area - project.elements[0].area()).abs() < 1e-5);
        assert_eq!(lines.len(), 30);
    }

    #[test]
    fn joined_wall_prism_emits_only_the_exposed_l_outline() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(3., 0.),
                thickness: 0.2,
                height: 3.,
            },
        );
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(3., 0.),
                end: Point::new(3., 2.),
                thickness: 0.2,
                height: 3.,
            },
        );
        let walls: Vec<_> = project.elements.iter().collect();
        let layer_groups = project.layers.wall_groups(&walls);
        let polygons = crate::geometry::plan_wall_polygons(&walls, &layer_groups);
        let outlines = crate::geometry::wall_outline_paths_from_segments(
            crate::geometry::wall_polygon_outline_segments(&polygons),
        );
        assert_eq!(outlines.len(), 1, "an L junction has one exposed perimeter");
        let outline = &outlines[0];
        let unique_count = outline.len() - 1;
        assert!(outline[0].distance(*outline.last().unwrap()) <= 1e-3);
        for index in 0..unique_count {
            let a = outline[index];
            let b = outline[index + 1];
            assert!(
                (a.x - b.x).abs() <= 1e-4 || (a.y - b.y).abs() <= 1e-4,
                "L junction outline has no diagonal bevel edge: {a:?} -> {b:?}"
            );
        }

        let mut triangles = Vec::new();
        let mut edges = Vec::new();
        append_joined_wall_prism(
            0.,
            3.,
            [0.5, 0.5, 0.5],
            outline.clone(),
            &mut triangles,
            &mut edges,
        );
        assert_eq!(
            edges.len(),
            unique_count * 6,
            "only exposed perimeter edges are emitted"
        );
        assert_eq!(triangles.len() % 3, 0);
        assert!(!triangles.is_empty());
    }

    #[test]
    fn slanted_beam_render_clipping_preserves_affine_faces() {
        let mut editor = crate::editor::Editor::new(Project::default());
        editor.beam_size = [2., std::f64::consts::FRAC_1_SQRT_2, 0.];
        editor
            .place_slanted_beam(Point::default(), Point::new(4., 0.), 45.)
            .unwrap();
        let marquee = MarqueeArea {
            vertices: vec![
                Point::new(2., -0.5),
                Point::new(3., -0.5),
                Point::new(3., 0.5),
                Point::new(2., 0.5),
            ],
            scope: MarqueeScope::CurrentStory,
            story: 0,
            z_range: Some((1., 2.)),
        };
        let mut triangles = vec![];
        let mut edges = vec![];
        append_clipped_prism(
            &editor.project,
            &editor.project.elements[0],
            &marquee,
            [0.5; 3],
            &mut triangles,
            &mut edges,
        );
        assert!(!triangles.is_empty());
        let volume = triangles
            .chunks_exact(3)
            .map(|t| {
                let [a, b, c] = [t[0].position, t[1].position, t[2].position]
                    .map(|p| glam::DVec3::from_array(p));
                a.dot(b.cross(c)) / 6.
            })
            .sum::<f64>()
            .abs();
        assert!((volume - 0.5).abs() < 1e-5, "{volume}");
        for v in triangles.iter().chain(edges.iter()) {
            let [x, _, z] = v.position;
            assert!(z >= x - 1. - 1e-5 && z <= x + 1e-5 && (1. - 1e-5..=2. + 1e-5).contains(&z));
        }
    }

    #[test]
    fn clipped_prism_is_cut_in_xy_and_z() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(-1., 0.),
                end: Point::new(3., 0.),
                thickness: 1.,
                height: 3.,
            },
        );
        let element = &project.elements[0];
        let marquee = MarqueeArea {
            vertices: vec![
                Point::new(0., -1.),
                Point::new(2., -1.),
                Point::new(2., 1.),
                Point::new(0., 1.),
            ],
            scope: MarqueeScope::CurrentStory,
            story: 0,
            z_range: Some((1., 2.)),
        };
        let mut triangles = Vec::new();
        let mut edges = Vec::new();
        append_clipped_prism(
            &project,
            element,
            &marquee,
            [0.7, 0.7, 0.7],
            &mut triangles,
            &mut edges,
        );
        assert!(!triangles.is_empty());
        for v in triangles.iter().chain(edges.iter()) {
            let [x, y, z] = v.position;
            assert!((-1e-4..=2.0001).contains(&x), "x={x}");
            assert!((-1.0001..=1.0001).contains(&y), "y={y}");
            assert!((0.9999..=2.0001).contains(&z), "z={z}");
        }
        assert!(
            triangles.iter().any(|v| v.color != [0.7, 0.7, 0.7]),
            "cut caps should be shaded"
        );
    }
}

#[cfg(test)]
mod contour_render_tests {
    use super::*;

    #[test]
    fn contour_window_glazing_survives_xy_and_z_clipping() {
        let mut e = crate::editor::Editor::new(Project::default());
        e.place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
            .unwrap();
        let host = e.project.elements[0].id;
        e.project.elements[0].wall_contour = Some(WallContour::Arc {
            arc: crate::geometry::arc_segment_through(
                Point::new(0., 0.),
                Point::new(4., 0.),
                Point::new(2., 2.),
            )
            .unwrap(),
        });
        let station = crate::wall_geometry::reference_length(&e.project.elements[0]) * 0.5;
        e.place_opening_on_wall(
            OpeningKind::Window,
            host,
            station,
            crate::model::OpeningDefaults {
                width: 2.,
                height: 2.,
                sill: 0.5,
            },
        )
        .unwrap();
        let wall = &e.project.elements[0];
        let render = |area: Option<&MarqueeArea>| {
            let mut v = Vec::new();
            append_contour_wall(&e.project, wall, [0.7; 3], area, &mut v, &mut Vec::new());
            v.into_iter()
                .filter(|v| v.color == [0.55, 0.74, 0.82])
                .collect::<Vec<_>>()
        };
        let surface_area = |v: &[Vertex]| {
            v.chunks_exact(3)
                .map(|t| {
                    let a = glam::DVec3::from_array(t[0].position);
                    let b = glam::DVec3::from_array(t[1].position);
                    let c = glam::DVec3::from_array(t[2].position);
                    (b - a).cross(c - a).length() * 0.5
                })
                .sum::<f64>()
        };
        let full = render(None);
        assert!(!full.is_empty());
        let mut area = MarqueeArea {
            vertices: vec![
                Point::new(-1., -1.),
                Point::new(5., -1.),
                Point::new(5., 3.),
                Point::new(-1., 3.),
            ],
            story: 0,
            scope: crate::editor::MarqueeScope::AllStories,
            z_range: None,
        };
        let whole = render(Some(&area));
        assert!((surface_area(&whole) - surface_area(&full)).abs() < 1e-5);
        area.z_range = Some((1.8, 0.8));
        let height_clipped = render(Some(&area));
        assert!(!height_clipped.is_empty());
        assert!((surface_area(&height_clipped) / surface_area(&full) - 1. / 1.94).abs() < 1e-5);
        area.vertices = vec![
            Point::new(1.5, -1.),
            Point::new(2.5, -1.),
            Point::new(2.5, 3.),
            Point::new(1.5, 3.),
        ];
        let narrow = render(Some(&area));
        assert!(!narrow.is_empty());
        assert!(surface_area(&narrow) < surface_area(&height_clipped));
        assert!(
            narrow
                .iter()
                .all(|v| (1.49999..=2.50001).contains(&v.position[0])
                    && (0.79999..=1.80001).contains(&v.position[2]))
        );
        area.z_range = Some((4., 5.));
        assert!(render(Some(&area)).is_empty());
        area.z_range = None;
        for p in &mut area.vertices {
            p.x += 20.;
        }
        assert!(render(Some(&area)).is_empty());
    }

    #[test]
    fn contour_mesh_preserves_curvature_and_has_no_tessellation_cap_lines() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(4., 0.),
                thickness: 0.3,
                height: 3.,
            },
        );
        project.elements[0].wall_contour = Some(WallContour::Arc {
            arc: crate::geometry::arc_segment_through(
                Point::new(0., 0.),
                Point::new(4., 0.),
                Point::new(2., 2.),
            )
            .unwrap(),
        });
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_contour_wall(
            &project,
            &project.elements[0],
            [0.7; 3],
            None,
            &mut vertices,
            &mut lines,
        );
        assert!(!vertices.is_empty());
        assert!(vertices.iter().any(|v| v.position[1] > 1.9));
        let vertical_lines = lines
            .chunks_exact(2)
            .filter(|pair| {
                let a = pair[0].position;
                let b = pair[1].position;
                (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5 && (a[2] - b[2]).abs() > 1.
            })
            .count();
        assert_eq!(
            vertical_lines, 4,
            "only the two ends have vertical cap edges"
        );
        assert!(
            vertices
                .iter()
                .all(|v| v.position.iter().all(|x| x.is_finite()))
        );
    }

    #[test]
    fn contour_mesh_clips_to_marquee_xy_and_z() {
        let mut project = Project::default();
        project.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(4., 0.),
                thickness: 0.3,
                height: 3.,
            },
        );
        project.elements[0].wall_contour = Some(WallContour::Arc {
            arc: crate::geometry::arc_segment_through(
                Point::new(0., 0.),
                Point::new(4., 0.),
                Point::new(2., 2.),
            )
            .unwrap(),
        });
        let area = MarqueeArea {
            vertices: vec![
                Point::new(1., -1.),
                Point::new(3., -1.),
                Point::new(3., 3.),
                Point::new(1., 3.),
            ],
            scope: crate::editor::MarqueeScope::CurrentStory,
            story: 0,
            z_range: Some((1., 2.)),
        };
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        append_contour_wall(
            &project,
            &project.elements[0],
            [0.7; 3],
            Some(&area),
            &mut vertices,
            &mut lines,
        );
        assert!(!vertices.is_empty());
        assert!(
            vertices
                .iter()
                .chain(&lines)
                .all(|v| (0.9999..=3.0001).contains(&v.position[0])
                    && (0.9999..=2.0001).contains(&v.position[2]))
        );
    }
}

#[cfg(test)]
mod wall_polygon_render_tests {
    use super::*;

    #[test]
    fn polygon_prism_preserves_concave_hub_and_actual_vertical_levels() {
        let polygon = vec![
            Point::new(0., 0.),
            Point::new(4., 0.),
            Point::new(4., 0.4),
            Point::new(0.4, 0.4),
            Point::new(0.2, 0.2),
            Point::new(0., 0.4),
        ];
        let mut vertices = vec![];
        let mut lines = vec![];
        let selected = [0.31, 0.70, 0.70];
        let edge = [0.07, 0.40, 0.42];
        append_wall_polygon_prism(
            &polygon,
            1.25,
            5.5,
            selected,
            edge,
            &mut vertices,
            &mut lines,
        );
        let top_area: f64 = vertices
            .chunks_exact(3)
            .filter(|tri| tri.iter().all(|v| v.position[2] == 5.5))
            .map(|tri| {
                let a = tri[0].position;
                let b = tri[1].position;
                let c = tri[2].position;
                ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() * 0.5
            })
            .sum();
        assert!((top_area - 1.56).abs() < 1e-5, "{top_area}");
        assert_eq!(lines.len(), polygon.len() * 6);
        for v in vertices.iter().chain(lines.iter()) {
            assert!(v.position[2] == 1.25 || v.position[2] == 5.5);
            assert!(polygon.contains(&Point::new(v.position[0], v.position[1])));
        }
        assert!(vertices.iter().any(|v| v.position == [0.2, 0.2, 5.5]));
        assert!(lines.iter().all(|v| v.color == edge));
        assert!(
            vertices
                .iter()
                .any(|v| v.position[2] == 5.5 && v.color == selected)
        );
    }

    #[test]
    fn junction_selected_and_mixed_material_meshes_use_every_plan_polygon_vertex() {
        let mut p = Project::default();
        for (angle, material) in [
            (0_f64, Material::Concrete),
            (120., Material::Timber),
            (240., Material::Concrete),
        ] {
            let a = angle.to_radians();
            p.add(
                0,
                material,
                Shape::Wall {
                    start: Point::default(),
                    end: Point::new(a.cos() * 4., a.sin() * 4.),
                    thickness: 0.4,
                    height: 3.,
                },
            );
        }
        let walls: Vec<_> = p.elements.iter().collect();
        let polygons = crate::geometry::plan_wall_polygons(&walls, &p.layers.wall_groups(&walls));
        assert!(
            polygons.iter().any(|polygon| polygon.len() > 4),
            "junction must exercise the non-quad route"
        );
        for (wall, polygon) in walls.iter().zip(&polygons) {
            for selected in [false, true] {
                let base = if selected {
                    [0.31, 0.70, 0.70]
                } else {
                    p.surfaces.color(wall.material)
                };
                let mut vertices = vec![];
                let mut lines = vec![];
                append_wall_polygon_prism(
                    polygon,
                    0.,
                    3.,
                    base,
                    base.map(|v| v * 0.42),
                    &mut vertices,
                    &mut lines,
                );
                for point in polygon {
                    assert!(
                        vertices
                            .iter()
                            .any(|v| v.position == [point.x, point.y, 3.])
                    );
                }
                assert!(
                    vertices
                        .iter()
                        .chain(&lines)
                        .all(|v| polygon.contains(&Point::new(v.position[0], v.position[1])))
                );
                assert_eq!(lines.len(), polygon.len() * 6);
            }
        }
        let outlines = crate::geometry::wall_outline_paths_from_segments(
            crate::geometry::wall_polygon_outline_segments(&polygons),
        );
        assert_eq!(outlines.len(), 1);
        let mut vertices = vec![];
        let mut lines = vec![];
        append_joined_wall_prism(
            0.,
            3.,
            [0.5, 0.5, 0.5],
            outlines[0].clone(),
            &mut vertices,
            &mut lines,
        );
        assert!(
            vertices
                .iter()
                .all(|v| v.position.iter().all(|x| x.is_finite()))
        );
    }

    #[test]
    fn joined_wall_groups_respect_bottom_and_top_offsets() {
        let mut p = Project::default();
        for i in 0..3 {
            p.add(
                0,
                Material::Concrete,
                Shape::Wall {
                    start: Point::new(i as f64, 0.),
                    end: Point::new(i as f64 + 1., 0.),
                    thickness: 0.2,
                    height: 3.,
                },
            );
        }
        for (i, wall) in p.elements.iter_mut().enumerate() {
            let settings = wall.wall_settings.get_or_insert_with(Default::default);
            settings.geometry.bottom_offset = if i == 2 { 0.5 } else { 1. };
            settings.geometry.top_offset = 2.;
        }
        let walls: Vec<_> = p.elements.iter().collect();
        let groups = wall_level_groups(&p, &walls);
        assert_eq!(groups, vec![(1., 5., vec![0, 1]), (0.5, 5., vec![2])]);
        let mut vertices = vec![];
        let mut lines = vec![];
        append_joined_wall_prism(
            groups[0].0,
            groups[0].1,
            [0.5, 0.5, 0.5],
            vec![
                Point::new(0., 0.),
                Point::new(2., 0.),
                Point::new(2., 0.2),
                Point::new(0., 0.2),
            ],
            &mut vertices,
            &mut lines,
        );
        assert!(
            vertices
                .iter()
                .chain(&lines)
                .all(|v| v.position[2] == 1. || v.position[2] == 5.)
        );
    }
}

#[cfg(test)]
mod inclined_column_render_tests {
    use super::*;
    #[test]
    fn inclined_column_emitter_uses_clipped_solid_not_vertical_proxy() {
        let mut editor = crate::editor::Editor::new(Project::default());
        editor
            .place_column_with_inclination(
                Point::default(),
                crate::column::ColumnSection::Rectangular {
                    width: 2.,
                    depth: 2_f64.sqrt(),
                },
                2.,
                Some(crate::column_inclination::ColumnInclination {
                    slant_degrees: 45.,
                    direction_degrees: 0.,
                }),
            )
            .unwrap();
        let solid = editor.column_geometry(1).unwrap().geometry;
        let area = MarqueeArea {
            vertices: vec![
                Point::new(0., -5.),
                Point::new(5., -5.),
                Point::new(5., 5.),
                Point::new(0., 5.),
            ],
            scope: crate::editor::MarqueeScope::AllStories,
            story: 0,
            z_range: Some((1., 2.)),
        };
        let (mut vertices, mut lines) = (Vec::new(), Vec::new());
        append_column_snapshot(&solid, Some(&area), [0.5; 3], &mut vertices, &mut lines);
        let volume: f64 = vertices
            .chunks_exact(3)
            .map(|t| {
                let a = glam::DVec3::from_array(t[0].position);
                let b = glam::DVec3::from_array(t[1].position);
                let c = glam::DVec3::from_array(t[2].position);
                a.dot(b.cross(c)) / 6.
            })
            .sum();
        assert!((volume - 2.).abs() < 0.0001);
        assert!(
            vertices
                .iter()
                .all(|v| v.position[0] >= -1e-6 && v.position[2] >= 1. - 1e-6)
        );
        assert!(vertices.iter().any(|v| v.position[1] > 2.9));
        assert!(!lines.is_empty());
        assert!(
            vertices
                .iter()
                .all(|v| v.color.iter().all(|c| c.is_finite()))
        );
    }
}

#[cfg(test)]
mod shared_slab_clip_tests {
    use super::*;
    #[test]
    fn rendered_slab_triangles_are_shared_pick_mesh_even_for_thin_reversed_z_slice() {
        use crate::{
            editor::{Editor, MarqueeScope},
            model::{Point, SlabContour},
        };
        let p = Point::new;
        let mut e = Editor::new(Project::default());
        e.place_slab_contour(SlabContour {
            points: vec![p(0., 0.), p(6., 0.), p(6., 6.), p(0., 6.)],
            holes: vec![SlabContour {
                points: vec![p(1., 1.), p(2., 1.), p(2., 2.), p(1., 2.)],
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        let slab = &e.project.elements[0];
        let mut area = MarqueeArea::new(
            vec![
                p(0., 0.),
                p(6., 0.),
                p(6., 3.),
                p(3., 3.),
                p(3., 6.),
                p(0., 6.),
            ],
            MarqueeScope::CurrentStory,
            0,
        )
        .unwrap();
        for range in [
            None,
            Some((-0.100005, -0.1)),
            Some((-0.1, -0.100005)),
            Some((0., 0.)),
            Some((1., 2.)),
        ] {
            area.z_range = range;
            let mesh =
                crate::slab_geometry::try_clipped_mesh(slab, 0., &area.vertices, range).unwrap();
            let expected: Vec<_> = mesh.triangles().flatten().map(|p| p.to_array()).collect();
            let mut vertices = Vec::new();
            let mut lines = Vec::new();
            append_clipped_prism(&e.project, slab, &area, [0.5; 3], &mut vertices, &mut lines);
            assert_eq!(
                vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
                expected
            );
            if range.is_none_or(|(a, b)| a < 0. && b < 0.) {
                assert!(!vertices.is_empty());
            } else {
                assert!(vertices.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod checked_scene_tests {
    use super::*;
    use crate::editor::MarqueeScope;
    fn scene() -> Project {
        let mut p = Project::default();
        let q = Point::new;
        let wall = p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: q(0., 0.),
                end: q(6., 0.),
                thickness: 0.3,
                height: 3.,
            },
        );
        for shape in [
            Shape::Drafting {
                spec: crate::drafting::DraftingSpec {
                    geometry: crate::drafting::DraftingGeometry::Text {
                        position: q(1., 1.),
                        text: "2D source".into(),
                        height: 0.2,
                        angle_degrees: 0.,
                        width_factor: 1.,
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            },
            Shape::Slab {
                min: q(0., 0.),
                max: q(6., 4.),
                thickness: 0.3,
            },
            Shape::Beam {
                start: q(0., 0.),
                end: q(4., 0.),
                width: 0.3,
                height: 0.5,
                top_offset: 2.,
                slant_angle: 0.,
                arc: None,
            },
            Shape::Column {
                center: q(2., 2.),
                section: crate::column::ColumnSection::Circular { diameter: 0.4 },
                height: 3.,
                bottom_offset: 0.,
                axis_rotation: 0.,
                inclination: None,
                plan: Default::default(),
            },
            Shape::Roof {
                spec: crate::roof::RoofSpec {
                    contour: None,
                    pivot_start: q(0., 0.),
                    pivot_end: q(6., 0.),
                    rise_left: true,
                    min: q(0., 0.),
                    max: q(6., 4.),
                    pitch: 25.,
                    thickness: 0.2,
                    pivot_offset: 3.,
                },
            },
            Shape::Stair {
                spec: Default::default(),
            },
            Shape::Opening {
                host_wall: wall,
                kind: OpeningKind::Window,
                width: 1.,
                height: 1.,
                sill: 0.8,
                offset: 2.,
            },
            Shape::Polyline {
                points: vec![q(0., 0.), q(2., 2.)],
                arcs: vec![],
            },
        ] {
            p.add(0, Material::Concrete, shape);
        }
        p.validate().unwrap();
        p
    }
    #[test]
    fn checked_scene_consumes_all_families_and_rejects_invalid_context_before_any_emission() {
        let p = scene();
        let before = p.clone();
        let invalid = MarqueeArea {
            vertices: vec![
                Point::new(0., 0.),
                Point::new(4., 4.),
                Point::new(0., 3.),
                Point::new(4., 0.),
            ],
            scope: MarqueeScope::AllStories,
            story: 0,
            z_range: None,
        };
        let mut queries = crate::wall_solid::WallQuery::new(&p);
        for e in &p.elements {
            let mut vertices = vec![];
            let mut lines = vec![];
            let d = append_element_checked(
                &p,
                e,
                Some(&invalid),
                [0.5; 3],
                &mut vertices,
                &mut lines,
                &mut queries,
            )
            .unwrap_err();
            assert_eq!(d.element_id, e.id);
            assert_eq!(d.code, "INVALID_VIEW_CLIP");
            assert!(vertices.is_empty() && lines.is_empty());
            append_element_checked(
                &p,
                e,
                None,
                [0.5; 3],
                &mut vertices,
                &mut lines,
                &mut queries,
            )
            .unwrap();
            assert_eq!(
                vertices.is_empty(),
                matches!(e.shape, Shape::Polyline { .. } | Shape::Drafting { .. }),
                "{}",
                e.kind()
            );
        }
        assert_eq!(p, before);
    }
    #[test]
    fn public_source_clips_reject_self_crossings_independently_of_the_renderer_gate() {
        let p = scene();
        let clip = vec![
            Point::new(0., 0.),
            Point::new(4., 4.),
            Point::new(0., 3.),
            Point::new(4., 0.),
        ];
        for e in &p.elements {
            let rejected = match &e.shape {
                Shape::GsmObject { .. } => crate::gsm::instance::derive(e, 0.)
                    .unwrap()
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::ConceptMass { .. } => crate::concept_mass::derive(e, 0.)
                    .unwrap()
                    .clipped(&clip, None)
                    .is_err(),
                Shape::Zone { .. } => crate::zones::derive(e, 0.)
                    .unwrap()
                    .clipped(&clip, None)
                    .is_err(),
                Shape::Wall { .. } => crate::wall_solid::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Opening { .. } => {
                    let g = crate::opening_geometry::derive(&p, e).unwrap();
                    assert!(
                        g.geometry
                            .pane
                            .as_ref()
                            .unwrap()
                            .clipped(Some(&clip), None)
                            .is_err()
                    );
                    g.geometry.clipped_proxy(Some(&clip), None).is_err()
                }
                Shape::Slab { .. } => crate::slab_geometry::derive(e, 0.)
                    .unwrap()
                    .clipped(&clip, None)
                    .is_err(),
                Shape::Roof { .. } => crate::roof_geometry::derive(e, 0.)
                    .unwrap()
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Beam { .. } => crate::beam_geometry::derive(&p, e)
                    .unwrap()
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Column { .. } => crate::column_geometry::derive(&p, e)
                    .unwrap()
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Stair { .. } => crate::stair_geometry::derive(&p, e)
                    .unwrap()
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Morph { .. } => crate::morph::derive(&p, e)
                    .map(|g| {
                        crate::cutaway_view::clip_morph_mesh(&g.geometry, Some(&clip), None)
                            .is_err()
                    })
                    .unwrap_or(true),
                Shape::VoidOpening { .. } => crate::void_opening::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::WallEnd { .. } => crate::wall_end::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::CornerWindow { .. } => crate::corner_window::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Skylight { .. } => crate::skylight::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Mesh { .. } => crate::mesh_element::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Shell { .. } => crate::shell_element::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::CurtainWall { .. } => crate::curtain_wall::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Lamp { .. } => crate::lamp::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Railing { .. } => crate::railing::derive(&p, e)
                    .unwrap()
                    .geometry
                    .clipped(Some(&clip), None)
                    .is_err(),
                Shape::Drafting { .. } => {
                    let g = crate::drafting::derive(&p, e).unwrap();
                    assert!(g.geometry.approximate_text_bounds);
                    // A 2D-only primitive has no solid clipping API.
                    continue;
                }
                Shape::Ramp { .. } => continue,
                Shape::Polyline { .. } => continue,
            };
            assert!(rejected, "{}", e.kind());
        }
        let area = MarqueeArea {
            vertices: clip,
            scope: MarqueeScope::AllStories,
            story: 0,
            z_range: None,
        };
        assert!(
            Camera::default()
                .pick_in_view(
                    &p,
                    [0., 0.],
                    1.,
                    crate::geometry::ModelViewFilter {
                        story: None,
                        selected: &[],
                        selection_only: false,
                        marquee: Some(&area),
                        outside_marquee: false
                    }
                )
                .is_none()
        );
    }
    #[test]
    fn failed_source_does_not_append_partial_vertices_or_replace_geometry_with_a_box() {
        let mut p = scene();
        let slab = p
            .elements
            .iter_mut()
            .find(|e| matches!(e.shape, Shape::Slab { .. }))
            .unwrap();
        if let Shape::Slab {
            ref mut thickness, ..
        } = slab.shape
        {
            *thickness = f64::NAN;
        }
        let slab = p
            .elements
            .iter()
            .find(|e| matches!(e.shape, Shape::Slab { .. }))
            .unwrap();
        let mut vertices = vec![Vertex {
            uv: [0.; 2],
            texture_layer: 0.,
            position: [7., 8., 9.],
            color: [0.5; 3],
        }];
        let mut lines = vec![];
        let mut queries = crate::wall_solid::WallQuery::new(&p);
        let d = append_element_checked(
            &p,
            slab,
            None,
            [0.5; 3],
            &mut vertices,
            &mut lines,
            &mut queries,
        )
        .unwrap_err();
        assert_eq!(d.element_id, slab.id);
        assert!(d.code.contains("SLAB"));
        assert_eq!(vertices.len(), 1);
        assert_eq!(vertices[0].position, [7., 8., 9.]);
        assert!(lines.is_empty());
    }
    #[test]
    fn legitimate_empty_clip_is_success_and_invalid_height_is_diagnosed_for_each_family() {
        let p = scene();
        let mut queries = crate::wall_solid::WallQuery::new(&p);
        let mut clip = MarqueeArea::new(
            vec![
                Point::new(-1., -1.),
                Point::new(10., -1.),
                Point::new(10., 10.),
                Point::new(-1., 10.),
            ],
            MarqueeScope::AllStories,
            0,
        )
        .unwrap();
        for e in &p.elements {
            let mut vertices = vec![];
            let mut lines = vec![];
            clip.z_range = Some((100., 101.));
            append_element_checked(
                &p,
                e,
                Some(&clip),
                [0.5; 3],
                &mut vertices,
                &mut lines,
                &mut queries,
            )
            .unwrap();
            assert!(vertices.is_empty() && lines.is_empty(), "{}", e.kind());
            clip.z_range = Some((f64::NAN, 101.));
            assert_eq!(
                append_element_checked(
                    &p,
                    e,
                    Some(&clip),
                    [0.5; 3],
                    &mut vertices,
                    &mut lines,
                    &mut queries
                )
                .unwrap_err()
                .code,
                "INVALID_VIEW_CLIP"
            );
        }
    }
}

#[cfg(test)]
mod candidate_scene_tests {
    use super::*;
    use crate::{concept_mass::ConceptMassSpec, derivation_cache::DerivationCache};
    fn scene() -> Project {
        let mut p = Project::default();
        let q = Point::new;
        let outline = vec![q(10., 20.), q(20., 20.), q(20., 28.), q(10., 28.)];
        let hole = vec![q(12., 22.), q(12., 24.), q(14., 24.), q(14., 22.)];
        p.add(
            0,
            Material::Concrete,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    arcs: vec![],
                    hole_arcs: vec![],
                    outline: outline.clone(),
                    holes: vec![hole.clone()],
                    height: 6.,
                    bottom_offset: 2.,
                },
            },
        );
        p.add(
            0,
            Material::Timber,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    arcs: vec![],
                    hole_arcs: vec![],
                    outline: outline.iter().map(|v| q(v.x + 30., v.y + 5.)).collect(),
                    holes: vec![],
                    height: 3.,
                    bottom_offset: -1.,
                },
            },
        );
        p.add(
            0,
            Material::Timber,
            Shape::Zone {
                spec: crate::zones::ZoneSpec {
                    surface: Default::default(),
                    purpose: "public comparison test".into(),
                    outline: vec![q(60., 20.), q(64., 20.), q(64., 23.), q(60., 23.)],
                    holes: vec![vec![q(61., 21.), q(62., 21.), q(62., 22.), q(61., 22.)]],
                    height: 3.,
                    bottom_offset: 1.,
                    label_position: None,
                },
            },
        );
        p
    }
    fn top_area(s: &CpuScene, z: f64) -> f64 {
        s.vertices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|v| (v.position[2] - z).abs() < 1e-8))
            .map(|t| {
                let a = glam::DVec3::from_array(t[0].position);
                let b = glam::DVec3::from_array(t[1].position);
                let c = glam::DVec3::from_array(t[2].position);
                (b - a).cross(c - a).length() / 2.
            })
            .sum()
    }
    #[test]
    fn candidate_scene_exact_holed_prisms_materials_cache_and_fail_closed() {
        let mut p = scene();
        let mut cache = DerivationCache::default();
        let mut scenes = CpuSceneCache::default();
        let mut read = cache.read(&p, 0, 1).unwrap();
        let a = scenes.prepare_comparison(&p, &[1], &mut read).clone();
        let b = scenes.prepare_comparison(&p, &[2], &mut read).clone();
        assert!(a.diagnostics.is_empty() && b.diagnostics.is_empty());
        let zone = scenes.prepare_comparison(&p, &[3], &mut read).clone();
        assert!(zone.diagnostics.is_empty());
        assert!(zone.triangle_count() > 0);
        assert!(zone.line_count() > 0);
        assert!(
            (top_area(&zone, 4.) - 11.).abs() < 1e-8,
            "Zone courtyard remains open"
        );

        assert!(
            zone.lines
                .iter()
                .all(|v| v.position[2] >= 1. && v.position[2] <= 4.)
        );

        assert!(
            (top_area(&a, 8.) - 76.).abs() < 1e-8,
            "hole must remain open"
        );
        assert!((top_area(&b, 2.) - 80.).abs() < 1e-8);
        for (s, lo, hi, color) in [
            (
                &a,
                [10., 20., 2.],
                [20., 28., 8.],
                crate::surfaces::SurfaceLibrary::template().color(Material::Concrete),
            ),
            (
                &b,
                [40., 25., -1.],
                [50., 33., 2.],
                crate::surfaces::SurfaceLibrary::template().color(Material::Timber),
            ),
        ] {
            for axis in 0..3 {
                assert_eq!(
                    s.vertices
                        .iter()
                        .map(|v| v.position[axis])
                        .fold(f64::INFINITY, f64::min),
                    lo[axis]
                );
                assert_eq!(
                    s.vertices
                        .iter()
                        .map(|v| v.position[axis])
                        .fold(f64::NEG_INFINITY, f64::max),
                    hi[axis]
                );
            }
            assert!(s.vertices.iter().any(|v| v.color == color));
            assert!(s.line_count() > 0);
        }
        scenes.prepare_comparison(&p, &[2], &mut read);
        let builds = scenes.stats().builds;
        assert_eq!(&b, scenes.prepare_comparison(&p, &[2], &mut read));
        assert_eq!(scenes.stats().builds, builds);
        assert!(scenes.stats().hits > 0);
        for ids in [vec![], vec![2, 1], vec![1, 1], vec![999], vec![1; 33]] {
            let invalid = scenes.prepare_comparison(&p, &ids, &mut read);
            assert_eq!((invalid.triangle_count(), invalid.line_count()), (0, 0));
            assert!(!invalid.diagnostics.is_empty());
        }
        let other = p.clone();
        assert_eq!(
            scenes
                .prepare_comparison(&other, &[1], &mut read)
                .triangle_count(),
            0
        );
        assert_eq!(&a, scenes.prepare_comparison(&p, &[1], &mut read));
        drop(read);
        p.elements[0].material = Material::Timber;
        let mut read = cache.read(&p, 1, 1).unwrap();
        let recolored = scenes.prepare_comparison(&p, &[1], &mut read).clone();
        assert_ne!(recolored, a);
        assert_eq!(read.stats().source_derivations, 0);
        drop(read);
        let Shape::ConceptMass { spec } = &mut p.elements[0].shape else {
            unreachable!()
        };
        spec.height = 7.;
        let mut read = cache.read(&p, 2, 1).unwrap();
        let changed = scenes.prepare_comparison(&p, &[1], &mut read);
        assert!((top_area(changed, 9.) - 76.).abs() < 1e-8);
        assert_eq!(read.stats().source_derivations, 1);
        drop(read);
        let Shape::ConceptMass { spec } = &mut p.elements[0].shape else {
            unreachable!()
        };
        spec.height = f64::NAN;
        let mut read = cache.read(&p, 3, 1).unwrap();
        let broken = scenes.prepare_comparison(&p, &[1], &mut read);
        assert_eq!(broken.triangle_count(), 0);
        assert!(!broken.diagnostics.is_empty());
    }
}

/// Static reference buffers use their own stable local origin. Camera motion only updates 64 bytes.
struct CadGpuCache {
    key: Option<[u8; 32]>,
    lines: [Option<wgpu::Buffer>; 2],
    count: [u32; 2],
    origin: glam::DVec3,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
}
impl CadGpuCache {
    fn prepare(
        &mut self,
        state: &RenderState,
        p: &Project,
        camera: &Camera,
        size: [u32; 2],
        enabled: bool,
        cutaway: &crate::cutaway::CutawayDocument,
    ) {
        let sources: Vec<_> = p
            .drawings
            .cad_sources
            .iter()
            .map(|s| (s.id, &s.parsed.sha256, s.data.is_some()))
            .collect();
        let references = crate::cad_reference::model_display::references(p);
        let key = crate::derived_geometry::input_fingerprint(
            &(sources, &references, enabled, cutaway),
            0.,
        )
        .ok();
        if self.key != key || self.key.is_none() {
            let mut vertices: [Vec<Vertex>; 2] = [vec![], vec![]];
            if enabled {
                for reference in &references {
                    let u = reference.underlay;
                    let Some(data) = p
                        .drawings
                        .cad_sources
                        .iter()
                        .find(|s| s.id == u.source)
                        .and_then(|s| s.data.as_ref())
                    else {
                        continue;
                    };
                    let mesh = crate::derived_geometry::SurfaceMesh {
                        triangles: vec![],
                        edges: u.model_segments_at(data, &reference.transform).collect(),
                    };
                    if let Ok(clipped) =
                        crate::cutaway_geometry::clip_mesh(&mesh, cutaway.active_planes(), false)
                    {
                        for pair in clipped.edges {
                            for point in pair {
                                vertices[usize::from(u.xray)].push(vertex(point, reference.color));
                            }
                        }
                    }
                }
            }
            self.origin = vertices
                .iter()
                .flat_map(|v| v.iter())
                .next()
                .map_or(glam::DVec3::ZERO, |v| glam::DVec3::from_array(v.position));
            for group in 0..2 {
                self.count[group] = vertices[group].len() as u32;
                self.lines[group] = if vertices[group].is_empty() {
                    None
                } else {
                    Some(
                        state
                            .device
                            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("Cached CAD reference paths"),
                                contents: bytemuck::cast_slice(&gpu_vertices(
                                    &vertices[group],
                                    self.origin,
                                )),
                                usage: wgpu::BufferUsages::VERTEX,
                            }),
                    )
                };
            }
            self.key = key;
        }
        let mut camera = camera.clone();
        camera.target -= self.origin;
        state.queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(
                &camera
                    .matrix(size[0] as f64 / size[1] as f64)
                    .as_mat4()
                    .to_cols_array(),
            ),
        );
    }
}

#[test]
fn concept_mass_coplanar_slope_has_one_cap_shade() {
    use crate::model::*;
    let mut p = Project::default();
    p.add(
        0,
        Material::Concrete,
        Shape::ConceptMass {
            spec: crate::concept_mass::ConceptMassSpec {
                outline: vec![
                    Point::new(64000., 72000.),
                    Point::new(64011., 72000.),
                    Point::new(64011., 72047.),
                    Point::new(64000., 72047.),
                ],
                height: 10.,
                ..Default::default()
            },
        },
    );
    let e = crate::concept_mass::deformation::moved_edge(
        &p.elements[0],
        crate::concept_mass::MassEdge {
            index: 0,
            kind: crate::concept_mass::EdgeKind::Upper,
        },
        glam::DVec3::new(0., -0.5, -9.9),
    )
    .unwrap();
    let g = crate::concept_mass::derive(&e, 0.).unwrap();
    let mut vertices = vec![];
    let mut lines = vec![];
    let base = [0.8, 0.6, 0.4];
    append_slab_snapshot(&g, 10., base, &p.surfaces, &mut vertices, &mut lines);
    let mut checked = 0;
    for (i, [a, b, c]) in g.caps.iter().enumerate() {
        if (*b - *a).cross(*c - *a).z > 0. {
            checked += 1;
            assert!(vertices[i * 3..i * 3 + 3].iter().all(|v| v.color == base));
        }
    }
    assert_eq!(checked, 2);
    assert_eq!(g.mass_faces.unwrap()[0].outer.len(), 4);
}

#[cfg(test)]
mod cutaway_display_tests {
    use super::*;
    #[test]
    fn a_nonintersecting_cut_never_recolors_original_edges_with_the_cut_pen() {
        let mut p = Project::default();
        p.add(
            0,
            Material::Concrete,
            Shape::ConceptMass {
                spec: crate::concept_mass::ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(1., 0.),
                        Point::new(1., 1.),
                        Point::new(0., 1.),
                    ],
                    height: 1.,
                    bottom_offset: 0.,
                    ..Default::default()
                },
            },
        );
        let view = || SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        let before = prepare_scene(&p, view(), None);
        p.plan_options.cutaway = crate::cutaway::CutawayDocument {
            enabled: true,
            planes: vec![crate::cutaway::CuttingPlane::new(1, [0., 0., 1.], 2.).unwrap()],
            next_id: 2,
            attributes: crate::cutaway::CutSurfaceAttributes {
                use_element_attributes: false,
                surface: Material::Timber,
                pen: 2,
            },
            ..Default::default()
        };
        let after = prepare_scene(&p, view(), None);
        assert!(after.diagnostics.is_empty(), "{:?}", after.diagnostics);
        let sorted = |vertices: &[Vertex]| {
            let mut data: Vec<_> = vertices
                .iter()
                .map(|v| (v.position.map(f64::to_bits), v.color.map(f32::to_bits)))
                .collect();
            data.sort();
            data
        };
        assert_eq!(sorted(&before.lines), sorted(&after.lines));
        assert_eq!(sorted(&before.vertices), sorted(&after.vertices));
    }
}

#[cfg(test)]
mod wall_surface_material_tests {
    use super::*;
    #[test]
    fn cached_scene_refreshes_wall_surface_without_rederiving_scripts() {
        let mut editor = crate::editor::Editor::new(Project::default());
        editor
            .place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
            .unwrap();
        let view = SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        let mut cache = CpuSceneCache::default();
        let before = editor
            .with_geometry_read(|read| cache.prepare(&editor.project, view, read).vertices.clone())
            .unwrap();
        let mut wall = editor.project.elements[0].clone();
        let model = &mut wall.wall_settings.as_mut().unwrap().model;
        model.override_surfaces = true;
        model.left_surface = crate::surfaces::SurfaceRef::Id(Material::Timber);
        model.right_surface = crate::surfaces::SurfaceRef::Id(Material::Metal);
        editor.replace_element(wall).unwrap();
        let after = editor
            .with_geometry_read(|read| cache.prepare(&editor.project, view, read).vertices.clone())
            .unwrap();
        assert_ne!(before, after);
        let builds = cache.stats().builds;
        editor
            .with_geometry_read(|read| {
                cache.prepare(&editor.project, view, read);
            })
            .unwrap();
        assert_eq!(
            cache.stats().builds,
            builds,
            "unchanged frame reuses the scene"
        );
    }

    #[test]
    fn wall_left_right_end_surfaces_reach_actual_triangles() {
        let mut editor = crate::editor::Editor::new(Project::default());
        editor
            .place_wall_segments(vec![(Point::new(0., 0.), Point::new(4., 0.))])
            .unwrap();
        let wall = &mut editor.project.elements[0];
        let model = &mut wall.wall_settings.as_mut().unwrap().model;
        model.override_surfaces = true;
        model.left_surface = crate::surfaces::SurfaceRef::Id(Material::Timber);
        model.right_surface = crate::surfaces::SurfaceRef::Id(Material::Metal);
        model.end_surface = crate::surfaces::SurfaceRef::Id(Material::Concrete);
        let wall = &editor.project.elements[0];
        let mut vertices = Vec::new();
        let mut lines = Vec::new();
        let mut query = crate::wall_solid::WallQuery::new(&editor.project);
        append_element_checked(
            &editor.project,
            wall,
            None,
            [1.; 3],
            &mut vertices,
            &mut lines,
            &mut query,
        )
        .unwrap();
        let before = vertices.iter().map(|v| v.position).collect::<Vec<_>>();
        apply_wall_surface_attributes(&editor.project, wall, &mut vertices);
        assert_eq!(
            before,
            vertices.iter().map(|v| v.position).collect::<Vec<_>>()
        );
        let mut seen = [false; 3];
        for tri in vertices.chunks_exact(3) {
            let points = [
                glam::DVec3::from_array(tri[0].position),
                glam::DVec3::from_array(tri[1].position),
                glam::DVec3::from_array(tri[2].position),
            ];
            let n = (points[1] - points[0])
                .cross(points[2] - points[0])
                .normalize();
            let (slot, id) = if n.y > 0.5 {
                (0, Material::Timber)
            } else if n.y < -0.5 {
                (1, Material::Metal)
            } else {
                (2, Material::Concrete)
            };
            seen[slot] = true;
            let color = editor.project.surfaces.surface(id).unwrap().rgb_f32();
            for v in tri {
                for i in 0..3 {
                    if color[i] > 0. {
                        assert!((v.color[i] / color[i] - v.color[0] / color[0]).abs() < 1e-5);
                    }
                }
            }
        }
        assert!(seen.into_iter().all(|s| s));
        // One imported albedo must reach only the selected wall face, using metres
        // converted through the image's physical repeat size, without moving solids.
        editor
            .project
            .surfaces
            .surface_mut(Material::Timber)
            .unwrap()
            .imported = Some(std::sync::Arc::new(crate::surfaces::ImportedSurface {
            source_path: "authored".into(),
            source_sha256: "1".repeat(64),
            member_sha256: "2".repeat(64),
            converter_sha256: "3".repeat(64),
            main_guid: "authored".into(),
            limitations: vec![],
            texture: Some(crate::surfaces::TextureImage {
                png_hex: String::new(),
                sha256: "4".repeat(64),
                width: 1,
                height: 1,
                size_mm: [1000, 1000],
            }),
        }));
        apply_wall_surface_attributes(&editor.project, &editor.project.elements[0], &mut vertices);
        let textured = vertices
            .iter()
            .filter(|v| v.texture_layer == 1.)
            .collect::<Vec<_>>();
        assert!(!textured.is_empty());
        assert!(textured.iter().any(|v| (v.uv[0] - 4.).abs() < 1e-5));
        assert!(textured.iter().any(|v| (v.uv[1] - 3.).abs() < 1e-5));
        assert!(vertices.iter().any(|v| v.texture_layer == 0.));
        assert_eq!(
            before,
            vertices.iter().map(|v| v.position).collect::<Vec<_>>()
        );
        let definition = crate::gsm::parse_xml("Authored parts", r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000077"><ParamSection><Parameters><Material Name="top"><Value>14</Value></Material></Parameters></ParamSection><Script_3D><![CDATA[MATERIAL top
BLOCK 1,1,0.1
MATERIAL 0
ADDZ 1
BLOCK 1,1,0.1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,1,1]]></Script_2D></Symbol>"#).unwrap();
        let bundle = crate::gsm::instance::Bundle::new(
            definition,
            Default::default(),
            crate::gsm::source::SourceIdentity {
                path: "authored.gsm".into(),
                sha256: "authored".into(),
                converter_path: "none".into(),
                converter_sha256: "none".into(),
                container: None,
            },
        )
        .unwrap();
        let instance = crate::gsm::instance::Instance {
            bundle: std::sync::Arc::new(bundle),
            parameters: Default::default(),
            material_bindings: std::collections::BTreeMap::from([("top".into(), Material::Metal)]),
            position: Point::default(),
            rotation_degrees: 0.,
            bottom_offset: 0.,
            random_seed: 0,
        };
        let mut element = editor.project.elements[0].clone();
        element.shape = Shape::GsmObject {
            spec: Box::new(instance),
        };
        element.wall_settings = None;
        let source = crate::derivation_cache::GeometrySource::GsmObject(
            crate::gsm::instance::derive(&element, 0.).unwrap(),
        );
        let mut vertices = Vec::new();
        append_source_checked(
            &source,
            None,
            [1.; 3],
            &editor.project.surfaces,
            Some(Material::Timber),
            &mut vertices,
            &mut Vec::new(),
        )
        .unwrap();
        assert!(
            vertices.iter().any(|v| v.texture_layer == 1.),
            "unbound part uses chosen whole-object texture"
        );
        assert!(
            vertices.iter().any(|v| v.texture_layer == 0.),
            "explicit metal part remains independent"
        );
    }
    #[test]
    fn zone_3d_display_modes_hide_wireframe_and_translucent_without_opaque_blocks() {
        use crate::view_settings::{Model3dStyle, Zone3dDisplayMode};
        let mut p = Project::default();
        p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(6., 0.),
                thickness: 0.2,
                height: 3.,
            },
        );
        p.add(
            0,
            Material::Plaster,
            Shape::Zone {
                spec: crate::zones::ZoneSpec {
                    surface: Default::default(),
                    purpose: "room".into(),
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(6., 0.),
                        Point::new(6., 4.),
                        Point::new(0., 4.),
                    ],
                    holes: vec![],
                    height: 3.,
                    bottom_offset: 0.,
                    label_position: None,
                },
            },
        );
        let view = SceneView {
            selected: &[],
            hovered: None,
            story: None,
            marquee: None,
            outside_marquee: false,
            selection_only: false,
        };
        // Default: Hidden -> zero Zone triangles, zero translucent triangles, zero Zone lines.
        assert_eq!(p.plan_options.zone_3d_display, Zone3dDisplayMode::Hidden);
        let hidden = prepare_scene(&p, view, None);
        assert!(hidden.diagnostics.is_empty());
        assert_eq!(hidden.translucent_triangle_count(), 0);
        let wall_tris = hidden.triangle_count();
        let wall_lines = hidden.line_count();
        assert!(wall_tris > 0);

        // Wireframe -> same opaque triangles as wall only, zero translucent, extra boundary lines.
        p.plan_options.zone_3d_display = Zone3dDisplayMode::Wireframe;
        p.plan_options.model_3d_style = Model3dStyle::Shaded;
        let wire = prepare_scene(&p, view, None);
        assert_eq!(wire.triangle_count(), wall_tris);
        assert_eq!(wire.translucent_triangle_count(), 0);
        assert!(
            wire.line_count() > 0,
            "Zone wireframe lines must survive Shaded style"
        );

        // Translucent -> same opaque triangles, non-zero translucent triangles, plus boundary lines.
        p.plan_options.zone_3d_display = Zone3dDisplayMode::Translucent;
        p.plan_options.model_3d_style = Model3dStyle::ShadedWithEdges;
        let trans = prepare_scene(&p, view, None);
        assert_eq!(trans.triangle_count(), wall_tris);
        assert!(trans.translucent_triangle_count() > 0);
        assert!(trans.line_count() > wall_lines);
        // Verify Zone inherits category colour rather than concrete grey when surface=Inherit.
        let p_cat = {
            let mut q = p.clone();
            if let Shape::Zone { spec } = &mut q.elements[1].shape {
                spec.purpose = "living".into();
                spec.surface = crate::zones::surfaces::ZoneSurface::Inherit;
            }
            q
        };
        let cat_scene = prepare_scene(&p_cat, view, None);
        let expected_living = crate::zones::surfaces::zone_category_color("living");
        assert!(
            cat_scene.translucent_vertices.iter().any(|v| {
                (v.color[0] - expected_living[0]).abs() < 1e-4
                    && (v.color[1] - expected_living[1]).abs() < 1e-4
                    && (v.color[2] - expected_living[2]).abs() < 1e-4
            }),
            "3D translucent Zone should use semantic category colour"
        );
        let expected_edge = expected_living.map(|c| (c * 0.55).clamp(0.08, 0.72));
        assert!(
            cat_scene.lines.iter().any(|v| {
                (v.color[0] - expected_edge[0]).abs() < 1e-4
                    && (v.color[1] - expected_edge[1]).abs() < 1e-4
                    && (v.color[2] - expected_edge[2]).abs() < 1e-4
            }),
            "3D Zone edges should use darkened category colour"
        );
    }
}
