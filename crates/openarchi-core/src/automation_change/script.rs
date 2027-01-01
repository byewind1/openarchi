//! Script proposals reuse the existing coordinator, journal and immutable preview.
use super::*;
use crate::{
    automation_registry::{Create, Edit, Geometry, NativeBatch, Reference},
    model_service::ReferencedCommand,
    scripting::{self, ConflictPolicy},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
};

fn script_geometry_allowed(geometry: &Geometry) -> bool {
    matches!(
        geometry,
        Geometry::ConceptMass { .. }
            | Geometry::Wall { .. }
            | Geometry::Slab { .. }
            | Geometry::Opening { .. }
            | Geometry::Column { .. }
            | Geometry::Beam { .. }
            | Geometry::Roof { .. }
            | Geometry::CurtainWall { .. }
            | Geometry::Stair { .. }
            | Geometry::Ramp { .. }
            | Geometry::GridElement { .. }
            | Geometry::Railing { .. }
            | Geometry::VoidOpening { .. }
            | Geometry::CornerWindow { .. }
            | Geometry::Zone { .. }
            | Geometry::GsmObject { .. }
            | Geometry::Morph { .. }
    )
}

fn validate_v2_change(source: &scripting::Source, change: &NativeBatch) -> Result<(), Value> {
    if change.version != 1 {
        return Err(error("INVALID_SCRIPT_BATCH"));
    }
    if change.creates.len() > 256 {
        return Err(error("SCRIPT_V2_EXCEEDS_256_ELEMENTS"));
    }
    let mut names = BTreeSet::new();
    for create in &change.creates {
        if create.name.is_empty() || create.name.len() > 64 || !names.insert(&create.name) {
            return Err(error("INVALID_SCRIPT_KEY"));
        }
        if !script_geometry_allowed(&create.geometry) {
            return Err(error("SCRIPT_V2_UNSUPPORTED_GEOMETRY"));
        }
    }
    if change.creates.is_empty() && change.edits.is_empty() && source.base_run_id.is_none() {
        return Err(error("SCRIPT_V2_REQUIRES_ONE_OUTPUT"));
    }
    Ok(())
}

/// Hash an element exactly as it will look after commit, including the
/// semantic key the script will stamp on it. Without this, the next re-run
/// would see a spurious mismatch and treat a pristine output as user-modified.
fn fingerprint_for(element: &crate::model::Element, key: &str) -> String {
    let mut stamped = element.clone();
    if stamped.semantic_key.is_none() {
        stamped.semantic_key = Some(key.to_owned());
    }
    crate::automation_journal::canonical_hash(&stamped).expect("validated element")
}

/// Controlled re-runs must refuse to silently overwrite or delete a manually
/// locked element, and report the same governed code as the other entry points.
fn manual_lock_error(id: u64, element: &crate::model::Element) -> Value {
    let key = element.semantic_key.clone().unwrap_or_default();
    json!({"error":{
        "code":"ELEMENT_MANUAL_LOCKED",
        "id":id,
        "semantic_key":key,
        "fix_hint":format!("Unlock element {id} (semantic_key {key:?}) as a human before re-running this script, or drop its stable key")
    }})
}

/// Mirror each script output key into the native `Element.semantic_key` so the
/// script and the document agree on element identity across re-runs.
fn sync_semantic_keys(
    batch: &mut crate::model_service::BatchChange,
    outputs: &BTreeMap<String, u64>,
) {
    for (key, id) in outputs {
        if let Some(create) = batch.creates.iter_mut().find(|create| &create.name == key)
            && create.template.element.semantic_key.is_none()
        {
            create.template.element.semantic_key = Some(key.clone());
        }
        for edit in batch.edits.iter_mut() {
            if let crate::model_service::ReferencedCommand::Update {
                target: crate::model_service::ElementReference::Existing(target),
                template,
            } = edit
                && target == id
                && template.element.semantic_key.is_none()
            {
                template.element.semantic_key = Some(key.clone());
            }
        }
    }
}

fn remap_reference(reference: &mut Reference, reused: &BTreeMap<String, u64>) {
    if let Reference::Temporary(name) = reference
        && let Some(id) = reused.get(name)
    {
        *reference = Reference::Existing(*id);
    }
}

fn remap_geometry(geometry: &mut Geometry, reused: &BTreeMap<String, u64>) {
    if let Geometry::Opening { host, .. } = geometry {
        remap_reference(host, reused);
    }
}

struct RecomputePlan {
    change: NativeBatch,
    reused: BTreeMap<String, u64>,
    skipped: Vec<String>,
    removed: Vec<String>,
    preserved_fingerprints: BTreeMap<String, String>,
}

/// Controlled re-run: every stable key from the recorded base run is downgraded
/// to a same-identity update when still unchanged, or protected from overwrite.
fn plan_v2(
    editor: &Editor,
    source: &scripting::Source,
    change: &NativeBatch,
) -> Result<RecomputePlan, Value> {
    let base = match &source.base_run_id {
        Some(id) => Some(
            editor
                .project
                .script_records
                .iter()
                .find(|record| &record.source.run_id == id)
                .ok_or_else(|| error("SCRIPT_BASE_RUN_NOT_FOUND"))?,
        ),
        None => None,
    };
    let policy = source.update_policy();
    let owned: BTreeSet<u64> = base
        .map(|record| record.outputs.values().copied().collect())
        .unwrap_or_default();
    for edit in &change.edits {
        if let Edit::Remove { targets } = edit {
            for target in targets {
                if let Reference::Existing(id) = target
                    && !owned.contains(id)
                {
                    return Err(json!({"error":{"code":"SCRIPT_REMOVE_NOT_OWNED","id":id}}));
                }
            }
        }
    }

    let mut reused = BTreeMap::new();
    let mut skipped = Vec::new();
    let mut removed = Vec::new();
    let mut preserved_fingerprints = BTreeMap::new();
    let mut creates: Vec<Create> = Vec::new();
    let mut conflicts = Vec::new();
    for create in &change.creates {
        let prior = base.and_then(|record| {
            record
                .outputs
                .get(&create.name)
                .copied()
                .map(|id| (record, id))
        });
        let Some((record, id)) = prior else {
            creates.push(create.clone());
            continue;
        };
        let Some(element) = editor.project.elements.iter().find(|e| e.id == id) else {
            match policy.conflict {
                ConflictPolicy::RejectUserModified => {
                    return Err(error("SCRIPT_BASE_ELEMENT_MISSING"));
                }
                ConflictPolicy::PreserveUserModified => {
                    creates.push(create.clone());
                }
            }
            continue;
        };
        let unchanged = crate::automation_journal::canonical_hash(element)
            .ok()
            .as_deref()
            == record.fingerprints.get(&create.name).map(String::as_str);
        if element.manual_lock {
            return Err(manual_lock_error(id, element));
        }
        let locked = Editor::element_is_locked(&editor.project, id);
        if unchanged && !locked {
            reused.insert(create.name.clone(), id);
        } else {
            match policy.conflict {
                ConflictPolicy::RejectUserModified => conflicts.push(create.name.clone()),
                ConflictPolicy::PreserveUserModified => {
                    reused.insert(create.name.clone(), id);
                    skipped.push(create.name.clone());
                    if let Some(fingerprint) = record.fingerprints.get(&create.name) {
                        preserved_fingerprints.insert(create.name.clone(), fingerprint.clone());
                    }
                }
            }
        }
    }
    if !conflicts.is_empty() {
        conflicts.sort();
        conflicts.dedup();
        return Err(json!({"error":{"code":"SCRIPT_USER_MODIFIED_CONFLICT","keys":conflicts}}));
    }

    for create in &mut creates {
        remap_geometry(&mut create.geometry, &reused);
    }
    let mut edits = change.edits.clone();
    for edit in &mut edits {
        match edit {
            Edit::Update { geometry, .. } => remap_geometry(geometry, &reused),
            Edit::Move { targets, .. } | Edit::Remove { targets } => {
                for target in targets {
                    remap_reference(target, &reused);
                }
            }
            Edit::PatchSpatial { target, .. } => remap_reference(target, &reused),
            _ => {}
        }
    }
    // Controlled re-runs may declare custom surfaces. Resolve each reused
    // create's material against the post-upsert working library, including
    // surface definitions added by this same script proposal.
    let mut proposed_surfaces = editor.project.surfaces.clone();
    for edit in &change.edits {
        if let Edit::UpsertSurface {
            name,
            color,
            transparency,
        } = edit
        {
            proposed_surfaces
                .upsert_named(name, *color, *transparency)
                .map_err(|_| error("INVALID_NATIVE_COMMAND"))?;
        }
    }
    for create in &change.creates {
        let Some(id) = reused.get(&create.name) else {
            continue;
        };
        if skipped.contains(&create.name) {
            continue;
        }
        let mut geometry = create.geometry.clone();
        remap_geometry(&mut geometry, &reused);
        edits.push(Edit::Update {
            target: Reference::Existing(*id),
            geometry,
        });
        let target_material = proposed_surfaces
            .material_by_name(&create.material)
            .ok_or_else(|| error("INVALID_NATIVE_COMMAND"))?;
        if editor
            .project
            .elements
            .iter()
            .find(|e| e.id == *id)
            .is_some_and(|e| e.material != target_material)
        {
            edits.push(Edit::UseSurface {
                target: *id,
                slot: crate::surface_selection::Slot::Element,
                surface: crate::surface_selection::Choice::Project {
                    id: target_material,
                },
            });
        }
    }

    if policy.remove_obsolete
        && let Some(record) = base
    {
        let proposed: BTreeSet<&String> = change.creates.iter().map(|c| &c.name).collect();
        let explicit_removed: BTreeSet<u64> = edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Remove { targets } => Some(targets.iter().filter_map(|target| {
                    if let Reference::Existing(id) = target {
                        Some(*id)
                    } else {
                        None
                    }
                })),
                _ => None,
            })
            .flatten()
            .collect();
        for (key, id) in &record.outputs {
            if proposed.contains(key) {
                continue;
            }
            let Some(element) = editor.project.elements.iter().find(|e| e.id == *id) else {
                continue;
            };
            let unchanged = crate::automation_journal::canonical_hash(element)
                .ok()
                .as_deref()
                == record.fingerprints.get(key).map(String::as_str);
            if element.manual_lock {
                return Err(manual_lock_error(*id, element));
            }
            let locked = Editor::element_is_locked(&editor.project, *id);
            if unchanged && !locked {
                if !explicit_removed.contains(id) {
                    edits.push(Edit::Remove {
                        targets: vec![Reference::Existing(*id)],
                    });
                }
                removed.push(key.clone());
            } else {
                reused.insert(key.clone(), *id);
                skipped.push(key.clone());
                if let Some(fingerprint) = record.fingerprints.get(key) {
                    preserved_fingerprints.insert(key.clone(), fingerprint.clone());
                }
            }
        }
    }

    skipped.sort();
    skipped.dedup();
    removed.sort();
    removed.dedup();
    Ok(RecomputePlan {
        change: NativeBatch {
            version: 1,
            allowed_scopes: change.allowed_scopes.clone(),
            creates,
            edits,
        },
        reused,
        skipped,
        removed,
        preserved_fingerprints,
    })
}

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
        let plan = if p.source.version == 2 {
            if let Err(e) = validate_v2_change(&p.source, &p.change) {
                return e;
            }
            match plan_v2(editor, &p.source, &p.change) {
                Ok(plan) => Some(plan),
                Err(e) => return e,
            }
        } else {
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
            None
        };
        if editor
            .project
            .script_records
            .iter()
            .any(|r| r.source.run_id == p.source.run_id)
        {
            return error("SCRIPT_RUN_ALREADY_COMMITTED");
        }
        let proposed = plan
            .as_ref()
            .map(|plan| plan.change.clone())
            .unwrap_or_else(|| p.change.clone());
        let initial = PrepareNative {
            target: p.target.clone(),
            expected_revision: p.expected_revision,
            expected_context_revision: Some(p.expected_context_revision.clone()),
            change: proposed.clone(),
        };
        let checked = self.prepare_native(editor, initial);
        let candidate = match checked["result"]["preview_id"].as_str() {
            Some(preview_id) => Some(
                self.previews
                    .remove(preview_id)
                    .expect("owned preview")
                    .candidate,
            ),
            None => {
                // A protected re-run with unchanged parameters produces no
                // geometry difference; its provenance record alone is still a
                // valid, explicit operation.
                if p.source.version == 2 && checked["error"]["code"] == "NO_CHANGE" {
                    None
                } else {
                    return checked;
                }
            }
        };
        let project = candidate
            .as_ref()
            .map(|candidate| candidate.project())
            .unwrap_or(&editor.project);
        let mut outputs = candidate
            .as_ref()
            .map(|candidate| candidate.resolved_references().clone())
            .unwrap_or_default();
        let mut fingerprints: BTreeMap<String, String>;
        let mut skipped = Vec::new();
        let mut removed = Vec::new();
        if let Some(plan) = &plan {
            for (key, id) in &plan.reused {
                outputs.insert(key.clone(), *id);
            }
            fingerprints = outputs
                .iter()
                .map(|(key, id)| {
                    let hash = match plan.preserved_fingerprints.get(key) {
                        Some(hash) => hash.clone(),
                        None => {
                            let element = project
                                .elements
                                .iter()
                                .find(|e| e.id == *id)
                                .expect("resolved script output");
                            fingerprint_for(element, key)
                        }
                    };
                    (key.clone(), hash)
                })
                .collect();
            for key in &plan.removed {
                outputs.remove(key);
                fingerprints.remove(key);
            }
            skipped = plan.skipped.clone();
            removed = plan.removed.clone();
        } else {
            fingerprints = outputs
                .iter()
                .map(|(key, id)| {
                    let element = project
                        .elements
                        .iter()
                        .find(|e| e.id == *id)
                        .expect("resolved create");
                    (key.clone(), fingerprint_for(element, key))
                })
                .collect();
        }
        if outputs.is_empty() && removed.is_empty() {
            return error("NO_CHANGE");
        }
        let record = scripting::Record {
            source: p.source.clone(),
            outputs,
            fingerprints,
            skipped_user_modified: skipped,
            removed_keys: removed,
        };
        let mut batch = match proposed.lower(editor) {
            Ok(v) => v,
            Err(message) => {
                return crate::automation_change::lower_error_response(message);
            }
        };
        sync_semantic_keys(&mut batch, &record.outputs);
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
        let identity = crate::storage::new_document_identity();
        let temp = path.with_extension(format!("{}.tmp", &identity[..12]));
        let saved = (|| -> std::io::Result<()> {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            f.write_all(value.to_string().as_bytes())?;
            f.sync_all()?;
            fs::rename(&temp, &path)?;
            // Directory fsync is Unix-only: Windows cannot open a directory as a file.
            #[cfg(unix)]
            fs::File::open(path.parent().unwrap())?.sync_all()?;
            Ok(())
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
    pub fn script_preview(&self, editor: &Editor, id: &str) -> Option<std::rc::Rc<PreparedChange>> {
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
    pub fn confirm_script(&mut self, editor: &mut Editor, id: &str) -> Value {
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
        let root = std::path::PathBuf::from("/tmp").join(format!(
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
        // Script outputs stamp `Element.semantic_key`, which opts the document
        // into the governance format (v65) in addition to script provenance.
        assert_eq!(raw["schema_version"], 65);
        assert_eq!(raw["elements"][0]["semantic_key"], "building_1");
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

    fn wall_create(name: &str, x: f64) -> Value {
        json!({"name":name,"story":0,"layer":0,"material":"concrete",
            "geometry":{"type":"wall","start":{"x":x,"y":0.},"end":{"x":x+6.,"y":0.},
                        "thickness":0.2,"height":3.}})
    }

    fn v2_request(
        service: &ChangeService,
        editor: &Editor,
        run_id: &str,
        creates: Vec<Value>,
        base: Option<&str>,
        preserve: bool,
        remove_obsolete: bool,
    ) -> scripting::Prepare {
        let source_text = "def build(ctx,p): pass\n";
        let mut source = json!({"version":2,"run_id":run_id,"source":source_text,
            "source_sha256":format!("{:x}",sha2::Sha256::digest(source_text.as_bytes())),
            "parameters":{},"input_sha256":"a".repeat(64),"assumptions":[]});
        if let Some(base) = base {
            source["base_run_id"] = json!(base);
            source["update_policy"] = json!({
                "conflict":if preserve {"preserve_user_modified"} else {"reject_user_modified"},
                "remove_obsolete":remove_obsolete});
        }
        serde_json::from_value(json!({
            "target":service.read.target(editor),
            "expected_revision":editor.revision,
            "expected_context_revision":service.read.context_revision(editor),
            "source":source,
            "change":{"version":1,"creates":creates,"edits":[]}}))
        .unwrap()
    }

    #[test]
    fn v2_accepts_column_beam_and_curtain_wall_creates() {
        let (root, mut editor, mut service, _) = setup();
        let creates = vec![
            json!({"name":"column","story":0,"layer":0,"material":"concrete",
                "geometry":{"type":"column","center":{"x":2.,"y":2.},
                    "section":{"section":"circular","diameter":0.4},"height":3.,
                    "bottom_offset":0.,"axis_rotation_degrees":0.}}),
            json!({"name":"beam","story":1,"layer":0,"material":"concrete",
                "geometry":{"type":"beam","start":{"x":0.,"y":0.},"end":{"x":6.,"y":0.},
                    "width":0.3,"height":0.5,"top_offset":0.,"slant_angle_degrees":0.}}),
            json!({"name":"curtain","story":0,"layer":0,"material":"concrete",
                "geometry":{"type":"curtain_wall","spec":{"start":{"x":8.,"y":0.},
                    "end":{"x":8.,"y":6.},"bottom_offset":0.,"height":3.,
                    "column_count":3,"row_count":2,
                    "boundary_frame":{"width_m":0.06,"depth_m":0.15},
                    "mullion":{"width_m":0.05,"depth_m":0.12},
                    "transom":{"width_m":0.05,"depth_m":0.12},
                    "panel_thickness_m":0.006}}}),
        ];
        let request = v2_request(
            &service,
            &editor,
            &crate::storage::new_document_identity(),
            creates,
            None,
            false,
            false,
        );
        let response = service.prepare_script(&editor, request);
        assert!(response.get("error").is_none(), "{response}");
        assert!(
            service
                .confirm_script(
                    &mut editor,
                    response["result"]["preview_id"].as_str().unwrap()
                )
                .get("error")
                .is_none()
        );
        let record = editor.project.script_records.last().unwrap();
        assert_eq!(record.outputs.len(), 3);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn v2_rerun_keeps_ids_and_removes_only_obsolete_untouched_outputs() {
        let (root, mut editor, mut service, _) = setup();
        let first_run = crate::storage::new_document_identity();
        let first = v2_request(
            &service,
            &editor,
            &first_run,
            vec![wall_create("w1", 0.), wall_create("w2", 6.)],
            None,
            false,
            false,
        );
        let response = service.prepare_script(&editor, first);
        assert!(response.get("error").is_none(), "{response}");
        assert!(
            service
                .confirm_script(
                    &mut editor,
                    response["result"]["preview_id"].as_str().unwrap()
                )
                .get("error")
                .is_none()
        );
        let record = editor.project.script_records.last().unwrap().clone();
        let w1 = record.outputs["w1"];
        let w2 = record.outputs["w2"];

        let second = v2_request(
            &service,
            &editor,
            &crate::storage::new_document_identity(),
            vec![wall_create("w1", 0.)],
            Some(&first_run),
            false,
            true,
        );
        let response = service.prepare_script(&editor, second);
        assert!(response.get("error").is_none(), "{response}");
        assert!(
            service
                .confirm_script(
                    &mut editor,
                    response["result"]["preview_id"].as_str().unwrap()
                )
                .get("error")
                .is_none()
        );
        let record = editor.project.script_records.last().unwrap();
        assert_eq!(record.outputs["w1"], w1);
        assert_eq!(record.removed_keys, vec!["w2".to_string()]);
        assert!(editor.project.elements.iter().all(|e| e.id != w2));
        let _ = fs::remove_dir_all(root);
    }
}
