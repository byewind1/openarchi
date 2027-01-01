use openarchi_core::{
    model::{Element, Material, ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
    surfaces::{SurfaceId, SurfaceLibrary, SurfaceRef},
    zones::surfaces::ZoneSurface,
};

fn zone(surface: ZoneSurface) -> Project {
    let mut project = Project::default();
    project.add(
        0,
        Material::Concrete,
        Shape::Zone {
            spec: openarchi_core::zones::ZoneSpec {
                surface,
                purpose: "concept".into(),
                outline: vec![
                    Point::new(0., 0.),
                    Point::new(4., 0.),
                    Point::new(4., 3.),
                    Point::new(0., 3.),
                ],
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    project
}

#[test]
fn default_surface_library_has_the_requested_materials_and_expected_colours() {
    let library = SurfaceLibrary::template();
    assert_eq!(library.surfaces.len(), 13);
    for (id, name, rgb) in [
        (SurfaceId::Concrete, "Concrete", [145, 158, 161]),
        (SurfaceId::Plaster, "Warm plaster", [227, 222, 204]),
        (SurfaceId::Timber, "Oak timber", [168, 112, 64]),
        (SurfaceId::Greenery, "Greenery", [86, 169, 46]),
        (SurfaceId::Paving, "Paving", [120, 95, 75]),
        (SurfaceId::Glass, "Glass", [240, 247, 243]),
        (SurfaceId::Road, "Road", [85, 88, 94]),
        (SurfaceId::Soil, "Soil", [148, 104, 75]),
        (SurfaceId::Metal, "Metal", [134, 141, 142]),
        (SurfaceId::Fabric, "Fabric", [216, 207, 199]),
        (SurfaceId::BlackIron, "Black iron", [76, 78, 85]),
        (SurfaceId::Aluminium, "Aluminium", [234, 225, 225]),
        (SurfaceId::WhitePlaster, "White plaster", [255, 255, 255]),
    ] {
        assert_eq!(library.name(id), name);
        assert_eq!(library.rgb(id), rgb);
    }
    assert_eq!(library.transparency(SurfaceId::Glass), 69);
}

#[test]
fn legacy_zone_color_becomes_a_library_entry_on_load() {
    let project = zone(ZoneSurface::Solid {
        name: "Verifier blue".into(),
        color: [12, 34, 56],
    });
    let bytes = JsonAdapter.export(&project).unwrap();
    let restored = JsonAdapter.import(&bytes).unwrap();
    let Shape::Zone { spec } = &restored.elements[0].shape else {
        panic!()
    };
    let ZoneSurface::Surface { id } = spec.surface else {
        panic!("legacy solid surface must migrate to a library id")
    };
    assert_eq!(restored.surfaces.name(id), "Verifier blue");
    assert_eq!(restored.surfaces.rgb(id), [12, 34, 56]);
    let _ = project.elements[0].clone();
}

#[test]
fn wall_face_surface_references_survive_save_and_reopen() {
    let mut project = Project::default();
    let mut element = Element {
        worksheet: None,
        id: 1,
        name: "Wall".into(),
        story: 0,
        material: SurfaceId::Concrete,
        layer: Default::default(),
        renovation: Default::default(),
        design_option: None,
        wall_settings: Some(Default::default()),
        wall_contour: None,
        slab_contour: None,
        opening_joinery: None,
        semantic_key: None,
        manual_lock: false,
        scope: None,
        compiled_from: None,
        manual_override: false,
        shape: Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(4., 0.),
            thickness: 0.3,
            height: 3.,
        },
    };
    let settings = element.wall_settings.as_mut().unwrap();
    settings.model.left_surface = SurfaceRef::Id(SurfaceId::Glass);
    settings.model.right_surface = SurfaceRef::Inherit;
    settings.model.end_surface = SurfaceRef::Id(SurfaceId::Aluminium);
    project.next_id = 2;
    project.elements.push(element);
    let bytes = JsonAdapter.export(&project).unwrap();
    let reopened = JsonAdapter.import(&bytes).unwrap();
    let Some(settings) = &reopened.elements[0].wall_settings else {
        panic!()
    };
    assert_eq!(settings.model.left_surface.id(), Some(SurfaceId::Glass));
    assert!(settings.model.right_surface.inherits());
    assert_eq!(settings.model.end_surface.id(), Some(SurfaceId::Aluminium));
}

#[test]
fn deleting_a_referenced_surface_is_rejected_by_project_validation() {
    let mut project = zone(ZoneSurface::Inherit);
    let custom = project.surfaces.add("Custom".into(), [10, 20, 30], 0);
    if let Shape::Zone { spec } = &mut project.elements[0].shape {
        spec.surface = ZoneSurface::Surface { id: custom };
    }
    let mut library = project.surfaces.clone();
    library.remove(custom).unwrap();
    project.surfaces = library;
    assert!(project.validate().is_err());
    assert!(project.surfaces.remove(SurfaceId::Concrete).is_err());
}

#[test]
fn short_lived_ac_element_colours_are_restored_but_user_edits_survive() {
    let mut project = Project::default();
    project
        .surfaces
        .surface_mut(SurfaceId::Concrete)
        .unwrap()
        .color = [127, 127, 127];
    project
        .surfaces
        .surface_mut(SurfaceId::Plaster)
        .unwrap()
        .color = [255, 209, 125];
    project
        .surfaces
        .surface_mut(SurfaceId::Timber)
        .unwrap()
        .color = [204, 190, 172];
    let bytes = JsonAdapter.export(&project).unwrap();
    let restored = JsonAdapter.import(&bytes).unwrap();
    assert_eq!(restored.surfaces.rgb(SurfaceId::Concrete), [145, 158, 161]);
    assert_eq!(restored.surfaces.rgb(SurfaceId::Plaster), [227, 222, 204]);
    assert_eq!(restored.surfaces.rgb(SurfaceId::Timber), [168, 112, 64]);

    let mut edited = Project::default();
    edited
        .surfaces
        .surface_mut(SurfaceId::Concrete)
        .unwrap()
        .color = [1, 2, 3];
    let bytes = JsonAdapter.export(&edited).unwrap();
    let reopened = JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened.surfaces.rgb(SurfaceId::Concrete), [1, 2, 3]);
}
