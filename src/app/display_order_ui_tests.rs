#[test]
fn display_order_plan_mesh_sequence_crosses_wall_and_fill_and_undo() {
    use crate::drafting::{DraftingGeometry, DraftingSpec, DraftingStyle};
    let (ctx, mut app) = setup();
    app.host.document.editor.project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(-2., 0.),
            end: Point::new(2., 0.),
            thickness: 0.4,
            height: 3.,
        },
    );
    let fill = app.host.document.editor.project.add(
        0,
        Material::Plaster,
        Shape::Drafting {
            spec: DraftingSpec {
                geometry: DraftingGeometry::Fill {
                    rings: vec![geometry::rectangle_polygon(
                        Point::new(-1., -1.),
                        Point::new(1., 1.),
                    )],
                },
                style: DraftingStyle {
                    fill_rgb: Some([234, 12, 34]),
                    ..Default::default()
                },
                source_identity: None,
            },
        },
    );
    let meshes = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Mesh(m) if !m.vertices.is_empty() => Some(m.vertices[0].color),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let red = Color32::from_rgb(234, 12, 34);
    let before = meshes(&plan_frame_output(&ctx, &mut app, vec![]));
    assert_eq!(before.len(), 2);
    assert_eq!(before[0], red);
    assert_ne!(before[1], red);
    app.host.document.editor.set_selection(vec![fill]);
    app.dispatch_edit("Bring to Front");
    app.host.document.editor.set_selection(vec![]);
    let after = meshes(&plan_frame_output(&ctx, &mut app, vec![]));
    assert_eq!(after.len(), 2);
    assert_eq!(after[1], red);
    app.host.document.editor.undo();
    assert_eq!(meshes(&plan_frame_output(&ctx, &mut app, vec![])), before);
}

#[test]
fn display_order_zone_stamp_is_painted_after_structure_while_fill_stays_below() {
    let (ctx, mut app) = setup();
    app.host.document.editor.project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(-2., 0.),
            end: Point::new(2., 0.),
            thickness: 0.4,
            height: 3.,
        },
    );
    let zone = app.host.document.editor.project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: crate::zones::ZoneSpec {
                surface: Default::default(),
                purpose: "test".into(),
                outline: geometry::rectangle_polygon(Point::new(-1., -1.), Point::new(1., 1.)),
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    let out = plan_frame_output(&ctx, &mut app, vec![]);
    let wall = out
        .shapes
        .iter()
        .rposition(|s| matches!(&s.shape,egui::Shape::Mesh(m) if !m.vertices.is_empty()))
        .unwrap();
    let stamp=out.shapes.iter().position(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains(&format!("Z{zone:03}")))).unwrap();
    assert!(
        stamp > wall,
        "annotation is rendered ahead of wall, independently of zone fill"
    );
}

#[test]
fn display_order_zone_fill_paints_above_slab_and_below_wall() {
    let (ctx, mut app) = setup();
    app.host.document.editor.project.add(
        0,
        Material::Concrete,
        Shape::Slab {
            min: Point::new(-3., -3.),
            max: Point::new(3., 3.),
            thickness: 0.2,
            exclude_from_gfa: false,
            corner_radius: 0.0,
            top_chamfer: 0.0,
        },
    );
    let zone = app.host.document.editor.project.add(
        0,
        Material::Plaster,
        Shape::Zone {
            spec: crate::zones::ZoneSpec {
                surface: Default::default(),
                purpose: "living".into(),
                outline: geometry::rectangle_polygon(Point::new(-2., -2.), Point::new(2., 2.)),
                holes: vec![],
                height: 3.,
                bottom_offset: 0.,
                label_position: None,
            },
        },
    );
    app.host.document.editor.project.add(
        0,
        Material::Concrete,
        Shape::Wall {
            start: Point::new(-2., 0.),
            end: Point::new(2., 0.),
            thickness: 0.4,
            height: 3.,
        },
    );
    let out = plan_frame_output(&ctx, &mut app, vec![]);
    let first_mesh = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, egui::Shape::Mesh(m) if !m.vertices.is_empty()))
        .unwrap();
    let last_mesh = out
        .shapes
        .iter()
        .rposition(|s| matches!(&s.shape, egui::Shape::Mesh(m) if !m.vertices.is_empty()))
        .unwrap();
    let zone_rgb = crate::zones::surfaces::zone_category_color("living");
    let zone_fill_color = Color32::from_rgb(
        (zone_rgb[0] * 255.) as u8,
        (zone_rgb[1] * 255.) as u8,
        (zone_rgb[2] * 255.) as u8,
    )
    .gamma_multiply(0.32);
    let zone_pos = out
        .shapes
        .iter()
        .position(|s| match &s.shape {
            egui::Shape::Mesh(m) if !m.vertices.is_empty() => {
                m.vertices[0].color == zone_fill_color
            }
            egui::Shape::Path(p) => p.fill == zone_fill_color,
            _ => false,
        })
        .expect("zone fill shape must be painted");
    let stamp = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(&format!("Z{zone:03}"))))
        .unwrap();
    assert!(first_mesh < zone_pos, "slab must paint behind zone fill");
    assert!(zone_pos < last_mesh, "zone fill must paint behind wall");
    assert!(last_mesh < stamp, "zone stamp must paint ahead of wall");
}
