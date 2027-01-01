use atelier_bim::{
    concept_mass::ConceptMassSpec,
    cutaway::{CutawayDocument, CuttingPlane},
    derived_geometry::inspect_closed_surface,
    editor::Editor,
    geometry::{Camera, ModelViewFilter},
    model::{Material, Point, Project, Shape},
    render::{CpuSceneCache, SceneView, prepare_scene, prepare_scene_with_cutaway},
};
use geo::Contains;
use glam::DVec3;

fn ring(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
        .map(|(x, y)| Point::new(x, y))
        .to_vec()
}
fn project(hole: bool) -> Project {
    let mut p = Project::default();
    p.add(
        0,
        Material::Concrete,
        Shape::ConceptMass {
            spec: ConceptMassSpec {
                outline: ring(0., 0., 8., 6.),
                holes: if hole {
                    vec![ring(2., 2., 2., 2.)]
                } else {
                    vec![]
                },
                height: 6.,
                bottom_offset: 0.,
                arcs: vec![],
                hole_arcs: vec![],
                deformation: vec![],
                polyhedron: None,
                exclude_from_gfa: false,
                imported_open_surface: false,
            },
        },
    );
    p
}
fn cut(z: f64) -> CutawayDocument {
    CutawayDocument {
        enabled: true,
        planes: vec![CuttingPlane::new(1, [0., 0., 1.], z).unwrap()],
        next_id: 2,
        ..Default::default()
    }
}
fn view() -> SceneView<'static> {
    SceneView {
        selected: &[],
        hovered: None,
        story: None,
        marquee: None,
        outside_marquee: false,
        selection_only: false,
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}

#[test]
fn committed_cutaway_render_and_query_preserve_courtyard_and_source_volume() {
    let mut p = project(true);
    let original = p.elements.clone();
    p.plan_options.cutaway = cut(3.);
    p.validate().unwrap();
    let editor = Editor::new(p);
    let source = editor.geometry_source(original[0].id).unwrap();
    near(source.source.concept_volume_m3().unwrap(), 264.);
    let clipped = source
        .source
        .cutaway_mesh(
            None,
            None,
            editor.project.plan_options.cutaway.active_planes(),
        )
        .unwrap();
    let triangles: Vec<_> = clipped.triangles.iter().map(|t| t.points).collect();
    near(
        inspect_closed_surface(&triangles).unwrap().signed_volume_m3,
        132.,
    );
    let scene = prepare_scene(&editor.project, view(), None);
    assert!(scene.diagnostics.is_empty(), "{:?}", scene.diagnostics);
    assert!(scene.triangle_count() > 0);
    assert!(scene.framing_points().all(|p| p.z <= 3. + 1e-7));
    assert!(triangles.iter().all(|t| {
        !geo::Triangle::new(
            geo::Coord {
                x: t[0].x,
                y: t[0].y,
            },
            geo::Coord {
                x: t[1].x,
                y: t[1].y,
            },
            geo::Coord {
                x: t[2].x,
                y: t[2].y,
            },
        )
        .contains(&geo::Point::new(3., 3.))
    }));
    assert_eq!(editor.project.elements, original);
}

#[test]
fn actual_cap_is_pickable_and_supplies_a_real_custom_plane_normal() {
    let mut p = project(false);
    p.plan_options.cutaway = cut(2.);
    let editor = Editor::new(p);
    let camera = Camera {
        yaw: -1.05,
        pitch: 1.4,
        span: 14.,
        target: DVec3::new(1., 1., 2.),
    };
    let hit = editor
        .with_geometry_read(|read| {
            camera.surface_hit_in_view_cached(read, [0., 0.], 1., ModelViewFilter::default())
        })
        .unwrap()
        .unwrap()
        .unwrap();
    near(hit.position_m.z, 2.);
    assert_eq!(hit.element_id, editor.project.elements[0].id);
    let definition = editor
        .with_geometry_read(|read| {
            camera.cutaway_definition_hit_cached(read, [0., 0.], 1., ModelViewFilter::default())
        })
        .unwrap()
        .unwrap()
        .unwrap();
    near(definition.position_m.z, 2.);
    near(definition.normal[2], 1.);
    assert_eq!(
        camera.pick(&editor.project, [0., 0.], 1., None),
        Some(hit.element_id)
    );
}

#[test]
fn preview_and_cancel_invalidate_only_derived_scene_without_editing_or_recovering_draft() {
    let editor = Editor::new(project(false));
    let bytes = serde_json::to_vec(&editor.project).unwrap();
    let revision = editor.revision;
    let mut cache = CpuSceneCache::default();
    let original = editor
        .with_geometry_read(|r| {
            cache
                .prepare(&editor.project, view(), r)
                .content_fingerprint()
        })
        .unwrap();
    let draft = cut(2.);
    let preview = editor
        .with_geometry_read(|r| {
            cache
                .prepare_with_cutaway(&editor.project, view(), r, Some(&draft))
                .content_fingerprint()
        })
        .unwrap();
    assert_ne!(original, preview);
    editor
        .with_geometry_read(|r| {
            cache.prepare_with_cutaway(&editor.project, view(), r, Some(&draft));
        })
        .unwrap();
    assert_eq!(cache.stats().builds, 2);
    assert_eq!(cache.stats().hits, 1);
    let cancelled = editor
        .with_geometry_read(|r| {
            cache
                .prepare(&editor.project, view(), r)
                .content_fingerprint()
        })
        .unwrap();
    assert_eq!(original, cancelled);
    assert_eq!(editor.revision, revision);
    assert_eq!(serde_json::to_vec(&editor.project).unwrap(), bytes);
}

#[test]
fn cut_attributes_change_display_and_hiding_handles_never_changes_the_cut_geometry() {
    let p = project(false);
    let mut draft = cut(2.);
    let original = prepare_scene_with_cutaway(&p, view(), None, Some(&draft));
    draft.show_planes = false;
    assert_eq!(
        original,
        prepare_scene_with_cutaway(&p, view(), None, Some(&draft))
    );
    draft.attributes.use_element_attributes = false;
    draft.attributes.surface = Material::Timber;
    let custom = prepare_scene_with_cutaway(&p, view(), None, Some(&draft));
    assert!(custom.diagnostics.is_empty());
    assert_ne!(original.content_fingerprint(), custom.content_fingerprint());
    assert_eq!(
        original.framing_points().collect::<Vec<_>>(),
        custom.framing_points().collect::<Vec<_>>()
    );
    draft.enabled = false;
    assert!(
        prepare_scene_with_cutaway(&p, view(), None, Some(&draft))
            .framing_points()
            .any(|p| p.z > 2.)
    );
}

#[test]
fn hosted_window_cut_preserves_frames_glazing_and_void_selection_without_geometry_errors() {
    let mut editor = Editor::new(Project::default());
    let wall = editor
        .place_wall_segments(vec![(Point::new(0., 0.), Point::new(6., 0.))])
        .unwrap()[0];
    let kind = atelier_bim::model::OpeningKind::Window;
    let window = editor
        .place_opening_on_wall(kind, wall, 3., kind.defaults())
        .unwrap();
    let original = editor.project.elements.clone();
    for (normal, offset) in [
        ([0., 0., 1.], 1.8),
        ([1., 0., 0.], 3.),
        ([0.6, 0., 0.8], 3.24),
    ] {
        let mut document = cut(2.);
        document.planes[0] = CuttingPlane::new(1, normal, offset).unwrap();
        editor.project.plan_options.cutaway = document;
        let scene = prepare_scene(&editor.project, view(), None);
        assert!(scene.diagnostics.is_empty(), "{:?}", scene.diagnostics);
        assert!(scene.triangle_count() > 0);
        let filter = SceneView {
            selected: &[window],
            selection_only: true,
            ..view()
        };
        let window_scene = prepare_scene(&editor.project, filter, None);
        assert!(window_scene.diagnostics.is_empty());
        assert!(window_scene.triangle_count() > 0);
        let g = editor.geometry_source(window).unwrap();
        assert!(
            !g.source
                .cutaway_mesh(
                    None,
                    None,
                    editor.project.plan_options.cutaway.active_planes()
                )
                .unwrap()
                .triangles
                .is_empty()
        );
    }
    assert_eq!(editor.project.elements, original);
}

#[test]
fn hover_rays_reuse_bounded_source_clips_and_invalidate_on_plane_source_or_session_change() {
    let mut p = project(false);
    p.plan_options.cutaway = cut(2.);
    let mut cache = atelier_bim::derivation_cache::DerivationCache::default();
    let camera = Camera {
        yaw: -1.05,
        pitch: 1.4,
        span: 14.,
        target: DVec3::new(1., 1., 2.),
    };
    {
        let mut read = cache.read(&p, 0, 1).unwrap();
        for _ in 0..20 {
            assert!(
                camera
                    .surface_hit_in_view_cached(&mut read, [0., 0.], 1., ModelViewFilter::default())
                    .unwrap()
                    .is_some()
            );
        }
        assert_eq!(read.stats().cutaway_derivations, 1);
        assert_eq!(read.stats().cutaway_hits, 19);
    }
    {
        let mut read = cache.read(&p, 0, 1).unwrap();
        camera
            .surface_hit_in_view_cached(&mut read, [0., 0.], 1., ModelViewFilter::default())
            .unwrap();
        assert_eq!(read.stats().cutaway_derivations, 0);
        assert_eq!(read.stats().cutaway_hits, 1);
    }
    p.plan_options.cutaway.planes[0].offset_m = 1.8;
    {
        let mut read = cache.read(&p, 1, 1).unwrap();
        camera
            .surface_hit_in_view_cached(&mut read, [0., 0.], 1., ModelViewFilter::default())
            .unwrap();
        assert_eq!(read.stats().cutaway_derivations, 1);
        assert_eq!(read.stats().source_derivations, 0);
    }
    if let Shape::ConceptMass { spec } = &mut p.elements[0].shape {
        spec.height = 7.;
    }
    {
        let mut read = cache.read(&p, 2, 1).unwrap();
        camera
            .surface_hit_in_view_cached(&mut read, [0., 0.], 1., ModelViewFilter::default())
            .unwrap();
        assert_eq!(read.stats().cutaway_derivations, 1);
        assert_eq!(read.stats().source_derivations, 1);
    }
    let mut read = cache.read(&p, 2, 2).unwrap();
    camera
        .surface_hit_in_view_cached(&mut read, [0., 0.], 1., ModelViewFilter::default())
        .unwrap();
    assert_eq!(read.stats().cutaway_derivations, 1);
    assert_eq!(read.stats().source_derivations, 1);
}

#[test]
fn definition_rays_follow_the_preview_cap_and_cancel_restores_the_authored_surface() {
    let editor = Editor::new(project(false));
    let before = serde_json::to_vec(&editor.project).unwrap();
    let revision = editor.revision;
    let camera = Camera {
        yaw: -1.05,
        pitch: 1.4,
        span: 14.,
        target: DVec3::new(1., 1., 2.),
    };
    let draft = cut(2.);
    let hit = |preview: Option<&CutawayDocument>| {
        editor
            .with_geometry_read(|read| {
                camera.cutaway_definition_hit_cached_with_cutaway(
                    read,
                    [0., 0.],
                    1.,
                    ModelViewFilter::default(),
                    preview,
                )
            })
            .unwrap()
            .unwrap()
            .unwrap()
    };
    let original = hit(None);
    assert!(original.position_m.z > 2.5);
    let preview = hit(Some(&draft));
    near(preview.position_m.z, 2.);
    near(preview.normal[2], 1.);
    let cancelled = hit(None);
    near(cancelled.position_m.z, original.position_m.z);
    assert_eq!(editor.revision, revision);
    assert_eq!(serde_json::to_vec(&editor.project).unwrap(), before);
}
