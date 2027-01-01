//! Parametric IFC extrusion resolver and native-shape reconstruction.
//!
//! Only a single `IfcExtrudedAreaSolid` with a rectangle or closed polyline
//! profile is reconstructed. Everything else returns `None`/`Err` so the
//! caller keeps the unchanged mesh-proxy fallback.

use super::*;
use crate::model::{Point, Shape, SlabContour};
use glam::{DMat4, DVec3, DVec4};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MappedExtrusion {
    pub profile_kind: String,
    pub bottom: Vec<[f64; 3]>,
    pub top: Vec<[f64; 3]>,
}

pub(super) struct ParametricResolver<'a> {
    by_id: BTreeMap<u64, &'a IfcEntityInput>,
    by_global: BTreeMap<String, &'a IfcEntityInput>,
    by_type_name: BTreeMap<(String, String), &'a IfcEntityInput>,
}

fn kind_of(entity: &IfcEntityInput) -> String {
    entity
        .entity_type
        .as_deref()
        .map(canonical_type_name)
        .unwrap_or_default()
}

fn ref_id(value: &serde_json::Value) -> Option<u64> {
    value
        .get("id")
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
}

fn ref_ids(value: &serde_json::Value) -> Vec<u64> {
    if let Some(array) = value.as_array() {
        array.iter().filter_map(ref_id).collect()
    } else {
        ref_id(value).into_iter().collect()
    }
}

fn number(value: &serde_json::Value) -> Option<f64> {
    let number = value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.trim().parse::<f64>().ok()))?;
    number.is_finite().then_some(number)
}

fn vector3(value: Option<&serde_json::Value>) -> Option<DVec3> {
    let array = value?.as_array()?;
    let mut values = array.iter().filter_map(number);
    let x = values.next()?;
    let y = values.next()?;
    let z = values.next().unwrap_or(0.);
    let vector = DVec3::new(x, y, z);
    vector.is_finite().then_some(vector)
}

fn point_coords(entity: &IfcEntityInput) -> Option<DVec3> {
    vector3(entity.values.get("Coordinates"))
}

fn direction_ratios(entity: &IfcEntityInput) -> Option<DVec3> {
    let vector = vector3(entity.values.get("DirectionRatios"))?;
    (vector.length_squared() > 1e-24).then_some(vector.normalize())
}

/// Shared IFC placement chain used by both parametric reconstruction and
/// semantic Brep reading: parent * local placement joins to world coordinates.
fn axis3d_matrix(by_id: &BTreeMap<u64, &IfcEntityInput>, id: u64) -> Option<DMat4> {
    let entity = by_id.get(&id)?;
    if kind_of(entity) != "IfcAxis2Placement3D" {
        return None;
    }
    let location = entity
        .values
        .get("Location")
        .and_then(ref_id)
        .and_then(|location_id| by_id.get(&location_id))
        .and_then(|point| point_coords(point))
        .unwrap_or(DVec3::ZERO);
    let axis = entity
        .values
        .get("Axis")
        .and_then(ref_id)
        .and_then(|axis_id| by_id.get(&axis_id))
        .and_then(|direction| direction_ratios(direction))
        .unwrap_or(DVec3::Z);
    let z = axis.normalize();
    let ref_direction = entity
        .values
        .get("RefDirection")
        .and_then(ref_id)
        .and_then(|ref_id| by_id.get(&ref_id))
        .and_then(|direction| direction_ratios(direction))
        .unwrap_or(DVec3::X);
    let mut x = ref_direction - z * z.dot(ref_direction);
    if x.length_squared() < 1e-18 {
        let fallback = if z.x.abs() < 0.9 { DVec3::X } else { DVec3::Y };
        x = fallback - z * z.dot(fallback);
    }
    if !x.is_finite() || x.length_squared() < 1e-18 {
        return None;
    }
    let x = x.normalize();
    let y = z.cross(x).normalize();
    Some(DMat4::from_cols(
        DVec4::new(x.x, x.y, x.z, 0.),
        DVec4::new(y.x, y.y, y.z, 0.),
        DVec4::new(z.x, z.y, z.z, 0.),
        DVec4::new(location.x, location.y, location.z, 1.),
    ))
}

fn placement_chain_matrix(
    by_id: &BTreeMap<u64, &IfcEntityInput>,
    id: u64,
    visited: &mut Vec<u64>,
) -> Option<DMat4> {
    if visited.len() >= 64 || visited.contains(&id) {
        return None;
    }
    visited.push(id);
    let entity = *by_id.get(&id)?;
    let matrix = match kind_of(entity).as_str() {
        "IfcAxis2Placement3D" => axis3d_matrix(by_id, id),
        "IfcLocalPlacement" => {
            let parent =
                if let Some(parent_id) = entity.values.get("PlacementRelTo").and_then(ref_id) {
                    placement_chain_matrix(by_id, parent_id, visited)?
                } else {
                    DMat4::IDENTITY
                };
            let relative = if let Some(relative_id) =
                entity.values.get("RelativePlacement").and_then(ref_id)
            {
                axis3d_matrix(by_id, relative_id)?
            } else {
                DMat4::IDENTITY
            };
            Some(parent * relative)
        }
        _ => None,
    };
    visited.pop();
    matrix
}

pub(super) fn object_placement_matrix(
    by_id: &BTreeMap<u64, &IfcEntityInput>,
    entity: &IfcEntityInput,
) -> Option<DMat4> {
    object_placement_matrix_scaled(by_id, entity, 1.0)
}

/// Placement matrix whose translation is converted from IFC file length units
/// to metres; rotation axes stay dimensionless.
pub(super) fn object_placement_matrix_scaled(
    by_id: &BTreeMap<u64, &IfcEntityInput>,
    entity: &IfcEntityInput,
    translation_scale: f64,
) -> Option<DMat4> {
    let matrix = match entity.values.get("ObjectPlacement").and_then(ref_id) {
        Some(id) => placement_chain_matrix(by_id, id, &mut Vec::new())?,
        None => DMat4::IDENTITY,
    };
    Some(scale_matrix_translation(matrix, translation_scale))
}

fn scale_matrix_translation(matrix: DMat4, translation_scale: f64) -> DMat4 {
    if translation_scale == 1.0 {
        return matrix;
    }
    let mut columns = matrix.to_cols_array_2d();
    columns[3][0] *= translation_scale;
    columns[3][1] *= translation_scale;
    columns[3][2] *= translation_scale;
    DMat4::from_cols_array_2d(&columns)
}

/// MappingOrigin from IfcRepresentationMap, converted from file units to metres.
pub(super) fn axis_placement_matrix_scaled(
    by_id: &BTreeMap<u64, &IfcEntityInput>,
    id: u64,
    translation_scale: f64,
) -> Option<DMat4> {
    let entity = by_id.get(&id)?;
    let matrix = match kind_of(entity).as_str() {
        "IfcAxis2Placement3D" => axis3d_matrix(by_id, id)?,
        "IfcAxis2Placement2D" => {
            let location = entity
                .values
                .get("Location")
                .and_then(ref_id)
                .and_then(|location_id| by_id.get(&location_id))
                .and_then(|point| point_coords(point))
                .unwrap_or(DVec3::ZERO);
            let direction = entity
                .values
                .get("RefDirection")
                .and_then(ref_id)
                .and_then(|direction_id| by_id.get(&direction_id))
                .and_then(|direction| direction_ratios(direction))
                .unwrap_or(DVec3::X);
            let mut x = DVec3::new(direction.x, direction.y, 0.);
            if x.length_squared() < 1e-18 {
                x = DVec3::X;
            }
            let x = x.normalize();
            let y = DVec3::new(-x.y, x.x, 0.);
            DMat4::from_cols(
                DVec4::new(x.x, x.y, 0., 0.),
                DVec4::new(y.x, y.y, 0., 0.),
                DVec4::new(0., 0., 1., 0.),
                DVec4::new(location.x, location.y, 0., 1.),
            )
        }
        _ => return None,
    };
    Some(scale_matrix_translation(matrix, translation_scale))
}

/// IfcMappedItem.MappingTarget (Cartesian transformation operator) in metres.
pub(super) fn cartesian_transformation_matrix(
    by_id: &BTreeMap<u64, &IfcEntityInput>,
    id: u64,
    translation_scale: f64,
) -> Option<DMat4> {
    let entity = by_id.get(&id)?;
    let kind = kind_of(entity);
    if !kind
        .to_ascii_lowercase()
        .starts_with("ifccartesiantransformationoperator")
    {
        return None;
    }
    let direction = |key: &str| {
        entity
            .values
            .get(key)
            .and_then(ref_id)
            .and_then(|direction_id| by_id.get(&direction_id))
            .and_then(|direction| direction_ratios(direction))
    };
    let local_origin = entity
        .values
        .get("LocalOrigin")
        .and_then(ref_id)
        .and_then(|origin_id| by_id.get(&origin_id))
        .and_then(|point| point_coords(point))
        .unwrap_or(DVec3::ZERO);
    let scale = entity
        .values
        .get("Scale")
        .and_then(number)
        .filter(|scale| scale.is_finite() && *scale > 0.)
        .unwrap_or(1.);
    let x = direction("Axis1").unwrap_or(DVec3::X);
    let mut x = if x.length_squared() > 1e-18 {
        x.normalize()
    } else {
        DVec3::X
    };
    let mut y = direction("Axis2").unwrap_or(DVec3::Y);
    if y.length_squared() <= 1e-18 {
        y = DVec3::Y;
    }
    y = y - x * x.dot(y);
    if y.length_squared() <= 1e-18 {
        let fallback = if x.x.abs() < 0.9 { DVec3::Y } else { DVec3::Z };
        y = fallback - x * x.dot(fallback);
    }
    y = y.normalize();
    let z = direction("Axis3")
        .filter(|z| z.length_squared() > 1e-18)
        .map(|z| z.normalize())
        .unwrap_or_else(|| x.cross(y).normalize());
    let (sx, sy, sz) = if kind.to_ascii_lowercase().contains("nonuniform") {
        (
            scale,
            entity
                .values
                .get("Scale2")
                .and_then(number)
                .unwrap_or(scale),
            entity
                .values
                .get("Scale3")
                .and_then(number)
                .unwrap_or(scale),
        )
    } else {
        (scale, scale, scale)
    };
    x *= sx;
    y *= sy;
    let z = z * sz;
    Some(DMat4::from_cols(
        DVec4::new(x.x, x.y, x.z, 0.),
        DVec4::new(y.x, y.y, y.z, 0.),
        DVec4::new(z.x, z.y, z.z, 0.),
        DVec4::new(
            local_origin.x * translation_scale,
            local_origin.y * translation_scale,
            local_origin.z * translation_scale,
            1.,
        ),
    ))
}

impl<'a> ParametricResolver<'a> {
    pub(super) fn new(
        entities: &'a [IfcEntityInput],
        support_entities: &'a [IfcEntityInput],
    ) -> Self {
        let mut by_id = BTreeMap::new();
        let mut by_global = BTreeMap::new();
        let mut by_type_name = BTreeMap::new();
        for entity in support_entities.iter().chain(entities) {
            if let Some(id) = entity.id {
                by_id.entry(id).or_insert(entity);
            }
            if let Some(global_id) = entity.global_id.as_ref().filter(|v| !v.trim().is_empty()) {
                by_global.entry(global_id.clone()).or_insert(entity);
            }
            if let Some(name) = entity.name.as_ref().filter(|v| !v.trim().is_empty()) {
                by_type_name
                    .entry((kind_of(entity), name.clone()))
                    .or_insert(entity);
            }
        }
        Self {
            by_id,
            by_global,
            by_type_name,
        }
    }

    fn product(&self, mesh: &IfcMeshRef) -> Option<&'a IfcEntityInput> {
        if let Some(global_id) = mesh.global_id.as_ref()
            && let Some(product) = self.by_global.get(global_id)
        {
            return Some(product);
        }
        let entity_type = canonical_type_name(mesh.entity_type.as_deref().unwrap_or_default());
        mesh.name
            .as_ref()
            .and_then(|name| self.by_type_name.get(&(entity_type, name.clone())).copied())
    }

    fn axis_placement_3d(&self, id: u64) -> Option<DMat4> {
        axis3d_matrix(&self.by_id, id)
    }

    fn axis_placement_2d(&self, id: u64) -> Option<DMat4> {
        let entity = self.by_id.get(&id)?;
        if kind_of(entity) != "IfcAxis2Placement2D" {
            return None;
        }
        let location = entity
            .values
            .get("Location")
            .and_then(ref_id)
            .and_then(|location_id| self.by_id.get(&location_id))
            .and_then(|point| point_coords(point))
            .unwrap_or(DVec3::ZERO);
        let direction = entity
            .values
            .get("RefDirection")
            .and_then(ref_id)
            .and_then(|direction_id| self.by_id.get(&direction_id))
            .and_then(|direction| direction_ratios(direction))
            .unwrap_or(DVec3::X);
        let mut x = DVec3::new(direction.x, direction.y, 0.);
        if x.length_squared() < 1e-18 {
            x = DVec3::X;
        }
        let x = x.normalize();
        let y = DVec3::new(-x.y, x.x, 0.);
        Some(DMat4::from_cols(
            DVec4::new(x.x, x.y, 0., 0.),
            DVec4::new(y.x, y.y, 0., 0.),
            DVec4::new(0., 0., 1., 0.),
            DVec4::new(location.x, location.y, 0., 1.),
        ))
    }

    fn placement(&self, entity: &IfcEntityInput) -> Option<DMat4> {
        object_placement_matrix(&self.by_id, entity)
    }

    fn profile_points(&self, profile_id: u64) -> Option<(String, Vec<[f64; 3]>, DMat4)> {
        let profile = self.by_id.get(&profile_id)?;
        let placement = if let Some(id) = profile.values.get("Position").and_then(ref_id) {
            self.axis_placement_2d(id)?
        } else {
            DMat4::IDENTITY
        };
        match kind_of(profile).as_str() {
            "IfcRectangleProfileDef" => {
                let x_dim = profile.values.get("XDim").and_then(number)?;
                let y_dim = profile.values.get("YDim").and_then(number)?;
                if x_dim <= 0. || y_dim <= 0. {
                    return None;
                }
                let hx = x_dim * 0.5;
                let hy = y_dim * 0.5;
                Some((
                    "rectangle".into(),
                    vec![[-hx, -hy, 0.], [hx, -hy, 0.], [hx, hy, 0.], [-hx, hy, 0.]],
                    placement,
                ))
            }
            "IfcArbitraryClosedProfileDef" => {
                let curve_id = profile.values.get("OuterCurve").and_then(ref_id)?;
                let curve = self.by_id.get(&curve_id)?;
                if kind_of(curve) != "IfcPolyline" {
                    return None;
                }
                let point_ids = curve.values.get("Points").map(ref_ids)?;
                let mut points: Vec<[f64; 3]> = Vec::new();
                for point_id in point_ids {
                    let point = self.by_id.get(&point_id)?;
                    let coords = point_coords(point)?;
                    let item = [coords.x, coords.y, coords.z];
                    if points
                        .last()
                        .is_none_or(|last| distance3(*last, item) > 1e-9)
                    {
                        points.push(item);
                    }
                }
                if points.len() > 1 && distance3(points[0], *points.last().unwrap()) <= 1e-9 {
                    points.pop();
                }
                (points.len() >= 3).then_some(("polygon".into(), points, placement))
            }
            _ => None,
        }
    }

    fn solid_extrusion(&self, solid_id: u64) -> Option<(String, Vec<[f64; 3]>, Vec<[f64; 3]>)> {
        let solid = self.by_id.get(&solid_id)?;
        if kind_of(solid) != "IfcExtrudedAreaSolid" {
            return None;
        }
        let solid_matrix = if let Some(id) = solid.values.get("Position").and_then(ref_id) {
            self.axis_placement_3d(id)?
        } else {
            DMat4::IDENTITY
        };
        let profile_id = solid.values.get("SweptArea").and_then(ref_id)?;
        let (profile_kind, points, profile_placement) = self.profile_points(profile_id)?;
        let direction_id = solid.values.get("ExtrudedDirection").and_then(ref_id)?;
        let direction = self
            .by_id
            .get(&direction_id)
            .and_then(|entity| direction_ratios(entity))?;
        let depth = solid.values.get("Depth").and_then(number)?;
        if depth <= 0. || !depth.is_finite() {
            return None;
        }
        let basis = solid_matrix * profile_placement;
        let bottom: Vec<[f64; 3]> = points
            .iter()
            .map(|[x, y, z]| {
                let p = basis.transform_point3(DVec3::new(*x, *y, *z));
                [p.x, p.y, p.z]
            })
            .collect();
        let extruded = solid_matrix.transform_vector3(direction * depth);
        let top: Vec<[f64; 3]> = bottom
            .iter()
            .map(|[x, y, z]| [x + extruded.x, y + extruded.y, z + extruded.z])
            .collect();
        if bottom
            .iter()
            .chain(top.iter())
            .any(|p| p.iter().any(|v| !v.is_finite() || v.abs() >= 100000.))
        {
            return None;
        }
        Some((profile_kind, bottom, top))
    }

    pub(super) fn resolve(&self, mesh: &IfcMeshRef) -> Option<MappedExtrusion> {
        let product = self.product(mesh)?;
        let product_matrix = self.placement(product)?;
        let representation_id = product.values.get("Representation").and_then(ref_id)?;
        let definition = self.by_id.get(&representation_id)?;
        if kind_of(definition) != "IfcProductDefinitionShape" {
            return None;
        }
        let representations = definition.values.get("Representations").map(ref_ids)?;
        for representation_id in representations {
            let Some(representation) = self.by_id.get(&representation_id) else {
                continue;
            };
            if kind_of(representation) != "IfcShapeRepresentation" {
                continue;
            }
            if let Some(identifier) = representation
                .values
                .get("RepresentationIdentifier")
                .and_then(|v| v.as_str())
                && !identifier.eq_ignore_ascii_case("Body")
            {
                continue;
            }
            let Some(items) = representation.values.get("Items").map(ref_ids) else {
                continue;
            };
            if items.len() != 1 {
                continue;
            }
            let item_id = items[0];
            let Some(item) = self.by_id.get(&item_id) else {
                continue;
            };
            if kind_of(item) != "IfcExtrudedAreaSolid" {
                continue;
            }
            let Some((profile_kind, bottom, top)) = self.solid_extrusion(item_id) else {
                return None;
            };
            let world_bottom: Vec<[f64; 3]> = bottom
                .iter()
                .map(|[x, y, z]| {
                    let p = product_matrix.transform_point3(DVec3::new(*x, *y, *z));
                    [p.x, p.y, p.z]
                })
                .collect();
            let world_top: Vec<[f64; 3]> = top
                .iter()
                .map(|[x, y, z]| {
                    let p = product_matrix.transform_point3(DVec3::new(*x, *y, *z));
                    [p.x, p.y, p.z]
                })
                .collect();
            if world_bottom
                .iter()
                .chain(world_top.iter())
                .any(|p| p.iter().any(|v| !v.is_finite() || v.abs() >= 100000.))
            {
                return None;
            }
            return Some(MappedExtrusion {
                profile_kind,
                bottom: world_bottom,
                top: world_top,
            });
        }
        None
    }
}

fn distance3(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn z_spread(points: &[[f64; 3]]) -> f64 {
    let lo = points.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let hi = points
        .iter()
        .map(|p| p[2])
        .fold(f64::NEG_INFINITY, f64::max);
    hi - lo
}

fn vertical_faces<'a>(
    extrusion: &'a MappedExtrusion,
) -> Option<(Vec<[f64; 3]>, Vec<[f64; 3]>, f64, f64)> {
    if extrusion.bottom.len() < 3 || extrusion.bottom.len() != extrusion.top.len() {
        return None;
    }
    let low_tol = 1e-3;
    if z_spread(&extrusion.bottom) > low_tol || z_spread(&extrusion.top) > low_tol {
        return None;
    }
    let bottom_z =
        extrusion.bottom.iter().map(|p| p[2]).sum::<f64>() / extrusion.bottom.len() as f64;
    let top_z = extrusion.top.iter().map(|p| p[2]).sum::<f64>() / extrusion.top.len() as f64;
    if (top_z - bottom_z).abs() < 0.01 {
        return None;
    }
    if bottom_z <= top_z {
        Some((
            extrusion.bottom.clone(),
            extrusion.top.clone(),
            bottom_z,
            top_z,
        ))
    } else {
        Some((
            extrusion.top.clone(),
            extrusion.bottom.clone(),
            top_z,
            bottom_z,
        ))
    }
}

fn midpoint_xy(a: [f64; 3], b: [f64; 3]) -> Point {
    Point::new((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5)
}

fn rectangle_shape(corners: &[[f64; 3]]) -> Option<(Point, Point, f64, f64)> {
    if corners.len() != 4 {
        return None;
    }
    let p0 = corners[0];
    let p1 = corners[1];
    let p2 = corners[2];
    let p3 = corners[3];
    let e1 = [p1[0] - p0[0], p1[1] - p0[1]];
    let e2 = [p2[0] - p1[0], p2[1] - p1[1]];
    let e3 = [p2[0] - p3[0], p2[1] - p3[1]];
    let l1 = (e1[0] * e1[0] + e1[1] * e1[1]).sqrt();
    let l2 = (e2[0] * e2[0] + e2[1] * e2[1]).sqrt();
    let l3 = (e3[0] * e3[0] + e3[1] * e3[1]).sqrt();
    if l1 < 0.01 || l2 < 0.01 || (l1 - l3).abs() > 1e-3 {
        return None;
    }
    let dot = (e1[0] * e2[0] + e1[1] * e2[1]).abs();
    if dot > 1e-4 * l1 * l2 {
        return None;
    }
    if l1 >= l2 {
        Some((midpoint_xy(p3, p0), midpoint_xy(p1, p2), l2, l1))
    } else {
        Some((midpoint_xy(p0, p1), midpoint_xy(p2, p3), l1, l2))
    }
}

fn polygon_footprint(corners: &[[f64; 3]]) -> Option<Vec<Point>> {
    let mut points: Vec<Point> = Vec::new();
    for corner in corners {
        let point = Point::new(corner[0], corner[1]);
        if !point.finite() {
            return None;
        }
        if points.last().is_none_or(|last| last.distance(point) > 1e-9) {
            points.push(point);
        }
    }
    if points.len() > 1 && points[0].distance(*points.last().unwrap()) <= 1e-9 {
        points.pop();
    }
    if points.len() < 3 {
        return None;
    }
    let signed = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .take(points.len())
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f64>()
        * 0.5;
    if signed.abs() < 1e-6 || !signed.is_finite() {
        return None;
    }
    if signed < 0. {
        points.reverse();
    }
    Some(points)
}

/// Route a mapped extrusion to an editable native shape for its IFC type.
pub(super) fn reconstruct_shape(
    proxy: &MappedMeshProxy,
    story_elevation: f64,
) -> Result<(Shape, Option<SlabContour>), String> {
    let entity_type = proxy
        .entity_type
        .as_deref()
        .map(canonical_type_name)
        .unwrap_or_default();
    let Some(extrusion) = proxy.parametric.as_ref() else {
        return Err("no_single_extruded_area_solid".into());
    };
    match (entity_type.as_str(), extrusion.profile_kind.as_str()) {
        ("IfcWall", "rectangle") => {
            let (bottom, _top, z_low, z_high) =
                vertical_faces(extrusion).ok_or("wall_requires_vertical_extrusion")?;
            let (start, end, thickness, _length) =
                rectangle_shape(&bottom).ok_or("wall_profile_not_rectangle")?;
            let height = z_high - z_low;
            if (z_low - story_elevation).abs() > 1e-2 {
                return Err("wall_base_not_on_story".into());
            }
            if !(0.01..=5.).contains(&thickness) {
                return Err("wall_thickness_out_of_range".into());
            }
            if !(0.01..=100.).contains(&height) {
                return Err("wall_height_out_of_range".into());
            }
            if !crate::precision::segment_meets_minimum(
                start,
                end,
                crate::precision::GeometryContext::CONSTRUCTION.minimum_edge_m,
            ) {
                return Err("wall_axis_degenerate".into());
            }
            Ok((
                Shape::Wall {
                    start,
                    end,
                    thickness,
                    height,
                },
                None,
            ))
        }
        ("IfcSlab", "rectangle" | "polygon") => {
            let (bottom, _top, z_low, z_high) =
                vertical_faces(extrusion).ok_or("slab_requires_vertical_extrusion")?;
            let thickness = z_high - z_low;
            if !(crate::model::SLAB_MIN_THICKNESS_M..=crate::model::SLAB_MAX_THICKNESS_M)
                .contains(&thickness)
            {
                return Err("slab_thickness_out_of_range".into());
            }
            let points = polygon_footprint(&bottom).ok_or("slab_profile_degenerate")?;
            let (min, max) = crate::slab_geometry::bounds(&points);
            let contour = SlabContour {
                points,
                arcs: Vec::new(),
                holes: Vec::new(),
                elevation: z_high - story_elevation,
                edge_settings: Vec::new(),
            };
            crate::slab_geometry::validate_contour(&contour)?;
            Ok((
                Shape::Slab {
                    min,
                    max,
                    thickness,
                    exclude_from_gfa: false,
                    corner_radius: 0.,
                    top_chamfer: 0.,
                },
                Some(contour),
            ))
        }
        ("IfcColumn", "rectangle") => {
            let (bottom, _top, z_low, z_high) =
                vertical_faces(extrusion).ok_or("column_requires_vertical_extrusion")?;
            if bottom.len() != 4 {
                return Err("column_profile_not_rectangle".into());
            }
            let center = Point::new(
                bottom.iter().map(|p| p[0]).sum::<f64>() / 4.,
                bottom.iter().map(|p| p[1]).sum::<f64>() / 4.,
            );
            let p0 = bottom[0];
            let p1 = bottom[1];
            let p2 = bottom[2];
            let p3 = bottom[3];
            let width = ((p1[0] - p0[0]).powi(2) + (p1[1] - p0[1]).powi(2)).sqrt();
            let depth = ((p2[0] - p1[0]).powi(2) + (p2[1] - p1[1]).powi(2)).sqrt();
            let opposite_width = ((p2[0] - p3[0]).powi(2) + (p2[1] - p3[1]).powi(2)).sqrt();
            let dot = (p1[0] - p0[0]) * (p2[0] - p1[0]) + (p1[1] - p0[1]) * (p2[1] - p1[1]);
            if (width - opposite_width).abs() > 1e-3
                || dot.abs() > 1e-4 * width * depth
                || width < 0.01
                || depth < 0.01
            {
                return Err("column_profile_not_rectangle".into());
            }
            let axis_rotation = (p1[1] - p0[1]).atan2(p1[0] - p0[0]).to_degrees();
            let height = z_high - z_low;
            let bottom_offset = z_low - story_elevation;
            let section = crate::column::ColumnSection::Rectangular { width, depth };
            section
                .validate()
                .map_err(|_| "column_section_out_of_range".to_string())?;
            if !center.finite()
                || !(0.01..=100.).contains(&height)
                || !(-100. ..=100.).contains(&bottom_offset)
                || !axis_rotation.is_finite()
            {
                return Err("column_dimensions_out_of_range".into());
            }
            Ok((
                Shape::Column {
                    center,
                    section,
                    height,
                    bottom_offset,
                    axis_rotation,
                    inclination: None,
                    plan: Default::default(),
                },
                None,
            ))
        }
        ("IfcBeam", "rectangle") => {
            if extrusion.bottom.len() != 4 || extrusion.top.len() != 4 {
                return Err("beam_profile_not_rectangle".into());
            }
            let mut axis = [0., 0., 0.];
            for (a, b) in extrusion.bottom.iter().zip(extrusion.top.iter()) {
                axis[0] += (b[0] - a[0]) / 4.;
                axis[1] += (b[1] - a[1]) / 4.;
                axis[2] += (b[2] - a[2]) / 4.;
            }
            let axis_xy = (axis[0] * axis[0] + axis[1] * axis[1]).sqrt();
            if axis_xy < 0.01 || axis[2].abs() > 1e-3 {
                return Err("beam_requires_horizontal_extrusion".into());
            }
            let p0 = extrusion.bottom[0];
            let p1 = extrusion.bottom[1];
            let p2 = extrusion.bottom[2];
            let p3 = extrusion.bottom[3];
            let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
            let e2 = [p2[0] - p1[0], p2[1] - p1[1], p2[2] - p1[2]];
            let e3 = [p2[0] - p3[0], p2[1] - p3[1], p2[2] - p3[2]];
            let len = |e: [f64; 3]| (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
            let (l1, l2, l3) = (len(e1), len(e2), len(e3));
            if l1 < 0.01 || l2 < 0.01 || (l1 - l3).abs() > 1e-3 {
                return Err("beam_profile_not_rectangle".into());
            }
            let dot = e1[0] * e2[0] + e1[1] * e2[1] + e1[2] * e2[2];
            if dot.abs() > 1e-4 * l1 * l2 {
                return Err("beam_profile_not_rectangle".into());
            }
            let (width, height) = if vertical_edge(e1) && horizontal_edge(e2) {
                (l2, l1)
            } else if vertical_edge(e2) && horizontal_edge(e1) {
                (l1, l2)
            } else {
                return Err("beam_profile_axis_misaligned".into());
            };
            let centroid = |points: &[[f64; 3]]| {
                let mut x = 0.;
                let mut y = 0.;
                let mut z = 0.;
                for p in points {
                    x += p[0];
                    y += p[1];
                    z += p[2];
                }
                let n = points.len() as f64;
                [x / n, y / n, z / n]
            };
            let base = centroid(&extrusion.bottom);
            let end = centroid(&extrusion.top);
            if (base[2] - end[2]).abs() > 1e-3 {
                return Err("beam_axis_not_horizontal".into());
            }
            let top_z = extrusion
                .bottom
                .iter()
                .chain(extrusion.top.iter())
                .map(|p| p[2])
                .fold(f64::NEG_INFINITY, f64::max);
            let top_offset = top_z - story_elevation;
            let start = Point::new(base[0], base[1]);
            let finish = Point::new(end[0], end[1]);
            if !start.finite()
                || !finish.finite()
                || !(0.01..=100.).contains(&width)
                || !(0.01..=100.).contains(&height)
                || !(-100. ..=100.).contains(&top_offset)
            {
                return Err("beam_dimensions_out_of_range".into());
            }
            let shape = Shape::Beam {
                start,
                end: finish,
                width,
                height,
                top_offset,
                slant_angle: 0.,
                arc: None,
            };
            crate::beam::BeamGeometry {
                start,
                end: finish,
                start_top: top_offset,
                width,
                height,
                slant_angle: 0.,
                arc: None,
            }
            .solid()
            .map_err(|_| "beam_geometry_invalid".to_string())?;
            Ok((shape, None))
        }
        ("IfcWall", _) => Err("wall_profile_requires_rectangle".into()),
        ("IfcColumn", _) => Err("column_profile_requires_rectangle".into()),
        ("IfcBeam", _) => Err("beam_profile_requires_rectangle".into()),
        _ => Err("unsupported_parametric_type".into()),
    }
}

fn vertical_edge(e: [f64; 3]) -> bool {
    let horizontal = (e[0] * e[0] + e[1] * e[1]).sqrt();
    horizontal < 1e-3 * (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt().max(1e-9)
        && e[2].abs() >= 0.01
}

fn horizontal_edge(e: [f64; 3]) -> bool {
    e[2].abs() < 1e-4 && (e[0] * e[0] + e[1] * e[1]).sqrt() >= 0.01
}
