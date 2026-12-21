//! Explicit private converted-library probes. No vendor sources in this repository.
use openarchi_core::{
    gsm::{
        self, Library,
        instance::{Bundle, Instance},
    },
    model::Point,
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};
#[test]
#[ignore = "Explicit private conversion cache, object-name list and output path required"]
fn authorized_cached_library_parameter_evaluation_matrix() {
    let root = PathBuf::from(std::env::var_os("OPENARCHI_GSM_CACHE_ROOT").expect("private cache"));
    let names: Vec<String> = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OPENARCHI_GSM_CACHE_NAMES").expect("names")).unwrap(),
    )
    .unwrap();
    let output =
        PathBuf::from(std::env::var_os("OPENARCHI_GSM_CACHE_OUTPUT").expect("private output"));
    let mut lib = Library::new();
    let mut sources = BTreeMap::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let p = entry.unwrap().path();
        let identity = p.join("source-identity.json");
        let xml = p.join("definition.xml");
        if !identity.is_file() || !xml.is_file() {
            continue;
        }
        let source: gsm::source::SourceIdentity =
            serde_json::from_slice(&std::fs::read(identity).unwrap()).unwrap();
        let name = source
            .path
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let d = gsm::parse_xml(&name, &std::fs::read_to_string(xml).unwrap()).unwrap();
        let id = format!("{}:{}", d.main_guid, d.xml_sha256);
        sources.insert(id.clone(), source);
        lib.insert(id, d);
    }
    let mut matrix = Vec::new();
    for name in names {
        let found = lib
            .iter()
            .filter(|(_, d)| d.name == name)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "unique {name}");
        let (key, d) = found[0];
        let instance = Instance {
            material_bindings: Default::default(),
            random_seed: 0,
            bundle: Arc::new(Bundle::new(d.clone(), lib.clone(), sources[key].clone()).unwrap()),
            parameters: Default::default(),
            position: Point::default(),
            rotation_degrees: 0.,
            bottom_offset: 0.,
        };
        let e = instance.evaluate();
        let mut parameter_checks = Vec::new();
        if e.is_ok() {
            let before = instance.snapshot(1, 0.).unwrap();
            let restored: Instance =
                serde_json::from_slice(&serde_json::to_vec(&instance).unwrap()).unwrap();
            assert_eq!(restored.snapshot(1, 0.).unwrap(), before);
            for parameter in ["a", "b"] {
                let Some(value) = d
                    .parameters
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(parameter))
                    .and_then(|p| p.value)
                else {
                    continue;
                };
                let mut edited = instance.clone();
                edited.parameters.insert(parameter.into(), value * 1.1);
                let after = edited.snapshot(1, 0.);
                parameter_checks.push(serde_json::json!({"parameter":parameter,"before":value,"requested":value*1.1,"evaluated":after.is_ok(),"geometry_changed":after.as_ref().ok().map(|a|a.mesh != before.mesh),"plan_changed":after.as_ref().ok().map(|a|a.plan_lines != before.plan_lines),"bounds_before":before.bounds.map(|p|p.to_array()),"bounds_after":after.as_ref().ok().map(|a|a.bounds.map(|p|p.to_array())),"error":after.err()}));
                assert!(instance.parameters.is_empty(), "isolated parameter changes");
            }
        }
        matrix.push(serde_json::json!({"name":name,"main_guid":d.main_guid,"xml_sha256":d.xml_sha256,"placeable":d.placeable,"can_insert":e.is_ok(),"parameter_checks":parameter_checks,"triangles":e.as_ref().ok().map(|e|e.triangles_m.len()),"plan_lines":e.as_ref().ok().map(|e|e.plan_lines_m.len()),"warnings":e.as_ref().ok().map(|e|&e.warnings),"error":e.err()}));
    }
    let failures = matrix.iter().filter(|e| e["can_insert"] != true).count();
    let expect_all = std::env::var("OPENARCHI_GSM_CACHE_EXPECT_ALL").as_deref() == Ok("1");
    std::fs::write(output,serde_json::to_vec_pretty(&serde_json::json!({"probe_only":!expect_all,"engine_rule_version":gsm::EVALUATOR_RULE_VERSION,"objects":matrix.len(),"can_insert":matrix.len()-failures,"matrix":matrix})).unwrap()).unwrap();
    println!(
        "PRIVATE CACHE MATRIX: {} / {} evaluated",
        matrix.len() - failures,
        matrix.len()
    );
    if expect_all {
        assert_eq!(failures, 0, "private matrix contains unsupported objects");
    }
    if std::env::var("OPENARCHI_GSM_CACHE_EXPECT_PARAMETER_GEOMETRY").as_deref() == Ok("1") {
        for row in &matrix {
            let checks = row["parameter_checks"].as_array().unwrap();
            assert_eq!(checks.len(), 2, "A/B checks for {}", row["name"]);
            assert!(
                checks.iter().all(|c| c["evaluated"] == true
                    && c["geometry_changed"] == true
                    && c["plan_changed"] == true),
                "real parameter geometry: {}",
                row["name"]
            );
        }
    }
}
