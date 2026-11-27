#[derive(Clone, Debug, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkbenchInvoke {
    pub target: Target,
    pub expected_revision: u64,
    pub request_id: String,
    pub command_id: String,
    pub parameters: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkbenchOperation {
    target: Target,
    request_id: String,
}
pub struct WorkbenchPending {
    pub params: WorkbenchInvoke,
    pub reply: SyncSender<Value>,
}
struct WorkbenchReceipt {
    request: WorkbenchInvoke,
    response: Option<Value>,
}
impl Endpoint {
    pub(crate) fn finish_owned_object_settings(
        &self,
        editor: &Editor,
        p: &WorkbenchInvoke,
        response: &Value,
    ) {
        if p.command_id == "tool.object_settings" && p.parameters["action"] == "accept" {
            self.changes.borrow_mut().finish_owned_object_settings(
                &p.target,
                p.expected_revision,
                editor,
                response,
            );
        }
    }
    pub(crate) fn validate_workbench(
        &self,
        editor: &Editor,
        p: &WorkbenchInvoke,
        object_tool: Option<&crate::gsm::tool::Session>,
    ) -> Result<crate::workbench::WorkbenchCommand, Value> {
        if self.service.target(editor) != p.target {
            return Err(json!({"error":{"code":"TARGET_MISMATCH"}}));
        }
        if editor.revision != p.expected_revision {
            return Err(json!({"error":{"code":"REVISION_CONFLICT"}}));
        }
        let continuation = object_tool.is_some_and(|s| {
            s.open
                && s.remote_controlled
                && p.command_id == "tool.object_settings"
                && serde_json::from_value::<crate::gsm::tool::Action>(p.parameters.clone())
                    .is_ok_and(|a| match a {
                        crate::gsm::tool::Action::Set {
                            expected_generation,
                            ..
                        }
                        | crate::gsm::tool::Action::ChooseDefinition {
                            expected_generation,
                            ..
                        }
                        | crate::gsm::tool::Action::ChooseMaterial {
                            expected_generation,
                            ..
                        }
                        | crate::gsm::tool::Action::Accept {
                            expected_generation,
                        }
                        | crate::gsm::tool::Action::Cancel {
                            expected_generation,
                        } => expected_generation == s.generation,
                        _ => false,
                    })
        });
        if continuation {
            self.changes
                .borrow()
                .object_tool_continuation_authorization(editor)?;
        } else {
            self.changes
                .borrow()
                .unrestricted_write_authorization(editor)?;
        }
        if p.request_id.is_empty() || p.request_id.len() > 256 {
            return Err(json!({"error":{"code":"INVALID_REQUEST_ID"}}));
        }
        let command = crate::workbench::CommandRegistry::resolve(&p.command_id)
            .ok_or_else(|| json!({"error":{"code":"COMMAND_NOT_FOUND"}}))?;
        if command == crate::workbench::WorkbenchCommand::ObjectSettings {
            serde_json::from_value::<crate::gsm::tool::Action>(p.parameters.clone()).map_err(
                |e| json!({"error":{"code":"INVALID_PARAMETERS","message":e.to_string()}}),
            )?;
        } else if command == crate::workbench::WorkbenchCommand::Worksheet {
            let navigation = serde_json::from_value::<
                crate::application_host::worksheet_navigation::NavigateWorksheet,
            >(p.parameters.clone())
            .map_err(|e| json!({"error":{"code":"INVALID_PARAMETERS","message":e.to_string()}}))?;
            if navigation.expected_context_revision != self.service.context_revision(editor) {
                return Err(json!({"error":{"code":"CONTEXT_CONFLICT"}}));
            }
        } else if !p.parameters.as_object().is_some_and(|o| o.is_empty()) {
            return Err(json!({"error":{"code":"INVALID_PARAMETERS"}}));
        }
        if !command.remote_invocation_supported() {
            return Err(
                json!({"error":{"code":"USE_TRANSACTION_ADAPTER","command_id":p.command_id}}),
            );
        }
        Ok(command)
    }
    fn enqueue_workbench(
        &mut self,
        editor: &Editor,
        p: WorkbenchInvoke,
        reply: SyncSender<Value>,
        object_tool: Option<&crate::gsm::tool::Session>,
    ) {
        if let Some(record) = self.workbench_receipts.get(&p.request_id) {
            let response = if record.request == p {
                record.response.clone().unwrap_or_else(|| json!({"result":{"status":"pending","request_id":p.request_id,"receipt_scope":"process"}}))
            } else {
                json!({"error":{"code":"REQUEST_ID_CONFLICT"}})
            };
            let _ = reply.try_send(response);
            return;
        }
        if let Err(error) = self.validate_workbench(editor, &p, object_tool) {
            let _ = reply.try_send(error);
            return;
        }
        if self.workbench_receipts.len() >= 1024 {
            let _ = reply.try_send(json!({"error":{"code":"RECEIPT_CAPACITY"}}));
            return;
        }
        self.workbench_receipts.insert(
            p.request_id.clone(),
            WorkbenchReceipt {
                request: p.clone(),
                response: None,
            },
        );
        self.workbench_pending
            .push(WorkbenchPending { params: p, reply });
    }
    pub(crate) fn finish_workbench(&mut self, pending: WorkbenchPending, response: Value) {
        if let Some(record) = self.workbench_receipts.get_mut(&pending.params.request_id) {
            record.response = Some(response.clone());
        }
        // A disconnected caller does not discard the original operation result.
        let _ = pending.reply.try_send(response);
    }
    /// Host navigation completes without an egui app or native pending-command
    /// consumer. It retains the same immutable request and operation receipt.
    pub(crate) fn dispatch_host_workbench(
        &mut self,
        host: &mut crate::application_host::ApplicationHost,
    ) {
        for pending in std::mem::take(&mut self.workbench_pending) {
            if pending.params.command_id != "view.worksheet" {
                self.workbench_pending.push(pending);
                continue;
            }
            let params = &pending.params;
            let response = match self.validate_workbench(
                &host.document.editor,
                params,
                Some(&host.object_tool),
            ) {
                Err(error) => error,
                Ok(_) => {
                    let request = serde_json::from_value::<
                        crate::application_host::worksheet_navigation::NavigateWorksheet,
                    >(params.parameters.clone())
                    .expect("validated navigation parameters");
                    let context = host.context();
                    match host.navigate_worksheet(context, &request) {
                        Err(code) => json!({"error":{"code":code}}),
                        Ok(effects) => {
                            self.worksheet_navigation_effects = Some(effects.clone());
                            json!({"result":{
                                "status":"completed", "request_id":params.request_id,
                                "target":params.target, "command_id":params.command_id,
                                "revision_before":context.revision,
                                "revision_after":host.document.editor.revision,
                                "model_changed":false, "navigation":effects,
                                "active_worksheet":effects.active_worksheet,
                                "context_revision":effects.context_revision,
                                "receipt_scope":"process"
                            }})
                        }
                    }
                }
            };
            self.finish_workbench(pending, response);
        }
    }
    fn workbench_operation(&self, p: WorkbenchOperation) -> Value {
        match self.workbench_receipts.get(&p.request_id) {
            Some(record) if record.request.target == p.target => record.response.clone().unwrap_or_else(||json!({"result":{"status":"pending","request_id":p.request_id,"receipt_scope":"process"}})),
            Some(_)=>json!({"error":{"code":"TARGET_MISMATCH"}}),
            None=>json!({"error":{"code":"OPERATION_UNKNOWN","retry_safe":false,"receipt_scope":"process"}}),
        }
    }
}
