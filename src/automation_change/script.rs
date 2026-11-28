//! Script proposals reuse the existing coordinator, journal and immutable preview.
use super::*;
use crate::{model_service::ReferencedCommand, scripting};
use std::{fs, io::Write};

impl ChangeService {
    fn script_path(&mut self, editor: &Editor, run: &str) -> Result<std::path::PathBuf, Value> {
        if !crate::storage::valid_document_identity(run) {
            return Err(error("INVALID_SCRIPT_RUN"));
        }
        self.ensure_journal(editor)?;
        let root = self
            .journal_directory
            .as_ref()
            .ok_or_else(|| error("JOURNAL_UNAVAILABLE"))?
            .join("script-prepares")
            .join(editor.project_identity());
        fs::create_dir_all(&root).map_err(|_| error("JOURNAL_UNAVAILABLE"))?;
        Ok(root.join(format!("{run}.json")))
    }
    pub fn prepare_script(&mut self, editor: &Editor, p: scripting::Prepare) -> Value {
        if let Err(e) = self
            .check(editor, &p.target)
            .and_then(|_| self.check_write_grant(editor))
        {
            return e;
        }
        if let Err(message) = p.source.validate() {
            return json!({"error":{"code":"INVALID_SCRIPT_SOURCE","message":message}});
        }
        let request_hash = match crate::automation_journal::canonical_hash(
            &json!({"target":p.target,"revision":p.expected_revision,"context":p.expected_context_revision,"source":p.source,"change":p.change}),
        ) {
            Ok(v) => v,
            Err(_) => return error("INVALID_SCRIPT_SOURCE"),
        };
        let path = match self.script_path(editor, &p.source.run_id) {
            Ok(v) => v,
            Err(e) => return e,
        };
        if path.exists() {
            return match fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            {
                Some(record) if record["request_hash"] == request_hash => record
                    .get("response")
                    .cloned()
                    .unwrap_or_else(|| error("SCRIPT_PREPARE_OUTCOME_UNKNOWN")),
                Some(_) => error("SCRIPT_RUN_CONFLICT"),
                None => error("SCRIPT_PREPARE_OUTCOME_UNKNOWN"),
            };
        }
        if p.change.creates.is_empty()
            || p.change.creates.len() > 32
            || !p.change.edits.is_empty()
            || p.change.creates.iter().any(|c| {
                !matches!(
                    c.geometry,
                    crate::automation_registry::Geometry::ConceptMass { .. }
                )
            })
        {
            return error("SCRIPT_V1_REQUIRES_1_TO_32_NEW_MASSES");
        }
        if editor
            .project
            .script_records
            .iter()
            .any(|r| r.source.run_id == p.source.run_id)
        {
            return error("SCRIPT_RUN_ALREADY_COMMITTED");
        }
        let initial = PrepareNative {
            target: p.target.clone(),
            expected_revision: p.expected_revision,
            expected_context_revision: Some(p.expected_context_revision.clone()),
            change: p.change.clone(),
        };
        let checked = self.prepare_native(editor, initial);
        let Some(preview_id) = checked["result"]["preview_id"].as_str() else {
            return checked;
        };
        let candidate = self
            .previews
            .remove(preview_id)
            .expect("owned preview")
            .candidate;
        let outputs = candidate.resolved_references().clone();
        let fingerprints = outputs
            .iter()
            .map(|(key, id)| {
                let element = candidate
                    .project()
                    .elements
                    .iter()
                    .find(|e| e.id == *id)
                    .expect("resolved create");
                (
                    key.clone(),
                    crate::automation_journal::canonical_hash(element).expect("validated element"),
                )
            })
            .collect();
        let record = scripting::Record {
            source: p.source.clone(),
            outputs,
            fingerprints,
        };
        let mut batch = match p.change.lower(editor) {
            Ok(v) => v,
            Err(_) => return error("INVALID_SCRIPT_BATCH"),
        };
        batch.edits.push(ReferencedCommand::ScriptRecord { record });
        // Reserve the original identity before preparing; never replay an interrupted admission.
        let intent = json!({"version":1,"target":p.target,"request_hash":request_hash});
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(v) => v,
            Err(_) => return error("SCRIPT_PREPARE_OUTCOME_UNKNOWN"),
        };
        if file
            .write_all(intent.to_string().as_bytes())
            .and_then(|_| file.sync_all())
            .is_err()
        {
            return error("JOURNAL_UNAVAILABLE");
        }
        drop(file);
        let response = self.prepare(
            editor,
            Prepare {
                target: p.target.clone(),
                expected_revision: p.expected_revision,
                change: batch,
            },
        );
        if let Some(id) = response["result"]["preview_id"].as_str() {
            if let Some(preview) = self.previews.get_mut(id) {
                preview.context_revision = Some(p.expected_context_revision);
            }
        }
        let value =
            json!({"version":1,"target":p.target,"request_hash":request_hash,"response":response});
        let temp = path.with_file_name(format!(
            ".oa-script-{}-{}.tmp",
            std::process::id(),
            &crate::storage::new_document_identity()[..12]
        ));
        let saved = (|| -> std::io::Result<()> {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut f = options.open(&temp)?;
            f.write_all(value.to_string().as_bytes())?;
            f.sync_all()?;
            drop(f);
            crate::automation_journal::publish_journal(&temp, &path)
        })();
        if saved.is_err() {
            return error("SCRIPT_PREPARE_OUTCOME_UNKNOWN");
        }
        response
    }
    pub fn inspect_script(&mut self, editor: &Editor, p: scripting::Inspect) -> Value {
        if self.read.target(editor) != p.target {
            return error("TARGET_MISMATCH");
        }
        let path = match self.script_path(editor, &p.run_id) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let stored = fs::read(path)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok());
        let provenance = editor
            .project
            .script_records
            .iter()
            .find(|r| r.source.run_id == p.run_id)
            .map(|r| r.status(&editor.project));
        let preview_id = stored
            .as_ref()
            .and_then(|r| r["response"]["result"]["preview_id"].as_str())
            .map(str::to_string);
        let current = preview_id
            .as_ref()
            .is_some_and(|id| self.script_preview(editor, id).is_some());
        let operation = stored
            .as_ref()
            .and_then(|r| serde_json::from_value::<Target>(r["target"].clone()).ok())
            .map(|original_target| {
                self.operation(
                    editor,
                    Operation {
                        target: p.target.clone(),
                        request_id: format!("script-{}", p.run_id),
                        original_target: Some(original_target),
                    },
                )
            });
        json!({"result":{"run_id":p.run_id,"provenance":provenance,"prepare":stored,"preview_id":preview_id,"preview_current":current,"operation":operation,"replay_allowed":false}})
    }
    pub(crate) fn script_preview(
        &self,
        editor: &Editor,
        id: &str,
    ) -> Option<std::rc::Rc<PreparedChange>> {
        let preview = self.previews.get(id)?;
        if preview.created.elapsed() >= Duration::from_secs(600)
            || !preview.candidate.matches_baseline(editor)
            || preview.candidate.project().script_records.len()
                != editor.project.script_records.len() + 1
            || self.applied.values().any(|a| a.preview_id == id)
        {
            return None;
        }
        Some(preview.candidate.clone())
    }
    pub(crate) fn confirm_script(&mut self, editor: &mut Editor, id: &str) -> Value {
        let Some(prepared) = self.script_preview(editor, id) else {
            return error("SCRIPT_PREVIEW_EXPIRED");
        };
        let run = &prepared
            .project()
            .script_records
            .last()
            .unwrap()
            .source
            .run_id;
        self.commit(
            editor,
            Commit {
                target: self.read.target(editor),
                preview_id: id.into(),
                request_id: format!("script-{run}"),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command::ModelCommand, model::ModelAdapter, model::Point, model::Project};
    fn setup() -> (
        std::path::PathBuf,
        Editor,
        ChangeService,
        scripting::Prepare,
    ) {
        let root = std::env::temp_dir().join(format!(
            "oa-script-unit-{}",
            &crate::storage::new_document_identity()[..16]
        ));
        let editor = Editor::new(Project::default());
        let mut service =
            ChangeService::new("script-unit".into(), true).with_journal_directory(root.clone());
        service.observe_document(&editor);
        let source = "def build(ctx,p): pass\n";
        let request=serde_json::from_value(json!({"target":service.read.target(&editor),"expected_revision":editor.revision,
            "expected_context_revision":service.read.context_revision(&editor),
            "source":{"version":1,"run_id":crate::storage::new_document_identity(),"source":source,
            "source_sha256":format!("{:x}",sha2::Sha256::digest(source.as_bytes())),"parameters":{},
            "input_sha256":"a".repeat(64),"assumptions":[]},
            "change":{"version":1,"creates":[{"name":"building_1","story":0,"layer":0,"material":"concrete", "geometry":{"type":"concept_mass","outline":[{"x":0.,"y":0.},{"x":8.,"y":0.},{"x":8.,"y":6.},{"x":0.,"y":6.}],"height":18.}}]}})).unwrap();
        (root, editor, service, request)
    }
    #[test]
    fn script_native_confirmation_undo_redo_and_versioned_provenance() {
        let (root, mut editor, mut service, p) = setup();
        let baseline = editor.project.clone();
        let first = service.prepare_script(&editor, p.clone());
        assert!(first.get("error").is_none(), "{first}");
        assert_eq!(service.prepare_script(&editor, p.clone()), first);
        assert_eq!(editor.project, baseline);
        let preview = first["result"]["preview_id"].as_str().unwrap();
        assert!(
            service
                .confirm_script(&mut editor, preview)
                .get("error")
                .is_none()
        );
        assert_eq!(editor.project.script_records.len(), 1);
        let after = editor.project.clone();
        let bytes = crate::storage::JsonAdapter.export(&after).unwrap();
        let mut raw: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(raw["schema_version"], 44);
        assert_eq!(crate::storage::JsonAdapter.import(&bytes).unwrap(), after);
        raw["schema_version"] = json!(9);
        assert!(
            crate::storage::JsonAdapter
                .import(&serde_json::to_vec(&raw).unwrap())
                .is_err()
        );
        editor.undo();
        assert_eq!(editor.project, baseline);
        editor.redo();
        assert_eq!(editor.project, after);
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn script_user_takeover_stale_preview_foreign_target_and_source_rejection() {
        let (root, mut editor, mut service, p) = setup();
        let first = service.prepare_script(&editor, p.clone());
        let preview = first["result"]["preview_id"].as_str().unwrap();
        editor.project.name = "User took over".into();
        editor.revision += 1;
        service.observe_document(&editor);
        let before = editor.project.clone();
        assert!(
            service
                .confirm_script(&mut editor, preview)
                .get("error")
                .is_some()
        );
        assert_eq!(editor.project, before);
        assert_eq!(
            service.prepare_script(&editor, p.clone())["error"]["code"],
            "WRITE_AUTHORIZATION_SUSPENDED"
        );
        let mut foreign = p.clone();
        foreign.target.project_id = "f".repeat(64);
        assert_eq!(
            service.prepare_script(&editor, foreign)["error"]["code"],
            "TARGET_MISMATCH"
        );
        service.authorize_current(&editor);
        let mut invalid = p;
        invalid.source.source.push('x');
        assert_eq!(
            service.prepare_script(&editor, invalid)["error"]["code"],
            "INVALID_SCRIPT_SOURCE"
        );
        let _ = fs::remove_dir_all(root);
    }
    #[test]
    fn persistent_script_outputs_detect_manual_changes_and_deletion() {
        let (root, mut editor, mut service, p) = setup();
        let first = service.prepare_script(&editor, p.clone());
        service.confirm_script(&mut editor, first["result"]["preview_id"].as_str().unwrap());
        let record = editor.project.script_records[0].clone();
        let id = record.outputs["building_1"];
        editor
            .apply(ModelCommand::MoveElements {
                ids: vec![id],
                offset: Point::new(2., 0.),
            })
            .unwrap();
        assert_eq!(
            record.status(&editor.project)["outputs"][0]["status"],
            "user_modified"
        );
        editor
            .apply(ModelCommand::RemoveElements { ids: vec![id] })
            .unwrap();
        assert_eq!(
            record.status(&editor.project)["outputs"][0]["status"],
            "missing"
        );
        assert!(crate::storage::JsonAdapter.export(&editor.project).is_ok());
        let _ = fs::remove_dir_all(root);
    }
}
