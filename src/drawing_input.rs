//! Local drawing transitions. The existing Editor drafts remain authoritative;
//! this service never applies model commands or reads/writes global history.
use crate::{
    editor::{Editor, Tool},
    wall::WallGeometryMethod,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawingBacktrack {
    /// Another command (including single-click placement) owns the input.
    NotDrawing,
    /// Drawing owns the key, including at the empty-session boundary.
    Empty,
    Changed,
}

/// Shared accepted-step primitive, also used by non-model canvas drafts.
pub fn backtrack_point<T>(points: &mut Vec<T>) -> bool {
    points.pop().is_some()
}

/// Existing construction methods share one transition and one lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawingMethod {
    Wall(WallGeometryMethod),
    Slab(crate::slab_creation::SlabGeometryMethod),
    Roof(crate::roof::RoofGeometryMethod),
    Beam(crate::beam_creation::BeamGeometryMethod),
    Boundary(bool),
    Column(bool),
}

/// Inactive *input* only, never a Project, model candidate, or undo record.
/// Scoped to the document/revision/story/tool so old input cannot be revived
/// after completion, undo, project replacement, or a context switch.
#[derive(Default)]
pub(crate) struct DrawingMethodMemory {
    context: Option<(u64, u64, u32, Option<u64>, Tool)>,
    drafts: Vec<(DrawingMethod, DrawingDraft)>,
}

#[derive(Clone, Default)]
struct DrawingDraft {
    anchor: Option<crate::model::Point>,
    points: Vec<crate::model::Point>,
    wall: Vec<crate::model::Point>,
    slab: Option<crate::slab_creation::SlabDraft>,
    slab_polygon: Option<crate::slab_creation::SlabPolygonDraft>,
    roof: Option<crate::roof::RoofDraft>,
    roof_polygon: Option<crate::roof_creation::RoofPolygonDraft>,
    beam: Option<crate::beam_creation::BeamArcDraft>,
}

impl DrawingDraft {
    fn capture(e: &Editor) -> Self {
        Self {
            anchor: e.anchor,
            points: e.polyline_points.clone(),
            wall: e.wall_points.clone(),
            slab: e.slab_draft,
            slab_polygon: e.slab_polygon_draft.clone(),
            roof: e.roof_draft,
            roof_polygon: e.roof_polygon_draft.clone(),
            beam: e.beam_arc_draft,
        }
    }
    fn install(self, e: &mut Editor) {
        e.anchor = self.anchor;
        e.polyline_points = self.points;
        e.wall_points = self.wall;
        e.slab_draft = self.slab;
        e.slab_polygon_draft = self.slab_polygon;
        e.roof_draft = self.roof;
        e.roof_polygon_draft = self.roof_polygon;
        e.beam_arc_draft = self.beam;
    }
    fn start(&self) -> Option<crate::model::Point> {
        self.slab_polygon
            .as_ref()
            .and_then(|d| d.points().first().copied())
            .or_else(|| self.points.first().copied())
            .or_else(|| self.wall.first().copied())
            .or_else(|| {
                self.slab.map(|d| match d {
                    crate::slab_creation::SlabDraft::BaselineEnd { start }
                    | crate::slab_creation::SlabDraft::Width { start, .. } => start,
                })
            })
            .or_else(|| self.beam.map(|d| d.center()))
            .or(self.anchor)
    }
    fn reconstruct(&self, method: DrawingMethod) -> Self {
        use crate::{
            roof::RoofDraft as R,
            slab_creation::{SlabDraft, SlabGeometryMethod as S},
        };
        let mut next = Self::default();
        let start = self.start();
        next.anchor = start;
        match method {
            DrawingMethod::Boundary(true) => {
                next.points.extend(start);
                next.anchor = None;
            }
            DrawingMethod::Wall(WallGeometryMethod::Continuous | WallGeometryMethod::Polygonal) => {
                next.wall.extend(start)
            }
            DrawingMethod::Slab(S::Polygonal) => {
                if let Some(p) = start {
                    let mut d = crate::slab_creation::SlabPolygonDraft::default();
                    // The origin has already passed the accepted-node validator.
                    if d.accept_vertex(p).is_ok() {
                        next.slab_polygon = Some(d);
                    }
                }
            }
            DrawingMethod::Slab(S::RotatedRectangle) => {
                next.slab = start.map(|start| SlabDraft::BaselineEnd { start })
            }
            DrawingMethod::Beam(crate::beam_creation::BeamGeometryMethod::CenterRadius) => {
                next.beam = start.and_then(|p| crate::beam_creation::BeamArcDraft::new(p).ok());
            }
            DrawingMethod::Roof(method) => {
                // The pivot and slope side are common to every roof method.
                let base = self
                    .roof_polygon
                    .as_ref()
                    .map(|d| d.contour_start())
                    .or(self.roof);
                let (base, first) = match base {
                    Some(R::ContourEnd {
                        start,
                        end,
                        rise_left,
                        first,
                    }) => (
                        Some(R::ContourStart {
                            start,
                            end,
                            rise_left,
                        }),
                        Some(first),
                    ),
                    Some(R::RotatedContour {
                        start,
                        end,
                        rise_left,
                        rectangle,
                    }) => {
                        let first = match rectangle {
                            SlabDraft::BaselineEnd { start } | SlabDraft::Width { start, .. } => {
                                start
                            }
                        };
                        (
                            Some(R::ContourStart {
                                start,
                                end,
                                rise_left,
                            }),
                            Some(first),
                        )
                    }
                    other => (other, None),
                };
                let first = self
                    .roof_polygon
                    .as_ref()
                    .and_then(|d| d.points().first().copied())
                    .or(first);
                next.roof = base;
                next.anchor = match base {
                    Some(R::PivotEnd { start }) => Some(start),
                    _ => None,
                };
                if let Some(R::ContourStart {
                    start,
                    end,
                    rise_left,
                }) = base
                {
                    if method == crate::roof::RoofGeometryMethod::Polygonal {
                        let mut d = crate::roof_creation::RoofPolygonDraft::from_contour_start(
                            base.unwrap(),
                        )
                        .unwrap();
                        if let Some(p) = first {
                            let _ = d.accept_vertex(p);
                            next.anchor = Some(p);
                        }
                        next.roof_polygon = Some(d);
                    } else if let Some(first) = first {
                        next.anchor = Some(first);
                        next.roof = Some(
                            if method == crate::roof::RoofGeometryMethod::RotatedRectangle {
                                R::RotatedContour {
                                    start,
                                    end,
                                    rise_left,
                                    rectangle: SlabDraft::BaselineEnd { start: first },
                                }
                            } else {
                                R::ContourEnd {
                                    start,
                                    end,
                                    rise_left,
                                    first,
                                }
                            },
                        );
                    }
                }
            }
            _ => {}
        }
        next
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawingEscape {
    NotDrawing,
    CancelledDraft,
    Selected,
}

impl Tool {
    /// Exhaustive policy: new creation tools must explicitly join this contract.
    pub fn is_drawing_tool(self) -> bool {
        match self {
            Self::Select => false,
            Self::ConceptMass
            | Self::Zone
            | Self::Roof
            | Self::Beam
            | Self::Column
            | Self::Marquee
            | Self::Wall
            | Self::Slab
            | Self::Stair
            | Self::Polyline
            | Self::Door
            | Self::Object
            | Self::Window => true,
        }
    }
}

impl Editor {
    /// Discard only uncommitted construction, retaining tool and defaults.
    /// Escape dispatch separately decides whether there is input to cancel.
    pub fn cancel_drawing(&mut self) {
        self.clear_drawing_draft();
        self.refresh_tool_status();
    }

    /// Accepted input, not an allocated empty session or a hovering preview.
    pub fn drawing_input_started(&self) -> bool {
        self.anchor.is_some()
            || !self.polyline_points.is_empty()
            || !self.wall_points.is_empty()
            || self.slab_draft.is_some()
            || self.roof_draft.is_some()
            || self.beam_arc_draft.is_some()
            || self
                .slab_polygon_draft
                .as_ref()
                .is_some_and(|d| !d.points().is_empty())
            || self
                .roof_polygon_draft
                .as_ref()
                .is_some_and(|d| !d.points().is_empty())
    }

    /// The view supplies only auxiliary input (marquee or an owned modal/edit).
    /// Determine the transition before clearing drafts so one Escape has one effect.
    pub fn escape_drawing(&mut self, auxiliary_input_active: bool) -> DrawingEscape {
        if !self.tool.is_drawing_tool() {
            return DrawingEscape::NotDrawing;
        }
        if self.drawing_input_started() || auxiliary_input_active {
            self.cancel_drawing();
            DrawingEscape::CancelledDraft
        } else {
            self.set_tool(Tool::Select);
            DrawingEscape::Selected
        }
    }

    pub(crate) fn clear_drawing_draft(&mut self) {
        self.drawing_method_memory = Default::default();
        self.beam_arc_draft = None;
        self.anchor = None;
        self.clear_roof_creation();
        self.clear_slab_creation();
        self.polyline_points.clear();
        self.wall_points.clear();
    }

    pub fn drawing_method(&self) -> Option<DrawingMethod> {
        Some(match self.tool {
            Tool::Wall => DrawingMethod::Wall(self.wall_settings.geometry.geometry_method),
            Tool::Slab => DrawingMethod::Slab(self.slab_method),
            Tool::Roof => DrawingMethod::Roof(self.roof_method),
            Tool::Beam => DrawingMethod::Beam(self.beam_method),
            Tool::Zone | Tool::ConceptMass => DrawingMethod::Boundary(self.zone_polygon),
            Tool::Column => DrawingMethod::Column(self.column_two_click),
            Tool::Select
            | Tool::Marquee
            | Tool::Stair
            | Tool::Polyline
            | Tool::Door
            | Tool::Window
            | Tool::Object => return None,
        })
    }

    /// Explicit method changes preserve the origin. Returning to a method
    /// restores its accepted input; neither path commits or allocates model IDs.
    pub fn set_drawing_method(&mut self, method: DrawingMethod) -> bool {
        let Some(previous) = self.drawing_method() else {
            return false;
        };
        if std::mem::discriminant(&previous) != std::mem::discriminant(&method)
            || previous == method
        {
            return false;
        }
        let context = (
            self.document_session(),
            self.revision,
            self.story,
            self.project.plan_options.active_worksheet,
            self.tool,
        );
        if self.drawing_method_memory.context != Some(context) {
            self.drawing_method_memory = DrawingMethodMemory {
                context: Some(context),
                drafts: vec![],
            };
        }
        let active = DrawingDraft::capture(self);
        // Roof pivot input belongs to every mode. Only contour input is
        // mode-specific; do not restore an earlier pivot/slope-side phase.
        if matches!(method, DrawingMethod::Roof(_)) {
            self.drawing_method_memory.drafts.retain(|(_, d)| {
                d.roof_polygon.is_some()
                    || matches!(
                        d.roof,
                        Some(
                            crate::roof::RoofDraft::ContourEnd { .. }
                                | crate::roof::RoofDraft::RotatedContour { .. }
                        )
                    )
            });
        }
        let next = if let Some(index) = self
            .drawing_method_memory
            .drafts
            .iter()
            .position(|(m, _)| *m == method)
        {
            self.drawing_method_memory.drafts.remove(index).1
        } else {
            active.reconstruct(method)
        };
        self.drawing_method_memory
            .drafts
            .retain(|(m, _)| *m != previous);
        if self.model_input_active() {
            self.drawing_method_memory.drafts.push((previous, active));
        }
        next.install(self);
        match method {
            DrawingMethod::Wall(m) => self.wall_settings.geometry.geometry_method = m,
            DrawingMethod::Slab(m) => self.slab_method = m,
            DrawingMethod::Roof(m) => self.roof_method = m,
            DrawingMethod::Beam(m) => self.beam_method = m,
            DrawingMethod::Boundary(m) => self.zone_polygon = m,
            DrawingMethod::Column(m) => self.column_two_click = m,
        }
        self.refresh_tool_status();
        if self.tool == Tool::Beam {
            self.refresh_beam_status();
        }
        if self.tool == Tool::Roof {
            use crate::{roof::RoofDraft as R, slab_creation::SlabDraft as S};
            self.status = if self.roof_polygon_draft.is_some() {
                "Roof · Click the next polygon node"
            } else {
                match self.roof_draft {
                    Some(R::PivotEnd { .. }) => "Roof · Click the pivot line end",
                    Some(R::RiseSide { .. }) => "Roof · Click the slope side",
                    Some(R::ContourStart { .. }) => "Roof · Click the first rectangle corner",
                    Some(R::ContourEnd { .. }) => "Roof · Click the opposite rectangle corner",
                    Some(R::RotatedContour {
                        rectangle: S::BaselineEnd { .. },
                        ..
                    }) => "Roof · Click the rotation baseline end",
                    Some(R::RotatedContour {
                        rectangle: S::Width { .. },
                        ..
                    }) => "Roof · Click the perpendicular width",
                    None => "Roof · Click the pivot line start",
                }
            }
            .into();
        }
        true
    }

    pub fn backtrack_drawing(&mut self) -> DrawingBacktrack {
        let changed = match self.tool {
            Tool::Wall => {
                let active = self.wall_draft_active();
                match self.wall_settings.geometry.geometry_method {
                    WallGeometryMethod::Continuous | WallGeometryMethod::Polygonal => {
                        backtrack_point(&mut self.wall_points);
                        self.anchor = self.wall_points.last().copied();
                    }
                    WallGeometryMethod::Single | WallGeometryMethod::Rectangular => {
                        self.wall_points.clear();
                        self.anchor = None;
                    }
                }
                active
            }
            Tool::Polyline => backtrack_point(&mut self.polyline_points),
            Tool::Slab => {
                if let Some(draft) = self.slab_polygon_draft.as_mut() {
                    let changed = draft.backtrack();
                    self.anchor = draft.points().last().copied();
                    if self.anchor.is_none() {
                        self.slab_polygon_draft = None;
                    }
                    changed
                } else {
                    // A rectangle is one atomic construction, including its
                    // rotation baseline. This is not a polygon-node stack.
                    let changed = self.slab_draft.take().is_some();
                    self.anchor.take().is_some() || changed
                }
            }
            Tool::Roof => {
                if let Some(draft) = self.roof_polygon_draft.as_mut() {
                    let changed = draft.backtrack();
                    self.anchor = draft.points().last().copied();
                    if self.anchor.is_none() {
                        self.clear_roof_creation();
                        true
                    } else {
                        changed
                    }
                } else {
                    let changed = self.clear_roof_creation();
                    self.anchor.take().is_some() || changed
                }
            }
            Tool::ConceptMass | Tool::Zone => {
                if self.zone_polygon {
                    backtrack_point(&mut self.polyline_points)
                } else {
                    self.anchor.take().is_some()
                }
            }
            Tool::Beam => {
                // Retract the unfinished arc as a construction, not a model
                // element or a sample in its derived sweep preview.
                let changed = self.beam_arc_draft.take().is_some();
                self.anchor.take().is_some() || changed
            }
            Tool::Stair => self.anchor.take().is_some(),
            Tool::Column if self.column_two_click => self.anchor.take().is_some(),
            _ => return DrawingBacktrack::NotDrawing,
        };
        if changed && !self.model_input_active() {
            self.drawing_method_memory = Default::default();
        }
        self.status = match self.tool {
            Tool::Wall => self.wall_settings.geometry.geometry_method.status_key(),
            Tool::Slab => self.slab_method.status_key(),
            Tool::Roof => if self.roof_polygon_draft.is_some() {
                "Roof · Click the next polygon node"
            } else { "Roof · Click the pivot line start" },
            Tool::Polyline => "Polyline · Click start, left-click nodes, right-click to finish · click start to close",
            Tool::Zone => "Space · Draw a rectangle or polygon",
            Tool::ConceptMass => "Concept mass · Draw a rectangle or polygon",
            Tool::Column => "Column · Click the base axis point",
            Tool::Stair => "Stair · Set parameters, then click run start and end",
            Tool::Beam => { self.refresh_beam_status(); return if changed { DrawingBacktrack::Changed } else { DrawingBacktrack::Empty }; }
            _ => unreachable!(),
        }.into();
        if changed {
            DrawingBacktrack::Changed
        } else {
            DrawingBacktrack::Empty
        }
    }
}
