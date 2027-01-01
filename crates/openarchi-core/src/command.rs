//! Typed model commands and reversible diffs.
//!
//! An edit is recorded as a [`CommandRecord`] containing the requested
//! command, its inverse and an exact [`ProjectDelta`]. The delta keeps only
//! changed elements and project headers, so undo history no longer clones the
//! whole project for every edit.

use crate::{
    grids::GridSettings,
    guides::{GuideSettings, PersistentGuide},
    layers::LayerDocument,
    model::{Element, Point, Project, Story},
    view_settings::{DesignOptions, PlanOptions},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// One element's before/after state inside a [`ProjectDelta`].
#[derive(Clone, Debug, PartialEq)]
pub struct ElementEdit {
    pub id: u64,
    pub before_index: Option<usize>,
    pub before: Option<Element>,
    pub after_index: Option<usize>,
    pub after: Option<Element>,
}

/// Project fields outside `elements`, captured only when they change.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectHeader {
    pub gsm_libraries: Vec<crate::gsm::catalog::Registration>,
    pub script_records: Vec<crate::scripting::Record>,
    // job_archive is immutable operation evidence, deliberately outside model
    // Undo/Redo headers. Restoring geometry must not delete saved job receipts.
    pub design_process: crate::design_process::Journal,
    pub evidence: crate::evidence::EvidenceRegister,
    pub rules: crate::rules::RuleBook,
    pub program: crate::program::Program,
    pub program_graph: crate::program::ProgramGraph,
    pub design_locks: crate::governance::DesignLockSet,
    pub site: crate::site::SiteContext,
    pub site_constraints: Option<crate::site::SiteConstraints>,
    pub drawings: crate::drawings::DrawingDocument,
    pub edit_state: crate::editing::EditState,
    pub schema_version: u32,
    pub name: String,
    pub next_id: u64,
    pub stories: Vec<Story>,
    pub guides: Vec<PersistentGuide>,
    pub grid_settings: GridSettings,
    pub guide_settings: GuideSettings,
    pub plan_options: PlanOptions,
    pub design_options: DesignOptions,
    pub layers: LayerDocument,
    pub surfaces: crate::surfaces::SurfaceLibrary,
    pub transfer_settings: crate::transfer::TransferSettings,
    pub schedules: Vec<crate::schedule::ScheduleDefinition>,
}

impl ProjectHeader {
    pub fn capture(project: &Project) -> Self {
        let Project {
            elements: _,
            job_archive: _,
            trace: _,
            ifc_semantics: _,
            ifc_brep_display: _,
            gsm_libraries,
            script_records,
            design_process,
            evidence,
            rules,
            program,
            program_graph,
            design_locks,
            site,
            site_constraints,
            drawings,
            edit_state,
            schema_version,
            name,
            next_id,
            stories,
            guides,
            grid_settings,
            guide_settings,
            plan_options,
            design_options,
            layers,
            surfaces,
            transfer_settings,
            schedules,
        } = project;
        Self {
            gsm_libraries: gsm_libraries.clone(),
            script_records: script_records.clone(),
            design_process: design_process.clone(),
            evidence: evidence.clone(),
            rules: rules.clone(),
            site: site.clone(),
            site_constraints: site_constraints.clone(),
            program: program.clone(),
            program_graph: program_graph.clone(),
            design_locks: design_locks.clone(),
            drawings: drawings.clone(),
            edit_state: edit_state.clone(),
            schema_version: *schema_version,
            name: name.clone(),
            next_id: *next_id,
            stories: stories.clone(),
            guides: guides.clone(),
            grid_settings: grid_settings.clone(),
            guide_settings: guide_settings.clone(),
            plan_options: plan_options.clone(),
            design_options: design_options.clone(),
            layers: layers.clone(),
            surfaces: surfaces.clone(),
            transfer_settings: transfer_settings.clone(),
            schedules: schedules.clone(),
        }
    }

    fn restore(&self, project: &mut Project) {
        let Self {
            gsm_libraries,
            script_records,
            design_process,
            evidence,
            rules,
            program,
            program_graph,
            design_locks,
            site,
            site_constraints,
            drawings,
            edit_state,
            schema_version,
            name,
            next_id,
            stories,
            guides,
            grid_settings,
            guide_settings,
            plan_options,
            design_options,
            layers,
            surfaces,
            transfer_settings,
            schedules,
        } = self;
        project.gsm_libraries.clone_from(gsm_libraries);
        project.script_records.clone_from(script_records);
        project.design_process.clone_from(design_process);
        project.evidence.clone_from(evidence);
        project.rules.clone_from(rules);
        project.site.clone_from(site);
        project.site_constraints.clone_from(site_constraints);
        project.program.clone_from(program);
        project.program_graph.clone_from(program_graph);
        project.design_locks.clone_from(design_locks);
        project.drawings.clone_from(drawings);
        project.edit_state = edit_state.clone();
        project.schema_version = *schema_version;
        project.name.clone_from(name);
        project.next_id = *next_id;
        project.stories.clone_from(stories);
        project.guides.clone_from(guides);
        project.grid_settings.clone_from(grid_settings);
        project.guide_settings.clone_from(guide_settings);
        project.plan_options.clone_from(plan_options);
        project.design_options.clone_from(design_options);
        project.layers.clone_from(layers);
        project.surfaces.clone_from(surfaces);
        project.transfer_settings.clone_from(transfer_settings);
        project.schedules.clone_from(schedules);
    }

    fn changed(before: &Project, after: &Project) -> bool {
        // elements are diffed via ElementEdit; job_archive and trace stay outside undo history.
        let Project {
            elements: _,
            job_archive: _,
            trace: _,
            ifc_semantics: _,
            ifc_brep_display: _,
            gsm_libraries: b_gsm_libraries,
            script_records: b_script_records,
            design_process: b_design_process,
            evidence: b_evidence,
            rules: b_rules,
            program: b_program,
            program_graph: b_program_graph,
            design_locks: b_design_locks,
            site: b_site,
            site_constraints: b_site_constraints,
            drawings: b_drawings,
            edit_state: b_edit_state,
            schema_version: b_schema_version,
            name: b_name,
            next_id: b_next_id,
            stories: b_stories,
            guides: b_guides,
            grid_settings: b_grid_settings,
            guide_settings: b_guide_settings,
            plan_options: b_plan_options,
            design_options: b_design_options,
            layers: b_layers,
            surfaces: b_surfaces,
            transfer_settings: b_transfer_settings,
            schedules: b_schedules,
        } = before;
        let Project {
            elements: _,
            job_archive: _,
            trace: _,
            ifc_semantics: _,
            ifc_brep_display: _,
            gsm_libraries: a_gsm_libraries,
            script_records: a_script_records,
            design_process: a_design_process,
            evidence: a_evidence,
            rules: a_rules,
            program: a_program,
            program_graph: a_program_graph,
            design_locks: a_design_locks,
            site: a_site,
            site_constraints: a_site_constraints,
            drawings: a_drawings,
            edit_state: a_edit_state,
            schema_version: a_schema_version,
            name: a_name,
            next_id: a_next_id,
            stories: a_stories,
            guides: a_guides,
            grid_settings: a_grid_settings,
            guide_settings: a_guide_settings,
            plan_options: a_plan_options,
            design_options: a_design_options,
            layers: a_layers,
            surfaces: a_surfaces,
            transfer_settings: a_transfer_settings,
            schedules: a_schedules,
        } = after;
        b_gsm_libraries != a_gsm_libraries
            || b_script_records != a_script_records
            || b_design_process != a_design_process
            || b_rules != a_rules
            || b_evidence != a_evidence
            || b_program != a_program
            || b_program_graph != a_program_graph
            || b_design_locks != a_design_locks
            || b_site != a_site
            || b_site_constraints != a_site_constraints
            || b_drawings != a_drawings
            || b_edit_state != a_edit_state
            || b_schema_version != a_schema_version
            || b_name != a_name
            || b_next_id != a_next_id
            || b_stories != a_stories
            || b_guides != a_guides
            || b_grid_settings != a_grid_settings
            || b_guide_settings != a_guide_settings
            || b_plan_options != a_plan_options
            || b_design_options != a_design_options
            || b_layers != a_layers
            || b_surfaces != a_surfaces
            || b_transfer_settings != a_transfer_settings
            || b_schedules != a_schedules
    }
}

/// Minimal reversible difference between two project states.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectDelta {
    pub elements: Vec<ElementEdit>,
    /// Full id order is stored only when the relative order of surviving
    /// elements changed; ordinary add/remove/update edits rely on indices.
    pub before_order: Option<Arc<Vec<u64>>>,
    pub after_order: Option<Arc<Vec<u64>>>,
    pub before_header: Option<Box<ProjectHeader>>,
    pub after_header: Option<Box<ProjectHeader>>,
}

impl ProjectDelta {
    pub fn between(before: &Project, after: &Project) -> Self {
        let mut delta = Self::default();
        if ProjectHeader::changed(before, after) {
            delta.before_header = Some(Box::new(ProjectHeader::capture(before)));
            delta.after_header = Some(Box::new(ProjectHeader::capture(after)));
        }

        let before_positions: HashMap<u64, usize> = before
            .elements
            .iter()
            .enumerate()
            .map(|(index, element)| (element.id, index))
            .collect();
        let after_positions: HashMap<u64, usize> = after
            .elements
            .iter()
            .enumerate()
            .map(|(index, element)| (element.id, index))
            .collect();

        for element in &before.elements {
            match after_positions.get(&element.id) {
                Some(&after_index) => {
                    let after_element = &after.elements[after_index];
                    if after_element != element {
                        delta.elements.push(ElementEdit {
                            id: element.id,
                            before_index: before_positions.get(&element.id).copied(),
                            before: Some(element.clone()),
                            after_index: Some(after_index),
                            after: Some(after_element.clone()),
                        });
                    }
                }
                None => {
                    delta.elements.push(ElementEdit {
                        id: element.id,
                        before_index: before_positions.get(&element.id).copied(),
                        before: Some(element.clone()),
                        after_index: None,
                        after: None,
                    });
                }
            }
        }
        for (after_index, element) in after.elements.iter().enumerate() {
            if !before_positions.contains_key(&element.id) {
                delta.elements.push(ElementEdit {
                    id: element.id,
                    before_index: None,
                    before: None,
                    after_index: Some(after_index),
                    after: Some(element.clone()),
                });
            }
        }

        let before_survivors: Vec<u64> = before
            .elements
            .iter()
            .map(|element| element.id)
            .filter(|id| after_positions.contains_key(id))
            .collect();
        let after_survivors: Vec<u64> = after
            .elements
            .iter()
            .map(|element| element.id)
            .filter(|id| before_positions.contains_key(id))
            .collect();
        if before_survivors != after_survivors {
            delta.before_order = Some(Arc::new(
                before.elements.iter().map(|element| element.id).collect(),
            ));
            delta.after_order = Some(Arc::new(
                after.elements.iter().map(|element| element.id).collect(),
            ));
        }

        delta
    }

    pub fn is_empty(&self) -> bool {
        self.elements.is_empty() && self.before_order.is_none() && self.before_header.is_none()
    }

    pub fn affected_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self.elements.iter().map(|edit| edit.id).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Number of element copies retained by this delta. Used by the
    /// performance baseline to show history growth is proportional to edits.
    pub fn retained_element_snapshots(&self) -> usize {
        self.elements
            .iter()
            .map(|edit| usize::from(edit.before.is_some()) + usize::from(edit.after.is_some()))
            .sum()
    }

    /// Restore the state before this delta.
    pub fn revert(&self, project: &mut Project) {
        self.apply(project, false, false);
    }

    /// Re-apply the state after this delta.
    pub fn replay(&self, project: &mut Project) {
        self.apply(project, true, false);
    }

    pub fn undo_preserving_design_history(&self, project: &mut Project) {
        self.apply(project, false, true);
    }
    pub fn redo_preserving_design_history(&self, project: &mut Project) {
        self.apply(project, true, true);
    }
    fn apply(&self, project: &mut Project, forward: bool, preserve_design_history: bool) {
        let header = if forward {
            self.after_header.as_deref()
        } else {
            self.before_header.as_deref()
        };
        if let Some(header) = header {
            if preserve_design_history {
                let history = crate::design_process::Journal::restore_with_history(
                    &header.design_process,
                    &project.design_process,
                );
                header.restore(project);
                project.design_process = history;
            } else {
                header.restore(project);
            }
        }
        if self.elements.is_empty() {
            if let Some(order) = self.order(forward) {
                reorder(&mut project.elements, order);
            }
            return;
        }

        let removed: HashSet<u64> = self
            .elements
            .iter()
            .filter(|edit| {
                if forward {
                    edit.after.is_none()
                } else {
                    edit.before.is_none()
                }
            })
            .map(|edit| edit.id)
            .collect();
        let mut elements = std::mem::take(&mut project.elements);
        elements.retain(|element| !removed.contains(&element.id));
        let mut positions: HashMap<u64, usize> = elements
            .iter()
            .enumerate()
            .map(|(index, element)| (element.id, index))
            .collect();
        let mut inserts: Vec<(usize, Element)> = Vec::new();
        for edit in &self.elements {
            let (target, target_index) = if forward {
                (edit.after.as_ref(), edit.after_index)
            } else {
                (edit.before.as_ref(), edit.before_index)
            };
            let Some(target) = target else { continue };
            if let Some(&index) = positions.get(&edit.id) {
                elements[index] = target.clone();
            } else {
                inserts.push((target_index.unwrap_or(elements.len()), target.clone()));
            }
        }
        inserts.sort_by_key(|(index, _)| *index);
        for (index, element) in inserts {
            let index = index.min(elements.len());
            positions.insert(element.id, index);
            elements.insert(index, element);
        }
        project.elements = elements;
        if let Some(order) = self.order(forward) {
            reorder(&mut project.elements, order);
        }
    }

    fn order(&self, forward: bool) -> Option<&Arc<Vec<u64>>> {
        if forward {
            self.after_order.as_ref()
        } else {
            self.before_order.as_ref()
        }
    }
}

fn reorder(elements: &mut [Element], order: &[u64]) {
    let rank: HashMap<u64, usize> = order
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    elements.sort_by_key(|element| rank.get(&element.id).copied().unwrap_or(usize::MAX));
}

/// One user-level model command. `ChangeSet` is reserved for existing complex
/// edits that are migrated over time; its exact payload lives in the record.
#[derive(Clone, Debug, PartialEq)]
pub enum ModelCommand {
    SetGsmLibraries {
        sources: Vec<crate::gsm::catalog::Registration>,
    },
    ScriptRecord {
        record: crate::scripting::Record,
    },
    PatchSpatialElement {
        id: u64,
        patch: crate::spatial_edit::SpatialPatch,
    },
    Constraint {
        edit: crate::constraints::Edit,
    },
    MassSpaces {
        edit: crate::mass_spaces::Edit,
    },
    DesignProcess {
        edit: crate::design_process::Edit,
    },
    Rules {
        edit: crate::rules::RuleEdit,
    },
    Evidence {
        edit: crate::evidence::EvidenceEdit,
    },
    Terrain {
        edit: crate::site::terrain::Edit,
    },
    Program {
        edit: crate::program::ProgramEdit,
    },
    SetProgramGraph {
        graph: crate::program::ProgramGraph,
    },
    SetDesignLocks {
        locks: crate::governance::DesignLockSet,
    },
    ApplySiteBoundary {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteBoundary,
    ApplySiteControlRegion {
        proposal: crate::site::boundary::BoundaryProposal,
    },
    DetachSiteControlRegion,
    SetSiteContext {
        context: crate::site::SiteContext,
    },
    SetSiteConstraints {
        constraints: Option<crate::site::SiteConstraints>,
    },
    /// Absolute elevation of an existing story; element offsets remain relative.
    SetStoryElevation {
        story: u32,
        elevation: f64,
    },
    AddStory {
        name: String,
        elevation: f64,
    },
    External(crate::external::ReferenceEdit),
    Diagram {
        edit: crate::diagrams::Edit,
    },
    Publication {
        edit: crate::publication::Edit,
    },
    Camera {
        edit: crate::viewpoints::CameraEdit,
    },
    ViewpointExt {
        edit: crate::viewpoint_projections::ViewpointEdit,
    },
    PlacedDrawing {
        edit: crate::drawing_instance::DrawingEdit,
    },
    SetLayers {
        document: crate::layers::LayerDocument,
    },
    SetSurfaces {
        library: crate::surfaces::SurfaceLibrary,
    },
    /// Saved interactive schedule definitions; rows are derived queries.
    SetSchedules {
        schedules: Vec<crate::schedule::ScheduleDefinition>,
    },
    SetDrawings {
        document: crate::drawings::DrawingDocument,
    },
    CadEdit {
        edit: crate::cad_edit::CadEdit,
    },
    AddElement {
        element: Element,
    },
    /// Append one validated batch and optionally group it in the same transaction.
    AddElements {
        elements: Vec<Element>,
        group: bool,
    },
    RemoveElements {
        ids: Vec<u64>,
    },
    RestoreElements {
        elements: Vec<(usize, Element)>,
    },
    UpdateElement {
        element: Element,
    },
    MoveElements {
        ids: Vec<u64>,
        offset: Point,
    },
    SetOptions {
        plan: Option<PlanOptions>,
        design: Option<DesignOptions>,
        guide: Option<GuideSettings>,
        grid: Option<GridSettings>,
    },
    ChangeSet,
}

/// A command together with its inverse and the exact delta used by undo/redo.
#[derive(Clone, Debug)]
pub struct CommandRecord {
    pub command: ModelCommand,
    pub inverse: ModelCommand,
    pub delta: ProjectDelta,
}

impl CommandRecord {
    pub fn new(command: ModelCommand, inverse: ModelCommand, delta: ProjectDelta) -> Self {
        Self {
            command,
            inverse,
            delta,
        }
    }

    pub fn affected_ids(&self) -> Vec<u64> {
        self.delta.affected_ids()
    }

    pub fn retained_element_snapshots(&self) -> usize {
        self.delta.retained_element_snapshots()
    }

    pub fn from_delta(delta: ProjectDelta) -> Self {
        Self {
            command: ModelCommand::ChangeSet,
            inverse: ModelCommand::ChangeSet,
            delta,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Material, Shape};

    fn project_with_walls(count: usize) -> Project {
        let mut project = Project::default();
        for index in 0..count {
            project.add(
                0,
                Material::Plaster,
                Shape::Wall {
                    start: Point::new((index as f64).into(), 0.),
                    end: Point::new((index as f64 + 1.).into(), 0.),
                    thickness: 0.2,
                    height: 3.,
                },
            );
        }
        project
    }

    #[test]
    fn delta_roundtrip_restores_elements_and_headers() {
        let before = project_with_walls(3);
        let mut after = before.clone();
        after.elements[1].translate(Point::new(2., 1.));
        after.elements.remove(0);
        after.guides.push(PersistentGuide {
            story: 0,
            primitive: crate::guides::GuidePrimitive::Circle {
                center: Point::new(1., 1.),
                radius: 2.,
            },
        });
        let delta = ProjectDelta::between(&before, &after);
        assert_eq!(delta.affected_ids(), vec![1, 2]);

        let mut state = after.clone();
        delta.revert(&mut state);
        assert_eq!(state, before);
        delta.replay(&mut state);
        assert_eq!(state, after);
    }

    #[test]
    fn delta_is_proportional_to_changed_elements() {
        let before = project_with_walls(10_000);
        let mut after = before.clone();
        after.elements[4_321].translate(Point::new(1., 0.));
        let delta = ProjectDelta::between(&before, &after);
        assert_eq!(delta.elements.len(), 1);
        let mut state = after.clone();
        delta.revert(&mut state);
        assert_eq!(state, before);
    }

    #[test]
    fn unchanged_projects_produce_an_empty_delta() {
        let project = project_with_walls(4);
        let delta = ProjectDelta::between(&project, &project.clone());
        assert!(delta.is_empty());
    }
}
