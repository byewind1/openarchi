use crate::model::{ModelAdapter, Project};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
pub struct JsonAdapter;
pub const MAX_PROJECT_BYTES: u64 = 1024 * 1024 * 1024;
fn bounded_project_bytes_with_limit(bytes: Vec<u8>, limit: u64) -> Result<Vec<u8>, String> {
    if bytes.len() as u64 > limit {
        Err("Project exceeds 1 GB limit".into())
    } else {
        Ok(bytes)
    }
}
fn bounded_project_bytes(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    bounded_project_bytes_with_limit(bytes, MAX_PROJECT_BYTES)
}
const ZSTD_MAGIC: u32 = 0xFD2FB528;

/// Decode a zstd project stream while capping the decompressed plaintext at
/// `limit + 1` bytes so a compressed bomb cannot exhaust memory.
fn decode_zstd_limited(data: &[u8], limit: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let decoder = zstd::stream::read::Decoder::new(std::io::Cursor::new(data))
        .map_err(|error| format!("Project decompression failed: {error}"))?;
    let mut plaintext = Vec::new();
    decoder
        .take(limit + 1)
        .read_to_end(&mut plaintext)
        .map_err(|error| format!("Project decompression failed: {error}"))?;
    if plaintext.len() as u64 > limit {
        return Err("Project exceeds 1 GB limit".into());
    }
    Ok(plaintext)
}

/// Bundled editable example; never binds saves to the preserved source asset.
pub fn startup_example() -> Project {
    JsonAdapter
        .import(include_bytes!(
            "../../../assets/examples/nanting-villa.openarchi.json"
        ))
        .expect("bundled villa must pass the project import validator")
}

/// Fixed pre-option scene for unit scenarios whose geometry/IDs are part of
/// their contract. Current startup is separately tested with the shipped asset.
#[cfg(any(test, feature = "test-support"))]
pub fn legacy_villa_fixture() -> Project {
    JsonAdapter
        .import(include_bytes!(
            "../../../assets/examples/archive/nanting-villa-zones-20261108.openarchi.json"
        ))
        .expect("archived public test scene must remain valid")
}
impl ModelAdapter for JsonAdapter {
    fn format_name(&self) -> &str {
        "OpenArchi JSON"
    }
    fn import(&self, bytes: &[u8]) -> Result<Project, String> {
        if bytes.len() as u64 > MAX_PROJECT_BYTES {
            return Err("Project exceeds 1 GB limit".into());
        }
        let mut p: Project = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if needs_design_intent_format(&p) || p.schema_version == 66 {
            if p.schema_version != 66 || !needs_design_intent_format(&p) {
                return Err(
                    "Design intent metadata (program_graph/design_locks/site_constraints/stair bottom_offset) requires native document version 66"
                        .into(),
                );
            }
            p.schema_version = if needs_element_governance_format(&p) {
                65
            } else {
                version_below_element_governance(&p)
            };
        }
        if needs_element_governance_format(&p) || p.schema_version == 65 {
            if p.schema_version != 65 || !needs_element_governance_format(&p) {
                return Err(
                    "Element governance metadata (semantic_key/manual_lock/scope) requires native document version 65"
                        .into(),
                );
            }
            p.schema_version = version_below_element_governance(&p);
        }
        if needs_ramp_turn_format(&p) || p.schema_version == 64 {
            if p.schema_version != 64 || !needs_ramp_turn_format(&p) {
                return Err("U/L turn ramps require native document version 64".into());
            }
            p.schema_version = if needs_stair_turn_format(&p) {
                63
            } else if needs_modern_facade_format(&p) {
                62
            } else if needs_ramp_format(&p) {
                61
            } else if needs_direction2_v60_format(&p) {
                60
            } else {
                direction2_lower_version(&p)
            };
        }
        if needs_stair_turn_format(&p) || p.schema_version == 63 {
            if p.schema_version != 63 || !needs_stair_turn_format(&p) {
                return Err("L/U turn stairs require native document version 63".into());
            }
            p.schema_version = if needs_modern_facade_format(&p) {
                62
            } else if needs_ramp_format(&p) {
                61
            } else if needs_direction2_v60_format(&p) {
                60
            } else {
                direction2_lower_version(&p)
            };
        }
        if needs_modern_facade_format(&p) || p.schema_version == 62 {
            if p.schema_version != 62 || !needs_modern_facade_format(&p) {
                return Err(
                    "Curved/dual-surface curtain walls and Wall opening Void require native document version 62".into(),
                );
            }
            p.schema_version = if needs_ramp_format(&p) {
                61
            } else if needs_direction2_v60_format(&p) {
                60
            } else {
                direction2_lower_version(&p)
            };
        }
        if needs_ramp_format(&p) || p.schema_version == 61 {
            if p.schema_version != 61 || !needs_ramp_format(&p) {
                return Err("Native ramps require native document version 61".into());
            }
            p.schema_version = if needs_direction2_v60_format(&p) {
                60
            } else {
                direction2_lower_version(&p)
            };
        }
        if needs_direction2_v60_format(&p) || p.schema_version == 60 {
            if p.schema_version != 60 || !needs_direction2_v60_format(&p) {
                return Err(
                    "Script modeling v2 records and R2 architectural reviews require native document version 60"
                        .into(),
                );
            }
            p.schema_version = direction2_lower_version(&p);
        }
        if needs_extended_publication_format(&p) || p.schema_version == 59 {
            if p.schema_version != 59 || !needs_extended_publication_format(&p) {
                return Err(
                    "Multi-source publication layouts require native document version 59".into(),
                );
            }
            p.schema_version = if needs_review_format(&p) {
                58
            } else if needs_batch3_viewpoints_format(&p) {
                57
            } else if needs_batch2_design_format(&p) {
                56
            } else if needs_viewpoints_format(&p) {
                55
            } else if needs_curtain_wall_format(&p) {
                54
            } else if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_review_format(&p) || p.schema_version == 58 {
            if p.schema_version != 58 || !needs_review_format(&p) {
                return Err("Design reviews require native document version 58".into());
            }
            p.schema_version = if needs_batch3_viewpoints_format(&p) {
                57
            } else if needs_batch2_design_format(&p) {
                56
            } else if needs_viewpoints_format(&p) {
                55
            } else if needs_curtain_wall_format(&p) {
                54
            } else if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_batch3_viewpoints_format(&p) || p.schema_version == 57 {
            if p.schema_version != 57 || !needs_batch3_viewpoints_format(&p) {
                return Err(
                    "Persistent Section, Elevation, Interior Elevation, Detail, 3D Document and Placed Drawing items require document version 57"
                        .into(),
                );
            }
            p.schema_version = if needs_batch2_design_format(&p) {
                56
            } else if needs_viewpoints_format(&p) {
                55
            } else if needs_curtain_wall_format(&p) {
                54
            } else if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_batch2_design_format(&p) || p.schema_version == 56 {
            if p.schema_version != 56 || !needs_batch2_design_format(&p) {
                return Err(
                    "Native Void Opening, Wall End, Corner-Window, Skylight, Mesh and Shell elements require document version 56"
                        .into(),
                );
            }
            p.schema_version = if needs_viewpoints_format(&p) {
                55
            } else if needs_curtain_wall_format(&p) {
                54
            } else if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_viewpoints_format(&p) || p.schema_version == 55 {
            if p.schema_version != 55 || !needs_viewpoints_format(&p) {
                return Err("Persistent Camera viewpoints require document version 55".into());
            }
            p.schema_version = if needs_curtain_wall_format(&p) {
                54
            } else if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_curtain_wall_format(&p) || p.schema_version == 54 {
            if p.schema_version != 54 || !needs_curtain_wall_format(&p) {
                return Err("Native Curtain Wall elements require document version 54".into());
            }
            p.schema_version = if needs_lamp_format(&p) {
                53
            } else if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_lamp_format(&p) || p.schema_version == 53 {
            if p.schema_version != 53 || !needs_lamp_format(&p) {
                return Err("Native Lamp fixtures require document version 53".into());
            }
            p.schema_version = if needs_morph_format(&p) {
                52
            } else if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_morph_format(&p) || p.schema_version == 52 {
            if p.schema_version != 52 || !needs_morph_format(&p) {
                return Err("Native Morph meshes require document version 52".into());
            }
            p.schema_version = if needs_grid_element_format(&p) {
                51
            } else if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_grid_element_format(&p) || p.schema_version == 51 {
            if p.schema_version != 51 || !needs_grid_element_format(&p) {
                return Err("Native grid elements require document version 51".into());
            }
            p.schema_version = if needs_spline_format(&p) {
                50
            } else if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_spline_format(&p) || p.schema_version == 50 {
            if p.schema_version != 50 || !needs_spline_format(&p) {
                return Err("Native cubic Bezier splines require document version 50".into());
            }
            p.schema_version = if needs_annotation_format(&p) {
                49
            } else if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_annotation_format(&p) || p.schema_version == 49 {
            if p.schema_version != 49 || !needs_annotation_format(&p) {
                return Err("Native static annotations require document version 49".into());
            }
            p.schema_version = if needs_railing_format(&p) {
                48
            } else if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_railing_format(&p) || p.schema_version == 48 {
            if p.schema_version != 48 || !needs_railing_format(&p) {
                return Err("Native railings require document version 48".into());
            }
            p.schema_version = if !p.drawings.publication.is_empty() {
                47
            } else if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if !p.drawings.publication.is_empty() || p.schema_version == 47 {
            if p.schema_version != 47 || p.drawings.publication.is_empty() {
                return Err(
                    "Saved views, layouts and publisher sets require document version 47".into(),
                );
            }
            p.schema_version = if needs_imported_surface_format(&p) {
                46
            } else if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_imported_surface_format(&p) || p.schema_version == 46 {
            if p.schema_version != 46 || !needs_imported_surface_format(&p) {
                return Err(
                    "GSM surface bindings and imported surfaces require document version 46".into(),
                );
            }
            p.schema_version = if needs_gsm_format(&p) {
                45
            } else {
                native_version_without_gsm(&p)
            };
        }
        if needs_gsm_format(&p) || p.schema_version == 45 {
            if p.schema_version != 45 || !needs_gsm_format(&p) {
                return Err("Parametric GSM objects require document version 45".into());
            }
            p.schema_version = native_version_without_gsm(&p);
        }
        if !p.script_records.is_empty() || p.schema_version == 44 {
            if p.schema_version != 44 || p.script_records.is_empty() {
                return Err("Script provenance requires document version 44".into());
            }
            p.schema_version = if needs_mass_surface_format(&p) {
                43
            } else if needs_mass_deformation_format(&p) {
                42
            } else if needs_cad_frame_format(&p) {
                41
            } else if needs_image_resize_format(&p) {
                40
            } else if needs_drafting_format(&p) {
                39
            } else if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }

        if needs_mass_surface_format(&p) || p.schema_version == 43 {
            if p.schema_version != 43 || !needs_mass_surface_format(&p) {
                return Err("Editable concept mass faces require document version 43".into());
            }
            p.schema_version = if needs_mass_deformation_format(&p) {
                42
            } else if needs_cad_frame_format(&p) {
                41
            } else if needs_image_resize_format(&p) {
                40
            } else if needs_drafting_format(&p) {
                39
            } else if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }
        if needs_mass_deformation_format(&p) || p.schema_version == 42 {
            if p.schema_version != 42 || !needs_mass_deformation_format(&p) {
                return Err("Local concept mass edits require document version 42".into());
            }
            p.schema_version = if needs_cad_frame_format(&p) {
                41
            } else if needs_image_resize_format(&p) {
                40
            } else if needs_drafting_format(&p) {
                39
            } else if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }
        if needs_cad_frame_format(&p) || p.schema_version == 41 {
            if p.schema_version != 41 || !needs_cad_frame_format(&p) {
                return Err("CAD visibility frames require document version 41".into());
            }
            p.schema_version = if needs_image_resize_format(&p) {
                40
            } else if needs_drafting_format(&p) {
                39
            } else if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }
        if needs_image_resize_format(&p) || p.schema_version == 40 {
            if p.schema_version != 40 || !needs_image_resize_format(&p) {
                return Err("Image display scaling requires document version 40".into());
            }
            p.schema_version = if needs_drafting_format(&p) {
                39
            } else if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }
        if needs_drafting_format(&p) || p.schema_version == 39 {
            if p.schema_version != 39 || !needs_drafting_format(&p) {
                return Err("Native drafting primitives require document version 39".into());
            }
            p.schema_version = if !p.trace.is_empty() {
                38
            } else {
                native_version_without_trace(&p)
            };
        }
        if !p.trace.is_empty() || p.schema_version == 38 {
            if p.schema_version != 38 || p.trace.is_empty() {
                return Err("Trace settings require native document version 38".into());
            }
            p.schema_version = native_version_without_trace(&p);
        }
        if needs_mass_arc_format(&p) || p.schema_version == 37 {
            if p.schema_version != 37 || !needs_mass_arc_format(&p) {
                return Err("Curved concept masses require native document version 37".into());
            }
            p.schema_version = if crate::cad_reference::needs_extended_format(&p.drawings) {
                36
            } else if !p.drawings.cad_sources.is_empty() {
                35
            } else if needs_surface_format(&p) {
                34
            } else {
                previous_native_version(&p)
            };
        }
        if crate::cad_reference::needs_extended_format(&p.drawings) || p.schema_version == 36 {
            if p.schema_version != 36 || !crate::cad_reference::needs_extended_format(&p.drawings) {
                return Err("Model-plan CAD references require native document version 36".into());
            }
            p.schema_version = 35;
        }
        if !p.drawings.cad_sources.is_empty() || p.schema_version == 35 {
            if p.schema_version != 35 || p.drawings.cad_sources.is_empty() {
                return Err("CAD reference assets require native document version 35".into());
            }
            p.schema_version = if needs_surface_format(&p) {
                34
            } else {
                previous_native_version(&p)
            };
        }
        if needs_surface_format(&p) || p.schema_version == 34 {
            if p.schema_version != 34 || !needs_surface_format(&p) {
                return Err(
                    "Zone surfaces and 3D presentation require native document version 34".into(),
                );
            }
            p.schema_version = previous_native_version(&p);
        }
        if needs_linked_space_task_format(&p) || p.schema_version == 33 {
            if p.schema_version != 33 || !needs_linked_space_task_format(&p) {
                return Err("Linked space task scopes require native document version 33".into());
            }
            p.schema_version = if needs_reviewed_parametric_inputs_format(&p) {
                32
            } else if needs_object_creation_task_format(&p) {
                31
            } else {
                30
            };
        }
        if needs_reviewed_parametric_inputs_format(&p) || p.schema_version == 32 {
            if p.schema_version != 32 || !needs_reviewed_parametric_inputs_format(&p) {
                return Err("Reviewed parameter inputs require native document version 32".into());
            }
            p.schema_version = if needs_object_creation_task_format(&p) {
                31
            } else if needs_object_task_format(&p) {
                30
            } else if needs_agent_reply_format(&p) {
                29
            } else {
                28
            };
        }
        if needs_object_creation_task_format(&p) || p.schema_version == 31 {
            if p.schema_version != 31 || !needs_object_creation_task_format(&p) {
                return Err(
                    "Object task creation scopes require native document version 31".into(),
                );
            }
            p.schema_version = 30;
        }
        if needs_object_task_format(&p) || p.schema_version == 30 {
            if p.schema_version != 30 || !needs_object_task_format(&p) {
                return Err("Object task handoffs require native document version 30".into());
            }
            p.schema_version = if needs_agent_reply_format(&p) {
                29
            } else if needs_parametric_format(&p) {
                28
            } else {
                26
            };
        }
        if needs_agent_reply_format(&p) || p.schema_version == 29 {
            if p.schema_version != 29 || !needs_agent_reply_format(&p) {
                return Err(
                    "Agent discussion contributions require native document version 29".into(),
                );
            }
            p.schema_version = if needs_parametric_format(&p) { 28 } else { 26 };
        }
        let legacy_parameters = p.schema_version == 27
            && needs_parametric_format(&p)
            && !needs_parameter_state_format(&p);
        if needs_parameter_state_format(&p) || p.schema_version == 28 {
            if p.schema_version != 28 || !needs_parametric_format(&p) {
                return Err("Current parameter states require native document version 28".into());
            }
            p.schema_version = 27;
        }
        if needs_parametric_format(&p) {
            if p.schema_version != 27 {
                return Err(
                    "Parametric design definitions require native document version 27".into(),
                );
            }
            p.schema_version = if !p.evidence.topics.is_empty() {
                26
            } else {
                native_version_without_topics(&p)
            };
        }
        if !p.evidence.topics.is_empty() {
            if p.schema_version != 26 {
                return Err("Object discussions require native document version 26".into());
            }
            p.schema_version = native_version_without_topics(&p);
        }
        if needs_manual_mass_task_format(&p) {
            if p.schema_version != 25 {
                return Err("Manual mass candidates require native document version 25".into());
            }
            p.schema_version = if needs_control_region_format(&p) {
                24
            } else if needs_edge_check_format(&p) {
                23
            } else if needs_deferred_choice_format(&p) {
                22
            } else if needs_solar_job_format(&p) {
                21
            } else if needs_constraint_figure_format(&p) {
                20
            } else if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        if needs_control_region_format(&p) {
            if p.schema_version != 24 {
                return Err("Control-region references require native document version 24".into());
            }
            p.schema_version = if needs_edge_check_format(&p) {
                23
            } else if needs_deferred_choice_format(&p) {
                22
            } else if needs_solar_job_format(&p) {
                21
            } else if needs_constraint_figure_format(&p) {
                20
            } else if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        if needs_edge_check_format(&p) {
            if p.schema_version != 23 {
                return Err("Reference-edge checks require native document version 23".into());
            }
            p.schema_version = if needs_deferred_choice_format(&p) {
                22
            } else if needs_solar_job_format(&p) {
                21
            } else if needs_constraint_figure_format(&p) {
                20
            } else if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        // A deliberately deferred rationale must remain distinct from corrupt
        // old records, and older readers must reject it rather than lose it.
        if needs_deferred_choice_format(&p) {
            if p.schema_version != 22 {
                return Err("Deferred choice reasons require native document version 22".into());
            }
            p.schema_version = if needs_solar_job_format(&p) {
                21
            } else if needs_constraint_figure_format(&p) {
                20
            } else if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        if needs_solar_job_format(&p) {
            if p.schema_version != 21 {
                return Err("Solar jobs require native document version 21".into());
            }
            p.schema_version = if needs_constraint_figure_format(&p) {
                20
            } else if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        if needs_constraint_figure_format(&p) {
            if p.schema_version != 20 {
                return Err("Constraint figures require native document version 20".into());
            }
            p.schema_version = if !p.rules.checks.is_empty() {
                19
            } else {
                native_version_without_checks(&p)
            };
        }
        if !p.rules.checks.is_empty() {
            if p.schema_version != 19 {
                return Err("Quantified checks require native document version 19".into());
            }
            p.schema_version = native_version_without_checks(&p);
        }
        let has_linked_figures = crate::diagrams::needs_mass_space_figure_format(&p);
        let has_links = crate::diagrams::needs_mass_space_format(&p);
        if has_linked_figures && p.schema_version != 18 {
            return Err("Mass-space source figures require native document version 18".into());
        }
        if has_links && !has_linked_figures && p.schema_version != 17 {
            return Err("Mass-space links require native document version 17".into());
        }
        let has_reports = !p.drawings.reports.is_empty();
        if has_reports && !has_links && p.schema_version != 16 {
            return Err("Report templates require native document version 16".into());
        }
        let has_jobs = !p.job_archive.is_empty();
        if has_jobs {
            #[derive(serde::Deserialize)]
            struct IdentityHeader {
                #[serde(rename = "_openarchi_document_id")]
                id: Option<String>,
            }
            let header: IdentityHeader =
                serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
            if p.schema_version
                != (if has_linked_figures {
                    18
                } else if has_links {
                    17
                } else if has_reports {
                    16
                } else {
                    15
                })
                || header.id.as_deref() != p.job_archive.project_id()
            {
                return Err(format!(
                    "Project job archive requires native document version {} and its original identity",
                    if has_linked_figures {
                        18
                    } else if has_links {
                        17
                    } else if has_reports {
                        16
                    } else {
                        15
                    }
                ));
            }
        }
        // Native file v3 protects nonempty site metadata from older v2 readers.
        // Internal geometry precision remains schema 2. Empty-site legacy bytes stay v2.
        let has_masses = p.design_process.needs_mass_format()
            || p.elements
                .iter()
                .any(|e| matches!(e.shape, crate::model::Shape::ConceptMass { .. }));
        let has_figures = !p.drawings.diagrams.is_empty();
        let functional = p
            .drawings
            .diagrams
            .iter()
            .any(|d| !d.definition.presentation.is_default());
        let axon = p
            .drawings
            .diagrams
            .iter()
            .any(|d| d.definition.presentation.is_axon());
        let site_figure = p
            .drawings
            .diagrams
            .iter()
            .any(|d| d.definition.presentation.is_site());
        let figure_version = if site_figure {
            14
        } else if axon {
            13
        } else if functional {
            12
        } else {
            11
        };
        if has_figures
            && !has_jobs
            && !has_reports
            && !has_links
            && p.schema_version != figure_version
        {
            return Err(format!(
                "Model figures require native document version {figure_version}"
            ));
        }
        let has_updates = !p.design_process.updates.is_empty();
        if has_updates
            && !has_figures
            && !has_jobs
            && !has_reports
            && !has_links
            && p.schema_version != 10
        {
            return Err("Task updates require native document version 10".into());
        }
        if has_masses
            && !has_updates
            && !has_figures
            && !has_jobs
            && !has_reports
            && !has_links
            && p.schema_version != 9
        {
            return Err("Concept masses require native document version 9".into());
        }
        match p.schema_version {
            18 if has_linked_figures => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            17 if has_links => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            16 if has_reports => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            15 if has_jobs => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            11 | 12 | 13 | 14 if has_figures => {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            10 if has_updates => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            9 if has_masses => p.schema_version = crate::precision::MODEL_SCHEMA_VERSION,
            8 if p.design_process.needs_intent_format() => {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            7 if !p.design_process.is_empty() && !p.design_process.needs_intent_format() => {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            1 | 2
                if p.site.is_unknown()
                    && p.program.is_empty()
                    && p.evidence.is_empty()
                    && p.rules.is_empty()
                    && p.design_process.is_empty() =>
            {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            3 if !p.site.is_unknown()
                && p.program.is_empty()
                && p.evidence.is_empty()
                && p.rules.is_empty()
                && p.design_process.is_empty() =>
            {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            4 if !p.program.is_empty()
                && p.evidence.is_empty()
                && p.rules.is_empty()
                && p.design_process.is_empty() =>
            {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            5 if !p.evidence.is_empty() && p.rules.is_empty() && p.design_process.is_empty() => {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            6 if !p.rules.is_empty() && p.design_process.is_empty() => {
                p.schema_version = crate::precision::MODEL_SCHEMA_VERSION
            }
            _ => return Err("Unsupported native document version or site reference marker".into()),
        }
        if legacy_parameters {
            crate::design_process::parametric::migrate_legacy_states(&mut p);
        }
        p.migrate_legacy_surfaces();
        p.validate()?;
        p.rebuild_ifc_brep_display_cache();
        Ok(p)
    }
    fn export(&self, p: &Project) -> Result<Vec<u8>, String> {
        p.validate()?;
        let has_masses = p.design_process.needs_mass_format()
            || p.elements
                .iter()
                .any(|e| matches!(e.shape, crate::model::Shape::ConceptMass { .. }));
        if p.drawings.publication.is_empty()
            && p.drawings.diagrams.is_empty()
            && p.drawings.reports.is_empty()
            && p.job_archive.is_empty()
            && p.drawings.cad_sources.is_empty()
            && !needs_surface_format(p)
            && !has_masses
            && p.site.is_unknown()
            && p.program.is_empty()
            && p.evidence.is_empty()
            && p.rules.is_empty()
            && p.design_process.is_empty()
            && p.trace.is_empty()
            && !needs_drafting_format(p)
            && !needs_image_resize_format(p)
            && p.script_records.is_empty()
            && !needs_gsm_format(p)
            && !needs_imported_surface_format(p)
            && !needs_railing_format(p)
            && !needs_annotation_format(p)
            && !needs_spline_format(p)
            && !needs_grid_element_format(p)
            && !needs_morph_format(p)
            && !needs_lamp_format(p)
            && !needs_curtain_wall_format(p)
            && !needs_viewpoints_format(p)
            && !needs_batch2_design_format(p)
            && !needs_batch3_viewpoints_format(p)
            && !needs_ramp_format(p)
            && !needs_modern_facade_format(p)
            && !needs_stair_turn_format(p)
            && !needs_ramp_turn_format(p)
            && !needs_element_governance_format(p)
            && !needs_design_intent_format(p)
        {
            return bounded_project_bytes(serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?);
        }
        let mut value = serde_json::to_value(p).map_err(|e| e.to_string())?;
        if let Some(id) = p.job_archive.project_id() {
            value["_openarchi_document_id"] = serde_json::json!(id);
        }
        value["schema_version"] = serde_json::json!(if needs_design_intent_format(p) {
            66
        } else if needs_element_governance_format(p) {
            65
        } else if needs_ramp_turn_format(p) {
            64
        } else if needs_stair_turn_format(p) {
            63
        } else if needs_modern_facade_format(p) {
            62
        } else if needs_ramp_format(p) {
            61
        } else if needs_direction2_v60_format(p) {
            60
        } else if needs_extended_publication_format(p) {
            59
        } else if needs_review_format(p) {
            58
        } else if needs_batch3_viewpoints_format(p) {
            57
        } else if needs_batch2_design_format(p) {
            56
        } else if needs_viewpoints_format(p) {
            55
        } else if needs_curtain_wall_format(p) {
            54
        } else if needs_lamp_format(p) {
            53
        } else if needs_morph_format(p) {
            52
        } else if needs_grid_element_format(p) {
            51
        } else if needs_spline_format(p) {
            50
        } else if needs_annotation_format(p) {
            49
        } else if needs_railing_format(p) {
            48
        } else if !p.drawings.publication.is_empty() {
            47
        } else if needs_imported_surface_format(p) {
            46
        } else if needs_gsm_format(p) {
            45
        } else if !p.script_records.is_empty() {
            44
        } else if needs_mass_surface_format(p) {
            43
        } else if needs_mass_deformation_format(p) {
            42
        } else if needs_cad_frame_format(p) {
            41
        } else if needs_image_resize_format(p) {
            40
        } else if needs_drafting_format(p) {
            39
        } else if !p.trace.is_empty() {
            38
        } else if needs_mass_arc_format(p) {
            37
        } else if crate::cad_reference::needs_extended_format(&p.drawings) {
            36
        } else if !p.drawings.cad_sources.is_empty() {
            35
        } else if needs_surface_format(p) {
            34
        } else {
            previous_native_version(p)
        });
        bounded_project_bytes(serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?)
    }
}
fn needs_batch3_viewpoints_format(p: &Project) -> bool {
    p.drawings.viewpoints.has_extended_content()
}
fn needs_extended_publication_format(p: &Project) -> bool {
    p.drawings
        .publication
        .layouts
        .iter()
        .any(|l| l.source.is_some())
}
fn needs_direction2_v60_format(p: &Project) -> bool {
    p.script_records.iter().any(|r| r.needs_v2_format())
        || p.design_process
            .reviews
            .iter()
            .any(|r| r.script_run_id.is_some())
        || p.design_process.review_snapshots.values().any(|s| {
            s.elements
                .iter()
                .any(|e| crate::design_process::review::is_architecture_shape(&e.shape))
        })
        || p.evidence
            .topics
            .iter()
            .flat_map(|topic| &topic.exchanges)
            .filter_map(|exchange| exchange.assignment.as_ref())
            .any(|assignment| {
                matches!(
                    assignment.mode,
                    crate::evidence::topic_tasks::Mode::ReviewElementPatch { .. }
                )
            })
}
/// Native L/U two-flight stairs. Straight stairs keep the historic field set
/// and serialisation exactly; only a non-default `kind` opens a v63 document.
fn needs_stair_turn_format(p: &Project) -> bool {
    p.elements.iter().any(|element| {
        matches!(&element.shape, crate::model::Shape::Stair { spec } if !spec.kind.is_straight())
    })
}
/// Native U/L two-flight ramps (seamless half-platform). Straight ramps keep
/// the historic field set and v61; only a non-default `kind` opens a v64
/// document.
fn needs_ramp_turn_format(p: &Project) -> bool {
    p.elements.iter().any(|element| {
        matches!(&element.shape, crate::model::Shape::Ramp { spec } if !spec.kind.is_straight())
    })
}
/// Any authored OADP design intent (ProgramGraph, DesignLockSet or
/// SiteConstraints) opts the document into schema v66 while keeping older v65
/// and earlier files untouched.
fn needs_design_intent_format(p: &Project) -> bool {
    !p.program_graph.is_empty()
        || !p.design_locks.is_empty()
        || p.site_constraints.is_some()
        || p.elements.iter().any(|e| {
            e.compiled_from.is_some()
                || e.manual_override
                || matches!(&e.shape, crate::model::Shape::Stair { spec } if spec.bottom_offset != 0.0)
        })
}
/// Any authored governance metadata opts the document into schema v65. Absent
/// metadata keeps legacy documents at their existing version.
fn needs_element_governance_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| e.semantic_key.is_some() || e.manual_lock || e.scope.is_some())
}
/// Highest version a governance document also needs, so a v65 file that still
/// uses an older format is normalized the same way on reload.
fn version_below_element_governance(p: &Project) -> u32 {
    if needs_ramp_turn_format(p) {
        64
    } else if needs_stair_turn_format(p) {
        63
    } else if needs_modern_facade_format(p) {
        62
    } else if needs_ramp_format(p) {
        61
    } else if needs_direction2_v60_format(p) {
        60
    } else {
        direction2_lower_version(p)
    }
}
/// P1 persisted fields: curved or dual-surface CurtainWall and frameless
/// Wall opening Void. A custom surface library entry alone is not a new
/// format feature (old documents already own SurfaceId tables).
fn needs_modern_facade_format(p: &Project) -> bool {
    p.elements.iter().any(|element| match &element.shape {
        crate::model::Shape::Opening { kind, .. } => *kind == crate::model::OpeningKind::Void,
        crate::model::Shape::CurtainWall { spec } => {
            spec.arc.is_some() || spec.frame_surface.is_some() || spec.panel_surface.is_some()
        }
        _ => false,
    })
}
/// Immediate lower format for a v60 document, preserving the existing v59→v44 chain.
fn needs_ramp_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|element| matches!(element.shape, crate::model::Shape::Ramp { .. }))
}
fn direction2_lower_version(p: &Project) -> u32 {
    if needs_extended_publication_format(p) {
        59
    } else if needs_review_format(p) {
        58
    } else if needs_batch3_viewpoints_format(p) {
        57
    } else if needs_batch2_design_format(p) {
        56
    } else if needs_viewpoints_format(p) {
        55
    } else if needs_curtain_wall_format(p) {
        54
    } else if needs_lamp_format(p) {
        53
    } else if needs_morph_format(p) {
        52
    } else if needs_grid_element_format(p) {
        51
    } else if needs_spline_format(p) {
        50
    } else if needs_annotation_format(p) {
        49
    } else if needs_railing_format(p) {
        48
    } else if !p.drawings.publication.is_empty() {
        47
    } else if needs_imported_surface_format(p) {
        46
    } else if needs_gsm_format(p) {
        45
    } else {
        native_version_without_gsm(p)
    }
}
fn needs_review_format(p: &Project) -> bool {
    !p.design_process.reviews.is_empty()
        || !p.design_process.review_feedbacks.is_empty()
        || !p.design_process.review_snapshots.is_empty()
}
fn needs_batch2_design_format(p: &Project) -> bool {
    p.elements.iter().any(|e| {
        matches!(
            e.shape,
            crate::model::Shape::VoidOpening { .. }
                | crate::model::Shape::WallEnd { .. }
                | crate::model::Shape::CornerWindow { .. }
                | crate::model::Shape::Skylight { .. }
                | crate::model::Shape::Mesh { .. }
                | crate::model::Shape::Shell { .. }
        )
    })
}
fn needs_viewpoints_format(p: &Project) -> bool {
    !p.drawings.viewpoints.cameras.is_empty()
}
fn needs_curtain_wall_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::CurtainWall { .. }))
}
fn needs_lamp_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::Lamp { .. }))
}
fn needs_morph_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::Morph { .. }))
}
fn needs_grid_element_format(p: &Project) -> bool {
    p.elements.iter().any(|e| {
        matches!(&e.shape, crate::model::Shape::Drafting {spec}
        if matches!(spec.geometry, crate::drafting::DraftingGeometry::GridElement {..}))
    })
}
fn needs_spline_format(p: &Project) -> bool {
    p.elements.iter().any(|e| {
        matches!(&e.shape, crate::model::Shape::Drafting {spec}
        if matches!(spec.geometry, crate::drafting::DraftingGeometry::Spline {..}))
    })
}
fn needs_annotation_format(p: &Project) -> bool {
    p.elements.iter().any(|e| {
        matches!(&e.shape, crate::model::Shape::Drafting {spec}
        if matches!(spec.geometry, crate::drafting::DraftingGeometry::Annotation {..}))
    })
}
fn needs_railing_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::Railing { .. }))
}
fn needs_imported_surface_format(p: &Project) -> bool {
    p.surfaces.surfaces.iter().any(|s|s.imported.is_some()) || p.elements.iter().any(|e|matches!(&e.shape,crate::model::Shape::GsmObject { spec } if !spec.material_bindings.is_empty()))
}
fn needs_gsm_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::GsmObject { .. }))
}
fn native_version_without_gsm(p: &Project) -> u32 {
    if !p.script_records.is_empty() {
        44
    } else if needs_mass_surface_format(p) {
        43
    } else if needs_mass_deformation_format(p) {
        42
    } else if needs_cad_frame_format(p) {
        41
    } else if needs_image_resize_format(p) {
        40
    } else if needs_drafting_format(p) {
        39
    } else if !p.trace.is_empty() {
        38
    } else {
        native_version_without_trace(p)
    }
}
fn previous_native_version(p: &Project) -> u32 {
    if needs_linked_space_task_format(p) {
        33
    } else if needs_reviewed_parametric_inputs_format(p) {
        32
    } else if needs_object_creation_task_format(p) {
        31
    } else if needs_object_task_format(p) {
        30
    } else if needs_agent_reply_format(p) {
        29
    } else if needs_parametric_format(p) {
        28
    } else if !p.evidence.topics.is_empty() {
        26
    } else {
        if p.site.is_unknown()
            && p.program.is_empty()
            && p.evidence.is_empty()
            && p.rules.is_empty()
            && p.design_process.is_empty()
            && p.drawings.diagrams.is_empty()
            && p.drawings.reports.is_empty()
            && p.job_archive.is_empty()
            && !p
                .elements
                .iter()
                .any(|e| matches!(e.shape, crate::model::Shape::ConceptMass { .. }))
        {
            crate::precision::MODEL_SCHEMA_VERSION
        } else {
            native_version_without_topics(p)
        }
    }
}

pub fn new_document_identity() -> String {
    use sha2::{Digest, Sha256};
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let source = format!(
        "{}-{:?}-{}",
        std::process::id(),
        std::time::SystemTime::now(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    );
    format!("{:x}", Sha256::digest(source.as_bytes()))
}
pub fn valid_document_identity(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
/// Logical partitions reserved for the ADR-001 `.oa` container format.
/// `JsonFileStorage` stores `Manifest`, `EntitiesEcs` and `DesignIntent` in a
/// single atomic `.json` document today while keeping higher-level callers
/// decoupled from the concrete container format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StoragePartition {
    Manifest,
    EntitiesEcs,
    DesignIntent,
    BranchesAndDeltas,
    BlobsCas,
    RenderCache,
}

/// Complete document payload plus baseline and recovery metadata read from one
/// atomic disk pass.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedDocumentState {
    pub project: Project,
    pub version: FileVersion,
    pub identity: Option<String>,
    pub recovery_base: Option<String>,
}

/// Pure Rust persistence abstraction shared by desktop UI, CLI, recovery and
/// automation IPC. New features persist through this trait rather than writing
/// raw JSON paths directly.
pub trait ProjectStorage: Send + Sync {
    fn format_name(&self) -> &str;

    fn supported_partitions(&self) -> &'static [StoragePartition] {
        &[
            StoragePartition::Manifest,
            StoragePartition::EntitiesEcs,
            StoragePartition::DesignIntent,
        ]
    }

    fn supports_partition(&self, partition: StoragePartition) -> bool {
        self.supported_partitions().contains(&partition)
    }

    fn file_version(&self, path: &Path) -> Result<FileVersion, String>;

    fn load_document_state(&self, path: &Path) -> Result<LoadedDocumentState, String>;

    fn load_document(&self, path: &Path) -> Result<(Project, FileVersion, Option<String>), String> {
        self.load_document_state(path)
            .map(|state| (state.project, state.version, state.identity))
    }

    fn save_document(&self, project: &Project, path: &Path, id: &str) -> Result<(), String>;

    fn save_document_if_unchanged(
        &self,
        project: &Project,
        path: &Path,
        expected: &FileVersion,
        id: &str,
    ) -> Result<FileVersion, String>;

    fn save_recovery_document(
        &self,
        project: &Project,
        path: &Path,
        id: &str,
        base: Option<&str>,
    ) -> Result<(), String>;
}

/// Default `.json` implementation of [`ProjectStorage`]. Wraps [`JsonAdapter`],
/// exclusive temp-file + fsync + atomic rename, cooperative lock-file baseline
/// checks and the 1 GB `MAX_PROJECT_BYTES` cap with zero disk format change.
#[derive(Clone, Copy, Debug, Default)]
pub struct JsonFileStorage;

impl JsonFileStorage {
    pub const fn new() -> Self {
        Self
    }
}

impl ProjectStorage for JsonFileStorage {
    fn format_name(&self) -> &str {
        JsonAdapter.format_name()
    }

    fn file_version(&self, path: &Path) -> Result<FileVersion, String> {
        FileVersion::read(path)
    }

    fn load_document_state(&self, path: &Path) -> Result<LoadedDocumentState, String> {
        let (project, version, identity, recovery_base) = load_document_state_impl(path)?;
        Ok(LoadedDocumentState {
            project,
            version,
            identity,
            recovery_base,
        })
    }

    fn save_document(&self, project: &Project, path: &Path, id: &str) -> Result<(), String> {
        if !valid_document_identity(id) {
            return Err("Invalid document identity".into());
        }
        save_impl(project, path, Some(id), None)
    }

    fn save_document_if_unchanged(
        &self,
        project: &Project,
        path: &Path,
        expected: &FileVersion,
        id: &str,
    ) -> Result<FileVersion, String> {
        if !valid_document_identity(id) {
            return Err("Invalid document identity".into());
        }
        save_if_unchanged_impl(project, path, expected, Some(id))
    }

    fn save_recovery_document(
        &self,
        project: &Project,
        path: &Path,
        id: &str,
        base: Option<&str>,
    ) -> Result<(), String> {
        if !valid_document_identity(id) {
            return Err("Invalid document identity".into());
        }
        save_impl(project, path, Some(id), base)
    }
}

/// Default process-wide project storage backend (`.json` in v0.6.0).
pub fn default_storage() -> JsonFileStorage {
    JsonFileStorage::new()
}

pub fn save(p: &Project, path: &Path) -> Result<(), String> {
    save_impl(p, path, None, None)
}
pub fn save_document(p: &Project, path: &Path, id: &str) -> Result<(), String> {
    default_storage().save_document(p, path, id)
}
pub fn save_recovery_document(
    p: &Project,
    path: &Path,
    id: &str,
    base: Option<&str>,
) -> Result<(), String> {
    default_storage().save_recovery_document(p, path, id, base)
}
fn save_impl(
    p: &Project,
    path: &Path,
    document_id: Option<&str>,
    recovery_base: Option<&str>,
) -> Result<(), String> {
    if let Some(id) = document_id {
        p.job_archive.check_project(id)?;
    }
    p.validate()?;
    let mut portable = p.clone();
    if !p.drawings.pages.is_empty() || !p.drawings.cad_sources.is_empty() {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let assets_name = format!(
            "{}.assets",
            path.file_name()
                .ok_or("Invalid project path")?
                .to_string_lossy()
        );
        crate::cad_reference::portable(
            &mut portable.drawings,
            &parent.join(&assets_name),
            Path::new(&assets_name),
        )?;
        for page in &mut portable.drawings.pages {
            let bytes = crate::drawings::verified_bytes(page)?;
            let stored = crate::drawings::store(&bytes, &parent.join(&assets_name))?;
            page.path =
                Path::new(&assets_name).join(stored.file_name().ok_or("Invalid asset path")?);
        }
    }
    let mut bytes = JsonAdapter.export(&portable)?;
    if let Some(id) = document_id {
        let mut document: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        document["_openarchi_document_id"] = serde_json::json!(id);
        document["_openarchi_save_id"] = serde_json::json!(new_document_identity());
        if let Some(base) = recovery_base {
            document["_openarchi_recovery_base"] = serde_json::json!(base);
        }
        bytes = serde_json::to_vec_pretty(&document).map_err(|e| e.to_string())?;
    }
    if bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err("Project exceeds 1 GB limit".into());
    }
    let bytes = zstd::stream::encode_all(bytes.as_slice(), 3)
        .map_err(|error| format!("Project compression failed: {error}"))?;
    // Each writer owns an exclusively created file in the destination directory.
    // Never truncate a leftover file or follow a pre-existing temporary symlink.
    static NEXT_SAVE: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (tmp, mut file) = loop {
        let sequence = NEXT_SAVE.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(
            ".openarchi-save-{}-{sequence}.tmp",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => break (tmp, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    };
    let result = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.map_err(|error| error.to_string())
}
/// Exact on-disk byte baseline for cooperative conditional saves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersion(Option<[u8; 32]>);

impl FileVersion {
    pub fn token(&self) -> Option<String> {
        self.0
            .map(|hash| hash.iter().map(|byte| format!("{byte:02x}")).collect())
    }
    pub fn read(path: &Path) -> Result<Self, String> {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self(None)),
            Err(error) => return Err(error.to_string()),
        };
        let mut hash = Sha256::new();
        let mut buffer = [0u8; 8192];
        loop {
            let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        Ok(Self(Some(hash.finalize().into())))
    }
}

/// Serialize participating writers using the same target path, then reject a
/// stale byte baseline. Non-participating writers and path aliases are outside
/// this cooperative protocol. Keep the lock inode: unlinking it would let a new
/// writer acquire a different lock while another process still holds this one.
/// The existing unconditional save API deliberately remains unchanged.
pub fn save_if_unchanged(
    project: &Project,
    path: &Path,
    expected: &FileVersion,
) -> Result<FileVersion, String> {
    save_if_unchanged_impl(project, path, expected, None)
}
pub fn save_document_if_unchanged(
    project: &Project,
    path: &Path,
    expected: &FileVersion,
    id: &str,
) -> Result<FileVersion, String> {
    default_storage().save_document_if_unchanged(project, path, expected, id)
}
fn save_if_unchanged_impl(
    project: &Project,
    path: &Path,
    expected: &FileVersion,
    document_id: Option<&str>,
) -> Result<FileVersion, String> {
    let name = path.file_name().ok_or("Invalid project path")?;
    let mut lock_name = std::ffi::OsString::from(".");
    lock_name.push(name);
    lock_name.push(".openarchi-lock");
    let lock_path = path.with_file_name(lock_name);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(|error| error.to_string())?;
    lock.lock().map_err(|error| error.to_string())?;
    if &FileVersion::read(path)? != expected {
        return Err("Project file changed since its baseline was read".into());
    }
    save_impl(project, path, document_id, None)?;
    FileVersion::read(path)
}

pub fn load(path: &Path) -> Result<Project, String> {
    load_with_version(path).map(|(project, _)| project)
}

/// Bind the model and baseline to exactly the same bytes, not two disk reads.
pub fn load_with_version(path: &Path) -> Result<(Project, FileVersion), String> {
    load_document(path).map(|(project, version, _)| (project, version))
}
pub fn load_document(path: &Path) -> Result<(Project, FileVersion, Option<String>), String> {
    default_storage().load_document(path)
}
pub fn load_document_state(
    path: &Path,
) -> Result<(Project, FileVersion, Option<String>, Option<String>), String> {
    load_document_state_impl(path)
}
/// Read-only plaintext JSON view of a project, transparently decoding zstd.
pub fn load_json_value(path: &Path) -> Result<serde_json::Value, String> {
    let (bytes, _) = read_project_plaintext(path)?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn read_project_plaintext(path: &Path) -> Result<(Vec<u8>, FileVersion), String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    // Read one extra byte from the same handle to detect an over-limit stream
    // without unbounded consumption. Compressed files are smaller on disk, so
    // the plaintext cap is enforced again after optional zstd decoding.
    let mut raw_bytes = Vec::new();
    file.take(MAX_PROJECT_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|e| e.to_string())?;
    if raw_bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err("Project exceeds 1 GB limit".into());
    }
    let version = FileVersion(Some(Sha256::digest(&raw_bytes).into()));
    let bytes = if raw_bytes.starts_with(&ZSTD_MAGIC.to_le_bytes()) {
        decode_zstd_limited(&raw_bytes, MAX_PROJECT_BYTES)?
    } else {
        raw_bytes
    };
    if bytes.len() as u64 > MAX_PROJECT_BYTES {
        return Err("Project exceeds 1 GB limit".into());
    }
    Ok((bytes, version))
}

fn load_document_state_impl(
    path: &Path,
) -> Result<(Project, FileVersion, Option<String>, Option<String>), String> {
    let (bytes, version) = read_project_plaintext(path)?;
    let mut project = JsonAdapter.import(&bytes)?;
    let absolute = std::path::absolute(path).map_err(|e| e.to_string())?;
    for page in &mut project.drawings.pages {
        if page.path.is_relative() {
            page.path = absolute
                .parent()
                .ok_or("Invalid project path")?
                .join(&page.path);
        }
    }
    crate::cad_reference::restore(
        &mut project.drawings,
        absolute.parent().ok_or("Invalid project path")?,
    );
    #[derive(serde::Deserialize)]
    struct Header {
        #[serde(rename = "_openarchi_document_id")]
        id: Option<String>,
        #[serde(rename = "_openarchi_recovery_base")]
        recovery_base: Option<String>,
    }
    let header = serde_json::from_slice::<Header>(&bytes).map_err(|e| e.to_string())?;
    let identity = header.id.filter(|id| valid_document_identity(id));
    Ok((project, version, identity, header.recovery_base))
}

fn needs_solar_job_format(p: &Project) -> bool {
    p.job_archive
        .records()
        .iter()
        .any(|r| r.bundle.intent.input.solar.is_some())
}
fn needs_constraint_figure_format(p: &Project) -> bool {
    p.drawings.diagrams.iter().any(|f| {
        matches!(
            f.definition.presentation,
            crate::diagrams::Presentation::ConstraintOverlay
        )
    })
}
fn needs_deferred_choice_format(p: &Project) -> bool {
    p.design_process
        .decisions
        .iter()
        .any(|d| d.reason.trim().is_empty())
}
fn needs_manual_mass_task_format(p: &Project) -> bool {
    p.design_process
        .tasks
        .iter()
        .any(|t| t.is_mass() && t.intent.is_none())
}
fn needs_control_region_format(p: &Project) -> bool {
    let has = |c: &crate::constraints::Check| {
        c.definition.metric == crate::constraints::Metric::ReferenceControlRegionClearance
            || c.report.as_ref().is_some_and(|r| {
                r.input_definition.metric
                    == crate::constraints::Metric::ReferenceControlRegionClearance
            })
    };
    p.site.control_region.is_some()
        || p.rules.checks.iter().any(has)
        || p.drawings.diagrams.iter().any(|f| {
            f.snapshot
                .site
                .as_ref()
                .is_some_and(|s| s.context.control_region.is_some() || s.control_element.is_some())
                || (matches!(
                    f.definition.presentation,
                    crate::diagrams::Presentation::ConstraintOverlay
                ) && crate::diagrams::checks::Source::read(&f.snapshot)
                    .is_ok_and(|s| s.entries.iter().any(|e| has(&e.check))))
        })
}
fn needs_edge_check_format(p: &Project) -> bool {
    let has = |c: &crate::constraints::Check| {
        matches!(
            c.definition.metric,
            crate::constraints::Metric::ReferenceBoundaryEdgeClearance { .. }
        ) || c.report.as_ref().is_some_and(|r| {
            matches!(
                r.input_definition.metric,
                crate::constraints::Metric::ReferenceBoundaryEdgeClearance { .. }
            )
        })
    };
    p.rules.checks.iter().any(has)
        || p.drawings.diagrams.iter().any(|f| {
            matches!(
                f.definition.presentation,
                crate::diagrams::Presentation::ConstraintOverlay
            ) && crate::diagrams::checks::Source::read(&f.snapshot)
                .is_ok_and(|s| s.entries.iter().any(|e| has(&e.check)))
        })
}
fn native_version_without_checks(p: &Project) -> u32 {
    let has_masses = p.design_process.needs_mass_format()
        || p.elements
            .iter()
            .any(|e| matches!(e.shape, crate::model::Shape::ConceptMass { .. }));
    if crate::diagrams::needs_mass_space_figure_format(p) {
        18
    } else if crate::diagrams::needs_mass_space_format(p) {
        17
    } else if !p.drawings.reports.is_empty() {
        16
    } else if !p.job_archive.is_empty() {
        15
    } else if p
        .drawings
        .diagrams
        .iter()
        .any(|d| d.definition.presentation.is_site())
    {
        14
    } else if p
        .drawings
        .diagrams
        .iter()
        .any(|d| d.definition.presentation.is_axon())
    {
        13
    } else if p
        .drawings
        .diagrams
        .iter()
        .any(|d| !d.definition.presentation.is_default())
    {
        12
    } else if !p.drawings.diagrams.is_empty() {
        11
    } else if !p.design_process.updates.is_empty() {
        10
    } else if has_masses {
        9
    } else if !p.design_process.is_empty() {
        if p.design_process.needs_intent_format() {
            8
        } else {
            7
        }
    } else if !p.rules.is_empty() {
        6
    } else if !p.evidence.is_empty() {
        5
    } else if p.program.is_empty() {
        3
    } else {
        4
    }
}

fn native_version_without_topics(p: &Project) -> u32 {
    if needs_manual_mass_task_format(p) {
        25
    } else if needs_control_region_format(p) {
        24
    } else if needs_edge_check_format(p) {
        23
    } else if needs_deferred_choice_format(p) {
        22
    } else if needs_solar_job_format(p) {
        21
    } else if needs_constraint_figure_format(p) {
        20
    } else if !p.rules.checks.is_empty() {
        19
    } else {
        native_version_without_checks(p)
    }
}

fn needs_parametric_format(p: &Project) -> bool {
    p.design_process
        .tasks
        .iter()
        .any(|t| t.intent.as_ref().is_some_and(|v| v.parametric.is_some()))
        || p.design_process
            .updates
            .iter()
            .any(|r| r.parametric_parameters.is_some())
}

fn needs_parameter_state_format(p: &Project) -> bool {
    p.evidence.topics.iter().any(|t| {
        t.exchanges
            .iter()
            .any(|e| e.scope.parameter_input_sha256.is_some())
    }) || !p.design_process.parametric_states.is_empty()
        || p.design_process
            .updates
            .iter()
            .any(|r| r.parametric_parameters.is_some() && r.before_sha256 == r.after_sha256)
        || p.design_process.decisions.iter().any(|d| {
            d.comparison
                .candidates
                .iter()
                .any(|v| v.parametric_parameters.is_some())
        })
}
fn needs_reviewed_parametric_inputs_format(p: &Project) -> bool {
    p.design_process.updates.iter().any(|r| {
        r.sources.iter().any(|s| {
            matches!(
                s,
                crate::design_process::update::Source::ReviewedParametricDefinition { .. }
            )
        })
    }) || p.design_process.decisions.iter().any(|d| {
        d.comparison
            .candidates
            .iter()
            .any(|v| v.parametric_inputs.is_some())
    })
}

fn needs_agent_reply_format(p: &Project) -> bool {
    p.evidence
        .topics
        .iter()
        .any(|t| t.exchanges.iter().any(|e| e.reply.is_some()))
}

fn needs_object_task_format(p: &Project) -> bool {
    p.evidence
        .topics
        .iter()
        .any(|t| t.exchanges.iter().any(|e| e.assignment.is_some()))
}

fn needs_object_creation_task_format(p: &Project) -> bool {
    p.evidence
        .topics
        .iter()
        .flat_map(|t| &t.exchanges)
        .any(|e| {
            e.assignment.as_ref().is_some_and(|a| {
                matches!(
                    a.mode,
                    crate::evidence::topic_tasks::Mode::CreateTwoWing { .. }
                )
            })
        })
}

fn needs_linked_space_task_format(p: &Project) -> bool {
    p.evidence
        .topics
        .iter()
        .flat_map(|t| &t.exchanges)
        .any(|e| {
            e.assignment.as_ref().is_some_and(|a| {
                matches!(
                    a.mode,
                    crate::evidence::topic_tasks::Mode::CreateLinkedSpace { .. }
                )
            })
        })
}

fn needs_surface_format(p: &Project) -> bool {
    fn contains(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                (m.contains_key("outline") && m.contains_key("purpose"))
                    && m.get("surface").is_some_and(|v| {
                        matches!(
                            v.get("type").and_then(|v| v.as_str()),
                            Some("solid" | "surface")
                        )
                    })
                    || m.contains_key("drawing_scale")
                        && (m
                            .get("model_3d_style")
                            .is_some_and(|v| v.as_str().is_some_and(|v| v != "shaded_with_edges"))
                            || m.get("line_width_px")
                                .is_some_and(|v| v.as_u64().is_some_and(|v| v != 1)))
                    || m.values().any(contains)
            }
            serde_json::Value::Array(a) => a.iter().any(contains),
            _ => false,
        }
    }
    serde_json::to_value(p).is_ok_and(|v| contains(&v))
}

// Cover stored mass seeds as well as placed elements: older readers must not
// silently discard authored local edits from either location.
fn needs_mass_surface_format(p: &Project) -> bool {
    fn contains(v: &serde_json::Value) -> bool {
        match v {
            serde_json::Value::Object(m) => {
                (m.contains_key("outline") && m.get("polyhedron").is_some_and(|p| !p.is_null()))
                    || m.values().any(contains)
            }
            serde_json::Value::Array(a) => a.iter().any(contains),
            _ => false,
        }
    }
    serde_json::to_value(p).is_ok_and(|v| contains(&v))
}
fn needs_mass_deformation_format(p: &Project) -> bool {
    fn contains(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Object(map) => {
                (map.contains_key("outline")
                    && map.contains_key("height")
                    && map
                        .get("deformation")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|a| !a.is_empty()))
                    || map.values().any(contains)
            }
            serde_json::Value::Array(values) => values.iter().any(contains),
            _ => false,
        }
    }
    serde_json::to_value(p).is_ok_and(|v| contains(&v))
}
fn needs_mass_arc_format(p: &Project) -> bool {
    p.elements.iter().any(|e| {
        matches!(&e.shape, crate::model::Shape::ConceptMass { spec }
        if !spec.arcs.is_empty() || !spec.hole_arcs.is_empty())
    })
}

fn needs_drafting_format(p: &Project) -> bool {
    p.elements
        .iter()
        .any(|e| matches!(e.shape, crate::model::Shape::Drafting { .. }))
}

fn needs_cad_frame_format(p: &Project) -> bool {
    p.drawings.cad_underlays.iter().any(|u| u.frame.is_some())
}

fn needs_image_resize_format(p: &Project) -> bool {
    p.drawings
        .pages
        .iter()
        .any(|page| page.display_scale != [1., 1.])
}

fn native_version_without_trace(p: &Project) -> u32 {
    if needs_mass_arc_format(p) {
        37
    } else if crate::cad_reference::needs_extended_format(&p.drawings) {
        36
    } else if !p.drawings.cad_sources.is_empty() {
        35
    } else if needs_surface_format(p) {
        34
    } else {
        previous_native_version(p)
    }
}

#[cfg(test)]
mod project_size_limit_tests {
    use super::*;
    use std::io::Write;
    use std::sync::Mutex;

    static HEAVY_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn test_path(name: &str) -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        std::env::temp_dir().join(format!(
            "openarchi-storage-{name}-{}-{}.openarchi.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn write_zstd_spaces(path: &std::path::Path, total: u64) {
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = zstd::stream::write::Encoder::new(file, 3).unwrap();
        let chunk = vec![b' '; 1024 * 1024];
        let mut remaining = total;
        while remaining > 0 {
            let take = remaining.min(chunk.len() as u64) as usize;
            encoder.write_all(&chunk[..take]).unwrap();
            remaining -= take as u64;
        }
        encoder.finish().unwrap();
    }

    #[test]
    fn project_byte_limit_rejects_one_byte_over_with_shared_message() {
        assert!(bounded_project_bytes_with_limit(vec![b' '; 16], 16).is_ok());
        assert_eq!(
            bounded_project_bytes_with_limit(vec![b' '; 17], 16).unwrap_err(),
            "Project exceeds 1 GB limit"
        );
        assert_eq!(MAX_PROJECT_BYTES, 1024 * 1024 * 1024);
    }

    #[test]
    fn zstd_roundtrip_preserves_project_above_old_256mb_limit() {
        let _guard = HEAVY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = test_path("roundtrip");
        let mut project = Project::default();
        project.name = "x".repeat(350_000_000);
        save(&project, &path).unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(raw.starts_with(&ZSTD_MAGIC.to_le_bytes()));
        assert!(
            raw.len() < 10_000_000,
            "repetitive plaintext should compress strongly, got {} bytes",
            raw.len()
        );
        let loaded = load(&path).unwrap();
        assert_eq!(loaded, project);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn legacy_plaintext_project_loads() {
        let path = test_path("legacy");
        let project = Project::default();
        let plaintext = JsonAdapter.export(&project).unwrap();
        assert!(!plaintext.starts_with(&ZSTD_MAGIC.to_le_bytes()));
        std::fs::write(&path, &plaintext).unwrap();
        let loaded = load(&path).unwrap();
        assert_eq!(loaded, project);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn decompressed_plaintext_over_1gb_is_rejected() {
        let _guard = HEAVY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = test_path("overlimit");
        write_zstd_spaces(&path, MAX_PROJECT_BYTES + 1);
        let error = load(&path).unwrap_err();
        assert_eq!(error, "Project exceeds 1 GB limit");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn zstd_compressed_bomb_is_truncated_without_oom() {
        let _guard = HEAVY_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = test_path("bomb");
        write_zstd_spaces(&path, MAX_PROJECT_BYTES * 4);
        let metadata = std::fs::metadata(&path).unwrap();
        assert!(
            metadata.len() < 1_000_000,
            "bomb fixture should be tiny on disk, got {} bytes",
            metadata.len()
        );
        let error = load(&path).unwrap_err();
        assert_eq!(error, "Project exceeds 1 GB limit");
        let _ = std::fs::remove_file(&path);
    }
}
