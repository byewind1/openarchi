//! Object creation defaults and settings drafts belong to the application host.
//! No project copies, resource writes, alternate undo history or evaluated mesh.
use super::instance::{Input, Instance};
use crate::{
    application_host::{ApplicationHost, CommandContext, HostCommand},
    model::{Element, Shape},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Defaults {
    pub instance: Instance,
    pub story: u32,
}
#[derive(Clone, Debug)]
pub struct Draft {
    pub value: Defaults,
    pub source: Option<Element>,
    pub selection: Option<crate::element_settings::SelectionSettings>,
    pub context: CommandContext,
}
#[derive(Default)]
pub struct Session {
    document: u64,
    pub generation: u64,
    pub defaults: Option<Defaults>,
    pub draft: Option<Draft>,
    /// An empty settings dialog still has a host-owned session.
    pub open: bool,
    pub remote_controlled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    OpenDefaults,
    OpenSelection {
        element_id: u64,
    },
    ChooseDefinition {
        expected_generation: u64,
        definition_id: String,
    },
    Set {
        expected_generation: u64,
        instance: Input,
        story: u32,
    },
    ChooseMaterial {
        expected_generation: u64,
        parameter: String,
        surface: crate::surface_selection::Choice,
    },
    Accept {
        expected_generation: u64,
    },
    Cancel {
        expected_generation: u64,
    },
}
impl Session {
    pub fn sync_document(&mut self, document: u64) {
        if self.document != document {
            let generation = self.generation.wrapping_add(1);
            *self = Self {
                document,
                generation,
                ..Default::default()
            };
        }
    }
    pub fn readback(&self, document: u64) -> serde_json::Value {
        use serde_json::json;
        if self.document != document {
            return json!({"generation":self.generation,"open":false,"defaults":null,"draft":null,"units":{"length":"m","angle":"degrees"},"remote_controlled":false,"state_scope":"document_session","model_authority":"project","preview_is_derived":true});
        }
        let value = |v: &Defaults| json!({"instance":v.instance.reference_input(),"story":v.story,"name":v.instance.bundle.definition().name});
        json!({"generation":self.generation,"open":self.open,"defaults":self.defaults.as_ref().map(value),"draft":self.draft.as_ref().map(|d|json!({"value":value(&d.value),"element_id":d.source.as_ref().map(|e|e.id),"element_ids":d.selection.as_ref().map(|s|s.ids()).unwrap_or_default(),"revision":d.context.revision})),"units":{"length":"m","angle":"degrees"},"remote_controlled":self.remote_controlled,"state_scope":"document_session","model_authority":"project","preview_is_derived":true})
    }
}
impl ApplicationHost {
    pub fn object_settings_action(&mut self, action: Action) -> Result<(), String> {
        let context = self.context();
        self.object_tool.sync_document(context.session);
        match action {
            Action::OpenDefaults => {
                if self.object_tool.open {
                    return Err("GSM_SETTINGS_ALREADY_OPEN".into());
                }
                let next_seed = instance_random_seed(
                    self.document.editor.project_identity(),
                    self.document.editor.project.next_id,
                );
                self.object_tool.draft = self.object_tool.defaults.clone().map(|mut value| {
                    value.instance.random_seed = next_seed;
                    Draft {
                        value,
                        source: None,
                        selection: None,
                        context,
                    }
                });
                self.object_tool.open = true;
            }
            Action::OpenSelection { element_id } => {
                if self.object_tool.open {
                    return Err("GSM_SETTINGS_ALREADY_OPEN".into());
                }
                let source = self
                    .document
                    .editor
                    .project
                    .elements
                    .iter()
                    .find(|e| e.id == element_id)
                    .cloned()
                    .ok_or("GSM_ELEMENT_NOT_FOUND")?;
                let Shape::GsmObject { spec } = &source.shape else {
                    return Err("GSM_EXPECTED_OBJECT".into());
                };
                let mut ids = self.document.editor.ordered_selection_ids();
                if !ids.contains(&element_id) {
                    ids = vec![element_id];
                }
                let selection = crate::element_settings::SelectionSettings::new(
                    &self.document.editor,
                    element_id,
                    &ids,
                )?;
                self.object_tool.draft = Some(Draft {
                    value: Defaults {
                        instance: (**spec).clone(),
                        story: source.story,
                    },
                    source: Some(source),
                    selection: Some(selection),
                    context,
                });
                self.object_tool.open = true;
            }
            Action::ChooseDefinition {
                expected_generation,
                definition_id,
            } => {
                self.object_settings_guard(expected_generation)?;
                let draft = self.object_tool.draft.clone();
                let catalogue = self
                    .gsm_catalogue
                    .lock()
                    .map_err(|_| "GSM_CATALOGUE_UNAVAILABLE")?
                    .clone();
                let mut instance = catalogue
                    .as_ref()
                    .and_then(|c| {
                        c.entries.iter().find(|e| {
                            e.can_insert()
                                && e.instance
                                    .as_ref()
                                    .is_some_and(|i| i.bundle.identity() == definition_id)
                        })
                    })
                    .and_then(|e| e.instance.clone())
                    .ok_or("GSM_OBJECT_UNAVAILABLE")?;
                let story = if let Some(draft) = draft {
                    instance.position = draft.value.instance.position;
                    instance.rotation_degrees = draft.value.instance.rotation_degrees;
                    instance.bottom_offset = draft.value.instance.bottom_offset;
                    instance.random_seed = draft.value.instance.random_seed;
                    draft.value.story
                } else {
                    self.document.editor.story
                };
                return self.object_settings_action(Action::Set {
                    expected_generation,
                    instance: Input::Embedded(instance),
                    story,
                });
            }
            Action::Set {
                expected_generation,
                instance,
                story,
            } => {
                self.object_settings_guard(expected_generation)?;
                if !self
                    .document
                    .editor
                    .project
                    .stories
                    .iter()
                    .any(|s| s.id == story)
                {
                    return Err("GSM_STORY_NOT_FOUND".into());
                }
                let catalogue = self
                    .gsm_catalogue
                    .lock()
                    .map_err(|_| "GSM_CATALOGUE_UNAVAILABLE")?
                    .clone();
                let retained = if let Input::Definition(input) = &instance {
                    self.object_tool
                        .draft
                        .as_ref()
                        .map(|d| &d.value.instance)
                        .into_iter()
                        .chain(self.object_tool.defaults.as_ref().map(|d| &d.instance))
                        .find(|i| i.bundle.identity() == input.definition_id)
                        .map(|i| Instance {
                            material_bindings: input.material_bindings.clone(),
                            bundle: i.bundle.clone(),
                            parameters: input.parameters.clone(),
                            random_seed: input.random_seed,
                            position: input.position,
                            rotation_degrees: input.rotation_degrees,
                            bottom_offset: input.bottom_offset,
                        })
                } else {
                    None
                };
                let mut instance = match retained {
                    Some(i) => i,
                    None => {
                        instance.resolve(&self.document.editor.project, catalogue.as_deref())?
                    }
                };
                // Validation on confirmation; failed input remains visible and cancellable.
                let source = self
                    .object_tool
                    .draft
                    .as_ref()
                    .and_then(|d| d.source.clone());
                if let Some(source) = &source {
                    if let Shape::GsmObject { spec } = &source.shape {
                        instance.random_seed = spec.random_seed;
                    }
                } else {
                    instance.random_seed = instance_random_seed(
                        self.document.editor.project_identity(),
                        self.document.editor.project.next_id,
                    );
                }
                self.object_tool.draft = Some(Draft {
                    value: Defaults { instance, story },
                    source,
                    selection: self
                        .object_tool
                        .draft
                        .as_ref()
                        .and_then(|d| d.selection.clone()),
                    context: self
                        .object_tool
                        .draft
                        .as_ref()
                        .map_or(context, |d| d.context),
                });
            }
            Action::ChooseMaterial {
                expected_generation,
                parameter,
                surface,
            } => {
                self.object_settings_guard(expected_generation)?;
                let mut d = self
                    .object_tool
                    .draft
                    .clone()
                    .ok_or("GSM_CHOOSE_OBJECT_FIRST")?;
                let id = self
                    .document
                    .editor
                    .surface_choices
                    .choose(&surface, &self.document.editor.project.surfaces)?;
                d.value
                    .instance
                    .material_bindings
                    .insert(parameter.to_ascii_lowercase(), id);
                d.value.instance.evaluate()?;
                self.object_tool.draft = Some(d);
            }
            Action::Accept {
                expected_generation,
            } => {
                self.object_settings_guard(expected_generation)?;
                let d = self
                    .object_tool
                    .draft
                    .clone()
                    .ok_or("GSM_CHOOSE_OBJECT_FIRST")?;
                if d.context != context {
                    return Err("GSM_SETTINGS_CONTEXT_CHANGED".into());
                }
                d.value.instance.evaluate()?;
                if let Some(source) = d.source {
                    let mut element = source.clone();
                    element.story = d.value.story;
                    if let Shape::GsmObject { spec } = &source.shape
                        && spec.bundle.identity() != d.value.instance.bundle.identity()
                        && source.name == spec.bundle.definition().name
                    {
                        element.name = d.value.instance.bundle.definition().name.clone();
                    }
                    element.shape = Shape::GsmObject {
                        spec: Box::new(d.value.instance),
                    };
                    let commands = d
                        .selection
                        .as_ref()
                        .ok_or("GSM_SELECTION_SESSION_MISSING")?
                        .commands(&self.document.editor, &element)?;
                    if !commands.is_empty() {
                        self.dispatch(
                            context,
                            HostCommand::Apply {
                                request_id: crate::storage::new_document_identity(),
                                commands,
                            },
                        )?;
                    }
                } else {
                    self.object_tool.defaults = Some(d.value);
                }
                self.object_tool.open = false;
                self.object_tool.draft = None;
            }
            Action::Cancel {
                expected_generation,
            } => {
                self.object_settings_guard(expected_generation)?;
                self.object_tool.draft = None;
                self.object_tool.open = false;
            }
        }
        self.object_tool.generation = self.object_tool.generation.wrapping_add(1);
        Ok(())
    }
    fn object_settings_guard(&self, generation: u64) -> Result<(), String> {
        if generation != self.object_tool.generation {
            return Err("GSM_SETTINGS_GENERATION_CONFLICT".into());
        }
        if !self.object_tool.open {
            return Err("GSM_SETTINGS_NOT_OPEN".into());
        }
        Ok(())
    }
}

/// Domain-owned identity context shared by native and CLI creation previews.
pub fn instance_random_seed(project_id: &str, element_id: u64) -> u64 {
    let hash = crate::automation_journal::canonical_hash(&(
        "openarchi-gdl-instance-v1",
        project_id,
        element_id,
    ))
    .expect("seed context serializes");
    u64::from_str_radix(&hash[..13], 16)
        .expect("hex hash")
        .max(1)
}
