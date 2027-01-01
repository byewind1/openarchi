use openarchi_core::gsm::{self, catalog::Inspect};
use std::{path::PathBuf, sync::atomic::AtomicBool};

#[test]
#[ignore = "explicit private real library request, isolated cache profile and unused report required"]
fn real_library_admission_cache_skips_repeated_extraction_and_conversion() {
    use std::{io::Write, time::Instant};
    let request: Inspect = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OPENARCHI_GSM_CACHE_REAL_REQUEST").expect("request"))
            .unwrap(),
    )
    .unwrap();
    let output =
        PathBuf::from(std::env::var_os("OPENARCHI_GSM_CACHE_REAL_REPORT").expect("new report"));
    let profile = std::env::var_os("OPENARCHI_CONFIG_DIR").expect("isolated explicit profile");
    assert!(std::path::Path::new(&profile).is_absolute());
    let before = gsm::source::activity();
    let timer = Instant::now();
    let first = gsm::catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    let cold_ms = timer.elapsed().as_secs_f64() * 1000.;
    let after = gsm::source::activity();
    let timer = Instant::now();
    let second = gsm::catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    let warm_ms = timer.elapsed().as_secs_f64() * 1000.;
    let warm = gsm::source::activity();
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::to_value(&second).unwrap()
    );
    assert_eq!(warm.conversions_started, after.conversions_started);
    assert_eq!(warm.extractions_started, after.extractions_started);
    assert!(first.entries.iter().any(|e| e.can_insert()));
    let report = serde_json::json!({"source":request.path,"objects":first.entries.len(),"insertable":first.entries.iter().filter(|e|e.can_insert()).count(),"cold_ms":cold_ms,"warm_ms":warm_ms,"cold_conversions_started":after.conversions_started-before.conversions_started,"cold_extractions_started":after.extractions_started-before.extractions_started,"warm_conversions_started":warm.conversions_started-after.conversions_started,"warm_extractions_started":warm.extractions_started-after.extractions_started,"frozen_results_equal":true});
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(output)
        .unwrap();
    file.write_all(&serde_json::to_vec_pretty(&report).unwrap())
        .unwrap();
    println!("REAL_LIBRARY_CACHE={report}");
}

#[test]
#[ignore = "explicit verified real request, cache profile and unused readback report required"]
fn real_saved_library_cache_restores_without_running_any_helper() {
    use std::io::Write;
    let request: Inspect = serde_json::from_slice(
        &std::fs::read(std::env::var_os("OPENARCHI_GSM_CACHE_REAL_REQUEST").unwrap()).unwrap(),
    )
    .unwrap();
    let before = gsm::source::activity();
    let catalogue = gsm::catalog::restore_cached(&request, &AtomicBool::new(false))
        .unwrap()
        .expect("valid saved admission cache");
    let after = gsm::source::activity();
    assert_eq!(before.conversions_started, after.conversions_started);
    assert_eq!(before.extractions_started, after.extractions_started);
    let report = serde_json::json!({"restored":true,"objects":catalogue.entries.len(),"source":catalogue.source,"converter_starts":after.conversions_started-before.conversions_started,"extractor_starts":after.extractions_started-before.extractions_started});
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(std::env::var_os("OPENARCHI_GSM_CACHE_REAL_REPORT").unwrap())
        .unwrap();
    f.write_all(&serde_json::to_vec_pretty(&report).unwrap())
        .unwrap();
    println!("REAL_CACHE_RESTORE={report}");
}

fn authored_entry(name: &str, placeable: Option<bool>, error: Option<&str>) -> gsm::catalog::Entry {
    let instance = placeable.map(|placeable| {
        let definition = gsm::parse_xml(name, &format!(r#"<Symbol Version="46" IsPlaceable="{placeable}" MainGUID="10000000-0000-4000-8000-000000000010"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[BLOCK 1,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,1,1]]></Script_2D></Symbol>"#)).unwrap();
        gsm::instance::Instance {
            material_bindings: Default::default(),
            random_seed: 0,
            bundle: std::sync::Arc::new(gsm::instance::Bundle::new(definition, Default::default(), gsm::source::SourceIdentity {
                path: PathBuf::from(format!("{name}.gsm")), sha256: "authored".into(), converter_path: "unused".into(), converter_sha256: "unused".into(), container: None,
            }).unwrap()),
            parameters: Default::default(), position: Default::default(), rotation_degrees: 0., bottom_offset: 0.,
        }
    });
    gsm::catalog::Entry {
        path: format!("{name}.gsm").into(),
        name: name.into(),
        instance,
        error: error.map(str::to_owned),
        warnings: vec![],
        parameter_rules: Default::default(),
    }
}

#[test]
fn auxiliary_classification_uses_definition_metadata_not_names_or_evaluation_errors() {
    let auxiliary = authored_entry("PlainDependency", Some(false), Some("GSM_NOT_PLACEABLE"));
    assert!(auxiliary.is_auxiliary());
    assert_eq!(auxiliary.placeable(), Some(false));
    assert_eq!(auxiliary.entry_kind(), "auxiliary_macro");
    assert!(!auxiliary.can_insert());
    assert!(!authored_entry("DependencyWithoutError", Some(false), None).can_insert());
    let object = authored_entry("MacroNamedChair", Some(true), None);
    assert!(!object.is_auxiliary());
    assert_eq!(object.entry_kind(), "object");
    assert!(object.can_insert());
    let failed = authored_entry(
        "FailedMacroNamedBed",
        Some(true),
        Some("GDL_PARAMETER_ERROR"),
    );
    assert!(!failed.is_auxiliary());
    assert_eq!(failed.entry_kind(), "object");
    assert!(!failed.can_insert());
    let unknown = authored_entry("UnknownMacro", None, Some("INVALID_GSM_XML"));
    assert!(!unknown.is_auxiliary());
    assert_eq!(unknown.placeable(), None);
    assert_eq!(unknown.entry_kind(), "unknown");
    assert!(!unknown.can_insert());
}

#[test]
fn catalogue_classification_metadata_preserves_query_and_inspect_pagination_and_diagnostics() {
    let catalogue = gsm::catalog::Catalogue {
        source: "authored".into(),
        entries: vec![
            authored_entry("PlainDependency", Some(false), Some("GSM_NOT_PLACEABLE")),
            authored_entry("MacroNamedChair", Some(true), None),
            authored_entry("FailedBed", Some(true), Some("GDL_PARAMETER_ERROR")),
            authored_entry("UnknownMacro", None, Some("INVALID_GSM_XML")),
        ],

        resident: Default::default(),
    };
    let mut query = gsm::catalog::Query {
        search: String::new(),
        definition_id: None,
        offset: 0,
        limit: 2,
        include_parameters: false,
        include_instance: false,
        parameter_offset: 0,
        parameter_limit: 32,
        fields: Vec::new(),
    };
    let first = gsm::catalog::query(&catalogue, &query).unwrap();
    assert_eq!(first["total"], 4);
    assert_eq!(first["next_offset"], 2);
    assert_eq!(first["entries"][0]["entry_kind"], "auxiliary_macro");
    assert_eq!(first["entries"][0]["placeable"], false);
    assert_eq!(first["entries"][0]["can_insert"], false);
    assert_eq!(first["entries"][0]["error"], "GSM_NOT_PLACEABLE");
    assert_eq!(first["entries"][1]["entry_kind"], "object");
    assert_eq!(first["entries"][1]["can_insert"], true);
    query.offset = 2;
    let second = gsm::catalog::query(&catalogue, &query).unwrap();
    assert_eq!(second["total"], 4);
    assert!(second["next_offset"].is_null());
    assert_eq!(second["entries"][0]["entry_kind"], "object");
    assert_eq!(second["entries"][0]["error"], "GDL_PARAMETER_ERROR");
    assert_eq!(second["entries"][1]["entry_kind"], "unknown");
    assert!(second["entries"][1]["placeable"].is_null());
    assert_eq!(second["entries"][1]["error"], "INVALID_GSM_XML");
    let inspect = Inspect {
        path: catalogue.source.clone(),
        converter: "unused".into(),
        converter_sha256: "unused".into(),
        dependency_roots: vec![],
        offset: 2,
        limit: 2,
        include_instance: false,
        refresh: false,
    };
    let page = gsm::catalog::response(&inspect, &catalogue).unwrap();
    assert_eq!(page["total"], second["total"]);
    assert_eq!(page["next_offset"], second["next_offset"]);
    for i in 0..2 {
        for field in ["name", "entry_kind", "placeable", "can_insert", "error"] {
            assert_eq!(page["entries"][i][field], second["entries"][i][field]);
        }
    }
}

fn request(path: PathBuf) -> Inspect {
    let converter = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_CONVERTER").expect("Explicit private converter"),
    );
    let hash = gsm::source::file_hash(&converter, 512 * 1024 * 1024).unwrap();
    Inspect {
        path,
        converter,
        converter_sha256: hash,
        dependency_roots: Vec::new(),
        offset: 0,
        limit: 20,
        include_instance: false,
        refresh: false,
    }
}
#[test]
#[ignore = "Explicit private original compiled GSM dependency fixtures"]
fn folder_admits_real_macro_dependency_and_single_file_refuses_missing_macro() {
    let root = PathBuf::from(
        std::env::var_os("OPENARCHI_GSM_PROBE_OUTPUT").expect("Private evidence root"),
    );
    let request = request(root.join("原创宏依赖图库"));
    let catalogue = gsm::catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    let parent = catalogue
        .entries
        .iter()
        .find(|e| e.name == "OA_MacroTable")
        .unwrap();
    assert!(parent.error.is_none(), "{:?}", parent.error);
    let instance = parent.instance.as_ref().unwrap();
    assert_eq!(instance.bundle.macros().len(), 1);
    let a = instance.snapshot(1, 0.).unwrap();
    let mut modified = instance.clone();
    modified.parameters.insert("height".into(), 1.2);
    let b = modified.snapshot(1, 0.).unwrap();
    assert_eq!(a.mesh.triangles.len(), 60);
    assert_eq!(a.plan_lines, b.plan_lines);
    assert!((b.bounds[1].z - 1.2).abs() < 1e-10);
    let child = catalogue
        .entries
        .iter()
        .find(|e| e.name == "OA_Leg")
        .unwrap();
    assert_eq!(child.error.as_deref(), Some("GSM_NOT_PLACEABLE"));
    let missing = gsm::catalog::inspect(
        &Inspect {
            path: request.path.join("OA_MacroTable.gsm"),
            ..request.clone()
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(
        missing.entries[0]
            .error
            .as_ref()
            .unwrap()
            .contains("MACRO_UNRESOLVED")
    );
    let json = gsm::catalog::response(&request, &catalogue).unwrap();
    assert_eq!(json["total"], 2);
    assert!(
        json["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["instance"].is_null())
    );
    std::fs::write(root.join("真实宏依赖图库验证.json"),serde_json::to_vec_pretty(&serde_json::json!({"catalogue":json,"baseline_bounds":a.bounds.map(|p|p.to_array()),"modified_bounds":b.bounds.map(|p|p.to_array()),"missing_dependency_error":missing.entries[0].error})).unwrap()).unwrap();
}
#[test]
#[ignore = "Explicit installed libpack source; copies no library assets into public fixtures"]
fn installed_package_resolves_shared_macros_and_preserves_source_identity() {
    let path = PathBuf::from(
        "/Applications/GRAPHISOFT/Archicad 29/Archicad Library Packages/Basic Shapes and Special Constructions.libpack",
    );
    let before = gsm::source::file_hash(&path, 1024 * 1024 * 1024).unwrap();
    let mut request = request(path.clone());
    request.dependency_roots = gsm::catalog::detect()
        .unwrap()
        .remove(0)
        .shared_dependencies;
    let catalogue = gsm::catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    let cube = catalogue.entries.iter().find(|e| e.name == "Cube").unwrap();
    assert!(cube.error.is_none(), "{:?}", cube.error);
    assert!(
        !cube.warnings.is_empty(),
        "Unbound source attributes must remain visible"
    );
    let json = gsm::catalog::query(
        &catalogue,
        &gsm::catalog::Query {
            search: "Cube".into(),
            definition_id: Some(cube.instance.as_ref().unwrap().bundle.identity().into()),
            offset: 0,
            limit: 1,
            include_parameters: false,
            include_instance: false,
            parameter_offset: 0,
            parameter_limit: 32,
            fields: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(json["entries"][0]["can_insert"], true);
    assert_eq!(json["entries"][0]["compatible"], false);
    assert!(json["entries"][0]["instance_ref"]["definition_id"].is_string());
    assert_eq!(
        cube.instance
            .as_ref()
            .unwrap()
            .bundle
            .source()
            .container
            .as_ref()
            .unwrap()
            .sha256,
        before
    );
    assert_eq!(
        gsm::source::file_hash(&path, 1024 * 1024 * 1024).unwrap(),
        before
    );
    let reloaded = gsm::catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        cube.instance.as_ref().unwrap().bundle.identity(),
        reloaded
            .entries
            .iter()
            .find(|e| e.name == "Cube")
            .unwrap()
            .instance
            .as_ref()
            .unwrap()
            .bundle
            .identity(),
        "Fresh extraction paths must not create a different definition identity"
    );
    let output = PathBuf::from(std::env::var_os("OPENARCHI_GSM_PROBE_OUTPUT").unwrap());
    std::fs::write(output.join("Archicad库包实际支持矩阵.json"),serde_json::to_vec_pretty(&serde_json::json!({"package_sha256":before,"entries":catalogue.entries.iter().map(|e|serde_json::json!({"name":e.name,"error":e.error})).collect::<Vec<_>>()})).unwrap()).unwrap();
}

#[test]
fn resident_library_cache_merges_cross_package_definitions_and_evicts_oldest_lru() {
    use std::sync::Arc;
    let entry = |source: &str, name: &str| {
        let definition = gsm::parse_xml(
            name,
            &format!(r#"<Symbol Version="46" IsPlaceable="true" MainGUID="10000000-0000-4000-8000-0000000000{:02}"><ParamSection><Parameters/></ParamSection><Script_3D><![CDATA[BLOCK 1,1,1]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,1,1]]></Script_2D></Symbol>"#, name.len()),
        ).unwrap();
        let instance = gsm::instance::Instance {
            material_bindings: Default::default(),
            random_seed: 0,
            bundle: Arc::new(
                gsm::instance::Bundle::new(
                    definition,
                    Default::default(),
                    gsm::source::SourceIdentity {
                        path: PathBuf::from(format!("{name}.gsm")),
                        sha256: "authored".into(),
                        converter_path: "unused".into(),
                        converter_sha256: "unused".into(),
                        container: Some(gsm::source::ContainerIdentity {
                            path: PathBuf::from(source),
                            sha256: "container-hash".into(),
                            member: PathBuf::from(format!("{name}.gsm")),
                        }),
                    },
                )
                .unwrap(),
            ),
            parameters: Default::default(),
            position: Default::default(),
            rotation_degrees: 0.,
            bottom_offset: 0.,
        };
        let id = instance.bundle.identity().to_owned();
        (
            gsm::catalog::Entry {
                path: PathBuf::from(format!("{source}/{name}.gsm")),
                name: name.into(),
                instance: Some(instance),
                error: None,
                warnings: vec![],
                parameter_rules: Default::default(),
            },
            id,
        )
    };
    let (entry_a, id_a) = entry("/explicit/libA.libpack", "ChairA");
    let (entry_b, id_b) = entry("/explicit/libB.libpack", "TableB");
    let a = Arc::new(gsm::catalog::Catalogue {
        source: PathBuf::from("/explicit/libA.libpack"),
        entries: vec![entry_a],
        resident: Default::default(),
    });
    let b = Arc::new(gsm::catalog::Catalogue {
        source: PathBuf::from("/explicit/libB.libpack"),
        entries: vec![entry_b],
        resident: Default::default(),
    });
    let loaded_a = gsm::catalog::merge_resident(None, a);
    let loaded_ab = gsm::catalog::merge_resident(Some(loaded_a), b);
    for id in [&id_a, &id_b] {
        let resolved = gsm::instance::Input::Definition(gsm::instance::DefinitionInput {
            definition_id: id.clone(),
            random_seed: 0,
            parameters: Default::default(),
            material_bindings: Default::default(),
            position: Default::default(),
            rotation_degrees: 0.,
            bottom_offset: 0.,
        })
        .resolve(
            &openarchi_core::model::Project::default(),
            Some(loaded_ab.as_ref()),
        );
        assert!(
            resolved.is_ok(),
            "cross-package definition must stay loaded: {resolved:?}"
        );
    }
    let page = gsm::catalog::query(
        &loaded_ab,
        &gsm::catalog::Query {
            search: String::new(),
            definition_id: None,
            offset: 0,
            limit: 50,
            include_parameters: false,
            include_instance: false,
            parameter_offset: 0,
            parameter_limit: 32,
            fields: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(page["total"], 2);

    // Loading more than the bounded limit evicts the oldest library only.
    let mut merged = loaded_ab;
    let mut identities = vec![id_a, id_b];
    for index in 2..=gsm::catalog::RESIDENT_LIBRARY_LIMIT {
        let (entry, id) = entry(
            &format!("/explicit/lib{index}.libpack"),
            &format!("Item{index}"),
        );
        identities.push(id);
        merged = gsm::catalog::merge_resident(
            Some(merged),
            Arc::new(gsm::catalog::Catalogue {
                source: PathBuf::from(format!("/explicit/lib{index}.libpack")),
                entries: vec![entry],
                resident: Default::default(),
            }),
        );
    }
    assert_eq!(merged.entries.len(), gsm::catalog::RESIDENT_LIBRARY_LIMIT);
    let oldest = gsm::instance::Input::Definition(gsm::instance::DefinitionInput {
        definition_id: identities[0].clone(),
        random_seed: 0,
        parameters: Default::default(),
        material_bindings: Default::default(),
        position: Default::default(),
        rotation_degrees: 0.,
        bottom_offset: 0.,
    })
    .resolve(
        &openarchi_core::model::Project::default(),
        Some(merged.as_ref()),
    );
    assert_eq!(
        oldest.unwrap_err(),
        "GSM_DEFINITION_NOT_LOADED: inspect the library or query a saved instance first"
    );
    let newest = gsm::instance::Input::Definition(gsm::instance::DefinitionInput {
        definition_id: identities.last().unwrap().clone(),
        random_seed: 0,
        parameters: Default::default(),
        material_bindings: Default::default(),
        position: Default::default(),
        rotation_degrees: 0.,
        bottom_offset: 0.,
    })
    .resolve(
        &openarchi_core::model::Project::default(),
        Some(merged.as_ref()),
    );
    assert!(newest.is_ok());
    // Refreshing an existing source moves it to the recent end instead of duplicating.
    let (refresh_entry, refresh_id) = entry("/explicit/lib2.libpack", "Item2");
    merged = gsm::catalog::merge_resident(
        Some(merged),
        Arc::new(gsm::catalog::Catalogue {
            source: PathBuf::from("/explicit/lib2.libpack"),
            entries: vec![refresh_entry],
            resident: Default::default(),
        }),
    );
    assert_eq!(refresh_id, identities[2]);
    assert_eq!(merged.entries.len(), gsm::catalog::RESIDENT_LIBRARY_LIMIT);
}

#[test]
fn query_instance_fields_trim_large_bundle_summaries_and_reject_unknown_fields() {
    let catalogue = gsm::catalog::Catalogue {
        source: "authored-summary".into(),
        entries: vec![authored_entry("MacroNamedChair", Some(true), None)],
        resident: Default::default(),
    };
    let mut query = gsm::catalog::Query {
        search: "MacroNamedChair".into(),
        definition_id: None,
        offset: 0,
        limit: 1,
        include_parameters: false,
        include_instance: true,
        parameter_offset: 0,
        parameter_limit: 32,
        fields: vec!["definition_id".into(), "name".into(), "position".into()],
    };
    let full = gsm::catalog::query(
        &catalogue,
        &gsm::catalog::Query {
            fields: Vec::new(),
            ..query.clone()
        },
    )
    .unwrap();
    let trimmed = gsm::catalog::query(&catalogue, &query).unwrap();
    let instance = trimmed["entries"][0]["instance"].as_object().unwrap();
    assert_eq!(instance.len(), 3);
    assert!(instance["definition_id"].is_string());
    assert_eq!(instance["name"], "MacroNamedChair");
    assert!(instance["position"].is_object());
    assert!(
        serde_json::to_string(&trimmed).unwrap().len()
            < serde_json::to_string(&full).unwrap().len()
    );
    query.fields = vec!["bundle".into()];
    let error = gsm::catalog::query(&catalogue, &query).unwrap_err();
    assert!(error.contains("INVALID_GSM_FIELDS"), "{error}");
    query.fields = Vec::new();
    query.include_instance = false;
    query.fields = vec!["name".into()];
    let error = gsm::catalog::query(&catalogue, &query).unwrap_err();
    assert!(error.contains("GSM_FIELDS_REQUIRE_INSTANCE"), "{error}");
}
