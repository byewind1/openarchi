//! OpenArchi GUI-free kernel.
//!
//! This crate owns the model, editing, automation, storage and publication
//! logic. It must never depend on a windowing/GPU toolkit (no egui/eframe/
//! wgpu/rfd/objc2/accesskit). The desktop shell (`atelier-bim`) re-exports
//! these modules and adds the egui/eframe presentation layer.

pub mod annotation;
pub mod beam;
pub mod beam_creation;
pub mod beam_geometry;
pub mod bundled_font;
pub mod column;
pub mod column_clip;
pub mod column_geometry;
pub mod column_inclination;
pub mod column_plan;
pub mod command;
pub mod corner_window;
pub mod creation_input;
pub mod curtain_wall;
pub mod cutaway;
pub mod cutaway_display;
pub mod cutaway_geometry;
pub mod cutaway_view;
pub mod derived_geometry;
pub mod display_order;
pub mod drawing_input;
pub mod drawing_instance;
pub mod editing;
pub mod editor;
pub mod figure;
pub mod figure_admission;
pub mod figure_api;
pub mod geometry;
pub mod grid_element;
pub mod grids;
pub mod gsm;
pub mod ifc_brep_display;
pub mod ifc_export;
pub mod ifc_import;
pub mod ifc_semantic;
pub mod lamp;
pub mod layers;
pub mod localization;
pub mod measurement;
pub mod mesh_element;
pub mod model;
pub mod model_audit;
pub mod model_service;
pub mod morph;
pub mod opening_geometry;
pub mod planar_partition;
pub mod platform;
pub mod precision;
pub mod precision_input;
pub mod railing;
pub mod ramp;
pub mod ramp_geometry;
pub mod receipt;
pub mod recovery;
pub mod roof;
pub mod roof_contour;
pub mod roof_creation;
pub mod roof_geometry;
pub mod runtime_temp;
pub mod schedule;
pub mod shell_element;
pub mod skp_import;
pub mod skylight;
pub mod slab_creation;
pub mod slab_geometry;
pub mod sloped_prism;
pub mod spatial_edit;
pub mod spline;
pub mod stairs;
pub mod storage;
pub mod surfaces;
pub mod trace;
pub mod trace_document;
pub mod transfer;
pub mod view_settings;
pub mod view_snapshot;
pub mod viewpoint_api;
pub mod viewpoint_projections;
pub mod viewpoints;
pub mod void_opening;
pub mod wall;
pub mod wall_end;

pub mod cad_edit;
pub mod cad_explode;
pub mod cad_frame;
pub mod cad_reference;
pub mod diagrams;
pub mod distance_guides;
pub mod drawings;
pub mod guides;
pub mod publication;
pub mod publication_api;
pub mod worksheet;

pub mod reshape;

pub mod wall_geometry;
pub mod wall_join2d;
pub mod wall_solid;

pub mod polyline_edit;

pub mod external;

pub mod drafting;
pub mod dxf;

pub mod stair_geometry;

pub mod polyline_geometry;

pub mod geometry_validation;

pub mod derivation_cache;

pub mod derived_queries;

pub mod automation;
pub mod automation_change;
pub mod automation_ipc;
pub mod automation_journal;
pub mod automation_registry;

pub mod opening_joinery;

pub mod zones;

pub mod application_host;
pub mod workbench;

pub mod evidence;
pub mod program;
pub mod project_repository;
pub mod source_archive;
pub mod source_document;

pub mod site;

pub mod rules;

pub mod design_process;

pub mod concept_mass;

pub mod plugins;

pub mod mass_spaces;

pub mod constraints;

pub mod screen_selection;
pub mod solar;

pub mod element_settings;

pub mod scripting;

pub mod surface_selection;

// Reserved for Wave 1. Placeholder modules only; no business logic yet.
pub mod automation_transport;
pub mod branch_store;

// Direction 7 Wave 0 governance base; `design_brief` and `control_pack` are
// zero-conflict placeholders reserved for the P7-A and P7-C Wave 1 tracks.
pub mod control_pack;
pub mod design_brief;
pub mod governance;
pub mod oadp;
