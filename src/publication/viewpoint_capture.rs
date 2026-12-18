//! Pure engineering-viewpoint capture into publication scenes. Reads the
//! authoritative project only; each derivation is a one-shot product and
//! never a second editable model.
use super::*;
use crate::model::{Point, Project, Shape};
use crate::viewpoint_projections::{
    self as vp, DerivedDetailSnapshot, DerivedProjection2D, ProjectedEdgeRole,
};

/// Architectural drawing layers for vertical projections (Section / Elevation
/// / Interior Elevation), painted bottom-up.
const CUT_FILL_RGB: [u8; 3] = [214, 214, 214];
/// Hairline stroke in the fill's own colour closes sub-pixel seams between
/// adjacent cap triangles without reading as an outline.
const CUT_FILL_STROKE_MM: f64 = 0.05;
const LEVEL_LINE_RGB: [u8; 3] = [150, 150, 150];
const LEVEL_LINE_WIDTH_MM: f64 = 0.10;
const LEVEL_TEXT_RGB: [u8; 3] = [90, 90, 90];
const BACKGROUND_LINE_RGB: [u8; 3] = [55, 55, 55];
const BACKGROUND_LINE_WIDTH_MM: f64 = 0.13;
const CUT_LINE_RGB: [u8; 3] = [15, 15, 15];
const CUT_LINE_WIDTH_MM: f64 = 0.35;
/// Paper font height for level annotations; converted to model metres by scale.
const LEVEL_TEXT_PAPER_MM: f64 = 2.5;

enum DerivedContent {
    Projection(DerivedProjection2D),
    Detail {
        snapshot: DerivedDetailSnapshot,
        crop_m: [f64; 4],
    },
}

fn resolve_marker<'a>(
    project: &'a Project,
    id: u64,
    marker_id: Option<u64>,
) -> Result<&'a crate::viewpoint_projections::InteriorElevationMarker, String> {
    let marker_id =
        marker_id.ok_or("Interior Elevation layout requires a marker_id alongside the group id")?;
    let group = project
        .drawings
        .viewpoints
        .interior_elevations
        .iter()
        .find(|g| g.id == id)
        .ok_or("Interior Elevation group is missing")?;
    group
        .markers
        .iter()
        .find(|m| m.id == marker_id)
        .ok_or("Interior Elevation marker is missing".to_string())
}

fn derive_content(
    project: &Project,
    viewpoint_kind: LayoutViewpointKind,
    id: u64,
    marker_id: Option<u64>,
) -> Result<DerivedContent, String> {
    let vps = &project.drawings.viewpoints;
    match viewpoint_kind {
        LayoutViewpointKind::Section => {
            let item = vps
                .sections
                .iter()
                .find(|s| s.id == id)
                .ok_or("Section viewpoint is missing")?;
            Ok(DerivedContent::Projection(vp::derive_section(
                project, item,
            )?))
        }
        LayoutViewpointKind::Elevation => {
            let item = vps
                .elevations
                .iter()
                .find(|e| e.id == id)
                .ok_or("Elevation viewpoint is missing")?;
            Ok(DerivedContent::Projection(vp::derive_elevation(
                project, item,
            )?))
        }
        LayoutViewpointKind::InteriorElevation => {
            let marker = resolve_marker(project, id, marker_id)?;
            Ok(DerivedContent::Projection(
                vp::derive_interior_elevation_marker(project, marker)?,
            ))
        }
        LayoutViewpointKind::Detail => {
            let item = vps
                .details
                .iter()
                .find(|d| d.id == id)
                .ok_or("Detail viewpoint is missing")?;
            let snapshot = vp::derive_detail(project, item)?;
            let crop_m = match &item.mode {
                crate::viewpoint_projections::DetailMode::DerivedPlan { crop_m, .. } => *crop_m,
                crate::viewpoint_projections::DetailMode::Independent { .. } => {
                    return Err(
                        "Independent details carry no derived plan geometry yet; publish a derived-plan detail"
                            .into(),
                    )
                }
            };
            Ok(DerivedContent::Detail { snapshot, crop_m })
        }
        LayoutViewpointKind::Document3d => {
            let item = vps
                .documents_3d
                .iter()
                .find(|d| d.id == id)
                .ok_or("3D Document viewpoint is missing")?;
            Ok(DerivedContent::Projection(vp::derive_document_3d(
                project, item,
            )?))
        }
    }
}

fn derived_fingerprint(derived: &DerivedContent) -> &str {
    match derived {
        DerivedContent::Projection(p) => &p.source_hash,
        DerivedContent::Detail { snapshot, .. } => &snapshot.source_hash,
    }
}

/// Source fingerprint of one viewpoint layout source: the viewpoint's own
/// derivation hash, the pinned crop/scale and the participating story level
/// snapshot. Any model, story or layout-source change marks the layout stale.
pub fn source_hash(project: &Project, source: &LayoutSource) -> Result<String, String> {
    let LayoutSource::Viewpoint {
        viewpoint_kind,
        id,
        marker_id,
        crop_m,
        scale,
    } = source
    else {
        return Err("Viewpoint source hash requires a viewpoint source".into());
    };
    let derived = derive_content(project, *viewpoint_kind, *id, *marker_id)?;
    let stories: Vec<(u32, &str, f64)> = project
        .stories
        .iter()
        .map(|s| (s.id, s.name.as_str(), s.elevation))
        .collect();
    let mut value = json!({
        "viewpoint_capture_version": 1,
        "derived_source_sha256": derived_fingerprint(&derived),
        "viewpoint_kind": viewpoint_kind,
        "id": id,
        "marker_id": marker_id,
        "crop_m": crop_m,
        "scale": scale,
        "stories": stories,
    });
    let grid_signature = grid_annotation_signature(project);
    if !grid_signature.is_empty() {
        value["grid_elements"] = json!(grid_signature);
    }
    hash(&value)
}

fn level_label(elevation: f64) -> String {
    if elevation.abs() < 5e-4 {
        "±0.000".into()
    } else {
        format!("{elevation:+.3} m")
    }
}

/// Horizontal coordinate frame shared by a vertical projection and its grid
/// annotations. `u` is the drawing horizontal coordinate (`origin + u*ux`).
#[derive(Clone, Copy, Debug)]
pub struct VerticalGridFrame {
    origin: Point,
    ux: Point,
    len: f64,
}
impl VerticalGridFrame {
    pub fn new(start: Point, end: Point) -> Option<Self> {
        let len = start.distance(end);
        if !len.is_finite() || len <= 1e-9 {
            return None;
        }
        Some(Self {
            origin: start,
            ux: Point::new((end.x - start.x) / len, (end.y - start.y) / len),
            len,
        })
    }
    /// A grid axis appears as a vertical line when its projected two endpoints
    /// coincide in `u` (the axis runs along the view direction). The drawing
    /// baseline position is irrelevant: auto elevation bounds expand past the
    /// endpoints of a structural grid, so an intersection test would hide it.
    fn grid_u(&self, start: Point, end: Point) -> Option<f64> {
        let s = (start.x - self.origin.x) * self.ux.x + (start.y - self.origin.y) * self.ux.y;
        let e = (end.x - self.origin.x) * self.ux.x + (end.y - self.origin.y) * self.ux.y;
        let length = start.distance(end);
        if !length.is_finite() || (e - s).abs() > 1e-6 * length.max(1.) {
            return None;
        }
        let u = (s + e) * 0.5;
        (u.is_finite() && u >= -1e-9 && u <= self.len + 1e-9).then_some(u.clamp(0., self.len))
    }
}

fn circle_ring(center: [f64; 2], radius: f64) -> Vec<[f64; 2]> {
    let count = 48usize;
    let mut ring = Vec::with_capacity(count + 1);
    for i in 0..count {
        let angle = std::f64::consts::TAU * i as f64 / count as f64;
        ring.push([
            center[0] + radius * angle.cos(),
            center[1] + radius * angle.sin(),
        ]);
    }
    ring.push(ring[0]);
    ring
}

fn add_vertical_grid_annotations(
    primitives: &mut Vec<Primitive>,
    project: &Project,
    frame: &VerticalGridFrame,
    crop: [f64; 4],
    scale: u32,
) {
    let height = crop[3] - crop[1];
    for element in &project.elements {
        let Shape::Drafting { spec } = &element.shape else {
            continue;
        };
        let crate::drafting::DraftingGeometry::GridElement { spec: grid } = &spec.geometry else {
            continue;
        };
        let Some(u) = frame.grid_u(grid.start, grid.end) else {
            continue;
        };
        if u < crop[0] || u > crop[2] {
            continue;
        }
        let radius = grid.radius_m;
        if radius <= 0. || !radius.is_finite() || height <= 2. * radius {
            continue;
        }
        let bottom_z = crop[1] + radius;
        let top_z = crop[3] - radius;
        // Stop the axis line at the marker circle edges (bottom circle top edge,
        // top circle lower edge) so it never draws through the bubble interior.
        let axis_lo = bottom_z + radius;
        let axis_hi = top_z - radius;
        let mut rings = if axis_hi > axis_lo {
            match grid.line_pattern {
                crate::grid_element::GridLinePattern::Solid => {
                    vec![vec![[u, axis_lo], [u, axis_hi]]]
                }
                crate::grid_element::GridLinePattern::DashDot => {
                    let a = Point::new(u, axis_lo);
                    let b = Point::new(u, axis_hi);
                    crate::grid_element::dash_dot_segment(a, b, scale)
                        .into_iter()
                        .map(|path| path.into_iter().map(|p| [p.x, p.y]).collect())
                        .collect()
                }
            }
        } else {
            Vec::new()
        };
        rings.push(circle_ring([u, bottom_z], radius));
        rings.push(circle_ring([u, top_z], radius));
        if rings.is_empty() {
            continue;
        }
        primitives.push(Primitive::Path {
            rings,
            closed: false,
            line_rgb: spec.style.line_rgb,
            line_width_mm: spec.style.line_width_mm,
            fill_rgb: None,
            clip_polygon_m: None,
        });
        for z in [bottom_z, top_z] {
            primitives.push(Primitive::Text {
                position_m: [u, z],
                text: grid.label.clone(),
                height_m: grid.text_height_m,
                angle_degrees: 0.,
                width_factor: 1.,
                anchor: crate::annotation::TextAnchor::Center,
                color: spec.style.line_rgb,
                clip_polygon_m: None,
            });
        }
    }
}

fn grid_annotation_signature(project: &Project) -> Vec<serde_json::Value> {
    project
        .elements
        .iter()
        .filter_map(|element| {
            let Shape::Drafting { spec } = &element.shape else {
                return None;
            };
            let crate::drafting::DraftingGeometry::GridElement { spec: grid } = &spec.geometry
            else {
                return None;
            };
            Some(json!({
                "id": element.id,
                "story": element.story,
                "spec": grid,
                "style": spec.style,
            }))
        })
        .collect()
}

fn saved_grid_frame(
    project: &Project,
    viewpoint_kind: LayoutViewpointKind,
    id: u64,
    marker_id: Option<u64>,
) -> Option<VerticalGridFrame> {
    let vps = &project.drawings.viewpoints;
    match viewpoint_kind {
        LayoutViewpointKind::Section => vps
            .sections
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| VerticalGridFrame::new(item.spec.start, item.spec.end)),
        LayoutViewpointKind::Elevation => vps
            .elevations
            .iter()
            .find(|item| item.id == id)
            .and_then(|item| VerticalGridFrame::new(item.spec.start, item.spec.end)),
        LayoutViewpointKind::InteriorElevation => resolve_marker(project, id, marker_id)
            .ok()
            .and_then(|marker| VerticalGridFrame::new(marker.start, marker.end)),
        _ => None,
    }
}

/// Conservative model-space width of one level label: CJK glyphs are one em
/// wide, ASCII glyphs narrower, plus half an em of trailing padding so the
/// label never touches the right crop edge.
fn label_width_m(text: &str, height_m: f64) -> f64 {
    let em: f64 = text
        .chars()
        .map(|c| match c {
            ' ' => 0.35,
            c if c.is_ascii() => 0.65,
            _ => 1.0,
        })
        .sum();
    em * height_m + height_m * 0.5
}

/// Width of the right-hand reserved zone inside the crop that keeps every
/// story label fully inside the sheet clip.
fn level_label_zone_m(project: &Project, height_m: f64) -> f64 {
    project
        .stories
        .iter()
        .map(|story| {
            label_width_m(
                &format!("{} {}", story.name, level_label(story.elevation)),
                height_m,
            )
        })
        .fold(height_m * 4., f64::max)
}

fn include_point(bounds: &mut [f64; 4], p: [f64; 2]) {
    bounds[0] = bounds[0].min(p[0]);
    bounds[1] = bounds[1].min(p[1]);
    bounds[2] = bounds[2].max(p[0]);
    bounds[3] = bounds[3].max(p[1]);
}

fn projection_bounds(
    projection: &DerivedProjection2D,
    crop: [f64; 4],
    text_width_m: f64,
) -> [f64; 4] {
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for edge in &projection.edges {
        include_point(&mut bounds, edge.start);
        include_point(&mut bounds, edge.end);
    }
    for fill in &projection.cut_fills {
        for ring in &fill.rings {
            for p in ring.iter() {
                include_point(&mut bounds, *p);
            }
        }
    }
    if bounds.iter().any(|v| !v.is_finite()) {
        return crop;
    }
    let margin = ((bounds[2] - bounds[0]).max(bounds[3] - bounds[1]) * 0.02).max(0.1);
    [
        bounds[0] - margin,
        bounds[1] - margin,
        bounds[2] + margin + text_width_m,
        bounds[3] + margin + text_width_m * 0.5,
    ]
}

/// Build the architectural drawing scene for one saved engineering viewpoint source.
pub fn capture(project: &Project, source: &LayoutSource) -> Result<Scene, String> {
    let LayoutSource::Viewpoint {
        viewpoint_kind,
        id,
        marker_id,
        crop_m,
        scale,
    } = source
    else {
        return Err("Viewpoint capture requires a viewpoint source".into());
    };
    if !(1..=10_000).contains(scale) {
        return Err("Viewpoint layout scale denominator must be in 1..10000".into());
    }
    if let Some(c) = crop_m
        && (c.iter().any(|v| !v.is_finite()) || c[2] - c[0] < 1e-6 || c[3] - c[1] < 1e-6)
    {
        return Err("Viewpoint layout crop must be finite with a positive span".into());
    }
    let derived = derive_content(project, *viewpoint_kind, *id, *marker_id)?;
    let mut source_value = json!({
        "viewpoint_capture_version": 1,
        "derived_source_sha256": derived_fingerprint(&derived),
        "viewpoint_kind": viewpoint_kind,
        "id": id,
        "marker_id": marker_id,
        "crop_m": crop_m,
        "scale": scale,
        "stories": project
            .stories
            .iter()
            .map(|s| (s.id, s.name.as_str(), s.elevation))
            .collect::<Vec<(u32, &str, f64)>>(),
    });
    let grid_signature = grid_annotation_signature(project);
    if !grid_signature.is_empty() {
        source_value["grid_elements"] = json!(grid_signature);
    }
    let source_sha256 = hash(&source_value)?;
    let grid_frame = saved_grid_frame(project, *viewpoint_kind, *id, *marker_id);
    match &derived {
        DerivedContent::Projection(projection) => capture_projection_scene(
            project,
            *viewpoint_kind,
            projection,
            source_sha256,
            *crop_m,
            *scale,
            grid_frame.as_ref(),
        ),
        DerivedContent::Detail {
            snapshot,
            crop_m: detail_crop,
        } => {
            let effective_crop = crop_m.unwrap_or(*detail_crop);
            // Derived detail paths are flat [p0, p1, p2, p3, ...] point lists
            // of independent segments. Each pair becomes its own two-point
            // ring so no pen stroke bridges separate segments.
            let segments: Vec<Vec<[f64; 2]>> = snapshot
                .paths
                .iter()
                .flat_map(|path| path.chunks_exact(2).map(|pair| vec![pair[0], pair[1]]))
                .collect();
            if segments.is_empty() {
                return Err("Detail has no publishable derived content".into());
            }
            let mut primitives = Vec::new();
            primitives.push(Primitive::Path {
                rings: segments,
                closed: false,
                line_rgb: BACKGROUND_LINE_RGB,
                line_width_mm: BACKGROUND_LINE_WIDTH_MM,
                fill_rgb: None,
                clip_polygon_m: None,
            });
            let scene = Scene {
                crop_m: effective_crop,
                scale: *scale,
                source_sha256,
                primitives,
                warnings: Vec::new(),
                footer: None,
            };
            scene.validate()?;
            Ok(scene)
        }
    }
}

/// Capture a pre-derived projection for a caller-owned view snapshot. This is
/// the same scene builder as `capture`, but it takes a one-shot projection
/// instead of looking up a saved viewpoint in the project. It is read-only:
/// no viewpoint record is inserted, edited or persisted.
pub fn capture_projection(
    project: &Project,
    viewpoint_kind: LayoutViewpointKind,
    projection: &DerivedProjection2D,
    crop_m: Option<[f64; 4]>,
    scale: u32,
    grid_frame: Option<&VerticalGridFrame>,
) -> Result<Scene, String> {
    if !matches!(
        viewpoint_kind,
        LayoutViewpointKind::Section
            | LayoutViewpointKind::Elevation
            | LayoutViewpointKind::Document3d
    ) {
        return Err(
            "View snapshot projection capture expects section, elevation or document_3d".into(),
        );
    }
    if !(1..=10_000).contains(&scale) {
        return Err("View snapshot scale denominator must be in 1..10000".into());
    }
    if let Some(c) = crop_m
        && (c.iter().any(|v| !v.is_finite()) || c[2] - c[0] < 1e-6 || c[3] - c[1] < 1e-6)
    {
        return Err("View snapshot crop must be finite with a positive span".into());
    }
    let mut source_value = json!({
        "view_snapshot_capture_version": 1,
        "viewpoint_kind": viewpoint_kind,
        "derived_source_sha256": projection.source_hash,
        "crop_m": crop_m,
        "scale": scale,
        "stories": project
            .stories
            .iter()
            .map(|s| (s.id, s.name.as_str(), s.elevation))
            .collect::<Vec<(u32, &str, f64)>>(),
    });
    let grid_signature = grid_annotation_signature(project);
    if !grid_signature.is_empty() {
        source_value["grid_elements"] = json!(grid_signature);
    }
    let source_sha256 = hash(&source_value)?;
    capture_projection_scene(
        project,
        viewpoint_kind,
        projection,
        source_sha256,
        crop_m,
        scale,
        grid_frame,
    )
}

fn capture_projection_scene(
    project: &Project,
    viewpoint_kind: LayoutViewpointKind,
    projection: &DerivedProjection2D,
    source_sha256: String,
    crop_m: Option<[f64; 4]>,
    scale: u32,
    grid_frame: Option<&VerticalGridFrame>,
) -> Result<Scene, String> {
    let text_height_m = LEVEL_TEXT_PAPER_MM * f64::from(scale) / 1000.;
    let mut primitives: Vec<Primitive> = Vec::new();
    let with_levels = matches!(
        viewpoint_kind,
        LayoutViewpointKind::Section
            | LayoutViewpointKind::Elevation
            | LayoutViewpointKind::InteriorElevation
    );
    let with_cut = viewpoint_kind == LayoutViewpointKind::Section;
    // Default crop from the real projected content, extended by a safe margin
    // so level annotations stay on the sheet.
    let text_width_m = if with_levels {
        level_label_zone_m(project, text_height_m)
    } else {
        0.
    };
    let mut effective_crop = crop_m.unwrap_or_else(|| {
        let fallback = [0., 0., text_width_m.max(0.1), 0.1];
        projection_bounds(projection, fallback, text_width_m)
    });
    if crop_m.is_none()
        && let Some(frame) = grid_frame
    {
        // Automatic framing must include every printable vertical axis and its
        // marker circles. An explicit user crop is never silently enlarged.
        let mut max_radius = 0.0_f64;
        let mut max_u = f64::NEG_INFINITY;
        for element in &project.elements {
            let Shape::Drafting { spec } = &element.shape else {
                continue;
            };
            let crate::drafting::DraftingGeometry::GridElement { spec: grid } = &spec.geometry
            else {
                continue;
            };
            if let Some(u) = frame.grid_u(grid.start, grid.end) {
                max_radius = max_radius.max(grid.radius_m);
                max_u = max_u.max(u);
                effective_crop[0] = effective_crop[0].min(u - grid.radius_m);
                effective_crop[2] = effective_crop[2].max(u + grid.radius_m);
            }
        }
        if max_u.is_finite() && text_width_m > 0. {
            // Story labels live in the right-hand reserve. Keep that reserve
            // completely to the right of the last grid axis, otherwise the
            // vertical point-dash line would strike through the label text.
            effective_crop[2] = effective_crop[2].max(max_u + max_radius + 0.05 + text_width_m);
        }
        // Keep the top/bottom marker bubbles clear of horizontal story datum
        // lines. Move the automatic crop outward until every bubble lies
        // wholly above or below the story lines it would otherwise touch.
        if max_radius > 0. {
            let gap = 0.05;
            for _ in 0..16 {
                let mut changed = false;
                for story in &project.stories {
                    let z = story.elevation;
                    if z <= effective_crop[1] || z >= effective_crop[3] {
                        continue;
                    }
                    let bottom_center = effective_crop[1] + max_radius;
                    if (z - bottom_center).abs() < max_radius + gap - 1e-9 {
                        effective_crop[1] = z - 2. * max_radius - gap;
                        changed = true;
                    }
                    let top_center = effective_crop[3] - max_radius;
                    if (top_center - z).abs() < max_radius + gap - 1e-9 {
                        effective_crop[3] = z + 2. * max_radius + gap;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }
    }
    // 1. Section cut fills (bottom layer).
    if with_cut {
        for fill in &projection.cut_fills {
            for ring in &fill.rings {
                if ring.len() < 3 {
                    continue;
                }
                primitives.push(Primitive::Path {
                    rings: vec![ring.clone()],
                    closed: true,
                    line_rgb: CUT_FILL_RGB,
                    line_width_mm: CUT_FILL_STROKE_MM,
                    fill_rgb: Some(CUT_FILL_RGB),
                    clip_polygon_m: None,
                });
            }
        }
    }
    // 2. Story level datum lines and labels.
    if with_levels {
        for story in &project.stories {
            if story.elevation < effective_crop[1] - 1e-9
                || story.elevation > effective_crop[3] + 1e-9
            {
                continue;
            }
            primitives.push(Primitive::Path {
                rings: vec![vec![
                    [effective_crop[0], story.elevation],
                    [effective_crop[2], story.elevation],
                ]],
                closed: false,
                line_rgb: LEVEL_LINE_RGB,
                line_width_mm: LEVEL_LINE_WIDTH_MM,
                fill_rgb: None,
                clip_polygon_m: None,
            });
            // Level labels live in the reserved right-hand zone inside the
            // crop, slightly above their datum line so the sheet clip never
            // cuts them away.
            let text_x = (effective_crop[2] - text_width_m).max(effective_crop[0]);
            let text_y = (story.elevation + text_height_m * 0.25)
                .min(effective_crop[3] - text_height_m * 1.05);
            primitives.push(Primitive::Text {
                position_m: [text_x, text_y],
                text: format!("{} {}", story.name, level_label(story.elevation)),
                height_m: text_height_m,
                angle_degrees: 0.,
                width_factor: 1.,
                anchor: crate::annotation::TextAnchor::LeftBottom,
                color: LEVEL_TEXT_RGB,
                clip_polygon_m: None,
            });
        }
    }
    if let Some(frame) = grid_frame {
        add_vertical_grid_annotations(&mut primitives, project, frame, effective_crop, scale);
    }
    // 3. HLR background edges.
    let background: Vec<Vec<[f64; 2]>> = projection
        .edges
        .iter()
        .filter(|e| e.role == ProjectedEdgeRole::Background)
        .map(|e| vec![e.start, e.end])
        .collect();
    if !background.is_empty() {
        primitives.push(Primitive::Path {
            rings: background,
            closed: false,
            line_rgb: BACKGROUND_LINE_RGB,
            line_width_mm: BACKGROUND_LINE_WIDTH_MM,
            fill_rgb: None,
            clip_polygon_m: None,
        });
    }
    // 4. Heavy cut outline (Section only, top layer).
    if with_cut {
        let cut: Vec<Vec<[f64; 2]>> = projection
            .edges
            .iter()
            .filter(|e| e.role == ProjectedEdgeRole::Cut)
            .map(|e| vec![e.start, e.end])
            .collect();
        if !cut.is_empty() {
            primitives.push(Primitive::Path {
                rings: cut,
                closed: false,
                line_rgb: CUT_LINE_RGB,
                line_width_mm: CUT_LINE_WIDTH_MM,
                fill_rgb: None,
                clip_polygon_m: None,
            });
        }
    }
    if primitives.is_empty() {
        return Err("Viewpoint has no publishable derived content".into());
    }
    let scene = Scene {
        crop_m: effective_crop,
        scale,
        source_sha256,
        primitives,
        warnings: projection.warnings.clone(),
        footer: None,
    };
    scene.validate()?;
    Ok(scene)
}
