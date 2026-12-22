use openarchi_core::{
    automation_registry::NativeBatch,
    editor::Editor,
    gsm::{
        self,
        instance::{Bundle, Instance},
        source::SourceIdentity,
        surface_catalog::{self, Candidate},
    },
    model::{ModelAdapter, Point, Project, Shape},
    storage::JsonAdapter,
    surfaces::{ImportedSurface, SurfaceId, SurfaceLibrary},
};
use std::{collections::BTreeMap, sync::Arc};
fn object(script: &str) -> Instance {
    let xml = format!(
        r#"<Symbol Version="46" MainGUID="10000000-0000-4000-8000-000000000077"><ParamSection><Parameters><Material Name="top"><Value>14</Value></Material><Material Name="leg"><Value>11</Value></Material></Parameters></ParamSection><Script_3D><![CDATA[{script}]]></Script_3D><Script_2D><![CDATA[RECT2 0,0,2,1]]></Script_2D></Symbol>"#
    );
    Instance {
        bundle: Arc::new(
            Bundle::new(
                gsm::parse_xml("Authored two-part table", &xml).unwrap(),
                BTreeMap::new(),
                SourceIdentity {
                    path: "authored.gsm".into(),
                    sha256: "authored".into(),
                    converter_path: "none".into(),
                    converter_sha256: "none".into(),
                    container: None,
                },
            )
            .unwrap(),
        ),
        parameters: BTreeMap::new(),
        material_bindings: BTreeMap::from([
            ("top".into(), SurfaceId::Timber),
            ("leg".into(), SurfaceId::Metal),
        ]),
        position: Point::default(),
        random_seed: 0,
        rotation_degrees: 0.,
        bottom_offset: 0.,
    }
}
const SCRIPT: &str =
    "MATERIAL top\nADDZ 0.7\nBLOCK 2,1,0.1\nDEL 1\nMATERIAL leg\nBLOCK 0.1,0.1,0.7";

#[test]
#[ignore = "Explicit private source, pinned converter and evidence directory"]
fn install_once_then_reopen_without_source_or_converter() {
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let converter = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_CONVERTER").unwrap());
    let request = surface_catalog::Inspect {
        path: PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_SOURCE").unwrap()),
        converter_sha256: gsm::source::file_hash(&converter, 512 * 1024 * 1024).unwrap(),
        converter,
        action: if std::env::var_os("OPENARCHI_MATERIAL_EXPLICIT_UPDATE").is_some() {
            surface_catalog::Action::Update
        } else {
            surface_catalog::Action::Install
        },
        ..Default::default()
    };
    let installed = surface_catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    let id = installed.installed_id.unwrap();
    let output = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_OUTPUT").unwrap());
    std::fs::write(
        output.join("一次导入目录结果.json"),
        serde_json::to_vec_pretty(&installed.libraries).unwrap(),
    )
    .unwrap();
    assert!(installed.libraries[0].total >= 851);
    assert!(installed.libraries[0].available >= 2);
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "installed_library_reopen_child"])
        .env("OPENARCHI_SURFACE_INSTALLED_CHILD", &id)
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
    std::fs::write(output.join("独立进程无源库复用.txt"), child.stdout).unwrap();
}
#[test]
#[ignore = "Subprocess fixture from install-once test"]
fn installed_library_reopen_child() {
    use std::sync::atomic::AtomicBool;
    let id = std::env::var("OPENARCHI_SURFACE_INSTALLED_CHILD").unwrap();
    let no = AtomicBool::new(false);
    let before = gsm::source::activity();
    let mut request = surface_catalog::Inspect {
        action: surface_catalog::Action::Installed { id },
        ..Default::default()
    };
    assert!(request.path.as_os_str().is_empty() && request.converter.as_os_str().is_empty());
    for member in [
        "Surface Catalog/Wood/Wood - Oak Dark.gsm",
        "Surface Catalog/Metal/Metal - Low Carbon Steel.gsm",
    ] {
        request.member = Some(member.into());
        let r = surface_catalog::inspect(&request, &no).unwrap();
        let selected = r.selected.unwrap();
        let mut project = Project::default();
        let id = selected.add_to(&mut project.surfaces).unwrap();
        let saved = JsonAdapter.export(&project).unwrap();
        let reopened = JsonAdapter.import(&saved).unwrap();
        assert_eq!(reopened.surfaces.surface(id), project.surfaces.surface(id));
        assert!(surface_catalog::resolve(&surface_catalog::admit(&selected).unwrap()).is_ok());
    }
    let after = gsm::source::activity();
    assert_eq!(before.conversions_started, after.conversions_started);
    assert_eq!(before.extractions_started, after.extractions_started);
    println!(
        "PASS: independent process, empty source/converter paths, two materials reused in new projects, save/reopen preserved, zero converter/extraction calls"
    );
}
#[test]
fn part_bindings_are_not_source_indices_and_survive_transform_undo_reopen() {
    let instance = object(SCRIPT);
    let evaluated = instance.evaluate().unwrap();
    assert_eq!(
        evaluated.triangle_materials.len(),
        evaluated.triangles_m.len()
    );
    assert_eq!(
        &evaluated.triangle_materials[..12],
        &[Some(SurfaceId::Timber); 12]
    );
    assert_eq!(
        &evaluated.triangle_materials[12..],
        &[Some(SurfaceId::Metal); 12]
    );
    assert_eq!(
        evaluated.effective_material_bindings,
        instance.material_bindings
    );
    assert!(!evaluated.effective_parameters.contains_key("top"));
    let mut unbound = instance.clone();
    unbound.material_bindings.clear();
    let unbound = unbound.evaluate().unwrap();
    assert!(unbound.triangle_materials.iter().all(Option::is_none));
    assert!(unbound.warnings.iter().any(|s| s.contains("MATERIAL 14")));
    let mut second = instance.clone();
    second
        .material_bindings
        .insert("top".into(), SurfaceId::Metal);
    second.position = Point::new(5., 0.);
    let mut editor = Editor::new(Project::default());
    let batch:NativeBatch=serde_json::from_value(serde_json::json!({"version":1,"creates":[{"name":"wood_table","story":0,"layer":0,"material":"concrete","geometry":{"type":"gsm_object","instance":instance}},{"name":"steel_table","story":0,"layer":0,"material":"concrete","geometry":{"type":"gsm_object","instance":second}}]})).unwrap();
    let prepared = editor
        .prepare_batch_change(0, &batch.lower(&editor).unwrap())
        .unwrap();
    editor.commit_change("material-test", &prepared).unwrap();
    let id = editor.project.elements[0].id;
    let mut edited = editor.project.elements[0].clone();
    let Shape::GsmObject { spec } = &mut edited.shape else {
        panic!()
    };
    spec.material_bindings
        .insert("top".into(), SurfaceId::Metal);
    spec.rotation_degrees = 90.;
    spec.position = Point::new(3., 4.);
    editor.replace_element(edited).unwrap();
    editor.undo();
    let Shape::GsmObject { spec } = &editor.project.elements[0].shape else {
        panic!()
    };
    assert_eq!(spec.material_bindings["top"], SurfaceId::Timber);
    let Shape::GsmObject { spec: second } = &editor.project.elements[1].shape else {
        panic!()
    };
    assert_eq!(second.material_bindings["top"], SurfaceId::Metal);
    assert!(
        second
            .evaluate()
            .unwrap()
            .triangle_materials
            .iter()
            .all(|id| *id == Some(SurfaceId::Metal))
    );
    editor.redo();
    let saved = JsonAdapter.export(&editor.project).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap()["schema_version"],
        46
    );
    let reopened = JsonAdapter.import(&saved).unwrap();
    assert_eq!(reopened.elements[0].id, id);
    assert_eq!(reopened.elements, editor.project.elements);
    let mut invalid = reopened.clone();
    if let Shape::GsmObject { spec } = &mut invalid.elements[0].shape {
        spec.material_bindings
            .insert("top".into(), SurfaceId(123456));
    }
    assert!(invalid.validate().is_err());
}
#[test]
fn cuts_groups_macro_frames_and_rejection_keep_material_alignment() {
    let a = object("MATERIAL top\nADDZ 0.5\nCUTPLANE\nDEL 1\nBLOCK 1,1,1\nCUTEND")
        .evaluate()
        .unwrap();
    assert!(!a.triangles_m.is_empty());
    assert_eq!(a.triangles_m.len(), a.triangle_materials.len());
    assert!(
        a.triangle_materials
            .iter()
            .all(|m| *m == Some(SurfaceId::Timber))
    );
    let a = object(
        "GROUP \"part\"\nMATERIAL top\nBLOCK 1,1,1\nENDGROUP\nMATERIAL leg\nPLACEGROUP \"part\"",
    )
    .evaluate()
    .unwrap();
    assert!(
        a.triangle_materials
            .iter()
            .all(|m| *m == Some(SurfaceId::Timber))
    );
    let a=object("ADDZ 0.5\nCUTPLANE\nDEL 1\nMATERIAL top\nBLOCK 1,1,1\nMATERIAL leg\nADDX 2\nBLOCK 1,1,1\nCUTEND").evaluate().unwrap_err();
    assert!(a.contains("MIXED_MATERIAL_BOOLEAN_UNVERIFIED"), "{a}");
    let mut a = object(SCRIPT);
    a.material_bindings
        .insert("unknown".into(), SurfaceId::Timber);
    assert!(
        a.evaluate()
            .unwrap_err()
            .contains("UNKNOWN_MATERIAL_PARAMETER")
    );
    let mut root = object("MATERIAL top\nCALL \"child\" PARAMETERS\nBLOCK 1,1,1");
    let mut child = root.bundle.definition().clone();
    child.name = "child".into();
    child.scripts.insert(
        "Script_3D".into(),
        "BLOCK 0.1,0.1,0.1\nMATERIAL leg\nBLOCK 0.2,0.2,0.2".into(),
    );
    root.bundle = Arc::new(
        Bundle::new(
            root.bundle.definition().clone(),
            BTreeMap::from([("child".into(), child)]),
            root.bundle.source().clone(),
        )
        .unwrap(),
    );
    let result = root.evaluate().unwrap();
    assert_eq!(result.triangle_materials.len(), 36);
    assert_eq!(result.triangle_materials[0], Some(SurfaceId::Timber));
    assert_eq!(result.triangle_materials[12], None);
    assert_eq!(result.triangle_materials[24], Some(SurfaceId::Timber));
}
pub fn candidate() -> Candidate {
    Candidate {
        name: "Authored surface".into(),
        color: [12, 34, 56],
        transparency: 0,
        imported: Arc::new(ImportedSurface {
            source_path: "authored, not Graphisoft".into(),
            source_sha256: "1".repeat(64),
            member_sha256: "2".repeat(64),
            converter_sha256: "3".repeat(64),
            main_guid: "10000000-0000-4000-8000-000000000088".into(),
            limitations: vec!["Basic RGB only".into()],
            texture: None,
        }),
    }
}
#[test]
fn missing_texture_dynamic_shader_and_invalid_color_are_explicit_failures() {
    let base =
        "define material \"Test\" 20, 0.2,0.3,0.4, .67,.62,.19,0,0,0, .8,.8,.8, 0,0,0, 0,0,1,0";
    for (script, code) in [
        (
            base.replace("0.2,0.3,0.4", "2,0.3,0.4"),
            "SURFACE_PROPERTY_RANGE",
        ),
        (
            base.replace("0.2,0.3,0.4", "someParameter,0.3,0.4"),
            "SURFACE_NONLITERAL_PROPERTY",
        ),
        (
            base.replace("20, 0.2", "12, 0.2"),
            "SURFACE_BASIC_TYPE_UNSUPPORTED",
        ),
        (
            format!(
                "define texture \"Tex\", \"missing\", 1,1,0,0\n{}",
                base.strip_suffix(",0").unwrap().to_owned() + ",ind(texture,\"Tex\")"
            ),
            "SURFACE_TEXTURE_MISSING_OR_AMBIGUOUS",
        ),
    ] {
        let mut definition = object(SCRIPT).bundle.definition().clone();
        definition.scripts.insert("Script_1D".into(), script);
        let error = surface_catalog::parse(
            &definition,
            "authored.gsm".into(),
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64),
            std::path::Path::new("/nonexistent-authored-fixture"),
            &[],
        )
        .unwrap_err();
        assert!(error.contains(code), "{error}");
    }
    assert!(gsm::parse_xml("damaged", "<Symbol>").is_err());
}
#[test]
fn immutable_import_shared_batch_is_reversible_and_deduplicates_identity() {
    let c = candidate();
    let id = surface_catalog::admit(&c).unwrap();
    let mut editor = Editor::new(Project::default());
    let batch:NativeBatch=serde_json::from_value(serde_json::json!({"version":1,"edits":[{"operation":"import_surfaces","candidate_ids":[id,id]}]})).unwrap();
    let before = editor.project.surfaces.clone();
    let prepared = editor
        .prepare_batch_change(0, &batch.lower(&editor).unwrap())
        .unwrap();
    assert_eq!(editor.project.surfaces, before);
    editor.commit_change("material-test", &prepared).unwrap();
    assert_eq!(editor.project.surfaces.surfaces.len(), 14);
    editor.undo();
    assert_eq!(editor.project.surfaces, before);
    editor.redo();
    let bytes = JsonAdapter.export(&editor.project).unwrap();
    let reopened = JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened.surfaces, editor.project.surfaces);
}
#[test]
#[ignore = "Explicit private Surface Catalog, converter, desk admission cache and evidence folder"]
fn real_ac_surfaces_and_school_desk() {
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let source = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_SOURCE").unwrap());
    let converter = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_CONVERTER").unwrap());
    let output = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_OUTPUT").unwrap());
    let hash = gsm::source::file_hash(&converter, 512 * 1024 * 1024).unwrap();
    let mut p = surface_catalog::Inspect {
        action: Default::default(),
        path: source,
        converter,
        converter_sha256: hash,
        member: None,
        query: String::new(),
        offset: 0,
        limit: 40,
    };
    let before = gsm::source::activity();
    let browse = surface_catalog::inspect(&p, &AtomicBool::new(false)).unwrap();
    assert!(browse.total >= 851);
    std::fs::write(
        output.join("目录查询.json"),
        serde_json::to_vec_pretty(&browse.readback().unwrap()).unwrap(),
    )
    .unwrap();
    let mut library = SurfaceLibrary::default();
    let mut ids = Vec::new();
    for (member, color) in [
        ("Surface Catalog/Wood/Wood - Oak Dark.gsm", [97, 81, 71]),
        (
            "Surface Catalog/Metal/Metal - Low Carbon Steel.gsm",
            [130, 142, 147],
        ),
    ] {
        p.member = Some(member.into());
        let result = surface_catalog::inspect(&p, &AtomicBool::new(false)).unwrap();
        assert!(result.cache_reused);
        let selected = result.selected.as_ref().unwrap();
        assert_eq!(selected.color, color);
        ids.push(selected.add_to(&mut library).unwrap());
        std::fs::write(
            output.join(format!("{}.json", selected.name)),
            serde_json::to_vec_pretty(&result.readback().unwrap()).unwrap(),
        )
        .unwrap();
    }
    let after = gsm::source::activity();
    assert_eq!(
        after.extractions_started - before.extractions_started,
        if browse.cache_reused { 0 } else { 2 }
    );
    let cache = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_DESK_CACHE").unwrap());
    let cache: serde_json::Value = serde_json::from_slice(&std::fs::read(cache).unwrap()).unwrap();
    let entry = cache["catalogue"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "School Desk")
        .unwrap();
    let mut desk: Instance = serde_json::from_value(entry["instance"].clone()).unwrap();
    desk.material_bindings = BTreeMap::from([
        ("gs_top_mat".into(), ids[0]),
        ("gs_frame_mat".into(), ids[1]),
    ]);
    let eval = desk.evaluate().unwrap();
    assert!(eval.triangle_materials.contains(&Some(ids[0])));
    assert!(eval.triangle_materials.contains(&Some(ids[1])));
    assert_eq!(eval.triangles_m.len(), eval.triangle_materials.len());
    let counts =
        eval.triangle_materials
            .iter()
            .fold(BTreeMap::<String, usize>::new(), |mut m, id| {
                *m.entry(format!("{id:?}")).or_default() += 1;
                m
            });
    let mut project = Project::default();
    project.surfaces = library;
    project.add(
        0,
        SurfaceId::Concrete,
        Shape::GsmObject {
            spec: Box::new(desk),
        },
    );
    project.validate().unwrap();
    let bytes = JsonAdapter.export(&project).unwrap();
    std::fs::write(output.join("真实桌子分材质.openarchi.json"), &bytes).unwrap();
    let reopened = JsonAdapter.import(&bytes).unwrap();
    assert_eq!(reopened.elements, project.elements);
    assert_eq!(reopened.surfaces, project.surfaces);
    std::fs::write(output.join("真实桌子面归属.json"),serde_json::to_vec_pretty(&serde_json::json!({"counts":counts,"triangles":eval.triangles_m.len(),"warnings":eval.warnings,"source_activity_before":before,"source_activity_after":after,"independent_reopen":true,"ac_runtime_used":false})).unwrap()).unwrap();
}

#[test]
#[ignore = "Explicit local installed libraries and evidence output required"]
fn automatic_installed_resources_without_source_access() {
    use std::sync::atomic::AtomicBool;
    let before = gsm::source::activity();
    let no = AtomicBool::new(false);
    let (objects, errors) = gsm::catalog::restore_installed(&no).unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(objects.entries.len() >= 48);
    let mut request = surface_catalog::Inspect {
        action: surface_catalog::Action::InstalledAll,
        query: "Oak Dark".into(),
        ..Default::default()
    };
    let materials = surface_catalog::inspect(&request, &no).unwrap();
    assert!(materials.total > 0);
    request.member = Some(materials.members[0].clone());
    let selected = surface_catalog::inspect(&request, &no).unwrap();
    assert_eq!(selected.selected.unwrap().name, "Wood - Oak Dark");
    request.member = Some("invalid/absent.gsm".into());
    assert!(surface_catalog::inspect(&request, &no).is_err());
    let after = gsm::source::activity();
    assert_eq!(after.conversions_started, before.conversions_started);
    assert_eq!(after.extractions_started, before.extractions_started);
    let output = std::env::var_os("OPENARCHI_MATERIAL_OUTPUT").unwrap();
    std::fs::write(std::path::PathBuf::from(output).join("自动加载只读回归.json"),
        serde_json::to_vec_pretty(&serde_json::json!({"objects":objects.entries.len(),"material_libraries":materials.libraries.len(),"matched_materials":materials.total,"source_activity_unchanged":true})).unwrap()).unwrap();
}

#[test]
#[ignore = "Explicit user saved project and private output required"]
fn bed_canopy_actual_material_parts() {
    use std::{path::PathBuf, sync::atomic::AtomicBool};
    let path = PathBuf::from(std::env::var_os("OPENARCHI_BED_PROJECT").unwrap());
    let mut project = openarchi_core::storage::load(&path).unwrap();
    let element = project
        .elements
        .iter()
        .find(|e| e.name == "Bed Canopy 01")
        .unwrap()
        .clone();
    let Shape::GsmObject { spec } = &element.shape else {
        panic!()
    };
    let mut request = surface_catalog::Inspect {
        action: surface_catalog::Action::InstalledAll,
        query: "Oak Dark".into(),
        ..Default::default()
    };
    let listing = surface_catalog::inspect(&request, &AtomicBool::new(false)).unwrap();
    request.member = Some(listing.members[0].clone());
    let wood = surface_catalog::inspect(&request, &AtomicBool::new(false))
        .unwrap()
        .selected
        .unwrap()
        .add_to(&mut project.surfaces)
        .unwrap();
    let mut results = Vec::new();
    for (name, id) in [
        ("lmat", wood),
        ("mmat", SurfaceId::WhitePlaster),
        ("pillow_mat", SurfaceId::Fabric),
        ("cmat", SurfaceId::Fabric),
    ] {
        let mut instance = (**spec).clone();
        instance.material_bindings.insert(name.into(), id);
        let result = instance.evaluate();
        results.push(serde_json::json!({"parameter":name,"surface":id,"evaluated":result.is_ok(),"faces":result.as_ref().ok().map(|r|r.triangle_materials.iter().filter(|m|**m==Some(id)).count()),"error":result.as_ref().err()}));
    }
    let mut bed = element;
    let Shape::GsmObject { spec } = &mut bed.shape else {
        panic!()
    };
    spec.material_bindings = std::collections::BTreeMap::from([
        ("lmat".into(), wood),
        ("mmat".into(), SurfaceId::WhitePlaster),
        ("cmat".into(), SurfaceId::Fabric),
    ]);
    let evaluated = spec.evaluate();
    let folder = PathBuf::from(std::env::var_os("OPENARCHI_MATERIAL_OUTPUT").unwrap());
    std::fs::write(folder.join("Bed-Canopy-01实际材质支持.json"),serde_json::to_vec_pretty(&serde_json::json!({"parts":results,"combined_evaluated":evaluated.is_ok(),"combined_error":evaluated.as_ref().err(),"warnings":evaluated.as_ref().ok().map(|v|&v.warnings)})).unwrap()).unwrap();
    let evaluated = evaluated.unwrap();
    assert!(
        results.iter().all(|v| if v["parameter"] == "pillow_mat" {
            v["evaluated"] == false
                && v["error"]
                    .as_str()
                    .is_some_and(|s| s.contains("PARAMETER_RULE"))
        } else {
            v["evaluated"] == true && v["faces"].as_u64().unwrap() > 0
        }),
        "{results:?}"
    );
    assert!(
        evaluated
            .triangle_materials
            .iter()
            .any(|m| *m == Some(wood))
    );
    project.elements = vec![bed];
    std::fs::write(
        folder.join("床分部位材质.openarchi.json"),
        JsonAdapter.export(&project).unwrap(),
    )
    .unwrap();
}
