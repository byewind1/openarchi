use openarchi_core::{
    annotation::{
        AnnotationGeometry, AnnotationMode, AnnotationSpec, DimensionAnchor, DimensionSource,
    },
    derivation_cache::DerivationCache,
    drafting::{DraftingGeometry, DraftingSpec},
    model::{Material, OpeningKind, Point, Project, Shape},
    roof::RoofSpec,
    skylight::SkylightSpec,
    void_opening::VoidOpeningSpec,
    wall_end::{WallEndProfile, WallEndSide, WallEndSpec},
};

#[test]
fn host_geometry_edits_invalidate_all_hosted_dependents_in_derivation_cache() {
    let mut project = Project::default();
    let wall_id = project.add(
        0,
        Material::Plaster,
        Shape::Wall {
            start: Point::new(0., 0.),
            end: Point::new(8., 0.),
            height: 3.,
            thickness: 0.2,
        },
    );
    let roof_id = project.add(
        0,
        Material::Concrete,
        Shape::Roof {
            spec: RoofSpec {
                contour: None,
                pivot_start: Point::new(0., 0.),
                pivot_end: Point::new(8., 0.),
                rise_left: true,
                min: Point::new(0., 0.),
                max: Point::new(8., 6.),
                pitch: 30.0,
                thickness: 0.25,
                pivot_offset: 3.0,
            },
        },
    );

    let opening_id = project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: wall_id,
            kind: OpeningKind::Door,
            width: 0.9,
            height: 2.1,
            sill: 0.0,
            offset: 3.0,
        },
    );
    let void_id = project.add(
        0,
        Material::Concrete,
        Shape::VoidOpening {
            spec: VoidOpeningSpec {
                host_element_id: Some(wall_id),
                ..Default::default()
            },
        },
    );
    let wall_end_id = project.add(
        0,
        Material::Plaster,
        Shape::WallEnd {
            spec: WallEndSpec {
                host_wall: Some(wall_id),
                side: WallEndSide::End,
                profile: WallEndProfile::Chamfered,
                ..Default::default()
            },
        },
    );
    let dim_id = project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Annotation {
                    spec: AnnotationSpec {
                        mode: AnnotationMode::Associative,
                        geometry: AnnotationGeometry::Linear {
                            start: Point::new(0., 0.),
                            end: Point::new(8., 0.),
                            axis_degrees: 0.,
                            offset_m: 1.,
                            source: Some([
                                DimensionSource {
                                    element: wall_id,
                                    anchor: DimensionAnchor::Start,
                                },
                                DimensionSource {
                                    element: wall_id,
                                    anchor: DimensionAnchor::End,
                                },
                            ]),
                        },
                        text_height_m: 0.25,
                        marker_size_m: 0.08,
                        length_decimals: 3,
                        angle_decimals: 2,
                    },
                },
                style: Default::default(),
                source_identity: None,
            },
        },
    );
    let skylight_id = project.add(
        0,
        Material::Glass,
        Shape::Skylight {
            spec: SkylightSpec {
                center: Point::new(4.0, 3.0),
                host_roof: Some(roof_id),
                ..Default::default()
            },
        },
    );

    let dependents = [opening_id, void_id, wall_end_id, dim_id, skylight_id];
    let mut cache = DerivationCache::default();

    // Cold read: derive and cache all hosts and hosted dependents.
    {
        let mut read = cache.read(&project, 1, 1).expect("cold cache read");
        for id in [wall_id, roof_id] {
            read.source(id).expect("derive host");
        }
        for id in dependents {
            read.source(id).expect("derive dependent");
        }
        // Opening internally fetches its already-derived host wall once via `self.source`.
        assert_eq!(read.stats().hits, 1);
        assert_eq!(read.stats().source_derivations, 7);
    }

    // Mutate only the host wall and host roof geometries.
    for element in &mut project.elements {
        if element.id == wall_id {
            if let Shape::Wall { end, .. } = &mut element.shape {
                end.x = 10.0;
            }
        } else if element.id == roof_id {
            if let Shape::Roof { spec } = &mut element.shape {
                spec.max.x = 10.0;
                spec.pivot_end.x = 10.0;
            }
        }
    }

    let mut read = cache.read(&project, 2, 1).expect("post-host-edit read");
    let invalidated = &read.stats().invalidated_ids;
    for id in [wall_id, roof_id] {
        assert!(
            invalidated.contains(&id),
            "host {id} must be invalidated after edit; invalidated={invalidated:?}"
        );
    }
    for id in dependents {
        assert!(
            invalidated.contains(&id),
            "dependent {id} must be invalidated when its host changes; invalidated={invalidated:?}"
        );
    }

    for id in dependents {
        read.source(id)
            .expect("re-derive dependent after host edit");
    }
    assert_eq!(
        read.stats().hits,
        0,
        "no dependent should return a stale cached derivation"
    );
    // All 5 dependents plus Opening's internal host wall derivation must recompute.
    assert_eq!(read.stats().source_derivations, dependents.len() + 1);
}
