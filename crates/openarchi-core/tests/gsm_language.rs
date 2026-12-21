use openarchi_core::gsm::{self, Library};
use std::collections::BTreeMap;
fn object(master: &str, parameters: &str, model: &str, plan: &str) -> gsm::Definition {
    gsm::parse_xml("Original test",&format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000001"><ParamSection><Parameters><Length Name="A"><Value>2</Value></Length><Length Name="B"><Value>1</Value></Length><Integer Name="count"><Value>3</Value></Integer><Boolean Name="enabled"><Value>1</Value></Boolean></Parameters></ParamSection><Script_1D><![CDATA[{master}]]></Script_1D><Script_VL><![CDATA[{parameters}]]></Script_VL><Script_3D><![CDATA[{model}]]></Script_3D><Script_2D><![CDATA[{plan}]]></Script_2D></Symbol>"#)).unwrap()
}

#[test]
fn angle_parameters_use_degrees_and_recompute_geometry_instead_of_scaling() {
    let xml = r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters><Angle Name="angle"><Value>30</Value></Angle></Parameters></ParamSection><Script_3D>ROTZ angle
BLOCK 2,1,0.5</Script_3D><Script_2D>ROT2 angle
RECT2 0,0,2,1</Script_2D></Symbol>"#;
    let d = gsm::parse_xml("Original angle probe", xml).unwrap();
    let a = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let b = gsm::evaluate(
        &Library::new(),
        &d,
        &BTreeMap::from([("angle".into(), 60.)]),
    )
    .unwrap();
    assert_ne!(a.plan_lines_m, b.plan_lines_m);
    assert!(
        b.triangles_m
            .iter()
            .flatten()
            .any(|p| (p[0] - 1.).abs() < 1e-12 && (p[1] - 3f64.sqrt()).abs() < 1e-12)
    );
    assert!(
        gsm::evaluate(
            &Library::new(),
            &d,
            &BTreeMap::from([("angle".into(), f64::NAN)])
        )
        .is_err()
    );
}

#[test]
fn polygon_extension_really_offsets_a_contour_and_closed_channels_expire() {
    let script = r#"ch=initaddonscope("PolyOperations","","")
preparefunction ch,"CreateContainer","input",""
preparefunction ch,"CreateContainer","output",""
preparefunction ch,"SetSourceContainer","input",""
preparefunction ch,"SetDestinationContainer","output",""
dim points[5][3],ends[1]
points[1][1]=0 : points[1][2]=0
points[2][1]=4 : points[2][2]=0
points[3][1]=4 : points[3][2]=4
points[4][1]=0 : points[4][2]=4
points[5][1]=0 : points[5][2]=0
ends[1]=5
preparefunction ch,"Store","square",5,1,points,ends
preparefunction ch,"OffsetParams","",1,-1
dim names[],vertices[]
count=callfunction(ch,"ResizeContour","square",names)
count=callfunction(ch,"GetVertices",names[1],vertices)
for i=1 to count step 3
put vertices[i],vertices[i+1],15
next i
prism_ count/3,2,get(NSP)
closeaddonscope ch"#;
    let d = object("", "", script, "RECT2 1,1,3,3");
    let result = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let volume = result
        .triangles_m
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(glam::DVec3::from_array);
            a.dot(b.cross(c)) / 6.
        })
        .sum::<f64>();
    assert!((volume - 8.).abs() < 1e-8, "{volume}");
    let bad = object(
        "",
        "",
        &format!("{script}\ncount=callfunction(ch,\"GetVertices\",\"missing\",vertices)"),
        "RECT2 1,1,3,3",
    );
    assert!(
        gsm::evaluate(&Library::new(), &bad, &BTreeMap::new())
            .unwrap_err()
            .contains("CHANNEL")
    );
}

#[test]
fn wire_mode_creates_no_faces_and_macro_modes_restore_without_rewriting_child_geometry() {
    let mut child = object("", "", "MODEL SOLID\nBLOCK 2,1,1", "");
    child.name = "solid child".into();
    child.main_guid = "40000000-0000-4000-8000-000000000002".into();
    let library = Library::from([("solid child".into(), child)]);
    let d = object(
        "",
        "",
        "MODEL WIRE\nBLOCK 1,1,1\nCALL \"solid child\" PARAMETERS\nADDX 3\nRESOL 12\nARC 1,0,90",
        "RECT2 0,0,4,2",
    );
    let e = gsm::evaluate(&library, &d, &BTreeMap::new()).unwrap();
    assert_eq!(
        e.triangles_m.len(),
        12,
        "child's explicit SOLID must remain opaque"
    );
    assert_eq!(
        e.model_lines_m.len(),
        15,
        "12 block edges and 3 arc segments, no triangle diagonals"
    );
}

#[test]
fn groups_capture_local_geometry_and_place_with_current_transform_and_cut() {
    let model = "ADDX 10\nGROUP `outer`\nBLOCK 2,2,2\nENDGROUP\nGROUP `inner`\nADD 0.5,0.5,0.5\nBLOCK 1,1,1\nENDGROUP\nresult=SUBGROUP(`outer`,`inner`)\nPLACEGROUP result\nDEL 1\nADDZ 0.5\nCUTPLANE\nDEL 1\nPLACEGROUP `outer`\nCUTEND";
    let d = object("", "", model, "RECT2 0,0,2,2");
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let volume = e
        .triangles_m
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(glam::DVec3::from_array);
            a.dot(b.cross(c)) / 6.
        })
        .sum::<f64>();
    assert!((volume - 9.).abs() < 1e-9, "{volume}");
    assert!(
        e.triangles_m
            .iter()
            .flatten()
            .all(|p| p[0] <= 2. + 1e-9 || p[0] >= 10. - 1e-9)
    );
    let d = object(
        "",
        "",
        "GROUP `hidden`\nBLOCK 1,1,1\nENDGROUP\nBLOCK 2,2,2",
        "RECT2 0,0,2,2",
    );
    assert_eq!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new())
            .unwrap()
            .triangles_m
            .len(),
        12
    );
    for script in [
        "GROUP `a`\nBLOCK 1,1,1\nENDGROUP\nKILLGROUP `a`\nGROUP `a`\nBLOCK 2,2,2\nENDGROUP",
        "PLACEGROUP `missing`",
    ] {
        let d = object("", "", script, "RECT2 0,0,2,2");
        assert!(gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).is_err());
    }
}

#[test]
fn curve_directives_use_radius_error_and_macro_local_state() {
    let d = object(
        "",
        "",
        "TOLER 0.01\nCYLIND 1,1",
        "RADIUS 1,2\nCIRCLE2 0,0,1.5",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let sides = (e.triangles_m.len() + 4) / 4;
    assert_eq!(sides, 23);
    assert!(1. - (std::f64::consts::PI / sides as f64).cos() < 0.01);
    assert_eq!(e.plan_lines_m.len(), 21);
    let mut child = object("", "", "RESOL 3\nCYLIND 1,1", "");
    child.name = "child".into();
    child.main_guid = "40000000-0000-4000-8000-000000000002".into();
    let lib = Library::from([("child".into(), child)]);
    let parent = object(
        "",
        "",
        "TOLER 0.01\nCALL \"child\" PARAMETERS\nCYLIND 1,1",
        "RESOL 8\nCIRCLE2 0,0,1",
    );
    let e = gsm::evaluate(&lib, &parent, &BTreeMap::new()).unwrap();
    assert_eq!(e.triangles_m.len(), (3 + 23) * 4 - 8);
    assert_eq!(e.plan_lines_m.len(), 8);
    for directive in [
        "TOLER 0",
        "TOLER -1",
        "RADIUS 2,1",
        "RESOL 2",
        "TOLER 1e-20",
    ] {
        let d = object("", "", &format!("{directive}\nCYLIND 1,1"), "RECT2 0,0,1,1");
        assert!(
            gsm::evaluate(&lib, &d, &BTreeMap::new()).is_err(),
            "{directive}"
        );
    }
}

#[test]
fn elbow_has_closed_wound_caps_exact_ends_and_parameterized_curvature() {
    let d = object("", "", "RESOL 12\nELBOW A,90,0.5", "RECT2 0,0,A,A");
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let mut edges = BTreeMap::<([i64; 3], [i64; 3]), i32>::new();
    let mut volume = 0.;
    for tri in &e.triangles_m {
        let t = tri.map(glam::DVec3::from_array);
        volume += t[0].dot(t[1].cross(t[2])) / 6.;
        let q = tri.map(|p| p.map(|x| (x * 1e9).round() as i64));
        for (a, b) in [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])] {
            let (key, direction) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            *edges.entry(key).or_default() += direction;
        }
    }
    assert!(
        edges.values().all(|n| *n == 0),
        "all adjacent faces must have opposing edge directions"
    );
    assert!((volume - 2.25).abs() < 1e-10, "{volume}");
    assert!(
        e.triangles_m
            .iter()
            .flatten()
            .any(|p| (p[0] - 2.).abs() < 1e-12 && (p[2] - 2.5).abs() < 1e-12)
    );
    let changed = gsm::evaluate(&Library::new(), &d, &BTreeMap::from([("a".into(), 3.)])).unwrap();
    assert_ne!(e.triangles_m, changed.triangles_m);
    for command in ["ELBOW 0.5,90,0.5", "ELBOW 2,0,0.5", "ELBOW 2,90,-1"] {
        let d = object("", "", command, "RECT2 0,0,1,1");
        assert!(gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).is_err());
    }
}

#[test]
fn revolutions_and_ruled_faces_preserve_caps_volume_and_concavity() {
    for (script, expected) in [
        ("RESOL 12\nREVOLVE 2,360,3,0,1,0,2,1,0", 6.),
        ("RESOL 12\nREVOLVE 2,90,15,0,1,0,2,1,0", 1.5),
        (
            "RULED 4,7,0,0,0,1,0,0,1,1,0,0,1,0,0,0,2,1,0,2,1,1,2,0,1,2",
            2.,
        ),
        (
            "RULED 6,7,0,0,0,2,0,0,2,1,0,1,1,0,1,2,0,0,2,0,0,0,2,2,0,2,2,1,2,1,1,2,1,2,2,0,2,2",
            6.,
        ),
    ] {
        let d = object("", "", script, "RECT2 0,0,2,2");
        let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
        let volume = e
            .triangles_m
            .iter()
            .map(|t| {
                let p = t.map(glam::DVec3::from_array);
                p[0].dot(p[1].cross(p[2])) / 6.
            })
            .sum::<f64>();
        assert!(
            (volume - expected).abs() < 1e-9,
            "{script}: {volume} vs {expected}"
        );
    }
    let d = object(
        "",
        "",
        "RESOL 12\nREVOLVE 2,90,0,0,1,0,2,1,0",
        "RECT2 0,0,2,2",
    );
    let open = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert_eq!(
        open.triangles_m.len(),
        6,
        "disabled caps must not be fabricated"
    );
}

#[test]
fn polygon_cuts_remove_true_holes_and_respect_the_half_infinite_endpoint() {
    for (script, expected) in [
        (
            "CUTPOLY 4,0.5,0.5,1.5,0.5,1.5,1.5,0.5,1.5\nADDZ -1\nBLOCK 2,2,2\nDEL 1\nCUTEND",
            6.,
        ),
        (
            "CUTPOLYA 4,2,0.5,0.5,0.5,15,1.5,0.5,15,1.5,1.5,15,0.5,1.5,15\nADDZ -1\nBLOCK 2,2,2\nDEL 1\nCUTEND",
            7.5,
        ),
        ("CUTPOLY 6,0,0,2,0,2,1,1,1,1,2,0,2\nBLOCK 2,2,2\nCUTEND", 2.),
    ] {
        let d = object("", "", script, "RECT2 0,0,2,2");
        let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
        let volume = e
            .triangles_m
            .iter()
            .map(|t| {
                let p = t.map(glam::DVec3::from_array);
                p[0].dot(p[1].cross(p[2])) / 6.
            })
            .sum::<f64>();
        assert!((volume - expected).abs() < 1e-8, "{volume} vs {expected}");
    }
    let bad = object(
        "",
        "",
        "CUTPOLY 4,0,0,1,1,0,1,1,0\nBLOCK 2,2,2\nCUTEND",
        "RECT2 0,0,2,2",
    );
    assert!(
        gsm::evaluate(&Library::new(), &bad, &BTreeMap::new())
            .unwrap_err()
            .contains("INVALID_POLYGON")
    );
}
#[test]
fn conditions_loops_strings_dictionaries_and_macro_returns() {
    let mut child = object(
        "dict d\nd.items[1] = `leg`\nd.height = 0.8",
        "",
        "END d",
        "",
    );
    child.name = "Original child".into();
    child.main_guid = "40000000-0000-4000-8000-000000000002".into();
    let lib = Library::from([("child".into(), child)]);
    let parent = object(
        "dim labels[2]\nlabels[1] = _(`table`)\nlabels[2] = `desk`",
        "",
        r#"dict result
CALL "Original child" PARAMETERS ALL RETURNED_PARAMETERS result
if labels[1] = `table` and result.items[1] = `leg` then
 for i=1 to count
  ADDX 1
  BLOCK 0.2,0.2,result.height
 next i
 DEL count
else
 unsupported_selected_branch
endif"#,
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&lib, &parent, &BTreeMap::new()).unwrap();
    assert_eq!(e.triangles_m.len(), 36);
    assert_eq!(e.plan_lines_m.len(), 4);
    assert!(e.triangles_m.iter().flatten().any(|p| p[2] == 0.8));
    assert!(gsm::evaluate(&lib, &parent, &BTreeMap::from([("count".into(), 3.5)])).is_err());
}
#[test]
fn parameter_constraints_reject_invalid_edits_and_expose_readonly_state() {
    let d = object(
        "",
        r#"VALUES "count" RANGE [1,5]
LOCK "B"
HIDEPARAMETER "enabled""#,
        "BLOCK A,B,1",
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!(e.parameter_rules["b"].locked);
    assert!(e.parameter_rules["enabled"].hidden);
    assert!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::from([("count".into(), 6.)]))
            .unwrap_err()
            .contains("OUT_OF_RANGE")
    );
    assert!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::from([("b".into(), 2.)]))
            .unwrap_err()
            .contains("LOCKED")
    );
}
#[test]
fn holes_and_concave_prisms_keep_real_topology_and_volume() {
    let d = object(
        "",
        "",
        "PRISM_ 10,2,0,0,15,4,0,15,4,4,15,0,4,15,0,0,-1,1,1,15,3,1,15,3,3,15,1,3,15,0,0,-1",
        "RECT2 0,0,4,4\nRECT2 1,1,3,3",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let volume = e
        .triangles_m
        .iter()
        .map(|t| {
            let a = glam::DVec3::from_array(t[0]);
            let b = glam::DVec3::from_array(t[1]);
            let c = glam::DVec3::from_array(t[2]);
            a.dot(b.cross(c)) / 6.
        })
        .sum::<f64>();
    assert!((volume - 24.).abs() < 1e-10, "{volume}");
    assert_eq!(e.plan_lines_m.len(), 8);
}
#[test]
fn infinite_flow_and_unknown_selected_variants_fail_closed() {
    let d = object("", "", "100:\nGOTO 100", "RECT2 0,0,A,B");
    assert!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new())
            .unwrap_err()
            .contains("STEP_LIMIT")
    );
    let d = object(
        "",
        "",
        "if enabled then\nBLOCK A,B,1\nelse\nUNKNOWN_COMMAND\nendif",
        "RECT2 0,0,A,B",
    );
    assert!(gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).is_ok());
    assert!(
        gsm::evaluate(
            &Library::new(),
            &d,
            &BTreeMap::from([("enabled".into(), 0.)])
        )
        .unwrap_err()
        .contains("UNSUPPORTED")
    );
}

#[test]
fn imperial_constants_buffer_constraints_and_parameter_visibility_are_executed() {
    let d = object(
        "localDefault = uninitializedLocal",
        r#"hideparameter all "A", "count"
for i=1 to 3
put i
next i
values "count" use(NSP)"#,
        "BLOCK 1'-2 1/2\",3 1/2\",2\"\nif count = 3 gosub 100\nEND\n100:\nADDX 1\nBLOCK 1,1,1\nRETURN",
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!(e.parameter_rules["b"].hidden);
    assert!(!e.parameter_rules.get("a").is_some_and(|r| r.hidden));
    assert_eq!(
        e.parameter_rules["count"].choices,
        vec![
            serde_json::json!(1.0),
            serde_json::json!(2.0),
            serde_json::json!(3.0)
        ]
    );
    assert!(
        e.triangles_m
            .iter()
            .take(12)
            .flatten()
            .any(|p| (p[0] - 0.3683).abs() < 1e-12)
    );
    assert!(
        e.triangles_m
            .iter()
            .take(12)
            .flatten()
            .any(|p| (p[1] - 0.0889).abs() < 1e-12)
    );
    assert_eq!(e.triangles_m.len(), 24);
    let d = object(
        "",
        "",
        "BLOCK glob_unprovided_environment,1,1",
        "RECT2 0,0,A,B",
    );
    assert!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new())
            .unwrap_err()
            .contains("UNKNOWN_VARIABLE")
    );
}
#[test]
fn transformed_cut_scope_caps_and_reflected_negative_prisms_preserve_volume() {
    let d = object(
        "",
        "",
        "ADDZ 0.5\nCUTPLANE\nDEL 1\nBLOCK 1,1,1\nCUTEND",
        "RECT2 0,0,1,1",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let volume = |e: &gsm::Evaluation| {
        e.triangles_m
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(glam::DVec3::from_array);
                a.dot(b.cross(c)) / 6.
            })
            .sum::<f64>()
    };
    assert!(e.triangles_m.iter().flatten().all(|p| p[2] <= 0.5 + 1e-10));
    assert!((volume(&e) - 0.5).abs() < 1e-9);
    let d = object(
        "",
        "",
        "MULX -1\nPRISM 4,-2,0,0,2,0,2,1,0,1",
        "RECT2 0,0,2,1",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!((volume(&e) - 4.).abs() < 1e-9);
    let d = object("", "", "RESOL 36\nELLIPS 2,1", "RECT2 -1,-1,1,1");
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!(volume(&e) > 4.1 && volume(&e) < 4.2);
}

#[test]
fn master_macro_calls_use_active_script_and_returned_values_do_not_become_snapshots() {
    let mut child = object("local=1", "", "END 0.6,0.8", "END 1.2,0.4");
    child.name = "Authored context macro".into();
    child.main_guid = "40000000-0000-4000-8000-000000000009".into();
    let lib = Library::from([("context".into(), child)]);
    let parent = object(
        "if GLOB_SCRIPT_TYPE=2 or GLOB_SCRIPT_TYPE=3 then\nCALL \"Authored context macro\" PARAMETERS RETURNED_PARAMETERS width,height,missing\nendif",
        "if GLOB_UI_BUTTON_ID <> 0 then unsupported_button endif",
        "BLOCK width,1,height + missing",
        "RECT2 0,0,width,height",
    );
    let e = gsm::evaluate(&lib, &parent, &BTreeMap::new()).unwrap();
    assert!(
        (e.triangles_m
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(0., f64::max)
            - 0.6)
            .abs()
            < 1e-12
    );
    assert!(
        (e.triangles_m
            .iter()
            .flatten()
            .map(|p| p[2])
            .fold(0., f64::max)
            - 0.8)
            .abs()
            < 1e-12
    );
    assert!(e.plan_lines_m.iter().flatten().any(|p| *p == [1.2, 0.4]));
    let mut array_macro = object("", "", "END 0.7,0.3,1.1", "");
    array_macro.name = "Authored array macro".into();
    array_macro.main_guid = "40000000-0000-4000-8000-000000000008".into();
    let array_lib = Library::from([("array".into(), array_macro)]);
    let array_parent = object(
        "",
        "",
        "dim sizes[]\nCALL \"Authored array macro\" PARAMETERS RETURNED_PARAMETERS sizes\nBLOCK sizes[1],sizes[2],sizes[3]",
        "RECT2 0,0,1,1",
    );
    let result = gsm::evaluate(&array_lib, &array_parent, &BTreeMap::new()).unwrap();
    assert!(
        result
            .triangles_m
            .iter()
            .flatten()
            .any(|p| *p == [0.7, 0.3, 1.1])
    );
}
#[test]
fn command_comparisons_in_put_and_geometry_arguments_are_not_assignments() {
    let d = object(
        "",
        "",
        "PUT 2,1,1*(GLOB_CONTEXT=3)\nBLOCK GET(NSP)\nADDX 3*(GLOB_VIEW_TYPE=3)\nBLOCK 1,1,1",
        "RECT2 0,0,2*(GLOB_VIEW_TYPE=2),1",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert_eq!(e.triangles_m.len(), 24);
    assert!(e.triangles_m.iter().flatten().any(|p| p[0] == 4.));
    assert!(e.plan_lines_m.iter().flatten().any(|p| p[0] == 2.));
}

#[test]
fn optional_comma_in_value_descriptions_and_section_contour_directive_stay_typed() {
    let d = object(
        "",
        "dim options[2],labels[2]\noptions[1]=1:options[2]=3\nlabels[1]=`One`:labels[2]=`Three`\nVALUES{2} \"count\", options,labels",
        "SECT_ATTRS{2} 1\nBLOCK A,B,1",
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert_eq!(
        e.parameter_rules["count"].choices,
        vec![serde_json::json!(1.0), serde_json::json!(3.0)]
    );
    assert_eq!(
        e.parameter_rules["count"].choice_labels,
        vec!["One", "Three"]
    );
    assert!(
        e.warnings
            .iter()
            .any(|w| w.contains("SECTION_ATTRIBUTE_BINDING_REQUIRED"))
    );
    assert_eq!(e.triangles_m.len(), 12);
}
#[test]
fn round_hill_prism_ignores_only_sub_picometre_duplicate_junctions() {
    let clean = object(
        "",
        "",
        "RESOL 12\nHPRISM_ 1,1,1,1,4,1,0,0.2,1,0,0,15,2,0,15,2,2,15,0,2,15",
        "RECT2 0,0,2,2",
    );
    let near = object(
        "",
        "",
        "RESOL 12\nHPRISM_ 1,1,1,1,5,1,0,0.2,1,0,0,15,-1e-17,0,15,2,0,15,2,2,15,0,2,15",
        "RECT2 0,0,2,2",
    );
    let a = gsm::evaluate(&Library::new(), &clean, &BTreeMap::new()).unwrap();
    let b = gsm::evaluate(&Library::new(), &near, &BTreeMap::new()).unwrap();
    assert_eq!(a.triangles_m, b.triangles_m);
    assert_eq!(a.plan_lines_m, b.plan_lines_m);
}

#[test]
fn convex_round_profile_inset_survives_disappearing_arc_segments_and_flat_hill() {
    let mut records = Vec::new();
    for (cx, cy, start) in [(1., 1., 180.), (3., 1., 270.), (3., 3., 0.), (1., 3., 90.)] {
        for i in 0..=8 {
            let a: f64 = (start + 90. * i as f64 / 8.).to_radians();
            records.push(format!("{},{},15", cx + a.cos(), cy + a.sin()));
        }
    }
    let d = object(
        "",
        "",
        &format!(
            "RESOL 12\nHPRISM_ 1,1,1,1,{},1.5,0,1,1,{}",
            records.len(),
            records.join(",")
        ),
        "RECT2 0,0,4,4",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!(e.triangles_m.len() > 100);
    assert!(
        e.triangles_m
            .iter()
            .flatten()
            .all(|p| p.iter().all(|x| x.is_finite()))
    );
    let flat = object(
        "",
        "",
        "HPRISM_ 1,1,1,1,4,0.4,0,0,1,0,0,15,2,0,15,2,2,15,0,2,15",
        "RECT2 0,0,2,2",
    );
    let f = gsm::evaluate(&Library::new(), &flat, &BTreeMap::new()).unwrap();
    assert!(
        (f.triangles_m
            .iter()
            .flatten()
            .map(|p| p[2])
            .fold(0., f64::max)
            - 0.4)
            .abs()
            < 1e-12
    );
}

#[test]
fn poly2_status_edges_and_explicit_texture_frame_keep_real_geometry_and_limits() {
    let d = object(
        "",
        "",
        "BLOCK 2,1,0.5\nCOOR{3} 2,256,0,0,0,1,0,0,0,1,0,0,0,1\nBODY -1",
        "POLY2_ 4,5,0,0,1,2,0,0,2,1,1,0,1,1",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert_eq!(e.triangles_m.len(), 12);
    assert_eq!(e.plan_lines_m.len(), 3);
    assert!(!e.plan_lines_m.contains(&[[2., 0.], [2., 1.]]));
    assert!(
        e.warnings
            .iter()
            .any(|w| w.contains("TEXTURE_BINDING_REQUIRED"))
    );
}

#[test]
fn radius_endpoint_arcs_keep_clockwise_and_counterclockwise_minor_sweeps() {
    for direction in [-1., 1.] {
        let d = object(
            "",
            "",
            &format!("RESOL 64\nPYRAMID 4,2,16,0,0,1,2,0,1,0,0,900,0,{direction},3001"),
            "",
        );
        let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
        let vertices = e.triangles_m.iter().flatten().collect::<Vec<_>>();
        assert!(
            vertices
                .iter()
                .all(|p| p[0] >= -1e-12 && p[1] * direction >= -1e-12)
        );
        assert!(vertices.iter().any(|p| (p[0] - 2.).abs() < 1e-12));
        assert!(
            vertices
                .iter()
                .any(|p| (p[1] - 2. * direction).abs() < 1e-12)
        );
        let volume = e
            .triangles_m
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(glam::DVec3::from_array);
                a.dot(b.cross(c)) / 6.
            })
            .sum::<f64>()
            .abs();
        assert!(
            (volume - 2. * std::f64::consts::PI / 3.).abs() < 0.01,
            "{volume}"
        );
    }
    let major = object(
        "",
        "",
        "RESOL 64\nPYRAMID 4,2,16,0,0,1,2,0,1,0,0,900,0,270,4001",
        "",
    );
    let e = gsm::evaluate(&Library::new(), &major, &BTreeMap::new()).unwrap();
    assert!(e.triangles_m.iter().flatten().any(|p| p[0] < -1.9));
}

#[test]
fn macro_parameter_requests_reach_caller_without_leaking_ordinary_locals() {
    let mut child = object(
        "",
        "B=A/2\nPARAMETERS B=B\nA=99",
        "BLOCK A,B,1",
        "RECT2 0,0,A,B",
    );
    child.name = "parameter child".into();
    child.main_guid = "40000000-0000-4000-8000-000000000099".into();
    let lib = Library::from([("parameter child".into(), child)]);
    let d = object("CALL \"parameter child\" PARAMETERS ALL", "", "", "");
    let e = gsm::evaluate(&lib, &d, &BTreeMap::from([("a".into(), 6.)])).unwrap();
    assert_eq!(e.effective_parameters["a"], 6.);
    assert_eq!(e.effective_parameters["b"], 3.);
    assert!(e.triangles_m.iter().flatten().any(|p| p[1] == 3.));
    assert!(e.plan_lines_m.iter().flatten().any(|p| p[1] == 3.));
}

#[test]
fn legacy_parameter_rules_keep_frozen_catalogue_hash_identity() {
    let mut legacy = serde_json::to_value(openarchi_core::gsm::ParameterRule::default()).unwrap();
    legacy.as_object_mut().unwrap().remove("choice_labels");
    let restored: openarchi_core::gsm::ParameterRule =
        serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), legacy);
}

#[test]
fn ordinary_choices_replace_prior_display_labels() {
    let d = object(
        "",
        "VALUES{2} \"count\",1,`One`,3,`Three`\nVALUES \"count\" 1,2",
        "BLOCK A,B,1",
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert_eq!(
        e.parameter_rules["count"].choices,
        vec![serde_json::json!(1.0), serde_json::json!(2.0)]
    );
    assert!(e.parameter_rules["count"].choice_labels.is_empty());
}
