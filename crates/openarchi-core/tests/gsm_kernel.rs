use openarchi_core::gsm::{self, Definition, Library};
use std::collections::BTreeMap;

fn object(name: &str, master: &str, parameter: &str, model: &str, symbol: &str) -> Definition {
    let xml = format!(
        r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000001">
<ParamSection><Parameters>
<Length Name="A"><Fix/><Value>2</Value></Length>
<Length Name="B"><Value>1</Value></Length>
<Length Name="height"><Value>0.8</Value></Length>
<Length Name="oa_top"><Value>0.1</Value></Length>
</Parameters></ParamSection>
<Script_1D><![CDATA[{master}]]></Script_1D>
<Script_VL><![CDATA[{parameter}]]></Script_VL>
<Script_3D><![CDATA[{model}]]></Script_3D>
<Script_2D><![CDATA[{symbol}]]></Script_2D></Symbol>"#
    );
    gsm::parse_xml(name, &xml).unwrap()
}

#[test]
fn independent_table_parameter_regenerates_legs_without_scaling_top() {
    let d = object(
        "Original Table",
        "leg=height-oa_top",
        "",
        "ADD 0,0,leg\nBLOCK A,B,oa_top\nDEL 1\nBLOCK 0.1,0.1,leg\nADD A-0.1,0,0\nBLOCK 0.1,0.1,leg\nDEL 1\nADD 0,B-0.1,0\nBLOCK 0.1,0.1,leg\nDEL 1\nADD A-0.1,B-0.1,0\nBLOCK 0.1,0.1,leg",
        "RECT2 0,0,A,B\nHOTSPOT2 0,0",
    );
    let a = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let b = gsm::evaluate(
        &Library::new(),
        &d,
        &BTreeMap::from([("height".into(), 1.2)]),
    )
    .unwrap();
    assert_eq!(a.triangles_m.len(), 60);
    assert_eq!(a.plan_lines_m, b.plan_lines_m);
    let top_thickness = |e: &gsm::Evaluation| {
        let z: Vec<_> = e.triangles_m[..12].iter().flatten().map(|p| p[2]).collect();
        z.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - z.iter().copied().fold(f64::INFINITY, f64::min)
    };
    assert!((top_thickness(&a) - 0.1).abs() < 1e-12);
    assert!((top_thickness(&b) - 0.1).abs() < 1e-12);
    assert_eq!(a.triangles_m[12][0], [0., 0., 0.]);
    assert_eq!(b.triangles_m[12][0], [0., 0., 0.]);
    let volume = |e: &gsm::Evaluation| {
        openarchi_core::derived_geometry::inspect_closed_surface(
            &e.triangles_m
                .iter()
                .map(|t| t.map(glam::DVec3::from_array))
                .collect::<Vec<_>>(),
        )
        .unwrap()
        .signed_volume_m3
    };
    assert!((volume(&b) - volume(&a) - 4. * 0.1 * 0.1 * 0.4).abs() < 1e-10);
}

#[test]
fn macro_parameters_and_transform_are_isolated() {
    let child = object("Leg", "", "", "ADD 1,0,0\nBLOCK A,B,height", "");
    let parent = object(
        "Table",
        "",
        "",
        "CALL \"Leg\" PARAMETERS A=0.1, B=0.1, height=0.7\nBLOCK A,B,oa_top",
        "",
    );
    let e = gsm::evaluate(
        &Library::from([("leg".into(), child)]),
        &parent,
        &BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(e.triangles_m.len(), 24);
    assert_eq!(e.triangles_m[0][0], [1., 0., 0.]);
    assert_eq!(e.triangles_m[12][0], [0., 0., 0.]);
    assert_eq!(e.effective_parameters["a"], 2.);
}

#[test]
fn degrees_and_representation_context_do_not_leak() {
    let d = object(
        "Rotation",
        "",
        "",
        "ROTZ 90\nBLOCK A,B,height",
        "RECT2 0,0,A,B",
    );
    let e = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    assert!((e.triangles_m[0][1][0] + 1.).abs() < 1e-12);
    assert!((e.triangles_m[0][1][1] - 2.).abs() < 1e-12);
    assert_eq!(e.plan_lines_m[0], [[0., 0.], [2., 0.]]);
}

#[test]
fn unsupported_script_missing_dependency_and_illegal_parameter_fail_closed() {
    for script in [
        "BLOCK A,B,height\nCUTPOLY 3,1,2,3",
        "CALL \"Missing\" PARAMETERS ALL",
        "DEL 1",
        "BLOCK 1,1,1/0",
        "local=1",
        "ADD 1e308,0,0\nADD 1e308,0,0\nBLOCK 1,1,1",
    ] {
        let d = object("Invalid", "", "", script, "");
        assert!(
            gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).is_err(),
            "{script}"
        );
    }
    let d = object("Invalid", "", "", "BLOCK A,B,height", "");
    assert!(
        gsm::evaluate(
            &Library::new(),
            &d,
            &BTreeMap::from([("height".into(), -1.)])
        )
        .is_err()
    );
    assert!(
        gsm::evaluate(
            &Library::new(),
            &d,
            &BTreeMap::from([("no_such_parameter".into(), 1.)])
        )
        .is_err()
    );
}

#[test]
fn script_text_cannot_hide_unsupported_tail_in_xml_comments() {
    let d = object("Invalid", "", "", "BLOCK A,B,height", "");
    let xml=format!(r#"<Symbol Version="46" MainGUID="{}"><Script_3D>BLOCK 1,1,1<!--split-->\nBINARY 1</Script_3D></Symbol>"#,d.main_guid).replace("\\n","\n");
    let parsed = gsm::parse_xml("Split", &xml).unwrap();
    assert!(parsed.scripts["Script_3D"].contains("BINARY"));
    assert!(gsm::evaluate(&Library::new(), &parsed, &BTreeMap::new()).is_err());
}

#[test]
fn wrong_same_name_macro_identity_is_rejected() {
    let mut parent = object("Parent", "", "", "CALL \"Leg\" PARAMETERS ALL", "");
    parent.macros.push(gsm::MacroReference {
        name: "Leg".into(),
        main_guid: Some("20000000-0000-4000-8000-000000000001".into()),
    });
    let child = object("Leg", "", "", "BLOCK A,B,height", "");
    assert!(
        gsm::evaluate(
            &Library::from([("leg".into(), child)]),
            &parent,
            &BTreeMap::new()
        )
        .unwrap_err()
        .contains("IDENTITY_MISMATCH")
    );
}

#[test]
fn recursive_and_oversized_input_is_bounded() {
    let recursive = object("Loop", "", "", "CALL \"Loop\" PARAMETERS ALL", "");
    assert!(
        gsm::evaluate(
            &Library::from([("loop".into(), recursive.clone())]),
            &recursive,
            &BTreeMap::new()
        )
        .unwrap_err()
        .contains("DEPTH_LIMIT")
    );
    let expression = format!("BLOCK {},1,1", "(".repeat(200) + "1" + &")".repeat(200));
    let d = object("Deep", "", "", &expression, "");
    assert!(
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new())
            .unwrap_err()
            .contains("DEPTH_LIMIT")
    );
}

#[cfg(unix)]
#[test]
fn explicit_library_discovery_never_follows_symlinks_or_scans_children() {
    let root = std::env::temp_dir().join(format!(
        "oa-gsm-catalogue-{}",
        openarchi_core::storage::new_document_identity()
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("Chairs.LIBPACK"), b"format not yet read").unwrap();
    std::fs::write(root.join("notes.txt"), b"do not index").unwrap();
    std::fs::create_dir(root.join("child")).unwrap();
    std::fs::write(root.join("child/hidden.gsm"), b"do not traverse").unwrap();
    std::os::unix::fs::symlink(root.join("child/hidden.gsm"), root.join("linked.gsm")).unwrap();
    let entries = gsm::source::discover_folder(&root).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, "libpack");
    // Only this test's newly owned temporary directory is removed.
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "Requires explicit private OPENARCHI_GSM_PROBE_XML converted from a real GSM"]
fn real_converted_gsm_can_be_checked_without_archicad_connection() {
    let path =
        std::env::var_os("OPENARCHI_GSM_PROBE_XML").expect("Set private converted real GSM path");
    let xml = std::fs::read_to_string(path).unwrap();
    let d = gsm::parse_xml("Original GSM probe", &xml).unwrap();
    let a = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let b = gsm::evaluate(
        &Library::new(),
        &d,
        &BTreeMap::from([("height".into(), 1.2)]),
    )
    .unwrap();
    assert_ne!(a.triangles_m, b.triangles_m);
    assert_eq!(a.plan_lines_m, b.plan_lines_m);
    assert_eq!(a.triangles_m.len(), 60);
}

#[test]
#[ignore = "Requires an explicit private real GSM and installed converter; never opens Archicad"]
fn real_gsm_file_adapter_runs_then_independent_kernel_changes_geometry() {
    use gsm::source::{file_hash, load_gsm};
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let path = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_FILE").expect("Set original GSM probe file"),
    );
    let converter = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_CONVERTER").expect("Set reviewed converter"),
    );
    let root = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_OUTPUT").expect("Set private evidence root"),
    );
    let work = root.join(format!(
        "adapter-{}",
        openarchi_core::storage::new_document_identity()
    ));
    let hash = file_hash(&converter, 512 * 1024 * 1024).unwrap();
    let (d, identity) = load_gsm(&path, &converter, &hash, &work, &AtomicBool::new(false)).unwrap();
    assert_eq!(file_hash(&path, 64 * 1024 * 1024).unwrap(), identity.sha256);
    let baseline = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap();
    let taller = gsm::evaluate(
        &Library::new(),
        &d,
        &BTreeMap::from([("height".into(), 1.2)]),
    )
    .unwrap();
    assert_ne!(baseline.triangles_m, taller.triangles_m);
    assert_eq!(baseline.plan_lines_m, taller.plan_lines_m);
    assert_eq!(baseline.triangles_m.len(), 60);
    assert!(
        load_gsm(&path, &converter, &hash, &work, &AtomicBool::new(false))
            .unwrap_err()
            .contains("NOT_NEW")
    );
    assert!(
        load_gsm(
            &path,
            &converter,
            &"0".repeat(64),
            &root.join("must-not-exist"),
            &AtomicBool::new(false)
        )
        .unwrap_err()
        .contains("IDENTITY_CHANGED")
    );
    assert!(!root.join("must-not-exist").exists());
    let cancelled_work = work.join("cancelled");
    assert!(
        load_gsm(
            &path,
            &converter,
            &hash,
            &cancelled_work,
            &AtomicBool::new(true)
        )
        .unwrap_err()
        .contains("CANCELLED")
    );
    assert!(!cancelled_work.exists());
    let damaged = work.join("damaged.gsm");
    std::fs::write(&damaged, b"Original intentionally invalid fixture").unwrap();
    assert!(
        load_gsm(
            &damaged,
            &converter,
            &hash,
            &work.join("damaged-import"),
            &AtomicBool::new(false)
        )
        .unwrap_err()
        .contains("CONVERSION_FAILED")
    );
    std::fs::write(work.join("independent-evaluation.json"),serde_json::to_vec_pretty(&serde_json::json!({"source":identity,"baseline":baseline,"taller":taller,"archicad_ipc_used":false})).unwrap()).unwrap();
}

#[test]
#[ignore = "Explicit private installed-library sample; must report current unsupported execution"]
fn installed_library_sample_is_parsed_but_not_falsely_accepted_as_supported() {
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let path = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_INSTALLED_PROBE").expect("Set selected real library GSM"),
    );
    let converter = PathBuf::from(std::env::var_os("OPENARCHI_GSM_PROBE_CONVERTER").unwrap());
    let root = PathBuf::from(std::env::var_os("OPENARCHI_GSM_PROBE_OUTPUT").unwrap());
    let work = root.join(format!(
        "installed-{}",
        openarchi_core::storage::new_document_identity()
    ));
    let hash = gsm::source::file_hash(&converter, 512 * 1024 * 1024).unwrap();
    let (d, identity) =
        gsm::source::load_gsm(&path, &converter, &hash, &work, &AtomicBool::new(false)).unwrap();
    assert_eq!(d.parameters.len(), 77);
    let error = gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap_err();
    assert!(error.contains("UNSUPPORTED"), "{error}");
    std::fs::write(work.join("unsupported-evaluation.json"),serde_json::to_vec_pretty(&serde_json::json!({"source":identity,"parameters":d.parameters.len(),"error":error,"compatibility":"not-supported","partial_mesh_accepted":false})).unwrap()).unwrap();
}
