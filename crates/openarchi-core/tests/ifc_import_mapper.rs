//! Fixture-driven tests for the IFC intermediate model and honest mapper.
//! Fixtures under tests/fixtures/ifc_probe are real `openbim-ifc` v0.6.2 output
//! from the probe round-trip model; no external binary is needed at test time.

use openarchi_core::ifc_import::{
    IfcEntityInput, IfcImportInput, ProxyRole, SpatialKind, map_import, parse_mtl_colors,
    parse_obj_meshes, parse_select_entities, parse_spatial_tree, parse_validation_output,
};
use openarchi_core::model::{Project, Shape};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ifc_probe")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fixture_input() -> IfcImportInput {
    let spatial = parse_spatial_tree(&fixture("tree.txt"));
    let mut entities = Vec::new();
    for kind in [
        "IfcWall",
        "IfcSlab",
        "IfcColumn",
        "IfcBeam",
        "IfcSpace",
        "IfcGrid",
        "IfcBuildingStorey",
    ] {
        entities.extend(parse_select_entities(&fixture(&format!("select_{kind}.json"))).unwrap());
    }
    let support_names = [
        "IfcProduct",
        "IfcProductDefinitionShape",
        "IfcShapeRepresentation",
        "IfcStyledItem",
        "IfcSurfaceStyle",
        "IfcSurfaceStyleRendering",
        "IfcColourRgb",
        "IfcExtrudedAreaSolid",
        "IfcRectangleProfileDef",
        "IfcArbitraryClosedProfileDef",
        "IfcPolyline",
        "IfcCartesianPoint",
        "IfcDirection",
        "IfcLocalPlacement",
        "IfcAxis2Placement3D",
        "IfcAxis2Placement2D",
        "IfcSIUnit",
        "IfcProject",
        "IfcSite",
        "IfcBuilding",
        "IfcRelContainedInSpatialStructure",
        "IfcRelAggregates",
        "IfcRelVoidsElement",
        "IfcRelFillsElement",
        "IfcRelDefinesByProperties",
        "IfcPropertySet",
        "IfcPropertySingleValue",
        "IfcFacetedBrep",
        "IfcClosedShell",
        "IfcFace",
        "IfcFaceBound",
        "IfcPolyLoop",
        "IfcMappedItem",
        "IfcRepresentationMap",
        "IfcCartesianTransformationOperator3D",
    ];
    let mut support_entities = Vec::new();
    for kind in support_names {
        support_entities
            .extend(parse_select_entities(&fixture(&format!("select_{kind}.json"))).unwrap());
    }
    let colors = parse_mtl_colors(&fixture("mesh_sample.mtl"));
    let mut meshes = parse_obj_meshes(&fixture("mesh_sample.obj"));
    for mesh in &mut meshes {
        mesh.material_color = mesh
            .material
            .as_deref()
            .and_then(|name| colors.get(name).copied());
    }
    IfcImportInput {
        spatial,
        entities,
        support_entities,
        meshes,
    }
}

#[test]
fn spatial_tree_and_storey_mapping_counts_from_real_probe_tree() {
    let tree = parse_spatial_tree(&fixture("tree.txt"));
    assert_eq!(tree.roots.len(), 1);
    assert_eq!(tree.roots[0].kind, SpatialKind::Project);
    let mapped = map_import(&fixture_input());
    assert_eq!(mapped.receipt.spatial_counts.get("IfcProject"), Some(&1));
    assert_eq!(mapped.receipt.spatial_counts.get("IfcSite"), Some(&1));
    assert_eq!(mapped.receipt.spatial_counts.get("IfcBuilding"), Some(&1));
    assert_eq!(
        mapped.receipt.spatial_counts.get("IfcBuildingStorey"),
        Some(&3)
    );
    assert_eq!(mapped.receipt.spatial_counts.get("IfcSpace"), Some(&36));
    assert_eq!(mapped.stories.len(), 3);
    assert_eq!(mapped.stories[0].name, "Ground floor");
    assert_eq!(mapped.stories[1].name, "First floor");
    assert_eq!(mapped.stories[2].name, "Roof level");
    assert!(mapped.grids.is_empty());
    assert_eq!(mapped.receipt.zone_reference_count, 36);
    assert_eq!(mapped.stories[0].elevation, 0.0);
    assert_eq!(mapped.stories[1].elevation, 3.2);
    assert_eq!(mapped.stories[2].elevation, 6.4);
}

#[test]
fn semantic_entities_keep_global_id_and_story_from_tree() {
    let mapped = map_import(&fixture_input());
    let walls: Vec<_> = mapped
        .semantic
        .iter()
        .filter(|item| item.entity_type == "IfcWall")
        .collect();
    let slabs = mapped
        .semantic
        .iter()
        .filter(|item| item.entity_type == "IfcSlab")
        .count();
    let columns = mapped
        .semantic
        .iter()
        .filter(|item| item.entity_type == "IfcColumn")
        .count();
    assert_eq!(walls.len(), 29);
    assert_eq!(slabs, 11);
    assert_eq!(columns, 2);
    assert_eq!(mapped.receipt.semantic_by_type.get("IfcWall"), Some(&29));
    let parapet = walls
        .iter()
        .find(|item| item.name.as_deref() == Some("V.L0.Ext.S"))
        .unwrap();
    assert_eq!(parapet.global_id.as_deref(), Some("23siiPMdMaT42E4qnAi5mE"));
    assert_eq!(parapet.story.as_deref(), Some("Ground floor"));
    assert!(!parapet.degraded);
    assert_eq!(mapped.receipt.attribute_missing_count, 0);
    assert_eq!(mapped.receipt.unrecognized_count, 0);
    assert!(mapped.receipt.mesh_proxy_count >= 2);
    assert_eq!(mapped.mesh_proxies.len(), mapped.receipt.mesh_proxy_count);
    assert_eq!(mapped.mesh_proxies[0].role, ProxyRole::SemanticElement);
    assert_eq!(
        mapped.mesh_proxies[0].global_id.as_deref(),
        Some("23siiPMdMaT42E4qnAi5mE")
    );
    assert_eq!(mapped.mesh_proxies[0].name.as_deref(), Some("V.L0.Ext.S"));
    assert_eq!(mapped.mesh_proxies[0].role, ProxyRole::SemanticElement);
    assert_eq!(mapped.mesh_proxies[0].color, Some([227, 222, 204]));
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(built.parametric_rebuild_count, 0);
    assert_eq!(built.mesh_fallback_count, mapped.mesh_proxies.len());
    assert!(
        built
            .fallback_issues
            .iter()
            .any(|issue| issue.entity_type.as_deref() == Some("IfcWall"))
    );
}

#[test]
fn null_and_mistyped_attributes_degrade_into_receipt_without_failure() {
    let mut values = BTreeMap::new();
    values.insert("Elevation".to_string(), serde_json::json!({"nested": true}));
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDING #2 'B'\n   └─ IFCBUILDINGSTOREY #3 'L1'\n",
        ),
        entities: vec![
            IfcEntityInput {
                id: Some(10),
                entity_type: Some("IfcWall".into()),
                global_id: Some("G-WALL-1".into()),
                name: None,
                values,
            },
            IfcEntityInput {
                id: Some(11),
                entity_type: Some("IfcSlab".into()),
                global_id: None,
                name: Some("slab with null name".into()),
                values: BTreeMap::new(),
            },
            IfcEntityInput {
                id: Some(12),
                entity_type: Some("IfcSpace".into()),
                global_id: Some("G-SPACE-1".into()),
                name: None,
                values: BTreeMap::new(),
            },
            IfcEntityInput {
                id: Some(13),
                entity_type: Some("IfcAlienWidget".into()),
                global_id: Some("G-ALIEN".into()),
                name: Some("mystery".into()),
                values: BTreeMap::new(),
            },
            IfcEntityInput {
                id: Some(14),
                entity_type: Some("IfcDoor".into()),
                global_id: Some("G-DOOR".into()),
                name: Some("door".into()),
                values: BTreeMap::new(),
            },
        ],
        support_entities: Vec::new(),
        meshes: vec![],
    };
    let mapped = map_import(&input);
    assert_eq!(mapped.stories.len(), 1);
    assert_eq!(mapped.stories[0].name, "L1");
    assert_eq!(mapped.stories[0].elevation, 0.0);
    assert_eq!(mapped.receipt.attribute_missing_count, 4);
    assert_eq!(mapped.receipt.unrecognized_count, 1);
    assert_eq!(mapped.receipt.unrecognized[0].reason, "unsupported_type");
    assert_eq!(mapped.receipt.mesh_only_count, 1);
    assert_eq!(mapped.receipt.mesh_only_by_type.get("IfcDoor"), Some(&1));
    assert!(
        mapped
            .receipt
            .attribute_missing
            .iter()
            .any(|i| i.reason == "missing_name")
    );
    assert!(
        mapped
            .receipt
            .attribute_missing
            .iter()
            .any(|i| i.reason == "missing_global_id")
    );
    assert!(mapped.zone_references.len() == 1);
    assert!(mapped.zone_references[0].degraded);
    let receipt_json = serde_json::to_string(&mapped.receipt).unwrap();
    let round: openarchi_core::ifc_import::ImportReceipt =
        serde_json::from_str(&receipt_json).unwrap();
    assert_eq!(round, mapped.receipt);
}

#[test]
fn validation_fixture_and_mesh_parser_are_tolerant() {
    let validation = parse_validation_output(&fixture("validate.txt"), Some(0));
    assert!(validation.passed);
    assert!(validation.conformant);
    assert!(validation.output.contains("IFC4"));
    let failed = parse_validation_output("findings: 1 error", Some(1));
    assert!(!failed.passed);
    assert!(!failed.findings.is_empty());
    let meshes =
        parse_obj_meshes("o ID IfcWall w\nv 0 0 0\nv 1 0 0\nv 1 1 0\nf 1 2 3\nv bad x y\n");
    assert_eq!(meshes.len(), 1);
    assert_eq!(meshes[0].vertices.len(), 3);
    assert_eq!(meshes[0].faces, vec![[0, 1, 2]]);
    assert_eq!(meshes[0].name.as_deref(), Some("w"));
    let entities = parse_select_entities(
        r#"{"count":2,"entities":[{"id":"x","name":null,"values":null},{"type":"IfcWall"}]}"#,
    )
    .unwrap();
    assert_eq!(entities.len(), 2);
    assert!(entities[0].id.is_none());
    assert!(entities[0].name.is_none());
    assert!(entities[1].global_id.is_none());
}

#[test]
fn space_reference_and_mesh_role_are_distinct_from_editable_zone() {
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDING #2 'B'\n   └─ IFCBUILDINGSTOREY #3 'L1'\n      └─ IFCSPACE #4 'Room'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(4),
            entity_type: Some("IfcSpace".into()),
            global_id: Some("G-ROOM".into()),
            name: Some("Room".into()),
            values: BTreeMap::new(),
        }],
        support_entities: Vec::new(),
        meshes: vec![openarchi_core::ifc_import::IfcMeshRef {
            global_id: Some("G-ROOM".into()),
            entity_type: Some("IfcSpace".into()),
            name: Some("Room".into()),
            material: None,
            material_color: None,
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.]],
            faces: vec![[0, 1, 2]],
        }],
    };
    let mapped = map_import(&input);
    assert_eq!(mapped.zone_references.len(), 1);
    assert_eq!(mapped.zone_references[0].mesh_index, Some(0));
    assert_eq!(mapped.mesh_proxies[0].role, ProxyRole::SpaceReference);
    assert_eq!(mapped.mesh_proxies[0].story.as_deref(), Some("L1"));
    assert_eq!(mapped.receipt.zone_reference_count, 1);
}

fn test_entity(
    id: u64,
    entity_type: &str,
    global_id: Option<&str>,
    name: Option<&str>,
    values: serde_json::Value,
) -> IfcEntityInput {
    IfcEntityInput {
        id: Some(id),
        entity_type: Some(entity_type.into()),
        global_id: global_id.map(str::to_owned),
        name: name.map(str::to_owned),
        values: serde_json::from_value(values).unwrap(),
    }
}

#[test]
fn extruded_products_rebuild_natively_and_degrade_invalid_ones_to_mesh() {
    let mut support = vec![
        test_entity(
            200,
            "IfcLocalPlacement",
            None,
            None,
            serde_json::json!({"RelativePlacement": {"id": 201}}),
        ),
        test_entity(
            201,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 202}}),
        ),
        test_entity(
            202,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
        ),
        test_entity(
            150,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 0.0, 1.0]}),
        ),
        test_entity(
            151,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 0.0, -1.0]}),
        ),
        test_entity(
            132,
            "IfcRectangleProfileDef",
            None,
            None,
            serde_json::json!({"XDim": 0.5, "YDim": 0.4}),
        ),
        test_entity(
            130,
            "IfcRectangleProfileDef",
            None,
            None,
            serde_json::json!({"XDim": 0.2, "YDim": 4.0}),
        ),
        test_entity(
            131,
            "IfcRectangleProfileDef",
            None,
            None,
            serde_json::json!({"XDim": 5.0, "YDim": 3.0}),
        ),
        test_entity(
            133,
            "IfcRectangleProfileDef",
            None,
            None,
            serde_json::json!({"XDim": 0.3, "YDim": 0.5}),
        ),
        test_entity(
            140,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 202}, "Axis": {"id": 141}, "RefDirection": {"id": 142}}),
        ),
        test_entity(
            141,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [1.0, 0.0, 0.0]}),
        ),
        test_entity(
            142,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 1.0, 0.0]}),
        ),
        test_entity(
            134,
            "IfcPolyline",
            None,
            None,
            serde_json::json!({"Points": [{"id": 161}, {"id": 162}, {"id": 163}, {"id": 164}, {"id": 161}]}),
        ),
        test_entity(
            161,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0]}),
        ),
        test_entity(
            162,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2.0, 0.0]}),
        ),
        test_entity(
            163,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2.0, 1.0]}),
        ),
        test_entity(
            164,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 1.0]}),
        ),
        test_entity(
            135,
            "IfcArbitraryClosedProfileDef",
            None,
            None,
            serde_json::json!({"OuterCurve": {"id": 134}}),
        ),
    ];
    let products = [
        (5u64, "IfcWall", "G-WALL", "wall"),
        (6, "IfcSlab", "G-SLAB", "slab"),
        (7, "IfcColumn", "G-COL", "column"),
        (8, "IfcBeam", "G-BEAM", "beam"),
        (9, "IfcWall", "G-BAD", "bad_wall"),
        (10, "IfcSlab", "G-POLY", "poly_slab"),
    ];
    let mut entities = Vec::new();
    for (index, (id, kind, global, name)) in products.iter().enumerate() {
        let pid = 100 + index as u64;
        let rid = 110 + index as u64;
        entities.push(IfcEntityInput {
            id: Some(*id),
            entity_type: Some((*kind).into()),
            global_id: Some((*global).into()),
            name: Some((*name).into()),
            values: BTreeMap::new(),
        });
        support.push(test_entity(
            *id,
            kind,
            Some(global),
            Some(name),
            serde_json::json!({"Representation": {"id": pid}, "ObjectPlacement": {"id": 200}}),
        ));
        support.push(test_entity(
            pid,
            "IfcProductDefinitionShape",
            None,
            None,
            serde_json::json!({"Representations": [{"id": rid}]}),
        ));
        let item_id = match index {
            0 => 120,
            1 => 121,
            2 => 122,
            3 => 123,
            4 => 124,
            _ => 125,
        };
        let item_type = if index == 4 {
            "IfcTriangulatedFaceSet"
        } else {
            "IfcExtrudedAreaSolid"
        };
        support.push(test_entity(
            rid,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": item_id}]}),
        ));
        if index != 4 {
            support.push(test_entity(item_id, item_type, None, None, serde_json::json!({"Position": {"id": if index == 3 { 140 } else { 201 }}, "SweptArea": {"id": match index { 0 => 130, 1 => 131, 2 => 132, 3 => 133, _ => 135 }}, "ExtrudedDirection": {"id": if index == 1 { 151 } else { 150 }}, "Depth": if index == 1 || index == 5 { 0.2 } else if index == 3 { 4.0 } else { 3.0 }})));
        }
    }
    let mut meshes = Vec::new();
    for (id, kind, global, name) in products {
        let _ = id;
        meshes.push(openarchi_core::ifc_import::IfcMeshRef {
            global_id: Some(global.into()),
            entity_type: Some(kind.into()),
            name: Some(name.into()),
            material: None,
            material_color: None,
            vertices: vec![[50., 0., 0.], [51., 0., 0.], [50., 1., 0.], [50., 0., 1.]],
            faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        });
    }
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   ├─ · IFCWALL #5 'wall'\n   ├─ · IFCSLAB #6 'slab'\n   ├─ · IFCCOLUMN #7 'column'\n   ├─ · IFCBEAM #8 'beam'\n   ├─ · IFCWALL #9 'bad_wall'\n   └─ · IFCSLAB #10 'poly_slab'\n",
        ),
        entities,
        support_entities: support,
        meshes,
    };
    let mapped = map_import(&input);
    assert_eq!(mapped.receipt.parametric_rebuild_count, 0);
    assert_eq!(mapped.receipt.fallback_issues.len(), 0);
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(
        built.parametric_rebuild_count, 5,
        "{:?}",
        built.fallback_issues
    );
    assert_eq!(built.mesh_fallback_count, 1);
    assert_eq!(built.parametric_rebuild_by_type.get("IfcWall"), Some(&1));
    assert_eq!(built.parametric_rebuild_by_type.get("IfcSlab"), Some(&2));
    assert_eq!(built.parametric_rebuild_by_type.get("IfcColumn"), Some(&1));
    assert_eq!(built.parametric_rebuild_by_type.get("IfcBeam"), Some(&1));
    assert_eq!(built.mesh_fallback_by_type.get("IfcWall"), Some(&1));
    assert_eq!(built.fallback_issues.len(), 1);
    assert_eq!(built.fallback_issues[0].global_id.as_deref(), Some("G-BAD"));
    let shapes: Vec<&Shape> = built.project.elements.iter().map(|e| &e.shape).collect();
    assert!(
        matches!(shapes[0], Shape::Wall { thickness, height, .. } if (*thickness - 0.2).abs() < 1e-6 && (*height - 3.0).abs() < 1e-6)
    );
    assert!(matches!(shapes[1], Shape::Slab { thickness, .. } if (*thickness - 0.2).abs() < 1e-6));
    assert!(built.project.elements[1].slab_contour.is_some());
    assert!(matches!(shapes[2], Shape::Column { height, .. } if (*height - 3.0).abs() < 1e-6));
    assert!(
        matches!(shapes[3], Shape::Beam { width, height, top_offset, .. } if (*width - 0.3).abs() < 1e-6 && (*height - 0.5).abs() < 1e-6 && (*top_offset - 0.25).abs() < 1e-6)
    );
    assert!(matches!(shapes[4], Shape::Morph { .. }));
    assert!(matches!(shapes[5], Shape::Slab { thickness, .. } if (*thickness - 0.2).abs() < 1e-6));
    assert!(built.project.elements[5].slab_contour.is_some());
}

#[test]
fn storey_mapping_uses_ifc_storeys_products_and_element_story_ownership() {
    let storeys = parse_select_entities(&fixture("select_IfcBuildingStorey.json")).unwrap();
    let products = parse_select_entities(&fixture("select_IfcProduct.json")).unwrap();
    let mut meshes = parse_obj_meshes(&fixture("mesh_sample.obj"));
    for mesh in &mut meshes {
        mesh.material_color = None;
    }
    let input = IfcImportInput {
        spatial: parse_spatial_tree(&fixture("tree.txt")),
        entities: storeys,
        support_entities: products,
        meshes,
    };
    let mapped = map_import(&input);
    let story_names: Vec<&str> = mapped.stories.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(story_names, ["Ground floor", "First floor", "Roof level"]);
    assert_eq!(
        mapped
            .stories
            .iter()
            .map(|s| s.elevation)
            .collect::<Vec<_>>(),
        [0.0, 3.2, 6.4]
    );
    let owned = mapped
        .mesh_proxies
        .iter()
        .filter(|p| p.story.is_some())
        .count();
    assert!(owned > 0, "IFC products must keep their storey ownership");
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(
        built.project.stories.len(),
        mapped.stories.len(),
        "imported project keeps all IFC mapped storeys"
    );
    let story_ids: std::collections::BTreeSet<u32> =
        built.project.stories.iter().map(|s| s.id).collect();
    let owned_elements = built
        .project
        .elements
        .iter()
        .filter(|e| story_ids.contains(&e.story))
        .count();
    assert_eq!(owned_elements, built.project.elements.len());
    assert!(owned_elements > 0);
    built
        .project
        .validate()
        .expect("imported project with mapped storeys validates");
}

#[test]
fn millimetre_storey_elevations_scale_to_metres_before_validation() {
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'L1'\n   └─ · IFCWALL #3 'wall'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(2),
            entity_type: Some("IfcBuildingStorey".into()),
            global_id: Some("G-STOREY".into()),
            name: Some("L1".into()),
            values: serde_json::from_value(serde_json::json!({"Elevation": 19200.0})).unwrap(),
        }],
        support_entities: vec![test_entity(
            8,
            "IfcSIUnit",
            None,
            None,
            serde_json::json!({"UnitType": "LENGTHUNIT", "Prefix": "MILLI", "Name": "METRE"}),
        )],
        meshes: vec![openarchi_core::ifc_import::IfcMeshRef {
            global_id: Some("G-WALL".into()),
            entity_type: Some("IfcWall".into()),
            name: Some("wall".into()),
            material: None,
            material_color: None,
            vertices: vec![
                [0., 0., 19.2],
                [2., 0., 19.2],
                [0., 2., 19.2],
                [0., 0., 22.2],
            ],
            faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        }],
    };
    let mapped = map_import(&input);
    assert_eq!(mapped.stories[0].elevation, 19.2);
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(built.project.stories[0].elevation, 19.2);
    if let Shape::Morph { spec } = &built.project.elements[0].shape {
        assert!((spec.vertices[0][2] - 0.0).abs() < 1e-9);
        assert!((spec.vertices[3][2] - 3.0).abs() < 1e-9);
    } else {
        panic!("fallback mesh must remain story-relative Morph");
    }
}

#[test]
fn semantic_layer_reads_spatial_tree_relations_and_properties_from_real_fixture() {
    let input = fixture_input();
    let mapped = map_import(&input);
    let layer = &mapped.semantics;
    assert!(layer.spatial_node_count() >= 3);
    assert!(!layer.elements.is_empty());
    assert!(!layer.relationships.is_empty());
    assert!(layer.property_count() > 0);
    assert_eq!(
        mapped.receipt.semantic_spatial_node_count,
        layer.spatial_node_count()
    );
    assert_eq!(
        mapped.receipt.semantic_element_count + mapped.receipt.semantic_opening_count,
        layer.elements.len()
    );
    assert_eq!(
        mapped.receipt.opening_element_excluded_count,
        mapped.receipt.semantic_opening_count
    );
    assert_eq!(
        mapped.receipt.semantic_relation_count,
        layer.relationships.len()
    );
    assert_eq!(
        mapped.receipt.semantic_property_count,
        layer.property_count()
    );
    let kinds: std::collections::BTreeSet<&str> = layer
        .relationships
        .iter()
        .map(|relation| relation.kind.as_str())
        .collect();
    for expected in [
        "IfcRelContainedInSpatialStructure",
        "IfcRelAggregates",
        "IfcRelVoidsElement",
        "IfcRelFillsElement",
    ] {
        assert!(kinds.contains(expected), "missing relation {expected}");
    }
    let wall = layer
        .elements
        .iter()
        .find(|element| element.global_id.as_deref() == Some("23siiPMdMaT42E4qnAi5mE"))
        .expect("fixture wall semantic record");
    assert_eq!(wall.entity_type, "IfcWall");
    assert_eq!(wall.name.as_deref(), Some("V.L0.Ext.S"));
    assert!(
        wall.property_sets
            .iter()
            .any(|set| !set.properties.is_empty()),
        "wall should carry parsed Pset properties"
    );
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    built
        .project
        .validate()
        .expect("semantic project validates");
    assert_eq!(built.project.ifc_semantics, *layer);
}

#[test]
fn structured_faceted_brep_topology_and_psets_attach_without_triangulation() {
    let support = vec![
        test_entity(
            8,
            "IfcSIUnit",
            None,
            None,
            serde_json::json!({"UnitType": "LENGTHUNIT", "Prefix": "MILLI", "Name": "METRE"}),
        ),
        test_entity(
            5,
            "IfcWall",
            Some("G-WALL"),
            Some("W"),
            serde_json::json!({"Representation": {"id": 10}, "ObjectPlacement": {"id": 200}}),
        ),
        test_entity(
            200,
            "IfcLocalPlacement",
            None,
            None,
            serde_json::json!({"RelativePlacement": {"id": 201}}),
        ),
        test_entity(
            201,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 202}, "Axis": {"id": 203}, "RefDirection": {"id": 204}}),
        ),
        test_entity(
            202,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [1000.0, 2000.0, 3000.0]}),
        ),
        test_entity(
            203,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 0.0, 1.0]}),
        ),
        test_entity(
            204,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 1.0, 0.0]}),
        ),
        test_entity(
            10,
            "IfcProductDefinitionShape",
            None,
            None,
            serde_json::json!({"Representations": [{"id": 11}]}),
        ),
        test_entity(
            11,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 12}]}),
        ),
        test_entity(
            12,
            "IfcFacetedBrep",
            None,
            None,
            serde_json::json!({"Outer": {"id": 13}}),
        ),
        test_entity(
            13,
            "IfcClosedShell",
            None,
            None,
            serde_json::json!({"CfsFaces": [{"id": 14}]}),
        ),
        test_entity(
            14,
            "IfcFace",
            None,
            None,
            serde_json::json!({"Bounds": [{"id": 15}, {"id": 16}]}),
        ),
        test_entity(
            15,
            "IfcFaceOuterBound",
            None,
            None,
            serde_json::json!({"Bound": {"id": 17}, "Orientation": true}),
        ),
        test_entity(
            16,
            "IfcFaceBound",
            None,
            None,
            serde_json::json!({"Bound": {"id": 18}, "Orientation": false}),
        ),
        test_entity(
            17,
            "IfcPolyLoop",
            None,
            None,
            serde_json::json!({"Polygon": [{"id": 20}, {"id": 21}, {"id": 22}, {"id": 23}]}),
        ),
        test_entity(
            18,
            "IfcPolyLoop",
            None,
            None,
            serde_json::json!({"Polygon": [{"id": 24}, {"id": 25}, {"id": 26}]}),
        ),
        test_entity(
            20,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
        ),
        test_entity(
            21,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 0.0, 0.0]}),
        ),
        test_entity(
            22,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 1000.0, 0.0]}),
        ),
        test_entity(
            23,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 1000.0, 0.0]}),
        ),
        test_entity(
            24,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [500.0, 500.0, 0.0]}),
        ),
        test_entity(
            25,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [1000.0, 500.0, 0.0]}),
        ),
        test_entity(
            26,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [1000.0, 800.0, 0.0]}),
        ),
        test_entity(
            30,
            "IfcPropertySet",
            None,
            Some("Pset_WallCommon"),
            serde_json::json!({"Name": "Pset_WallCommon", "HasProperties": [{"id": 31}, {"id": 32}]}),
        ),
        test_entity(
            31,
            "IfcPropertySingleValue",
            None,
            None,
            serde_json::json!({"Name": "IsExternal", "NominalValue": "true"}),
        ),
        test_entity(
            32,
            "IfcPropertySingleValue",
            None,
            None,
            serde_json::json!({"Name": "FireRating", "NominalValue": "2h"}),
        ),
        test_entity(
            40,
            "IfcRelDefinesByProperties",
            None,
            None,
            serde_json::json!({"RelatedObjects": [{"id": 5}], "RelatingPropertyDefinition": {"id": 30}}),
        ),
        test_entity(
            41,
            "IfcRelContainedInSpatialStructure",
            None,
            None,
            serde_json::json!({"RelatedElements": [{"id": 5}], "RelatingStructure": {"id": 2}}),
        ),
        test_entity(
            42,
            "IfcRelVoidsElement",
            None,
            None,
            serde_json::json!({"RelatingBuildingElement": {"id": 5}, "RelatedOpeningElement": {"id": 50}}),
        ),
        test_entity(
            43,
            "IfcRelFillsElement",
            None,
            None,
            serde_json::json!({"RelatingOpeningElement": {"id": 50}, "RelatedBuildingElement": {"id": 60}}),
        ),
        test_entity(
            44,
            "IfcRelAggregates",
            None,
            None,
            serde_json::json!({"RelatingObject": {"id": 2}, "RelatedObjects": [{"id": 5}]}),
        ),
    ];
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'L1'\n   └─ · IFCWALL #5 'W'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(5),
            entity_type: Some("IfcWall".into()),
            global_id: Some("G-WALL".into()),
            name: Some("W".into()),
            values: BTreeMap::new(),
        }],
        support_entities: support,
        meshes: vec![],
    };
    let mapped = map_import(&input);
    let layer = &mapped.semantics;
    assert_eq!(mapped.receipt.semantic_spatial_node_count, 2);
    assert_eq!(mapped.receipt.semantic_element_count, 1);
    assert_eq!(mapped.receipt.semantic_relation_count, 4);
    assert_eq!(mapped.receipt.semantic_property_count, 2);
    let element = &layer.elements[0];
    assert_eq!(element.entity_type, "IfcWall");
    assert_eq!(element.global_id.as_deref(), Some("G-WALL"));
    assert_eq!(element.property_sets.len(), 1);
    assert_eq!(element.property_sets[0].name, "Pset_WallCommon");
    assert_eq!(
        element.property_sets[0]
            .properties
            .iter()
            .map(|p| (p.name.as_str(), p.value.as_str()))
            .collect::<Vec<_>>(),
        [("IsExternal", "true"), ("FireRating", "2h")]
    );
    assert_eq!(element.breps.len(), 1);
    let brep = &element.breps[0];
    assert_eq!(brep.entity_type, "IfcFacetedBrep");
    assert_eq!(brep.vertices.len(), 7);
    assert_eq!(brep.vertices[0], [1.0, 2.0, 3.0]);
    assert_eq!(brep.vertices[1], [1.0, 4.0, 3.0]);
    assert_eq!(brep.vertices[2], [0.0, 4.0, 3.0]);
    assert_eq!(brep.vertices[3], [0.0, 2.0, 3.0]);
    assert_eq!(brep.faces.len(), 1);
    assert_eq!(brep.faces[0].bounds.len(), 2);
    assert!(brep.faces[0].bounds[0].outer);
    assert!(brep.faces[0].bounds[0].orientation);
    assert_eq!(brep.faces[0].bounds[0].vertices, [0, 1, 2, 3]);
    assert!(!brep.faces[0].bounds[1].outer);
    assert!(!brep.faces[0].bounds[1].orientation);
    assert_eq!(brep.faces[0].bounds[1].vertices, [4, 5, 6]);
    let kinds: Vec<&str> = layer
        .relationships
        .iter()
        .map(|r| r.kind.as_str())
        .collect();
    assert!(kinds.contains(&"IfcRelContainedInSpatialStructure"));
    assert!(kinds.contains(&"IfcRelVoidsElement"));
    assert!(kinds.contains(&"IfcRelFillsElement"));
    assert!(kinds.contains(&"IfcRelAggregates"));
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(
        built.project.elements.len(),
        1,
        "cache items={} normal={} simplified={} stories={:?}",
        built.project.ifc_brep_display.items.len(),
        built.project.ifc_brep_display.brep_display_count,
        built.project.ifc_brep_display.simplified_display_count,
        built.project.stories
    );
    assert_eq!(
        built.project.elements[0].semantic_key.as_deref(),
        Some("G-WALL")
    );
    assert_eq!(built.project.ifc_brep_display.brep_display_count, 1);
    assert_eq!(built.project.ifc_brep_display.simplified_display_count, 0);
    built
        .project
        .validate()
        .expect("Brep display project validates");
}

#[test]
fn cross_channel_brep_display_matches_mesh_world_position_and_z_floor() {
    use glam::DVec3;
    let box_vertices = [
        [0., 0., 0.],
        [4., 0., 0.],
        [4., 2., 0.],
        [0., 2., 0.],
        [0., 0., 3.],
        [4., 0., 3.],
        [4., 2., 3.],
        [0., 2., 3.],
    ];
    let box_faces = [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ];
    let placement = |p: [f64; 3]| -> [f64; 3] {
        // Placement chain: translate (10,20,5) and rotate +90deg about Z.
        let local = DVec3::new(p[0], p[1], p[2]);
        let rotated = DVec3::new(-local.y, local.x, local.z);
        let world = rotated + DVec3::new(10., 20., 5.);
        [world.x, world.y, world.z]
    };
    let mut support = vec![
        test_entity(
            200,
            "IfcLocalPlacement",
            None,
            None,
            serde_json::json!({"RelativePlacement": {"id": 201}}),
        ),
        test_entity(
            201,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 202}, "Axis": {"id": 203}, "RefDirection": {"id": 204}}),
        ),
        test_entity(
            202,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [10.0, 20.0, 5.0]}),
        ),
        test_entity(
            203,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 0.0, 1.0]}),
        ),
        test_entity(
            204,
            "IfcDirection",
            None,
            None,
            serde_json::json!({"DirectionRatios": [0.0, 1.0, 0.0]}),
        ),
        test_entity(
            5,
            "IfcWall",
            Some("G-WALL"),
            Some("WallBox"),
            serde_json::json!({"Representation": {"id": 10}, "ObjectPlacement": {"id": 200}}),
        ),
        test_entity(
            10,
            "IfcProductDefinitionShape",
            None,
            None,
            serde_json::json!({"Representations": [{"id": 11}]}),
        ),
        test_entity(
            11,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 12}]}),
        ),
        test_entity(
            12,
            "IfcFacetedBrep",
            None,
            None,
            serde_json::json!({"Outer": {"id": 13}}),
        ),
        test_entity(
            13,
            "IfcClosedShell",
            None,
            None,
            serde_json::json!({"CfsFaces": [{"id": 30},{"id": 31},{"id": 32},{"id": 33},{"id": 34},{"id": 35}]}),
        ),
    ];
    for (index, face) in box_faces.iter().enumerate() {
        let face_id = 30 + index as u64;
        let bound_id = 40 + index as u64;
        let loop_id = 50 + index as u64;
        support.push(test_entity(
            face_id,
            "IfcFace",
            None,
            None,
            serde_json::json!({"Bounds": [{"id": bound_id}]}),
        ));
        support.push(test_entity(
            bound_id,
            "IfcFaceOuterBound",
            None,
            None,
            serde_json::json!({"Bound": {"id": loop_id}, "Orientation": true}),
        ));
        support.push(test_entity(
            loop_id,
            "IfcPolyLoop",
            None,
            None,
            serde_json::json!({"Polygon": face.iter().map(|i| serde_json::json!({"id": 60 + *i as u64})).collect::<Vec<_>>()}),
        ));
    }
    for (index, vertex) in box_vertices.iter().enumerate() {
        support.push(test_entity(
            60 + index as u64,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": vertex}),
        ));
    }
    // Mesh channel: same component from the converter OBJ contract (world coords).
    let world_vertices: Vec<[f64; 3]> = box_vertices.iter().map(|v| placement(*v)).collect();
    let mesh_faces: Vec<[u32; 3]> = vec![
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   └─ · IFCWALL #5 'WallBox'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(5),
            entity_type: Some("IfcWall".into()),
            global_id: Some("G-WALL".into()),
            name: Some("WallBox".into()),
            values: BTreeMap::new(),
        }],
        support_entities: support,
        meshes: vec![openarchi_core::ifc_import::IfcMeshRef {
            global_id: Some("G-WALL".into()),
            entity_type: Some("IfcWall".into()),
            name: Some("WallBox".into()),
            material: None,
            material_color: None,
            vertices: world_vertices.clone(),
            faces: mesh_faces,
        }],
    };
    let mapped = map_import(&input);
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    let item = built
        .project
        .ifc_brep_display
        .item_by_global("G-WALL")
        .expect("Brep display item");
    let mut brep_lo = [f64::INFINITY; 3];
    let mut brep_hi = [f64::NEG_INFINITY; 3];
    for triangle in &item.triangles {
        for point in triangle {
            for axis in 0..3 {
                brep_lo[axis] = brep_lo[axis].min(point[axis]);
                brep_hi[axis] = brep_hi[axis].max(point[axis]);
            }
        }
    }
    let mut mesh_lo = [f64::INFINITY; 3];
    let mut mesh_hi = [f64::NEG_INFINITY; 3];
    for vertex in &world_vertices {
        for axis in 0..3 {
            mesh_lo[axis] = mesh_lo[axis].min(vertex[axis]);
            mesh_hi[axis] = mesh_hi[axis].max(vertex[axis]);
        }
    }
    let brep_center = [
        (brep_lo[0] + brep_hi[0]) * 0.5,
        (brep_lo[1] + brep_hi[1]) * 0.5,
        (brep_lo[2] + brep_hi[2]) * 0.5,
    ];
    let mesh_center = [
        (mesh_lo[0] + mesh_hi[0]) * 0.5,
        (mesh_lo[1] + mesh_hi[1]) * 0.5,
        (mesh_lo[2] + mesh_hi[2]) * 0.5,
    ];
    let distance = ((brep_center[0] - mesh_center[0]).powi(2)
        + (brep_center[1] - mesh_center[1]).powi(2)
        + (brep_center[2] - mesh_center[2]).powi(2))
    .sqrt();
    assert!(
        distance < 0.5,
        "Brep display center {brep_center:?} vs mesh channel center {mesh_center:?} distance={distance}"
    );
    assert_eq!(item.triangles.len(), 12);
    let mut all_lo_z = f64::INFINITY;
    for element in &built.project.elements {
        if let Shape::Morph { spec } = &element.shape {
            let elevation = built.project.elevation(element.story);
            for vertex in &spec.vertices {
                all_lo_z = all_lo_z.min(vertex[2] + elevation);
            }
        }
    }
    for item in &built.project.ifc_brep_display.items {
        for triangle in &item.triangles {
            for point in triangle {
                all_lo_z = all_lo_z.min(point[2]);
            }
        }
    }
    assert!(
        all_lo_z >= -1.0,
        "imported element bounding boxes must not sink below -1m, got {all_lo_z}"
    );
}

#[test]
fn mapped_item_window_brep_applies_mapping_target_and_enters_display() {
    let support = vec![
        test_entity(
            8,
            "IfcSIUnit",
            None,
            None,
            serde_json::json!({"UnitType": "LENGTHUNIT", "Prefix": "MILLI", "Name": "METRE"}),
        ),
        test_entity(
            5,
            "IfcWindow",
            Some("G-WIN"),
            Some("WindowBox"),
            serde_json::json!({"Representation": {"id": 10}}),
        ),
        test_entity(
            10,
            "IfcProductDefinitionShape",
            None,
            None,
            serde_json::json!({"Representations": [{"id": 11}]}),
        ),
        test_entity(
            11,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 12}]}),
        ),
        test_entity(
            12,
            "IfcMappedItem",
            None,
            None,
            serde_json::json!({"MappingSource": {"id": 13}, "MappingTarget": {"id": 220}}),
        ),
        test_entity(
            13,
            "IfcRepresentationMap",
            None,
            None,
            serde_json::json!({"MappingOrigin": {"id": 210}, "MappedRepresentation": {"id": 14}}),
        ),
        test_entity(
            210,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 211}}),
        ),
        test_entity(
            211,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
        ),
        test_entity(
            14,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 15}]}),
        ),
        test_entity(
            15,
            "IfcFacetedBrep",
            None,
            None,
            serde_json::json!({"Outer": {"id": 16}}),
        ),
        test_entity(
            16,
            "IfcClosedShell",
            None,
            None,
            serde_json::json!({"CfsFaces": [{"id": 17}]}),
        ),
        test_entity(
            17,
            "IfcFace",
            None,
            None,
            serde_json::json!({"Bounds": [{"id": 18}]}),
        ),
        test_entity(
            18,
            "IfcFaceOuterBound",
            None,
            None,
            serde_json::json!({"Bound": {"id": 19}, "Orientation": true}),
        ),
        test_entity(
            19,
            "IfcPolyLoop",
            None,
            None,
            serde_json::json!({"Polygon": [{"id": 20}, {"id": 21}, {"id": 22}, {"id": 23}]}),
        ),
        test_entity(
            20,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 0.0, 0.0]}),
        ),
        test_entity(
            21,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 1000.0, 0.0]}),
        ),
        test_entity(
            22,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 1000.0, 2000.0]}),
        ),
        test_entity(
            23,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [2000.0, 0.0, 2000.0]}),
        ),
        test_entity(
            220,
            "IfcCartesianTransformationOperator3D",
            None,
            None,
            serde_json::json!({"LocalOrigin": {"id": 221}, "Scale": 1.0}),
        ),
        test_entity(
            221,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [500.0, 150.0, 0.0]}),
        ),
    ];
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   └─ · IFCWINDOW #5 'WindowBox'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(5),
            entity_type: Some("IfcWindow".into()),
            global_id: Some("G-WIN".into()),
            name: Some("WindowBox".into()),
            values: BTreeMap::new(),
        }],
        support_entities: support,
        meshes: vec![],
    };
    let mapped = map_import(&input);
    let element = mapped
        .semantics
        .elements
        .iter()
        .find(|e| e.global_id.as_deref() == Some("G-WIN"))
        .unwrap();
    assert_eq!(element.entity_type, "IfcWindow");
    assert_eq!(element.breps.len(), 1);
    assert_eq!(element.breps[0].vertices[0], [2.5, 0.15, 0.0]);
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(built.project.ifc_brep_display.brep_display_count, 1);
    let item = built
        .project
        .ifc_brep_display
        .item_by_global("G-WIN")
        .unwrap();
    assert!(!item.simplified);
    assert!(!item.triangles.is_empty());
    assert!(built.project.elements.iter().any(|e| {
        e.semantic_key.as_deref() == Some("G-WIN")
            && e.scope.as_deref() == Some("ifc_import:IfcWindow")
    }));
    built
        .project
        .validate()
        .expect("mapped window project validates");
}

#[test]
fn mapped_item_window_parses_shell_based_surface_model_glass_alongside_brep_frame() {
    let support = vec![
        test_entity(
            8,
            "IfcSIUnit",
            None,
            None,
            serde_json::json!({"UnitType": "LENGTHUNIT", "Prefix": "MILLI", "Name": "METRE"}),
        ),
        test_entity(
            5,
            "IfcWindow",
            Some("G-GLASS"),
            Some("WD-001"),
            serde_json::json!({"Representation": {"id": 10}}),
        ),
        test_entity(
            10,
            "IfcProductDefinitionShape",
            None,
            None,
            serde_json::json!({"Representations": [{"id": 11}]}),
        ),
        test_entity(
            11,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 12}]}),
        ),
        test_entity(
            12,
            "IfcMappedItem",
            None,
            None,
            serde_json::json!({"MappingSource": {"id": 13}, "MappingTarget": {"id": 220}}),
        ),
        test_entity(
            13,
            "IfcRepresentationMap",
            None,
            None,
            serde_json::json!({"MappingOrigin": {"id": 210}, "MappedRepresentation": {"id": 14}}),
        ),
        test_entity(
            210,
            "IfcAxis2Placement3D",
            None,
            None,
            serde_json::json!({"Location": {"id": 211}}),
        ),
        test_entity(
            211,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
        ),
        test_entity(
            14,
            "IfcShapeRepresentation",
            None,
            None,
            serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": 15}, {"id": 30}]}),
        ),
        test_entity(
            15,
            "IFCFACETEDBREP",
            None,
            None,
            serde_json::json!({"Outer": {"id": 16}}),
        ),
        test_entity(
            16,
            "IfcClosedShell",
            None,
            None,
            serde_json::json!({"CfsFaces": [{"id": 17}]}),
        ),
        test_entity(
            17,
            "IFCFACE",
            None,
            None,
            serde_json::json!({"Bounds": [{"id": 18}]}),
        ),
        test_entity(
            18,
            "IFCFACEOUTERBOUND",
            None,
            None,
            serde_json::json!({"Bound": {"id": 19}, "Orientation": true}),
        ),
        test_entity(
            19,
            "IFCPOLYLOOP",
            None,
            None,
            serde_json::json!({"Polygon": [{"id": 20}, {"id": 21}, {"id": 22}, {"id": 23}]}),
        ),
        test_entity(
            20,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
        ),
        test_entity(
            21,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [1000.0, 0.0, 0.0]}),
        ),
        test_entity(
            22,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [1000.0, 1000.0, 0.0]}),
        ),
        test_entity(
            23,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [0.0, 1000.0, 0.0]}),
        ),
        test_entity(
            30,
            "IFCSHELLBASEDSURFACEMODEL",
            None,
            None,
            serde_json::json!({"SbsmBoundary": [{"id": 31}]}),
        ),
        test_entity(
            31,
            "IFCOPENSHELL",
            None,
            None,
            serde_json::json!({"CfsFaces": [{"id": 32}]}),
        ),
        test_entity(
            32,
            "IFCFACE",
            None,
            None,
            serde_json::json!({"Bounds": [{"id": 33}]}),
        ),
        test_entity(
            33,
            "IFCFACEOUTERBOUND",
            None,
            None,
            serde_json::json!({"Bound": {"id": 34}, "Orientation": true}),
        ),
        test_entity(
            34,
            "IFCPOLYLOOP",
            None,
            None,
            serde_json::json!({"Polygon": [{"id": 35}, {"id": 36}, {"id": 37}, {"id": 38}]}),
        ),
        test_entity(
            35,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [100.0, 0.0, 500.0]}),
        ),
        test_entity(
            36,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [900.0, 0.0, 500.0]}),
        ),
        test_entity(
            37,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [900.0, 0.0, 1500.0]}),
        ),
        test_entity(
            38,
            "IFCCARTESIANPOINT",
            None,
            None,
            serde_json::json!({"Coordinates": [100.0, 0.0, 1500.0]}),
        ),
        test_entity(
            220,
            "IfcCartesianTransformationOperator3D",
            None,
            None,
            serde_json::json!({"LocalOrigin": {"id": 221}, "Scale": 1.0}),
        ),
        test_entity(
            221,
            "IfcCartesianPoint",
            None,
            None,
            serde_json::json!({"Coordinates": [500.0, 150.0, 0.0]}),
        ),
    ];
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   └─ · IFCWINDOW #5 'WD-001'\n",
        ),
        entities: vec![IfcEntityInput {
            id: Some(5),
            entity_type: Some("IfcWindow".into()),
            global_id: Some("G-GLASS".into()),
            name: Some("WD-001".into()),
            values: BTreeMap::new(),
        }],
        support_entities: support,
        meshes: vec![],
    };
    let mapped = map_import(&input);
    let element = mapped
        .semantics
        .elements
        .iter()
        .find(|e| e.global_id.as_deref() == Some("G-GLASS"))
        .unwrap();
    assert_eq!(element.entity_type, "IfcWindow");
    assert_eq!(element.breps.len(), 2);
    let frame = element
        .breps
        .iter()
        .find(|b| b.entity_type == "IfcFacetedBrep")
        .expect("frame Brep");
    assert_eq!(frame.faces.len(), 1);
    let glass = element
        .breps
        .iter()
        .find(|b| b.entity_type == "IfcShellBasedSurfaceModel")
        .expect("glass SurfaceModel");
    assert_eq!(glass.faces.len(), 1);
    assert_eq!(glass.vertices.len(), 4);
    assert_eq!(glass.vertices[0], [0.6, 0.15, 0.5]);
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    let item = built
        .project
        .ifc_brep_display
        .item_by_global("G-GLASS")
        .unwrap();
    assert_eq!(item.triangles.len(), 4, "frame 2 + glass 2 triangles");
    built
        .project
        .validate()
        .expect("glass window project validates");
}

#[test]
fn opening_elements_stay_semantic_only_and_never_become_visible_elements() {
    let wall_face_support = |product_id: u64,
                             entity_type: &str,
                             global_id: &str,
                             name: &str,
                             repr_id: u64,
                             brep_id: u64,
                             shell_id: u64,
                             face_id: u64,
                             bound_id: u64,
                             loop_id: u64,
                             point_base: u64|
     -> Vec<IfcEntityInput> {
        vec![
            test_entity(
                product_id,
                entity_type,
                Some(global_id),
                Some(name),
                serde_json::json!({"Representation": {"id": repr_id}}),
            ),
            test_entity(
                repr_id,
                "IfcProductDefinitionShape",
                None,
                None,
                serde_json::json!({"Representations": [{"id": repr_id + 1}]}),
            ),
            test_entity(
                repr_id + 1,
                "IfcShapeRepresentation",
                None,
                None,
                serde_json::json!({"RepresentationIdentifier": "Body", "Items": [{"id": brep_id}]}),
            ),
            test_entity(
                brep_id,
                "IfcFacetedBrep",
                None,
                None,
                serde_json::json!({"Outer": {"id": shell_id}}),
            ),
            test_entity(
                shell_id,
                "IfcClosedShell",
                None,
                None,
                serde_json::json!({"CfsFaces": [{"id": face_id}]}),
            ),
            test_entity(
                face_id,
                "IfcFace",
                None,
                None,
                serde_json::json!({"Bounds": [{"id": bound_id}]}),
            ),
            test_entity(
                bound_id,
                "IfcFaceOuterBound",
                None,
                None,
                serde_json::json!({"Bound": {"id": loop_id}, "Orientation": true}),
            ),
            test_entity(
                loop_id,
                "IfcPolyLoop",
                None,
                None,
                serde_json::json!({"Polygon": [
                    {"id": point_base},
                    {"id": point_base + 1},
                    {"id": point_base + 2},
                    {"id": point_base + 3}
                ]}),
            ),
            test_entity(
                point_base,
                "IfcCartesianPoint",
                None,
                None,
                serde_json::json!({"Coordinates": [0.0, 0.0, 0.0]}),
            ),
            test_entity(
                point_base + 1,
                "IfcCartesianPoint",
                None,
                None,
                serde_json::json!({"Coordinates": [1.0, 0.0, 0.0]}),
            ),
            test_entity(
                point_base + 2,
                "IfcCartesianPoint",
                None,
                None,
                serde_json::json!({"Coordinates": [1.0, 0.0, 1.0]}),
            ),
            test_entity(
                point_base + 3,
                "IfcCartesianPoint",
                None,
                None,
                serde_json::json!({"Coordinates": [0.0, 0.0, 1.0]}),
            ),
        ]
    };
    let mut support = Vec::new();
    support.extend(wall_face_support(
        5,
        "IfcWindow",
        "G-WIN",
        "WD-001",
        10,
        12,
        13,
        14,
        15,
        16,
        20,
    ));
    support.extend(wall_face_support(
        6,
        "IfcOpeningElement",
        "G-OPEN",
        "DOO-002 opening",
        40,
        42,
        43,
        44,
        45,
        46,
        60,
    ));
    support.push(test_entity(
        50,
        "IfcRelVoidsElement",
        None,
        None,
        serde_json::json!({"RelatingBuildingElement": {"id": 5}, "RelatedOpeningElement": {"id": 6}}),
    ));
    let input = IfcImportInput {
        spatial: parse_spatial_tree(
            "IFCPROJECT #1 'P'\n└─ IFCBUILDINGSTOREY #2 'Ground floor'\n   ├─ · IFCWINDOW #5 'WD-001'\n   └─ · IFCOPENINGELEMENT #6 'DOO-002 opening'\n",
        ),
        entities: vec![
            IfcEntityInput {
                id: Some(5),
                entity_type: Some("IfcWindow".into()),
                global_id: Some("G-WIN".into()),
                name: Some("WD-001".into()),
                values: BTreeMap::new(),
            },
            IfcEntityInput {
                id: Some(6),
                entity_type: Some("IfcOpeningElement".into()),
                global_id: Some("G-OPEN".into()),
                name: Some("DOO-002 opening".into()),
                values: BTreeMap::new(),
            },
        ],
        support_entities: support,
        meshes: vec![openarchi_core::ifc_import::IfcMeshRef {
            global_id: Some("G-OPEN".into()),
            entity_type: Some("IfcOpeningElement".into()),
            name: Some("DOO-002 opening".into()),
            material: None,
            material_color: None,
            vertices: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        }],
    };
    let mapped = map_import(&input);
    assert_eq!(mapped.receipt.semantic_element_count, 1);
    assert_eq!(mapped.receipt.semantic_opening_count, 1);
    assert_eq!(mapped.receipt.opening_element_excluded_count, 1);
    let layer = &mapped.semantics;
    assert!(
        layer
            .elements
            .iter()
            .any(|element| element.global_id.as_deref() == Some("G-OPEN")
                && element.entity_type == "IfcOpeningElement"),
        "opening semantic record is retained for inspect/query"
    );
    assert!(layer.relationships.iter().any(|relation| {
        relation.kind == "IfcRelVoidsElement"
            && relation.relating_id == Some(5)
            && relation.related_ids == [6]
    }));
    let built =
        openarchi_core::ifc_import::apply_import_to_project(&Project::default(), &mapped, true);
    assert_eq!(built.project.elements.len(), 1);
    assert!(
        built
            .project
            .elements
            .iter()
            .all(|element| element.semantic_key.as_deref() != Some("G-OPEN")
                && element.scope.as_deref() != Some("ifc_import:IfcOpeningElement"))
    );
    let window = built
        .project
        .elements
        .iter()
        .find(|element| element.semantic_key.as_deref() == Some("G-WIN"))
        .expect("window element remains visible");
    assert_eq!(window.scope.as_deref(), Some("ifc_import:IfcWindow"));
    assert!(
        built
            .project
            .ifc_brep_display
            .item_by_global("G-OPEN")
            .is_none(),
        "opening must not enter display cache"
    );
    assert!(
        built
            .project
            .ifc_brep_display
            .item_by_global("G-WIN")
            .is_some()
    );
    built
        .project
        .validate()
        .expect("opening-free project validates");
}
