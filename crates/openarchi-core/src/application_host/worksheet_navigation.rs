//! Worksheet editing scope is host interaction state, not a model transaction.
//! UI presentation consumes the returned effects; no save/recovery IO occurs here.
use super::{ApplicationHost, CommandContext};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NavigateWorksheet {
    /// Existing worksheet ID; explicit null leaves worksheet scope.
    #[serde(deserialize_with = "required_worksheet")]
    #[schemars(required, schema_with = "worksheet_schema")]
    pub worksheet: Option<u64>,
    pub expected_context_revision: String,
}

fn worksheet_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type":["integer","null"],"minimum":0})
}

fn required_worksheet<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    Option::<u64>::deserialize(deserializer)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WorksheetNavigationEffects {
    pub previous_worksheet: Option<u64>,
    pub active_worksheet: Option<u64>,
    pub context_revision: String,
    pub scope_changed: bool,
}

impl ApplicationHost {
    pub fn worksheet_context_revision(&self) -> String {
        crate::automation::ReadService::new(self.operation_target().instance_id)
            .context_revision(&self.document.editor)
    }

    /// Native callers retain their normal authority; remote callers must first
    /// pass the existing write/interaction gate. Exact context is mandatory for
    /// both. Never clear an active model input merely to make navigation succeed.
    pub fn navigate_worksheet(
        &mut self,
        context: CommandContext,
        request: &NavigateWorksheet,
    ) -> Result<WorksheetNavigationEffects, String> {
        if context.session != self.context().session {
            return Err("TARGET_MISMATCH".into());
        }
        if context.revision != self.context().revision {
            return Err("REVISION_CONFLICT".into());
        }
        if request.expected_context_revision != self.worksheet_context_revision() {
            return Err("CONTEXT_CONFLICT".into());
        }
        if self.document.editor.model_input_active() || self.object_tool.open {
            return Err("USER_INTERACTION_ACTIVE".into());
        }
        if request
            .worksheet
            .is_some_and(|id| !self.document.editor.project.drawings.worksheet_exists(id))
        {
            return Err("WORKSHEET_NOT_FOUND".into());
        }
        let previous_worksheet = self.document.editor.project.plan_options.active_worksheet;
        let scope_changed = previous_worksheet != request.worksheet;
        if scope_changed {
            // Existing implementation updates the saved presentation baseline,
            // preserving dirty status, revision and the model history stacks.
            self.document.editor.switch_worksheet(request.worksheet);
            if let Some(region) = request.worksheet.and_then(|id| {
                self.document
                    .editor
                    .project
                    .drawings
                    .regions
                    .iter()
                    .find(|r| r.page == id)
            }) {
                self.document.editor.story = region.story;
            }
        }
        Ok(WorksheetNavigationEffects {
            previous_worksheet,
            active_worksheet: request.worksheet,
            context_revision: self.worksheet_context_revision(),
            scope_changed,
        })
    }
}
