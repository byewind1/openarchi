//! Captures the existing f64 model's error budget before K1 migration.
use atelier_bim::{
    editor::Editor,
    model::{Point, Project, SlabContour},
    slab_geometry,
};
fn main() {
    let width = 8.013_f64;
    let depth = 6.019_f64;
    let mut rows = Vec::new();
    for origin in [0., 1000., -1000., 99900., -99900.] {
        let point = |x: f64, y: f64| Point::new((origin + x) as f64, (origin + y) as f64);
        let contour = SlabContour {
            points: vec![
                point(0., 0.),
                point(width, 0.),
                point(width, depth),
                point(0., depth),
            ],
            holes: vec![SlabContour {
                points: vec![
                    point(0.5, 0.5),
                    point(1.513, 0.5),
                    point(1.513, 1.519),
                    point(0.5, 1.519),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let editor = Editor::new(Project::default());
        let result = editor.slab_creation_candidate(contour);
        let length = (point(width, 0.).x as f64) - (point(0., 0.).x as f64);
        let expected_area = width * depth - 1.013 * 1.019;
        let (area, diagnostic) = match result {
            Ok(e) => (Some(slab_geometry::actual_area(&e) as f64), None),
            Err(e) => (None, Some(e)),
        };
        rows.push(serde_json::json!({"origin_m":origin,"expected_length_m":width,"stored_length_m":length,"length_error_m":(length-width).abs(),"k1_length_target_pass":(length-width).abs()<=0.0001,"analytic_area_m2":expected_area,"derived_area_m2":area,"area_error_m2":area.map(|a|(a-expected_area).abs()),"diagnostic":diagnostic}));
    }
    println!("{}",serde_json::to_string_pretty(&serde_json::json!({"phase":"pre-K1 f64 baseline; failures remain required work","coordinate_unit":"metre","rows":rows})).unwrap());
}
