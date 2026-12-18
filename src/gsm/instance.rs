//! Parametric object instances. Frozen definitions are shared, meshes remain in
//! the existing derivation cache; neither this module nor its previews own a Project.
use super::{Definition, Library, source::SourceIdentity};
use crate::{
    derived_geometry::{GeometryDiagnostic, GeometryIdentity, SurfaceMesh},
    model::{Element, Point, Shape},
};
use glam::{DMat4, DVec3};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

/// Reserved id range for script-defined `DEFINE MATERIAL` surfaces. Project
/// surface ids stay in the small positive range, so a synthetic id never
/// shadows a real project surface.
pub const CUSTOM_SURFACE_BASE: u32 = 0x4000_0000;

/// One evaluation-local material declared by `DEFINE MATERIAL "<name>"`.
/// `surface` is the synthetic id carried in `Evaluation::triangle_materials`,
/// so per-face colour provenance needs no extra parallel array.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomMaterial {
    pub surface: crate::surfaces::SurfaceId,
    pub name: String,
    /// `DEFINE MATERIAL` type code (2 = general surface in Archicad HSF).
    pub kind: u32,
    /// RGB in 0..=1.
    pub color: [f64; 3],
    /// 0..=1 opacity complement, matching `Surface::transparency`.
    pub transparency: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
struct StoredBundle {
    definition: Definition,
    macros: Library,
    source: SourceIdentity,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Bundle {
    stored: StoredBundle,
    identity: String,
}
impl Bundle {
    pub fn new(
        definition: Definition,
        macros: Library,
        source: SourceIdentity,
    ) -> Result<Self, String> {
        definition.validate()?;
        for definition in macros.values() {
            definition.validate()?;
        }
        let stored = StoredBundle {
            definition,
            macros,
            source,
        };
        let identity = crate::automation_journal::canonical_hash(&stored)?;
        Ok(Self { stored, identity })
    }
    pub fn definition(&self) -> &Definition {
        &self.stored.definition
    }
    pub fn macros(&self) -> &Library {
        &self.stored.macros
    }
    pub fn source(&self) -> &SourceIdentity {
        &self.stored.source
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }
}
impl Serialize for Bundle {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.stored.serialize(s)
    }
}
impl<'de> Deserialize<'de> for Bundle {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = StoredBundle::deserialize(d)?;
        Self::new(s.definition, s.macros, s.source).map_err(serde::de::Error::custom)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    #[schemars(with = "StoredBundle")]
    pub bundle: Arc<Bundle>,
    #[serde(deserialize_with = "parameter_map")]
    pub parameters: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub material_bindings: BTreeMap<String, crate::surfaces::SurfaceId>,
    #[schemars(with = "crate::automation_registry::XY")]
    pub position: Point,
    /// Persistent per-instance GDL random context. Zero is the legacy/default
    /// evaluation context; shared creation commands assign a stable nonzero seed.
    #[serde(default, skip_serializing_if = "zero_seed")]
    #[schemars(range(max = 9007199254740991u64))]
    pub random_seed: u64,
    pub rotation_degrees: f64,
    pub bottom_offset: f64,
}
fn zero_seed(seed: &u64) -> bool {
    *seed == 0
}
fn parameter_map<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, f64>, D::Error> {
    let source = BTreeMap::<String, f64>::deserialize(d)?;
    let mut result = BTreeMap::new();
    for (key, value) in source {
        if result.insert(key.to_ascii_lowercase(), value).is_some() {
            return Err(serde::de::Error::custom("Duplicate GSM parameter alias"));
        }
    }
    Ok(result)
}
impl Instance {
    pub fn reference_input(&self) -> DefinitionInput {
        DefinitionInput {
            definition_id: self.bundle.identity().into(),
            parameters: self.parameters.clone(),
            material_bindings: self.material_bindings.clone(),
            random_seed: self.random_seed,
            position: self.position,
            rotation_degrees: self.rotation_degrees,
            bottom_offset: self.bottom_offset,
        }
    }
    pub fn readback(&self) -> serde_json::Value {
        serde_json::json!({"instance":self.reference_input(),"name":self.bundle.definition().name,"main_guid":self.bundle.definition().main_guid,"version":self.bundle.definition().version,"source":self.bundle.source()})
    }
    pub fn validate(&self) -> Result<(), String> {
        self.evaluate().map(|_| ())
    }
    /// Structural input only. Script/parameter rules are checked by the source
    /// evaluation phase, which the Editor may reuse for identical inputs.
    pub(crate) fn validate_input(&self) -> Result<(), String> {
        if self.random_seed > 9007199254740991 {
            return Err("GDL_RANDOM_CONTEXT_OUT_OF_RANGE".into());
        }
        let definition = self.bundle.definition();
        if !definition.placeable {
            return Err("GSM_NOT_PLACEABLE".into());
        }
        if definition.ancestry.iter().any(|g| {
            [
                "6ACDA889-69B2-4EC5-936C-CB1DA7032A92",
                "F6AE9687-2BC7-4D47-88C9-8F793E1DE2D6",
                "11E85B84-8DD1-491B-A2FE-337454A91545",
                "2EC5287F-2262-4CAB-BE0A-0C3307066128",
            ]
            .iter()
            .any(|id| g.eq_ignore_ascii_case(id))
        }) {
            return Err("GSM_HOSTED_OPENING_UNSUPPORTED".into());
        }
        if !definition.ancestry.is_empty()
            && !definition
                .ancestry
                .iter()
                .any(|g| g.eq_ignore_ascii_case("103E8D2C-8230-42E1-9597-46F84CCE28C0"))
        {
            return Err("GSM_OBJECT_SUBTYPE_UNVERIFIED".into());
        }

        if !crate::precision::GeometryContext::point_in_range(self.position)
            || !self.rotation_degrees.is_finite()
            || !self.bottom_offset.is_finite()
            || self.bottom_offset.abs() > 10000.
        {
            return Err("Invalid GSM placement".into());
        }
        Ok(())
    }
    pub fn evaluate(&self) -> Result<super::Evaluation, String> {
        let result = self.evaluate_local_geometry()?;
        result_in_range(&result, self.transform(0.))?;
        Ok(result)
    }
    pub(crate) fn evaluate_local_geometry(&self) -> Result<super::Evaluation, String> {
        self.validate_input()?;
        let result = super::eval::evaluate_with_materials(
            self.bundle.macros(),
            self.bundle.definition(),
            &self.parameters,
            &self.material_bindings,
            self.random_seed,
        )?;
        if result.triangles_m.is_empty() || result.plan_lines_m.is_empty() {
            return Err("GSM requires evaluated 2D and 3D representations".into());
        }
        Ok(result)
    }
    pub fn transform(&self, base: f64) -> DMat4 {
        DMat4::from_translation(DVec3::new(
            self.position.x,
            self.position.y,
            base + self.bottom_offset,
        )) * DMat4::from_rotation_z(self.rotation_degrees.to_radians())
    }
    pub fn moved(&mut self, d: Point) {
        self.position.x += d.x;
        self.position.y += d.y;
    }
    pub fn bounds(&self, base: f64) -> Result<[DVec3; 2], String> {
        Ok(self.snapshot(0, base)?.bounds)
    }
    pub fn snapshot(&self, id: u64, base: f64) -> Result<Derived, String> {
        self.validate_input()?;
        let result = super::eval::evaluate_with_materials(
            self.bundle.macros(),
            self.bundle.definition(),
            &self.parameters,
            &self.material_bindings,
            self.random_seed,
        )?;
        self.snapshot_evaluated(id, base, &result)
    }
    /// A preview's local evaluation is derived data, keyed by the full frozen
    /// definition, parameters, random seed and evaluator version. Placement is
    /// always checked again; no world geometry or Project is authoritative here.
    pub(crate) fn snapshot_evaluated(
        &self,
        id: u64,
        base: f64,
        result: &super::Evaluation,
    ) -> Result<Derived, String> {
        self.validate_input()?;
        let t = self.transform(base);
        result_in_range(result, t)?;
        let triangles: Vec<_> = result
            .triangles_m
            .iter()
            .map(|tri| tri.map(|p| t.transform_point3(DVec3::from_array(p))))
            .collect();
        if triangles.is_empty() || result.plan_lines_m.is_empty() {
            return Err("GSM requires evaluated 2D and 3D representations".into());
        }
        let plan_lines: Vec<_> = result
            .plan_lines_m
            .iter()
            .map(|line| {
                line.map(|p| {
                    let p = t.transform_point3(DVec3::new(p[0], p[1], 0.));
                    Point::new(p.x, p.y)
                })
            })
            .collect();
        let mut edges = feature_edges(&triangles);
        edges.extend(
            result
                .model_lines_m
                .iter()
                .map(|line| line.map(|p| t.transform_point3(DVec3::from_array(p)))),
        );
        let bounds = triangles
            .iter()
            .flatten()
            .chain(edges.iter().flatten())
            .fold(
                [DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY)],
                |[a, b], p| [a.min(*p), b.max(*p)],
            );
        if bounds.iter().any(|p| {
            !p.is_finite() || p.abs().max_element() > crate::precision::LOCAL_COORDINATE_LIMIT_M
        }) {
            return Err("GSM geometry outside project coordinate range".into());
        }
        let mut plan_outline: Vec<_> = plan_lines.iter().flatten().copied().collect();
        use geo::ConvexHull;
        plan_outline =
            geo::MultiPoint::from(plan_outline.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>())
                .convex_hull()
                .exterior()
                .0
                .iter()
                .map(|p| Point::new(p.x, p.y))
                .collect();
        if plan_outline.first() == plan_outline.last() {
            plan_outline.pop();
        }
        let plan_hotlines = result
            .plan_hotlines_m
            .iter()
            .map(|line| {
                line.map(|p| {
                    let p = t.transform_point3(DVec3::new(p[0], p[1], 0.));
                    Point::new(p.x, p.y)
                })
            })
            .collect();
        let hotspots = result
            .hotspots_m
            .iter()
            .map(|p| t.transform_point3(DVec3::from_array(*p)))
            .collect();
        let identity = crate::derived_geometry::identity(
            id,
            &(
                &self.bundle.identity,
                &self.parameters,
                &self.material_bindings,
                self.random_seed,
                self.position,
                self.rotation_degrees,
                self.bottom_offset,
            ),
            base,
            super::EVALUATOR_RULE_VERSION,
        )?;
        Ok(Derived {
            identity,
            mesh: SurfaceMesh { triangles, edges },
            triangle_materials: result.triangle_materials.clone(),
            custom_materials: result.custom_materials.clone(),
            texture_inverse: t.inverse(),
            bounds,
            plan_lines,
            plan_outline,
            hotspots,
            plan_hotlines,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Derived {
    pub identity: GeometryIdentity,
    pub mesh: SurfaceMesh,
    pub triangle_materials: Vec<Option<crate::surfaces::SurfaceId>>,
    /// Evaluation-local `DEFINE MATERIAL` palette that owns the synthetic
    /// `CUSTOM_SURFACE_BASE` ids carried by `triangle_materials`. Kept on the
    /// derived snapshot so shaded snapshots and the 3D renderer can resolve
    /// real per-face colours without re-evaluating the definition.
    pub custom_materials: Vec<CustomMaterial>,
    pub texture_inverse: DMat4,
    pub bounds: [DVec3; 2],
    pub plan_lines: Vec<[Point; 2]>,
    pub plan_hotlines: Vec<[Point; 2]>,
    /// Selection broad phase only; never painted as a substitute GDL symbol.
    pub plan_outline: Vec<Point>,
    pub hotspots: Vec<DVec3>,
}
impl Derived {
    pub fn plan_hit(&self, point: Point, tolerance: f64) -> bool {
        self.plan_lines
            .iter()
            .chain(self.plan_hotlines.iter())
            .any(|[a, b]| crate::geometry::segment_distance(point, *a, *b) <= tolerance)
            || self
                .hotspots
                .iter()
                .any(|p| Point::new(p.x, p.y).distance(point) <= tolerance)
    }
    pub fn clipped(
        &self,
        polygon: Option<&[Point]>,
        range: Option<(f64, f64)>,
    ) -> Result<SurfaceMesh, GeometryDiagnostic> {
        if polygon.is_none() && range.is_none() {
            return Ok(self.mesh.clone());
        }
        let run = || -> Result<SurfaceMesh, String> {
            let mut planes = Vec::new();
            if let Some(ring) = polygon {
                crate::geometry_validation::validate_clip_context(Some(ring), range)?;
                let sign = crate::geometry::polygon_area(ring).signum();
                for i in 0..ring.len() {
                    let a = ring[i];
                    let b = ring[(i + 1) % ring.len()];
                    let c = ring[(i + 2) % ring.len()];
                    if ((b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x)) * sign < -1e-10 {
                        return Err("Concave GSM marquee clipping is unsupported".into());
                    }
                    let normal = DVec3::new((b.y - a.y) * sign, -(b.x - a.x) * sign, 0.);
                    planes.push(crate::cutaway::CuttingPlane::new(
                        i as u64 + 1,
                        normal.to_array(),
                        normal.dot(DVec3::new(a.x, a.y, 0.)),
                    )?);
                }
            }
            if let Some((a, b)) = range {
                let (a, b) = (a.min(b), a.max(b));
                let id = planes.len() as u64 + 1;
                planes.push(crate::cutaway::CuttingPlane::new(id, [0., 0., -1.], -a)?);
                planes.push(crate::cutaway::CuttingPlane::new(id + 1, [0., 0., 1.], b)?);
            }
            Ok(crate::cutaway_geometry::clip_mesh(&self.mesh, &planes, true)?.surface_mesh())
        };
        run().map_err(|m| {
            GeometryDiagnostic::error(self.identity.element_id, "GSM_CLIP_FAILED", "clipping", m)
        })
    }
}

fn result_in_range(result: &super::Evaluation, transform: DMat4) -> Result<(), String> {
    let points = result
        .triangles_m
        .iter()
        .flatten()
        .copied()
        .chain(result.hotspots_m.iter().copied())
        .chain(result.model_lines_m.iter().flatten().copied())
        .chain(
            result
                .plan_hotlines_m
                .iter()
                .flatten()
                .map(|p| [p[0], p[1], 0.]),
        )
        .chain(
            result
                .plan_lines_m
                .iter()
                .flatten()
                .map(|p| [p[0], p[1], 0.]),
        );
    if points
        .map(|p| transform.transform_point3(DVec3::from_array(p)))
        .any(|p| {
            !p.is_finite() || p.abs().max_element() >= crate::precision::LOCAL_COORDINATE_LIMIT_M
        })
    {
        return Err("GSM geometry outside project coordinate range".into());
    }
    Ok(())
}
pub fn derive(e: &Element, base: f64) -> Result<Derived, GeometryDiagnostic> {
    let Shape::GsmObject { spec } = &e.shape else {
        return Err(GeometryDiagnostic::error(
            e.id,
            "GSM_TYPE_MISMATCH",
            "object",
            "Expected GSM object",
        ));
    };
    spec.snapshot(e.id, base)
        .map_err(|m| GeometryDiagnostic::error(e.id, "GSM_EVALUATION_FAILED", "object", m))
}

/// Shared crease and boundary extraction for committed display and insertion previews.
pub(crate) fn feature_edges(triangles: &[[DVec3; 3]]) -> Vec<[DVec3; 2]> {
    let mut edge_map = BTreeMap::<([u64; 3], [u64; 3]), ([DVec3; 2], Vec<DVec3>)>::new();
    for &[a, b, c] in triangles {
        let normal = (b - a).cross(c - a).normalize_or_zero();
        for [a, b] in [[a, b], [b, c], [c, a]] {
            let key = |p: DVec3| {
                p.to_array().map(|x| {
                    if x == 0. {
                        0.0f64.to_bits()
                    } else {
                        x.to_bits()
                    }
                })
            };
            let mut k = [key(a), key(b)];
            k.sort();
            edge_map
                .entry((k[0], k[1]))
                .or_insert(([a, b], Vec::new()))
                .1
                .push(normal);
        }
    }
    edge_map
        .into_values()
        .filter(|(_, n)| n.len() != 2 || n[0].dot(n[1]) < 1. - 1e-8)
        .map(|(e, _)| e)
        .collect()
}

/// Native HSF folder placement input. The standard plain-text HSF object
/// (`paramlist.xml` + `scripts/*.gdl`) is read directly with the zero-external
/// dependency reader; its definition is frozen into the project as a regular
/// `GsmObject` instance. The external folder is never modified and may be
/// absent after placement because the saved instance keeps the nested bundle.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HsfInput {
    /// A single HSF object folder or a library root of HSF object folders.
    pub library_path: std::path::PathBuf,
    /// HSF object name (the object folder basename). Omitted selects the only
    /// object in a library root, or the basename of a single object folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_name: Option<String>,
    #[serde(default, deserialize_with = "parameter_map")]
    pub parameters: BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub material_bindings: BTreeMap<String, crate::surfaces::SurfaceId>,
    #[schemars(with = "crate::automation_registry::XY")]
    pub position: Point,
    #[serde(default)]
    pub rotation_degrees: f64,
    #[serde(default)]
    pub bottom_offset: f64,
}
impl HsfInput {
    fn instance(&self) -> Result<Instance, String> {
        let root = &self.library_path;
        if !root.is_absolute() {
            return Err("HSF_LIBRARY_PATH_MUST_BE_ABSOLUTE".into());
        }
        let objects = super::source::discover_hsf_objects(root)?;
        let requested = self
            .object_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let selected = if let Some(name) = requested {
            let matched: Vec<_> = objects
                .iter()
                .filter(|path| {
                    path.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n == name)
                })
                .collect();
            matched
                .first()
                .copied()
                .ok_or_else(|| format!("HSF_OBJECT_NOT_FOUND: {name}"))?
        } else if objects.len() == 1 {
            &objects[0]
        } else {
            return Err("HSF_OBJECT_NAME_REQUIRED".into());
        };
        let object = super::source::load_hsf_object(selected)?;
        let bundle = Arc::new(Bundle::new(
            object.definition,
            Library::new(),
            object.identity,
        )?);
        let instance = Instance {
            bundle,
            parameters: self.parameters.clone(),
            material_bindings: self.material_bindings.clone(),
            random_seed: 0,
            position: self.position,
            rotation_degrees: self.rotation_degrees,
            bottom_offset: self.bottom_offset,
        };
        instance.validate_input()?;
        Ok(instance)
    }
}

/// Wire input resolves to the same immutable definition already owned by the host
/// or a saved project instance. It never imports files or creates another model.
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum Input {
    Definition(DefinitionInput),
    Embedded(Instance),
    Hsf(HsfInput),
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DefinitionInput {
    pub definition_id: String,
    #[serde(default, skip_serializing_if = "zero_seed")]
    #[schemars(range(max = 9007199254740991u64))]
    pub random_seed: u64,
    #[serde(default, deserialize_with = "parameter_map")]
    pub parameters: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub material_bindings: BTreeMap<String, crate::surfaces::SurfaceId>,
    #[schemars(with = "crate::automation_registry::XY")]
    pub position: Point,
    #[serde(default)]
    pub rotation_degrees: f64,
    #[serde(default)]
    pub bottom_offset: f64,
}
impl Input {
    pub(crate) fn resolve(
        &self,
        project: &crate::model::Project,
        catalogue: Option<&super::catalog::Catalogue>,
    ) -> Result<Instance, String> {
        match self {
            Self::Embedded(instance) => Ok(instance.clone()),
            Self::Hsf(input) => input.instance(),
            Self::Definition(input) => {
                if input.definition_id.len() != 64
                    || !input.definition_id.bytes().all(|b| b.is_ascii_hexdigit())
                {
                    return Err("GSM_INVALID_DEFINITION_ID".into());
                }
                let saved = project.elements.iter().find_map(|e| {
                    if let Shape::GsmObject { spec } = &e.shape {
                        (spec.bundle.identity() == input.definition_id).then(|| spec.bundle.clone())
                    } else {
                        None
                    }
                });
                let bundle=saved.or_else(||catalogue.and_then(|c|c.entries.iter().filter(|e|e.error.is_none()).filter_map(|e|e.instance.as_ref()).find(|i|i.bundle.identity()==input.definition_id).map(|i|i.bundle.clone()))).ok_or("GSM_DEFINITION_NOT_LOADED: inspect the library or query a saved instance first")?;
                Ok(Instance {
                    bundle,
                    parameters: input.parameters.clone(),
                    material_bindings: input.material_bindings.clone(),
                    random_seed: input.random_seed,
                    position: input.position,
                    rotation_degrees: input.rotation_degrees,
                    bottom_offset: input.bottom_offset,
                })
            }
        }
    }
}
