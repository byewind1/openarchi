//! OpenArchi desktop shell (egui/eframe) plus re-exports of the GUI-free kernel.
//!
//! The kernel lives in the `openarchi-core` crate; this package re-exports
//! its modules at the crate root so existing desktop code keeps using
//! `crate::<module>` paths, and adds the windowing/render/presentation layer.

pub mod app;
pub mod cursor;
pub mod fonts;
pub mod render;
pub mod transfer_cursor;
pub mod wall_ui;
pub mod workbench_shortcuts;

pub use openarchi_core::{
    annotation, application_host, automation, automation_change, automation_ipc,
    automation_journal, automation_registry, automation_transport, beam, beam_creation,
    beam_geometry, branch_store, bundled_font, cad_edit, cad_explode, cad_frame, cad_reference,
    column, column_clip, column_geometry, column_inclination, column_plan, command, concept_mass,
    constraints, corner_window, creation_input, curtain_wall, cutaway, cutaway_display,
    cutaway_geometry, cutaway_view, derivation_cache, derived_geometry, derived_queries,
    design_process, diagrams, display_order, distance_guides, drafting, drawing_input,
    drawing_instance, drawings, dxf, editing, editor, element_settings, evidence, external, figure,
    figure_admission, figure_api, geometry, geometry_validation, grid_element, grids, gsm, guides,
    ifc_brep_display, ifc_export, ifc_import, ifc_semantic, lamp, layers, localization,
    mass_spaces, measurement, mesh_element, model, model_audit, model_service, morph,
    opening_geometry, opening_joinery, planar_partition, platform, plugins, polyline_edit,
    polyline_geometry, precision, precision_input, program, project_repository, publication,
    publication_api, railing, ramp, ramp_geometry, recovery, reshape, roof, roof_contour,
    roof_creation, roof_geometry, rules, runtime_temp, schedule, screen_selection, scripting,
    shell_element, site, skylight, slab_creation, slab_geometry, sloped_prism, solar,
    source_archive, source_document, spatial_edit, spline, stair_geometry, stairs, storage,
    surface_selection, surfaces, trace, trace_document, transfer, view_settings, view_snapshot,
    viewpoint_api, viewpoint_projections, viewpoints, void_opening, wall, wall_end, wall_geometry,
    wall_solid, workbench, worksheet, zones,
};
