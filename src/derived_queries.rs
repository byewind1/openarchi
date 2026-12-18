//! Queries over canonical snapshots; primitives and tolerances are shared with
//! geometry.rs. No parameter model or alternative surface generation is stored.
use crate::{
    derivation_cache::GeometrySource, derived_geometry::GeometryDiagnostic, geometry, model::Point,
};
use std::borrow::Cow;
impl GeometrySource {
    /// Authored prism corners and Morph vertices only. Arc tessellation samples
    /// and bounding-box corners are not input nodes. Other adapters are unsupported.
    pub fn model_input_vertices(&self) -> Vec<glam::DVec3> {
        if let Self::Morph(g) = self {
            return g.geometry.edit_nodes.clone();
        }
        let g = match self {
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => g,
            _ => return Vec::new(),
        };
        if let Some(points) = &g.authored_vertices {
            return points.clone();
        }
        [
            (&g.top_contour, g.bounds[1].z),
            (&g.bottom_contour, g.bounds[0].z),
        ]
        .into_iter()
        .flat_map(|(contour, z)| {
            std::iter::once(contour)
                .chain(contour.holes.iter())
                .flat_map(move |ring| {
                    ring.points
                        .iter()
                        .map(move |p| glam::DVec3::new(p.x, p.y, z))
                })
        })
        .collect()
    }

    pub fn display_bounds(&self) -> Option<[glam::DVec3; 2]> {
        Some(match self {
            Self::VoidOpening(g) => g.geometry.bounds,
            Self::WallEnd(g) => g.geometry.bounds,
            Self::CornerWindow(g) => g.geometry.bounds,
            Self::Skylight(g) => g.geometry.bounds,
            Self::Mesh(g) => g.geometry.bounds,
            Self::Shell(g) => g.geometry.bounds,
            Self::CurtainWall(g) => g.geometry.bounds,
            Self::Lamp(g) => g.geometry.bounds,
            Self::Morph(g) => g.geometry.bounds,
            Self::GsmObject(g) => g.bounds,
            Self::Wall(g) => return g.geometry.bounds,
            Self::Opening(g) => return g.geometry.bounds,
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => g.bounds,
            Self::Roof(g) => g.geometry.bounds,
            Self::Beam(g) => g.geometry.bounds,
            Self::Railing(g) => g.geometry.bounds,
            Self::Column(g) => g.geometry.bounds,
            Self::Stair(g) => g.geometry.display_bounds,
            Self::Ramp(g) => g.geometry.display_bounds,
            Self::Polyline(g) => g.geometry.bounds,
            Self::Drafting(g) => g.geometry.bounds,
        })
    }
    pub(crate) fn plan_outer_outline(&self) -> Result<Cow<'_, [Point]>, GeometryDiagnostic> {
        Ok(match self {
            Self::Morph(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "MORPH_PLAN_REQUIRES_TRIANGLES",
                    "plan",
                    "Use Morph plan_triangles and mesh-edge plan_paths; a single outline cannot represent arbitrary concavity and through-holes",
                ));
            }
            Self::GsmObject(g) => Cow::Borrowed(&g.plan_outline),
            Self::Wall(g) => Cow::Borrowed(&g.geometry.plan_path),
            Self::Opening(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => {
                Cow::Borrowed(g.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::Roof(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::Beam(g) => Cow::Borrowed(&g.geometry.plan_path),
            Self::VoidOpening(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::WallEnd(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::Mesh(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::Shell(g) => {
                Cow::Borrowed(g.geometry.plan_paths.first().map_or(&[], Vec::as_slice))
            }
            Self::CornerWindow(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "CORNER_WINDOW_MULTIPART_PLAN",
                    "plan",
                    "Use corner window component plan_paths; a single enclosing path is not its geometry",
                ));
            }
            Self::Skylight(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "SKYLIGHT_MULTIPART_PLAN",
                    "plan",
                    "Use skylight component plan_paths; a single enclosing path is not its geometry",
                ));
            }
            Self::CurtainWall(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "CURTAIN_WALL_MULTIPART_PLAN",
                    "plan",
                    "Use curtain wall component plan_paths; a single enclosing path is not its geometry",
                ));
            }
            Self::Lamp(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "LAMP_MULTIPART_PLAN",
                    "plan",
                    "Use lamp component plan_paths; a single enclosing path is not its geometry",
                ));
            }
            Self::Railing(g) => {
                return Err(GeometryDiagnostic::error(
                    g.identity.element_id,
                    "RAILING_MULTIPART_PLAN",
                    "plan",
                    "Use railing component plan_paths; a single enclosing path is not its geometry",
                ));
            }
            Self::Stair(g) => Cow::Borrowed(&g.geometry.source.plan_outline),
            Self::Ramp(g) => Cow::Borrowed(&g.geometry.source.footprint),
            Self::Polyline(g) => Cow::Borrowed(&g.geometry.plan_path),
            Self::Drafting(g) => Cow::Borrowed(&g.geometry.plan_outline),
            Self::Column(g) => {
                let result = match g.geometry.source() {
                    crate::column_geometry::ColumnSource::Vertical(c) => c.outline(),
                    crate::column_geometry::ColumnSource::Inclined(c) => {
                        c.projected_outline(c.column.bottom, c.column.bottom + c.column.height)
                    }
                };
                Cow::Owned(result.map_err(|m| {
                    GeometryDiagnostic::error(
                        g.identity.element_id,
                        "INVALID_COLUMN_PLAN_CONTEXT",
                        "projection",
                        m,
                    )
                })?)
            }
        })
    }
    pub fn intersects_polygon(&self, polygon: &[Point]) -> Result<bool, GeometryDiagnostic> {
        if polygon.len() < 3 {
            return Ok(false);
        }
        Ok(match self {
            Self::Morph(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::GsmObject(g) => g.plan_lines.iter().any(|[a, b]| {
                geometry::contains(*a, polygon)
                    || geometry::contains(*b, polygon)
                    || (0..polygon.len()).any(|i| {
                        geometry::segments_intersect(
                            *a,
                            *b,
                            polygon[i],
                            polygon[(i + 1) % polygon.len()],
                        )
                    })
            }),
            Self::Drafting(g) => g.geometry.intersects_polygon(polygon),
            Self::VoidOpening(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::WallEnd(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::CornerWindow(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Skylight(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Mesh(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Shell(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::CurtainWall(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Lamp(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Railing(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => {
                geometry::triangles_intersect_polygon(&g.plan_triangles, polygon)
            }
            Self::Roof(g) => {
                geometry::triangles_intersect_polygon(&g.geometry.plan_triangles, polygon)
            }
            Self::Column(g)
                if matches!(
                    g.geometry.source(),
                    crate::column_geometry::ColumnSource::Inclined(_)
                ) =>
            {
                !g.clipped(Some(polygon), None)?.mesh.triangles.is_empty()
            }
            Self::Polyline(g) => {
                let (nodes, _) = g.geometry.parameters();
                nodes.iter().any(|p| geometry::contains(*p, polygon))
                    || g.geometry.plan_path.windows(2).any(|w| {
                        (0..polygon.len()).any(|j| {
                            geometry::segments_intersect(
                                w[0],
                                w[1],
                                polygon[j],
                                polygon[(j + 1) % polygon.len()],
                            )
                        })
                    })
            }
            _ => geometry::closed_path_intersects_polygon(&self.plan_outer_outline()?, polygon),
        })
    }
    pub fn fully_inside_polygon(&self, polygon: &[Point]) -> Result<bool, GeometryDiagnostic> {
        if let Self::Morph(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_triangles
                    .iter()
                    .all(|triangle| geometry::path_fully_inside_polygon(triangle, true, polygon)));
        }
        if let Self::VoidOpening(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::WallEnd(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::CornerWindow(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::Skylight(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::Mesh(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::Shell(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::CurtainWall(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::Lamp(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::Railing(g) = self {
            return Ok(polygon.len() >= 3
                && g.geometry
                    .plan_paths
                    .iter()
                    .all(|path| geometry::path_fully_inside_polygon(path, true, polygon)));
        }
        if let Self::GsmObject(g) = self {
            return Ok(g
                .plan_lines
                .iter()
                .all(|line| geometry::path_fully_inside_polygon(line, false, polygon)));
        }
        if let Self::Drafting(g) = self {
            return Ok(g.geometry.fully_inside_polygon(polygon));
        }
        let outline = self.plan_outer_outline()?;
        // The legacy polyline path is open, even when its endpoints coincide.
        Ok(geometry::path_fully_inside_polygon(
            &outline,
            !matches!(self, Self::Polyline(_)),
            polygon,
        ))
    }
}

fn ray_triangles(
    origin: glam::DVec3,
    direction: glam::DVec3,
    triangles: impl IntoIterator<Item = [glam::DVec3; 3]>,
) -> Option<f64> {
    triangles
        .into_iter()
        .filter_map(|[a, b, c]| geometry::ray_triangle(origin, direction, a, b, c))
        .min_by(f64::total_cmp)
}
impl GeometrySource {
    /// Analytic column rays remain distinct from sampled display meshes. Hosted
    /// voids are selectable proxies; display-only glass and rails are not solids.
    pub fn ray_hit(
        &self,
        origin: glam::DVec3,
        direction: glam::DVec3,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
    ) -> Result<Option<f64>, GeometryDiagnostic> {
        let id = self.identity().element_id;
        if let Self::Morph(g) = self {
            crate::geometry_validation::validate_clip_context(polygon, range)
                .map_err(|m| GeometryDiagnostic::error(id, "INVALID_VIEW_CLIP", "clipping", m))?;
            let result = if polygon.is_none() && range.is_none() {
                g.geometry.ray_hit(origin, direction)
            } else {
                let mesh = crate::cutaway_view::clip_morph_mesh(&g.geometry, polygon, range)
                    .map_err(|m| {
                        GeometryDiagnostic::error(id, "MORPH_CLIP_FAILED", "clipping", m)
                    })?;
                crate::morph::ray_hit_mesh(&mesh, origin, direction)
            };
            return result
                .map_err(|m| GeometryDiagnostic::error(id, "INVALID_MORPH_RAY", "query", m));
        }
        if !origin.is_finite()
            || !direction.is_finite()
            || !direction.length_squared().is_finite()
            || direction.length_squared() == 0.
        {
            return Err(GeometryDiagnostic::error(
                id,
                "INVALID_RAY_QUERY",
                "query",
                "Ray origin and direction must be finite and nonzero",
            ));
        }
        crate::geometry_validation::validate_clip_context(polygon, range)
            .map_err(|m| GeometryDiagnostic::error(id, "INVALID_VIEW_CLIP", "clipping", m))?;
        if polygon.is_none() && range.is_none() {
            return Ok(match self {
                Self::Morph(_) => {
                    unreachable!("Morph ray handled with physical-distance validation above")
                }
                Self::GsmObject(g) => {
                    ray_triangles(origin, direction, g.mesh.triangles.iter().copied())
                }
                Self::Column(g) => g.geometry.ray_hit(origin, direction),
                Self::VoidOpening(g) => g.geometry.ray_hit(origin, direction),
                Self::WallEnd(g) => g.geometry.ray_hit(origin, direction),
                Self::CornerWindow(g) => g.geometry.ray_hit(origin, direction),
                Self::Skylight(g) => g.geometry.ray_hit(origin, direction),
                Self::Mesh(g) => g.geometry.ray_hit(origin, direction),
                Self::Shell(g) => g.geometry.ray_hit(origin, direction),
                Self::CurtainWall(g) => g.geometry.ray_hit(origin, direction).map_err(|m| {
                    GeometryDiagnostic::error(id, "INVALID_CURTAIN_WALL_RAY", "query", m)
                })?,
                Self::Lamp(g) => g.geometry.ray_hit(origin, direction),
                Self::Railing(g) => g.geometry.ray_hit(origin, direction),
                Self::Wall(g) => {
                    ray_triangles(origin, direction, g.geometry.mesh.triangles.iter().copied())
                }
                Self::Opening(g) => ray_triangles(
                    origin,
                    direction,
                    g.geometry.selectable_proxy.triangles.iter().copied().chain(
                        g.geometry
                            .joinery
                            .iter()
                            .flat_map(|(_, p)| p.mesh.triangles.iter().copied()),
                    ),
                ),
                Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => {
                    ray_triangles(origin, direction, g.triangles())
                }
                Self::Roof(g) => {
                    ray_triangles(origin, direction, g.geometry.mesh.triangles.iter().copied())
                }
                Self::Beam(g) => {
                    ray_triangles(origin, direction, g.geometry.mesh.triangles.iter().copied())
                }
                Self::Stair(g) => ray_triangles(
                    origin,
                    direction,
                    g.geometry.source.triangles.iter().copied(),
                ),
                Self::Ramp(g) => ray_triangles(
                    origin,
                    direction,
                    g.geometry.source.triangles.iter().copied(),
                ),
                Self::Polyline(_) | Self::Drafting(_) => None,
            });
        }
        let clip_failure = |code, m| GeometryDiagnostic::error(id, code, "clipping", m);
        Ok(match self {
            Self::Morph(_) => {
                unreachable!("Morph ray handled with physical-distance validation above")
            }
            Self::VoidOpening(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("VOID_OPENING_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::WallEnd(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("WALL_END_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::CornerWindow(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("CORNER_WINDOW_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Skylight(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("SKYLIGHT_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Mesh(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("MESH_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Shell(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("SHELL_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::CurtainWall(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("CURTAIN_WALL_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Lamp(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("LAMP_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Railing(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("RAILING_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::GsmObject(g) => {
                ray_triangles(origin, direction, g.clipped(polygon, range)?.triangles)
            }
            Self::Column(g) => {
                ray_triangles(origin, direction, g.clipped(polygon, range)?.mesh.triangles)
            }
            Self::Wall(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped(polygon, range)
                    .map_err(|m| clip_failure("WALL_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::Opening(g) => ray_triangles(
                origin,
                direction,
                g.geometry
                    .clipped_proxy(polygon, range)
                    .map_err(|m| clip_failure("OPENING_CLIP_FAILED", m))?
                    .triangles,
            ),
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => {
                let cover;
                let polygon = if let Some(p) = polygon {
                    p
                } else {
                    let [lo, hi] = g.bounds;
                    cover = vec![
                        Point::new(lo.x, lo.y),
                        Point::new(hi.x, lo.y),
                        Point::new(hi.x, hi.y),
                        Point::new(lo.x, hi.y),
                    ];
                    &cover
                };
                ray_triangles(origin, direction, g.clipped(polygon, range)?.triangles())
            }
            Self::Roof(g) => {
                ray_triangles(origin, direction, g.clipped(polygon, range)?.mesh.triangles)
            }
            Self::Beam(g) => {
                ray_triangles(origin, direction, g.clipped(polygon, range)?.mesh.triangles)
            }
            Self::Stair(g) => ray_triangles(
                origin,
                direction,
                g.clipped(polygon, range)?.geometry.mesh.triangles,
            ),
            Self::Ramp(g) => {
                ray_triangles(origin, direction, g.clipped(polygon, range)?.mesh.triangles)
            }
            Self::Polyline(_) | Self::Drafting(_) => None,
        })
    }
}

impl GeometrySource {
    /// Matches the existing Inspector's nominal area/line-length convention.
    pub fn nominal_measure(&self) -> crate::derivation_cache::NominalMeasure {
        use crate::derivation_cache::NominalMeasure as M;
        match self {
            Self::Morph(g) => M::AreaM2(g.geometry.surface_area_m2),
            Self::VoidOpening(g) => M::AreaM2(g.geometry.nominal_area_m2),
            Self::WallEnd(g) => M::AreaM2(g.geometry.plan_area_m2),
            Self::CornerWindow(g) => M::AreaM2(g.geometry.nominal_area_m2),
            Self::Skylight(g) => M::AreaM2(g.geometry.nominal_area_m2),
            Self::Mesh(g) => M::AreaM2(g.geometry.plan_area_m2),
            Self::Shell(g) => M::AreaM2(g.geometry.surface_area_m2),
            Self::CurtainWall(g) => M::AreaM2(g.geometry.gross_area_m2),
            Self::Lamp(_) => M::AreaM2(0.),
            Self::GsmObject(_) => M::AreaM2(0.),
            Self::Wall(g) => M::AreaM2(g.geometry.nominal_reference_area_m2),
            Self::Opening(g) => M::AreaM2(g.geometry.nominal_area_m2),
            Self::ConceptMass(g) | Self::Zone(g) | Self::Slab(g) => M::AreaM2(g.plan_area_m2),
            Self::Roof(g) => M::AreaM2(g.geometry.slope_area_m2),
            Self::Beam(g) => M::AreaM2(g.geometry.plan_area_m2),
            Self::Column(g) => M::AreaM2(g.geometry.normal_section_area_m2),
            Self::Stair(g) => M::AreaM2(g.geometry.plan_area_m2),
            Self::Ramp(g) => M::AreaM2(g.geometry.plan_area_m2),
            Self::Polyline(g) => M::LengthM(g.geometry.length_m),
            Self::Railing(g) => M::LengthM(g.geometry.length_m),
            Self::Drafting(g) => {
                if g.geometry.area_m2 > 0. {
                    M::AreaM2(g.geometry.area_m2)
                } else {
                    M::LengthM(g.geometry.length_m)
                }
            }
        }
    }
    /// Authored envelope, neither construction material nor habitable-space volume.
    pub fn concept_volume_m3(&self) -> Option<f64> {
        match self {
            Self::ConceptMass(g) => Some(g.volume_m3),
            _ => None,
        }
    }
    pub fn material_volume_m3(&self) -> Option<f64> {
        Some(match self {
            Self::Morph(g) => g.geometry.volume_m3,
            Self::Wall(g) => g.geometry.material_volume_m3,
            Self::Slab(g) => g.volume_m3,
            Self::Roof(g) => g.geometry.volume_m3,
            Self::Beam(g) => g.geometry.volume_m3,
            Self::Column(g) => g.geometry.volume_m3,
            Self::Stair(g) => g.geometry.material_volume_m3,
            Self::Ramp(g) => g.geometry.material_volume_m3,
            Self::WallEnd(g) => g.geometry.material_volume_m3,
            Self::Mesh(g) => g.geometry.material_volume_m3,
            Self::Shell(g) => g.geometry.material_volume_m3,
            Self::ConceptMass(_)
            | Self::VoidOpening(_)
            | Self::CornerWindow(_)
            | Self::Skylight(_)
            | Self::CurtainWall(_)
            | Self::Lamp(_)
            | Self::Railing(_)
            | Self::GsmObject(_)
            | Self::Zone(_)
            | Self::Opening(_)
            | Self::Polyline(_)
            | Self::Drafting(_) => {
                return None;
            }
        })
    }
    pub fn void_volume_m3(&self) -> Option<f64> {
        match self {
            Self::Opening(g) => Some(g.geometry.sampled_cut_volume_m3),
            Self::VoidOpening(g) => Some(g.geometry.void_volume_m3),
            _ => None,
        }
    }
}

#[cfg(test)]
mod morph_queries_tests {
    use super::*;
    use crate::{
        derivation_cache::DerivationCache,
        model::{Material, Project, Shape},
    };
    use glam::DVec3;
    use std::sync::Arc;

    fn scene() -> (Project, u64) {
        let mut project = Project::default();
        let id = project.add(
            0,
            Material::Concrete,
            Shape::Morph {
                spec: Default::default(),
            },
        );
        (project, id)
    }

    #[test]
    fn morph_source_is_cached_once_and_quantities_have_real_semantics() {
        let (project, id) = scene();
        project.validate().unwrap();
        let mut cache = DerivationCache::default();
        let mut read = cache.read(&project, 7, 19).unwrap();
        let first = read.source(id).unwrap();
        let second = read.source(id).unwrap();
        assert!(Arc::ptr_eq(&first.source, &second.source));
        assert_eq!(read.stats().source_derivations, 1);
        assert_eq!(first.source.material_volume_m3(), Some(4. / 3.));
        assert_eq!(first.source.concept_volume_m3(), None);
        let crate::derivation_cache::NominalMeasure::AreaM2(area) = first.source.nominal_measure()
        else {
            panic!("Morph nominal measure is surface area");
        };
        assert!((area - (6. + 2. * 3_f64.sqrt())).abs() < 1e-12);
        assert_eq!(first.source.model_input_vertices().len(), 4);
        assert_eq!(
            first.source.plan_outer_outline().unwrap_err().code,
            "MORPH_PLAN_REQUIRES_TRIANGLES"
        );
        assert_eq!(
            project.elements.iter().find(|e| e.id == id).unwrap().kind(),
            "Morph"
        );
        let shape = &project.elements.iter().find(|e| e.id == id).unwrap().shape;
        let json = serde_json::to_value(shape).unwrap();
        assert_eq!(json["kind"], "Morph");
        assert_eq!(serde_json::from_value::<Shape>(json).unwrap(), *shape);
    }

    #[test]
    fn morph_cache_tracks_story_elevation_raw_parameters_and_architectural_scope() {
        let (mut project, id) = scene();
        let mut cache = DerivationCache::default();
        let before = cache.read(&project, 1, 5).unwrap().source(id).unwrap();
        project
            .stories
            .iter_mut()
            .find(|s| s.id == 0)
            .unwrap()
            .elevation = 10.;
        // A direct legacy edit without revision is still detected by fingerprints.
        let after = cache.read(&project, 1, 5).unwrap().source(id).unwrap();
        assert!(!Arc::ptr_eq(&before.source, &after.source));
        assert_eq!(before.source.display_bounds().unwrap()[0].z, 0.);
        assert_eq!(after.source.display_bounds().unwrap()[0].z, 10.);
        assert_eq!(after.source.display_bounds().unwrap()[1].z, 12.);
        let e = project.elements.iter_mut().find(|e| e.id == id).unwrap();
        e.translate(Point::new(5., 6.));
        let translated = cache.read(&project, 1, 5).unwrap().source(id).unwrap();
        assert_eq!(
            translated.source.display_bounds().unwrap()[0],
            DVec3::new(5., 6., 10.)
        );
        let worksheet = project.drawings.next_id().unwrap();
        project
            .drawings
            .worksheets
            .push(crate::drawings::Worksheet {
                id: worksheet,
                name: "test".into(),
            });
        project
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .worksheet = Some(worksheet);
        assert!(project.validate().is_err());
        let error = cache.read(&project, 1, 5).unwrap().source(id).unwrap_err();
        assert_eq!(error.code, "INVALID_MORPH_SCOPE");
    }

    #[test]
    fn morph_query_preserves_small_surface_hits_physical_distance_and_errors() {
        let (mut project, id) = scene();
        let Shape::Morph { spec } = &mut project
            .elements
            .iter_mut()
            .find(|e| e.id == id)
            .unwrap()
            .shape
        else {
            unreachable!();
        };
        for point in &mut spec.vertices {
            for coordinate in point {
                *coordinate *= 0.00005;
            }
        }
        let mut cache = DerivationCache::default();
        let handle = cache.read(&project, 1, 5).unwrap().source(id).unwrap();
        let origin = DVec3::new(0.00002, 0.00002, 0.001);
        for magnitude in [1e-100, 1., 7., 1e300] {
            let distance = handle
                .source
                .ray_hit(origin, -DVec3::Z * magnitude, None, None)
                .unwrap()
                .unwrap();
            assert!((distance - 0.00094).abs() < 1e-14);
        }
        assert_eq!(
            handle
                .source
                .ray_hit(origin, DVec3::ZERO, None, None)
                .unwrap_err()
                .code,
            "INVALID_MORPH_RAY"
        );
        let outside = [
            Point::new(0.00008, 0.00008),
            Point::new(0.00009, 0.00008),
            Point::new(0.00009, 0.00009),
        ];
        // No bounding-box/convex-hull fallback: outside the tetrahedron footprint.
        assert!(!handle.source.intersects_polygon(&outside).unwrap());
    }
}
