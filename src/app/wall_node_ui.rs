use super::*;
use crate::editing::EditCommand;
use crate::model::WallContour;
use crate::reshape::{self, ReshapeCommand};

// Native AC29 observation and the shared mesh adapter cover the top reference plane.
pub(super) const SLAB_CUSTOM_EDGE_ANGLE_VERIFIED: bool = true;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WallPetCommand {
    MassEdgeHorizontal,
    MassEdgeVertical,
    InsertNode,
    Curve,
    Tangent,
    OuterSide,
    TrapezoidNode,
    Drag,
    Rotate,
    Mirror,
    Elevate,
    Multiply,
    MoveNode,
    OffsetPolyline,
    Chamfer,
    Fillet,
    OffsetEdge,
    OffsetAll,
    AddPolygon,
    SubtractPolygon,
    CustomEdge,
    InsertArcNode,
}
impl WallPetCommand {
    pub(super) const ALL: [Self; 10] = [
        Self::InsertNode,
        Self::Curve,
        Self::Tangent,
        Self::OuterSide,
        Self::TrapezoidNode,
        Self::Drag,
        Self::Rotate,
        Self::Mirror,
        Self::Elevate,
        Self::Multiply,
    ];
    const POLYLINE_EDGE: [Self; 8] = [
        Self::InsertNode,
        Self::Curve,
        Self::Tangent,
        Self::OffsetPolyline,
        Self::Drag,
        Self::Rotate,
        Self::Mirror,
        Self::Multiply,
    ];
    const POLYLINE_NODE: [Self; 10] = [
        Self::MoveNode,
        Self::Chamfer,
        Self::Fillet,
        Self::Curve,
        Self::Tangent,
        Self::OffsetPolyline,
        Self::Drag,
        Self::Rotate,
        Self::Mirror,
        Self::Multiply,
    ];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::MassEdgeHorizontal => "Move edge horizontally",
            Self::MassEdgeVertical => "Move edge vertically",
            Self::InsertNode => "Insert node",
            Self::Curve => "Curve edge",
            Self::Tangent => "Edit segment using tangent",
            Self::OuterSide => "Change outer side of trapezoid wall",
            Self::TrapezoidNode => "Insert new point in trapezoid wall",
            Self::Drag => "Drag",
            Self::Rotate => "Rotate",
            Self::Mirror => "Mirror",
            Self::Elevate => "Elevate",
            Self::Multiply => "Multiply…",
            Self::MoveNode => "Move node",
            Self::OffsetPolyline => "Offset Polyline",
            Self::Chamfer => "Chamfer…",
            Self::Fillet => "Fillet…",
            Self::OffsetEdge => "Offset edge",
            Self::OffsetAll => "Offset all edges",
            Self::AddPolygon => "Add to polygon",
            Self::SubtractPolygon => "Subtract from polygon",
            Self::CustomEdge => "Custom slab edge…",
            Self::InsertArcNode => "Insert node on arc",
        }
    }
}
pub(super) struct WallInsert {
    id: u64,
    /// UI input owner, separate from the shared model and the edit's Z plane.
    model_canvas: Option<bool>,
    ids: Vec<u64>,
    junction: Option<Vec<u64>>,
    endpoint: Option<usize>,
    polyline: Option<(Option<usize>, Option<usize>)>,
    slab_edge: Option<usize>,
    slab_node: Option<usize>,
    slab_arc: bool,
    mass: bool,
    zone: bool,
    object: bool,
    copy_drag: bool,
    object_preview: crate::gsm::edit_preview::ObjectEditPreview,
    mass_deformed: bool,
    mass_node: Option<bool>,
    mass_text: Option<[String; 2]>,
    mass_input_valid: bool,
    mass_face_distance: f64,
    mass_edge: Option<crate::concept_mass::MassEdge>,
    mass_merge_target: Option<[glam::DVec3; 2]>,
    polygon_ready: bool,
    edge_angle: f64,
    edge_surface: Option<Material>,
    edge_scope: crate::slab_geometry::SlabEdgeScope,
    revision: u64,
    pub(super) anchor: Point,
    split: f64,
    point: Point,
    elevation: Option<f64>,
    point_z: Option<f64>,
    palette_at: Pos2,
    numeric: bool,
    pub(super) confirm: bool,
    pub(super) canvas_drag: bool,
    tracker_at: Option<Pos2>,
    tracker_rect: Option<Rect>,
    tracker_focused: bool,
    pub(super) command: WallPetCommand,
    stages: Vec<Point>,
    copies: usize,
    height: f64,
    corner: f64,
}
/// Pet Palette Shift lock: keep the dragged point on the axis (relative to the
/// grabbed anchor) that the pointer has moved furthest along. Shared by the 3D
/// node/edge drag; the 2D path routes through the guide-aware `target`.
pub(super) fn axis_lock(anchor: Point, p: Point, shift: bool) -> Point {
    if !shift {
        return p;
    }
    if (p.x - anchor.x).abs() >= (p.y - anchor.y).abs() {
        Point::new(p.x, anchor.y)
    } else {
        Point::new(anchor.x, p.y)
    }
}

impl WallInsert {
    pub(super) fn set_model_plane(&mut self, z: f64, dragging: bool) {
        self.model_canvas = Some(true);
        self.elevation = Some(z);
        self.point_z = Some(z);
        self.canvas_drag = dragging;
    }
    pub(super) fn choose_mass_edge(&mut self, command: WallPetCommand) {
        self.switch(command);
        self.point = self.anchor;
        self.height = 0.;
    }
    pub(super) fn set_mass_local_node(&mut self, upper: bool, point: Point, deformed: bool) {
        self.mass_node = Some(upper);
        self.anchor = point;
        self.point = point;
        self.mass_deformed = deformed;
    }
    pub(super) fn set_mass_deformed(&mut self, deformed: bool) {
        self.mass_deformed = deformed;
    }
    fn command_enabled(&self, command: WallPetCommand) -> bool {
        if self.object {
            return matches!(
                command,
                WallPetCommand::Drag
                    | WallPetCommand::Rotate
                    | WallPetCommand::Elevate
                    | WallPetCommand::Multiply
            );
        }
        if !self.mass {
            return true;
        }
        if self
            .mass_edge
            .is_some_and(|e| e.kind == crate::concept_mass::EdgeKind::Vertical)
        {
            return matches!(
                command,
                WallPetCommand::MassEdgeHorizontal
                    | WallPetCommand::MassEdgeVertical
                    | WallPetCommand::Drag
                    | WallPetCommand::Rotate
                    | WallPetCommand::Mirror
                    | WallPetCommand::Elevate
                    | WallPetCommand::Multiply
            );
        }
        if !self.mass_deformed {
            return true;
        }
        matches!(
            command,
            WallPetCommand::MassEdgeHorizontal
                | WallPetCommand::MassEdgeVertical
                | WallPetCommand::InsertNode
                | WallPetCommand::InsertArcNode
                | WallPetCommand::MoveNode
                | WallPetCommand::OffsetEdge
                | WallPetCommand::Drag
                | WallPetCommand::Rotate
                | WallPetCommand::Mirror
                | WallPetCommand::Elevate
                | WallPetCommand::Multiply
        )
    }
    pub(super) fn set_mass_edge(&mut self, edge: crate::concept_mass::MassEdge, point: Point) {
        self.mass_edge = Some(edge);
        self.anchor = point;
        self.point = point;
    }
    pub(super) fn cycle(&mut self, backwards: bool) {
        let commands: Vec<_> = self
            .commands()
            .into_iter()
            .filter(|c| self.command_enabled(*c))
            .collect();
        let i = commands.iter().position(|c| *c == self.command).unwrap();
        self.switch(
            commands[(i + if backwards { commands.len() - 1 } else { 1 }) % commands.len()],
        );
    }
    fn commands(&self) -> Vec<WallPetCommand> {
        let mut commands: Vec<_> = self
            .base_commands()
            .iter()
            .copied()
            .filter(|c| !self.mass || *c != WallPetCommand::CustomEdge)
            .collect();
        if self.mass_edge.is_some() && self.model_canvas == Some(true) {
            commands.splice(
                0..0,
                [
                    WallPetCommand::MassEdgeHorizontal,
                    WallPetCommand::MassEdgeVertical,
                ],
            );
        }
        commands
    }
    fn base_commands(&self) -> &'static [WallPetCommand] {
        if self.object {
            return &OBJECT_COMMANDS;
        }
        // A Zone is a straight-line authored space: node/edge drag, insert,
        // offset and boolean add/subtract only. No arcs, no array/mirror tools.
        if self.zone {
            return &[
                WallPetCommand::MoveNode,
                WallPetCommand::InsertNode,
                WallPetCommand::OffsetEdge,
                WallPetCommand::OffsetAll,
                WallPetCommand::AddPolygon,
                WallPetCommand::SubtractPolygon,
                WallPetCommand::Drag,
            ];
        }
        if self.slab_edge.is_some() {
            if self.slab_node.is_some() {
                return &[
                    WallPetCommand::MoveNode,
                    WallPetCommand::Fillet,
                    WallPetCommand::Chamfer,
                    WallPetCommand::OffsetAll,
                    WallPetCommand::AddPolygon,
                    WallPetCommand::SubtractPolygon,
                    WallPetCommand::Drag,
                    WallPetCommand::Rotate,
                    WallPetCommand::Mirror,
                    WallPetCommand::Elevate,
                    WallPetCommand::Multiply,
                ];
            }
            if self.slab_arc {
                return &[
                    WallPetCommand::InsertNode,
                    WallPetCommand::Curve,
                    WallPetCommand::Tangent,
                    WallPetCommand::InsertArcNode,
                    WallPetCommand::OffsetEdge,
                    WallPetCommand::OffsetAll,
                    WallPetCommand::AddPolygon,
                    WallPetCommand::SubtractPolygon,
                    WallPetCommand::CustomEdge,
                    WallPetCommand::Drag,
                    WallPetCommand::Rotate,
                    WallPetCommand::Mirror,
                    WallPetCommand::Elevate,
                    WallPetCommand::Multiply,
                ];
            }
            return &[
                WallPetCommand::InsertNode,
                WallPetCommand::Curve,
                WallPetCommand::Tangent,
                WallPetCommand::OffsetEdge,
                WallPetCommand::OffsetAll,
                WallPetCommand::AddPolygon,
                WallPetCommand::SubtractPolygon,
                WallPetCommand::CustomEdge,
                WallPetCommand::Drag,
                WallPetCommand::Rotate,
                WallPetCommand::Mirror,
                WallPetCommand::Elevate,
                WallPetCommand::Multiply,
            ];
        }
        match self.polyline {
            Some((Some(_), _)) => &WallPetCommand::POLYLINE_NODE,
            Some(_) => &WallPetCommand::POLYLINE_EDGE,
            None => &WallPetCommand::ALL,
        }
    }
    fn local_mass_input(&self) -> bool {
        matches!(
            self.command,
            WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical
        ) || (self.mass_deformed && self.command == WallPetCommand::OffsetEdge)
    }
    fn switch(&mut self, command: WallPetCommand) {
        self.command = command;
        self.stages.clear();
        self.polygon_ready = false;
        self.numeric = false;
        self.tracker_focused = false;
        self.confirm = false;
        self.mass_text = None;
        self.mass_input_valid = true;
        self.mass_face_distance = 0.;
        self.mass_merge_target = None;
    }
    fn needs_point(&self) -> bool {
        match self.command {
            WallPetCommand::OuterSide | WallPetCommand::Mirror => self.stages.is_empty(),
            WallPetCommand::Rotate => self.stages.len() < 2,
            _ => false,
        }
    }
    fn label(&self) -> &'static str {
        if self.object && self.command == WallPetCommand::Drag && self.copy_drag {
            return "Drag a Copy";
        }
        if (self.junction.is_some() || self.endpoint.is_some())
            && self.command == WallPetCommand::InsertNode
        {
            "Move node"
        } else {
            self.command.label()
        }
    }
    fn whole_selection_operation(&self) -> Result<Option<ReshapeCommand>, String> {
        let delta = Point::new(self.point.x - self.anchor.x, self.point.y - self.anchor.y);
        let transform = |offset, origin, angle, mirror, copies| ReshapeCommand::SelectionEdit {
            ids: self.ids.clone(),
            command: EditCommand::Transform {
                offset,
                origin,
                angle,
                scale: 1.,
                mirror,
                copies,
            },
        };
        Ok(Some(match self.command {
            WallPetCommand::Drag => {
                transform(delta, self.anchor, 0., false, usize::from(self.copy_drag))
            }
            WallPetCommand::Multiply => transform(delta, self.anchor, 0., false, self.copies),
            WallPetCommand::Rotate => {
                let origin = self.stages[0];
                let reference = self.stages[1];
                if origin.distance(reference) < 0.001 || origin.distance(self.point) < 0.001 {
                    return Err("Rotation radius must be positive".into());
                }
                let angle = ((self.point.y - origin.y).atan2(self.point.x - origin.x)
                    - (reference.y - origin.y).atan2(reference.x - origin.x))
                .to_degrees();
                transform(Point::new(0., 0.), origin, angle, false, 0)
            }
            WallPetCommand::Mirror => {
                let origin = self.stages[0];
                if origin.distance(self.point) < 0.001 {
                    return Err("Mirror axis must have length".into());
                }
                let angle = (self.point.y - origin.y)
                    .atan2(self.point.x - origin.x)
                    .to_degrees();
                transform(Point::new(0., 0.), origin, 2. * angle - 180., true, 0)
            }
            WallPetCommand::Elevate => ReshapeCommand::SelectionEdit {
                ids: self.ids.clone(),
                command: EditCommand::Elevate(self.height),
            },
            _ => return Ok(None),
        }))
    }
    fn operation(&self, project: &Project) -> Result<Option<ReshapeCommand>, String> {
        if !self.mass_input_valid && self.local_mass_input() {
            return Err("Invalid edit parameters".into());
        }
        if let Some(edge) = self.mass_edge
            && matches!(
                self.command,
                WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical
            )
        {
            return Ok(Some(ReshapeCommand::MassEdgeMove {
                id: self.id,
                edge,
                delta: if self.command == WallPetCommand::MassEdgeVertical {
                    glam::DVec3::Z * self.height
                } else {
                    glam::DVec3::new(
                        self.point.x - self.anchor.x,
                        self.point.y - self.anchor.y,
                        0.,
                    )
                },
            }));
        }
        if !self.command_enabled(self.command) {
            return Err("This contour operation cannot preserve the local edge edits".into());
        }
        if self.mass_deformed {
            if self.command == WallPetCommand::OffsetEdge {
                return Ok(Some(ReshapeCommand::MassFacePush {
                    id: self.id,
                    face: crate::concept_mass::MassFace::Side(
                        self.slab_edge.ok_or("Invalid concept mass edge")?,
                    ),
                    anchor: glam::DVec3::new(
                        self.anchor.x,
                        self.anchor.y,
                        self.elevation.unwrap_or(0.),
                    ),
                    distance: self.mass_face_distance,
                }));
            }
            if let Some(edge) = self.mass_edge
                && matches!(
                    self.command,
                    WallPetCommand::InsertNode | WallPetCommand::InsertArcNode
                )
            {
                return Ok(Some(ReshapeCommand::MassEdgeInsert {
                    id: self.id,
                    edge,
                    point: glam::DVec3::new(
                        self.point.x,
                        self.point.y,
                        self.point_z.or(self.elevation).unwrap_or(0.),
                    ),
                }));
            }
            if let Some(upper) = self.mass_node
                && self.command == WallPetCommand::MoveNode
                && let Some(index) = self.slab_node
            {
                return Ok(Some(ReshapeCommand::MassVertexMove {
                    id: self.id,
                    index,
                    upper,
                    delta: glam::DVec3::new(
                        self.point.x - self.anchor.x,
                        self.point.y - self.anchor.y,
                        0.,
                    ),
                }));
            }
        }
        if self.command == WallPetCommand::InsertNode
            && let Some(ids) = &self.junction
        {
            return Ok(Some(ReshapeCommand::MoveWallJunction {
                ids: ids.clone(),
                origin: self.anchor,
                point: self.point,
            }));
        }
        if self.needs_point() {
            return Ok(None);
        }
        if let Some(index) = self.slab_edge {
            use crate::slab_geometry::SlabChange as C;
            let mut polygon = self.stages.clone();
            if !self.polygon_ready
                && polygon
                    .last()
                    .is_none_or(|p| p.distance(self.point) > 0.001)
            {
                polygon.push(self.point);
            }
            let change = match self.command {
                WallPetCommand::InsertNode => Some(C::InsertNode),
                WallPetCommand::InsertArcNode => Some(C::InsertArcNode),
                WallPetCommand::MoveNode => Some(C::MoveNode),
                WallPetCommand::Curve => Some(C::Curve),
                WallPetCommand::Tangent => Some(C::Tangent),
                WallPetCommand::OffsetEdge => Some(C::OffsetEdge),
                WallPetCommand::OffsetAll => Some(C::OffsetAll),
                WallPetCommand::AddPolygon if polygon.len() >= 3 => Some(C::AddPolygon(polygon)),
                WallPetCommand::SubtractPolygon if polygon.len() >= 3 => {
                    Some(C::SubtractPolygon(polygon))
                }
                WallPetCommand::AddPolygon | WallPetCommand::SubtractPolygon => return Ok(None),
                WallPetCommand::CustomEdge => Some(C::SetEdge {
                    angle_degrees: self.edge_angle,
                    surface: self.edge_surface,
                    scope: self.edge_scope,
                }),
                WallPetCommand::Elevate => Some(C::Elevate(self.height)),
                WallPetCommand::Fillet => Some(C::Fillet(self.corner)),
                WallPetCommand::Chamfer => Some(C::Chamfer(self.corner)),
                _ => None,
            };
            if let Some(change) = change {
                let index = self.slab_node.unwrap_or(index);
                return Ok(Some(if self.mass {
                    ReshapeCommand::MassFootprint {
                        id: self.id,
                        index,
                        change,
                        anchor: self.anchor,
                        point: self.point,
                    }
                } else if self.zone {
                    ReshapeCommand::ZoneEdit {
                        id: self.id,
                        index,
                        change,
                        anchor: self.anchor,
                        point: self.point,
                    }
                } else {
                    ReshapeCommand::SlabEdit {
                        id: self.id,
                        index,
                        change,
                        anchor: self.anchor,
                        point: self.point,
                    }
                }));
            }
        }
        if let Some((node, edge)) = self.polyline {
            use crate::polyline_edit::PolylineChange as C;
            let change = match self.command {
                WallPetCommand::MoveNode => Some(C::MoveNode),
                WallPetCommand::InsertNode => Some(C::InsertNode),
                WallPetCommand::Curve => Some(C::CurveEdge),
                WallPetCommand::Tangent => Some(C::Tangent),
                WallPetCommand::OffsetPolyline => Some(C::OffsetPolyline),
                WallPetCommand::Chamfer => Some(C::Chamfer(self.corner)),
                WallPetCommand::Fillet => Some(C::Fillet(self.corner)),
                _ => None,
            };
            if let Some(change) = change {
                return Ok(Some(ReshapeCommand::Polyline {
                    id: self.id,
                    node,
                    edge,
                    change,
                    anchor: self.anchor,
                    point: self.point,
                }));
            }
        }
        if let Some(operation) = self.whole_selection_operation()? {
            return Ok(Some(operation));
        }
        let wall = project
            .elements
            .iter()
            .find(|e| e.id == self.id)
            .ok_or("Element not found")?;
        let (a, b) = if let Some((points, _)) = crate::drafting::path_parts(&wall.shape) {
            (points[0], *points.last().unwrap())
        } else if let Some(edge) = self.slab_edge {
            let mut remaining = edge;
            let rings = crate::slab_geometry::rings(wall);
            let ring = rings
                .iter()
                .find(|ring| {
                    if remaining < ring.points.len() {
                        true
                    } else {
                        remaining -= ring.points.len();
                        false
                    }
                })
                .ok_or("Invalid edit parameters")?;
            (
                ring.points[remaining],
                ring.points[(remaining + 1) % ring.points.len()],
            )
        } else {
            geometry::wall_reference_line(wall).ok_or("Select a wall")?
        };
        Ok(Some(match self.command {
            WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical => {
                return Err("Invalid edit parameters".into());
            }
            WallPetCommand::InsertNode => ReshapeCommand::InsertWallNode {
                id: self.id,
                point: self.point,
                split: self.split,
            },
            WallPetCommand::TrapezoidNode => ReshapeCommand::WallTrapezoidNode {
                id: self.id,
                point: self.point,
            },
            WallPetCommand::Curve => ReshapeCommand::WallContour {
                id: self.id,
                contour: geometry::arc_segment_through(a, b, self.point)
                    .map(|arc| WallContour::Arc { arc }),
            },
            WallPetCommand::Tangent => ReshapeCommand::WallContour {
                id: self.id,
                contour: crate::polyline_edit::tangent_arc(a, b, self.point, self.split > 0.5)?
                    .map(|arc| WallContour::Arc { arc }),
            },
            WallPetCommand::OuterSide => {
                if matches!(wall.wall_contour, Some(WallContour::Arc { .. })) {
                    return Err("Trapezoid editing requires a straight reference line".into());
                }
                let n = Point::new(-(b.y - a.y), b.x - a.x);
                let c = self.stages[0];
                let d = self.point;
                let intersection = |v: Point| -> Result<Point, String> {
                    let t = reshape::intersect(v, Point::new(v.x + n.x, v.y + n.y), c, d)
                        .ok_or("Outer side must cross both wall ends")?
                        .0;
                    Ok(Point::new(v.x + n.x * t, v.y + n.y * t))
                };
                let positive = match wall.wall_contour {
                    Some(WallContour::Trapezoid { outer_positive, .. }) => outer_positive,
                    _ => true,
                };
                ReshapeCommand::WallContour {
                    id: self.id,
                    contour: Some(WallContour::Trapezoid {
                        outer_start: intersection(a)?,
                        outer_end: intersection(b)?,
                        outer_nodes: vec![],
                        outer_positive: positive,
                    }),
                }
            }
            WallPetCommand::Drag
            | WallPetCommand::Multiply
            | WallPetCommand::Rotate
            | WallPetCommand::Mirror
            | WallPetCommand::Elevate => return Err("Invalid edit parameters".into()),
            WallPetCommand::MoveNode
            | WallPetCommand::OffsetPolyline
            | WallPetCommand::Chamfer
            | WallPetCommand::Fillet
            | WallPetCommand::OffsetEdge
            | WallPetCommand::OffsetAll
            | WallPetCommand::AddPolygon
            | WallPetCommand::SubtractPolygon
            | WallPetCommand::CustomEdge => return Err("Invalid edit parameters".into()),
            WallPetCommand::InsertArcNode => return Err("Invalid edit parameters".into()),
        }))
    }
}
impl AtelierApp {
    pub(super) fn start_polyline_pet(
        &mut self,
        id: u64,
        node: Option<usize>,
        edge: Option<usize>,
        at: Pos2,
        point: Point,
        dragging: bool,
    ) {
        // Resolve the physical upper/lower boundary before adapting the shared session.
        let local = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == id)
            .and_then(|e| {
                let Shape::ConceptMass { spec } = &e.shape else {
                    return None;
                };
                if !spec.is_locally_edited() {
                    return None;
                }
                crate::concept_mass::deformation::plan_anchor(spec, node, edge, point).map(
                    |(n, edge, upper, p)| {
                        (
                            n,
                            edge,
                            upper,
                            p,
                            self.host.document.editor.project.elevation(e.story),
                        )
                    },
                )
            });
        let node = local.map_or(node, |v| v.0);
        let edge = local.map_or(edge, |v| v.1.map(|e| e.index));
        // Reuse the wall session, with only the object-specific geometry context changed.
        let point = node
            .and_then(|i| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| {
                        if let Some((points, _)) = crate::drafting::path_parts(&e.shape) {
                            points.get(i).copied()
                        } else if matches!(
                            e.shape,
                            Shape::Slab { .. } | Shape::ConceptMass { .. } | Shape::Zone { .. }
                        ) {
                            crate::slab_geometry::rings(e)
                                .iter()
                                .flat_map(|r| r.points.iter())
                                .nth(i)
                                .copied()
                        } else {
                            None
                        }
                    })
            })
            .unwrap_or(point);
        let point = if node.is_none() {
            edge.and_then(|index| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| crate::concept_mass::straight_edge_projection(e, index, point))
            })
            .unwrap_or(point)
        } else {
            point
        };
        let point = local.map_or(point, |v| Point::new(v.3.x, v.3.y));
        let slab = self.host.document.editor.project.elements.iter().any(|e| {
            e.id == id
                && matches!(
                    e.shape,
                    Shape::Slab { .. } | Shape::ConceptMass { .. } | Shape::Zone { .. }
                )
        });
        if slab && dragging && node.is_none() {
            self.start_direct_pointer_drag(point);
            return;
        }
        self.open_wall_edit(id, None, at);
        self.start_wall_pet(WallPetCommand::Drag);

        self.wall_edit = None;
        let slab = self.host.document.editor.project.elements.iter().any(|e| {
            e.id == id
                && matches!(
                    e.shape,
                    Shape::Slab { .. } | Shape::ConceptMass { .. } | Shape::Zone { .. }
                )
        });
        if let Some(edit) = &mut self.wall_insert {
            edit.mass = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| e.id == id && matches!(e.shape, Shape::ConceptMass { .. }));
            edit.zone = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .any(|e| e.id == id && matches!(e.shape, Shape::Zone { .. }));
            if slab {
                edit.slab_edge = edge.or(node);
                edit.slab_node = node;
                if let Some(element) = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == id)
                {
                    let contour = crate::slab_geometry::contour(element);
                    edit.elevation = Some(
                        self.host.document.editor.project.elevation(element.story)
                            + contour.elevation,
                    );
                    let mut remaining = edge.or(node).unwrap_or(0);
                    for ring in crate::slab_geometry::rings(element) {
                        if remaining < ring.points.len() {
                            edit.slab_arc = ring.arcs.get(remaining).is_some_and(Option::is_some);
                            if let Some(settings) = ring.edge_settings.get(remaining) {
                                edit.edge_angle = settings.angle_degrees;
                                edit.edge_surface = settings.surface;
                            }
                            break;
                        }
                        remaining -= ring.points.len();
                    }
                }
            } else {
                edit.polyline = Some((node, edge));
            }
            edit.anchor = point;
            edit.point = point;
            edit.canvas_drag = dragging;
            edit.switch(if node.is_some() {
                WallPetCommand::MoveNode
            } else {
                WallPetCommand::InsertNode
            });
            if let Some((node, edge, upper, p, base)) = local {
                edit.mass_deformed = true;
                edit.mass_node = node.map(|_| upper);
                edit.mass_edge = edge;
                edit.elevation = Some(p.z + base);
                edit.point_z = edit.elevation;
                edit.model_canvas = Some(false);
            }
            self.host.document.editor.status = edit.label().into();
        }
    }

    pub(super) fn set_wall_edit_hit(&mut self, point: Point, elevation: Option<f64>) {
        if let Some(edit) = self.wall_edit.as_mut() {
            if let Some(wall) = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == edit.element_id)
            {
                let (station, _) = crate::wall_geometry::project_station(wall, point);
                if let Some((point, _)) = crate::wall_geometry::point_tangent_at(wall, station) {
                    edit.insert_anchor = point;
                }
            }
            edit.elevation = elevation;
        }
    }
    pub(super) fn start_wall_insert(&mut self) {
        self.start_wall_pet(WallPetCommand::InsertNode);
    }
    pub(super) fn start_wall_pet(&mut self, command: WallPetCommand) {
        let Some(edit) = self.wall_edit.take() else {
            return;
        };
        let Some(wall) = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .find(|e| e.id == edit.element_id)
        else {
            return;
        };
        let anchor = edit
            .node
            .and_then(|node| {
                geometry::wall_reference_line(wall).map(|(a, b)| if node == 0 { a } else { b })
            })
            .unwrap_or(edit.insert_anchor);
        let split = if matches!(wall.shape, Shape::Wall { .. }) {
            crate::wall_geometry::project_station(wall, edit.insert_anchor).0
                / crate::wall_geometry::reference_length(wall)
        } else {
            0.5
        };
        self.wall_insert = Some(WallInsert {
            id: edit.element_id,
            model_canvas: edit.model_canvas,
            ids: self.host.document.editor.selection_ids(),
            junction: None,
            endpoint: edit.node,
            polyline: None,
            slab_edge: None,
            slab_node: None,
            slab_arc: false,
            mass: false,
            zone: false,
            object: false,
            copy_drag: false,
            object_preview: Default::default(),
            mass_deformed: false,
            mass_node: None,
            mass_text: None,
            mass_input_valid: true,
            mass_face_distance: 0.,
            mass_edge: None,
            mass_merge_target: None,
            polygon_ready: false,
            edge_angle: 90.,
            edge_surface: None,
            edge_scope: crate::slab_geometry::SlabEdgeScope::Clicked,
            revision: self.host.document.editor.revision,
            anchor,
            split,
            point: anchor,
            elevation: edit.elevation,
            point_z: edit.elevation,
            palette_at: edit.palette_at,
            numeric: false,
            confirm: false,
            canvas_drag: false,
            tracker_at: None,
            tracker_rect: None,
            tracker_focused: false,
            command,
            stages: vec![],
            copies: 3,
            height: 0.,
            corner: 0.25,
        });
        self.wall_edit_palette_rect = None;
        self.host.document.editor.status = self.wall_insert.as_ref().unwrap().label().into();
    }
    pub(super) fn start_wall_junction(
        &mut self,
        origin: Point,
        ids: Vec<u64>,
        at: Pos2,
        elevation: Option<f64>,
        dragging: bool,
    ) {
        self.open_wall_edit(ids[0], None, at);
        self.set_wall_edit_hit(origin, elevation);
        self.start_wall_insert();
        if let Some(edit) = &mut self.wall_insert {
            edit.junction = Some(ids);
            edit.anchor = origin;
            edit.point = origin;
            edit.canvas_drag = dragging;
        }
        self.host.document.editor.status = "Move node".into();
    }
    pub(super) fn selected_wall_junction_plan(
        &self,
        point: Point,
        tolerance: f64,
    ) -> Option<(Point, Vec<u64>)> {
        reshape::wall_junctions(
            &self.host.document.editor.project,
            &self.host.document.editor.selection_ids(),
            self.host.document.editor.story,
        )
        .into_iter()
        .filter(|(q, _)| q.distance(point) <= tolerance)
        .min_by(|(a, _), (b, _)| a.distance(point).total_cmp(&b.distance(point)))
    }
    pub(super) fn selected_wall_junction_model(
        &self,
        r: Rect,
        pos: Pos2,
    ) -> Option<(Point, Vec<u64>, f64)> {
        let selected = self.host.document.editor.selection_ids();
        if selected.is_empty() {
            return None;
        }
        let selected_set: std::collections::HashSet<u64> = selected.iter().copied().collect();
        let filter = self.model_view_filter(&selected);
        let visible: Vec<_> = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                selected_set.contains(&e.id)
                    && matches!(e.shape, Shape::Wall { .. })
                    && filter.includes(&self.host.document.editor.project, e)
            })
            .map(|e| e.id)
            .collect();
        if visible.is_empty() {
            return None;
        }
        let mut best: Option<(f64, Point, Vec<u64>, f64)> = None;
        let mut stories: Vec<_> = self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                visible.contains(&e.id)
                    && (self.all_stories || e.story == self.host.document.editor.story)
            })
            .map(|e| e.story)
            .collect();
        stories.sort_unstable();
        stories.dedup();
        for story in stories {
            for (q, ids) in
                reshape::wall_junctions(&self.host.document.editor.project, &visible, story)
            {
                let mut elevations: Vec<_> = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .filter(|e| ids.contains(&e.id))
                    .flat_map(|wall| {
                        crate::wall_solid::vertical_range(&self.host.document.editor.project, wall)
                            .map_or([0., 0.], |(lo, hi)| [lo, hi])
                    })
                    .collect();
                elevations.sort_by(f64::total_cmp);
                elevations.dedup_by(|a, b| (*a - *b).abs() < 0.0001);
                for z in elevations {
                    if !filter.contains_anchor(q, z) {
                        continue;
                    }
                    let sharing: Vec<_> = ids
                        .iter()
                        .copied()
                        .filter(|id| {
                            let wall = self
                                .host
                                .document
                                .editor
                                .project
                                .elements
                                .iter()
                                .find(|e| e.id == *id)
                                .unwrap();
                            crate::wall_solid::vertical_range(
                                &self.host.document.editor.project,
                                wall,
                            )
                            .is_some_and(|(lo, hi)| {
                                (lo - z).abs() < 0.0001 || (hi - z).abs() < 0.0001
                            })
                        })
                        .collect();
                    if sharing.len() < 2 {
                        continue;
                    }
                    if let Some(screen) = self.wall_project_point(r, q, z) {
                        let distance = screen.distance(pos);
                        if distance <= 10.
                            && best
                                .as_ref()
                                .is_none_or(|(d, _, _, _)| f64::from(distance) < *d)
                        {
                            best = Some((distance.into(), q, sharing, z));
                        }
                    }
                }
            }
        }
        best.map(|(_, q, ids, z)| (q, ids, z))
    }
    pub(super) fn wall_project_point(&self, r: Rect, point: Point, elevation: f64) -> Option<Pos2> {
        let clip = self.camera.matrix(r.aspect_ratio().into())
            * glam::DVec4::new(point.x, point.y, elevation, 1.);
        if !clip.is_finite() || clip.w <= 0. {
            return None;
        }
        let ndc = clip.truncate() / clip.w;
        (ndc.z >= 0. && ndc.z <= 1.).then(|| {
            pos2(
                f64::from(r.left()) + (ndc.x + 1.) * f64::from(r.width()) * 0.5,
                f64::from(r.top()) + (1. - ndc.y) * f64::from(r.height()) * 0.5,
            )
        })
    }
    pub(super) fn selected_wall_model_edge(
        &self,
        r: Rect,
        pos: Pos2,
    ) -> Option<(u64, Option<usize>, Point, f64)> {
        let ids = self.host.document.editor.selection_ids();
        if ids.is_empty() {
            return None;
        }
        let selected_set: std::collections::HashSet<u64> = ids.iter().copied().collect();
        let filter = self.model_view_filter(&ids);
        let mut best = None;
        for wall in self
            .host
            .document
            .editor
            .project
            .elements
            .iter()
            .filter(|e| {
                selected_set.contains(&e.id)
                    && matches!(e.shape, Shape::Wall { .. })
                    && filter.includes(&self.host.document.editor.project, e)
                    && self
                        .host
                        .document
                        .editor
                        .project
                        .plan_options
                        .element_visible(e, &self.host.document.editor.project.layers)
            })
        {
            let Shape::Wall { start, end, .. } = wall.shape else {
                continue;
            };
            let Some((lo, hi)) =
                crate::wall_solid::vertical_range(&self.host.document.editor.project, wall)
            else {
                continue;
            };
            let path = crate::wall_geometry::reference_path(wall);
            for z in [lo, hi] {
                let node = if filter.contains_anchor(start, z)
                    && self
                        .wall_project_point(r, start, z)
                        .is_some_and(|a| pos.distance(a) < 9.)
                {
                    Some(0)
                } else if filter.contains_anchor(end, z)
                    && self
                        .wall_project_point(r, end, z)
                        .is_some_and(|b| pos.distance(b) < 9.)
                {
                    Some(1)
                } else {
                    None
                };
                for segment in path
                    .windows(2)
                    .flat_map(|pair| filter.reference_segments(pair[0], pair[1], z))
                {
                    let (Some(a), Some(b)) = (
                        self.wall_project_point(r, segment[0], z),
                        self.wall_project_point(r, segment[1], z),
                    ) else {
                        continue;
                    };
                    let (distance, t) = reshape::distance_segment(
                        Point::new(pos.x.into(), pos.y.into()),
                        Point::new(a.x.into(), a.y.into()),
                        Point::new(b.x.into(), b.y.into()),
                    );
                    if distance > 10. || best.as_ref().is_some_and(|(d, _, _, _, _)| *d <= distance)
                    {
                        continue;
                    }
                    let mut point =
                        Self::screen_to_ground(&self.camera, r, pos, z).unwrap_or(Point::new(
                            segment[0].x + (segment[1].x - segment[0].x) * t,
                            segment[0].y + (segment[1].y - segment[0].y) * t,
                        ));
                    if filter.clip_area().is_some() {
                        // The mouse tolerance can extend outside the clipped edge.
                        // Bind its anchor to the surviving segment, including caps.
                        let dx = segment[1].x - segment[0].x;
                        let dy = segment[1].y - segment[0].y;
                        let length_squared = dx * dx + dy * dy;
                        if length_squared <= 1e-12 {
                            continue;
                        }
                        let u = (((point.x - segment[0].x) * dx + (point.y - segment[0].y) * dy)
                            / length_squared)
                            .clamp(0., 1.);
                        point = Point::new(segment[0].x + dx * u, segment[0].y + dy * u);
                    }
                    if !filter.contains_anchor(point, z) {
                        continue;
                    }
                    best = Some((distance, wall.id, node, point, z));
                }
            }
        }
        best.map(|(_, id, node, point, z)| (id, node, point, z))
    }

    pub(super) fn wall_pet_buttons(
        &self,
        ctx: &Context,
        at: Pos2,
        active: Option<WallPetCommand>,
        junction: bool,
    ) -> (Rect, Option<WallPetCommand>, Option<WallPetCommand>) {
        self.edit_pet_buttons(ctx, at, active, junction, &WallPetCommand::ALL, &[])
    }
    pub(super) fn edit_pet_buttons(
        &self,
        ctx: &Context,
        at: Pos2,
        active: Option<WallPetCommand>,
        junction: bool,
        commands: &[WallPetCommand],
        disabled: &[WallPetCommand],
    ) -> (Rect, Option<WallPetCommand>, Option<WallPetCommand>) {
        let mut chosen = None;
        let mut hovered = None;
        let mut sizing = false;
        let response = Area::new(Id::new("wall_edit_palette"))
            .order(Order::Foreground)
            .fixed_pos(at)
            .show(ctx, |ui| {
                sizing = ui.is_sizing_pass();
                Frame::popup(ui.style()).inner_margin(4.).show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(2., 2.);
                    ui.spacing_mut().interact_size.y = 26.;
                    let slab = commands.iter().any(|c| {
                        matches!(
                            c,
                            WallPetCommand::OffsetEdge
                                | WallPetCommand::OffsetAll
                                | WallPetCommand::CustomEdge
                        )
                    });
                    let rows: Vec<&[WallPetCommand]> = if slab && commands.len() > 5 {
                        vec![
                            &commands[..commands.len() - 5],
                            &commands[commands.len() - 5..],
                        ]
                    } else {
                        commands.chunks(5).collect()
                    };
                    for row in rows {
                        ui.horizontal(|ui| {
                            for command in row {
                                let enabled=!disabled.contains(command);
                                let (rect, response) =
                                    ui.allocate_exact_size(vec2(26., 26.), Sense::click());
                                let label = if junction && *command == WallPetCommand::InsertNode {
                                    "Move node"
                                } else {
                                    command.label()
                                };
                                response.widget_info(|| {
                                    WidgetInfo::labeled(
                                        WidgetType::Button,
                                        enabled,
                                        self.language.translate(label),
                                    )
                                });
                                let response =
                                    response.on_hover_text(self.language.translate(label));
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(Id::new(("wall_pet", *command as u8)), rect)
                                });
                                if *command == WallPetCommand::InsertNode {
                                    ui.ctx().data_mut(|d| {
                                        d.insert_temp(Id::new("wall_insert_button"), rect)
                                    });
                                }
                                if !sizing
                                    && ui
                                        .input(|i| i.pointer.hover_pos())
                                        .is_some_and(|p| rect.contains(p))
                                {
                                    hovered = Some(*command);
                                }
                                if active == Some(*command) || hovered == Some(*command) {
                                    ui.painter().rect_filled(
                                        rect,
                                        3.,
                                        if active == Some(*command) {
                                            Color32::from_gray(24)
                                        } else {
                                            Color32::from_gray(42)
                                        },
                                    );
                                }
                                if active == Some(*command) || hovered == Some(*command) {
                                    ui.painter().rect_stroke(
                                        rect.shrink(0.5),
                                        3.,
                                        Stroke::new(
                                            1.,
                                            Color32::from_gray(if active == Some(*command) {
                                                170
                                            } else {
                                                100
                                            }),
                                        ),
                                        StrokeKind::Inside,
                                    );
                                }
                                paint_pet_icon(
                                    ui.painter(),
                                    rect,
                                    *command,
                                    if enabled {ui.visuals().text_color()}else{ui.visuals().weak_text_color()},
                                );
                                let response=if enabled {response}else {response.on_hover_text(self.language.translate(if commands == OBJECT_COMMANDS {"GSM mirroring is not supported; change verified object parameters instead"} else {"This contour operation cannot preserve the local edge edits"}))};
                                if enabled && response.clicked() {
                                    chosen = Some(*command)
                                }
                            }
                        });
                    }
                });
            });
        (
            if sizing {
                Rect::NOTHING
            } else {
                response.response.rect
            },
            chosen,
            hovered,
        )
    }
    pub(super) fn mass_edge_confirmation_rect(&self) -> Option<Rect> {
        let edit = self.wall_insert.as_ref()?;
        if edit.canvas_drag || !edit.local_mass_input() {
            return None;
        }
        let tracker = edit.tracker_rect?;
        Some(
            self.wall_edit_palette_rect
                .map_or(tracker, |r| r.union(tracker)),
        )
    }
    pub(super) fn mass_edge_preview(&self) -> Option<Project> {
        let edit = self.wall_insert.as_ref()?;
        if !edit.local_mass_input() {
            return None;
        }
        let op = edit.operation(&self.host.document.editor.project).ok()??;
        self.host
            .document
            .editor
            .preview_reshape(&op)
            .ok()
            .map(|r| r.0)
    }
    pub(super) fn wall_insert_canvas(
        &mut self,
        ui: &mut Ui,
        r: Rect,
        response: &Response,
        model: bool,
    ) -> bool {
        if let Some(edit) = self.wall_insert.as_mut() {
            // Both split panes render each frame. Only the initiating pane may
            // consume a press/release/Enter or draw the shared Area IDs. A sole
            // viewport can adopt the session after a view-layout change.
            if self.view == View::Split && edit.model_canvas.is_some_and(|owner| owner != model) {
                return true;
            }
            edit.model_canvas = Some(model);
        }
        let Some(mut edit) = self.wall_insert.take() else {
            return false;
        };
        if edit.revision != self.host.document.editor.revision
            || self.host.document.editor.tool != Tool::Select
        {
            self.wall_edit_palette_rect = None;
            return true;
        }
        edit.copy_drag = edit.object
            && edit.command == WallPetCommand::Drag
            && ui.input(|i| i.modifiers.alt && !i.modifiers.command && !i.modifiers.ctrl);
        let polygon_mode = edit.slab_edge.is_some()
            && matches!(
                edit.command,
                WallPetCommand::AddPolygon | WallPetCommand::SubtractPolygon
            );
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let owned_object_drag = edit.object && edit.canvas_drag;
        let over_palette = !owned_object_drag
            && (egui::Popup::is_any_open(ui.ctx())
                || pointer.is_some_and(|p| {
                    self.wall_edit_palette_rect.is_some_and(|r| r.contains(p))
                        || (!polygon_mode
                            && !edit.canvas_drag
                            && edit.tracker_rect.is_some_and(|r| r.contains(p)))
                }));
        let near_tracker =
            pointer.is_some_and(|p| edit.tracker_rect.is_some_and(|r| r.expand(12.).contains(p)));
        if ui.input(|i| i.pointer.button_pressed(PointerButton::Primary)) {
            edit.canvas_drag = pointer.is_some_and(|p| r.contains(p)) && !over_palette;
        }
        let (palette, clicked, _) = self.edit_pet_buttons(
            ui.ctx(),
            edit.palette_at,
            Some(edit.command),
            edit.junction.is_some() || edit.endpoint.is_some(),
            &edit.commands(),
            &edit
                .commands()
                .into_iter()
                .filter(|c| owned_object_drag || !edit.command_enabled(*c))
                .collect::<Vec<_>>(),
        );
        // Hover is presentation only. An icon's completed left click is the
        // sole pointer transition that activates another editing command.
        let chosen = clicked;
        if chosen == Some(WallPetCommand::InsertArcNode) && edit.slab_arc {
            // This native command inserts at the original hit point immediately.
            // Palette movement must never become the geometric insertion point.
            edit.command = WallPetCommand::InsertArcNode;
            edit.point = edit.anchor;
            edit.point_z = edit.elevation;
            match edit
                .operation(&self.host.document.editor.project)
                .and_then(|op| op.ok_or_else(|| "Invalid edit parameters".into()))
                .and_then(|op| self.host.document.editor.reshape(op))
            {
                Ok(()) => {
                    self.wall_edit_palette_rect = None;
                    self.host.document.editor.status = if edit.mass {
                        "Concept mass edited"
                    } else {
                        "Slab edited"
                    }
                    .into();
                }
                Err(error) => {
                    self.host.document.editor.status = error;
                    self.wall_insert = Some(edit);
                }
            }
            return true;
        }
        if let Some(command) = chosen
            && command != edit.command
        {
            edit.switch(command);
            if matches!(
                command,
                WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical
            ) {
                edit.height = 0.;
                edit.point = edit.anchor;
            }
            self.host.document.editor.status = edit.label().into();
            ui.ctx().request_repaint();
        }
        if edit.command == WallPetCommand::InsertNode
            && let Some(node) = edit.endpoint
        {
            // Returning from any shared command restores the original endpoint
            // state, including its established magnetic reference-line snap.
            self.open_wall_edit(edit.id, Some(node), edit.palette_at - vec2(14., 12.));
            if let Some(endpoint) = &mut self.wall_edit {
                endpoint.model_canvas = edit.model_canvas;
                endpoint.insert_anchor = edit.anchor;
                endpoint.elevation = edit.elevation;
            }
            self.wall_edit_palette_rect = Some(palette);
            return true;
        }
        let mass_normal = if edit.mass && edit.command == WallPetCommand::OffsetEdge {
            edit.slab_edge.and_then(|index| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == edit.id)
                    .and_then(|e| {
                        crate::concept_mass::face_normal(
                            e,
                            crate::concept_mass::MassFace::Side(index),
                            glam::DVec3::new(
                                edit.anchor.x,
                                edit.anchor.y,
                                edit.elevation.unwrap_or(0.),
                            ),
                        )
                        .ok()
                    })
            })
        } else {
            None
        };
        if (response.hovered() || edit.canvas_drag)
            && !over_palette
            && !edit.numeric
            && !edit.tracker_focused
            && let Some(pos) = pointer.filter(|p| r.contains(*p))
        {
            let q = if model {
                Self::screen_to_ground(&self.camera, r, pos, edit.elevation.unwrap_or(0.))
            } else {
                Some(self.world(r, pos))
            };
            let anchor_screen = if model {
                self.wall_project_point(r, edit.anchor, edit.elevation.unwrap_or(0.))
            } else {
                Some(self.screen(r, edit.anchor))
            };
            if edit.local_mass_input() && anchor_screen.is_some_and(|p| p.distance(pos) <= 3.) {
                edit.point = edit.anchor;
                edit.point_z = edit.elevation;
                edit.height = 0.;
                edit.mass_face_distance = 0.;
            } else if edit.command == WallPetCommand::MassEdgeVertical {
                let anchor =
                    glam::DVec3::new(edit.anchor.x, edit.anchor.y, edit.elevation.unwrap_or(0.));
                let origin = self
                    .wall_project_point(r, edit.anchor, anchor.z)
                    .unwrap_or(pos);
                edit.height =
                    self.mass_normal_pointer_distance(r, anchor, glam::DVec3::Z, origin, pos);
            } else if let Some(n) = mass_normal {
                let d = if model {
                    let anchor = glam::DVec3::new(
                        edit.anchor.x,
                        edit.anchor.y,
                        edit.elevation.unwrap_or(0.),
                    );
                    let origin = self
                        .wall_project_point(r, edit.anchor, anchor.z)
                        .unwrap_or(pos);
                    self.mass_normal_pointer_distance(r, anchor, n, origin, pos)
                } else {
                    let q = self
                        .target(self.world(r, pos), ui.input(|i| i.modifiers.shift))
                        .0;
                    ((q.x - edit.anchor.x) * n.x + (q.y - edit.anchor.y) * n.y)
                        / (n.x * n.x + n.y * n.y).max(1e-12)
                };
                edit.point = Point::new(edit.anchor.x + n.x * d, edit.anchor.y + n.y * d);
                edit.mass_face_distance = d;
                edit.point_z = Some(edit.elevation.unwrap_or(0.) + n.z * d);
            } else if let Some(q) = q {
                let shift = ui.input(|i| i.modifiers.shift);
                edit.point = if model {
                    // Locally constrain the grabbed Polyline/Zone/Mass node or
                    // edge to the dominant axis while Shift is held, mirroring
                    // the 2D guide-aware target so the Pet Palette lock works in
                    // both plan and 3D.
                    axis_lock(edit.anchor, q, shift)
                } else {
                    self.target(q, shift).0
                };
                edit.point_z = edit.elevation;
                if edit.mass_deformed
                    && edit.command == WallPetCommand::InsertNode
                    && let Some(edge) = edit.mass_edge
                {
                    let snapped = if model {
                        self.mass_edge_anchor(r, edit.id, edge, pos)
                    } else {
                        self.host
                            .document
                            .editor
                            .project
                            .elements
                            .iter()
                            .find(|e| e.id == edit.id)
                            .and_then(|e| {
                                let Shape::ConceptMass { spec } = &e.shape else {
                                    return None;
                                };
                                crate::concept_mass::deformation::plan_anchor(
                                    spec,
                                    None,
                                    Some(crate::concept_mass::deformation::edge_id(spec, edge)),
                                    edit.point,
                                )
                                .map(|v| {
                                    v.3 + glam::DVec3::Z
                                        * self.host.document.editor.project.elevation(e.story)
                                })
                            })
                    };
                    if let Some(p) = snapped {
                        edit.point = Point::new(p.x, p.y);
                        edit.point_z = Some(p.z);
                    }
                } else if edit.mass
                    && edit.command == WallPetCommand::InsertNode
                    && let Some(on_edge) = edit.slab_edge.and_then(|index| {
                        self.host
                            .document
                            .editor
                            .project
                            .elements
                            .iter()
                            .find(|e| e.id == edit.id)
                            .and_then(|e| {
                                crate::concept_mass::straight_edge_projection(e, index, q)
                            })
                    })
                {
                    let on_screen = if model {
                        self.wall_project_point(r, on_edge, edit.elevation.unwrap_or(0.))
                    } else {
                        Some(self.screen(r, on_edge))
                    };
                    if on_screen.is_some_and(|p| p.distance(pos) <= 8.) {
                        edit.point = on_edge;
                    }
                }
            }
        }

        if edit.numeric || edit.tracker_focused {
            edit.mass_merge_target = None;
        }
        if (response.hovered() || edit.canvas_drag)
            && !over_palette
            && !edit.numeric
            && !edit.tracker_focused
            && let Some(edge) = edit.mass_edge
            && matches!(
                edit.command,
                WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical
            )
        {
            let vertical = edit.command == WallPetCommand::MassEdgeVertical;
            let delta = if vertical {
                glam::DVec3::Z * edit.height
            } else {
                glam::DVec3::new(
                    edit.point.x - edit.anchor.x,
                    edit.point.y - edit.anchor.y,
                    0.,
                )
            };
            if let Some((delta, target)) = self.mass_edge_merge_translation(
                r,
                edit.id,
                edge,
                delta,
                vertical,
                model,
                edit.mass_merge_target,
            ) {
                if vertical {
                    edit.height = delta.z;
                } else {
                    edit.point = Point::new(edit.anchor.x + delta.x, edit.anchor.y + delta.y);
                }
                edit.mass_merge_target = Some(target);
            } else {
                edit.mass_merge_target = None;
            }
        }
        let outside_confirmation = edit.local_mass_input()
            && std::mem::take(&mut self.mass_panel_input.outside_confirmation);
        let operation = edit.operation(&self.host.document.editor.project);
        let object_command = if edit.object
            && edit.ids.iter().all(|id| {
                self.host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .any(|e| e.id == *id && matches!(e.shape, Shape::GsmObject { .. }))
            }) {
            match &operation {
                Ok(Some(ReshapeCommand::SelectionEdit { command, .. })) => Some(command),
                _ => None,
            }
        } else {
            None
        };
        let object_preview = object_command.map(|command| {
            edit.object_preview
                .prepare(&self.host.document.editor, &edit.ids, command)
        });
        let preview = if object_command.is_some() {
            Ok(None)
        } else {
            operation
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|op| {
                    op.as_ref()
                        .map(|c| self.host.document.editor.preview_reshape(c))
                        .transpose()
                })
                .or_else(|error| {
                    if edit.local_mass_input() && error == "No elements changed" {
                        Ok(None)
                    } else {
                        Err(error)
                    }
                })
        };
        let project_point = |p: Point, z: f64| {
            if model {
                self.wall_project_point(r, p, z)
            } else {
                Some(self.screen(r, p))
            }
        };
        let painter = ui.painter_at(r);
        if let Some(Ok(items)) = &object_preview {
            for item in items {
                let mut count = 0;
                for [a, b] in item.edges(model) {
                    if let (Some(a), Some(b)) = (
                        project_point(Point::new(a.x, a.y), a.z),
                        project_point(Point::new(b.x, b.y), b.z),
                    ) {
                        painter.line_segment([a, b], Stroke::new(2., ACCENT));
                        count += 1;
                    }
                }
                ui.ctx().data_mut(|d| {
                    d.insert_temp(
                        Id::new(("object_edit_preview", item.element.id, model)),
                        count,
                    )
                });
            }
        }
        if let Some([a, b]) = edit.mass_merge_target {
            if let (Some(a), Some(b)) = (
                project_point(Point::new(a.x, a.y), a.z),
                project_point(Point::new(b.x, b.y), b.z),
            ) {
                // Opaque feedback stays legible on shading, but belongs to
                // the canvas layer so it cannot cover numeric inputs/palettes.
                let feedback = painter.clone();
                feedback.line_segment([a, b], Stroke::new(5., Color32::from_gray(25)));
                feedback.line_segment([a, b], Stroke::new(3., ACCENT));
                for p in [a, b] {
                    feedback.rect_filled(
                        Rect::from_center_size(p, vec2(9., 9.)),
                        1.,
                        Color32::from_gray(25),
                    );
                    feedback.rect_stroke(
                        Rect::from_center_size(p, vec2(7., 7.)),
                        0.,
                        Stroke::new(1.5, ACCENT),
                        StrokeKind::Outside,
                    );
                }
                let galley = feedback.layout_no_wrap(
                    self.language.translate("Edge merge snap").to_owned(),
                    FontId::proportional(12.),
                    Color32::WHITE,
                );
                let badge = Align2::CENTER_BOTTOM.anchor_size(
                    a.lerp(b, 0.5) + vec2(0., -12.),
                    galley.size() + vec2(16., 8.),
                );
                feedback.rect_filled(badge, 4., Color32::from_gray(32));
                feedback.rect_stroke(badge, 4., Stroke::new(1., ACCENT), StrokeKind::Inside);
                feedback.galley(badge.min + vec2(8., 4.), galley, Color32::WHITE);
            }
        }
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("mass_edge_merge_snap"), edit.mass_merge_target));
        if let Ok(Some((project, ids))) = &preview {
            let cached = self
                .host
                .document
                .editor
                .preview_geometry_batch(project, ids)
                .ok();
            let mut wall_queries = crate::wall_solid::WallQuery::new(project);
            for element in project.elements.iter().filter(|e| ids.contains(&e.id)) {
                if let Shape::GsmObject { spec } = &element.shape {
                    if let Some(result) = cached
                        .as_ref()
                        .and_then(|b| b.source(element.id).ok())
                        .and_then(|h| {
                            if let crate::derivation_cache::GeometrySource::GsmObject(g) =
                                h.source.as_ref()
                            {
                                Some(g)
                            } else {
                                None
                            }
                        })
                    {
                        let mut count = 0;
                        let edges = if model {
                            result.mesh.edges.clone()
                        } else {
                            result
                                .plan_lines
                                .iter()
                                .map(|line| {
                                    line.map(|p| {
                                        glam::DVec3::new(
                                            p.x,
                                            p.y,
                                            project.elevation(element.story) + spec.bottom_offset,
                                        )
                                    })
                                })
                                .collect()
                        };
                        for [a, b] in edges {
                            if let (Some(a), Some(b)) = (
                                project_point(Point::new(a.x, a.y), a.z),
                                project_point(Point::new(b.x, b.y), b.z),
                            ) {
                                painter.line_segment([a, b], Stroke::new(2., ACCENT));
                                count += 1;
                            }
                        }
                        ui.ctx().data_mut(|d| {
                            d.insert_temp(
                                Id::new(("object_edit_preview", element.id, model)),
                                count,
                            )
                        });
                    }
                    continue;
                }
                if let Shape::ConceptMass { spec } = &element.shape {
                    if let Ok(g) =
                        crate::concept_mass::derive(element, project.elevation(element.story))
                    {
                        if model {
                            for [a, b] in &g.edges {
                                if let (Some(a), Some(b)) = (
                                    project_point(Point::new(a.x, a.y), a.z),
                                    project_point(Point::new(b.x, b.y), b.z),
                                ) {
                                    painter.line_segment([a, b], Stroke::new(2., ACCENT));
                                }
                            }
                        } else {
                            for ring in &g.plan_paths {
                                painter.add(egui::Shape::closed_line(
                                    ring.iter()
                                        .filter_map(|p| {
                                            project_point(
                                                *p,
                                                project.elevation(element.story)
                                                    + spec.bottom_offset,
                                            )
                                        })
                                        .collect(),
                                    Stroke::new(2., ACCENT),
                                ));
                            }
                        }
                    }
                    continue;
                }
                if matches!(element.shape, Shape::Slab { .. }) {
                    let elevation = project.elevation(element.story)
                        + crate::slab_geometry::contour(element).elevation;
                    for outline in crate::slab_geometry::outlines(element) {
                        painter.add(egui::Shape::closed_line(
                            outline
                                .into_iter()
                                .filter_map(|p| project_point(p, elevation))
                                .collect(),
                            Stroke::new(2., ACCENT),
                        ));
                    }
                    if model && let Ok(bottom) = crate::slab_geometry::bottom_contour(element) {
                        let bottom_elevation = elevation - element.thickness();
                        let top = crate::slab_geometry::contour(element);
                        for (top, bottom) in std::iter::once(&top)
                            .chain(top.holes.iter())
                            .zip(std::iter::once(&bottom).chain(bottom.holes.iter()))
                        {
                            painter.add(egui::Shape::closed_line(
                                crate::slab_geometry::ring_path(bottom)
                                    .into_iter()
                                    .filter_map(|p| project_point(p, bottom_elevation))
                                    .collect(),
                                Stroke::new(1., ACCENT),
                            ));
                            for (top, bottom) in top.points.iter().zip(&bottom.points) {
                                if let (Some(a), Some(b)) = (
                                    project_point(*top, elevation),
                                    project_point(*bottom, bottom_elevation),
                                ) {
                                    painter.line_segment([a, b], Stroke::new(1., ACCENT));
                                }
                            }
                        }
                    }
                    continue;
                }
                if let Some((points, _)) = crate::drafting::path_parts(&element.shape) {
                    painter.add(egui::Shape::line(
                        crate::drafting::path_geometry(&element.shape, 0.)
                            .map(|g| g.plan_path)
                            .unwrap_or_default()
                            .into_iter()
                            .filter_map(|p| project_point(p, 0.))
                            .collect(),
                        Stroke::new(2., ACCENT),
                    ));
                    for p in points {
                        if let Some(p) = project_point(*p, 0.) {
                            painter.rect_filled(
                                Rect::from_center_size(p, vec2(5., 5.)),
                                0.,
                                ACCENT,
                            );
                        }
                    }
                }
            }
            for wall in project
                .elements
                .iter()
                .filter(|e| ids.contains(&e.id) && matches!(e.shape, Shape::Wall { .. }))
            {
                let Ok(g) = wall_queries.wall(wall.id) else {
                    continue;
                };
                let Some((lo, hi)) = crate::wall_solid::vertical_range(project, wall) else {
                    continue;
                };
                if model {
                    for [a, b] in &g.geometry.mesh.edges {
                        if let (Some(a), Some(b)) = (
                            project_point(Point::new(a.x, a.y), a.z),
                            project_point(Point::new(b.x, b.y), b.z),
                        ) {
                            painter.line_segment([a, b], Stroke::new(1.5, ACCENT));
                        }
                    }
                } else {
                    let outline = &g.geometry.plan_path;
                    let points: Vec<_> = outline
                        .iter()
                        .filter_map(|p| project_point(*p, lo))
                        .collect();
                    if points.len() == outline.len() {
                        painter.add(egui::Shape::closed_line(points, Stroke::new(1.5, ACCENT)));
                    }
                }
                for z in if model { vec![lo, hi] } else { vec![lo] } {
                    let points: Vec<_> = crate::wall_geometry::reference_path(wall)
                        .into_iter()
                        .filter_map(|p| project_point(p, z))
                        .collect();
                    painter.add(egui::Shape::line(points, Stroke::new(2., ACCENT)));
                }
            }
        }
        let polygon_mode = edit.slab_edge.is_some()
            && matches!(
                edit.command,
                WallPetCommand::AddPolygon | WallPetCommand::SubtractPolygon
            );
        if polygon_mode && !edit.stages.is_empty() {
            let mut path = edit.stages.clone();
            path.push(edit.point);
            painter.add(egui::Shape::line(
                path.into_iter()
                    .filter_map(|p| project_point(p, edit.elevation.unwrap_or(0.)))
                    .collect(),
                Stroke::new(1.5, ACCENT),
            ));
        }
        for origin in edit
            .stages
            .last()
            .copied()
            .into_iter()
            .chain(std::iter::once(edit.anchor))
        {
            if let (Some(a), Some(b)) = (
                project_point(origin, edit.elevation.unwrap_or(0.)),
                project_point(edit.point, edit.point_z.or(edit.elevation).unwrap_or(0.)),
            ) {
                painter.line_segment([a, b], Stroke::new(1., ACCENT));
            }
        }
        if edit.command == WallPetCommand::MassEdgeVertical
            && let (Some(a), Some(b)) = (
                project_point(edit.anchor, edit.elevation.unwrap_or(0.)),
                project_point(edit.anchor, edit.elevation.unwrap_or(0.) + edit.height),
            )
        {
            painter.line_segment([a, b], Stroke::new(1.5, ACCENT));
        }
        let preview_error = preview
            .as_ref()
            .err()
            .or_else(|| object_preview.as_ref().and_then(|p| p.as_ref().err()))
            .map(|e| localized_error(self.language, e));
        let origin = edit.stages.first().copied().unwrap_or(edit.anchor);
        let (distance_scale, distance_unit) = if mass_normal.is_some()
            || matches!(
                edit.command,
                WallPetCommand::MassEdgeHorizontal | WallPetCommand::MassEdgeVertical
            ) {
            drag_tracker::DragTracker::unit(
                self.host
                    .document
                    .editor
                    .project
                    .plan_options
                    .dimension_style,
            )
        } else {
            (1., "m")
        };
        let mut distance = mass_normal.map_or_else(
            || origin.distance(edit.point),
            |n| (edit.point.x - origin.x) * n.x + (edit.point.y - origin.y) * n.y,
        ) * distance_scale;
        if edit.mass_deformed && edit.command == WallPetCommand::OffsetEdge {
            distance = edit.mass_face_distance * distance_scale;
        }
        let mut angle = mass_normal
            .map_or_else(
                || (edit.point.y - origin.y).atan2(edit.point.x - origin.x),
                |n| n.y.atan2(n.x),
            )
            .to_degrees();
        let local_edge = edit.local_mass_input();
        if local_edge && (edit.mass_text.is_none() || (!edit.numeric && !edit.tracker_focused)) {
            let d = if edit.command == WallPetCommand::MassEdgeVertical {
                edit.height * distance_scale
            } else {
                distance
            };
            edit.mass_text = Some([
                if d.abs() < 1e-9 {
                    "0".into()
                } else {
                    d.to_string()
                },
                if angle.abs() < 1e-9 {
                    "0".into()
                } else {
                    angle.to_string()
                },
            ]);
        }
        let mut changed = false;
        let mut focused = false;
        let size = vec2(
            if local_edge {
                238.
            } else if edit.command == WallPetCommand::CustomEdge {
                240.
            } else {
                164.
            },
            if local_edge {
                100.
            } else if edit.command == WallPetCommand::CustomEdge {
                250.
            } else if edit.command == WallPetCommand::Multiply {
                76.
            } else {
                54.
            },
        );
        if edit.tracker_at.is_none()
            || (edit.canvas_drag && !over_palette)
            || (!near_tracker && !edit.tracker_focused && !edit.numeric && !over_palette)
        {
            let pos = pointer.unwrap_or(edit.palette_at);
            let mut at = pos + vec2(22., 24.);
            if Rect::from_min_size(at, size).intersects(palette.expand(5.)) {
                // Stay beside the pointer when the palette occupies its lower-right side.
                at.y = pos.y - size.y - 18.;
                if at.y < r.top() {
                    at.y = palette.bottom() + 8.;
                }
            }
            at.x = at.x.clamp(r.left(), (r.right() - size.x).max(r.left()));
            at.y = at.y.clamp(r.top(), (r.bottom() - size.y).max(r.top()));
            edit.tracker_at = Some(at);
        }
        let mut tracker_sizing = false;
        let mut cancel_custom = false;
        let tracker = Area::new(Id::new("wall_pet_tracker"))
            .order(Order::Foreground)
            .interactable(!polygon_mode)
            .fixed_pos(edit.tracker_at.unwrap())
            .show(ui.ctx(), |ui| {
                tracker_sizing = ui.is_sizing_pass();
                Frame::popup(ui.style())
                    .inner_margin(5.)
                    .corner_radius(3.)
                    .show(ui, |ui| {
                        // A held canvas drag owns the gesture, even when crossing the tracker.
                        // Field editing can begin after releasing that gesture.
                        if edit.canvas_drag {
                            ui.disable();
                        }
                        ui.set_width(if local_edge { 224. } else { 150. });
                        ui.style_mut().override_font_id = Some(FontId::proportional(12.));
                        ui.spacing_mut().item_spacing = vec2(5., 2.);
                        ui.spacing_mut().button_padding = vec2(3., 1.);
                        ui.spacing_mut().interact_size.y = 19.;
                        if edit.slab_edge.is_some() && edit.command == WallPetCommand::CustomEdge {
                            ui.set_width(230.);
                            ui.label(self.language.translate("Custom slab edge…"));
                            ui.horizontal(|ui| {
                                ui.label(self.language.translate("Edge angle (degrees)"));
                                let response = ui.add_enabled(
                                    SLAB_CUSTOM_EDGE_ANGLE_VERIFIED,
                                    DragValue::new(&mut edit.edge_angle)
                                        .speed(1.)
                                        .range(1.0..=179.0),
                                );
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(Id::new("slab_edge_angle"), response.rect)
                                });
                                changed |= response.changed();
                                focused |= response.has_focus();
                            });
                            ui.label(self.language.translate("Edge surface"));
                            let surfaces = self.host.document.editor.project.surfaces.clone();
                            let inherit_label = self.language.translate("Use building material");
                            let mut selected =
                                edit.edge_surface.unwrap_or(crate::surfaces::SurfaceId(0));
                            let surface = super::surface_picker_ui::picker_label(
                                ui,
                                self.language,
                                &surfaces,
                                &mut selected,
                                "slab_edge_surface",
                                if edit.edge_surface.is_none() {
                                    Some(inherit_label)
                                } else {
                                    None
                                },
                                Some(inherit_label),
                            );
                            if surface.changed() {
                                edit.edge_surface = (selected.0 != 0).then_some(selected);
                                changed = true;
                            }
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("slab_edge_surface"), surface.rect)
                            });
                            ui.label(self.language.translate("Apply to"));
                            for (scope, label) in [
                                (crate::slab_geometry::SlabEdgeScope::Clicked, "Clicked edge"),
                                (
                                    crate::slab_geometry::SlabEdgeScope::Ring,
                                    "Selected polygon",
                                ),
                                (crate::slab_geometry::SlabEdgeScope::All, "All edges"),
                            ] {
                                let response = ui.radio_value(
                                    &mut edit.edge_scope,
                                    scope,
                                    self.language.translate(label),
                                );
                                ui.ctx().data_mut(|d| {
                                    d.insert_temp(
                                        Id::new(("slab_edge_scope", scope as u8)),
                                        response.rect,
                                    )
                                });
                            }
                            let apply = ui.button(self.language.translate("Apply"));
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("slab_edge_apply"), apply.rect)
                            });
                            if apply.clicked() {
                                edit.confirm = true;
                            }
                            let cancel = ui.button(self.language.translate("Cancel"));
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(Id::new("slab_edge_cancel"), cancel.rect)
                            });
                            if cancel.clicked() {
                                cancel_custom = true;
                            }
                        } else if !polygon_mode {
                            Grid::new("wall_pet_numeric")
                                .num_columns(2)
                                .spacing(vec2(5., 2.))
                                .show(ui, |ui| {
                                    if matches!(
                                        edit.command,
                                        WallPetCommand::Chamfer | WallPetCommand::Fillet
                                    ) {
                                        ui.label(self.language.translate(
                                            if edit.command == WallPetCommand::Fillet {
                                                "Radius (m)"
                                            } else {
                                                "Cut length (m)"
                                            },
                                        ));
                                        let value = ui.add(
                                            DragValue::new(&mut edit.corner)
                                                .speed(0.01)
                                                .max_decimals(3),
                                        );
                                        changed |= value.changed();
                                        focused |=
                                            value.has_focus() || value.is_pointer_button_down_on();
                                        ui.end_row();
                                    } else if local_edge {
                                        let texts = edit.mass_text.as_mut().unwrap();
                                        for index in 0..if edit.command
                                            == WallPetCommand::MassEdgeVertical
                                            || edit.command == WallPetCommand::OffsetEdge
                                        {
                                            1
                                        } else {
                                            2
                                        } {
                                            let label = if index == 1 {
                                                "Angle"
                                            } else if edit.command
                                                == WallPetCommand::MassEdgeVertical
                                            {
                                                "Elevation offset"
                                            } else {
                                                "Distance"
                                            };
                                            ui.label(self.language.translate(label));
                                            let response = ui
                                                .horizontal(|ui| {
                                                    let response = ui.add(
                                                        TextEdit::singleline(&mut texts[index])
                                                            .id(Id::new((
                                                                "mass_edge_numeric",
                                                                index,
                                                            )))
                                                            .desired_width(100.),
                                                    );
                                                    response.widget_info(|| {
                                                        WidgetInfo::labeled(
                                                            WidgetType::TextEdit,
                                                            true,
                                                            self.language.translate(label),
                                                        )
                                                    });
                                                    ui.label(if index == 1 {
                                                        "°"
                                                    } else {
                                                        distance_unit
                                                    });
                                                    response
                                                })
                                                .inner;
                                            changed |= response.changed();
                                            focused |= response.has_focus()
                                                || response.is_pointer_button_down_on();
                                            ui.ctx().data_mut(|d| {
                                                d.insert_temp(
                                                    Id::new(if index == 0 {
                                                        "wall_pet_distance"
                                                    } else {
                                                        "wall_pet_angle"
                                                    }),
                                                    response.rect,
                                                )
                                            });
                                            ui.end_row();
                                        }
                                        let parsed = texts[0]
                                            .trim()
                                            .parse::<f64>()
                                            .ok()
                                            .filter(|v| {
                                                v.is_finite() && v.abs() <= 10000. * distance_scale
                                            })
                                            .zip(
                                                texts[1]
                                                    .trim()
                                                    .parse::<f64>()
                                                    .ok()
                                                    .filter(|v| v.is_finite()),
                                            );
                                        edit.mass_input_valid = parsed.is_some();
                                        if let Some((d, a)) = parsed {
                                            distance = d;
                                            angle = a;
                                            if edit.command == WallPetCommand::MassEdgeVertical {
                                                edit.height = d / distance_scale;
                                            }
                                        } else {
                                            ui.colored_label(
                                                Color32::from_rgb(240, 125, 110),
                                                self.language.translate("Invalid edit parameters"),
                                            );
                                            ui.end_row();
                                        }
                                    } else if edit.command == WallPetCommand::Elevate {
                                        ui.label(self.language.translate("Elevation offset"));
                                        let mut value_height = edit.height * distance_scale;
                                        let value = ui.add(
                                            DragValue::new(&mut value_height)
                                                .speed(0.05 * distance_scale)
                                                .suffix(format!(" {distance_unit}"))
                                                .max_decimals(3),
                                        );
                                        if value.changed() {
                                            edit.height = value_height / distance_scale;
                                        }
                                        changed |= value.changed();
                                        focused |=
                                            value.has_focus() || value.is_pointer_button_down_on();
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(Id::new("wall_pet_distance"), value.rect)
                                        });
                                        ui.end_row();
                                    } else {
                                        ui.label(self.language.translate("Distance"));
                                        let value = ui.add(
                                            DragValue::new(&mut distance)
                                                .range(if mass_normal.is_some() {
                                                    -10000. * distance_scale
                                                        ..=10000. * distance_scale
                                                } else {
                                                    0.0..=10000.
                                                })
                                                .speed(0.01 * distance_scale)
                                                .suffix(format!(" {distance_unit}"))
                                                .max_decimals(3),
                                        );
                                        changed |= value.changed();
                                        focused |=
                                            value.has_focus() || value.is_pointer_button_down_on();
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(Id::new("wall_pet_distance"), value.rect)
                                        });
                                        ui.end_row();
                                        ui.label(self.language.translate("Angle"));
                                        let value = ui.add_enabled(
                                            mass_normal.is_none(),
                                            DragValue::new(&mut angle)
                                                .speed(1.)
                                                .suffix("°")
                                                .max_decimals(2),
                                        );
                                        changed |= value.changed();
                                        focused |=
                                            value.has_focus() || value.is_pointer_button_down_on();
                                        ui.ctx().data_mut(|d| {
                                            d.insert_temp(Id::new("wall_pet_angle"), value.rect)
                                        });
                                        ui.end_row();
                                    }
                                    if edit.command == WallPetCommand::Multiply {
                                        ui.label(self.language.translate("Copies"));
                                        let value =
                                            ui.add(DragValue::new(&mut edit.copies).range(1..=100));
                                        changed |= value.changed();
                                        focused |=
                                            value.has_focus() || value.is_pointer_button_down_on();
                                        ui.end_row();
                                    }
                                });
                        }
                        if local_edge {
                            ui.label(
                                self.language
                                    .translate("Enter or click outside to confirm · Esc cancels"),
                            );
                        }
                        if polygon_mode {
                            ui.label(format!(
                                "{} {}",
                                self.language.translate("Polygon vertices"),
                                edit.stages.len()
                            ));
                            ui.label(
                                self.language
                                    .translate("Click first point or press Enter to finish"),
                            );
                        }
                        if matches!(
                            edit.command,
                            WallPetCommand::Curve | WallPetCommand::Tangent
                        ) && let (Some((_, edge)), Ok(Some((project, _)))) =
                            (edit.polyline, &preview)
                            && let Some(element) = project.elements.iter().find(|e| e.id == edit.id)
                            && let Some((_, arcs)) = crate::drafting::path_parts(&element.shape)
                            && let Some(arc) = edge
                                .or_else(|| {
                                    edit.polyline
                                        .and_then(|(node, _)| node.map(|i| i.saturating_sub(1)))
                                })
                                .and_then(|i| arcs.get(i))
                                .and_then(|a| *a)
                        {
                            ui.label(format!(
                                "{} {:.3}",
                                self.language.translate("Radius (m)"),
                                arc.radius
                            ));
                        }
                        if matches!(
                            edit.command,
                            WallPetCommand::Curve | WallPetCommand::Tangent
                        ) && let (Some(index), Ok(Some((project, _)))) =
                            (edit.slab_edge, &preview)
                            && let Some(element) = project.elements.iter().find(|e| e.id == edit.id)
                        {
                            let mut remaining = index;
                            for ring in crate::slab_geometry::rings(element) {
                                if remaining < ring.points.len() {
                                    if let Some(Some(arc)) = ring.arcs.get(remaining) {
                                        ui.label(format!(
                                            "{} {:.3}",
                                            self.language.translate("Radius (m)"),
                                            arc.radius
                                        ));
                                    }
                                    break;
                                }
                                remaining -= ring.points.len();
                            }
                        }
                        if let Some(error) = &preview_error {
                            ui.colored_label(
                                Color32::from_rgb(240, 125, 110),
                                self.language.translate(error),
                            );
                        }
                    });
            });
        let tracker_rect = if tracker_sizing {
            Rect::NOTHING
        } else {
            tracker.response.rect
        };
        edit.tracker_rect = Some(tracker_rect);
        edit.tracker_focused = focused;
        ui.ctx()
            .data_mut(|d| d.insert_temp(Id::new("wall_pet_tracker_rect"), tracker.response.rect));
        let over_controls =
            |p: Pos2| palette.contains(p) || (!polygon_mode && tracker_rect.contains(p));
        let released = ui.input(|i| i.pointer.button_released(PointerButton::Primary));
        let keyboard_confirm = edit.confirm;
        let custom_mode = edit.slab_edge.is_some() && edit.command == WallPetCommand::CustomEdge;
        let confirm = edit.confirm
            || outside_confirmation
            || (!custom_mode
                && released
                && edit.canvas_drag
                && pointer.is_some_and(|p| r.contains(p) && (edit.object || !over_controls(p)))
                && clicked.is_none());
        if released {
            edit.canvas_drag = false;
        }
        edit.confirm = false;
        if cancel_custom {
            self.wall_edit_palette_rect = None;
            self.host.document.editor.status = "Edit cancelled".into();
            return true;
        }
        if changed {
            edit.numeric = true;
            if edit.mass_deformed && edit.command == WallPetCommand::InsertNode {
                edit.point_z = edit.elevation;
            }
            if !matches!(
                edit.command,
                WallPetCommand::Elevate
                    | WallPetCommand::MassEdgeVertical
                    | WallPetCommand::Chamfer
                    | WallPetCommand::Fillet
                    | WallPetCommand::CustomEdge
            ) {
                let d = distance / distance_scale;
                edit.point = if let Some(n) = mass_normal {
                    edit.mass_face_distance = d;
                    edit.point_z = Some(edit.elevation.unwrap_or(0.) + n.z * d);
                    Point::new(origin.x + n.x * d, origin.y + n.y * d)
                } else {
                    Point::new(
                        origin.x + d * angle.to_radians().cos(),
                        origin.y + d * angle.to_radians().sin(),
                    )
                };
            }
        }
        if changed
            && edit.mass_deformed
            && edit.command == WallPetCommand::InsertNode
            && let Some(edge) = edit.mass_edge
        {
            if let Some(p) = self
                .host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == edit.id)
                .and_then(|e| {
                    let Shape::ConceptMass { spec } = &e.shape else {
                        return None;
                    };
                    crate::concept_mass::deformation::plan_anchor(
                        spec,
                        None,
                        Some(crate::concept_mass::deformation::edge_id(spec, edge)),
                        edit.point,
                    )
                    .map(|v| {
                        v.3 + glam::DVec3::Z * self.host.document.editor.project.elevation(e.story)
                    })
                })
            {
                edit.point_z = Some(p.z);
            }
        }
        let cursor = pointer
            .filter(|pos| r.contains(*pos) && !over_controls(*pos))
            .map(|pos| {
                let on_original = self
                    .host
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .filter(|wall| {
                        edit.junction
                            .as_ref()
                            .map_or(wall.id == edit.id, |ids| ids.contains(&wall.id))
                    })
                    .any(|wall| {
                        let paths = if let Some((points, arcs)) =
                            crate::drafting::path_parts(&wall.shape)
                        {
                            vec![
                                crate::drafting::path_geometry(&wall.shape, 0.)
                                    .map(|g| g.plan_path)
                                    .unwrap_or_default(),
                            ]
                        } else if let Shape::ConceptMass { spec } = &wall.shape {
                            spec.paths()
                                .into_iter()
                                .map(|mut p| {
                                    if let Some(first) = p.first().copied() {
                                        p.push(first);
                                    }
                                    p
                                })
                                .collect()
                        } else if matches!(wall.shape, Shape::Slab { .. }) {
                            crate::slab_geometry::outlines(wall)
                                .into_iter()
                                .map(|mut p| {
                                    if let Some(first) = p.first().copied() {
                                        p.push(first);
                                    }
                                    p
                                })
                                .collect()
                        } else {
                            vec![crate::wall_geometry::reference_path(wall)]
                        };
                        paths.into_iter().any(|path| {
                            let points: Vec<_> = path
                                .into_iter()
                                .filter_map(|point| {
                                    project_point(point, edit.elevation.unwrap_or(0.))
                                })
                                .collect();
                            points.windows(2).any(|pair| {
                                reshape::distance_segment(
                                    Point::new(pos.x.into(), pos.y.into()),
                                    Point::new(pair[0].x.into(), pair[0].y.into()),
                                    Point::new(pair[1].x.into(), pair[1].y.into()),
                                )
                                .0 <= 4.
                            })
                        })
                    });
                let feedback = if edit.mass_merge_target.is_some() {
                    CursorFeedback::SnapTarget
                } else if edit.command == WallPetCommand::MassEdgeHorizontal {
                    CursorFeedback::MassEdgeHorizontal
                } else if edit.command == WallPetCommand::MassEdgeVertical {
                    CursorFeedback::MassEdgeVertical
                } else if on_original {
                    CursorFeedback::SolidPencil
                } else {
                    CursorFeedback::HollowPencil
                };
                feedback.paint(&painter, pos);
                ui.ctx().set_cursor_icon(feedback.icon());
                feedback
            });
        ui.ctx()
            .data_mut(|data| data.insert_temp(Id::new("wall_pet_cursor"), cursor));
        ui.ctx()
            .data_mut(|data| data.insert_temp(Id::new("wall_pet_active"), edit.command));
        self.wall_edit_palette_rect = Some(palette);
        if confirm {
            if polygon_mode && !edit.polygon_ready {
                let close = edit.stages.len() >= 3
                    && edit.stages[0].distance(edit.point) <= 8. / self.plan_scale;
                let double = ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary));
                if close
                    || (keyboard_confirm && edit.stages.len() >= 3)
                    || (double && edit.stages.len() >= 2)
                {
                    if double
                        && !close
                        && edit
                            .stages
                            .last()
                            .is_none_or(|p| p.distance(edit.point) > 0.001)
                    {
                        edit.stages.push(edit.point);
                    }
                    edit.polygon_ready = true;
                } else {
                    if edit
                        .stages
                        .last()
                        .is_none_or(|p| p.distance(edit.point) > 0.001)
                    {
                        edit.stages.push(edit.point);
                    }
                    edit.numeric = false;
                    edit.tracker_focused = false;
                    self.wall_insert = Some(edit);
                    return true;
                }
            }
            if edit.needs_point() {
                edit.stages.push(edit.point);
                edit.numeric = false;
                edit.tracker_focused = false;
                self.host.document.editor.status = edit.label().into();
                self.wall_insert = Some(edit);
            } else {
                match edit
                    .operation(&self.host.document.editor.project)
                    .and_then(|op| op.ok_or_else(|| "Invalid edit parameters".into()))
                    .and_then(|op| self.host.document.editor.reshape(op))
                {
                    Ok(()) => {
                        if edit.junction.is_some() {
                            let mut selected = edit.ids.clone();
                            for id in self.host.document.editor.selection_ids() {
                                if !selected.contains(&id) {
                                    selected.push(id);
                                }
                            }
                            self.host.document.editor.set_selection(selected);
                        }
                        self.wall_edit_palette_rect = None;
                        self.host.document.editor.status = if edit.mass {
                            "Concept mass edited"
                        } else if edit.slab_edge.is_some() {
                            "Slab edited"
                        } else if edit.polyline.is_some() {
                            "Polyline edited"
                        } else if edit.object {
                            "Object edited"
                        } else {
                            "Wall edit applied"
                        }
                        .into();
                    }
                    Err(error) if edit.local_mass_input() && error == "No elements changed" => {
                        self.wall_edit_palette_rect = None;
                        self.host.document.editor.status = error;
                    }
                    Err(error) => {
                        self.host.document.editor.status = error;
                        self.wall_insert = Some(edit);
                    }
                }
            }
        } else {
            self.wall_insert = Some(edit);
        }
        true
    }
}
fn paint_pet_icon(p: &Painter, r: Rect, command: WallPetCommand, color: Color32) {
    let pt = |x: f64, y: f64| {
        pos2(
            f64::from(r.left()) + 4. + x * f64::from(r.width() - 8.),
            f64::from(r.top()) + 4. + y * f64::from(r.height() - 8.),
        )
    };
    let line = |a: (f64, f64), b: (f64, f64)| {
        p.line_segment([pt(a.0, a.1), pt(b.0, b.1)], Stroke::new(1.1, color));
    };
    let poly = |v: &[(f64, f64)], closed: bool| {
        let points = v.iter().map(|v| pt(v.0, v.1)).collect();
        p.add(if closed {
            egui::Shape::closed_line(points, Stroke::new(1.1, color))
        } else {
            egui::Shape::line(points, Stroke::new(1.1, color))
        });
    };
    match command {
        WallPetCommand::MassEdgeHorizontal => {
            line((0.15, 0.5), (0.85, 0.5));
            line((0.15, 0.5), (0.35, 0.3));
            line((0.15, 0.5), (0.35, 0.7));
            line((0.85, 0.5), (0.65, 0.3));
            line((0.85, 0.5), (0.65, 0.7));
        }
        WallPetCommand::MassEdgeVertical => {
            line((0.5, 0.15), (0.5, 0.85));
            line((0.5, 0.15), (0.3, 0.35));
            line((0.5, 0.15), (0.7, 0.35));
            line((0.5, 0.85), (0.3, 0.65));
            line((0.5, 0.85), (0.7, 0.65));
        }
        WallPetCommand::InsertArcNode => {
            poly(
                &[
                    (0., 0.9),
                    (0.15, 0.45),
                    (0.5, 0.15),
                    (0.85, 0.45),
                    (1., 0.9),
                ],
                false,
            );
            p.rect_filled(
                Rect::from_center_size(pt(0.5, 0.15), vec2(4., 4.)),
                0.,
                color,
            );
            line((0.68, 0.05), (0.98, 0.05));
            line((0.83, -0.1), (0.83, 0.2));
        }
        WallPetCommand::OffsetEdge => {
            poly(&[(0., 1.), (0., 0.5), (1., 0.5), (1., 1.)], false);
            line((0., 0.1), (1., 0.1));
            line((0.5, 0.2), (0.5, 0.45));
        }
        WallPetCommand::OffsetAll => {
            poly(&[(0., 0.), (1., 0.), (1., 1.), (0., 1.)], true);
            poly(
                &[(0.25, 0.25), (0.75, 0.25), (0.75, 0.75), (0.25, 0.75)],
                true,
            );
        }
        WallPetCommand::AddPolygon | WallPetCommand::SubtractPolygon => {
            poly(&[(0., 0.2), (0.7, 0.2), (0.7, 1.), (0., 1.)], true);
            poly(&[(0.4, 0.), (1., 0.), (1., 0.6)], false);
            line((0.72, 0.27), (0.98, 0.27));
            if command == WallPetCommand::AddPolygon {
                line((0.85, 0.14), (0.85, 0.4));
            }
        }
        WallPetCommand::CustomEdge => {
            poly(&[(0., 0.), (0.7, 0.), (1., 0.8), (0., 0.8)], true);
            line((0.1, 1.), (0.9, 1.));
            line((0.65, 0.15), (0.85, 0.65));
        }
        WallPetCommand::MoveNode => {
            poly(&[(0., 0.8), (0.5, 0.2), (1., 0.8)], false);
            p.rect_filled(
                Rect::from_center_size(pt(0.5, 0.2), vec2(4., 4.)),
                0.,
                color,
            );
        }
        WallPetCommand::OffsetPolyline => {
            poly(&[(0., 0.8), (0.5, 0.3), (1., 0.8)], false);
            poly(&[(0., 0.5), (0.5, 0.), (1., 0.5)], false);
        }
        WallPetCommand::Chamfer => poly(&[(0., 1.), (0., 0.4), (0.4, 0.), (1., 0.)], false),
        WallPetCommand::Fillet => {
            let v: Vec<_> = (0..=12)
                .map(|i| {
                    let a = i as f64 / 12. * std::f64::consts::FRAC_PI_2;
                    (1. - a.cos(), 1. - a.sin())
                })
                .collect();
            poly(&v, false);
        }
        WallPetCommand::InsertNode => {
            poly(&[(0., 0.8), (0.5, 0.1), (1., 0.8)], false);
            line((0., 0.8), (1., 0.8));
            line((0.38, 0.1), (0.62, 0.1));
            line((0.5, 0.), (0.5, 0.23));
        }
        WallPetCommand::Curve | WallPetCommand::Tangent => {
            let v: Vec<_> = (0..=20)
                .map(|i| {
                    let t = i as f64 / 20.;
                    (t, 0.75 - 0.6 * (std::f64::consts::PI * t).sin())
                })
                .collect();
            poly(&v, false);
            line((0., 0.75), (1., 0.75));
            if command == WallPetCommand::Tangent {
                line((0., 0.75), (0.3, 0.));
            } else {
                line((0.4, 0.15), (0.6, 0.15));
                line((0.5, 0.05), (0.5, 0.25));
            }
        }
        WallPetCommand::OuterSide => poly(&[(0., 0.4), (1., 0.1), (1., 0.85), (0., 0.85)], true),
        WallPetCommand::TrapezoidNode => poly(
            &[(0., 0.5), (0.5, 0.1), (1., 0.5), (1., 0.85), (0., 0.85)],
            true,
        ),
        WallPetCommand::Drag => {
            poly(&[(0., 0.4), (0., 0.), (0.4, 0.)], false);
            line((0.5, 0.2), (0.5, 1.));
            line((0.1, 0.6), (0.9, 0.6));
            for (a, b) in [
                ((0.5, 0.2), (0.35, 0.35)),
                ((0.5, 0.2), (0.65, 0.35)),
                ((0.5, 1.), (0.35, 0.85)),
                ((0.5, 1.), (0.65, 0.85)),
                ((0.1, 0.6), (0.25, 0.45)),
                ((0.9, 0.6), (0.75, 0.75)),
            ] {
                line(a, b);
            }
        }
        WallPetCommand::Rotate => {
            poly(&[(0.1, 0.3), (0.55, 0.05), (0.8, 0.5), (0.35, 0.75)], true);
            poly(&[(0.4, 1.), (0.8, 0.95), (1., 0.7), (0.8, 0.75)], false);
        }
        WallPetCommand::Mirror => {
            line((0., 1.), (1., 0.));
            poly(&[(0., 0.), (0.35, 0.), (0.35, 0.35), (0., 0.35)], true);
            poly(&[(0.65, 0.65), (1., 0.65), (1., 1.), (0.65, 1.)], true);
        }
        WallPetCommand::Elevate => {
            poly(&[(0., 0.2), (0.2, 0.), (1., 0.), (0.8, 0.2)], true);
            poly(&[(0., 1.), (0.2, 0.8), (1., 0.8), (0.8, 1.)], true);
            line((0.5, 0.35), (0.5, 0.85));
            poly(&[(0.35, 0.5), (0.5, 0.35), (0.65, 0.5)], false);
        }
        WallPetCommand::Multiply => {
            for i in 0..3 {
                let t = i as f64 * 0.2;
                poly(
                    &[
                        (t, 0.4 - t),
                        (t + 0.6, 0.4 - t),
                        (t + 0.6, 1. - t),
                        (t, 1. - t),
                    ],
                    true,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pet_palette_shift_locks_to_the_dominant_axis() {
        let anchor = Point::new(2., 2.);
        // Shift off: free movement.
        assert_eq!(
            axis_lock(anchor, Point::new(5., 3.), false),
            Point::new(5., 3.)
        );
        // Mostly horizontal wins the X axis.
        assert_eq!(
            axis_lock(anchor, Point::new(6., 2.4), true),
            Point::new(6., 2.)
        );
        // Mostly vertical wins the Y axis.
        assert_eq!(
            axis_lock(anchor, Point::new(2.3, 7.), true),
            Point::new(2., 7.)
        );
        // A tie keeps the horizontal axis deterministically.
        assert_eq!(
            axis_lock(anchor, Point::new(4., 4.), true),
            Point::new(4., 2.)
        );
    }

    fn fixture(command: WallPetCommand) -> (Project, WallInsert) {
        let mut p = Project::default();
        let id = p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(4., 0.),
                thickness: 0.2,
                height: 3.,
            },
        );
        (
            p,
            WallInsert {
                id,
                model_canvas: None,
                ids: vec![id],
                junction: None,
                endpoint: None,
                polyline: None,
                slab_edge: None,
                slab_node: None,
                slab_arc: false,
                mass: false,
                zone: false,
                object: false,
                copy_drag: false,
                object_preview: Default::default(),
                mass_deformed: false,
                mass_node: None,
                mass_text: None,
                mass_input_valid: true,
                mass_face_distance: 0.,
                mass_edge: None,
                mass_merge_target: None,
                polygon_ready: false,
                edge_angle: 90.,
                edge_surface: None,
                edge_scope: crate::slab_geometry::SlabEdgeScope::Clicked,
                revision: 0,
                anchor: Point::new(2., 0.),
                split: 0.5,
                point: Point::new(2., 2.),
                elevation: None,
                point_z: None,
                palette_at: Pos2::ZERO,
                numeric: false,
                confirm: false,
                canvas_drag: false,
                tracker_at: None,
                tracker_rect: None,
                tracker_focused: false,
                command,
                stages: vec![],
                copies: 3,
                height: 1.25,
                corner: 0.25,
            },
        )
    }
    fn commit(p: &Project, s: &WallInsert) -> Project {
        reshape::candidate(p, &s.operation(p).unwrap().unwrap())
            .unwrap()
            .0
    }
    #[test]
    fn pet_labels_are_localized() {
        for command in WallPetCommand::ALL {
            let (_, _session) = fixture(command);
            assert_ne!(
                UiLanguage::SimplifiedChinese.translate(command.label()),
                command.label()
            );
        }
        assert_eq!(
            localized_error(UiLanguage::SimplifiedChinese, "Invalid wall arc"),
            "墙体圆弧无效"
        );
    }
    #[test]
    fn ten_pet_commands_have_real_geometry_and_staged_confirmation() {
        for command in WallPetCommand::ALL {
            let (p, mut s) = fixture(command);
            match command {
                WallPetCommand::OuterSide => {
                    assert!(s.operation(&p).unwrap().is_none());
                    s.stages.push(Point::new(0., 0.5));
                    s.point = Point::new(4., 1.);
                }
                WallPetCommand::Rotate => {
                    assert!(s.operation(&p).unwrap().is_none());
                    s.stages.push(Point::new(0., 0.));
                    assert!(s.operation(&p).unwrap().is_none());
                    s.stages.push(Point::new(4., 0.));
                    s.point = Point::new(0., 4.);
                }
                WallPetCommand::Mirror => {
                    assert!(s.operation(&p).unwrap().is_none());
                    s.stages.push(Point::new(0., 0.));
                    s.point = Point::new(1., 1.);
                }
                _ => {}
            }
            let result = commit(&p, &s);
            result.validate().unwrap();
            assert_ne!(p, result, "{command:?}");
            let wall = &result.elements[0];
            match command {
                WallPetCommand::Curve => {
                    assert_eq!(result.elements.len(), 1);
                    assert!(
                        crate::wall_geometry::project_station(wall, Point::new(2., 2.)).1 < 1e-4
                    );
                }
                WallPetCommand::Tangent => {
                    let (_, t) = crate::wall_geometry::point_tangent_at(wall, 0.).unwrap();
                    assert!((t.x - t.y).abs() < 1e-4);
                }
                WallPetCommand::OuterSide => {
                    let Some(WallContour::Trapezoid {
                        outer_start,
                        outer_end,
                        ..
                    }) = wall.wall_contour
                    else {
                        panic!()
                    };
                    assert_eq!(outer_start, Point::new(0., 0.5));
                    assert_eq!(outer_end, Point::new(4., 1.));
                }
                WallPetCommand::InsertNode | WallPetCommand::TrapezoidNode => {
                    assert_eq!(result.elements.len(), 2)
                }
                WallPetCommand::Drag => assert_eq!(
                    geometry::wall_reference_line(wall).unwrap(),
                    (Point::new(0., 2.), Point::new(4., 2.))
                ),
                WallPetCommand::Rotate | WallPetCommand::Mirror => assert!(
                    geometry::wall_reference_line(wall)
                        .unwrap()
                        .1
                        .distance(Point::new(0., 4.))
                        < 1e-4
                ),
                WallPetCommand::Elevate => {
                    assert!((geometry::corners(&result, wall)[0].z - 1.25).abs() < 1e-4)
                }
                WallPetCommand::Multiply => assert_eq!(result.elements.len(), 4),
                _ => unreachable!(),
            }
        }
    }
    #[test]
    fn tangent_uses_nearer_end_and_cycle_discards_only_pending_points() {
        let (p, mut s) = fixture(WallPetCommand::Tangent);
        s.split = 0.75;
        s.point = Point::new(2., 2.);
        let result = commit(&p, &s);
        let wall = &result.elements[0];
        let (_, t) = crate::wall_geometry::point_tangent_at(
            wall,
            crate::wall_geometry::reference_length(wall),
        )
        .unwrap();
        assert!(t.x > 0. && t.y < 0.);
        assert!((t.x + t.y).abs() < 1e-4);
        s.stages.push(Point::new(1., 1.));
        s.cycle(false);
        assert!(s.stages.is_empty());
        assert_eq!(s.command, WallPetCommand::OuterSide);
        assert_eq!(p.elements.len(), 1);
        assert!(p.elements[0].wall_contour.is_none());
    }
}

include!("object_edit_ui.rs");
