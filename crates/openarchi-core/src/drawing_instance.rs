//! Document-tool Placed Drawing instances referencing SavedView, Viewpoint or RasterPage
//! sources placed onto a ModelStory, Worksheet or Layout destination, with real source_hash
//! staleness tracking and explicit refresh.
use crate::model::Project;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const MAX_PLACED_DRAWINGS: usize = 256;
const WORLD_LIMIT_M: f64 = 100_000.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawingViewpointKind {
    Section,
    Elevation,
    InteriorElevation,
    Detail,
    Document3d,
    Camera,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawingSource {
    SavedView {
        view_id: u64,
    },
    Viewpoint {
        viewpoint_kind: DrawingViewpointKind,
        id: u64,
    },
    RasterPage {
        page_id: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawingDestination {
    ModelStory { story: u32 },
    Worksheet { worksheet_id: u64 },
    Layout { layout_id: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DrawingUpdateMode {
    #[default]
    Automatic,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacedDrawingSpec {
    pub source: DrawingSource,
    pub destination: DrawingDestination,
    /// Placement origin [x, y] in metres (model/worksheet) or millimetres (layout sheet).
    pub position: [f64; 2],
    pub angle_degrees: f64,
    /// Scale denominator, e.g. 100.0 for 1:100.
    pub scale: f64,
    /// Optional crop frame [min_x, min_y, max_x, max_y].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    #[serde(default)]
    pub update_mode: DrawingUpdateMode,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacedDrawing {
    pub id: u64,
    pub name: String,
    pub spec: PlacedDrawingSpec,
    /// Hash captured when the drawing was placed or last explicitly refreshed.
    pub captured_source_hash: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum DrawingEdit {
    Create {
        name: String,
        spec: PlacedDrawingSpec,
    },
    Update {
        id: u64,
        expected_name: String,
        name: String,
        spec: PlacedDrawingSpec,
    },
    Refresh {
        id: u64,
        expected_name: String,
    },
    Remove {
        id: u64,
        expected_name: String,
    },
}

fn validate_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 120 || trimmed.chars().any(char::is_control) {
        return Err("Drawing name must be 1..120 non-control characters".into());
    }
    Ok(trimmed.to_owned())
}

fn hash_value(val: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(val).unwrap_or_default();
    format!("{:x}", Sha256::digest(&bytes))
}

/// Resolve the live source hash for a DrawingSource, returning Err if the referenced source
/// no longer exists or is invalid.
pub fn compute_source_hash(project: &Project, source: &DrawingSource) -> Result<String, String> {
    match source {
        DrawingSource::SavedView { view_id } => {
            let view = project
                .drawings
                .publication
                .views
                .iter()
                .find(|v| v.id == *view_id)
                .ok_or("Drawing source SavedView not found")?;
            Ok(hash_value(&(
                "saved_view",
                view.id,
                &view.name,
                project.elements.len(),
            )))
        }
        DrawingSource::Viewpoint { viewpoint_kind, id } => {
            let vp = &project.drawings.viewpoints;
            match viewpoint_kind {
                DrawingViewpointKind::Section => {
                    let s = vp
                        .sections
                        .iter()
                        .find(|s| s.id == *id)
                        .ok_or("Drawing source Section not found")?;
                    Ok(crate::viewpoint_projections::derive_section(project, s)?.source_hash)
                }
                DrawingViewpointKind::Elevation => {
                    let e = vp
                        .elevations
                        .iter()
                        .find(|e| e.id == *id)
                        .ok_or("Drawing source Elevation not found")?;
                    Ok(crate::viewpoint_projections::derive_elevation(project, e)?.source_hash)
                }
                DrawingViewpointKind::InteriorElevation => {
                    let g = vp
                        .interior_elevations
                        .iter()
                        .find(|g| g.id == *id)
                        .ok_or("Drawing source Interior Elevation group not found")?;
                    let mut hashes = Vec::with_capacity(g.markers.len());
                    for m in &g.markers {
                        hashes.push(
                            crate::viewpoint_projections::derive_interior_elevation_marker(
                                project, m,
                            )?
                            .source_hash,
                        );
                    }
                    Ok(hash_value(&("ie_group", g.id, hashes)))
                }
                DrawingViewpointKind::Detail => {
                    let d = vp
                        .details
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("Drawing source Detail not found")?;
                    Ok(crate::viewpoint_projections::derive_detail(project, d)?.source_hash)
                }
                DrawingViewpointKind::Document3d => {
                    let d3 = vp
                        .documents_3d
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("Drawing source 3D Document not found")?;
                    Ok(crate::viewpoint_projections::derive_document_3d(project, d3)?.source_hash)
                }
                DrawingViewpointKind::Camera => {
                    let c = vp
                        .cameras
                        .iter()
                        .find(|c| c.id == *id)
                        .ok_or("Drawing source Camera not found")?;
                    Ok(hash_value(&("camera", c.id, &c.spec)))
                }
            }
        }
        DrawingSource::RasterPage { page_id } => {
            let page = project
                .drawings
                .pages
                .iter()
                .find(|p| p.id == *page_id)
                .ok_or("Drawing source RasterPage not found")?;
            Ok(hash_value(&(
                "raster_page",
                page.id,
                &page.sha256,
                page.pixels,
            )))
        }
    }
}

fn validate_destination(project: &Project, dest: &DrawingDestination) -> Result<(), String> {
    match dest {
        DrawingDestination::ModelStory { story } => {
            if !project.stories.iter().any(|s| s.id == *story) {
                return Err("Drawing destination ModelStory does not exist".into());
            }
        }
        DrawingDestination::Worksheet { worksheet_id } => {
            if !project
                .drawings
                .worksheets
                .iter()
                .any(|w| w.id == *worksheet_id)
            {
                return Err("Drawing destination Worksheet does not exist".into());
            }
        }
        DrawingDestination::Layout { layout_id } => {
            if !project
                .drawings
                .publication
                .layouts
                .iter()
                .any(|l| l.id == *layout_id)
            {
                return Err("Drawing destination Layout does not exist".into());
            }
        }
    }
    Ok(())
}

impl PlacedDrawingSpec {
    pub fn validate(&self, project: &Project) -> Result<String, String> {
        if self
            .position
            .iter()
            .any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
        {
            return Err("Drawing position must be finite within model limits".into());
        }
        if !self.angle_degrees.is_finite() {
            return Err("Drawing angle_degrees must be finite".into());
        }
        if !self.scale.is_finite() || !(1.0..=10_000.0).contains(&self.scale) {
            return Err("Drawing scale denominator must be in 1..10000".into());
        }
        if let Some(c) = self.crop {
            if c.iter().any(|v| !v.is_finite() || v.abs() >= WORLD_LIMIT_M)
                || c[2] - c[0] < 0.01
                || c[3] - c[1] < 0.01
            {
                return Err(
                    "Drawing crop must be [min_x, min_y, max_x, max_y] with >= 0.01 span".into(),
                );
            }
        }
        validate_destination(project, &self.destination)?;
        compute_source_hash(project, &self.source)
    }
}

pub fn apply(
    project: &Project,
    edit: &DrawingEdit,
) -> Result<(crate::viewpoints::ViewpointDocument, Option<u64>), String> {
    let mut doc = project.drawings.viewpoints.clone();
    match edit {
        DrawingEdit::Create { name, spec } => {
            if doc.placed_drawings.len() >= MAX_PLACED_DRAWINGS {
                return Err(format!(
                    "At most {MAX_PLACED_DRAWINGS} placed drawings are supported"
                ));
            }
            let name = validate_name(name)?;
            let captured_source_hash = spec.validate(project)?;
            let id = doc.placed_drawings.iter().map(|d| d.id).max().unwrap_or(0) + 1;
            doc.placed_drawings.push(PlacedDrawing {
                id,
                name,
                spec: spec.clone(),
                captured_source_hash,
            });
            Ok((doc, Some(id)))
        }
        DrawingEdit::Update {
            id,
            expected_name,
            name,
            spec,
        } => {
            let name = validate_name(name)?;
            let captured_source_hash = spec.validate(project)?;
            let item = doc
                .placed_drawings
                .iter_mut()
                .find(|d| d.id == *id)
                .ok_or("Placed Drawing not found")?;
            if item.name != *expected_name {
                return Err("Placed Drawing expected_name mismatch".into());
            }
            item.name = name;
            item.spec = spec.clone();
            item.captured_source_hash = captured_source_hash;
            Ok((doc, Some(*id)))
        }
        DrawingEdit::Refresh { id, expected_name } => {
            let item = doc
                .placed_drawings
                .iter_mut()
                .find(|d| d.id == *id)
                .ok_or("Placed Drawing not found")?;
            if item.name != *expected_name {
                return Err("Placed Drawing expected_name mismatch".into());
            }
            item.captured_source_hash = compute_source_hash(project, &item.spec.source)?;
            Ok((doc, Some(*id)))
        }
        DrawingEdit::Remove { id, expected_name } => {
            let idx = doc
                .placed_drawings
                .iter()
                .position(|d| d.id == *id)
                .ok_or("Placed Drawing not found")?;
            if doc.placed_drawings[idx].name != *expected_name {
                return Err("Placed Drawing expected_name mismatch".into());
            }
            doc.placed_drawings.remove(idx);
            Ok((doc, Some(*id)))
        }
    }
}

pub fn query_all(project: &Project) -> serde_json::Value {
    let items: Vec<serde_json::Value> = project
        .drawings
        .viewpoints
        .placed_drawings
        .iter()
        .map(|d| {
            let current = compute_source_hash(project, &d.spec.source);
            let (source_available, current_source_hash, stale) = match current {
                Ok(h) => (true, Some(h.clone()), h != d.captured_source_hash),
                Err(_) => (false, None, true),
            };
            serde_json::json!({
                "id": d.id,
                "name": d.name,
                "spec": d.spec,
                "captured_source_hash": d.captured_source_hash,
                "current_source_hash": current_source_hash,
                "source_available": source_available,
                "stale": stale,
            })
        })
        .collect();
    serde_json::json!({ "drawings": items })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Material, Point, Shape},
        viewpoint_projections::{SectionSpec, SectionViewpoint},
    };

    #[test]
    fn placed_drawing_detects_model_staleness_and_refreshes_cleanly() {
        let mut p = Project::default();
        p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 0.),
                end: Point::new(5., 0.),
                thickness: 0.3,
                height: 3.0,
            },
        );
        p.drawings.viewpoints.sections.push(SectionViewpoint {
            id: 1,
            name: "S-01".into(),
            spec: SectionSpec::default(),
        });
        let spec = PlacedDrawingSpec {
            source: DrawingSource::Viewpoint {
                viewpoint_kind: DrawingViewpointKind::Section,
                id: 1,
            },
            destination: DrawingDestination::ModelStory { story: 0 },
            position: [10., 0.],
            angle_degrees: 0.,
            scale: 100.,
            crop: None,
            update_mode: DrawingUpdateMode::Manual,
        };
        let (doc, id) = apply(
            &p,
            &DrawingEdit::Create {
                name: "DWG-S01".into(),
                spec,
            },
        )
        .unwrap();
        p.drawings.viewpoints = doc;
        let q1 = query_all(&p);
        assert_eq!(q1["drawings"][0]["stale"], false);

        // Mutate the model -> source hash changes -> drawing becomes stale!
        p.add(
            0,
            Material::Concrete,
            Shape::Wall {
                start: Point::new(0., 2.),
                end: Point::new(5., 2.),
                thickness: 0.3,
                height: 3.0,
            },
        );
        let q2 = query_all(&p);
        assert_eq!(q2["drawings"][0]["stale"], true);

        // Explicit Refresh clears staleness
        let (doc2, _) = apply(
            &p,
            &DrawingEdit::Refresh {
                id: id.unwrap(),
                expected_name: "DWG-S01".into(),
            },
        )
        .unwrap();
        p.drawings.viewpoints = doc2;
        let q3 = query_all(&p);
        assert_eq!(q3["drawings"][0]["stale"], false);
    }
}
