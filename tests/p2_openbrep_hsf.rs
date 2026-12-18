//! P2 acceptance: native OpenBrep HSF folder reader plus the three GDL kernel
//! capabilities it needs (`TUBE_`, `DEFINE MATERIAL` / named `MATERIAL`,
//! `PROJECT2` top-view projection).
//!
//! Case 1 is fully CI-safe: it writes a synthetic HSF object with UTF-8 BOMs
//! into a temporary directory and never touches external folders.
//! Case 2 reads a real OpenBrep sample read-only from `OPENARCHI_HSF_SAMPLE_DIR`
//! and gracefully skips when the variable is unset or the folder is absent.

use atelier_bim::gsm::catalog::{HsfInspect, inspect_hsf};
use atelier_bim::gsm::instance::CustomMaterial;
use atelier_bim::gsm::source::{
    discover_hsf_objects, evaluate_hsf_object, load_hsf_library, load_hsf_object, strip_bom,
};
use atelier_bim::gsm::{Definition, Evaluation};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn acceptance_dir() -> PathBuf {
    let dir = manifest_dir().join("target/p2-hsf-acceptance");
    std::fs::create_dir_all(&dir).expect("create acceptance dir");
    dir
}

fn sample_dir() -> Option<PathBuf> {
    std::env::var_os("OPENARCHI_HSF_SAMPLE_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn temp_object(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("oa-hsf-{}-{nanos}-{name}", std::process::id()));
    std::fs::create_dir_all(dir.join("scripts")).expect("create synthetic HSF");
    dir
}

fn write_bom(path: &Path, text: &str) {
    let mut content = String::from("\u{feff}");
    content.push_str(text);
    std::fs::write(path, content).expect("write synthetic file");
}

fn synthetic_object() -> PathBuf {
    let dir = temp_object("spiral");
    write_bom(
        &dir.join("paramlist.xml"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<ParamSection>
  <ParamSectHeader><AutoHotspots>false</AutoHotspots></ParamSectHeader>
  <Parameters SectVersion="27" SectionFlags="0" SubIdent="0">
    <Length Name="A"><Description><![CDATA["Overall width"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="B"><Description><![CDATA["Overall depth"]]></Description><Fix/><Value>2.0</Value></Length>
    <Length Name="diameter"><Description><![CDATA["Stair diameter"]]></Description><Value>2.0</Value></Length>
    <Length Name="height"><Description><![CDATA["Total height"]]></Description><Value>3.0</Value></Length>
    <Integer Name="num_steps"><Description><![CDATA["Wedge tread count"]]></Description><Value>6</Value></Integer>
    <Angle Name="total_rotation"><Description><![CDATA["Wrap angle"]]></Description><Value>360</Value></Angle>
    <RealNum Name="ratio"><Description><![CDATA["Scale ratio"]]></Description><Value>1.0</Value></RealNum>
    <Boolean Name="show_top"><Description><![CDATA["Show top tread"]]></Description><Value>1</Value></Boolean>
    <String Name="label"><Description><![CDATA["Display label"]]></Description><Value>"测试梯"</Value></String>
    <Material Name="mat_override"><Description><![CDATA["Explicit override material"]]></Description><Value>0</Value></Material>
  </Parameters>
</ParamSection>"#,
    );
    write_bom(
        &dir.join("scripts/1d.gdl"),
        "A = diameter\nB = diameter\nradius_pole = 0.10\nIF num_steps < 2 THEN num_steps = 2\nIF diameter < 0.6 THEN diameter = 0.6\n",
    );
    write_bom(
        &dir.join("scripts/3d.gdl"),
        r#"DEFINE MATERIAL "synth_wood" 2, 0.52, 0.30, 0.12
DEFINE MATERIAL "synth_metal" 2, 0.28, 0.36, 0.42
ADD A / 2, B / 2, 0
MATERIAL "synth_metal"
CYLIND height, radius_pole
MATERIAL "synth_wood"
FOR i = 0 TO num_steps - 1
    ADDZ i * height / num_steps
    ROTZ i * total_rotation / num_steps
    BLOCK diameter * 0.5, 0.12, 0.03
    DEL 2
NEXT i
_path_pts = 4
_sec_pts = 8
FOR i = 0 TO 3
    PUT COS(i * 90) * diameter * 0.5, SIN(i * 90) * diameter * 0.5, height * i / 3
NEXT i
FOR k = 0 TO 7
    PUT COS(k * 45) * 0.02, SIN(k * 45) * 0.02
NEXT k
TUBE_ _path_pts, _sec_pts, 127, GET(_path_pts * 3 + _sec_pts * 2)
END"#,
    );
    write_bom(&dir.join("scripts/2d.gdl"), "PROJECT2 3, 270, 2\n");
    write_bom(
        &dir.join("scripts/vl.gdl"),
        "VALUES \"height\" RANGE [1.0, 8.0]\n",
    );
    dir
}

fn assert_finite(eval: &Evaluation) {
    for v in eval
        .triangles_m
        .iter()
        .flatten()
        .flatten()
        .chain(eval.plan_lines_m.iter().flatten().flatten())
        .chain(eval.hotspots_m.iter().flatten())
    {
        assert!(v.is_finite(), "non-finite geometry value {v}");
    }
}

fn bounds(eval: &Evaluation) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in eval.triangles_m.iter().flatten() {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

#[test]
fn case1_synthetic_hsf_bom_materials_tube_project2() {
    let dir = synthetic_object();
    let object = load_hsf_object(&dir).expect("native HSF object must load");
    assert_eq!(object.definition.version, 46);
    assert_eq!(object.definition.parameters.len(), 10);
    assert_eq!(object.path, dir.canonicalize().unwrap());
    assert!(!object.definition.main_guid.is_empty());
    assert!(
        !object.definition.scripts["Script_3D"].starts_with('\u{feff}'),
        "BOM must be stripped from scripts"
    );
    assert!(strip_bom("\u{feff}x") == "x");

    // Parameter types, defaults, descriptions and fixed flags survive.
    let by_name = |name: &str| {
        object
            .definition
            .parameters
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("missing parameter {name}"))
    };
    assert_eq!(by_name("diameter").kind, "Length");
    assert_eq!(by_name("diameter").value, Some(2.0));
    assert_eq!(by_name("num_steps").kind, "Integer");
    assert_eq!(by_name("num_steps").value, Some(6.0));
    assert_eq!(by_name("total_rotation").kind, "Angle");
    assert_eq!(by_name("show_top").kind, "Boolean");
    assert_eq!(by_name("ratio").kind, "RealNum");
    assert_eq!(by_name("label").kind, "String");
    assert_eq!(by_name("mat_override").kind, "Material");
    assert_eq!(by_name("diameter").description, "Stair diameter");
    assert!(by_name("A").fixed && by_name("B").fixed);
    assert!(by_name("diameter").raw_value == "2.0");

    let (loaded, eval) =
        evaluate_hsf_object(&dir, &BTreeMap::new()).expect("synthetic object must evaluate");
    assert_finite(&eval);

    // 3D body: central pole + treads + TUBE_ handrail.
    assert!(!eval.triangles_m.is_empty(), "3D body must be non-empty");
    let (lo, hi) = bounds(&eval);
    assert!(hi[2] - lo[2] > 2.0, "height must drive vertical extent");
    assert!(hi[0] - lo[0] > 1.0 && hi[1] - lo[1] > 1.0);

    // PROJECT2 produced a de-duplicated top-view plan.
    assert!(
        !eval.plan_lines_m.is_empty(),
        "PROJECT2 plan must be non-empty"
    );

    // DEFINE MATERIAL + MATERIAL "<name>" keep per-face colour provenance.
    assert_eq!(eval.custom_materials.len(), 2);
    let wood = eval
        .custom_materials
        .iter()
        .find(|m| m.name == "synth_wood")
        .expect("wood material");
    assert!((wood.color[0] - 0.52).abs() < 1e-9);
    let metal = eval
        .custom_materials
        .iter()
        .find(|m| m.name == "synth_metal")
        .expect("metal material");
    assert!((metal.color[2] - 0.42).abs() < 1e-9);
    let tagged = |m: &CustomMaterial| {
        eval.triangle_materials
            .iter()
            .any(|id| id.is_some_and(|id| id == m.surface))
    };
    assert!(tagged(wood), "wood faces must be tagged");
    assert!(tagged(metal), "metal faces must be tagged");
    assert!(
        eval.triangle_materials.iter().all(|m| m.is_none()
            || eval.custom_material(m.unwrap()).is_some()
            || m.unwrap().0 < 0x4000_0000),
        "every material id is either a project surface or a registered custom surface"
    );

    // Parameter override recomputes geometry deterministically.
    let mut overrides = BTreeMap::new();
    overrides.insert("height".to_string(), 5.0);
    let (_, taller) = evaluate_hsf_object(&dir, &overrides).expect("override must evaluate");
    let (lo2, hi2) = bounds(&taller);
    assert!(
        hi2[2] - lo2[2] > hi[2] - lo[2] + 1.0,
        "height override grows Z"
    );

    // Frozen definition serialises and reloads without drift.
    let json = serde_json::to_string(&loaded.definition).expect("serialize definition");
    let restored: Definition = serde_json::from_str(&json).expect("deserialize definition");
    assert_eq!(restored, loaded.definition);
    restored.validate().expect("restored definition validates");

    // Catalogue registration via the native path (no converter).
    let request = HsfInspect {
        path: dir.clone(),
        offset: 0,
        limit: 20,
        include_instance: false,
    };
    let catalogue =
        inspect_hsf(&request, &AtomicBool::new(false)).expect("HSF catalogue must build");
    assert_eq!(catalogue.entries.len(), 1);
    assert!(
        catalogue.entries[0].can_insert(),
        "synthetic object should be insertable: {:?}",
        catalogue.entries[0].error
    );
    let (library, objects) = load_hsf_library(&dir).expect("HSF library load");
    assert_eq!(library.len(), 1);
    assert_eq!(objects.len(), 1);

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn case2_real_openbrep_sample_read_only() {
    let Some(dir) = sample_dir() else {
        eprintln!("skip: OPENARCHI_HSF_SAMPLE_DIR is not set");
        return;
    };
    if !dir.is_dir() {
        eprintln!(
            "skip: OpenBrep sample folder not present at {}",
            dir.display()
        );
        return;
    }
    assert!(
        discover_hsf_objects(&dir).expect("discover").contains(&dir),
        "sample must be recognised as an HSF object"
    );
    let object = load_hsf_object(&dir).expect("real HSF object must load");
    assert_eq!(object.definition.name, "旋转楼梯");
    assert_eq!(
        object.definition.main_guid,
        "C8C58532-285A-40A5-BD96-9403D59728F0"
    );
    assert_eq!(object.definition.version, 46);
    assert_eq!(object.definition.parameters.len(), 16);
    for key in ["Script_1D", "Script_2D", "Script_3D", "Script_VL"] {
        assert!(object.definition.scripts.contains_key(key), "missing {key}");
    }
    assert!(object.definition.scripts["Script_3D"].contains("TUBE_"));
    assert!(object.definition.scripts["Script_3D"].contains("DEFINE MATERIAL"));
    assert!(object.definition.scripts["Script_2D"].contains("PROJECT2"));
    assert!(!object.definition.scripts["Script_3D"].starts_with('\u{feff}'));

    let overrides = BTreeMap::new();
    let (_, eval) = evaluate_hsf_object(&dir, &overrides).expect("sample must evaluate");
    assert_finite(&eval);
    assert!(!eval.triangles_m.is_empty(), "3D body must be non-empty");
    assert!(
        !eval.plan_lines_m.is_empty(),
        "PROJECT2 plan must be non-empty"
    );
    let (lo, hi) = bounds(&eval);
    let span = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
    assert!(
        (span[0] - 1.6).abs() < 0.4 && (span[1] - 1.6).abs() < 0.4,
        "plan footprint should be about one diameter: {span:?}"
    );
    assert!(
        span[2] > 2.9 && span[2] < 4.3,
        "height plus handrail should be ~3.8m: {span:?}"
    );
    assert!(eval.custom_materials.len() >= 2, "two named finishes");

    // Parameter override: a shorter stair and fewer treads.
    let mut shorter = BTreeMap::new();
    shorter.insert("height".to_string(), 2.0);
    let (_, low) = evaluate_hsf_object(&dir, &shorter).expect("height override");
    let (low_lo, low_hi) = bounds(&low);
    assert!(
        low_hi[2] - low_lo[2] < hi[2] - lo[2],
        "lower height must reduce Z extent"
    );

    let mut fewer = BTreeMap::new();
    fewer.insert("num_steps".to_string(), 8.0);
    let (_, coarse) = evaluate_hsf_object(&dir, &fewer).expect("num_steps override");
    assert!(
        coarse.triangles_m.len() < eval.triangles_m.len(),
        "fewer treads must reduce triangle count ({} vs {})",
        coarse.triangles_m.len(),
        eval.triangles_m.len()
    );

    // Read-only guarantee: the sample bytes are unchanged by loading.
    let before = snapshot_files(&dir);
    let _ = load_hsf_object(&dir).expect("second load");
    assert_eq!(before, snapshot_files(&dir), "sample must stay untouched");

    // Visual evidence.
    let out = acceptance_dir();
    render_axonometric_png(&out.join("spiral-stair-3d.png"), &eval).expect("write 3D PNG");
    render_plan_png(&out.join("spiral-stair-2d.png"), &eval).expect("write 2D PNG");
    eprintln!(
        "real sample: triangles={} plan_lines={} custom_materials={}",
        eval.triangles_m.len(),
        eval.plan_lines_m.len(),
        eval.custom_materials.len()
    );
}

fn snapshot_files(dir: &Path) -> Vec<(String, u64, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let mut out = Vec::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(&path).expect("read sample dir") {
            let entry = entry.expect("entry");
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let bytes = std::fs::read(&p).expect("read file");
                let digest = Sha256::digest(&bytes);
                let mut hash = [0u8; 32];
                hash.copy_from_slice(&digest);
                out.push((
                    p.strip_prefix(dir).unwrap().to_string_lossy().into_owned(),
                    bytes.len() as u64,
                    hash,
                ));
            }
        }
    }
    out.sort();
    out
}

// ---------------------------------------------------------------------------
// Minimal software renderer for acceptance images (no viewport dependency)
// ---------------------------------------------------------------------------

fn material_color(
    eval: &Evaluation,
    material: Option<atelier_bim::surfaces::SurfaceId>,
) -> [f64; 3] {
    material
        .and_then(|id| eval.custom_material(id))
        .map(|m| m.color)
        .unwrap_or([150.0 / 255.0, 160.0 / 255.0, 170.0 / 255.0])
}

fn render_axonometric_png(path: &Path, eval: &Evaluation) -> Result<(), String> {
    const SIZE: u32 = 900;
    let yaw: f64 = 35f64.to_radians();
    let pitch: f64 = 28f64.to_radians();
    let project = |p: [f64; 3]| -> [f64; 3] {
        let x1 = p[0] * yaw.cos() - p[1] * yaw.sin();
        let y1 = p[0] * yaw.sin() + p[1] * yaw.cos();
        let sy = p[2] * pitch.cos() - y1 * pitch.sin();
        [x1, sy, y1]
    };
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for tri in &eval.triangles_m {
        for p in tri {
            let q = project(*p);
            lo[0] = lo[0].min(q[0]);
            lo[1] = lo[1].min(q[1]);
            hi[0] = hi[0].max(q[0]);
            hi[1] = hi[1].max(q[1]);
        }
    }
    let margin = 40.0;
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
    let scale = (SIZE as f64 - margin * 2.0) / span;
    let pad_x = (SIZE as f64 - margin * 2.0 - (hi[0] - lo[0]) * scale) / 2.0;
    let pad_y = (SIZE as f64 - margin * 2.0 - (hi[1] - lo[1]) * scale) / 2.0;
    let to_px = |q: [f64; 3]| -> [f64; 3] {
        [
            margin + pad_x + (q[0] - lo[0]) * scale,
            margin + pad_y + (hi[1] - q[1]) * scale,
            q[2],
        ]
    };
    let mut image = image::RgbImage::from_pixel(SIZE, SIZE, image::Rgb([250, 250, 248]));
    let mut zbuf = vec![f64::INFINITY; (SIZE * SIZE) as usize];
    let light = normalize3([0.35, -0.5, 0.78]);
    for (index, tri) in eval.triangles_m.iter().enumerate() {
        let q = tri.map(project);
        let p = q.map(to_px);
        let world = tri.map(|v| [v[0], v[1], v[2]]);
        let normal = normalize3(cross3(sub3(world[1], world[0]), sub3(world[2], world[0])));
        let shade = 0.45 + 0.55 * dot3(normal, light).abs();
        let base = material_color(eval, eval.triangle_materials.get(index).copied().flatten());
        let rgb = [
            (base[0] * shade * 255.0).clamp(0.0, 255.0) as u8,
            (base[1] * shade * 255.0).clamp(0.0, 255.0) as u8,
            (base[2] * shade * 255.0).clamp(0.0, 255.0) as u8,
        ];
        raster_triangle(
            &mut image,
            &mut zbuf,
            [p[0][0], p[0][1]],
            [p[1][0], p[1][1]],
            [p[2][0], p[2][1]],
            [p[0][2], p[1][2], p[2][2]],
            rgb,
        );
    }
    image.save(path).map_err(|e| e.to_string())
}

#[allow(clippy::too_many_arguments)]
fn raster_triangle(
    image: &mut image::RgbImage,
    zbuf: &mut [f64],
    a: [f64; 2],
    b: [f64; 2],
    c: [f64; 2],
    depth: [f64; 3],
    color: [u8; 3],
) {
    let width = image.width() as i64;
    let height = image.height() as i64;
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area.abs() < 1e-12 {
        return;
    }
    let min_x = a[0].min(b[0]).min(c[0]).floor().max(0.0) as i64;
    let max_x = a[0].max(b[0]).max(c[0]).ceil().min(width as f64 - 1.0) as i64;
    let min_y = a[1].min(b[1]).min(c[1]).floor().max(0.0) as i64;
    let max_y = a[1].max(b[1]).max(c[1]).ceil().min(height as f64 - 1.0) as i64;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let p = [x as f64 + 0.5, y as f64 + 0.5];
            let w0 = ((b[0] - p[0]) * (c[1] - p[1]) - (b[1] - p[1]) * (c[0] - p[0])) / area;
            let w1 = ((c[0] - p[0]) * (a[1] - p[1]) - (c[1] - p[1]) * (a[0] - p[0])) / area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-6 || w1 < -1e-6 || w2 < -1e-6 {
                continue;
            }
            let z = w0 * depth[0] + w1 * depth[1] + w2 * depth[2];
            let index = (y * width + x) as usize;
            if z < zbuf[index] {
                zbuf[index] = z;
                image.put_pixel(x as u32, y as u32, image::Rgb(color));
            }
        }
    }
}

fn render_plan_png(path: &Path, eval: &Evaluation) -> Result<(), String> {
    const SIZE: u32 = 900;
    if eval.plan_lines_m.is_empty() {
        return Err("no plan lines".into());
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for line in &eval.plan_lines_m {
        for p in line {
            lo[0] = lo[0].min(p[0]);
            lo[1] = lo[1].min(p[1]);
            hi[0] = hi[0].max(p[0]);
            hi[1] = hi[1].max(p[1]);
        }
    }
    let margin = 40.0;
    let span = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-6);
    let scale = (SIZE as f64 - margin * 2.0) / span;
    let pad_x = (SIZE as f64 - margin * 2.0 - (hi[0] - lo[0]) * scale) / 2.0;
    let pad_y = (SIZE as f64 - margin * 2.0 - (hi[1] - lo[1]) * scale) / 2.0;
    let to_px = |p: [f64; 2]| -> [i64; 2] {
        [
            (margin + pad_x + (p[0] - lo[0]) * scale) as i64,
            (margin + pad_y + (hi[1] - p[1]) * scale) as i64,
        ]
    };
    let mut image = image::RgbImage::from_pixel(SIZE, SIZE, image::Rgb([255, 255, 255]));
    for line in &eval.plan_lines_m {
        let a = to_px(line[0]);
        let b = to_px(line[1]);
        draw_line(&mut image, a, b, [30, 40, 55]);
    }
    image.save(path).map_err(|e| e.to_string())
}

fn draw_line(image: &mut image::RgbImage, a: [i64; 2], b: [i64; 2], color: [u8; 3]) {
    let (w, h) = (image.width() as i64, image.height() as i64);
    let steps = (b[0] - a[0]).abs().max((b[1] - a[1]).abs()).max(1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let x = (a[0] as f64 + (b[0] - a[0]) as f64 * t).round() as i64;
        let y = (a[1] as f64 + (b[1] - a[1]) as f64 * t).round() as i64;
        for dx in -1..=1 {
            for dy in -1..=1 {
                let (px, py) = (x + dx, y + dy);
                if px >= 0 && py >= 0 && px < w && py < h {
                    image.put_pixel(px as u32, py as u32, image::Rgb(color));
                }
            }
        }
    }
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let len = dot3(a, a).sqrt().max(1e-12);
    [a[0] / len, a[1] / len, a[2] / len]
}
