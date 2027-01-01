//! Typed transport contracts for persistent Camera viewpoints.
use crate::automation::Target;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub target: Target,
    pub expected_revision: u64,
    /// Optional viewport aspect ratio (0.01..100, default 16/9) used only for
    /// derived snapshot matrices; never mutates saved eye/target/up.
    #[serde(default)]
    pub aspect: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prepare {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub edit: crate::viewpoints::CameraEdit,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryViewportCamera {
    pub target: Target,
    pub expected_revision: u64,
}

/// Read-only snapshot of the desktop 3D viewport camera. Derived presentation
/// state only: never persisted, never changes the model revision or saved cameras.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ViewportCamera {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub view_kind: String,
    pub aspect: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<crate::viewpoints::CameraSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<crate::viewpoints::CameraSnapshot>,
    pub persisted: bool,
    pub read_only: bool,
}

impl ViewportCamera {
    pub fn unavailable(view_kind: &str, reason: impl Into<String>) -> Self {
        Self {
            available: false,
            reason: Some(reason.into()),
            view_kind: view_kind.to_owned(),
            aspect: 16. / 9.,
            spec: None,
            snapshot: None,
            persisted: false,
            read_only: true,
        }
    }
}

/// Capture the desktop legacy orbit camera as a derived read-only CameraSpec.
/// `aspect` is the live viewport aspect at capture; saved cameras stay untouched.
pub fn capture_legacy_viewport(
    view_kind: &str,
    camera: &crate::geometry::Camera,
    aspect: f64,
) -> ViewportCamera {
    if !aspect.is_finite() || !(0.01..=100.).contains(&aspect) {
        return ViewportCamera::unavailable(
            view_kind,
            format!("Viewport aspect {aspect} must be within 0.01..100"),
        );
    }
    match crate::viewpoints::CameraSpec::from_legacy(camera, aspect) {
        Ok(spec) => match spec.snapshot(aspect) {
            Ok(snapshot) => ViewportCamera {
                available: true,
                reason: None,
                view_kind: view_kind.to_owned(),
                aspect,
                spec: Some(spec),
                snapshot: Some(snapshot),
                persisted: false,
                read_only: true,
            },
            Err(message) => ViewportCamera::unavailable(view_kind, message),
        },
        Err(message) => ViewportCamera::unavailable(view_kind, message),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryViewpoints {
    pub target: Target,
    pub expected_revision: u64,
    #[serde(default)]
    pub include_projections: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepareViewpointExt {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub edit: crate::viewpoint_projections::ViewpointEdit,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryDrawings {
    pub target: Target,
    pub expected_revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrepareDrawing {
    pub target: Target,
    pub expected_revision: u64,
    pub expected_context_revision: String,
    pub edit: crate::drawing_instance::DrawingEdit,
}

pub fn description(name: &str) -> Option<serde_json::Value> {
    if matches!(
        name,
        "section"
            | "elevation"
            | "interior_elevation"
            | "detail"
            | "document_3d"
            | "prepare_viewpoint_change"
            | "query_viewpoints"
    ) {
        let schema = match name {
            "query_viewpoints" => {
                serde_json::to_value(schemars::schema_for!(QueryViewpoints)).ok()?
            }
            _ => serde_json::to_value(schemars::schema_for!(PrepareViewpointExt)).ok()?,
        };
        return Some(serde_json::json!({
            "name": name,
            "version": 1,
            "native_type": false,
            "input_schema": schema,
            "parameters_schema": schema,
            "units": {"length": "m", "scale": "denominator"},
            "method": if name == "query_viewpoints" { "query_viewpoints" } else { "prepare_viewpoint_change" },
            "semantics": "Persistent Section, Elevation, Interior Elevation (group + child markers), Detail (Independent or DerivedPlan crop) and 3D Document viewpoints stored in DrawingDocument.viewpoints (document version 57 when non-empty). query_viewpoints with include_projections=true derives real 2D cut-plane and orthographic Z-elevation / 3D orthographic edges with source_hash over all supported project GeometrySources. Sections clip every element with a real capped cut (closed cut_fills rings plus Cut outline edges from SurfaceOrigin::Cap(3)); open or non-watertight single elements degrade to outline-only with an explicit per-element warning. Background edges pass through exact analytic orthographic hidden-line removal (HLR) whenever the clipped triangle count fits max_hlr_triangles; hidden_line_removal is true only when HLR ran to completion, and over-budget derivations honestly keep hidden_line_removal=false with truncated=true and a warning instead of silently degrading. Edges are deterministically deduplicated (1e-5 m quantized undirected keys, Cut wins over Background).",
            "limits": {
                "max_viewpoints_per_kind": crate::viewpoint_projections::MAX_VIEWPOINTS_PER_KIND,
                "max_ie_markers_per_group": crate::viewpoint_projections::MAX_IE_MARKERS_PER_GROUP,
                "max_projected_edges": crate::viewpoint_projections::MAX_PROJECTED_EDGES,
                "max_hlr_triangles": crate::viewpoint_projections::hlr::MAX_HLR_TRIANGLES
            },
            "unsupported": "Vector hatching/shadow fills, automatic section marker callout editing on canvas and automatic Detail regeneration on save are not implemented."
        }));
    }
    if matches!(
        name,
        "drawing" | "prepare_drawing_change" | "query_drawings"
    ) {
        let schema = match name {
            "query_drawings" => serde_json::to_value(schemars::schema_for!(QueryDrawings)).ok()?,
            _ => serde_json::to_value(schemars::schema_for!(PrepareDrawing)).ok()?,
        };
        return Some(serde_json::json!({
            "name": name,
            "version": 1,
            "native_type": false,
            "input_schema": schema,
            "parameters_schema": schema,
            "units": {"length": "m_or_mm", "angle": "degrees", "scale": "denominator"},
            "method": if name == "query_drawings" { "query_drawings" } else { "prepare_drawing_change" },
            "semantics": "Document-tool Placed Drawing instances referencing an explicit SavedView, Viewpoint (section/elevation/interior_elevation/detail/document_3d/camera) or RasterPage placed on a ModelStory, Worksheet or Layout. Stores captured_source_hash and reports live current_source_hash, source_available and stale in query_drawings; explicit refresh updates captured_source_hash.",
            "limits": {
                "max_placed_drawings": crate::drawing_instance::MAX_PLACED_DRAWINGS,
                "scale": [1.0, 10000.0]
            },
            "unsupported": "External PMK/PDF/DWG multi-file drawing linking, interactive polygonal crop handles and layout PDF vector rendering of placed viewpoints are not implemented."
        }));
    }
    if name == "query_viewport_camera" {
        let schema = serde_json::to_value(schemars::schema_for!(QueryViewportCamera)).ok()?;
        return Some(serde_json::json!({
            "name": name,
            "version": 1,
            "native_type": false,
            "read_only": true,
            "method": "query_viewport_camera",
            "input_schema": schema,
            "parameters_schema": schema,
            "units": {"length": "m", "angle": "degrees"},
            "semantics": "Read-only query of the live desktop 3D viewport camera derived from the orbit camera at its current aspect. Returns view_kind, aspect, CameraSpec (eye_m/target_m/up/projection) and derived snapshot matrices, persisted=false and read_only=true. Never saves a camera, changes eye/model/revision/selection/undo or moves the viewport. Saved named cameras remain separate in query_cameras; headless hosts return VIEWPORT_CAMERA_UNAVAILABLE.",
            "limits": {"aspect": [0.01, 100.0]},
            "unsupported": "No camera mutation, animation, saved-camera write or viewport screenshot is performed by this query."
        }));
    }
    let schema = match name {
        "camera" | "prepare_camera_change" => {
            serde_json::to_value(schemars::schema_for!(Prepare)).ok()?
        }
        "query_cameras" => serde_json::to_value(schemars::schema_for!(Query)).ok()?,
        _ => return None,
    };
    Some(serde_json::json!({
        "name": name,
        "version": 1,
        "native_type": false,
        "input_schema": schema,
        "parameters_schema": schema,
        "units": {"length": "m", "angle": "degrees"},
        "method": if name == "camera" { "prepare_camera_change" } else { name },
        "semantics": "Persistent named Camera viewpoints stored in DrawingDocument.viewpoints (document version 55 when non-empty). CameraSpec holds authoritative eye_m, target_m, unit up hint, mutually exclusive perspective/orthographic projection, near_m and far_m. Aspect changes derive matrices without moving eye_m; continuous viewport navigation never writes saved cameras. prepare_camera_change lowers into the shared prepare/commit/cancel/undo model service with fresh target/revision/context and expected_name guards. Full contract is discovered individually to preserve the aggregate transport budget.",
        "limits": {
            "max_cameras": crate::viewpoints::MAX_CAMERAS,
            "max_coordinate_m": crate::viewpoints::MAX_COORDINATE_M,
            "min_target_distance_m": crate::viewpoints::MIN_TARGET_DISTANCE_M,
            "max_depth_ratio": crate::viewpoints::MAX_DEPTH_RATIO,
            "aspect": [0.01, 100.0]
        },
        "unsupported": "Camera animation paths, sun/sky settings, lens distortion, depth of field and implicit per-frame saving during 3D orbit are not implemented."
    }))
}
