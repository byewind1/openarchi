//! Private installed resources are supplied explicitly; none are copied into the repo.
use openarchi_core::gsm::{self, Library};
use std::{collections::BTreeMap, path::PathBuf};
#[test]
#[ignore = "Explicit private output directory for numerical SDK comparison"]
fn curve_reference_evaluations() {
    let root =
        PathBuf::from(std::env::var_os("OPENARCHI_GSM_STANDARD_ROOT").expect("private root"));
    let mut evaluations = BTreeMap::new();
    for (name, script) in [
        ("elbow", "RESOL 12\nELBOW 2,90,0.5"),
        (
            "tessellation",
            "TOLER 0.01\nCYLIND 1,1\nADDZ 2\nRADIUS 1,2\nCYLIND 1,1.5\nADDZ 2\nTOLER 0.2\nCYLIND 1,1",
        ),
        (
            "revolve_ruled",
            "RESOL 12\nREVOLVE 2,360,3,0,1,0,2,1,0\nADDZ 3\nREVOLVE 2,90,15,0,1,0,2,1,0\nADDZ 3\nRULED 4,7,0,0,0,1,0,0,1,1,0,0,1,0,0,0,2,1,0,2,1,1,2,0,1,2\nADDZ 3\nRULED{2} 4,7,0,0,0,1,0,0,1,1,0,0,1,0,0,0,2,0,1,2,1,1,2,1,0,2",
        ),
    ] {
        let d = gsm::parse_xml("Original numerical probe", &format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D>RECT2 0,0,1,1</Script_2D></Symbol>"#)).unwrap();
        evaluations.insert(
            name,
            gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap(),
        );
    }
    let authored_probe: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("完整闭环续作/扫掠路径-AC不可变请求.json")).unwrap(),
    )
    .unwrap();
    let script = authored_probe["script"].as_str().unwrap();
    let d=gsm::parse_xml("Original tube numerical probe",&format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D>RECT2 0,0,1,1</Script_2D></Symbol>"#)).unwrap();
    evaluations.insert(
        "tube",
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap(),
    );
    let probe: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("完整闭环续作/多边形切割-AC不可变请求.json")).unwrap(),
    )
    .unwrap();
    let script = probe["script"].as_str().unwrap();
    let d=gsm::parse_xml("Original polygon cut numerical probe",&format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D>RECT2 0,0,1,1</Script_2D></Symbol>"#)).unwrap();
    evaluations.insert(
        "polygon_cut",
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap(),
    );
    for (key, name) in [
        ("groups", "组合实体"),
        ("surface_cut", "平面开孔"),
        ("rounded_prism", "圆角桌面"),
        ("armc", "管支接"),
        ("sloped_prism", "侧面倾斜棱柱"),
        ("slab", "斜面棱柱"),
        ("rounded_equal", "等高圆角桌面"),
        ("straight_hill", "直坡桌面"),
        ("ridge", "退化屋脊"),
        ("cut_open_armc", "开口管切割"),
        ("polyoperations", "轮廓偏移"),
        ("cutform", "有限切割体"),
        ("bent_prism", "弯曲棱柱"),
        ("tangent_arcs", "相切圆弧"),
    ] {
        let probe: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join(format!("完整闭环续作/{name}-AC不可变请求.json"))).unwrap(),
        )
        .unwrap();
        let script = probe["script"].as_str().unwrap();
        let d=gsm::parse_xml("Original profile numerical probe",&format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D>RECT2 0,0,1,1</Script_2D></Symbol>"#)).unwrap();
        evaluations.insert(
            key,
            gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap(),
        );
    }
    let probe: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("完整闭环续作/角度参数-AC不可变请求.json")).unwrap(),
    )
    .unwrap();
    let script = probe["script"].as_str().unwrap();
    let d=gsm::parse_xml("Original angle probe",&format!(r#"<Symbol Version="46" MainGUID="40000000-0000-4000-8000-000000000003"><ParamSection><Parameters><Angle Name="angle"><Value>60</Value></Angle></Parameters></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D>ROT2 angle
RECT2 0,0,2,1</Script_2D></Symbol>"#)).unwrap();
    evaluations.insert(
        "angle",
        gsm::evaluate(&Library::new(), &d, &BTreeMap::new()).unwrap(),
    );
    std::fs::write(
        root.join("完整闭环续作/曲线指令-OA几何.json"),
        serde_json::to_vec_pretty(&evaluations).unwrap(),
    )
    .unwrap();
}
#[test]
#[ignore = "Explicit local authorized Archicad library XML root"]
fn real_standard_cube_dependencies_and_parameter_geometry() {
    let root =
        PathBuf::from(std::env::var_os("OPENARCHI_GSM_STANDARD_ROOT").expect("private root"));
    let mut files = Vec::new();
    fn visit(p: &std::path::Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(p).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                visit(&e.path(), out);
            } else if e.path().extension().is_some_and(|s| s == "xml") {
                out.push(e.path());
            }
        }
    }
    for dir in [
        "Builtin只读展开/XML",
        "Essential只读展开/XML",
        "Object只读展开/XML",
        "Furniture只读展开/XML",
        "BasicXML",
    ] {
        visit(&root.join(dir), &mut files);
    }
    let mut lib = Library::new();
    for p in files {
        let name = p.file_stem().unwrap().to_string_lossy().into_owned();
        let d = gsm::parse_xml(&name, &std::fs::read_to_string(p).unwrap()).unwrap();
        assert!(
            lib.insert(name.to_ascii_lowercase(), d).is_none(),
            "ambiguous {name}"
        );
    }
    let tables = root.join("Tables只读展开/XML");
    if tables.exists() {
        let mut extra = Vec::new();
        visit(&tables, &mut extra);
        for p in extra {
            let name = p.file_stem().unwrap().to_string_lossy().into_owned();
            let d = gsm::parse_xml(&name, &std::fs::read_to_string(p).unwrap()).unwrap();
            lib.insert(name.to_ascii_lowercase(), d);
        }
    }
    let cube = lib.get("cube").unwrap();
    let first = gsm::evaluate(&lib, cube, &BTreeMap::new()).unwrap();
    assert_eq!(first.triangles_m.len(), 12);
    assert_eq!(first.plan_lines_m.len(), 4);
    fn bounds(e: &gsm::Evaluation) -> [[f64; 3]; 2] {
        let mut b = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for p in e.triangles_m.iter().flatten() {
            for i in 0..3 {
                b[0][i] = b[0][i].min(p[i]);
                b[1][i] = b[1][i].max(p[i]);
            }
        }
        b
    }
    assert_eq!(bounds(&first), [[0., 0., 0.], [1., 1., 1.]]);
    let second = gsm::evaluate(&lib, cube, &BTreeMap::from([("a".into(), 2.)])).unwrap();
    assert_eq!(bounds(&second), [[0., 0., 0.], [2., 1., 1.]]);
    assert_ne!(first.plan_lines_m, second.plan_lines_m);
    let dining = lib.get("dining table 01").unwrap();
    let dimensions = BTreeMap::from([("a".into(), 1.8), ("b".into(), 0.9), ("zzyzx".into(), 0.75)]);
    let table = gsm::evaluate(&lib, dining, &dimensions).unwrap();
    let table_bounds = bounds(&table);
    for (actual, expected) in table_bounds
        .into_iter()
        .flatten()
        .zip([0., 0., 0., 1.8, 0.9, 0.75])
    {
        assert!((actual - expected).abs() < 1e-9, "{actual} vs {expected}");
    }
    let mut taller_parameters = dimensions.clone();
    taller_parameters.insert("zzyzx".into(), 1.1);
    let taller = gsm::evaluate(&lib, dining, &taller_parameters).unwrap();
    assert!((bounds(&taller)[1][2] - 1.1).abs() < 1e-9);
    assert_ne!(table.triangles_m, taller.triangles_m);
    let width = gsm::evaluate(&lib, dining, &BTreeMap::from([("a".into(), 2.4)])).unwrap();
    assert!((bounds(&width)[1][0] - 2.4).abs() < 1e-9);
    std::fs::write(root.join("餐桌01-OA默认与变参几何.json"),serde_json::to_vec_pretty(&serde_json::json!({"default_evaluation":gsm::evaluate(&lib,dining,&BTreeMap::new()).unwrap(),"parameters":dimensions,"evaluation":table,"taller_parameters":taller_parameters,"taller":taller})).unwrap()).unwrap();
    let matrix=lib.values().filter(|d|d.placeable&&root.join("BasicXML/Basic Shapes and Special Constructions").join(format!("{}.xml",d.name)).exists()).map(|d|{let r=gsm::evaluate(&lib,d,&BTreeMap::new());serde_json::json!({"name":d.name,"geometry_evaluated":r.is_ok(),"triangles":r.as_ref().ok().map(|e|e.triangles_m.len()),"plan_lines":r.as_ref().ok().map(|e|e.plan_lines_m.len()),"warnings":r.as_ref().ok().map(|e|&e.warnings),"error":r.err()})}).collect::<Vec<_>>();
    let furniture = lib
        .values()
        .filter(|d| {
            d.placeable
                && root
                    .join("Tables只读展开/XML/Tables/Tables")
                    .join(format!("{}.xml", d.name))
                    .exists()
        })
        .map(|d| {
            let e = gsm::evaluate(&lib, d, &BTreeMap::new());
            serde_json::json!({"name":d.name,"geometry_evaluated":e.is_ok(),"error":e.err()})
        })
        .collect::<Vec<_>>();
    std::fs::write(
        root.join("真实家具当前求值矩阵.json"),
        serde_json::to_vec_pretty(&furniture).unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.join("真实标准库当前求值矩阵.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"cube_default":first,"cube_width2":second,"matrix":matrix}),
        )
        .unwrap(),
    )
    .unwrap();
    println!("real Cube: 12 triangles, 4 actual plan edges; A 1→2 m, source macros executed");
}
