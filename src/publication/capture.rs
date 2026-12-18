//! Pure saved-view capture. Reads already admitted CAD data only; never loads
//! assets, saves a project, refreshes a link, or executes a renderer during IO.
use super::*;
use crate::{
    derivation_cache::{DerivationCache, GeometrySource},
    drafting::DraftingGeometry,
    model::{Element, Point, Shape},
};

pub fn project_to_view(point: Point, orientation_degrees: f64) -> [f64; 2] {
    let (sin, cos) = orientation_degrees.to_radians().sin_cos();
    [point.x * cos - point.y * sin, point.x * sin + point.y * cos]
}
pub(super) fn validate_source(project: &Project, view: &SavedView) -> Result<(), String> {
    view.validate()?;
    if !project.stories.iter().any(|s| s.id == view.story) {
        return Err("Saved view source story is missing".into());
    }
    if view
        .worksheet
        .is_some_and(|id| !project.drawings.worksheet_exists(id))
    {
        return Err("Saved view source worksheet is missing".into());
    }
    if view
        .plan_options
        .active_design_option
        .is_some_and(|id| project.design_options.name(id).is_none())
    {
        return Err("Saved view design option is missing".into());
    }
    if view
        .layer_states
        .iter()
        .any(|state| !project.layers.layers.iter().any(|l| l.id == state.id))
    {
        return Err("Saved view references a removed layer; redefine the view".into());
    }
    Ok(())
}

fn effective_layers(project: &Project, view: &SavedView) -> crate::layers::LayerDocument {
    let mut layers = project.layers.clone();
    for layer in &mut layers.layers {
        if let Some(state) = view.layer_states.iter().find(|s| s.id == layer.id) {
            layer.status.visible = state.visible;
            layer.status.locked = state.locked;
            layer.status.solid_3d = state.solid_3d;
            layer.group = state.group;
        }
    }
    layers
}
fn effective_options(view: &SavedView) -> PlanOptions {
    let mut options = view.plan_options.clone();
    options.active_worksheet = view.worksheet;
    options
}
fn visible_elements<'a>(project: &'a Project, view: &SavedView) -> Vec<&'a Element> {
    let options = effective_options(view);
    let layers = effective_layers(project, view);
    project
        .elements
        .iter()
        .filter(|e| {
            crate::geometry::element_on_plan_story(project, e, view.story)
                && options.element_visible(e, &layers)
        })
        .collect()
}
/// Source fingerprint intentionally excludes names/IDs of publication records
/// and the current viewport. It includes visible authored geometry, saved view
/// settings, render dependencies and admitted CAD identities, not other layouts.
pub fn source_hash(project: &Project, view: &SavedView) -> Result<String, String> {
    validate_source(project, view)?;
    image_guard(project, view)?;
    // Hidden hosts and neighbours can still determine visible wall joins.
    // The shared wall context and host-opening index do not partition by
    // worksheet. Retain those dependencies even outside the saved scope.
    let elements: Vec<_> = project
        .elements
        .iter()
        .filter(|e| {
            matches!(e.shape, Shape::Wall { .. } | Shape::Opening { .. })
                || e.worksheet == view.worksheet
                    && (e.story == view.story
                        || matches!(
                            e.shape,
                            Shape::Column {
                                inclination: Some(_),
                                ..
                            }
                        ))
        })
        .collect();
    let underlays: Vec<_> = project
        .drawings
        .cad_underlays
        .iter()
        .filter(|u| u.visible_in_plan(view.worksheet))
        .collect();
    let mut sources = Vec::new();
    for underlay in &underlays {
        let source = project
            .drawings
            .cad_sources
            .iter()
            .find(|s| s.id == underlay.source)
            .ok_or("Saved view CAD source is missing")?;
        if source.data.is_none() {
            return Err(format!(
                "CAD source {} has not been loaded; open or repair it before capture",
                source.id
            ));
        }
        sources.push(json!({"id":source.id,"original":source.original.sha256,"parsed":source.parsed.sha256,"report":source.report}));
    }
    // References are expanded into authoritative elements by the existing adapter.
    // ReferenceInstance contains placement/element IDs, not filesystem paths.
    // Visible rasters are rejected above; invisible pages are not dependencies.
    // In particular, portable-save asset relocation must not change this hash.
    // All story/layer definitions are small geometry dependencies (e.g. column
    // cut range and wall intersection groups), not a copy of a project model.
    hash(
        &json!({"capture_version":1,"story":view.story,"worksheet":view.worksheet,"crop_m":view.crop_m,"scale":view.scale,"options":view.plan_options,"saved_layers":view.layer_states,"effective_layers":effective_layers(project,view).layers,"stories":project.stories,"elements":elements,"underlays":underlays,"sources":sources,"display_order":project.edit_state.display_order,"external_display_order":project.drawings.external_display_order,"references":project.drawings.reference_instances}),
    )
}

fn image_guard(project: &Project, view: &SavedView) -> Result<(), String> {
    for page in &project.drawings.pages {
        let shown = page
            .placement
            .as_ref()
            .map_or(view.worksheet == Some(page.id), |p| {
                p.visible
                    && p.worksheet == view.worksheet
                    && (p.worksheet.is_some() || p.story == view.story)
            });
        if shown {
            return Err(format!(
                "Raster drawing {} is visible: raster publication is not supported in this stage; hide it explicitly or choose another view",
                page.id
            ));
        }
    }
    Ok(())
}
fn path(
    view: &SavedView,
    rings: Vec<Vec<Point>>,
    closed: bool,
    line_rgb: [u8; 3],
    line_width_mm: f64,
    fill_rgb: Option<[u8; 3]>,
) -> Primitive {
    Primitive::Path {
        rings: rings
            .into_iter()
            .map(|r| {
                r.into_iter()
                    .map(|p| project_to_view(p, view.plan_options.orientation_degrees))
                    .collect()
            })
            .collect(),
        closed,
        line_rgb,
        line_width_mm,
        fill_rgb,
        clip_polygon_m: None,
    }
}
fn diagnostic(error: crate::derived_geometry::GeometryDiagnostic) -> String {
    format!(
        "Publication geometry {} ({}): {}",
        error.element_id, error.code, error.message
    )
}
fn add_warning(warnings: &mut Vec<String>, message: &str) {
    if !warnings.iter().any(|w| w == message) {
        warnings.push(message.into());
    }
}

pub fn capture(project: &Project, view: &SavedView) -> Result<Scene, String> {
    validate_source(project, view)?;
    image_guard(project, view)?;
    let source_sha256 = source_hash(project, view)?;
    // Explicit capture boundary only. A temporary immutable projection supplies
    // the saved options to existing geometry routines; no live state is changed.
    let mut projected = project.clone();
    projected.plan_options = effective_options(view);
    projected.layers = effective_layers(project, view);
    let visible = visible_elements(&projected, view);
    let ids: Vec<_> = visible.iter().map(|e| e.id).collect();
    let mut cache = DerivationCache::default();
    let mut read = cache.read(&projected, 0, 0).map_err(diagnostic)?;
    let batch = read.batch(&ids, Some(view.story));
    let mut groups: Vec<(u8, u8, Vec<Primitive>)> = Vec::new();
    let mut warnings = vec!["Plan output uses saved native 2D display rules; 3D cutaway/render settings are stored but do not affect this plan. Selection handles, grid and temporary trace previews are not published.".into()];
    let options = &projected.plan_options;
    let pen = options.pen_set.palette();
    let walls: Vec<_> = projected
        .elements
        .iter()
        .filter(|e| {
            e.story == view.story
                && e.worksheet == view.worksheet
                && matches!(e.shape, Shape::Wall { .. })
                && e.wall_contour.is_none()
        })
        .collect();
    let footprints = batch.context(view.story).ok().map(|c| &c.joined_footprints);
    let polygons: Vec<_> = walls
        .iter()
        .map(|w| {
            footprints
                .and_then(|p| p.get(&w.id))
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let mut outlines = std::collections::BTreeMap::<u64, Vec<(Point, Point)>>::new();
    for (index, a, b) in crate::geometry::wall_polygon_outline_segments_by_wall(&polygons) {
        outlines.entry(walls[index].id).or_default().push((a, b));
    }
    for e in visible {
        let Some(style) = options.style_for(e, pen, &projected.layers) else {
            continue;
        };
        let handle = batch.source(e.id).map_err(diagnostic)?;
        let mut primitives = Vec::new();
        match handle.source.as_ref() {
            GeometrySource::Polyline(g) => primitives.push(path(
                view,
                vec![g.geometry.plan_path.clone()],
                false,
                style.line,
                style.line_width_mm,
                None,
            )),
            GeometrySource::ConceptMass(g) | GeometrySource::Zone(g) | GeometrySource::Slab(g) => {
                primitives.push(path(
                    view,
                    g.plan_paths.clone(),
                    true,
                    style.line,
                    style.line_width_mm,
                    style.fill,
                ));
                if let Shape::ConceptMass { spec } = &e.shape
                    && (spec.polyhedron.is_some() || !spec.deformation.is_empty())
                {
                    for [a, b] in &g.edges {
                        if a.x != b.x || a.y != b.y {
                            primitives.push(path(
                                view,
                                vec![vec![Point::new(a.x, a.y), Point::new(b.x, b.y)]],
                                false,
                                style.line,
                                style.line_width_mm,
                                None,
                            ));
                        }
                    }
                    add_warning(
                        &mut warnings,
                        "Edited concept masses use the shared plan silhouette and projected face edges, not a newly computed floor-plan cut.",
                    );
                }
                if let Shape::Zone { spec } = &e.shape {
                    groups.push((
                        crate::display_order::zone_label_level(&projected, e),
                        5,
                        vec![Primitive::Text {
                            position_m: project_to_view(
                                spec.label_point(),
                                options.orientation_degrees,
                            ),
                            text: format!("{}\nZ{:03}\n{:.2} m²", e.name, e.id, g.plan_area_m2),
                            height_m: 2.5 * f64::from(view.scale) / 1000.,
                            angle_degrees: options.orientation_degrees,
                            width_factor: 1.,
                            anchor: crate::annotation::TextAnchor::LeftBottom,
                            color: [35, 76, 88],
                            clip_polygon_m: None,
                        }],
                    ));
                    add_warning(
                        &mut warnings,
                        "Zone labels use an explicit 2.5 mm publication font; screen-dependent label shrinking is not a paper rule.",
                    );
                }
            }
            GeometrySource::Wall(g) => {
                if let Some(fill) = style.fill {
                    for triangle in &g.geometry.plan_triangles {
                        primitives.push(path(
                            view,
                            vec![triangle.to_vec()],
                            true,
                            fill,
                            0.,
                            Some(fill),
                        ));
                    }
                }
                if e.wall_contour.is_some() {
                    primitives.push(path(
                        view,
                        vec![g.geometry.plan_path.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        None,
                    ));
                } else {
                    for ring in crate::geometry::wall_outline_paths_from_segments(
                        outlines.remove(&e.id).unwrap_or_default(),
                    ) {
                        primitives.push(path(
                            view,
                            vec![ring],
                            false,
                            style.line,
                            style.line_width_mm,
                            None,
                        ));
                    }
                }
            }
            GeometrySource::Opening(g) => {
                for triangle in &g.geometry.plan_triangles {
                    primitives.push(path(
                        view,
                        vec![triangle.to_vec()],
                        true,
                        [255; 3],
                        0.,
                        Some([255; 3]),
                    ));
                }
                for symbol in &g.geometry.symbol {
                    primitives.push(path(
                        view,
                        vec![symbol.points.clone()],
                        symbol.closed,
                        style.line,
                        style.line_width_mm,
                        None,
                    ));
                }
                let outline = crate::geometry::opening_footprint(&projected, e)
                    .ok_or("Opening plan outline is unavailable")?;
                for edge in [[outline[0], outline[3]], [outline[1], outline[2]]] {
                    primitives.push(path(
                        view,
                        vec![edge.to_vec()],
                        false,
                        style.line,
                        style.line_width_mm,
                        None,
                    ));
                }
            }
            GeometrySource::Morph(g) => {
                // These are occupied projected faces. Closing arbitrary edge
                // paths or one bounds rectangle would fill concavities/holes.
                for triangle in &g.geometry.plan_triangles {
                    primitives.push(path(
                        view,
                        vec![triangle.to_vec()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Roof(g) => primitives.push(path(
                view,
                g.geometry.plan_paths.clone(),
                true,
                style.line,
                style.line_width_mm,
                style.fill,
            )),
            GeometrySource::Beam(g) => primitives.push(path(
                view,
                vec![g.geometry.plan_path.clone()],
                true,
                style.line,
                style.line_width_mm,
                style.fill,
            )),
            GeometrySource::Column(_) => match &batch.column_plan(e.id).map_err(diagnostic)?.view {
                crate::column_geometry::ColumnPlanView::SymbolicFootprint(ring) => {
                    primitives.push(path(
                        view,
                        vec![ring.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ))
                }
                crate::column_geometry::ColumnPlanView::Projected { geometry, .. } => {
                    if !geometry.overhead.is_empty() {
                        return Err(format!(
                            "Column {} uses overhead plan lines: dashed overhead publication is not yet supported",
                            e.id
                        ));
                    }
                    for ring in [&geometry.uncut, &geometry.cut] {
                        if !ring.is_empty() {
                            primitives.push(path(
                                view,
                                vec![ring.clone()],
                                true,
                                style.line,
                                style.line_width_mm,
                                style.fill,
                            ));
                        }
                    }
                }
                crate::column_geometry::ColumnPlanView::NotOnStory => {}
            },
            GeometrySource::VoidOpening(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::WallEnd(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::CornerWindow(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Skylight(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Mesh(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Shell(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::CurtainWall(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Lamp(g) => {
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Railing(g) => {
                // Each projected member is a separate solid ring. Passing all
                // rings as one fill would incorrectly interpret members as holes.
                for member in &g.geometry.plan_paths {
                    primitives.push(path(
                        view,
                        vec![member.clone()],
                        true,
                        style.line,
                        style.line_width_mm,
                        style.fill,
                    ));
                }
            }
            GeometrySource::Stair(g) => {
                // Use the true plan boundary (with real L/U notches) when
                // available; straight flights keep their historic footprint.
                let outline = if g.geometry.source.plan_outline.is_empty() {
                    g.geometry.source.footprint.to_vec()
                } else {
                    g.geometry.source.plan_outline.clone()
                };
                primitives.push(path(
                    view,
                    vec![outline],
                    true,
                    style.line,
                    style.line_width_mm,
                    style.fill,
                ));
                if style.draw_treads {
                    for line in &g.geometry.source.tread_lines {
                        primitives.push(path(
                            view,
                            vec![line.to_vec()],
                            false,
                            style.line,
                            style.line_width_mm * 0.8,
                            None,
                        ));
                    }
                }
            }
            GeometrySource::Ramp(g) => {
                let mut plan_paths = g.geometry.plan_paths.clone();
                if plan_paths.is_empty() {
                    return Err(format!("Ramp {} has no publishable plan outline", e.id));
                }
                let outline = plan_paths.remove(0);
                primitives.push(path(
                    view,
                    vec![outline],
                    true,
                    style.line,
                    style.line_width_mm,
                    style.fill,
                ));
                if !plan_paths.is_empty() {
                    primitives.push(path(
                        view,
                        plan_paths,
                        false,
                        style.line,
                        style.line_width_mm,
                        None,
                    ));
                }
            }
            GeometrySource::GsmObject(g) => {
                if g.plan_lines.is_empty() {
                    return Err(format!(
                        "Object {} has no publishable native 2D line symbol; a bounding box is not a substitute",
                        e.id
                    ));
                }
                for line in &g.plan_lines {
                    primitives.push(path(
                        view,
                        vec![line.to_vec()],
                        false,
                        style.line,
                        style.line_width_mm,
                        None,
                    ));
                }
                add_warning(
                    &mut warnings,
                    "Library objects publish the existing native 2D line symbol; unavailable GDL fills, text and proprietary font behavior are not inferred.",
                );
            }
            GeometrySource::Drafting(g) => {
                let Shape::Drafting { spec } = &e.shape else {
                    return Err("Drafting source type mismatch".into());
                };
                match &spec.geometry {
                    // Text geometry's legacy plan_paths are layout bounds, not ink.
                    DraftingGeometry::Text { .. } => {}
                    DraftingGeometry::Point { position } => {
                        let radius = f64::from(view.scale) * 0.2 / 1000.;
                        for (a, b) in [
                            (
                                Point::new(position.x - radius, position.y),
                                Point::new(position.x + radius, position.y),
                            ),
                            (
                                Point::new(position.x, position.y - radius),
                                Point::new(position.x, position.y + radius),
                            ),
                        ] {
                            primitives.push(path(
                                view,
                                vec![vec![a, b]],
                                false,
                                spec.style.line_rgb,
                                spec.style.line_width_mm,
                                None,
                            ));
                        }
                    }
                    DraftingGeometry::Path { .. }
                    | DraftingGeometry::Annotation { .. }
                    | DraftingGeometry::Spline { .. } => {
                        if !g.geometry.plan_paths.is_empty() {
                            primitives.push(path(
                                view,
                                g.geometry.plan_paths.clone(),
                                false,
                                spec.style.line_rgb,
                                spec.style.line_width_mm,
                                None,
                            ));
                        }
                    }
                    DraftingGeometry::GridElement { spec: grid_spec } => {
                        let grid_snapshot = grid_spec
                            .snapshot()
                            .map_err(|message| format!("Grid element {}: {message}", e.id))?;
                        let rings = crate::grid_element::printed_paths(
                            &grid_snapshot,
                            grid_spec.line_pattern,
                            view.scale,
                        );
                        if !rings.is_empty() {
                            primitives.push(path(
                                view,
                                rings,
                                false,
                                spec.style.line_rgb,
                                spec.style.line_width_mm,
                                None,
                            ));
                        }
                    }
                    DraftingGeometry::Fill { .. } => primitives.push(path(
                        view,
                        g.geometry.plan_paths.clone(),
                        true,
                        spec.style.line_rgb,
                        spec.style.line_width_mm,
                        spec.style.fill_rgb,
                    )),
                }
                for run in &g.geometry.text_runs {
                    primitives.push(Primitive::Text {
                        position_m: project_to_view(run.position, options.orientation_degrees),
                        text: run.text.clone(),
                        height_m: run.height,
                        angle_degrees: run.angle_degrees + options.orientation_degrees,
                        width_factor: run.width_factor,
                        anchor: run.anchor,
                        color: spec.style.line_rgb,
                        clip_polygon_m: None,
                    });
                }
                if !g.geometry.text_runs.is_empty() {
                    add_warning(
                        &mut warnings,
                        "Text preserves content, position, em size and rotation; original CAD font metrics are not available and must be checked in the PDF.",
                    );
                }
            }
        }
        groups.push((
            crate::display_order::level(&projected, e),
            crate::display_order::default_level(e),
            primitives,
        ));
    }
    for underlay in project
        .drawings
        .cad_underlays
        .iter()
        .filter(|u| u.visible_in_plan(view.worksheet))
    {
        let source = project
            .drawings
            .cad_sources
            .iter()
            .find(|s| s.id == underlay.source)
            .ok_or("CAD source is missing")?;
        let data = source
            .data
            .as_ref()
            .ok_or("CAD data is unavailable; load the admitted source before publishing")?;
        underlay.transform.validate()?;
        if !source.report.omitted.is_empty() || !source.report.warnings.is_empty() {
            if !underlay.partial_accepted {
                return Err(format!(
                    "CAD {} contains unaccepted conversion omissions",
                    source.id
                ));
            }
            add_warning(
                &mut warnings,
                &format!(
                    "CAD {} is an explicitly accepted partial import; omitted entities {:?}; warnings {:?}",
                    source.id, source.report.omitted, source.report.warnings
                ),
            );
        }
        let clip = underlay
            .frame
            .as_ref()
            .map(|f| f.geometry())
            .transpose()?
            .map(|g| {
                g.display_path
                    .into_iter()
                    .map(|p| {
                        project_to_view(
                            underlay.transform.world([p.x, p.y]),
                            options.orientation_degrees,
                        )
                    })
                    .collect::<Vec<_>>()
            });
        let mut primitives = Vec::new();
        for primitive in data
            .primitives
            .iter()
            .filter(|p| !underlay.hidden_layers.contains(&p.layer))
        {
            if primitive.points.is_empty() {
                return Err(format!(
                    "CAD {} contains an empty visible primitive {}",
                    source.id, primitive.identity
                ));
            }
            let points: Vec<_> = primitive
                .points
                .iter()
                .map(|p| project_to_view(underlay.transform.world(*p), options.orientation_degrees))
                .collect();
            let gray = underlay.grey();
            if let Some(text) = &primitive.text {
                primitives.push(Primitive::Text {
                    position_m: points[0],
                    text: text.value.clone(),
                    height_m: text.height * underlay.transform.metres_per_unit,
                    angle_degrees: text.angle
                        + underlay.transform.angle
                        + options.orientation_degrees,
                    width_factor: 1.,
                    anchor: crate::annotation::TextAnchor::LeftBottom,
                    color: [gray; 3],
                    clip_polygon_m: clip.clone(),
                });
                add_warning(
                    &mut warnings,
                    "CAD text uses the admitted display text, em size and rotation; source font metrics and unsupported CAD formatting are not reconstructed.",
                );
            } else {
                primitives.push(Primitive::Path {
                    rings: vec![points],
                    closed: primitive.fill,
                    line_rgb: [gray; 3],
                    line_width_mm: 0.13,
                    fill_rgb: primitive.fill.then_some([gray; 3]),
                    clip_polygon_m: clip.clone(),
                });
            }
            if primitives.len() > MAX_PRIMITIVES {
                return Err("CAD publication exceeds primitive limit".into());
            }
        }
        add_warning(
            &mut warnings,
            "CAD underlays retain the native monochrome/fade display and use a declared 0.13 mm paper pen; unavailable source lineweights are not inferred.",
        );
        groups.push((
            crate::drawings::external_level(&project.drawings, underlay.id),
            255,
            primitives,
        ));
    }
    groups.sort_by_key(|(level, class, _)| (std::cmp::Reverse(*level), std::cmp::Reverse(*class)));
    let primitives: Vec<_> = groups.into_iter().flat_map(|(_, _, p)| p).collect();
    if primitives.is_empty() {
        return Err("Saved view has no publishable visible content".into());
    }
    let scene = Scene {
        crop_m: view.crop_m,
        scale: view.scale,
        source_sha256,
        primitives,
        warnings,
        footer: None,
    };
    scene.validate()?;
    Ok(scene)
}

pub fn bounds_for_current(
    project: &Project,
    story: u32,
    worksheet: Option<u64>,
) -> Result<[f64; 4], String> {
    let view = super::make_view(
        project,
        1,
        "Bounds preview".into(),
        story,
        worksheet,
        [-1e11, -1e11, 1e11, 1e11],
        100,
    )?;
    let scene = capture(project, &view)?;
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    let mut include = |p: [f64; 2]| {
        bounds[0] = bounds[0].min(p[0]);
        bounds[1] = bounds[1].min(p[1]);
        bounds[2] = bounds[2].max(p[0]);
        bounds[3] = bounds[3].max(p[1]);
    };
    for primitive in scene.primitives {
        match primitive {
            Primitive::Path {
                rings,
                clip_polygon_m,
                ..
            } => {
                if let Some(clip) = clip_polygon_m {
                    for p in clip {
                        include(p);
                    }
                } else {
                    for p in rings.into_iter().flatten() {
                        include(p);
                    }
                }
            }
            Primitive::Text {
                position_m,
                text,
                height_m,
                angle_degrees,
                width_factor,
                anchor,
                clip_polygon_m,
                ..
            } => {
                if let Some(clip) = clip_polygon_m {
                    for p in clip {
                        include(p);
                    }
                } else {
                    let lines: Vec<_> = text.lines().collect();
                    let width = lines.iter().map(|s| s.chars().count()).max().unwrap_or(1) as f64
                        * height_m
                        * width_factor;
                    let height = height_m * 1.25 * lines.len().max(1) as f64;
                    // Center uses its own conservative layout rectangle. The
                    // legacy baseline rectangle remains byte-for-byte unchanged.
                    let corners = match anchor {
                        crate::annotation::TextAnchor::LeftBottom => [
                            (0., height_m),
                            (width, height_m),
                            (width, -height),
                            (0., -height),
                        ],
                        crate::annotation::TextAnchor::Center => [
                            (-width * 0.5, -height * 0.5),
                            (width * 0.5, -height * 0.5),
                            (width * 0.5, height * 0.5),
                            (-width * 0.5, height * 0.5),
                        ],
                        crate::annotation::TextAnchor::RightBottom => [
                            (-width, height_m),
                            (0., height_m),
                            (0., -height),
                            (-width, -height),
                        ],
                    };
                    for (x, y) in corners {
                        let d = project_to_view(Point::new(x, y), angle_degrees);
                        include([position_m[0] + d[0], position_m[1] + d[1]]);
                    }
                }
            }
        }
    }
    if bounds.iter().any(|v| !v.is_finite()) {
        return Err("No finite publication bounds".into());
    }
    let margin = ((bounds[2] - bounds[0]).max(bounds[3] - bounds[1]) * 0.02).max(0.1);
    Ok([
        bounds[0] - margin,
        bounds[1] - margin,
        bounds[2] + margin,
        bounds[3] + margin,
    ])
}

#[cfg(test)]
mod annotation_tests {
    use super::*;
    use crate::{
        annotation::{AnnotationGeometry, AnnotationSpec},
        drafting::{DraftingSpec, DraftingStyle},
        model::Material,
    };

    #[test]
    fn static_annotations_publish_actual_linework_and_derived_text_in_saved_orientation() {
        let p = Point::new;
        for geometry in [
            AnnotationSpec::default().geometry,
            AnnotationGeometry::Level {
                position: p(1., 2.),
                elevation_m: -2.,
                datum_m: 1.,
            },
            AnnotationGeometry::Radial {
                center: p(2., 3.),
                radius_m: 4.,
                angle_degrees: 35.,
            },
            AnnotationGeometry::Angular {
                center: p(1., 1.),
                start_angle_degrees: 350.,
                end_angle_degrees: 20.,
                clockwise: false,
                arc_radius_m: 3.,
            },
            // No leader: publishing must not invent an empty path or text box.
            AnnotationGeometry::Label {
                position: p(3., 4.),
                anchor: p(3., 4.),
                text: "Static label\nSecond line".into(),
            },
        ] {
            let spec = DraftingSpec {
                geometry: DraftingGeometry::Annotation {
                    spec: AnnotationSpec {
                        geometry,
                        ..Default::default()
                    },
                },
                style: DraftingStyle {
                    line_rgb: [31, 61, 91],
                    line_width_mm: 0.35,
                    fill_rgb: None,
                },
                source_identity: None,
            };
            let expected = spec.snapshot(0.).unwrap();
            let mut project = Project::default();
            project.plan_options.orientation_degrees = 23.;
            project.add(0, Material::Plaster, Shape::Drafting { spec });
            let view = crate::publication::make_view(
                &project,
                1,
                "Annotation".into(),
                0,
                None,
                [-20., -20., 20., 20.],
                100,
            )
            .unwrap();
            let scene = capture(&project, &view).unwrap();
            scene.validate().unwrap();
            assert_eq!(
                scene.primitives.len(),
                expected.text_runs.len() + usize::from(!expected.plan_paths.is_empty())
            );
            let mut actual_paths = Vec::new();
            let mut actual_text = Vec::new();
            for primitive in scene.primitives {
                match primitive {
                    Primitive::Path {
                        rings,
                        closed,
                        line_rgb,
                        line_width_mm,
                        fill_rgb,
                        ..
                    } => {
                        assert!(!closed);
                        assert_eq!(line_rgb, [31, 61, 91]);
                        assert_eq!(line_width_mm, 0.35);
                        assert_eq!(fill_rgb, None);
                        actual_paths.extend(rings);
                    }
                    Primitive::Text {
                        position_m,
                        text,
                        height_m,
                        angle_degrees,
                        width_factor,
                        color,
                        ..
                    } => {
                        actual_text.push((
                            position_m,
                            text,
                            height_m,
                            angle_degrees,
                            width_factor,
                            color,
                        ));
                    }
                }
            }
            assert_eq!(
                actual_paths,
                expected
                    .plan_paths
                    .iter()
                    .map(|path| path
                        .iter()
                        .map(|&p| project_to_view(p, 23.))
                        .collect::<Vec<_>>())
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                actual_text,
                expected
                    .text_runs
                    .iter()
                    .map(|run| (
                        project_to_view(run.position, 23.),
                        run.text.clone(),
                        run.height,
                        run.angle_degrees + 23.,
                        run.width_factor,
                        [31, 61, 91]
                    ))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[cfg(test)]
mod spline_tests {
    use super::*;
    use crate::{drafting::DraftingSpec, model::Material, spline::SplineSpec};

    #[test]
    fn open_and_closed_splines_publish_the_curve_without_fill_or_control_polygon() {
        for closed in [false, true] {
            let mut spline = SplineSpec::default();
            spline.closed = closed;
            if closed {
                spline.segments[0].end = spline.segments[0].start;
            }
            let expected = spline.snapshot().unwrap();
            assert!(expected.plan_path.len() > 4);
            assert!(!expected.plan_path.contains(&spline.segments[0].control1));
            let mut project = Project::default();
            project.plan_options.orientation_degrees = 37.;
            project.add(
                0,
                Material::Plaster,
                Shape::Drafting {
                    spec: DraftingSpec {
                        geometry: DraftingGeometry::Spline { spec: spline },
                        style: crate::drafting::DraftingStyle {
                            line_rgb: [91, 61, 31],
                            line_width_mm: 0.28,
                            fill_rgb: None,
                        },
                        source_identity: None,
                    },
                },
            );
            let before = project.clone();
            let view = crate::publication::make_view(
                &project,
                1,
                "Spline".into(),
                0,
                None,
                [-5., -5., 5., 5.],
                100,
            )
            .unwrap();
            let scene = capture(&project, &view).unwrap();
            scene.validate().unwrap();
            assert_eq!(project, before);
            assert_eq!(scene.primitives.len(), 1);
            let Primitive::Path {
                rings,
                closed: primitive_closed,
                line_rgb,
                line_width_mm,
                fill_rgb,
                ..
            } = &scene.primitives[0]
            else {
                panic!("Spline must publish linework")
            };
            assert_eq!(rings.len(), 1);
            assert_eq!(
                rings[0],
                expected
                    .plan_path
                    .iter()
                    .map(|&p| project_to_view(p, 37.))
                    .collect::<Vec<_>>()
            );
            assert_eq!(rings[0].first() == rings[0].last(), closed);
            assert!(!primitive_closed);
            assert_eq!(*line_rgb, [91, 61, 31]);
            assert_eq!(*line_width_mm, 0.28);
            assert_eq!(*fill_rgb, None);
        }
    }
}

#[cfg(test)]
mod morph_publication_tests {
    use super::*;
    use crate::model::Material;

    #[test]
    fn morph_publication_projects_occupied_faces_and_preserves_the_through_hole() {
        let spec = crate::cutaway_view::morph_tube_test_spec();
        let expected = spec.snapshot(0.).unwrap();
        let mut project = Project::default();
        project.add(0, Material::Concrete, Shape::Morph { spec });
        let view = crate::publication::make_view(
            &project,
            1,
            "Morph".into(),
            0,
            None,
            [-1., -1., 5., 5.],
            100,
        )
        .unwrap();
        let before = project.clone();
        let scene = capture(&project, &view).unwrap();
        assert_eq!(project, before);
        assert_eq!(scene.primitives.len(), expected.plan_triangles.len());
        for primitive in &scene.primitives {
            let Primitive::Path { rings, closed, .. } = primitive else {
                panic!("Morph must publish projected faces")
            };
            assert!(*closed);
            assert_eq!(rings.len(), 1);
            assert_eq!(rings[0].len(), 3);
            let points = rings[0]
                .iter()
                .map(|p| Point::new(p[0], p[1]))
                .collect::<Vec<_>>();
            assert!(!crate::geometry::contains(Point::new(2., 2.), &points));
        }
        assert!(
            expected
                .plan_triangles
                .iter()
                .any(|t| crate::geometry::contains(Point::new(0.5, 0.5), t))
        );
    }
}
