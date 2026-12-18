//! Explicit local acceptance runner; private projects are supplied only as arguments.
use atelier_bim::{
    cad_reference as cad,
    command::ModelCommand,
    drawings,
    editor::Editor,
    model::{Point, Project, Shape},
    storage,
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};
fn independent_line(bytes: &[u8]) -> Result<([f64; 2], [f64; 2]), String> {
    // Coordinates and group codes are ASCII; legacy labels are irrelevant to this independent numeric check.
    let text = String::from_utf8_lossy(bytes);
    let mut it = text.lines();
    let mut section = "";
    let mut kind = "";
    let mut fields = std::collections::BTreeMap::new();
    let extract = |kind: &str, fields: &std::collections::BTreeMap<u16, f64>| {
        if kind != "LINE"
            || fields.get(&60).copied().unwrap_or(0.) != 0.
            || fields.get(&67).copied().unwrap_or(0.) != 0.
            || fields.get(&210).copied().unwrap_or(0.) != 0.
            || fields.get(&220).copied().unwrap_or(0.) != 0.
            || fields.get(&230).copied().unwrap_or(1.) != 1.
        {
            return None;
        }
        let a = [*fields.get(&10)?, *fields.get(&20)?];
        let b = [*fields.get(&11)?, *fields.get(&21)?];
        (a.iter().chain(&b).all(|v| v.is_finite()) && (a[0] - b[0]).hypot(a[1] - b[1]) > 0.01)
            .then_some((a, b))
    };
    while let Some(code) = it.next() {
        let Some(value) = it.next() else { break };
        let code = code.trim().parse::<u16>().map_err(|e| e.to_string())?;
        let value = value.trim();
        if code == 0 {
            if section == "ENTITIES"
                && let Some(line) = extract(kind, &fields)
            {
                return Ok(line);
            }
            fields.clear();
            kind = value;
            if value == "SECTION" {
                section = "?";
            } else if value == "ENDSEC" {
                section = "";
            }
        } else if section == "?" && code == 2 {
            section = value;
        } else if section == "ENTITIES"
            && let Ok(v) = value.parse::<f64>()
        {
            fields.insert(code, v);
        }
    }
    Err("No independent planar LINE found".into())
}
fn protected_elements(project: &Project, before: &Project) {
    for element in &before.elements {
        assert_eq!(
            project.elements.iter().find(|e| e.id == element.id),
            Some(element)
        );
    }
    assert_eq!(project.stories, before.stories);
    assert_eq!(project.rules, before.rules);
    assert_eq!(project.design_process, before.design_process);
    assert_eq!(project.program, before.program);
    assert_eq!(project.evidence, before.evidence);
    assert_eq!(project.job_archive, before.job_archive);
    for source in &before.drawings.pages {
        let copied = project
            .drawings
            .pages
            .iter()
            .find(|p| p.id == source.id)
            .unwrap();
        assert_eq!(copied.sha256, source.sha256);
        assert_eq!(
            drawings::verified_bytes(copied).unwrap(),
            drawings::verified_bytes(source).unwrap()
        );
    }
}
fn verify_reopen(path: &Path, expected: &Path) -> Result<(), String> {
    let project = storage::load(path)?;
    let rows: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(expected).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    for row in rows {
        let id = row["underlay"].as_u64().unwrap();
        let u = project
            .drawings
            .cad_underlays
            .iter()
            .find(|u| u.id == id)
            .unwrap();
        assert!(u.show_plan && u.show_3d && u.locked);
        assert_eq!(u.transform.angle, 17.);
        assert_eq!(u.transform.elevation, 2.4);
        let point = Point::new(
            row["point"][0].as_f64().unwrap(),
            row["point"][1].as_f64().unwrap(),
        );
        assert_eq!(cad::snap(&project.drawings, None, point, 1e-5), Some(point));
        let s = project
            .drawings
            .cad_sources
            .iter()
            .find(|s| s.id == u.source)
            .unwrap();
        assert_eq!(s.original.sha256, row["original_sha256"].as_str().unwrap());
        assert!(s.data.is_some());
    }
    Ok(())
}
fn peak_memory() -> serde_json::Value {
    #[cfg(unix)]
    {
        let mut own: libc::rusage = unsafe { std::mem::zeroed() };
        let mut child: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe {
            libc::getrusage(libc::RUSAGE_SELF, &mut own);
            libc::getrusage(libc::RUSAGE_CHILDREN, &mut child);
        }
        let multiplier = if cfg!(target_os = "macos") { 1 } else { 1024 };
        return json!({"headless_process_peak_bytes":own.ru_maxrss*multiplier,"child_processes_peak_bytes":child.ru_maxrss*multiplier,"scope":"headless conversion/parse/cache/model/persistence; not native UI/GPU memory"});
    }
    #[cfg(not(unix))]
    {
        serde_json::Value::Null
    }
}
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|v| v == "--reopen") {
        return verify_reopen(Path::new(&args[2]), Path::new(&args[3]));
    }
    if args.len() != 6 {
        return Err("usage: cad_reference_acceptance PROJECT DWG_A DWG_B DWG2DXF OUTPUT".into());
    }
    let input = Path::new(&args[1]);
    let converter = Path::new(&args[4]);
    let out = Path::new(&args[5]);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let before = storage::load(input)?;
    let before_hash = drawings::digest(&std::fs::read(input).map_err(|e| e.to_string())?);
    let mut editor = Editor::from_stored_document(input)?;
    // Match the normal baseline command; never weaken the candidate edit guard.
    let previous_option = editor.project.plan_options.active_design_option;
    let baseline = atelier_bim::design_process::service::prepare_activate(&editor, None)?;
    editor
        .commit_change(&storage::new_document_identity(), &baseline)
        .map_err(|e| e.message)?;
    let cache = out.join(format!(
        "全新转换缓存-{}",
        &storage::new_document_identity()[..12]
    ));
    let mut records = vec![];
    let mut expected = vec![];
    for (i, arg) in args[2..4].iter().enumerate() {
        let path = PathBuf::from(arg);
        let raw_hash = drawings::digest(&cad::read(&path)?);
        let start = Instant::now();
        let source = cad::prepare(&path, Some(converter), &cache)?;
        let cold_ms = start.elapsed().as_secs_f64() * 1000.;
        let dxf = source.dxf.bytes()?;
        let (a, b) = independent_line(&dxf)?;
        // A controlled study unit assumption, never a surveyed-unit approval.
        let t = cad::Transform {
            anchor: a,
            metres_per_unit: 0.001,
            xy: Point::new(i as f64 * 20. + 2., 3.),
            angle: 17.,
            elevation: 2.4,
        };
        let (sin, cos) = 17_f64.to_radians().sin_cos();
        let known = Point::new(
            t.xy.x + ((b[0] - a[0]) * cos - (b[1] - a[1]) * sin) * 0.001,
            t.xy.y + ((b[0] - a[0]) * sin + (b[1] - a[1]) * cos) * 0.001,
        );
        let p = t.world(a);
        let q = t.world(b);
        assert_eq!(p, t.xy);
        assert!(known.distance(q) < 1e-8);
        let length = (b[0] - a[0]).hypot(b[1] - a[1]) * 0.001;
        assert!((p.distance(q) - length).abs() < 1e-8);
        let data = source.data.as_ref().unwrap();
        let thumb_start = Instant::now();
        let thumb = cad::thumbnail(data, 620, 180);
        let thumbnail_ms = thumb_start.elapsed().as_secs_f64() * 1000.;
        thumb
            .save(out.join(format!("底图{}-预览.png", i + 1)))
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let cached = cad::prepare(&path, Some(converter), &cache)?;
        let cached_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_eq!(data.primitives, cached.data.as_ref().unwrap().primitives);
        let (mut doc, worksheet, underlay) = cad::attach(
            &editor.project.drawings,
            source.clone(),
            None,
            t.clone(),
            true,
        )?;
        let u = doc
            .cad_underlays
            .iter_mut()
            .find(|u| u.id == underlay)
            .unwrap();
        u.show_plan = true;
        u.show_3d = true;
        editor.apply(ModelCommand::SetDrawings {
            document: doc.clone(),
        })?;
        editor.undo();
        assert!(
            !editor
                .project
                .drawings
                .cad_underlays
                .iter()
                .any(|u| u.id == underlay)
        );
        editor.redo();
        assert_eq!(editor.project.drawings, doc);
        assert_eq!(
            cad::snap(&editor.project.drawings, Some(worksheet), p, 1e-5),
            Some(p)
        );
        assert_eq!(cad::snap(&editor.project.drawings, None, q, 1e-5), Some(q));
        editor.switch_worksheet(None);
        let zone = editor.zone_candidate(vec![
            p,
            Point::new(p.x + 5. * cos, p.y + 5. * sin),
            Point::new(p.x + 5. * cos - 4. * sin, p.y + 5. * sin + 4. * cos),
            Point::new(p.x - 4. * sin, p.y + 4. * cos),
        ]);
        let zone_id = editor.place_zone(zone)?;
        if let Shape::Zone { spec } = &editor
            .project
            .elements
            .iter()
            .find(|e| e.id == zone_id)
            .unwrap()
            .shape
        {
            assert!((spec.area() - 20.).abs() < 1e-8)
        } else {
            panic!("expected Zone")
        }
        editor.undo();
        assert!(!editor.project.elements.iter().any(|e| e.id == zone_id));
        editor.redo();
        assert!(editor.project.elements.iter().any(|e| e.id == zone_id));
        protected_elements(&editor.project, &before);
        records.push(json!({"source":path,"original_sha256":raw_hash,"cold_prepare_ms":cold_ms,"cached_prepare_ms":cached_ms,"parse_ms":source.report.parse_ms,"thumbnail_ms":thumbnail_ms,"entities":data.primitives.len(),"points":data.primitives.iter().map(|p|p.points.len()).sum::<usize>(),"declared_units":source.report.units,"unit_interpretation":"0.001m per native unit: controlled preview assumption, not surveyed approval","known_length_model":length,"independent_points":[p,q],"omissions":source.report.omitted,"warnings":source.report.warnings,"zone":zone_id,"zone_area":20.}));
        expected.push(json!({"underlay":underlay,"point":[p.x,p.y],"original_sha256":raw_hash}));
        assert_eq!(drawings::digest(&cad::read(&path)?), raw_hash);
    }
    let project_path = out.join("南庭之家-底图与Zone自动验收.json");
    let expected_path = out.join("独立重开预期.json");
    std::fs::write(
        &expected_path,
        serde_json::to_vec_pretty(&expected).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    storage::save_document(&editor.project, &project_path, editor.project_identity())?;
    let start = Instant::now();
    let status = std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("--reopen")
        .arg(&project_path)
        .arg(&expected_path)
        .status()
        .map_err(|e| e.to_string())?;
    assert!(status.success());
    let reopen_ms = start.elapsed().as_secs_f64() * 1000.;
    let reopened = storage::load(&project_path)?;
    protected_elements(&reopened, &before);
    assert_eq!(
        drawings::digest(&std::fs::read(input).map_err(|e| e.to_string())?),
        before_hash
    );
    let result = json!({"status":"passed","input":input,"input_sha256":before_hash,"original_elements":before.elements.len(),"output_elements":reopened.elements.len(),"original_elements_protected":true,"input_active_option":previous_option,"study_context":"baseline/common model, through the normal activate command","output":project_path,"fresh_os_process_reopen_ms":reopen_ms,"records":records,"native_ui":"not covered by this headless runner","memory":peak_memory()});
    std::fs::write(
        out.join("自动验收结果.json"),
        serde_json::to_vec_pretty(&result).unwrap(),
    )
    .map_err(|e| e.to_string())?;
    println!("{}", serde_json::to_string_pretty(&result).unwrap());
    Ok(())
}
