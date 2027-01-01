use openarchi_core::{
    column::ColumnSection,
    concept_mass::ConceptMassSpec,
    drafting::{DraftingGeometry, DraftingSpec},
    editing::EditCommand,
    editor::Editor,
    model::{ArcSegment, Material, OpeningKind, Point, Project, Shape},
    reshape::{self, ReshapeCommand},
    roof::RoofSpec,
    roof_contour::RoofContour,
    stairs::StairSpec,
    storage,
    zones::ZoneSpec,
};
use std::collections::BTreeMap;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}
fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<Point> {
    vec![p(x, y), p(x + w, y), p(x + w, y + h), p(x, y + h)]
}
fn fixture() -> (Project, BTreeMap<&'static str, u64>) {
    let mut project = Project::default();
    let mut ids = BTreeMap::new();
    let wall = project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: p(0., 0.),
            end: p(8., 0.),
            thickness: 0.2,
            height: 3.,
        },
    );
    ids.insert("wall", wall);
    let opening = project.add(
        0,
        Material::Timber,
        Shape::Opening {
            host_wall: wall,
            kind: OpeningKind::Door,
            width: 1.,
            height: 2.,
            sill: 0.,
            offset: 2.,
        },
    );
    ids.insert("opening", opening);
    let shapes = [
        (
            "drafting",
            Shape::Drafting {
                spec: DraftingSpec {
                    geometry: DraftingGeometry::Text {
                        position: p(12., 1.),
                        text: "A".into(),
                        height: 0.2,
                        angle_degrees: 15.,
                        width_factor: 1.,
                    },
                    style: Default::default(),
                    source_identity: None,
                },
            },
        ),
        (
            "mass",
            Shape::ConceptMass {
                spec: ConceptMassSpec {
                    outline: rectangle(15., 0., 4., 3.),
                    height: 5.,
                    ..Default::default()
                },
            },
        ),
        (
            "zone",
            Shape::Zone {
                spec: ZoneSpec {
                    surface: Default::default(),
                    purpose: "test".into(),
                    outline: rectangle(22., 0., 4., 3.),
                    holes: vec![],
                    height: 3.,
                    bottom_offset: 0.3,
                    label_position: Some(p(24., 1.)),
                },
            },
        ),
        (
            "roof",
            Shape::Roof {
                spec: RoofSpec {
                    contour: None,
                    pivot_start: p(30., 0.),
                    pivot_end: p(34., 0.),
                    rise_left: true,
                    min: p(30., 0.),
                    max: p(34., 3.),
                    pitch: 30.,
                    thickness: 0.2,
                    pivot_offset: 4.,
                },
            },
        ),
        (
            "beam",
            Shape::Beam {
                start: p(40., 0.),
                end: p(44., 0.),
                width: 0.3,
                height: 0.6,
                top_offset: 3.,
                slant_angle: 12.,
                arc: None,
            },
        ),
        (
            "column",
            Shape::Column {
                center: p(50., 0.),
                section: ColumnSection::Rectangular {
                    width: 0.4,
                    depth: 0.6,
                },
                height: 3.,
                bottom_offset: 0.4,
                axis_rotation: 23.,
                inclination: None,
                plan: Default::default(),
            },
        ),
        (
            "slab",
            Shape::Slab {
                min: p(55., 0.),
                max: p(59., 3.),
                thickness: 0.25,
                exclude_from_gfa: false,
                corner_radius: 0.0,
                top_chamfer: 0.0,
            },
        ),
        (
            "stair",
            Shape::Stair {
                spec: StairSpec {
                    start: p(62., 0.),
                    end: p(66.8, 0.),
                    ..Default::default()
                },
            },
        ),
        (
            "polyline",
            Shape::Polyline {
                points: vec![p(72., 0.), p(75., 0.)],
                arcs: vec![Some(ArcSegment {
                    radius: 2.,
                    clockwise: false,
                    large_arc: false,
                })],
            },
        ),
    ];
    for (name, shape) in shapes {
        ids.insert(name, project.add(0, Material::Concrete, shape));
    }
    assert_eq!(project.elements.len(), 11);
    project.validate().unwrap();
    (project, ids)
}
fn shape(project: &Project, id: u64) -> &Shape {
    &project.elements.iter().find(|e| e.id == id).unwrap().shape
}
fn command(ids: Vec<u64>, thickness: bool) -> ReshapeCommand {
    ReshapeCommand::Resize {
        ids,
        origin: p(1., 1.),
        scale: 2.,
        thickness,
        text: true,
    }
}

#[test]
fn resize_mixed_all_shape_families_preserves_authored_verticals_and_shared_history() {
    let (initial, ids) = fixture();
    for thickness in [false, true] {
        let mut editor = Editor::new(initial.clone());
        editor
            .reshape(command(ids.values().copied().collect(), thickness))
            .unwrap();
        let after = editor.project.clone();
        assert_eq!(after.elements.len(), initial.elements.len());
        let Shape::Wall {
            start,
            end,
            thickness: t,
            height,
        } = shape(&after, ids["wall"])
        else {
            panic!()
        };
        assert_eq!((*start, *end), (p(-1., -1.), p(15., -1.)));
        assert_eq!((*t, *height), if thickness { (0.4, 6.) } else { (0.2, 3.) });
        let Shape::Opening {
            offset,
            width,
            height,
            sill,
            ..
        } = shape(&after, ids["opening"])
        else {
            panic!()
        };
        assert_eq!((*offset, *width, *height, *sill), (4., 2., 2., 0.));
        let Shape::Beam {
            start,
            end,
            width,
            height,
            top_offset,
            slant_angle,
            ..
        } = shape(&after, ids["beam"])
        else {
            panic!()
        };
        assert_eq!((*start, *end), (p(79., -1.), p(87., -1.)));
        assert_eq!(
            (*width, *height),
            if thickness { (0.6, 1.2) } else { (0.3, 0.6) }
        );
        assert_eq!((*top_offset, *slant_angle), (3., 12.));
        let Shape::Column {
            center,
            section,
            height,
            bottom_offset,
            axis_rotation,
            ..
        } = shape(&after, ids["column"])
        else {
            panic!()
        };
        assert_eq!(*center, p(99., -1.));
        assert_eq!(
            *section,
            if thickness {
                ColumnSection::Rectangular {
                    width: 0.8,
                    depth: 1.2,
                }
            } else {
                ColumnSection::Rectangular {
                    width: 0.4,
                    depth: 0.6,
                }
            }
        );
        assert_eq!((*height, *bottom_offset, *axis_rotation), (3., 0.4, 23.));
        let Shape::Roof { spec } = shape(&after, ids["roof"]) else {
            panic!()
        };
        assert_eq!(
            (spec.pivot_start, spec.pivot_end, spec.min, spec.max),
            (p(59., -1.), p(67., -1.), p(59., -1.), p(67., 5.))
        );
        assert_eq!(
            (spec.pitch, spec.pivot_offset, spec.thickness),
            (30., 4., 0.2)
        );
        let Shape::Stair { spec } = shape(&after, ids["stair"]) else {
            panic!()
        };
        assert_eq!(
            (
                spec.total_rise,
                spec.risers,
                spec.slab_thickness,
                spec.handrail_height
            ),
            (3.2, 18, 0.1, 1.)
        );
        assert_eq!(spec.width, 2.2);
        let Shape::ConceptMass { spec } = shape(&after, ids["mass"]) else {
            panic!()
        };
        assert_eq!(spec.height, 5.);
        let Shape::Zone { spec } = shape(&after, ids["zone"]) else {
            panic!()
        };
        assert_eq!((spec.height, spec.bottom_offset), (3., 0.3));
        assert_eq!(spec.label_position, Some(p(47., 1.)));
        let Shape::Slab { thickness: t, .. } = shape(&after, ids["slab"]) else {
            panic!()
        };
        assert_eq!(*t, 0.25);
        assert_eq!(editor.undo.len(), 1);
        editor.undo();
        assert_eq!(editor.project, initial);
        editor.redo();
        assert_eq!(editor.project, after);
        let path = std::env::temp_dir().join(format!(
            "oa-resize-shapes-{}-{}.json",
            std::process::id(),
            thickness
        ));
        storage::save(&after, &path).unwrap();
        assert_eq!(storage::load(&path).unwrap(), after);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn resize_roof_holes_curved_beam_and_circular_inclined_column_keep_typed_parameters() {
    let (mut initial, ids) = fixture();
    let roof = initial
        .elements
        .iter_mut()
        .find(|e| e.id == ids["roof"])
        .unwrap();
    let Shape::Roof { spec } = &mut roof.shape else {
        panic!()
    };
    spec.contour = Some(RoofContour {
        outer: rectangle(30., 0., 4., 3.),
        holes: vec![rectangle(31., 1., 1., 1.)],
    });
    let beam = initial
        .elements
        .iter_mut()
        .find(|e| e.id == ids["beam"])
        .unwrap();
    let Shape::Beam {
        arc, slant_angle, ..
    } = &mut beam.shape
    else {
        panic!()
    };
    *arc = Some(ArcSegment {
        radius: 3.,
        clockwise: true,
        large_arc: false,
    });
    *slant_angle = 0.;
    let column = initial
        .elements
        .iter_mut()
        .find(|e| e.id == ids["column"])
        .unwrap();
    let Shape::Column {
        section,
        inclination,
        ..
    } = &mut column.shape
    else {
        panic!()
    };
    *section = ColumnSection::Circular { diameter: 0.6 };
    *inclination = Some(openarchi_core::column_inclination::ColumnInclination {
        slant_degrees: 80.,
        direction_degrees: 35.,
    });
    initial.validate().unwrap();
    let (after, _) = reshape::candidate(
        &initial,
        &command(vec![ids["roof"], ids["beam"], ids["column"]], true),
    )
    .unwrap();
    let Shape::Roof { spec } = shape(&after, ids["roof"]) else {
        panic!()
    };
    assert_eq!(
        spec.contour.as_ref().unwrap().holes[0],
        rectangle(61., 1., 2., 2.)
    );
    assert_eq!(
        spec.contour.as_ref().unwrap().bounds(),
        Some((spec.min, spec.max))
    );
    let Shape::Beam { arc, .. } = shape(&after, ids["beam"]) else {
        panic!()
    };
    assert_eq!(
        *arc,
        Some(ArcSegment {
            radius: 6.,
            clockwise: true,
            large_arc: false
        })
    );
    let Shape::Column {
        section,
        inclination,
        height,
        bottom_offset,
        ..
    } = shape(&after, ids["column"])
    else {
        panic!()
    };
    assert_eq!(*section, ColumnSection::Circular { diameter: 1.2 });
    assert_eq!(
        *inclination,
        Some(openarchi_core::column_inclination::ColumnInclination {
            slant_degrees: 80.,
            direction_degrees: 35.
        })
    );
    assert_eq!((*height, *bottom_offset), (3., 0.4));
}

#[test]
fn resize_mixed_invalid_locked_group_and_host_guards_are_atomic_and_generic_transform_stays_restricted()
 {
    let (initial, ids) = fixture();
    let all = ids.values().copied().collect::<Vec<_>>();
    for scale in [f64::NAN, 0., -2., 1000.] {
        let mut editor = Editor::new(initial.clone());
        assert!(
            editor
                .reshape(ReshapeCommand::Resize {
                    ids: all.clone(),
                    origin: p(1., 1.),
                    scale,
                    thickness: true,
                    text: true,
                })
                .is_err()
        );
        assert_eq!(editor.project, initial);
        assert!(editor.undo.is_empty());
        assert!(editor.redo.is_empty());
    }
    let mut grouped = initial.clone();
    grouped
        .edit_state
        .groups
        .push(vec![ids["roof"], ids["column"]]);
    assert!(reshape::candidate(&grouped, &command(all.clone(), false)).is_err());
    grouped.edit_state.suspend_groups = true;
    let (after, _) = reshape::candidate(&grouped, &command(all.clone(), false)).unwrap();
    assert_eq!(after.edit_state, grouped.edit_state);
    let mut locked = initial.clone();
    locked.edit_state.locked.insert(ids["opening"]);
    assert!(reshape::candidate(&locked, &command(vec![ids["wall"], ids["roof"]], false)).is_err());
    assert!(reshape::candidate(&initial, &command(vec![ids["opening"]], false)).is_err());
    let mut editor = Editor::new(initial.clone());
    editor.set_selection(vec![ids["roof"]]);
    assert!(
        editor
            .edit(EditCommand::Transform {
                offset: Point::default(),
                origin: Point::default(),
                angle: 0.,
                scale: 2.,
                mirror: false,
                copies: 0
            })
            .is_err()
    );
    assert_eq!(editor.project, initial);
}

#[test]
fn resize_text_option_always_moves_anchor_and_only_scales_height_when_requested() {
    let (initial, ids) = fixture();
    for text in [false, true] {
        let (after, _) = reshape::candidate(
            &initial,
            &ReshapeCommand::Resize {
                ids: vec![ids["drafting"], ids["polyline"]],
                origin: p(1., 1.),
                scale: 2.,
                thickness: false,
                text,
            },
        )
        .unwrap();
        let Shape::Drafting { spec } = shape(&after, ids["drafting"]) else {
            panic!()
        };
        let DraftingGeometry::Text {
            position,
            height,
            angle_degrees,
            width_factor,
            text: content,
        } = &spec.geometry
        else {
            panic!()
        };
        assert_eq!(*position, p(23., 1.));
        assert_eq!(*height, if text { 0.4 } else { 0.2 });
        assert_eq!(
            (*angle_degrees, *width_factor, content.as_str()),
            (15., 1., "A")
        );
        let Shape::Polyline { points, arcs } = shape(&after, ids["polyline"]) else {
            panic!()
        };
        assert_eq!(points[0], p(143., -1.));
        assert_eq!(arcs[0].unwrap().radius, 4.);
    }
}
