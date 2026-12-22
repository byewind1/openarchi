//! Shared helpers for the `openarchi-core` integration tests.
//!
//! Tests run with `CARGO_MANIFEST_DIR` pointing at `crates/openarchi-core`, so
//! `repo_root()` walks up to the workspace root (the directory that holds both
//! `Cargo.toml` and `scripts/`). `legacy_villa_98()` mirrors the root crate's
//! helper but references `openarchi_core`.
use std::path::PathBuf;

/// Location of the repository root, independent of which crate the test lives in.
pub fn repo_root() -> PathBuf {
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    loop {
        if dir.join("Cargo.toml").is_file() && dir.join("scripts").is_dir() {
            return dir;
        }
        if !dir.pop() {
            panic!(
                "could not locate repository root above {}",
                env!("CARGO_MANIFEST_DIR")
            );
        }
    }
}

/// Explicit historical scene for fixed geometry and format-marker contracts.
/// This never supplies the application's current default startup model.
pub fn legacy_villa_98() -> openarchi_core::model::Project {
    use openarchi_core::model::ModelAdapter;
    openarchi_core::storage::JsonAdapter
        .import(include_bytes!(
            "../../../../assets/examples/archive/nanting-villa-zones-20261108.openarchi.json"
        ))
        .expect("reviewed archived public scene must remain valid")
}
