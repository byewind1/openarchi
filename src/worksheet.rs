//! Independent worksheet edits over DrawingDocument. The host owns commits,
//! project identity, revisions and history; this module only plans a draft.
use crate::{
    drawings::{DrawingDocument, Worksheet},
    model::Project,
    trace::TraceReference,
    trace_document::TraceView,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorksheetEdit {
    Create {
        name: String,
    },
    Rename {
        id: u64,
        expected_name: String,
        name: String,
    },
    Remove {
        id: u64,
        expected_name: String,
    },
}
pub use WorksheetEdit as Edit;

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        return Err("WORKSHEET_INVALID_NAME: use a nonblank name of at most 256 UTF-8 bytes without control characters".into());
    }
    Ok(())
}

/// UI and remote command callers share this planner. Create/rename return the
/// worksheet ID; remove returns None. No active view is changed implicitly.
pub fn plan(project: &Project, edit: &Edit) -> Result<(DrawingDocument, Option<u64>), String> {
    plan_document(project, &project.drawings, edit)
}

/// Compose only worksheet edits over a transaction-local drawing draft. Other
/// model edits must not share this batch because references come from Project.
pub(crate) fn plan_document(
    project: &Project,
    document: &DrawingDocument,
    edit: &Edit,
) -> Result<(DrawingDocument, Option<u64>), String> {
    let mut result = document.clone();
    let id = match edit {
        Edit::Create { name } => {
            validate_name(name)?;
            let id = result.next_id()?;
            result.worksheets.push(Worksheet {
                id,
                name: name.clone(),
            });
            Some(id)
        }
        Edit::Rename {
            id,
            expected_name,
            name,
        } => {
            validate_name(name)?;
            let sheet = result
                .worksheets
                .iter_mut()
                .find(|w| w.id == *id)
                .ok_or("WORKSHEET_NOT_FOUND: expected an independent worksheet ID")?;
            if &sheet.name != expected_name {
                return Err(
                    "WORKSHEET_NAME_CONFLICT: worksheet name changed after it was read".into(),
                );
            }
            sheet.name = name.clone();
            Some(*id)
        }
        Edit::Remove { id, expected_name } => {
            let sheet = result
                .worksheets
                .iter()
                .find(|w| w.id == *id)
                .ok_or("WORKSHEET_NOT_FOUND: expected an independent worksheet ID")?;
            if &sheet.name != expected_name {
                return Err(
                    "WORKSHEET_NAME_CONFLICT: worksheet name changed after it was read".into(),
                );
            }
            if project.plan_options.active_worksheet == Some(*id) {
                return Err("WORKSHEET_ACTIVE: leave the worksheet before removing it".into());
            }
            let reference = TraceReference::Worksheet(*id);
            let view = TraceView::Worksheet(*id);
            if project.elements.iter().any(|e| e.worksheet == Some(*id))
                || result.cad_underlays.iter().any(|u| u.worksheet == *id)
                || result.pages.iter().any(|p| {
                    p.placement
                        .as_ref()
                        .is_some_and(|p| p.worksheet == Some(*id))
                })
                || result
                    .reference_instances
                    .iter()
                    .any(|r| r.placement.worksheet == Some(*id))
                || result
                    .publication
                    .views
                    .iter()
                    .any(|v| v.worksheet == Some(*id))
                || project.trace.active_view == view
                || project.trace.recent.contains(&reference)
                || project
                    .trace
                    .windows
                    .iter()
                    .any(|w| w.view == view || w.settings.reference == reference)
            {
                return Err("WORKSHEET_REFERENCED: elements, drawings, saved views or Trace still reference this worksheet".into());
            }
            result.worksheets.retain(|w| w.id != *id);
            None
        }
    };
    result.validate(&project.stories)?;
    Ok((result, id))
}
