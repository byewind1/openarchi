//! Headless measurement of the same parser/cache and endpoint query used by the UI.
use atelier_bim::{
    cad_reference as cad,
    drawings::{DrawingDocument, Worksheet},
    model::Point,
};
use std::{path::Path, sync::Arc, time::Instant};
fn main() {
    let args: Vec<_> = std::env::args().collect();
    let path = Path::new(&args[1]);
    let bytes = cad::read(path).unwrap();
    let start = Instant::now();
    let data = atelier_bim::dxf::reference::parse(&bytes).unwrap();
    let parse_ms = start.elapsed().as_secs_f64() * 1000.;
    let primitives = data.primitives.len();
    let points: usize = data.primitives.iter().map(|p| p.points.len()).sum();
    let report = data.report.clone();
    let start = Instant::now();
    let serialized = serde_json::to_vec(&data).unwrap();
    let cache_bytes = serialized.len();
    let serialize_ms = start.elapsed().as_secs_f64() * 1000.;
    let start = Instant::now();
    let mut reload: cad::Data = serde_json::from_slice(&serialized).unwrap();
    reload.rebuild_index();
    let reload_ms = start.elapsed().as_secs_f64() * 1000.;
    let transform = cad::Transform::default();
    let mut doc = DrawingDocument::default();
    doc.worksheets.push(Worksheet {
        id: 1,
        name: "Probe".into(),
    });
    let blob = cad::Blob {
        path: path.into(),
        sha256: atelier_bim::drawings::digest(&bytes),
    };
    doc.cad_sources.push(cad::Source {
        id: 2,
        name: "Probe".into(),
        original: blob.clone(),
        dxf: blob.clone(),
        parsed: blob,
        linked_path: path.into(),
        report: report.clone(),
        layer_mapping: Default::default(),
        data: Some(Arc::new(reload)),
        load_error: None,
    });
    doc.cad_underlays.push(cad::Underlay {
        frame: None,
        id: 3,
        worksheet: 1,
        source: 2,
        transform,
        visible: true,
        show_3d: true,
        show_plan: true,
        locked: true,
        fade: 60,
        xray: false,
        hidden_layers: Default::default(),
        partial_accepted: true,
    });
    let start = Instant::now();
    let q = report
        .bounds
        .map_or(Point::default(), |b| Point::new(b[0], b[1]));
    for _ in 0..1000 {
        std::hint::black_box(cad::snap(&doc, Some(1), q, 1.));
    }
    let snap_us = start.elapsed().as_secs_f64() * 1000.;
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"path":path,"dxf_bytes":bytes.len(),"parse_ms":parse_ms,"primitives":primitives,"points":points,"cache_bytes":cache_bytes,"serialize_ms":serialize_ms,"cache_reload_ms":reload_ms,"snap_query_us":snap_us,"report":report})).unwrap());
}
