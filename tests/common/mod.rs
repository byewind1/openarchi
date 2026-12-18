//! Explicit historical scene for fixed geometry and format-marker contracts.
//! This never supplies the application's current default startup model.
pub fn legacy_villa_98() -> atelier_bim::model::Project {
    use atelier_bim::model::ModelAdapter;
    atelier_bim::storage::JsonAdapter
        .import(include_bytes!(
            "../../assets/examples/archive/nanting-villa-zones-20261108.openarchi.json"
        ))
        .expect("reviewed archived public scene must remain valid")
}
