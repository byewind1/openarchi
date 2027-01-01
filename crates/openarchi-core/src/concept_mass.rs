//! Authored concept envelopes. These solids are neither habitable Zones nor construction material.
use crate::model::{ArcSegment, Element, Point, Shape, SlabContour};
use serde::{Deserialize, Serialize};
pub mod deformation;
pub mod surface;
pub use deformation::{EdgeKind, MassEdge, VertexOffsets};
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConceptMassSpec {
    pub outline: Vec<Point>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arcs: Vec<Option<ArcSegment>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hole_arcs: Vec<Vec<Option<ArcSegment>>>,
    #[serde(default)]
    pub holes: Vec<Vec<Point>>,
    pub height: f64,
    #[serde(default)]
    pub bottom_offset: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deformation: Vec<VertexOffsets>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polyhedron: Option<surface::Polyhedron>,
    /// Site/water feature geometry excluded from footprint/GFA/FAR/coverage.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_from_gfa: bool,
    /// Explicitly marks an imported open surface sheet (e.g. native SketchUp
    /// faces that are not a watertight solid). Only a marked mass takes the
    /// open-surface derivation branch: no closed-shell, positive-volume or
    /// self-intersection requirement, zero volume, never counted as GFA.
    /// Unmarked masses keep the closed-shell contract unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported_open_surface: bool,
}
impl ConceptMassSpec {
    pub fn is_locally_edited(&self) -> bool {
        !self.deformation.is_empty() || self.polyhedron.is_some()
    }
    pub fn plan_edit_nodes(&self) -> Vec<Point> {
        if let Some(p) = &self.polyhedron {
            p.vertices.iter().map(|v| Point::new(v[0], v[1])).collect()
        } else {
            self.outline
                .iter()
                .chain(self.holes.iter().flatten())
                .copied()
                .collect()
        }
    }
    pub fn plan_edit_segments(&self) -> Vec<(Point, Point)> {
        if self.polyhedron.is_some() {
            deformation::edge_segments(self, 0.)
                .into_iter()
                .map(|(_, [a, b])| (Point::new(a.x, a.y), Point::new(b.x, b.y)))
                .filter(|(a, b)| a.distance(*b) > 1e-9)
                .collect()
        } else {
            self.paths()
                .iter()
                .flat_map(|r| (0..r.len()).map(|i| (r[i], r[(i + 1) % r.len()])))
                .collect()
        }
    }
    pub fn contour(&self) -> SlabContour {
        SlabContour {
            points: self.outline.clone(),
            arcs: self.arcs.clone(),
            holes: self
                .holes
                .iter()
                .enumerate()
                .map(|(i, p)| SlabContour {
                    points: p.clone(),
                    arcs: self.hole_arcs.get(i).cloned().unwrap_or_default(),
                    ..Default::default()
                })
                .collect(),
            elevation: self.bottom_offset + self.height,
            ..Default::default()
        }
    }
    fn validate_parameters(&self) -> Result<(), String> {
        if !self.height.is_finite()
            || !(0.01..=100.).contains(&self.height)
            || !self.bottom_offset.is_finite()
            || !(-100. ..=100.).contains(&self.bottom_offset)
        {
            return Err("Invalid concept mass parameters".into());
        }
        if self.polyhedron.is_some()
            && ((self.height - self.envelope_height()).abs() > 1e-6
                || (self.bottom_offset - self.envelope_bottom()).abs() > 1e-6
                || self
                    .arcs
                    .iter()
                    .chain(self.hole_arcs.iter().flatten())
                    .any(Option::is_some))
        {
            return Err("Invalid concept mass parameters".into());
        }
        if !self.hole_arcs.is_empty() && self.hole_arcs.len() != self.holes.len() {
            return Err("Invalid concept mass parameters".into());
        }
        if self.polyhedron.is_some() && !self.deformation.is_empty() {
            return Err("Invalid concept mass deformation".into());
        }
        if !self.deformation.is_empty()
            && (self.deformation.len() != deformation::node_count(self)
                || self.deformation.iter().any(|o| {
                    o.lower
                        .iter()
                        .chain(&o.upper)
                        .any(|v| !v.is_finite() || v.abs() > 10000.)
                }))
        {
            return Err("Invalid concept mass deformation".into());
        }
        crate::slab_geometry::validate_contour(&self.contour())
    }
    pub fn validate(&self) -> Result<(), String> {
        self.validate_parameters()?;
        if self.imported_open_surface {
            return self.validate_open_surface();
        }
        if self.is_locally_edited() {
            self.derived()?;
        }
        Ok(())
    }
    /// Open-surface branch: coplanar triangulation plus finite/bounds checks
    /// only. No closed-shell, positive-volume or self-intersection requirement.
    fn validate_open_surface(&self) -> Result<(), String> {
        let poly = self
            .polyhedron
            .as_ref()
            .ok_or("Invalid concept mass face")?;
        let patches = poly.patches()?;
        if patches.is_empty() {
            return Err("Invalid concept mass face".into());
        }
        Ok(())
    }
    fn derived(&self) -> Result<crate::slab_geometry::DerivedSlab, String> {
        let mut p = crate::model::Project::default();
        p.add(
            0,
            crate::model::Material::Concrete,
            Shape::ConceptMass { spec: self.clone() },
        );
        derive(&p.elements[0], 0.).map_err(|e| e.message)
    }
    pub fn envelope_bottom(&self) -> f64 {
        if let Some(p) = &self.polyhedron {
            return p
                .vertices
                .iter()
                .map(|v| v[2])
                .fold(f64::INFINITY, f64::min);
        }
        if self.deformation.is_empty() {
            return self.bottom_offset;
        }
        deformation::control_points(self, 0.)
            .iter()
            .flatten()
            .map(|p| p.z)
            .fold(f64::INFINITY, f64::min)
    }
    pub fn set_envelope(&mut self, height: f64, bottom: f64) -> Result<(), String> {
        if !height.is_finite()
            || !(0.01..=100.).contains(&height)
            || !bottom.is_finite()
            || !(-100. ..=100.).contains(&bottom)
        {
            return Err("Invalid concept mass parameters".into());
        }
        if self.polyhedron.is_some() {
            return surface::set_envelope(self, height, bottom);
        }
        if self.deformation.is_empty() {
            self.height = height;
            self.bottom_offset = bottom;
            return self.validate();
        }
        let bottom_change = bottom - self.envelope_bottom();
        self.bottom_offset += bottom_change;
        let max_upper = deformation::control_points(self, 0.)
            .iter()
            .map(|p| p[1].z)
            .fold(f64::NEG_INFINITY, f64::max);
        self.height += bottom + height - max_upper;
        deformation::normalize(self);
        if (self.envelope_bottom() - bottom).abs() > 1e-7
            || (self.envelope_height() - height).abs() > 1e-7
        {
            return Err("Invalid concept mass parameters".into());
        }
        self.validate()
    }
    pub fn envelope_height(&self) -> f64 {
        if let Some(p) = &self.polyhedron {
            return p
                .vertices
                .iter()
                .map(|v| v[2])
                .fold(f64::NEG_INFINITY, f64::max)
                - self.envelope_bottom();
        }
        // Legacy quantified checks compare stored values exactly. A round trip
        // through (bottom + height) - bottom can change the last floating bit.
        if self.deformation.is_empty() {
            return self.height;
        }
        let points = deformation::control_points(self, 0.);
        points
            .iter()
            .flatten()
            .map(|p| p.z)
            .fold(f64::NEG_INFINITY, f64::max)
            - points
                .iter()
                .flatten()
                .map(|p| p.z)
                .fold(f64::INFINITY, f64::min)
    }
    pub fn derived_measurements(&self) -> (f64, f64) {
        if !self.is_locally_edited() {
            let area = crate::slab_geometry::contour_area(&self.contour());
            return (area, area * self.height);
        }
        self.derived()
            .map_or((f64::NAN, f64::NAN), |g| (g.plan_area_m2, g.volume_m3))
    }
    pub fn area(&self) -> f64 {
        if self.is_locally_edited() {
            return self.derived().map_or(f64::NAN, |g| g.plan_area_m2);
        }
        crate::slab_geometry::contour_area(&self.contour())
    }
    /// Display/analysis samples of the exact authored arcs, never editable vertices.
    pub fn paths(&self) -> Vec<Vec<Point>> {
        if self.is_locally_edited() {
            return self.derived().map_or_else(|_| vec![], |g| g.plan_paths);
        }
        let c = self.contour();
        std::iter::once(&c)
            .chain(c.holes.iter())
            .map(crate::slab_geometry::ring_path)
            .collect()
    }

    pub fn volume(&self) -> f64 {
        if self.is_locally_edited() {
            return self.derived().map_or(f64::NAN, |g| g.volume_m3);
        }
        self.area() * self.height
    }
    pub fn transform(&mut self, f: impl Fn(Point) -> Point) {
        let o = f(Point::new(0., 0.));
        let x = f(Point::new(1., 0.));
        let y = f(Point::new(0., 1.));
        let scale = o.distance(x);
        let mirror = (x.x - o.x) * (y.y - o.y) - (x.y - o.y) * (y.x - o.x) < 0.;
        for offset in &mut self.deformation {
            for p in [&mut offset.upper, &mut offset.lower] {
                let at = f(Point::new(p[0], p[1]));
                p[0] = at.x - o.x;
                p[1] = at.y - o.y;
            }
        }
        for arc in self
            .arcs
            .iter_mut()
            .chain(self.hole_arcs.iter_mut().flatten())
            .flatten()
        {
            arc.radius *= scale;
            if mirror {
                arc.clockwise = !arc.clockwise;
            }
        }
        if let Some(poly) = &mut self.polyhedron {
            for q in &mut poly.vertices {
                let p = f(Point::new(q[0], q[1]));
                q[0] = p.x;
                q[1] = p.y;
            }
        }
        for p in self
            .outline
            .iter_mut()
            .chain(self.holes.iter_mut().flatten())
        {
            *p = f(*p);
        }
    }
}
pub fn derive(
    e: &Element,
    base: f64,
) -> Result<crate::slab_geometry::DerivedSlab, crate::derived_geometry::GeometryDiagnostic> {
    let error = |message| {
        crate::derived_geometry::GeometryDiagnostic::error(
            e.id,
            "INVALID_CONCEPT_MASS",
            "concept_mass",
            message,
        )
    };
    let Shape::ConceptMass { spec } = &e.shape else {
        return Err(error("Element is not a concept mass".into()));
    };
    spec.validate_parameters().map_err(error)?;
    // Reuse the checked prism kernel with a disposable input adapter, never change live shape identity.
    let mut input = e.clone();
    let (min, max) = crate::slab_geometry::contour_bounds(&spec.contour());
    input.shape = Shape::Slab {
        min,
        max,
        thickness: spec.height,
        exclude_from_gfa: false,
        corner_radius: 0.0,
        top_chamfer: 0.0,
    };
    input.slab_contour = Some(spec.contour());
    let mut g = crate::slab_geometry::derive_space_prism(&input, base)?;
    if spec.polyhedron.is_some() && spec.imported_open_surface {
        surface::derive_open_into(spec, base, &mut g).map_err(error)?;
    } else if spec.polyhedron.is_some() {
        surface::derive_into(spec, base, &mut g).map_err(error)?;
    } else {
        if !spec.deformation.is_empty() {
            deformation::apply(spec, base, &mut g).map_err(error)?;
        }
        g.mass_faces = Some(surface::legacy_faces(e, &g).map_err(error)?);
    }
    g.identity = crate::derived_geometry::identity(e.id, spec, base, 3).map_err(error)?;
    Ok(g)
}
/// Exact point on a straight authored edge, used by the pixel-based insertion
/// snap. Screen coordinates are never persisted as a shallow unintended kink.
pub fn straight_edge_projection(element: &Element, index: usize, point: Point) -> Option<Point> {
    if !matches!(element.shape, Shape::ConceptMass { .. }) {
        return None;
    }
    let mut remaining = index;
    for ring in crate::slab_geometry::rings(element) {
        if remaining < ring.points.len() {
            if ring.arcs.get(remaining).is_some_and(Option::is_some) {
                return None;
            }
            let a = ring.points[remaining];
            let b = ring.points[(remaining + 1) % ring.points.len()];
            let dx = b.x - a.x;
            let dy = b.y - a.y;
            let t =
                (((point.x - a.x) * dx + (point.y - a.y) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
            return Some(Point::new(a.x + dx * t, a.y + dy * t));
        }
        remaining -= ring.points.len();
    }
    None
}
/// A single-region exact contour edit. The temporary slab is only an
/// adapter to the existing contour kernel, never a second live model object.
pub fn changed_footprint(
    element: &Element,
    index: usize,
    change: &crate::slab_geometry::SlabChange,
    anchor: Point,
    point: Point,
) -> Result<ConceptMassSpec, String> {
    use crate::slab_geometry::SlabChange as C;
    let Shape::ConceptMass { spec } = &element.shape else {
        return Err("Element is not a concept mass".into());
    };
    spec.validate()?;
    if matches!(change, C::SetEdge { .. }) {
        return Err("Concept masses have vertical envelope edges".into());
    }
    // A screen-projected click on a straight edge can be a few micrometres
    // off its plane. Keep an on-edge insertion exactly collinear, while an
    // intentional off-edge insertion still creates two new directions.
    if spec.polyhedron.is_some() {
        return Err("This contour operation cannot preserve the local edge edits".into());
    }
    let mut point = point;
    if matches!(change, C::InsertNode)
        && let Some(on_edge) = straight_edge_projection(element, index, point)
        && point.distance(on_edge) <= 1e-5
    {
        point = on_edge;
    }
    let mut adapter = element.clone();
    let (min, max) = crate::slab_geometry::contour_bounds(&spec.contour());
    adapter.shape = Shape::Slab {
        min,
        max,
        thickness: spec.height,
        exclude_from_gfa: false,
        corner_radius: 0.0,
        top_chamfer: 0.0,
    };
    adapter.slab_contour = Some(spec.contour());
    let mut deformation = spec.deformation.clone();
    let mut regions = if matches!(change, C::OffsetEdge) {
        let (contour, origins) = crate::slab_geometry::offset_mass_edge_with_origins(
            spec.contour(),
            index,
            anchor,
            point,
        )?;
        if !deformation.is_empty() {
            deformation = origins.into_iter().map(|i| spec.deformation[i]).collect();
        }
        vec![contour]
    } else {
        crate::slab_geometry::changed(&adapter, index, change, anchor, point)?
    };
    if regions.len() != 1 {
        return Err("Concept mass footprint must remain one connected region".into());
    }
    let contour = regions.remove(0);
    if !deformation.is_empty() {
        let count = std::iter::once(&contour)
            .chain(&contour.holes)
            .map(|r| r.points.len())
            .sum::<usize>();
        if count == deformation::node_count(spec) + 1
            && matches!(change, C::InsertNode | C::InsertArcNode)
        {
            let inserted = deformation::interpolate_offsets(
                spec,
                index,
                if matches!(change, C::InsertArcNode) {
                    anchor
                } else {
                    point
                },
            )?;
            deformation.insert(index + 1, inserted);
        } else if count != deformation.len() {
            return Err("This contour operation cannot preserve the local edge edits".into());
        }
    }
    let compact = |a: Vec<Option<ArcSegment>>| {
        if a.iter().any(Option::is_some) {
            a
        } else {
            vec![]
        }
    };
    let mut hole_arcs: Vec<_> = contour
        .holes
        .iter()
        .map(|h| compact(h.arcs.clone()))
        .collect();
    if hole_arcs.iter().all(Vec::is_empty) {
        hole_arcs.clear();
    }
    let mut result = ConceptMassSpec {
        outline: contour.points,
        arcs: compact(contour.arcs),
        hole_arcs,
        holes: contour.holes.into_iter().map(|h| h.points).collect(),
        height: spec.height,
        deformation,
        polyhedron: None,
        bottom_offset: if matches!(change, C::OffsetEdge) {
            spec.bottom_offset
        } else {
            contour.elevation - spec.height
        },
        exclude_from_gfa: false,
        imported_open_surface: false,
    };
    deformation::normalize(&mut result);
    result.validate()?;
    Ok(result)
}

/// Wire input for one footprint position, in project metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Xy {
    pub x: f64,
    pub y: f64,
}
impl From<Xy> for Point {
    fn from(p: Xy) -> Self {
        Self::new(p.x, p.y)
    }
}

/// Typed concept-mass footprint edit for the shared CLI/MCP/native command
/// surface. Each variant routes through the exact `changed_footprint` service
/// the 2D plan and 3D pet palettes use, so one geometry path serves all three
/// callers. `index` is the global ring index: outer-ring segments/nodes first,
/// then each hole's, matching the plan hit adapters.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MassFootprintEdit {
    /// Insert a node into straight segment `index` at `point`.
    InsertNode { index: usize, point: Xy },
    /// Split arc segment `index` at `anchor`, which must lie on that arc.
    InsertArcNode { index: usize, anchor: Xy },
    /// Move node `index` to `point`; coinciding with a neighbour removes it.
    MoveNode { index: usize, point: Xy },
    /// Curve straight segment `index` to pass through `through`.
    CurveEdge { index: usize, through: Xy },
    /// Redefine segment `index` with a tangent arc: `point` is the tangent
    /// handle, `anchor` (nearest segment endpoint) picks the tangent end.
    TangentArc { index: usize, anchor: Xy, point: Xy },
    /// Offset edge `index` perpendicular from the on-edge reference `anchor`
    /// towards `point`.
    OffsetEdge { index: usize, anchor: Xy, point: Xy },
    /// Offset the whole ring perpendicular from on-edge `anchor` to `point`.
    OffsetAll { index: usize, anchor: Xy, point: Xy },
    /// Round corner node `index` with radius `radius_m`.
    Fillet { index: usize, radius_m: f64 },
    /// Chamfer corner node `index` with `radius_m`.
    Chamfer { index: usize, radius_m: f64 },
}
impl MassFootprintEdit {
    /// Apply through the shared footprint service; same validation, errors
    /// and one-undo semantics as the palette edits. Deformed or polyhedral
    /// masses reject contour edits exactly as the shared palette does.
    pub fn apply(&self, source: &Element) -> Result<ConceptMassSpec, String> {
        use crate::slab_geometry::SlabChange as C;
        let (index, change, anchor, point) = match self {
            Self::InsertNode { index, point } => (*index, C::InsertNode, *point, *point),
            Self::InsertArcNode { index, anchor } => (*index, C::InsertArcNode, *anchor, *anchor),
            Self::MoveNode { index, point } => (*index, C::MoveNode, *point, *point),
            Self::CurveEdge { index, through } => (*index, C::Curve, *through, *through),
            Self::TangentArc {
                index,
                anchor,
                point,
            } => (*index, C::Tangent, *anchor, *point),
            Self::OffsetEdge {
                index,
                anchor,
                point,
            } => (*index, C::OffsetEdge, *anchor, *point),
            Self::OffsetAll {
                index,
                anchor,
                point,
            } => (*index, C::OffsetAll, *anchor, *point),
            Self::Fillet { index, radius_m } => (
                *index,
                C::Fillet(*radius_m),
                Xy { x: 0., y: 0. },
                Xy { x: 0., y: 0. },
            ),
            Self::Chamfer { index, radius_m } => (
                *index,
                C::Chamfer(*radius_m),
                Xy { x: 0., y: 0. },
                Xy { x: 0., y: 0. },
            ),
        };
        let (anchor, point): (Point, Point) = (anchor.into(), point.into());
        if !anchor.finite() || !point.finite() {
            return Err("Invalid edit parameters".into());
        }
        changed_footprint(source, index, &change, anchor, point)
    }
}

/// An authored envelope face; side indices refer to exact edges, never samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MassFace {
    Top,
    Bottom,
    Side(usize),
    Surface(usize),
}

pub fn face_normal(
    element: &Element,
    face: MassFace,
    at: glam::DVec3,
) -> Result<glam::DVec3, String> {
    if let Shape::ConceptMass { spec } = &element.shape {
        if let MassFace::Surface(i) = face {
            return derive(element, 0.)
                .map_err(|e| e.message)?
                .mass_faces
                .and_then(|f| f.get(i).map(|f| f.normal()))
                .ok_or("Invalid concept mass face".into());
        }
        if spec.polyhedron.is_some() {
            let i = match face {
                MassFace::Side(i) => surface::face_for_legacy_edge(element, i)?,
                _ => return Err("Select a single planar face".into()),
            };
            return face_normal(element, MassFace::Surface(i), at);
        }
    }
    if let Shape::ConceptMass { spec } = &element.shape
        && !spec.deformation.is_empty()
    {
        return deformation::face_normal(element, face, at);
    }
    match face {
        MassFace::Top => Ok(glam::DVec3::Z),
        MassFace::Bottom => Ok(-glam::DVec3::Z),
        MassFace::Surface(_) => Err("Invalid concept mass face".into()),
        MassFace::Side(index) => {
            let mut offset = 0;
            for (ring_index, ring) in crate::slab_geometry::rings(element).iter().enumerate() {
                if index < offset + ring.points.len() {
                    let n =
                        crate::slab_geometry::normal(ring, index - offset, Point::new(at.x, at.y))?;
                    let path = crate::slab_geometry::ring_path(ring);
                    let area: f64 = path
                        .iter()
                        .zip(path.iter().cycle().skip(1))
                        .take(path.len())
                        .map(|(a, b)| a.x * b.y - b.x * a.y)
                        .sum();
                    let sign = if ring_index == 0 {
                        -area.signum()
                    } else {
                        area.signum()
                    };
                    return Ok(glam::DVec3::new(n.x * sign, n.y * sign, 0.));
                }
                offset += ring.points.len();
            }
            Err("Invalid edit parameters".into())
        }
    }
}

/// Pure candidate builder used by pointer/numeric input and other callers.
pub fn pushed_face(
    element: &Element,
    face: MassFace,
    anchor: glam::DVec3,
    distance: f64,
) -> Result<Element, String> {
    let Shape::ConceptMass { spec } = &element.shape else {
        return Err("Element is not a concept mass".into());
    };
    if !distance.is_finite() {
        return Err("Invalid edit parameters".into());
    }
    if distance == 0. {
        spec.validate()?;
        face_normal(element, face, anchor)?;
        return Ok(element.clone());
    }
    if let MassFace::Surface(i) = face {
        return surface::push_face(element, i, distance);
    }
    if spec.polyhedron.is_some() {
        let i = match face {
            MassFace::Side(i) => surface::face_for_legacy_edge(element, i)?,
            _ => return Err("Select a single planar face".into()),
        };
        return surface::push_face(element, i, distance);
    }
    if !spec.deformation.is_empty() {
        return deformation::moved_face(element, face, anchor, distance);
    }
    let mut next = spec.clone();
    match face {
        MassFace::Surface(_) => unreachable!(),
        MassFace::Top => next.height += distance,
        MassFace::Bottom => {
            next.bottom_offset -= distance;
            next.height += distance;
        }
        MassFace::Side(index) => {
            let n = face_normal(element, face, anchor)?;
            let a = Point::new(anchor.x, anchor.y);
            next = changed_footprint(
                element,
                index,
                &crate::slab_geometry::SlabChange::OffsetEdge,
                a,
                Point::new(a.x + n.x * distance, a.y + n.y * distance),
            )?;
        }
    }
    next.validate()?;
    let mut result = element.clone();
    result.shape = Shape::ConceptMass { spec: next };
    if matches!(face, MassFace::Side(_)) {
        let before = crate::slab_geometry::rings(element);
        let after = crate::slab_geometry::rings(&result);
        let winding = |r: &SlabContour| {
            let p = crate::slab_geometry::ring_path(r);
            p.iter()
                .zip(p.iter().cycle().skip(1))
                .take(p.len())
                .map(|(a, b)| a.x * b.y - b.x * a.y)
                .sum::<f64>()
                .signum()
        };
        if before.len() != after.len()
            || before
                .iter()
                .zip(&after)
                .any(|(a, b)| winding(a) != winding(b))
        {
            return Err("Offset cannot preserve a connected valid path at this distance".into());
        }
    }
    Ok(result)
}

/// Face triangles for picking/highlight from the same authored envelope as rendering.
pub fn face_triangles(
    element: &Element,
    base: f64,
) -> Result<Vec<(MassFace, [glam::DVec3; 3])>, String> {
    let mesh = derive(element, base).map_err(|e| e.message)?;
    face_triangles_from_derived(element, &mesh)
}
pub fn face_triangles_from_derived(
    element: &Element,
    mesh: &crate::slab_geometry::DerivedSlab,
) -> Result<Vec<(MassFace, [glam::DVec3; 3])>, String> {
    if matches!(&element.shape,Shape::ConceptMass{spec} if spec.polyhedron.is_some()) {
        return Ok(mesh
            .mass_faces
            .as_ref()
            .ok_or("Invalid concept mass face")?
            .iter()
            .enumerate()
            .flat_map(|(i, f)| f.triangles.iter().map(move |t| (MassFace::Surface(i), *t)))
            .collect());
    }
    let mut triangles = face_triangles_from_legacy(element, mesh)?;
    if matches!(&element.shape,Shape::ConceptMass{spec} if !spec.deformation.is_empty() && spec.arcs.iter().chain(spec.hole_arcs.iter().flatten()).all(Option::is_none))
        && let Some(faces) = &mesh.mass_faces
    {
        for (kind, t) in &mut triangles {
            let partition = match kind {
                MassFace::Top => 0,
                MassFace::Bottom => 1,
                MassFace::Side(i) => 2 + *i as u64,
                MassFace::Surface(_) => unreachable!(),
            };
            if faces.iter().filter(|f| f.partition == partition).count() > 1 {
                if let Some((i, _)) = faces
                    .iter()
                    .enumerate()
                    .find(|(_, f)| f.partition == partition && f.triangles.contains(t))
                {
                    *kind = MassFace::Surface(i);
                }
            }
        }
    }
    Ok(triangles)
}
pub fn face_triangles_from_legacy(
    element: &Element,
    mesh: &crate::slab_geometry::DerivedSlab,
) -> Result<Vec<(MassFace, [glam::DVec3; 3])>, String> {
    let mut result: Vec<_> = mesh
        .caps
        .iter()
        .map(|&t| {
            (
                if (t[1] - t[0]).cross(t[2] - t[0]).z > 0. {
                    MassFace::Top
                } else {
                    MassFace::Bottom
                },
                t,
            )
        })
        .collect();
    let mut offset = 0;
    let mut side = 0;
    for ring in crate::slab_geometry::rings(element) {
        for (i, &a) in ring.points.iter().enumerate() {
            let b = ring.points[(i + 1) % ring.points.len()];
            let count =
                deformation::source_edge_path(a, b, ring.arcs.get(i).and_then(|a| *a)).len() - 1;
            for _ in 0..count {
                let q = mesh
                    .sides
                    .get(side)
                    .ok_or("Invalid concept mass deformation")?
                    .1;
                result.push((MassFace::Side(offset + i), [q[0], q[1], q[2]]));
                result.push((MassFace::Side(offset + i), [q[0], q[2], q[3]]));
                side += 1;
            }
        }
        offset += ring.points.len();
    }
    Ok(result)
}

impl crate::editor::Editor {
    pub fn place_concept_mass(&mut self, spec: ConceptMassSpec) -> Result<u64, String> {
        spec.validate()?;
        let e =
            self.creation_candidate(self.material, self.wall_layer, Shape::ConceptMass { spec });
        let id = e.id;
        self.apply(crate::command::ModelCommand::AddElement { element: e })?;
        self.set_selection(vec![id]);
        Ok(id)
    }
    pub fn finish_concept_mass(&mut self) -> Result<u64, String> {
        let id = self.place_concept_mass(ConceptMassSpec {
            arcs: vec![],
            hole_arcs: vec![],
            outline: self.polyline_points.clone(),
            holes: vec![],
            height: self.concept_mass_height,
            bottom_offset: self.concept_mass_bottom_offset,
            deformation: vec![],
            polyhedron: None,
            exclude_from_gfa: false,
            imported_open_surface: false,
        })?;
        self.polyline_points.clear();
        self.anchor = None;
        self.status = "Concept mass created".into();
        Ok(id)
    }
    pub fn click_concept_mass(&mut self, p: Point, tolerance: f64) {
        if self.zone_polygon {
            if self.polyline_points.len() >= 3 && self.polyline_points[0].distance(p) <= tolerance {
                if let Err(e) = self.finish_concept_mass() {
                    self.status = e;
                }
            } else {
                self.polyline_points.push(p);
            }
        } else if self.anchor.is_some() {
            let spec = ConceptMassSpec {
                deformation: vec![],
                polyhedron: None,
                arcs: vec![],
                hole_arcs: vec![],
                outline: self.zone_preview(p),
                holes: vec![],
                height: self.concept_mass_height,
                bottom_offset: self.concept_mass_bottom_offset,
                exclude_from_gfa: false,
                imported_open_surface: false,
            };
            match self.place_concept_mass(spec) {
                Ok(_) => {
                    self.anchor = None;
                    self.status = "Concept mass created".into();
                }
                Err(e) => self.status = e,
            }
        } else {
            self.anchor = Some(p);
        }
    }
}

#[cfg(test)]
mod footprint_tests {
    use super::*;
    use crate::{
        command::ModelCommand,
        editor::Editor,
        model::{Material, Project},
        reshape::ReshapeCommand,
        slab_geometry::SlabChange as C,
    };
    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
        vec![
            Point::new(x, y),
            Point::new(x + w, y),
            Point::new(x + w, y + h),
            Point::new(x, y + h),
        ]
    }
    fn fixture() -> (Editor, u64) {
        let mut p = Project::default();
        let id = p.add(
            0,
            Material::Plaster,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    deformation: vec![],
                    polyhedron: None,
                    arcs: vec![],
                    hole_arcs: vec![],
                    outline: rectangle(0., 0., 8., 6.),
                    holes: vec![],
                    height: 6.,
                    bottom_offset: 1.25,
                    exclude_from_gfa: false,
                    imported_open_surface: false,
                },
            },
        );
        (Editor::new(p), id)
    }
    fn operation(id: u64, index: usize, change: C, anchor: Point, point: Point) -> ReshapeCommand {
        ReshapeCommand::MassFootprint {
            id,
            index,
            change,
            anchor,
            point,
        }
    }
    #[test]
    fn straight_mass_courtyard_typed_history_prism_and_inner_ring_edits() {
        let (mut e, id) = fixture();
        let before = e.project.clone();
        e.reshape(operation(
            id,
            0,
            C::SubtractPolygon(rectangle(2., 2., 2., 2.)),
            Point::new(0., 0.),
            Point::new(0., 0.),
        ))
        .unwrap();
        let changed = e.project.clone();
        let mass = &changed.elements[0];
        let Shape::ConceptMass { spec } = &mass.shape else {
            panic!()
        };
        assert_eq!(spec.holes.len(), 1);
        assert_eq!(spec.area(), 44.);
        assert_eq!(spec.volume(), 264.);
        assert_eq!(spec.bottom_offset, 1.25);
        assert!(mass.slab_contour.is_none());
        assert_eq!(mass.material, before.elements[0].material);
        assert!(matches!(
            e.undo.last().unwrap().command,
            ModelCommand::UpdateElement { .. }
        ));
        let g = derive(mass, 0.).unwrap();
        assert_eq!(g.plan_paths.len(), 2);
        assert!((g.volume_m3 - 264.).abs() < 1e-8);
        assert_eq!(g.bounds[0].z, 1.25);
        assert_eq!(g.bounds[1].z, 7.25);
        assert!(
            !g.plan_triangles
                .iter()
                .any(|tri| crate::geometry::point_in_polygon(Point::new(3., 3.), tri))
        );
        let outer = spec.outline.len();
        let node = spec.holes[0][0];
        let next = spec.holes[0][1];
        e.reshape(operation(
            id,
            outer,
            C::InsertNode,
            node,
            Point::new((node.x + next.x) * 0.5, (node.y + next.y) * 0.5),
        ))
        .unwrap();
        let Shape::ConceptMass { spec } = &e.project.elements[0].shape else {
            panic!()
        };
        assert_eq!(spec.holes[0].len(), 5);
        e.undo();
        assert_eq!(e.project, changed);
        e.undo();
        assert_eq!(e.project, before);
        e.redo();
        assert_eq!(e.project, changed);
        let encoded = serde_json::to_string(&e.project).unwrap();
        let restored: Project = serde_json::from_str(&encoded).unwrap();
        restored.validate().unwrap();
        assert_eq!(restored, changed);
    }
    #[test]
    fn straight_mass_rejects_split_empty_unsupported_locked_and_invalid_without_history() {
        let (mut e, id) = fixture();
        let before = e.project.clone();
        for change in [
            C::SubtractPolygon(rectangle(3., -1., 2., 8.)),
            C::SubtractPolygon(rectangle(-1., -1., 10., 8.)),
            C::AddPolygon(rectangle(12., 0., 1., 1.)),
            C::SetEdge {
                angle_degrees: 80.,
                surface: None,
                scope: crate::slab_geometry::SlabEdgeScope::All,
            },
        ] {
            assert!(
                e.reshape(operation(
                    id,
                    0,
                    change,
                    Point::new(0., 0.),
                    Point::new(2., 1.)
                ))
                .is_err()
            );
            assert_eq!(e.project, before);
            assert!(e.undo.is_empty());
        }
        assert!(
            e.reshape(operation(
                id,
                100,
                C::MoveNode,
                Point::new(0., 0.),
                Point::new(2., 1.)
            ))
            .is_err()
        );
        assert_eq!(e.project, before);
        e.project.edit_state.locked.insert(id);
        let locked = e.project.clone();
        assert!(
            e.reshape(operation(
                id,
                0,
                C::SubtractPolygon(rectangle(2., 2., 2., 2.)),
                Point::new(0., 0.),
                Point::new(0., 0.)
            ))
            .is_err()
        );
        assert_eq!(e.project, locked);
        assert!(e.undo.is_empty());
    }
}

#[cfg(test)]
mod push_pull_tests {
    use super::*;
    use glam::DVec3 as V;
    #[test]
    fn mass_push_pull_faces_signed_candidates_exact_history_and_persistence() {
        let mut editor = crate::editor::Editor::new(crate::model::Project::default());
        let id = editor
            .place_concept_mass(ConceptMassSpec {
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(8., 0.),
                    Point::new(8., 6.),
                    Point::new(0., 6.),
                ],
                holes: vec![vec![
                    Point::new(2., 2.),
                    Point::new(4., 2.),
                    Point::new(4., 4.),
                    Point::new(2., 4.),
                ]],
                height: 6.,
                bottom_offset: 1.25,
                ..Default::default()
            })
            .unwrap();
        let source = editor.project.elements[0].clone();
        let spec_of = |e: Element| {
            let Shape::ConceptMass { spec } = e.shape else {
                panic!()
            };
            spec
        };
        let top = spec_of(pushed_face(&source, MassFace::Top, V::ZERO, 2.).unwrap());
        assert_eq!((top.height, top.bottom_offset), (8., 1.25));
        let bottom = spec_of(pushed_face(&source, MassFace::Bottom, V::ZERO, -1.).unwrap());
        assert_eq!((bottom.height, bottom.bottom_offset), (5., 2.25));
        let side = pushed_face(&source, MassFace::Side(0), V::new(4., 0., 4.), 1.).unwrap();
        let side_spec = spec_of(side.clone());
        assert!(side_spec.outline.iter().any(|p| p.y == -1.));
        assert_eq!(side_spec.holes, top.holes);
        let hole =
            spec_of(pushed_face(&source, MassFace::Side(4), V::new(3., 2., 4.), 0.25).unwrap());
        assert!(hole.area() > top.area()); // Outward from solid fills part of the courtyard.
        assert!(pushed_face(&source, MassFace::Top, V::ZERO, -6.).is_err());
        assert!(pushed_face(&source, MassFace::Top, V::ZERO, f64::NAN).is_err());
        assert!(pushed_face(&source, MassFace::Side(99), V::ZERO, 1.).is_err());
        assert!(pushed_face(&source, MassFace::Side(0), V::new(4., 0., 3.), -7.).is_err());
        let triangles = face_triangles(&source, 0.).unwrap();
        assert!(triangles.iter().any(|(f, _)| *f == MassFace::Bottom));
        assert!(triangles.iter().any(|(f, _)| *f == MassFace::Side(4)));
        editor.undo.clear();
        editor
            .apply(crate::command::ModelCommand::UpdateElement {
                element: side.clone(),
            })
            .unwrap();
        assert_eq!(editor.undo.len(), 1);
        let saved: crate::model::Project =
            serde_json::from_str(&serde_json::to_string(&editor.project).unwrap()).unwrap();
        assert_eq!(saved.elements[0], side);
        saved.validate().unwrap();
        editor.undo();
        assert_eq!(editor.project.elements[0], source);
        editor.redo();
        assert_eq!(editor.project.elements[0], side);
        editor.project.edit_state.locked.insert(id);
        assert!(
            editor
                .apply(crate::command::ModelCommand::UpdateElement { element: source })
                .is_err()
        );
    }
    #[test]
    fn mass_push_pull_curved_side_preserves_exact_arc_and_other_faces() {
        let mut p = crate::model::Project::default();
        p.add(
            0,
            crate::model::Material::Plaster,
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    outline: vec![
                        Point::new(0., 0.),
                        Point::new(8., 0.),
                        Point::new(8., 6.),
                        Point::new(0., 6.),
                    ],
                    arcs: vec![
                        Some(ArcSegment {
                            radius: 5.,
                            clockwise: false,
                            large_arc: false,
                        }),
                        None,
                        None,
                        None,
                    ],
                    height: 6.,
                    ..Default::default()
                },
            },
        );
        let source = &p.elements[0];
        let next = pushed_face(source, MassFace::Side(0), V::new(4., -2., 3.), 0.25).unwrap();
        let Shape::ConceptMass { spec } = next.shape else {
            panic!()
        };
        assert_eq!(spec.arcs[0].unwrap().radius, 5.25);
        assert_eq!(spec.height, 6.);
        assert!(spec.validate().is_ok());
    }
}

#[cfg(test)]
mod split_face_tests {
    use super::*;
    use crate::{
        editor::Editor, model::Project, reshape::ReshapeCommand, slab_geometry::SlabChange as C,
    };
    use glam::DVec3 as V;
    fn source(curved: bool) -> Element {
        let mut e = Editor::new(Project::default());
        e.place_concept_mass(ConceptMassSpec {
            outline: vec![
                Point::new(0., 0.),
                Point::new(8., 0.),
                Point::new(8., 6.),
                Point::new(0., 6.),
            ],
            arcs: if curved {
                vec![
                    Some(ArcSegment {
                        radius: 5.,
                        clockwise: false,
                        large_arc: false,
                    }),
                    None,
                    None,
                    None,
                ]
            } else {
                vec![]
            },
            holes: vec![vec![
                Point::new(2., 2.),
                Point::new(4., 2.),
                Point::new(4., 4.),
                Point::new(2., 4.),
            ]],
            height: 6.,
            bottom_offset: 1.25,
            ..Default::default()
        })
        .unwrap();
        e.project.elements[0].clone()
    }
    fn spec(e: &Element) -> &ConceptMassSpec {
        let Shape::ConceptMass { spec } = &e.shape else {
            panic!()
        };
        spec
    }
    fn split(e: &Element, index: usize, at: Point, arc: bool) -> Element {
        let mut next = e.clone();
        next.shape = Shape::ConceptMass {
            spec: changed_footprint(
                e,
                index,
                if arc {
                    &C::InsertArcNode
                } else {
                    &C::InsertNode
                },
                at,
                at,
            )
            .unwrap(),
        };
        next
    }
    fn edge_at(e: &Element, a: Point, b: Point) -> usize {
        let points = &spec(e).outline;
        (0..points.len())
            .find(|&i| {
                points[i].distance(a) < 1e-5 && points[(i + 1) % points.len()].distance(b) < 1e-5
            })
            .unwrap()
    }
    #[test]
    fn mass_split_straight_face_returns_repeat_back_and_shared_transaction() {
        let original = source(false);
        let split = split(&original, 0, Point::new(4., 0.), false);
        let anchor = V::new(2., 0., 4.);
        let pushed = pushed_face(&split, MassFace::Side(0), anchor, 1.).unwrap();
        let s = spec(&pushed);
        assert_eq!(s.outline.len(), 6);
        assert_eq!(s.bottom_offset, 1.25);
        assert_eq!(s.holes, spec(&split).holes);
        assert_eq!(s.outline[0], Point::new(0., -1.));
        assert_eq!(s.outline[1], Point::new(4., -1.));
        assert_eq!(s.outline[2], Point::new(4., 0.));
        derive(&pushed, 0.).unwrap();
        let face = edge_at(&pushed, Point::new(0., -1.), Point::new(4., -1.));
        let again = pushed_face(&pushed, MassFace::Side(face), V::new(2., -1., 3.), 0.5).unwrap();
        assert_eq!(spec(&again).outline[1], Point::new(4., -1.5));
        let restored = pushed_face(&again, MassFace::Side(0), V::new(2., -1.5, 3.), -1.5).unwrap();
        assert_eq!(spec(&restored), spec(&split));
        let normal = face_normal(&split, MassFace::Side(0), anchor).unwrap();
        let point = Point::new(anchor.x + normal.x, anchor.y + normal.y);
        let two = changed_footprint(
            &split,
            0,
            &C::OffsetEdge,
            Point::new(anchor.x, anchor.y),
            point,
        )
        .unwrap();
        assert_eq!(&two, spec(&pushed));
        let mut editor = Editor::new(Project::default());
        editor.project.elements.push(split.clone());
        editor.project.next_id = original.id + 1;
        editor
            .reshape(ReshapeCommand::MassFootprint {
                id: split.id,
                index: 0,
                change: C::OffsetEdge,
                anchor: Point::new(anchor.x, anchor.y),
                point,
            })
            .unwrap();
        assert_eq!(editor.project.elements[0], pushed);
        assert_eq!(editor.undo.len(), 1);
        editor.undo();
        assert_eq!(editor.project.elements[0], split);
        editor.redo();
        assert_eq!(editor.project.elements[0], pushed);
        let bytes = serde_json::to_vec(&editor.project).unwrap();
        let saved: Project = serde_json::from_slice(&bytes).unwrap();
        saved.validate().unwrap();
        assert_eq!(saved.elements[0], pushed);
        assert!(pushed_face(&split, MassFace::Side(0), anchor, -10.).is_err());
    }
    #[test]
    fn mass_split_arc_preserves_circles_and_can_return() {
        let e = source(true);
        let split = split(&e, 0, Point::new(4., -2.), true);
        let path = crate::geometry::arc_points(
            spec(&split).outline[0],
            spec(&split).outline[1],
            spec(&split).arcs[0].unwrap(),
        )
        .unwrap();
        let p = path[path.len() / 2];
        let pushed = pushed_face(&split, MassFace::Side(0), V::new(p.x, p.y, 3.), 0.5).unwrap();
        assert_eq!(spec(&pushed).outline.len(), 6);
        let a = spec(&pushed).arcs[0].unwrap();
        assert!((a.radius - 5.5).abs() < 1e-7);
        assert_eq!(spec(&pushed).arcs[2], spec(&split).arcs[1]);
        let (c, _) = crate::geometry::arc_center_sweep(
            spec(&pushed).outline[0],
            spec(&pushed).outline[1],
            a,
        )
        .unwrap();
        assert!(c.distance(Point::new(4., 3.)) < 1e-7);
        derive(&pushed, 0.).unwrap();
        let path =
            crate::geometry::arc_points(spec(&pushed).outline[0], spec(&pushed).outline[1], a)
                .unwrap();
        let p = path[path.len() / 2];
        let back = pushed_face(&pushed, MassFace::Side(0), V::new(p.x, p.y, 3.), -0.5).unwrap();
        assert_eq!(spec(&back).outline.len(), 5);
        for (a, b) in spec(&back).outline.iter().zip(&spec(&split).outline) {
            assert!(a.distance(*b) < 1e-6);
        }
    }
    #[test]
    fn mass_inserted_slanted_edge_and_split_hole_follow_outward_normal() {
        let e = source(false);
        let slanted = split(&e, 0, Point::new(4., -2.), false);
        let anchor = V::new(2., -1., 3.);
        let n = face_normal(&slanted, MassFace::Side(0), anchor).unwrap();
        assert!((n.dot(V::new(4., -2., 0.))).abs() < 1e-7);
        let result = pushed_face(&slanted, MassFace::Side(0), anchor, 0.75).unwrap();
        let a = spec(&result).outline[0];
        assert!(((a.x - anchor.x) * n.x + (a.y - anchor.y) * n.y - 0.75).abs() < 1e-6);
        let h = split(&e, 4, Point::new(3., 2.), false);
        let pushed = pushed_face(&h, MassFace::Side(4), V::new(2.5, 2., 3.), 0.25).unwrap();
        assert!(spec(&pushed).area() > spec(&h).area());
        assert_eq!(spec(&pushed).outline, spec(&h).outline);
        derive(&pushed, 0.).unwrap();
    }
    #[test]
    fn mass_middle_split_face_two_returns_and_reverse_winding() {
        let e = source(false);
        let first = split(&e, 0, Point::new(2., 0.), false);
        let split = split(&first, 1, Point::new(6., 0.), false);
        for distance in [0.75, -0.75] {
            let changed =
                pushed_face(&split, MassFace::Side(1), V::new(4., 0., 3.), distance).unwrap();
            assert_eq!(spec(&changed).outline.len(), 8);
            let index = edge_at(
                &changed,
                Point::new(2., -distance),
                Point::new(6., -distance),
            );
            let restored = pushed_face(
                &changed,
                MassFace::Side(index),
                V::new(4., -distance, 3.),
                -distance,
            )
            .unwrap();
            assert_eq!(spec(&restored), spec(&split));
            derive(&changed, 0.).unwrap();
            let mut reverse = split.clone();
            let Shape::ConceptMass { spec: r } = &mut reverse.shape else {
                panic!()
            };
            r.outline.reverse();
            let reversed =
                pushed_face(&reverse, MassFace::Side(3), V::new(4., 0., 3.), distance).unwrap();
            assert!((spec(&reversed).area() - spec(&changed).area()).abs() < 1e-6);
            assert!(
                spec(&reversed)
                    .outline
                    .iter()
                    .any(|p| p.distance(Point::new(2., -distance)) < 1e-6)
            );
            derive(&reversed, 0.).unwrap();
        }
    }
    #[test]
    fn mass_shallow_inserted_face_offsets_locally_without_long_mitre() {
        let split = split(&source(false), 0, Point::new(4., 0.02), false);
        let a = V::new(2., 0.01, 3.);
        let pushed = pushed_face(&split, MassFace::Side(0), a, 1.).unwrap();
        assert_eq!(spec(&pushed).outline.len(), 6);
        assert!(
            spec(&pushed)
                .outline
                .iter()
                .all(|p| p.x >= -1e-6 && p.x <= 8.000001)
        );
        assert!(
            spec(&pushed)
                .outline
                .iter()
                .any(|p| p.distance(Point::new(4., 0.02)) < 1e-6)
        );
        let n = face_normal(&split, MassFace::Side(0), a).unwrap();
        for p in &spec(&pushed).outline[..2] {
            assert!(((p.x - a.x) * n.x + (p.y - a.y) * n.y - 1.).abs() < 1e-6);
        }
        derive(&pushed, 0.).unwrap();
        let back = pushed_face(&pushed, MassFace::Side(0), a + n, -1.).unwrap();
        assert_eq!(spec(&back).outline.len(), 5);
        for (a, b) in spec(&back).outline.iter().zip(&spec(&split).outline) {
            assert!(a.distance(*b) < 1e-6);
        }
    }
}
