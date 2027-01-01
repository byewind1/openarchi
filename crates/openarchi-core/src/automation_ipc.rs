//! Shared automation service. The request loop, host execution and repository
//! coupling are platform independent; only the desktop Unix socket transport is
//! `cfg(unix)`. Worker threads never access the application's Editor.
mod service {
    use crate::{
        automation::{Query, ReadService, Target},
        editor::Editor,
    };
    use serde::Deserialize;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    #[cfg(unix)]
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::{
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
        net::UnixListener,
    };
    use std::{
        fs,
        io::Read,
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc::{self, Receiver, SyncSender},
        },
        thread,
        time::Duration,
    };
    #[derive(Deserialize)]
    #[serde(tag = "method", content = "params", deny_unknown_fields)]
    enum Request {
        #[serde(rename = "detect_gsm_libraries")]
        DetectGsm(GsmEmpty),
        #[serde(rename = "list_installed_gsm_libraries")]
        InstalledGsm(GsmEmpty),
        #[serde(rename = "inspect_surface_catalog")]
        InspectSurfaceCatalog(crate::gsm::surface_catalog::Inspect),
        #[serde(rename = "inspect_gsm_library")]
        InspectGsm(crate::gsm::catalog::Inspect),
        #[serde(rename = "query_gsm_library")]
        QueryGsm(crate::gsm::catalog::Query),
        #[serde(rename = "get_object_tool")]
        ObjectTool(Target),
        #[serde(rename = "evaluate_gsm_object")]
        EvaluateGsm(crate::gsm::query::Request),
        #[serde(rename = "prepare_script")]
        PrepareScript(crate::scripting::Prepare),
        #[serde(rename = "inspect_script")]
        InspectScript(crate::scripting::Inspect),
        // Host-owned continuation only. No wire client can supply an admission.
        #[serde(skip)]
        CitedReady {
            original: Box<Request>,
            admission:
                Result<crate::project_repository::constraints::ConstraintCommitGuard, String>,
            context: String,
            sources: (PathBuf, String),
        },
        #[serde(rename = "inspect_work_environment")]
        EnvironmentInspect(EnvironmentInspect),
        #[serde(rename = "propose_work_environment")]
        EnvironmentPropose(EnvironmentPropose),
        #[serde(rename = "get_environment_proposal")]
        EnvironmentProposal(EnvironmentOperation),
        #[serde(rename = "cancel_environment_proposal")]
        EnvironmentCancel(EnvironmentOperation),
        #[serde(rename = "list_plugin_commands")]
        PluginCommands(crate::plugins::query::CatalogRequest),
        #[serde(rename = "list_plugin_jobs")]
        PluginJobs(crate::plugins::query::ListRequest),
        #[serde(rename = "read_plugin_job")]
        PluginJob(crate::plugins::query::ReadRequest),
        #[serde(rename = "prepare_spatial_intent")]
        PrepareSpatialIntent(crate::automation::intent::Prepare),
        #[serde(rename = "prepare_task_update")]
        PrepareTaskUpdate(crate::automation::intent::PrepareUpdate),
        #[serde(rename = "query_task_updates")]
        QueryTaskUpdates(TaskUpdatesQuery),
        #[serde(rename = "query_design_reviews")]
        QueryDesignReviews(DesignReviewsQuery),
        #[serde(rename = "query_object_task_operations")]
        ObjectTaskOperations(ObjectTaskOperationsQuery),
        #[serde(rename = "query_model_figures")]
        QueryModelFigures(TaskUpdatesQuery),
        #[serde(rename = "query_publication")]
        QueryPublication(crate::publication_api::Query),
        #[serde(rename = "render_view_snapshot")]
        RenderViewSnapshot(RenderViewSnapshotWire),
        #[serde(rename = "get_design_brief")]
        GetDesignBrief(GetDesignBriefParams),
        #[serde(rename = "oa_inspect_design_context")]
        OaInspectDesignContext(crate::oadp::context::InspectContextParams),
        #[serde(rename = "oa_propose_zone_layout")]
        OaProposeZoneLayout(crate::oadp::zone_layout::ProposeZoneLayoutParams),
        #[serde(rename = "oa_apply_semantic_edit")]
        OaApplySemanticEdit(crate::oadp::semantic_edit::ApplySemanticEditParams),
        #[serde(rename = "oa_define_program_graph")]
        OaDefineProgramGraph(crate::oadp::program_graph::DefineProgramGraphParams),
        #[serde(rename = "oa_manage_design_locks")]
        OaManageDesignLocks(crate::oadp::locks::ManageDesignLocksParams),
        #[serde(rename = "oa_lowlevel_catalog_exec")]
        OaLowlevelCatalogExec(crate::oadp::lowlevel::LowlevelCatalogExecParams),
        #[serde(rename = "oa_audit_architecture")]
        OaAuditArchitecture(crate::oadp::audit::AuditArchitectureParams),
        #[serde(rename = "oa_capture_annotated_view")]
        OaCaptureAnnotatedView(crate::oadp::annotated_view::CaptureAnnotatedViewParams),
        #[serde(rename = "oa_define_site_envelope")]
        OaDefineSiteEnvelope(crate::oadp::site_envelope::DefineSiteEnvelopeParams),
        #[serde(rename = "oa_explore_branches")]
        OaExploreBranches(crate::oadp::branches::ExploreBranchesParams),
        #[serde(rename = "oa_compile_zones_to_bim")]
        OaCompileZonesToBim(crate::oadp::compile::CompileZonesToBimParams),
        #[serde(rename = "set_element_governance")]
        SetElementGovernance(SetElementGovernanceParams),
        #[serde(rename = "manage_branches")]
        ManageBranches(ManageBranchesParams),
        #[serde(rename = "export_ifc")]
        ExportIfc(crate::ifc_export::ExportRequest),
        #[serde(rename = "audit_model_geometry")]
        AuditModelGeometry(crate::model_audit::Request),
        #[serde(rename = "highlight_elements")]
        HighlightElements(crate::model_audit::HighlightRequest),
        #[serde(rename = "prepare_publication_change")]
        PreparePublication(crate::publication_api::Prepare),
        #[serde(rename = "query_cameras")]
        QueryCameras(crate::viewpoint_api::Query),
        #[serde(rename = "query_viewport_camera")]
        QueryViewportCamera(crate::viewpoint_api::QueryViewportCamera),
        #[serde(rename = "prepare_camera_change")]
        PrepareCamera(crate::viewpoint_api::Prepare),
        #[serde(rename = "query_viewpoints")]
        QueryViewpoints(crate::viewpoint_api::QueryViewpoints),
        #[serde(rename = "prepare_viewpoint_change")]
        PrepareViewpointExt(crate::viewpoint_api::PrepareViewpointExt),
        #[serde(rename = "query_drawings")]
        QueryDrawings(crate::viewpoint_api::QueryDrawings),
        #[serde(rename = "prepare_drawing_change")]
        PrepareDrawing(crate::viewpoint_api::PrepareDrawing),
        #[serde(rename = "query_figures")]
        QueryFigures(crate::figure_api::Query),
        #[serde(rename = "prepare_figure_change")]
        PrepareFigure(crate::figure_api::Prepare),
        #[serde(rename = "publish_pdf")]
        PublishPdf(crate::publication_api::Publish),
        #[serde(rename = "get_publication_result")]
        PublicationResult(crate::publication_api::ResultQuery),
        #[serde(rename = "query_mass_spaces")]
        QueryMassSpaces(MassSpacesQuery),
        #[serde(rename = "prepare_mass_intent")]
        PrepareMassIntent(crate::automation::intent::PrepareMass),
        #[serde(rename = "prepare_parametric_proposal")]
        PrepareParametric(crate::automation::intent::PrepareParametric),
        #[serde(rename = "query_project_sources")]
        ProjectSources(crate::automation::sources::Search),
        #[serde(rename = "read_project_source")]
        ReadProjectSource(crate::automation::sources::Read),
        #[serde(rename = "analyze_spaces")]
        AnalyzeSpaces(crate::automation::SpaceRequest),
        #[serde(rename = "query_terrain_height")]
        TerrainHeight(crate::automation::TerrainRequest),
        #[serde(rename = "query_project_rules")]
        ProjectRules(crate::automation::RulesRequest),
        #[serde(rename = "query_source_evidence")]
        SourceEvidence(crate::automation::EvidenceRequest),
        #[serde(rename = "prepare_discovered_change")]
        PrepareDiscovered(crate::automation_change::PrepareDiscovered),
        #[serde(rename = "validate_model")]
        Validate(crate::automation::Validate),
        #[serde(rename = "recover_operation")]
        Recover(crate::automation_change::Recover),
        #[serde(rename = "recover_document")]
        RecoverDocument(crate::automation_change::Recover),
        #[serde(rename = "describe_command")]
        Describe(Description),
        #[serde(rename = "search_commands")]
        Search(CommandQuery),
        #[serde(rename = "get_native_schema")]
        NativeSchema,
        /// Compatibility for the local MCP adapter's explicit
        /// `--presentation full`; never advertised as a command.
        #[serde(rename = "get_native_schema_full")]
        NativeSchemaFull(GsmEmpty),
        #[serde(rename = "list_instances")]
        Instances,
        #[serde(rename = "prepare_native_change")]
        PrepareNative(crate::automation_change::PrepareNative),
        #[serde(rename = "save_project")]
        Save(FileParams),
        #[serde(rename = "reopen_project")]
        Reopen(FileParams),
        #[serde(rename = "prepare_change")]
        Prepare(crate::automation_change::Prepare),
        #[serde(rename = "commit_change")]
        Commit(crate::automation_change::Commit),
        #[serde(rename = "get_operation")]
        Operation(crate::automation_change::Operation),
        #[serde(rename = "undo_operation")]
        Undo(crate::automation_change::Operation),
        #[serde(rename = "cancel_operation")]
        Cancel(crate::automation_change::Cancel),
        #[serde(rename = "get_context")]
        Context(Target),
        #[serde(rename = "query_model")]
        Query(QueryWire),
        #[serde(rename = "query_schedule")]
        QuerySchedule(crate::automation::ScheduleQuery),
        #[serde(rename = "invoke_workbench_command")]
        InvokeWorkbench(WorkbenchInvoke),
        #[serde(rename = "get_workbench_operation")]
        WorkbenchOperation(WorkbenchOperation),
        #[serde(rename = "list_workbench_commands")]
        WorkbenchCommands(Target),
        #[serde(rename = "get_target")]
        Target,
    }
    fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        D: serde::Deserializer<'de>,
        T: Deserialize<'de>,
    {
        Ok(Some(Option::<T>::deserialize(deserializer)?))
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ControlPackWire {
        output_dir: String,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        channels: Option<Vec<crate::control_pack::ControlChannel>>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RenderViewSnapshotWire {
        target: Target,
        expected_revision: u64,
        view: crate::view_snapshot::View,
        #[serde(default)]
        output_path: Option<String>,
        #[serde(default)]
        max_width: Option<u32>,
        #[serde(default)]
        render_style: crate::view_snapshot::RenderStyle,
        #[serde(default)]
        crop: Option<[f64; 4]>,
        #[serde(default)]
        sun_direction: Option<[f64; 3]>,
        #[serde(default)]
        shadows: Option<bool>,
        #[serde(default)]
        show_zones: bool,
        #[serde(default)]
        control_pack: Option<ControlPackWire>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct QueryWire {
        #[serde(default)]
        design_scope: crate::view_settings::DesignOptionScope,
        target: Target,
        expected_revision: u64,
        #[serde(default)]
        ids: Vec<u64>,
        #[serde(default)]
        semantic_keys: Option<Vec<String>>,
        kind: Option<String>,
        story: Option<u32>,
        region: Option<crate::automation::Region>,
        fields: Vec<String>,
        limit: usize,
        cursor: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct GetDesignBriefParams {
        target: Target,
        expected_revision: u64,
        #[serde(default)]
        audit_profile: Option<crate::model_audit::AuditProfile>,
        #[serde(default)]
        max_bytes: Option<usize>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SetElementGovernanceParams {
        target: Target,
        expected_revision: u64,
        #[serde(default)]
        element_id: Option<u64>,
        #[serde(default)]
        by_semantic_key: Option<String>,
        #[serde(default, deserialize_with = "deserialize_double_option")]
        semantic_key: Option<Option<String>>,
        #[serde(default, deserialize_with = "deserialize_double_option")]
        scope: Option<Option<String>>,
        #[serde(default, deserialize_with = "deserialize_double_option")]
        manual_lock: Option<Option<bool>>,
    }
    #[derive(Clone, Copy, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum BranchAction {
        Fork,
        Switch,
        List,
        Diff,
        Commit,
        Discard,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ManageBranchesParams {
        target: Target,
        expected_revision: u64,
        action: BranchAction,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        from_branch: Option<String>,
        #[serde(default)]
        to_base: bool,
    }
    pub struct BranchPending {
        params: ManageBranchesParams,
        reply: SyncSender<Value>,
    }
    pub struct ExploreBranchPending {
        params: crate::oadp::branches::ExploreBranchesParams,
        reply: SyncSender<Value>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct GsmEmpty {}
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct MassSpacesQuery {
        target: Target,
        expected_revision: u64,
        mass: Option<u64>,
        zone: Option<u64>,
        offset: usize,
        limit: usize,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct TaskUpdatesQuery {
        target: Target,
        expected_revision: u64,
        offset: usize,
        limit: usize,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct DesignReviewsQuery {
        target: Target,
        expected_revision: u64,
        #[serde(default)]
        offset: usize,
        #[serde(default)]
        limit: usize,
        #[serde(default)]
        review_id: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Description {
        instance_id: String,
        project_id: String,
        document_session_id: u64,
        command: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct CommandQuery {
        target: Target,
        #[serde(default)]
        query: String,
        limit: usize,
        cursor: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct ObjectTaskOperationsQuery {
        target: Target,
        expected_revision: u64,
        request_id: String,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct FileParams {
        pub target: Target,
        pub expected_revision: u64,
        pub filename: String,
    }
    pub struct FilePending {
        pub params: FileParams,
        pub reopen: bool,
        pub reply: SyncSender<Value>,
    }
    struct Pending {
        request: Request,
        reply: SyncSender<Value>,
    }
    type Wake = Arc<dyn Fn() + Send + Sync>;
    include!("automation_ipc/workbench.rs");
    include!("automation_ipc/environment.rs");
    include!("automation_ipc/parametric.rs");
    include!("automation_ipc/object_task.rs");
    pub struct Endpoint {
        build_identity: Value,
        receiver: Receiver<Pending>,
        source_return: SyncSender<Pending>,
        pub files: Vec<FilePending>,
        pub workbench_pending: Vec<WorkbenchPending>,
        branch_ops: Vec<BranchPending>,
        explore_branch_ops: Vec<ExploreBranchPending>,
        /// Latest derived desktop viewport camera snapshot; never persisted.
        viewport_camera: Option<crate::viewpoint_api::ViewportCamera>,
        /// Latest derived presentation effect; no second project or history.
        pub worksheet_navigation_effects:
            Option<crate::application_host::worksheet_navigation::WorksheetNavigationEffects>,
        workbench_receipts: std::collections::HashMap<String, WorkbenchReceipt>,
        idempotency_receipts: std::collections::HashMap<(String, String), (String, Value)>,
        pub documents: Vec<(crate::automation_change::Recover, SyncSender<Value>)>,
        service: ReadService,
        changes: std::rc::Rc<std::cell::RefCell<crate::automation_change::ChangeService>>,
        stop: Arc<AtomicBool>,
        source_read_busy: Arc<AtomicBool>,
        publication_busy: Arc<AtomicBool>,
        snapshot_busy: Arc<AtomicBool>,
        ifc_export_busy: Arc<AtomicBool>,
        audit_busy: Arc<AtomicBool>,
        /// Elements produced by an audit with highlight_findings=true; applied
        /// on the next host poll through Editor::set_selection.
        pending_highlight: Arc<Mutex<Option<Vec<u64>>>>,
        gsm_read_busy: Arc<AtomicBool>,
        gsm_evaluation_busy: Arc<AtomicBool>,
        path: PathBuf,
        /// Only the Unix socket owner checks device/inode identity on drop.
        #[cfg_attr(not(unix), allow(dead_code))]
        socket_identity: (u64, u64),
        worker: Option<thread::JoinHandle<()>>,
        wake: Arc<Mutex<Option<Wake>>>,
        /// Headless transports keep file requests (save/reopen) inside the same
        /// bounded scope directory the desktop dialog would use. Never a socket.
        file_root: Option<PathBuf>,
        bound_file: Option<PathBuf>,
    }
    /// Public aggregate discovery is a compact directory, not the 130 KiB
    /// union of every geometry schema. Each geometry/edit keeps its complete
    /// validation schema behind `describe_command`.
    fn native_batch_catalog_schema() -> Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "description": "Compact catalog of prepare_native_change. For the exact schema of geometry.kind or an edit.operation, call describe_command with that command name, then repeat describe_command with the instance_id/project_id/document_session_id and command.",
            "required": ["version", "creates", "edits"],
            "properties": {
                "version": {"type": "integer", "const": 1},
                "allowed_scopes": {"type": "array", "items": {"type": "string"}, "description": "Optional governance scope allowlist; out-of-scope edits fail with SCOPE_VIOLATION."},
                "creates": {
                    "type": "array",
                    "description": "Named geometry templates. geometry.kind selects a describe_command name.",
                    "items": {
                        "type": "object",
                        "required": ["name", "story", "layer", "material", "geometry"],
                        "properties": {
                            "name": {"type": "string", "minLength": 1, "maxLength": 64},
                            "story": {"type": "integer", "minimum": 0},
                            "layer": {"type": "integer", "minimum": 0},
                            "material": {"type": "string", "description": "Built-in snake_case material name or a project surface name defined with operation=upsert_surface."},
                            "semantic_key": {"type": ["string", "null"], "description": "Optional unique handle (also usable in Reference {kind:'semantic_key',value})."},
                            "scope": {"type": ["string", "null"], "description": "Optional governance scope tag (e.g. shell, interior)."},
                            "manual_lock": {"type": "boolean", "description": "Optional initial manual lock flag (default false)."},
                            "geometry": {"type": "object", "description": "Call describe_command(command=<geometry.kind>) for the complete variant schema."}
                        }
                    }
                },
                "edits": {
                    "type": "array",
                    "description": "Typed edit operations; use describe_command(command=<edit.operation>) for each complete schema.",
                    "items": {"type": "object"}
                }
            }
        })
    }
    fn deferred_schema(scope: &str) -> Value {
        json!({
            "type": "object",
            "description": format!("Compact native schema catalog omits this full schema ({scope}). Use describe_command with an explicit command name for complete validation schemas."),
            "x-openarchi-schema-catalog": "describe_command"
        })
    }
    fn raw_native_schema_response(environment_available: bool) -> Value {
        // Build the compact catalog entry-by-entry; one giant json! literal
        // exceeds the macro recursion limit after adding the discovery guide.
        let mut result = serde_json::Map::new();
        let mut put = |key: &str, value: Value| {
            result.insert(key.to_owned(), value);
        };
        put("publication_version", json!(1));
        put("camera_version", json!(1));
        put("viewpoint_ext_version", json!(1));
        put("drawing_version", json!(1));
        put("figure_version", json!(1));
        put(
            "workbench_invoke_schema",
            json!(schemars::schema_for!(WorkbenchInvoke)),
        );
        put(
            "worksheet_navigation_schema",
            json!(schemars::schema_for!(
                crate::application_host::worksheet_navigation::NavigateWorksheet
            )),
        );
        put("object_tool_version", json!(1));
        put("object_tool_schema", json!(schemars::schema_for!(Target)));
        put("gsm_evaluation_version", json!(1));
        put(
            "gsm_evaluation_schema",
            json!(schemars::schema_for!(crate::gsm::query::Request)),
        );
        put("gsm_library_version", json!(1));
        put(
            "surface_catalog_schema",
            json!(schemars::schema_for!(crate::gsm::surface_catalog::Inspect)),
        );
        put(
            "gsm_inspect_schema",
            json!(schemars::schema_for!(crate::gsm::catalog::Inspect)),
        );
        put(
            "gsm_query_schema",
            json!(schemars::schema_for!(crate::gsm::catalog::Query)),
        );
        put("script_version", json!(1));
        put("script_max_source_version", json!(2));
        put("script_max_outputs", json!(256));
        put(
            "script_prepare_schema",
            json!(schemars::schema_for!(crate::scripting::Prepare)),
        );
        put(
            "script_inspect_schema",
            json!(schemars::schema_for!(crate::scripting::Inspect)),
        );
        put("schema", native_batch_catalog_schema());
        put(
            "discovered_schema",
            deferred_schema("prepare_discovered_change"),
        );
        put(
            "commands",
            json!(crate::automation_registry::command_names()),
        );
        put("prepare_output_schema", deferred_schema("preview output"));
        put("spatial_intent_schema", crate::automation::intent::schema());
        put(
            "mass_intent_schema",
            crate::automation::intent::mass_schema(),
        );
        put(
            "parametric_proposal_schema",
            crate::automation::intent::parametric_schema(),
        );
        put(
            "declared_check_preview_checks_schema",
            json!(schemars::schema_for!(Vec<crate::constraints::Preview>)),
        );
        put(
            "task_update_schema",
            crate::automation::intent::update_schema(),
        );
        put("plugin_job_read_version", json!(1));
        put("mass_space_read_version", json!(1));
        put(
            "environment_proposal_version",
            json!(if environment_available { 1 } else { 0 }),
        );
        put(
            "environment_proposal_schema",
            json!(schemars::schema_for!(EnvironmentPropose)),
        );
        put("version", json!(1));
        put("target_schema", json!(schemars::schema_for!(Target)));
        put(
            "workflow",
            json!([
                "get_target",
                "get_context",
                "search_commands",
                "describe_command",
                "prepare_native_change",
                "commit_change",
                "get_operation",
                "undo_operation",
                "cancel_operation"
            ]),
        );
        put("schema_mode", json!("catalog"));
        put(
            "schema_discovery",
            json!({"command":"describe_command","target_fields":["instance_id","project_id","document_session_id"],"detail":"command"}),
        );
        json!({"result": Value::Object(result)})
    }
    // Compatibility only: --presentation full in the local MCP adapter can
    // still retrieve the old 130 KiB aggregate without changing the compact
    // default or any validation schema.
    fn raw_full_native_schema_response(environment_available: bool) -> Value {
        json!({"result":{"publication_version":1,"camera_version":1,"viewpoint_ext_version":1,"drawing_version":1,"figure_version":1,"workbench_invoke_schema":schemars::schema_for!(WorkbenchInvoke),"worksheet_navigation_schema":schemars::schema_for!(crate::application_host::worksheet_navigation::NavigateWorksheet),"object_tool_version":1,"object_tool_schema":schemars::schema_for!(Target),"gsm_evaluation_version":1,"gsm_evaluation_schema":schemars::schema_for!(crate::gsm::query::Request),"gsm_library_version":1,"surface_catalog_schema":schemars::schema_for!(crate::gsm::surface_catalog::Inspect),"gsm_inspect_schema":schemars::schema_for!(crate::gsm::catalog::Inspect),"gsm_query_schema":schemars::schema_for!(crate::gsm::catalog::Query),"script_version":1,"script_max_source_version":2,"script_max_outputs":256,"script_prepare_schema":schemars::schema_for!(crate::scripting::Prepare),"script_inspect_schema":schemars::schema_for!(crate::scripting::Inspect),"schema":crate::automation_registry::schema(),"discovered_schema":crate::automation_registry::discovered_schema(),"commands":crate::automation_registry::command_names(),"prepare_output_schema":crate::automation_registry::preview_schema(),"spatial_intent_schema":crate::automation::intent::schema(),"mass_intent_schema":crate::automation::intent::mass_schema(),"parametric_proposal_schema":crate::automation::intent::parametric_schema(),"declared_check_preview_checks_schema":schemars::schema_for!(Vec<crate::constraints::Preview>),"task_update_schema":crate::automation::intent::update_schema(),"plugin_job_read_version":1,"mass_space_read_version":1,"environment_proposal_version":if environment_available{1}else{0},"environment_proposal_schema":schemars::schema_for!(EnvironmentPropose),"version":1}})
    }
    fn native_schema_response(environment_available: bool) -> Value {
        let mut response = raw_native_schema_response(environment_available);
        for (name, value) in response["result"].as_object_mut().unwrap() {
            // Keep the compact discovery guide readable; compact the small
            // specialized schemas exactly as before without changing their
            // validation constraints or their use by MCP.
            if name.ends_with("_schema")
                && !matches!(
                    name.as_str(),
                    "schema" | "discovered_schema" | "prepare_output_schema"
                )
            {
                strip_schema_annotations(value, true, true);
                share_repeated_schema_nodes(value);
            }
        }
        response
    }
    fn full_native_schema_response(environment_available: bool) -> Value {
        let mut response = raw_full_native_schema_response(environment_available);
        for (name, value) in response["result"].as_object_mut().unwrap() {
            if name == "schema" || name.ends_with("_schema") {
                strip_schema_annotations(value, true, true);
                if matches!(
                    name.as_str(),
                    "schema" | "discovered_schema" | "prepare_output_schema"
                ) {
                    inline_single_use_defs(value);
                }
                share_repeated_schema_nodes(value);
            }
        }
        response
    }
    fn strip_schema_annotations(schema: &mut Value, descriptions: bool, defaults: bool) {
        let Some(object) = schema.as_object_mut() else {
            return;
        };
        object.remove("title");
        if descriptions {
            object.remove("description");
        }
        // Defaults are annotations, never validation constraints. The
        // aggregate omits them to retain the complete command schema inside
        // the existing transport limit; describe_command keeps exact defaults.
        // Do not descend into literal default/example data as schema nodes.
        if defaults {
            object.remove("$schema");
            object.remove("default");
            // An unrestricted additionalProperties schema is identical to omission.
            if object.get("additionalProperties") == Some(&Value::Bool(true)) {
                object.remove("additionalProperties");
            }
            // A string const already enforces its type. Retain every actual
            // constraint while avoiding a repeated type on each tagged variant.
            if object.get("const").is_some_and(Value::is_string)
                && object.get("type").and_then(Value::as_str) == Some("string")
            {
                object.remove("type");
            }
            // A nonempty string enum already excludes every non-string value.
            // Retain the enum and all length/pattern constraints unchanged.
            if object.get("type").and_then(Value::as_str) == Some("string")
                && object
                    .get("enum")
                    .and_then(Value::as_array)
                    .is_some_and(|v| !v.is_empty() && v.iter().all(Value::is_string))
            {
                object.remove("type");
            }
            // Rust numeric format labels are nonstandard annotations. Keep
            // actual type/minimum/maximum constraints and nonnumeric formats.
            if object
                .get("format")
                .and_then(Value::as_str)
                .is_some_and(|s| {
                    [
                        "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16",
                        "uint32", "uint64", "float", "double",
                    ]
                    .contains(&s)
                })
            {
                object.remove("format");
            }
        }
        for key in [
            "$defs",
            "definitions",
            "properties",
            "patternProperties",
            "dependentSchemas",
        ] {
            if let Some(children) = object.get_mut(key).and_then(Value::as_object_mut) {
                for value in children.values_mut() {
                    strip_schema_annotations(value, descriptions, defaults);
                }
            }
        }
        for key in [
            "items",
            "additionalProperties",
            "not",
            "contains",
            "if",
            "then",
            "else",
            "propertyNames",
            "unevaluatedProperties",
            "unevaluatedItems",
            "contentSchema",
        ] {
            if let Some(child) = object.get_mut(key) {
                strip_schema_annotations(child, descriptions, defaults);
            }
        }
        for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
            if let Some(children) = object.get_mut(key).and_then(Value::as_array_mut) {
                for value in children {
                    strip_schema_annotations(value, descriptions, defaults);
                }
            }
        }
        if defaults {
            compact_required_closed_object(object);
            lift_common_schema_assertions(object);
        }
    }

    // When every declared property is required, the object must contain those
    // N distinct names. maxProperties=N then excludes all other names exactly
    // as additionalProperties=false does. Keep `properties` and `required`, so
    // evaluated-property annotations and property validation are unchanged.
    // Optional names or patternProperties invalidate this equivalence.
    fn compact_required_closed_object(object: &mut serde_json::Map<String, Value>) {
        if object.get("additionalProperties") != Some(&Value::Bool(false))
            || object
                .get("patternProperties")
                .is_some_and(|v| v.as_object().is_none_or(|m| !m.is_empty()))
        {
            return;
        }
        let Some(properties) = object.get("properties").and_then(Value::as_object) else {
            return;
        };
        let required = object.get("required").and_then(Value::as_array);
        if object.get("required").is_some() && required.is_none()
            || required.is_some_and(|a| a.iter().any(|v| !v.is_string()))
            || properties
                .keys()
                .any(|name| !required.is_some_and(|a| a.contains(&json!(name))))
        {
            return;
        }
        let count = properties.len() as u64;
        let count = match object.get("maxProperties") {
            None => count,
            Some(value) => match value.as_u64() {
                Some(maximum) => maximum.min(count),
                None => return,
            },
        };
        object.remove("additionalProperties");
        object.insert("maxProperties".into(), json!(count));
    }

    /// C AND oneOf(X_i) is identical to oneOf(C AND X_i); the same
    /// distributive law holds for anyOf. Only lift independent assertions:
    /// properties/additionalProperties/unevaluated* must retain their scopes.
    fn lift_common_schema_assertions(object: &mut serde_json::Map<String, Value>) {
        for keyword in ["oneOf", "anyOf"] {
            let Some(branches) = object.get(keyword).and_then(Value::as_array) else {
                continue;
            };
            if branches.len() < 2 || branches.iter().any(|v| !v.is_object()) {
                continue;
            }
            let common_type = branches[0]
                .get("type")
                .filter(|value| {
                    branches.iter().all(|b| b.get("type") == Some(*value))
                        && object.get("type").is_none_or(|parent| parent == *value)
                })
                .cloned();
            let parent_required_valid = object
                .get("required")
                .is_none_or(|v| v.as_array().is_some_and(|a| a.iter().all(Value::is_string)));
            let common_required =
                if parent_required_valid {
                    branches[0]
                        .get("required")
                        .and_then(Value::as_array)
                        .filter(|a| a.iter().all(Value::is_string))
                        .map(|first| {
                            first
                                .iter()
                                .filter(|field| {
                                    branches.iter().all(|b| {
                                        b.get("required").and_then(Value::as_array).is_some_and(
                                            |a| a.iter().all(Value::is_string) && a.contains(field),
                                        )
                                    })
                                })
                                .cloned()
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
            let common_max_properties = branches[0]
                .get("maxProperties")
                .filter(|value| {
                    value.as_u64().is_some()
                        && branches
                            .iter()
                            .all(|b| b.get("maxProperties") == Some(*value))
                        && object
                            .get("maxProperties")
                            .is_none_or(|parent| parent == *value)
                })
                .cloned();
            if let Some(value) = &common_type {
                object.insert("type".into(), value.clone());
            }
            if let Some(value) = &common_max_properties {
                object.insert("maxProperties".into(), value.clone());
            }
            if !common_required.is_empty() {
                let required = object
                    .entry("required")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .unwrap();
                for field in &common_required {
                    if !required.contains(field) {
                        required.push(field.clone());
                    }
                }
            }
            let branches = object.get_mut(keyword).unwrap().as_array_mut().unwrap();
            for branch in branches {
                let branch = branch.as_object_mut().unwrap();
                if common_type.is_some() {
                    branch.remove("type");
                }
                if common_max_properties.is_some() {
                    branch.remove("maxProperties");
                }
                if !common_required.is_empty() {
                    let required = branch.get_mut("required").unwrap().as_array_mut().unwrap();
                    required.retain(|field| !common_required.contains(field));
                    if required.is_empty() {
                        branch.remove("required");
                    }
                }
            }
        }
    }

    fn visit_schema_nodes(value: &mut Value, action: &mut impl FnMut(&mut Value)) {
        if !value.is_object() {
            return;
        }
        action(value);
        for key in [
            "$defs",
            "definitions",
            "properties",
            "patternProperties",
            "dependentSchemas",
        ] {
            if let Some(map) = value.get_mut(key).and_then(Value::as_object_mut) {
                for child in map.values_mut() {
                    visit_schema_nodes(child, action);
                }
            }
        }
        for key in [
            "items",
            "additionalProperties",
            "not",
            "contains",
            "if",
            "then",
            "else",
            "propertyNames",
            "unevaluatedProperties",
            "unevaluatedItems",
            "contentSchema",
        ] {
            if let Some(child) = value.get_mut(key) {
                visit_schema_nodes(child, action);
            }
        }
        for key in ["allOf", "anyOf", "oneOf", "prefixItems"] {
            if let Some(items) = value.get_mut(key).and_then(Value::as_array_mut) {
                for child in items {
                    visit_schema_nodes(child, action);
                }
            }
        }
    }

    fn has_scoped_schema_references(root: &mut Value) -> bool {
        let mut has_scoped = false;
        visit_schema_nodes(root, &mut |value| {
            let map = value.as_object().unwrap();
            has_scoped |= [
                "$id",
                "$anchor",
                "$dynamicRef",
                "$dynamicAnchor",
                "$recursiveRef",
                "$recursiveAnchor",
            ]
            .iter()
            .any(|key| map.contains_key(*key))
                || map.get("$ref").is_some_and(|reference| {
                    reference
                        .as_str()
                        .and_then(|s| s.strip_prefix("#/$defs/"))
                        .is_none_or(|name| name.is_empty() || name.contains('/'))
                });
        });
        has_scoped
    }

    // Inline non-recursive `$defs` referenced zero or one time in aggregate
    // command/preview schemas before repeated-node factoring. Validation is
    // unchanged; recursive or scoped schemas remain untouched.
    fn inline_single_use_defs(root: &mut Value) {
        if !root.is_object() || has_scoped_schema_references(root) {
            return;
        }
        for _ in 0..256 {
            let Some(def_keys) = root
                .get("$defs")
                .and_then(Value::as_object)
                .map(|m| m.keys().cloned().collect::<Vec<_>>())
            else {
                break;
            };
            let mut ref_counts = std::collections::BTreeMap::<String, usize>::new();
            let mut pure_ref_counts = std::collections::BTreeMap::<String, usize>::new();
            visit_schema_nodes(root, &mut |value| {
                let map = value.as_object().unwrap();
                if let Some(name) = map
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|s| s.strip_prefix("#/$defs/"))
                {
                    *ref_counts.entry(name.to_owned()).or_default() += 1;
                    if map.len() == 1 {
                        *pure_ref_counts.entry(name.to_owned()).or_default() += 1;
                    }
                }
            });
            let mut changed = false;
            for key in def_keys {
                let total = ref_counts.get(&key).copied().unwrap_or(0);
                if total == 0 {
                    if let Some(defs) = root.get_mut("$defs").and_then(Value::as_object_mut) {
                        defs.remove(&key);
                        changed = true;
                    }
                    continue;
                }
                if total == 1 && pure_ref_counts.get(&key).copied().unwrap_or(0) == 1 {
                    let Some(def_value) = root
                        .get_mut("$defs")
                        .and_then(Value::as_object_mut)
                        .and_then(|defs| defs.remove(&key))
                    else {
                        continue;
                    };
                    // Refuse self-recursive inlining.
                    let mut self_ref = false;
                    let mut probe = def_value.clone();
                    let target_ref = format!("#/$defs/{key}");
                    visit_schema_nodes(&mut probe, &mut |node| {
                        if node.get("$ref").and_then(Value::as_str) == Some(target_ref.as_str()) {
                            self_ref = true;
                        }
                    });
                    if self_ref {
                        root.get_mut("$defs")
                            .and_then(Value::as_object_mut)
                            .unwrap()
                            .insert(key, def_value);
                        continue;
                    }
                    let mut replaced = false;
                    visit_schema_nodes(root, &mut |node| {
                        if !replaced
                            && node.as_object().is_some_and(|m| {
                                m.len() == 1
                                    && m.get("$ref").and_then(Value::as_str)
                                        == Some(target_ref.as_str())
                            })
                        {
                            *node = def_value.clone();
                            replaced = true;
                        }
                    });
                    if replaced {
                        changed = true;
                    } else {
                        root.get_mut("$defs")
                            .and_then(Value::as_object_mut)
                            .unwrap()
                            .insert(key, def_value);
                    }
                }
            }
            if !changed {
                break;
            }
        }
        if root
            .get("$defs")
            .and_then(Value::as_object)
            .is_some_and(serde_json::Map::is_empty)
        {
            root.as_object_mut().unwrap().remove("$defs");
        }
    }

    // Factor identical schema nodes within each self-contained schema. Existing
    // named definitions and validation constraints remain present. Never walk
    // literal examples/defaults, nor move nodes introducing a reference scope.
    fn share_repeated_schema_nodes(root: &mut Value) {
        if !root.is_object() || has_scoped_schema_references(root) {
            return;
        }
        for sequence in 0..96 {
            // Compact internal names keep standard self-contained JSON-pointer
            // refs. Original named definitions are never renamed or removed.
            let name = if sequence < 52 {
                (b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"[sequence] as char)
                    .to_string()
            } else {
                format!("_{}", sequence - 52)
            };
            if root
                .get("$defs")
                .is_some_and(|defs| defs.get(&name).is_some())
            {
                continue;
            }
            let reference = json!({"$ref":format!("#/$defs/{name}")});
            let reference_len = serde_json::to_vec(&reference).unwrap().len();
            // Creating the first definitions map costs ten additional bytes
            // beyond the per-entry estimate; otherwise tiny schemas can grow.
            let definitions_overhead = if root.get("$defs").is_none() { 10 } else { 0 };
            let mut counts = std::collections::BTreeMap::<String, usize>::new();
            visit_schema_nodes(root, &mut |value| {
                let map = value.as_object().unwrap();
                if ![
                    "$defs",
                    "definitions",
                    "$id",
                    "$anchor",
                    "$dynamicRef",
                    "$dynamicAnchor",
                ]
                .iter()
                .any(|k| map.contains_key(*k))
                {
                    *counts
                        .entry(serde_json::to_string(value).unwrap())
                        .or_default() += 1;
                }
            });
            let best = counts
                .into_iter()
                .filter_map(|(text, count)| {
                    let gain = (text.len() as i64 - reference_len as i64) * count as i64
                        - text.len() as i64
                        - name.len() as i64
                        - 4
                        - definitions_overhead;
                    (count > 1 && gain > 0).then_some((gain, text))
                })
                .max();
            let Some((_, text)) = best else {
                break;
            };
            let definition: Value = serde_json::from_str(&text).unwrap();
            visit_schema_nodes(root, &mut |value| {
                if *value == definition {
                    *value = reference.clone();
                }
            });
            let definitions = root
                .as_object_mut()
                .unwrap()
                .entry("$defs")
                .or_insert_with(|| json!({}));
            definitions
                .as_object_mut()
                .unwrap()
                .insert(name, definition);
        }
    }
    #[cfg(test)]
    mod schema_budget_tests {
        use super::*;
        // Small independent truth-table evaluator for the assertion vocabulary
        // exercised below. Unknown keywords panic rather than silently pass.
        fn accepts(schema: &Value, instance: &Value) -> bool {
            if let Some(value) = schema.as_bool() {
                return value;
            }
            let schema = schema.as_object().unwrap();
            for (key, value) in schema {
                let pass = match key.as_str() {
                    "type" => match value.as_str().unwrap() {
                        "object" => instance.is_object(),
                        "string" => instance.is_string(),
                        "integer" => instance.as_i64().is_some() || instance.as_u64().is_some(),
                        "null" => instance.is_null(),
                        other => panic!("Unsupported truth-table type {other}"),
                    },
                    "required" => instance.as_object().is_none_or(|object| {
                        value
                            .as_array()
                            .unwrap()
                            .iter()
                            .all(|name| object.contains_key(name.as_str().unwrap()))
                    }),
                    "properties" => instance.as_object().is_none_or(|object| {
                        value.as_object().unwrap().iter().all(|(name, schema)| {
                            object.get(name).is_none_or(|v| accepts(schema, v))
                        })
                    }),
                    "additionalProperties" => instance.as_object().is_none_or(|object| {
                        value == &Value::Bool(true)
                            || object.keys().all(|name| {
                                schema
                                    .get("properties")
                                    .and_then(Value::as_object)
                                    .is_some_and(|p| p.contains_key(name))
                            })
                    }),
                    "maxProperties" => instance
                        .as_object()
                        .is_none_or(|object| object.len() as u64 <= value.as_u64().unwrap()),
                    "const" => instance == value,
                    "oneOf" => {
                        value
                            .as_array()
                            .unwrap()
                            .iter()
                            .filter(|branch| accepts(branch, instance))
                            .count()
                            == 1
                    }
                    "anyOf" => value
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|branch| accepts(branch, instance)),
                    "allOf" => value
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|branch| accepts(branch, instance)),
                    "not" => !accepts(value, instance),
                    other => panic!("Unsupported truth-table keyword {other}"),
                };
                if !pass {
                    return false;
                }
            }
            true
        }

        #[test]
        fn lifted_assertions_preserve_boolean_empty_and_overlapping_branch_semantics() {
            let branch_a = json!({"type":"object","properties":{"kind":{"const":"a"},"n":{"type":"integer"}},"required":["kind","n"],"additionalProperties":false});
            let branch_b = json!({"type":"object","properties":{"kind":{"const":"b"},"n":{"type":"integer"}},"required":["kind","n"],"additionalProperties":false});
            let cases = [
                json!({"oneOf":[branch_a.clone(),branch_b.clone()]}),
                json!({"anyOf":[branch_a.clone(),branch_b]}),
                json!({"oneOf":[branch_a.clone(),branch_a.clone()]}),
                json!({"anyOf":[branch_a.clone(),branch_a.clone()]}),
                json!({"oneOf":[true,branch_a.clone()]}),
                json!({"oneOf":[false,branch_a.clone()]}),
                json!({"anyOf":[false,branch_a]}),
                json!({"oneOf":[]}),
                json!({"anyOf":[]}),
                json!({"oneOf":[{},{}]}),
                json!({"anyOf":[{},{}]}),
                json!({"oneOf":[{"type":"object","required":["kind"]},{"type":"string"}]}),
                json!({"type":"string","oneOf":[{"type":"object"},{"type":"object","required":["x"]}]}),
                json!({"type":"object","properties":{"x":{}},"required":["x"],"additionalProperties":false,"maxProperties":0}),
                json!({"type":"object","properties":{},"additionalProperties":false}),
                json!({"type":"object","properties":{"x":{},"optional":{}},"required":["x"],"additionalProperties":false}),
            ];
            let values = [
                json!(null),
                json!(true),
                json!(3),
                json!("a"),
                json!([]),
                json!({}),
                json!({"kind":"a"}),
                json!({"kind":"a","n":1}),
                json!({"kind":"b","n":2}),
                json!({"kind":"a","n":"bad"}),
                json!({"kind":"a","n":1,"extra":1}),
                json!({"x":1}),
                json!({"x":1,"optional":2}),
                json!({"x":1,"extra":2}),
            ];
            for original in cases {
                let mut compact = original.clone();
                strip_schema_annotations(&mut compact, true, true);
                for value in &values {
                    assert_eq!(
                        accepts(&original, value),
                        accepts(&compact, value),
                        "{original} -> {compact}, instance {value}"
                    );
                }
            }
            let mut pattern = json!({"properties":{"x":{}},"required":["x"],"patternProperties":{"^extra":{}},"additionalProperties":false});
            let before = pattern.clone();
            compact_required_closed_object(pattern.as_object_mut().unwrap());
            assert_eq!(pattern, before, "Pattern properties can admit extra names");
        }

        #[test]
        fn literal_scope_markers_are_not_schema_scopes_and_short_names_do_not_collide() {
            let repeated = json!({"type":"integer","minimum":0,"maximum":10000000});
            let original = json!({"$defs":{"a":{"type":"string"}},"properties":{"$id":repeated.clone(),"x":repeated.clone(),"y":repeated},"default":{"$id":"literal.json","$ref":"#/not-a-schema-reference"},"examples":[{"$anchor":"literal"}]});
            let mut actual = original.clone();
            share_repeated_schema_nodes(&mut actual);
            assert!(
                serde_json::to_vec(&actual).unwrap().len()
                    < serde_json::to_vec(&original).unwrap().len()
            );
            assert_eq!(actual["$defs"]["a"], original["$defs"]["a"]);
            assert_eq!(actual["default"], original["default"]);
            let mut added = actual["$defs"].as_object().unwrap().clone();
            added.remove("a");
            actual["$defs"]
                .as_object_mut()
                .unwrap()
                .retain(|name, _| name == "a");
            expand_added_refs(&mut actual, &added, 0);
            assert_eq!(actual, original);
            let mut small = json!({"properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}}});
            let original_len = serde_json::to_vec(&small).unwrap().len();
            share_repeated_schema_nodes(&mut small);
            assert!(serde_json::to_vec(&small).unwrap().len() <= original_len);
        }
        fn expand_added_refs(
            value: &mut Value,
            definitions: &serde_json::Map<String, Value>,
            depth: usize,
        ) {
            assert!(depth < 128, "factoring must not introduce cycles");
            if let Some(name) = value
                .as_object()
                .filter(|map| map.len() == 1)
                .and_then(|map| map.get("$ref"))
                .and_then(Value::as_str)
                .and_then(|reference| reference.strip_prefix("#/$defs/"))
            {
                if let Some(definition) = definitions.get(name) {
                    *value = definition.clone();
                    expand_added_refs(value, definitions, depth + 1);
                    return;
                }
            }
            match value {
                Value::Object(map) => {
                    for child in map.values_mut() {
                        expand_added_refs(child, definitions, depth);
                    }
                }
                Value::Array(items) => {
                    for child in items {
                        expand_added_refs(child, definitions, depth);
                    }
                }
                _ => {}
            }
        }
        #[test]
        fn complete_native_schema_fits_the_unchanged_socket_budget() {
            for available in [false, true] {
                let raw = raw_native_schema_response(available);
                let compact = native_schema_response(available);
                let bytes = serde_json::to_vec(&compact).unwrap().len();
                println!(
                    "Native schema raw={} compact={bytes}",
                    serde_json::to_vec(&raw).unwrap().len()
                );
                if let Some(path) = std::env::var_os("OPENARCHI_SCHEMA_EVIDENCE") {
                    std::fs::write(path, serde_json::to_vec(&compact).unwrap()).unwrap();
                }
                assert!(
                    bytes <= 40_000,
                    "Aggregate schema catalog exceeds 40,000-byte budget: {bytes}"
                );
                assert_eq!(raw["result"]["commands"], compact["result"]["commands"]);
                assert_eq!(
                    raw["result"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .collect::<Vec<_>>(),
                    compact["result"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .collect::<Vec<_>>()
                );
                assert_eq!(compact["result"]["schema_mode"], "catalog");
                assert!(
                    compact["result"]["schema"]["description"]
                        .as_str()
                        .is_some_and(|text| text.contains("describe_command"))
                );
                assert!(compact["result"]["schema"].get("$defs").is_none());
                assert!(compact["result"]["schema"]["properties"]["creates"].is_object());
                assert_eq!(
                    compact["result"]["target_schema"],
                    compact["result"]["object_tool_schema"]
                );
                assert!(
                    compact["result"]["workflow"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|name| name == "describe_command")
                );
                assert!(
                    compact["result"]["environment_proposal_schema"]["$defs"]["Configuration"]
                        .is_object()
                );
                assert!(compact["result"]["spatial_intent_schema"]["$defs"].is_object());
                assert!(compact["result"]["task_update_schema"]["$defs"].is_object());
                let full = full_native_schema_response(available);
                assert!(full["result"]["schema"]["$defs"]["Geometry"].is_object());
                assert!(full["result"]["discovered_schema"]["$defs"].is_object());
                assert!(serde_json::to_vec(&full).unwrap().len() > 100_000);
                let wall = crate::automation_registry::describe("wall").unwrap();
                assert!(
                    wall["input_schema"]["$defs"]["WallSpec"].is_object()
                        || wall["input_schema"]["allOf"].is_array()
                );
                let curtain = crate::automation_registry::describe("curtain_wall").unwrap();
                assert!(curtain["input_schema"]["$defs"]["CurtainWallSpec"].is_object());
            }
            let mut extras = json!({"additionalProperties":true,"properties":{"closed":{"additionalProperties":false}}});
            strip_schema_annotations(&mut extras, true, true);
            assert_eq!(
                extras,
                json!({"properties":{"closed":{"additionalProperties":false}}})
            );
            let mut numeric = json!({"type":"number","format":"double","minimum":0});
            strip_schema_annotations(&mut numeric, true, true);
            assert_eq!(numeric, json!({"type":"number","minimum":0}));
            for scoped in [
                json!({"properties":{"nested":{"$id":"nested.json","properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}}}}}),
                json!({"$defs":{"A":{"properties":{"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0}}}},"$ref":"#/$defs/A/properties/x"}),
            ] {
                let mut untouched = scoped.clone();
                share_repeated_schema_nodes(&mut untouched);
                assert_eq!(untouched, scoped);
            }
            let mut bounds = json!({"type":"number","default":1.5,"minimum":1,"maximum":3});
            strip_schema_annotations(&mut bounds, true, true);
            assert_eq!(bounds, json!({"type":"number","minimum":1,"maximum":3}));
            let mut tag = json!({"type":"string","const":"copy_gsm","minLength":1});
            strip_schema_annotations(&mut tag, true, true);
            assert_eq!(tag, json!({"const":"copy_gsm","minLength":1}));
            let mut enumeration = json!({"type":"string","enum":["left","right"],"minLength":1});
            strip_schema_annotations(&mut enumeration, true, true);
            assert_eq!(enumeration, json!({"enum":["left","right"],"minLength":1}));
            let mut mismatch = json!({"type":"number","const":"must_still_reject"});
            strip_schema_annotations(&mut mismatch, true, true);
            assert_eq!(
                mismatch,
                json!({"type":"number","const":"must_still_reject"})
            );
            let mut schema = json!({"title":"annotation","type":"object","properties":{"title":{"title":"field annotation","type":"string"}},"default":{"title":"literal value"}});
            strip_schema_annotations(&mut schema, true, false);
            assert_eq!(
                schema,
                json!({"type":"object","properties":{"title":{"type":"string"}},"default":{"title":"literal value"}})
            );
        }
    }
    impl Endpoint {
        fn defer_cited_originals(
            &self,
            editor: &Editor,
            repository: Option<&crate::project_repository::Repository>,
            original: Request,
            commands: Vec<crate::command::ModelCommand>,
            reply: SyncSender<Value>,
        ) {
            let Some(repository) = repository else {
                let _ = reply.try_send(json!({"error":{"code":"CITED_ORIGINAL_UNAVAILABLE","message":"Reconnect the bound project sources or save the definition without running"},"operation_submitted":false}));
                return;
            };
            if self.source_read_busy.swap(true, Ordering::AcqRel) {
                let _ = reply.try_send(
                    json!({"error":{"code":"SOURCE_READER_BUSY"},"operation_submitted":false}),
                );
                return;
            }
            let repository = repository.clone();
            let sources = (
                repository.root().to_path_buf(),
                repository.source_context_identity().to_owned(),
            );
            let document_id = editor.project_identity().to_owned();
            let book = editor.project.rules.clone();
            let context = self.service.context_revision(editor);
            let sender = self.source_return.clone();
            let wake = self.wake.clone();
            let busy = self.source_read_busy.clone();
            let failed_reply = reply.clone();
            if thread::Builder::new()
                .name("openarchi-cited-admission".into())
                .spawn(move || {
                    let admission = crate::project_repository::constraints::guard_cited_runs(
                        &repository,
                        &document_id,
                        &book,
                        &commands,
                    );
                    let pending = Pending {
                        request: Request::CitedReady {
                            original: Box::new(original),
                            admission,
                            context,
                            sources,
                        },
                        reply,
                    };
                    if let Err(error) = sender.try_send(pending) {
                        busy.store(false, Ordering::Release);
                        let pending = match error {
                            mpsc::TrySendError::Full(p) | mpsc::TrySendError::Disconnected(p) => p,
                        };
                        let _ = pending.reply.try_send(
                            json!({"error":{"code":"HOST_BUSY"},"operation_submitted":false}),
                        );
                        return;
                    }
                    if let Some(callback) = wake.lock().ok().and_then(|v| v.clone()) {
                        callback();
                    }
                })
                .is_err()
            {
                self.source_read_busy.store(false, Ordering::Release);
                let _ = failed_reply.try_send(json!({"error":{"code":"SOURCE_READER_UNAVAILABLE"},"operation_submitted":false}));
            }
        }
        /// Read-only activity observation; never changes admission or authorization.
        pub fn source_reader_busy(&self) -> bool {
            self.source_read_busy.load(Ordering::Acquire)
        }
        pub fn socket_path(&self) -> &std::path::Path {
            &self.path
        }
        pub fn set_write_enabled(&mut self, enabled: bool, editor: &Editor) {
            if enabled {
                self.changes.borrow_mut().authorize_current(editor);
            } else {
                self.changes.borrow_mut().set_enabled(false);
            }
        }
        pub fn set_wake(&mut self, wake: impl Fn() + Send + Sync + 'static) {
            *self.wake.lock().expect("automation wake lock") = Some(Arc::new(wake));
        }
        pub fn set_viewport_camera(&mut self, camera: crate::viewpoint_api::ViewportCamera) {
            self.viewport_camera = Some(camera);
        }
        pub fn changes(
            &mut self,
        ) -> std::cell::RefMut<'_, crate::automation_change::ChangeService> {
            self.changes.borrow_mut()
        }
        #[cfg(unix)]
        pub fn bind_for_host(
            path: PathBuf,
            write_enabled: bool,
            journal_directory: Option<PathBuf>,
            host: &mut crate::application_host::ApplicationHost,
        ) -> std::io::Result<Self> {
            host.configure_operation_journal(journal_directory.clone())
                .map_err(std::io::Error::other)?;
            let mut endpoint = Self::bind_configured(path, write_enabled, journal_directory)?;
            endpoint.service = ReadService::new(host.operation_target().instance_id);
            endpoint.changes = host.operations.clone();
            if !write_enabled {
                endpoint.changes.borrow_mut().set_enabled(false);
            } else {
                endpoint.changes.borrow_mut().set_enabled(true);
            }
            Ok(endpoint)
        }
        /// Default application transport on the UI thread: native proposals and
        /// remote dispatch share this host's coordinator, grant and journal.
        #[cfg(unix)]
        pub fn bind_application(
            path: PathBuf,
            host: &mut crate::application_host::ApplicationHost,
        ) -> std::io::Result<Self> {
            let enabled = std::env::var("OPENARCHI_AUTOMATION_WRITE").as_deref() == Ok("1");
            let directory = std::env::var_os("OPENARCHI_AUTOMATION_JOURNAL_DIR")
                .map(PathBuf::from)
                .or_else(|| crate::platform::config_dir().map(|p| p.join("automation-journal")));
            Self::bind_for_host(path, enabled, directory, host)
        }
        #[cfg(unix)]
        pub fn bind(path: PathBuf) -> std::io::Result<Self> {
            let write_enabled = std::env::var("OPENARCHI_AUTOMATION_WRITE").as_deref() == Ok("1");
            let journal_directory = std::env::var_os("OPENARCHI_AUTOMATION_JOURNAL_DIR")
                .map(PathBuf::from)
                .or_else(|| crate::platform::config_dir().map(|p| p.join("automation-journal")));
            Self::bind_configured(path, write_enabled, journal_directory)
        }
        #[cfg(unix)]
        pub fn bind_configured(
            path: PathBuf,
            write_enabled: bool,
            journal_directory: Option<PathBuf>,
        ) -> std::io::Result<Self> {
            if journal_directory.as_ref().is_some_and(|p| !p.is_absolute())
                || (write_enabled && journal_directory.is_none())
            {
                return Err(std::io::Error::other(
                    "Absolute automation journal directory required",
                ));
            }

            // Require a fresh private directory; never alter an existing directory's permissions.
            let parent = path
                .parent()
                .ok_or_else(|| std::io::Error::other("socket requires parent"))?;
            fs::DirBuilder::new().mode(0o700).create(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
            let listener = UnixListener::bind(&path)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            listener.set_nonblocking(true)?;
            let mut random = [0u8; 16];
            fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
            let identity = random
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>();
            let (sender, receiver) = mpsc::sync_channel::<Pending>(16);
            let source_return = sender.clone();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            let wake = Arc::new(Mutex::new(None::<Wake>));
            let notify = wake.clone();
            let socket_metadata = fs::symlink_metadata(&path)?;
            let socket_identity = (socket_metadata.dev(), socket_metadata.ino());
            let worker = thread::spawn(move || {
                while !flag.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if stream.set_nonblocking(false).is_err() {
                                continue;
                            }
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                            let response = match read_frame(&mut stream, &flag).and_then(|line| {
                                serde_json::from_slice::<Request>(&line)
                                    .map_err(|_| "INVALID_REQUEST")
                            }) {
                                Err(code) => json!({"error":{"code":code}}),
                                Ok(request) => {
                                    let publication = match &request {
                                        Request::PublishPdf(p) => Some(p.clone()),
                                        _ => None,
                                    };
                                    let op_ctx = OperationTimeoutContext::of(&request);
                                    let wait = WaitKind::of(&request);
                                    let (reply, rx) = mpsc::sync_channel(1);
                                    match sender.try_send(Pending { request, reply }) {
                                        Err(_) => json!({"error":{"code":"HOST_BUSY"}}),
                                        Ok(()) => {
                                            let callback =
                                                notify.lock().ok().and_then(|value| value.clone());
                                            if let Some(callback) = callback {
                                                callback();
                                            }
                                            let deadline =
                                                std::time::Instant::now() + wait.timeout();
                                            loop {
                                                if flag.load(Ordering::Relaxed) {
                                                    break json!({"error":{"code":"HOST_STOPPED"}});
                                                }
                                                match rx.recv_timeout(Duration::from_millis(50)) {
                                                    Ok(value) => break value,
                                                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                        break json!({"error":{"code":"HOST_STOPPED"}});
                                                    }
                                                    Err(_) => {
                                                        if std::time::Instant::now() >= deadline {
                                                            break wait.timeout_response(
                                                                publication.as_ref(),
                                                                op_ctx.as_ref(),
                                                            );
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            };
                            if flag.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Ok(mut bytes) = serde_json::to_vec(&response) {
                                if bytes.len() > 128 * 1024 {
                                    bytes=serde_json::to_vec(&json!({"error":{"code":"OUTPUT_LIMIT","recovery":"Use a smaller projection/page or describe one registered command"}})).unwrap();
                                }
                                let _ = stream.write_all(&bytes);
                                let _ = stream.write_all(b"\n");
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20))
                        }
                        Err(_) => break,
                    }
                }
            });
            let mut changes =
                crate::automation_change::ChangeService::new(identity.clone(), write_enabled);
            if let Some(directory) = journal_directory {
                changes = changes.with_journal_directory(directory);
            }
            Ok(Self {
                build_identity: executable_identity(),
                receiver,
                source_return,
                files: vec![],
                workbench_pending: vec![],
                branch_ops: vec![],
                explore_branch_ops: vec![],
                viewport_camera: None,
                worksheet_navigation_effects: None,
                workbench_receipts: Default::default(),
                idempotency_receipts: Default::default(),
                documents: vec![],
                changes: std::rc::Rc::new(std::cell::RefCell::new(changes)),
                service: ReadService::new(identity),
                stop,
                source_read_busy: Arc::new(AtomicBool::new(false)),
                publication_busy: Arc::new(AtomicBool::new(false)),
                snapshot_busy: Arc::new(AtomicBool::new(false)),
                ifc_export_busy: Arc::new(AtomicBool::new(false)),
                audit_busy: Arc::new(AtomicBool::new(false)),
                pending_highlight: Arc::new(Mutex::new(None)),
                gsm_read_busy: Arc::new(AtomicBool::new(false)),
                gsm_evaluation_busy: Arc::new(AtomicBool::new(false)),
                path,
                socket_identity,
                worker: Some(worker),
                wake,
                file_root: None,
                bound_file: None,
            })
        }
        pub fn recover_document(
            &mut self,
            editor: &mut Editor,
            p: crate::automation_change::Recover,
        ) -> Value {
            self.changes.borrow_mut().recover_document(editor, p)
        }
        /// Platform-independent transport over an existing in-memory host.
        /// Creates no listener, no worker thread and no window/GPU state.
        pub fn attach_headless(
            write_enabled: bool,
            journal_directory: Option<PathBuf>,
            file_root: Option<PathBuf>,
            host: &mut crate::application_host::ApplicationHost,
        ) -> std::io::Result<Self> {
            host.configure_operation_journal(journal_directory)
                .map_err(std::io::Error::other)?;
            let (sender, receiver) = mpsc::sync_channel::<Pending>(16);
            let identity = host.operation_target().instance_id;
            let changes = host.operations.clone();
            changes.borrow_mut().set_enabled(write_enabled);
            Ok(Self {
                build_identity: executable_identity(),
                receiver,
                source_return: sender,
                files: vec![],
                workbench_pending: vec![],
                branch_ops: vec![],
                explore_branch_ops: vec![],
                viewport_camera: None,
                worksheet_navigation_effects: None,
                workbench_receipts: Default::default(),
                idempotency_receipts: Default::default(),
                documents: vec![],
                changes,
                service: ReadService::new(identity),
                stop: Arc::new(AtomicBool::new(false)),
                source_read_busy: Arc::new(AtomicBool::new(false)),
                publication_busy: Arc::new(AtomicBool::new(false)),
                snapshot_busy: Arc::new(AtomicBool::new(false)),
                ifc_export_busy: Arc::new(AtomicBool::new(false)),
                audit_busy: Arc::new(AtomicBool::new(false)),
                pending_highlight: Arc::new(Mutex::new(None)),
                gsm_read_busy: Arc::new(AtomicBool::new(false)),
                gsm_evaluation_busy: Arc::new(AtomicBool::new(false)),
                path: PathBuf::new(),
                socket_identity: (0, 0),
                worker: None,
                wake: Arc::new(Mutex::new(None)),
                file_root,
                bound_file: None,
            })
        }
        /// Bind an already loaded document to a headless file scope so that
        /// `save_project`/`reopen_project` work without an interactive dialog.
        pub fn bind_headless_file(&mut self, path: PathBuf) {
            self.bound_file = Some(path);
        }
        /// Dispatch exactly one newline-delimited request and return its JSON
        /// response. Never spawns a transport or blocks any UI thread.
        pub fn request(
            &mut self,
            line: &[u8],
            host: &mut crate::application_host::ApplicationHost,
            repository: Option<&crate::project_repository::Repository>,
        ) -> Value {
            let mut end = line.len();
            while end > 0 && matches!(line[end - 1], b'\n' | b'\r' | b' ' | b'\t') {
                end -= 1;
            }
            let line = &line[..end];
            if line.is_empty() {
                return json!({"error":{"code":"INVALID_REQUEST","message":"Empty request frame"}});
            }
            if line.len() > 262144 {
                return json!({"error":{"code":"INVALID_FRAME","message":"Request frame exceeds 262144 bytes"}});
            }
            let request = match serde_json::from_slice::<Request>(line) {
                Ok(request) => request,
                Err(_) => return json!({"error":{"code":"INVALID_REQUEST"}}),
            };
            let wait = WaitKind::of(&request);
            let publication = match &request {
                Request::PublishPdf(p) => Some(p.clone()),
                _ => None,
            };
            let op_ctx = OperationTimeoutContext::of(&request);
            let (reply, rx) = mpsc::sync_channel(1);
            if self
                .source_return
                .try_send(Pending { request, reply })
                .is_err()
            {
                return json!({"error":{"code":"HOST_BUSY"}});
            }
            let deadline = std::time::Instant::now() + wait.timeout();
            loop {
                self.poll_with_host(host, repository);
                self.serve_headless_files(host);
                match rx.recv_timeout(Duration::from_millis(10)) {
                    Ok(value) => return value,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return json!({"error":{"code":"HOST_STOPPED"}});
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        if std::time::Instant::now() >= deadline {
                            return wait.timeout_response(publication.as_ref(), op_ctx.as_ref());
                        }
                    }
                }
            }
        }
        fn serve_headless_files(&mut self, host: &mut crate::application_host::ApplicationHost) {
            if self.files.is_empty() {
                return;
            }
            for pending in std::mem::take(&mut self.files) {
                let value = self.headless_file(host, pending.params, pending.reopen);
                let _ = pending.reply.try_send(value);
            }
        }
        fn headless_file(
            &mut self,
            host: &mut crate::application_host::ApplicationHost,
            p: FileParams,
            reopen: bool,
        ) -> Value {
            if self.service.target(&host.document.editor) != p.target {
                return json!({"error":{"code":"TARGET_MISMATCH"}});
            }
            if p.expected_revision != host.document.editor.revision {
                return json!({"error":{"code":"REVISION_CONFLICT"}});
            }
            if p.filename.is_empty()
                || p.filename.len() > 128
                || p.filename.starts_with('.')
                || p.filename.contains('/')
                || p.filename.contains('\\')
                || p.filename.contains("..")
                || p.filename.chars().any(|c| c.is_control())
            {
                return json!({"error":{"code":"INVALID_FILENAME"}});
            }
            let Some(root) = self.file_root.clone() else {
                return json!({"error":{"code":"FILE_SCOPE_NOT_CONFIGURED"}});
            };
            let path = root.join(&p.filename);
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                return json!({"error":{"code":"FILE_SCOPE_VIOLATION"}});
            }
            if reopen {
                if host.document.editor.dirty() {
                    return json!({"error":{"code":"UNSAVED_CHANGES"}});
                }
                if self.bound_file.as_deref() != Some(path.as_path()) {
                    return json!({"error":{"code":"FILE_SCOPE_VIOLATION"}});
                }
                let store = crate::storage::default_storage();
                return match crate::storage::ProjectStorage::load_document(&store, &path) {
                    Err(message) => json!({"error":{"code":"FILE_INVALID","message":message}}),
                    Ok((project, version, identity)) => {
                        host.document.editor = Editor::new(project);
                        if let Some(id) = identity
                            && let Err(message) = host.document.editor.adopt_document_identity(id)
                        {
                            return json!({"error":{"code":"DOCUMENT_IDENTITY_INVALID","message":message}});
                        }
                        host.document.editor.bind_file_generation(version.token());
                        host.document.editor.bind_file_path(Some(path.clone()));
                        self.service =
                            ReadService::new(host.document.editor.project_identity().to_owned());
                        json!({"result":{"status":"reopened","document_session_id":host.document.editor.document_session(),"revision":host.document.editor.revision}})
                    }
                };
            }
            if path.exists() && self.bound_file.as_deref() != Some(path.as_path()) {
                return json!({"error":{"code":"FILE_EXISTS"}});
            }
            let snapshot = match host.project_snapshot_for_save().collect() {
                Ok(snapshot) => snapshot,
                Err(message) => {
                    return json!({"error":{"code":"FILE_SAVE_FAILED","message":message}});
                }
            };
            let store = crate::storage::default_storage();
            if let Err(message) = crate::storage::ProjectStorage::save_document(
                &store,
                &snapshot,
                &path,
                host.document.editor.project_identity(),
            ) {
                return json!({"error":{"code":"FILE_SAVE_FAILED","message":message}});
            }
            let version = match crate::storage::ProjectStorage::file_version(&store, &path) {
                Ok(version) => version,
                Err(message) => {
                    return json!({"error":{"code":"FILE_SAVE_FAILED","message":message}});
                }
            };
            host.document.editor.project.job_archive = snapshot.job_archive;
            host.document.editor.bind_file_generation(version.token());
            host.document.editor.bind_file_path(Some(path.clone()));
            host.document.editor.mark_saved();
            self.bound_file = Some(path.clone());
            json!({"result":{"status":"saved","revision":host.document.editor.revision,"filename":p.filename,"path":path.to_string_lossy()}})
        }
        pub fn poll(&mut self, editor: &mut Editor) {
            self.poll_with_repository(editor, None);
        }
        pub fn poll_with_repository(
            &mut self,
            editor: &mut Editor,
            repository: Option<&crate::project_repository::Repository>,
        ) {
            self.poll_inner(editor, repository, None, None, None, None, None);
        }
        /// Default native transport sees the same registration and durable job
        /// store as the UI. Legacy editor-only test hosts expose no job storage.
        pub fn poll_with_host(
            &mut self,
            host: &mut crate::application_host::ApplicationHost,
            repository: Option<&crate::project_repository::Repository>,
        ) {
            let branch_info = Some((host.active_branch_name(), host.list_branches().len()));
            self.poll_inner(
                &mut host.document.editor,
                repository,
                Some((&host.plugins, host.jobs.as_ref())),
                host.environment.as_ref(),
                Some(host.gsm_catalogue.clone()),
                Some(&host.object_tool),
                branch_info,
            );
            self.dispatch_host_workbench(host);
            self.dispatch_host_branches(host);
            self.dispatch_host_explore_branches(host);
        }
        fn dispatch_host_explore_branches(
            &mut self,
            host: &mut crate::application_host::ApplicationHost,
        ) {
            if self.explore_branch_ops.is_empty() {
                return;
            }
            for pending in std::mem::take(&mut self.explore_branch_ops) {
                let p = pending.params;
                let is_promote_write = matches!(
                    p.action,
                    crate::oadp::branches::ExploreBranchAction::Promote
                ) && !p.dry_run;
                let is_state_write = matches!(
                    p.action,
                    crate::oadp::branches::ExploreBranchAction::Switch
                        | crate::oadp::branches::ExploreBranchAction::Discard
                        | crate::oadp::branches::ExploreBranchAction::Promote
                ) && !p.dry_run;
                let hash = format!(
                    "{:x}",
                    Sha256::digest(
                        serde_json::to_vec(&(
                            format!("{:?}", p.action),
                            &p.name,
                            &p.from_branch,
                            p.to_base,
                        ))
                        .unwrap_or_default()
                    )
                );
                let idem_key = is_promote_write
                    .then(|| p.idempotency_key.clone())
                    .flatten();
                let response = if let Some(key) = &idem_key
                    && let Some((prev_hash, prev_resp)) = self
                        .idempotency_receipts
                        .get(&("oa_explore_branches".to_owned(), key.clone()))
                {
                    if prev_hash == &hash {
                        prev_resp.clone()
                    } else {
                        crate::oadp::SteeringError::new(
                            "IDEMPOTENCY_KEY_CONFLICT",
                            format!("idempotency_key {key:?} was already used with a different promote payload"),
                            "Use a fresh idempotency_key for a new branch promotion",
                        )
                        .to_error_json()
                    }
                } else {
                    let before_target = self.service.target(&host.document.editor);
                    let before_revision = host.document.editor.revision;
                    match crate::oadp::branches::explore_branches(host, &p) {
                        Ok(mut val) => {
                            if let Some(obj) = val.as_object_mut() {
                                obj.insert(
                                    "target".into(),
                                    json!(self.service.target(&host.document.editor)),
                                );
                            }
                            let resp = json!({"result": val});
                            if is_state_write {
                                self.changes.borrow_mut().finish_owned_file(
                                    &before_target,
                                    before_revision,
                                    &host.document.editor,
                                    &resp,
                                );
                            }
                            if let Some(key) = idem_key {
                                self.idempotency_receipts.insert(
                                    ("oa_explore_branches".to_owned(), key),
                                    (hash, resp.clone()),
                                );
                            }
                            resp
                        }
                        Err(err) => err.to_error_json(),
                    }
                };
                let _ = pending.reply.try_send(response);
            }
        }
        fn dispatch_host_branches(&mut self, host: &mut crate::application_host::ApplicationHost) {
            if self.branch_ops.is_empty() {
                return;
            }
            for pending in std::mem::take(&mut self.branch_ops) {
                let response = self.handle_branch_op(host, pending.params);
                let _ = pending.reply.try_send(response);
            }
        }
        fn handle_branch_op(
            &mut self,
            host: &mut crate::application_host::ApplicationHost,
            params: ManageBranchesParams,
        ) -> Value {
            use crate::application_host::{BranchHostError, BranchTarget};
            let header_domain_name = |d: crate::branch_store::HeaderDomain| -> &'static str {
                match d {
                    crate::branch_store::HeaderDomain::CoreMeta => "core_meta",
                    crate::branch_store::HeaderDomain::SpatialContext => "spatial_context",
                    crate::branch_store::HeaderDomain::ViewsAndOutput => "views_and_output",
                    crate::branch_store::HeaderDomain::GovernanceAndProcess => {
                        "governance_and_process"
                    }
                }
            };
            let before_target = self.service.target(&host.document.editor);
            let before_revision = host.document.editor.revision;
            let map_branch_err = |err: BranchHostError| -> Value {
                match err {
                    BranchHostError::NoSandbox => json!({"error":{
                        "code":"BRANCH_NO_SANDBOX",
                        "message":"No branch sandbox exists; fork a branch first",
                        "fix_hint":"Fork a branch first with manage_branches(action='fork', name='option_a')"
                    }}),
                    BranchHostError::InvalidName(name) => json!({"error":{
                        "code":"BRANCH_INVALID_NAME",
                        "message":format!("Branch name {name:?} is empty or invalid"),
                        "fix_hint":"Provide a non-empty branch name"
                    }}),
                    BranchHostError::UnknownBranch(name) => json!({"error":{
                        "code":"BRANCH_UNKNOWN",
                        "message":format!("Unknown branch {name:?}"),
                        "fix_hint":"Call manage_branches(action='list') to inspect existing branches, or pass from_branch='base' when forking from Main"
                    }}),
                    BranchHostError::Conflict(report) => json!({"error":{
                        "code":"BRANCH_COMMIT_CONFLICT",
                        "message":format!(
                            "Branch {:?} conflicts with live base revision {} (fork revision {})",
                            report.branch, report.base_revision, report.fork_revision
                        ),
                        "branch":report.branch,
                        "base_revision":report.base_revision,
                        "fork_revision":report.fork_revision,
                        "elements":report.elements,
                        "domains":report.domains.iter().copied().map(header_domain_name).collect::<Vec<_>>(),
                        "manual_locked":report.manual_locked,
                        "fix_hint":report.fix_hint
                    }}),
                    BranchHostError::Store(e) => json!({"error":{
                        "code":"BRANCH_ERROR",
                        "message":e.to_string(),
                        "fix_hint":"Inspect active branches with manage_branches(action='list')"
                    }}),
                }
            };
            let summary_json = |s: &crate::branch_store::BranchSummary| -> Value {
                json!({
                    "id": s.id.raw(),
                    "name": s.name,
                    "base_revision": s.base_revision,
                    "is_active": s.is_active,
                    "changed_element_count": s.changed_element_count,
                })
            };
            match params.action {
                BranchAction::Fork => {
                    let raw_name = params.name.unwrap_or_default();
                    let trimmed = raw_name.trim();
                    if !trimmed.is_empty() && host.list_branches().iter().any(|b| b.name == trimmed)
                    {
                        return json!({"error":{
                            "code":"BRANCH_ALREADY_EXISTS",
                            "message":format!("Branch {trimmed:?} already exists"),
                            "fix_hint":"Choose a unique branch name or discard/switch to the existing branch"
                        }});
                    }
                    match host.fork_branch_from(&raw_name, params.from_branch.as_deref()) {
                        Ok((summary, source_branch)) => json!({"result":{
                            "action":"fork",
                            "branch":summary_json(&summary),
                            "source_branch":source_branch,
                            "target":self.service.target(&host.document.editor),
                            "revision":host.document.editor.revision,
                            "active_branch":host.active_branch_name(),
                            "is_on_base":host.is_on_base_branch()
                        }}),
                        Err(e) => map_branch_err(e),
                    }
                }
                BranchAction::Switch => {
                    let branch_target = if params.to_base {
                        BranchTarget::Base
                    } else if let Some(name) = params.name {
                        let trimmed = name.trim();
                        if trimmed.is_empty() {
                            return map_branch_err(BranchHostError::InvalidName(name));
                        }
                        BranchTarget::Named(trimmed.to_owned())
                    } else {
                        return map_branch_err(BranchHostError::InvalidName(String::new()));
                    };
                    match host.switch_branch(branch_target) {
                        Ok(_summary) => {
                            let response = json!({"result":{
                                "action":"switch",
                                "target":self.service.target(&host.document.editor),
                                "revision":host.document.editor.revision,
                                "active_branch":host.active_branch_name(),
                                "is_on_base":host.is_on_base_branch()
                            }});
                            self.changes.borrow_mut().finish_owned_file(
                                &before_target,
                                before_revision,
                                &host.document.editor,
                                &response,
                            );
                            response
                        }
                        Err(e) => map_branch_err(e),
                    }
                }
                BranchAction::List => {
                    let branches: Vec<Value> =
                        host.list_branches().iter().map(summary_json).collect();
                    let base = host.base_branch_summary().map(|s| summary_json(&s));
                    json!({"result":{
                        "action":"list",
                        "active_branch":host.active_branch_name(),
                        "is_on_base":host.is_on_base_branch(),
                        "base":base,
                        "branches":branches
                    }})
                }
                BranchAction::Diff => {
                    let name = params
                        .name
                        .or_else(|| host.active_branch_name())
                        .unwrap_or_default();
                    match host.diff_branch(&name) {
                        Ok(diff) => json!({"result":{
                            "action":"diff",
                            "branch":diff.branch.name(),
                            "base_revision":diff.base_revision,
                            "fork_revision":diff.fork_revision,
                            "is_empty":diff.is_empty(),
                            "would_conflict":diff.would_conflict(),
                            "created":diff.created,
                            "updated":diff.updated,
                            "removed":diff.removed,
                            "header_domains":diff.header_domains.iter().copied().map(header_domain_name).collect::<Vec<_>>(),
                            "conflict_elements":diff.conflict_elements,
                            "manual_locked_elements":diff.manual_locked_elements,
                            "base_changed_elements":diff.base_changed_elements,
                            "fix_hint":diff.fix_hint()
                        }}),
                        Err(e) => map_branch_err(e),
                    }
                }
                BranchAction::Commit => {
                    let name = params
                        .name
                        .or_else(|| host.active_branch_name())
                        .unwrap_or_default();
                    match host.commit_branch(&name) {
                        Ok(committed) => {
                            let response = json!({"result":{
                                "action":"commit",
                                "branch":committed.branch.name(),
                                "base_revision":committed.base_revision,
                                "target":self.service.target(&host.document.editor),
                                "revision":committed.editor_revision,
                                "document_session":committed.document_session,
                                "active_branch":host.active_branch_name(),
                                "is_on_base":host.is_on_base_branch(),
                                "created":committed.created,
                                "updated":committed.updated,
                                "removed":committed.removed,
                                "header_domains":committed.header_domains.iter().copied().map(header_domain_name).collect::<Vec<_>>()
                            }});
                            self.changes.borrow_mut().finish_owned_file(
                                &before_target,
                                before_revision,
                                &host.document.editor,
                                &response,
                            );
                            response
                        }
                        Err(e) => map_branch_err(e),
                    }
                }
                BranchAction::Discard => {
                    let name = params
                        .name
                        .or_else(|| host.active_branch_name())
                        .unwrap_or_default();
                    let was_active = host.active_branch_name().as_deref() == Some(name.trim());
                    match host.discard_branch(&name) {
                        Ok(()) => {
                            let response = json!({"result":{
                                "action":"discard",
                                "discarded":name.trim(),
                                "target":self.service.target(&host.document.editor),
                                "revision":host.document.editor.revision,
                                "active_branch":host.active_branch_name(),
                                "is_on_base":host.is_on_base_branch()
                            }});
                            if was_active {
                                self.changes.borrow_mut().finish_owned_file(
                                    &before_target,
                                    before_revision,
                                    &host.document.editor,
                                    &response,
                                );
                            }
                            response
                        }
                        Err(e) => map_branch_err(e),
                    }
                }
            }
        }
        fn poll_inner(
            &mut self,
            editor: &mut Editor,
            repository: Option<&crate::project_repository::Repository>,
            plugins: Option<(
                &crate::plugins::Registry,
                Option<&crate::plugins::jobs::Jobs>,
            )>,
            environment: Option<&crate::workbench::environment::EnvironmentService>,
            gsm_catalogue: Option<crate::gsm::catalog::SharedCatalogue>,
            object_tool: Option<&crate::gsm::tool::Session>,
            branch_info: Option<(Option<String>, usize)>,
        ) {
            self.changes.borrow_mut().observe_document(editor);
            for _ in 0..8 {
                // Apply a completed audit highlight on the host thread through
                // the same volatile selection used by the desktop UI.
                if let Some(ids) = self
                    .pending_highlight
                    .lock()
                    .ok()
                    .and_then(|mut slot| slot.take())
                {
                    editor.set_selection(ids);
                }
                let Ok(pending) = self.receiver.try_recv() else {
                    break;
                };
                let (original, admission) = match pending.request {
                    Request::CitedReady {
                        original,
                        admission,
                        context,
                        sources,
                    } => {
                        self.source_read_busy.store(false, Ordering::Release);
                        if context != self.service.context_revision(editor) {
                            let _ = pending.reply.try_send(json!({"error":{"code":"CONTEXT_CONFLICT","message":"Application context changed during original verification; original authorization is not renewed"},"operation_submitted":false}));
                            continue;
                        }
                        if repository.is_none_or(|r| {
                            r.root() != sources.0 || r.source_context_identity() != sources.1
                        }) {
                            let _ = pending.reply.try_send(json!({"error":{"code":"SOURCE_CONTEXT_CONFLICT"},"operation_submitted":false}));
                            continue;
                        }
                        match admission {
                            Ok(guard) => (*original, Some(guard)),
                            Err(message) => {
                                let _ = pending.reply.try_send(json!({"error":{"code":"CITED_ORIGINAL_UNAVAILABLE","message":message},"operation_submitted":false}));
                                continue;
                            }
                        }
                    }
                    request => (request, None),
                };
                let request = match original {
                    Request::EvaluateGsm(request) => {
                        if let Err(error) = self.service.check_revision(
                            editor,
                            &request.target,
                            request.expected_revision,
                        ) {
                            let _ = pending.reply.try_send(json!({"error":error}));
                            continue;
                        }
                        let catalogue = gsm_catalogue
                            .as_ref()
                            .and_then(|s| s.lock().ok().and_then(|v| v.clone()));
                        let instance = match request
                            .instance
                            .resolve(&editor.project, catalogue.as_deref())
                        {
                            Ok(instance) => instance,
                            Err(message) => {
                                let _=pending.reply.try_send(json!({"error":{"code":"GSM_EVALUATION_FAILED","message":message}}));
                                continue;
                            }
                        };
                        if self.gsm_evaluation_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"GSM_EVALUATOR_BUSY"}}));
                            continue;
                        }
                        let busy = self.gsm_evaluation_busy.clone();
                        thread::spawn(move || {
                            let value = match crate::gsm::query::response(&request, &instance) {
                                Ok(result) => json!({"result":result}),
                                Err(message) => {
                                    json!({"error":{"code":"GSM_EVALUATION_FAILED","message":message}})
                                }
                            };
                            busy.store(false, Ordering::Release);
                            let _ = pending.reply.try_send(value);
                        });
                        continue;
                    }
                    Request::QueryGsm(request) => {
                        let result = gsm_catalogue
                            .as_ref()
                            .and_then(|s| s.lock().ok().and_then(|v| v.clone()))
                            .ok_or_else(|| "GSM_LIBRARY_NOT_LOADED".to_owned())
                            .and_then(|c| crate::gsm::catalog::query(&c, &request));
                        let value = match result {
                            Ok(v) => json!({"result":v}),
                            Err(e) => json!({"error":{"code":"GSM_QUERY_FAILED","message":e}}),
                        };
                        let _ = pending.reply.try_send(value);
                        continue;
                    }

                    Request::InspectSurfaceCatalog(request) => {
                        if self.gsm_read_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SURFACE_CATALOG_BUSY"}}));
                            continue;
                        }
                        let busy = self.gsm_read_busy.clone();
                        let cancelled = self.stop.clone();
                        thread::spawn(move || {
                            let result = crate::gsm::surface_catalog::inspect(&request, &cancelled)
                                .and_then(|r| r.readback());
                            let value = match result {
                                Ok(v) => json!({"result":v}),
                                Err(e) => {
                                    json!({"error":{"code":"SURFACE_CATALOG_FAILED","message":e}})
                                }
                            };
                            busy.store(false, Ordering::Release);
                            let _ = pending.reply.try_send(value);
                        });
                        continue;
                    }
                    Request::InstalledGsm(_) => {
                        thread::spawn(move || {
                            let result = crate::gsm::catalog::list_installed();
                            let value = match result {
                                Ok(v) => json!({"result":v}),
                                Err(e) => {
                                    json!({"error":{"code":"GSM_LIBRARY_LIST_FAILED","message":e}})
                                }
                            };
                            let _ = pending.reply.try_send(value);
                        });
                        continue;
                    }
                    Request::DetectGsm(_) => {
                        thread::spawn(move || {
                            let result = crate::gsm::catalog::detect();
                            let value = match result {
                                Ok(v) => json!({"result":v}),
                                Err(e) => {
                                    json!({"error":{"code":"GSM_DETECTION_FAILED","message":e}})
                                }
                            };
                            let _ = pending.reply.try_send(value);
                        });
                        continue;
                    }
                    Request::InspectGsm(request) => {
                        if self.gsm_read_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"GSM_LIBRARY_BUSY"}}));
                            continue;
                        }
                        let busy = self.gsm_read_busy.clone();
                        let cancelled = self.stop.clone();
                        let shared = gsm_catalogue.clone();
                        thread::spawn(move || {
                            let result = crate::gsm::catalog::inspect(&request, &cancelled)
                                .and_then(|c| {
                                    let response = crate::gsm::catalog::response(&request, &c)?;
                                    if let Some(shared) = shared {
                                        if let Ok(mut state) = shared.lock() {
                                            let merged = crate::gsm::catalog::merge_resident(
                                                state.take(),
                                                Arc::new(c),
                                            );
                                            *state = Some(merged);
                                        }
                                    }
                                    Ok(response)
                                });
                            let value = match result {
                                Ok(v) => json!({"result":v}),
                                Err(e) => {
                                    json!({"error":{"code":"GSM_LIBRARY_FAILED","message":e}})
                                }
                            };
                            busy.store(false, Ordering::Release);
                            let _ = pending.reply.try_send(value);
                        });
                        continue;
                    }

                    Request::ProjectRules(request) => {
                        let result = self.service.project_rules(editor, &request);
                        let Ok(mut value) = result else {
                            let _ = pending.reply.try_send(json!({"error":result.unwrap_err()}));
                            continue;
                        };
                        if !matches!(request.section, crate::automation::RulesSection::Checks) {
                            let _ = pending.reply.try_send(json!({"result":value}));
                            continue;
                        }
                        let ids = value["entries"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v["definition"]["id"].as_str())
                            .collect::<std::collections::BTreeSet<_>>();
                        let plan = crate::constraints::originals::ReadPlan::new(
                            editor.project_identity(),
                            repository,
                            &editor.project.rules,
                            editor
                                .project
                                .rules
                                .checks
                                .iter()
                                .filter(|c| ids.contains(c.definition.id.as_str())),
                        );
                        if plan.is_empty() {
                            let _ = pending.reply.try_send(json!({"result":value}));
                            continue;
                        }
                        if self.source_read_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SOURCE_READER_BUSY"}}));
                            continue;
                        }
                        let busy = self.source_read_busy.clone();
                        let reply = pending.reply.clone();
                        if thread::Builder::new()
                            .name("openarchi-check-originals".into())
                            .spawn(move || {
                                let observation = plan.execute();
                                if let Some(entries) = value["entries"].as_array_mut() {
                                    observation.apply_to_entries(entries);
                                }
                                busy.store(false, Ordering::Release);
                                let _ = reply.try_send(json!({"result":value}));
                            })
                            .is_err()
                        {
                            self.source_read_busy.store(false, Ordering::Release);
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SOURCE_READER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    request @ (Request::EnvironmentInspect(_)
                    | Request::EnvironmentPropose(_)
                    | Request::EnvironmentProposal(_)
                    | Request::EnvironmentCancel(_)) => {
                        let result = self.environment_request(editor, environment, request);
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PluginCommands(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if let Some((registry, _)) = plugins {
                            crate::plugins::query::catalog(registry, p)
                        } else {
                            json!({"error":{"code":"PLUGIN_HOST_UNAVAILABLE"}})
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    request @ (Request::PluginJobs(_) | Request::PluginJob(_)) => {
                        let (target, revision, context) = match &request {
                            Request::PluginJobs(p) => (&p.target, p.expected_revision, None),
                            Request::PluginJob(p) => (
                                &p.target,
                                p.expected_revision,
                                Some(&p.expected_context_revision),
                            ),
                            _ => unreachable!(),
                        };
                        let error = if self.service.target(editor) != *target {
                            Some("TARGET_MISMATCH")
                        } else if editor.revision != revision {
                            Some("REVISION_CONFLICT")
                        } else if context
                            .is_some_and(|value| *value != self.service.context_revision(editor))
                        {
                            Some("CONTEXT_CONFLICT")
                        } else {
                            None
                        };
                        if let Some(code) = error {
                            let _ = pending.reply.try_send(json!({"error":{"code":code}}));
                            continue;
                        }
                        let Some((_, Some(jobs))) = plugins else {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"PLUGIN_HOST_UNAVAILABLE"}}));
                            continue;
                        };
                        // Share the bounded reader slot with original source reads.
                        // No storage/query validation or quantity calculation on UI.
                        if self.source_read_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SOURCE_READER_BUSY"}}));
                            continue;
                        }
                        let plan = match request {
                            Request::PluginJobs(p) => {
                                crate::plugins::query::Plan::list_with_archive(
                                    jobs,
                                    &editor.project.job_archive,
                                    p,
                                )
                            }
                            Request::PluginJob(p) => {
                                crate::plugins::query::Plan::read(jobs, editor, p)
                            }
                            _ => unreachable!(),
                        };
                        let busy = self.source_read_busy.clone();
                        let reply = pending.reply.clone();
                        if thread::Builder::new()
                            .name("openarchi-job-read".into())
                            .spawn(move || {
                                let response = plan.execute();
                                busy.store(false, Ordering::Release);
                                let _ = reply.try_send(response);
                            })
                            .is_err()
                        {
                            self.source_read_busy.store(false, Ordering::Release);
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SOURCE_READER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::QueryMassSpaces(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::mass_spaces::query(
                                &editor.project,
                                p.mass,
                                p.zone,
                                p.offset,
                                p.limit,
                            ) {
                                Ok(value) => json!({"result":value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_MASS_SPACE_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PreparePublication(p) => {
                        let response = self.changes.borrow_mut().prepare_publication(editor, p);
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::QueryPublication(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            json!({"result":crate::publication::query(&editor.project)})
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::ExportIfc(p) => {
                        if self.service.target(editor) != p.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != p.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        // Pure read-only: validate the destination before any
                        // worker starts. No write authorization is required.
                        if let Err(error) = crate::ifc_export::resolve_export_path(&p) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"INVALID_EXPORT_PATH","message":error.to_string()}}));
                            continue;
                        }
                        if self.ifc_export_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending.reply.try_send(json!({"error":{"code":"IFC_EXPORT_BUSY","recovery":"Another read-only IFC export is running; inspect its output before retrying."}}));
                            continue;
                        }
                        let project = editor.project.clone();
                        let busy = self.ifc_export_busy.clone();
                        let reply = pending.reply.clone();
                        let revision = editor.revision;
                        if thread::Builder::new()
                            .name("openarchi-ifc-export".into())
                            .spawn(move || {
                                let outcome = std::panic::catch_unwind(
                                    std::panic::AssertUnwindSafe(|| {
                                        crate::ifc_export::export_project_to_ifc4_destination(
                                            &project, &p,
                                        )
                                    }),
                                );
                                let response = match outcome {
                                    Ok(Ok(mut value)) => {
                                        value.revision = revision;
                                        json!({"result": value})
                                    }
                                    Ok(Err(error)) => json!({"error":{"code":"IFC_EXPORT_FAILED","message":error.to_string()}}),
                                    Err(_) => json!({"error":{"code":"IFC_EXPORT_WORKER_FAILED"}}),
                                };
                                busy.store(false, Ordering::Release);
                                let _ = reply.try_send(response);
                            })
                            .is_err()
                        {
                            self.ifc_export_busy.store(false, Ordering::Release);
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"IFC_EXPORT_WORKER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::RenderViewSnapshot(wire) => {
                        if self.service.target(editor) != wire.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != wire.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        enum SnapshotJob {
                            Single(crate::view_snapshot::Request),
                            ControlPack(crate::control_pack::ControlPackRequest),
                        }
                        let job = if let Some(cp) = wire.control_pack {
                            let output_dir = match validate_control_pack_output_dir(
                                &cp.output_dir,
                                cp.prefix.as_deref(),
                            ) {
                                Ok(dir) => dir,
                                Err(err) => {
                                    let _ = pending.reply.try_send(err);
                                    continue;
                                }
                            };
                            SnapshotJob::ControlPack(crate::control_pack::ControlPackRequest {
                                snapshot_request: crate::view_snapshot::Request {
                                    target: wire.target,
                                    expected_revision: wire.expected_revision,
                                    view: wire.view,
                                    output_path: wire.output_path.unwrap_or_default(),
                                    max_width: wire.max_width,
                                    render_style: wire.render_style,
                                    crop: wire.crop,
                                    sun_direction: wire.sun_direction,
                                    shadows: wire.shadows,
                                    show_zones: wire.show_zones,
                                },
                                channels: cp.channels.unwrap_or_else(|| {
                                    crate::control_pack::ControlChannel::ALL.to_vec()
                                }),
                                output_dir,
                                prefix: cp.prefix.unwrap_or_default(),
                            })
                        } else {
                            let Some(output_path) = wire.output_path else {
                                let _ = pending.reply.try_send(json!({"error":{
                                    "code":"INVALID_OUTPUT_PATH",
                                    "message":"Either output_path or control_pack.output_dir is required",
                                    "fix_hint":"Pass output_path ending in .png, or pass control_pack:{output_dir:...}"
                                }}));
                                continue;
                            };
                            SnapshotJob::Single(crate::view_snapshot::Request {
                                target: wire.target,
                                expected_revision: wire.expected_revision,
                                view: wire.view,
                                output_path,
                                max_width: wire.max_width,
                                render_style: wire.render_style,
                                crop: wire.crop,
                                sun_direction: wire.sun_direction,
                                shadows: wire.shadows,
                                show_zones: wire.show_zones,
                            })
                        };
                        if self.snapshot_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending.reply.try_send(json!({"error":{"code":"SNAPSHOT_BUSY","message":"Another view snapshot is rendering; inspect its output before retrying."}}));
                            continue;
                        }
                        let project = editor.project.clone();
                        let busy = self.snapshot_busy.clone();
                        let reply = pending.reply.clone();
                        if thread::Builder::new()
                            .name("openarchi-view-snapshot".into())
                            .spawn(move || {
                                let response = match job {
                                    SnapshotJob::Single(p) => {
                                        let outcome =
                                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                                || crate::view_snapshot::render(&project, &p),
                                            ));
                                        match outcome {
                                            Ok(Ok(value)) => json!({"result": value}),
                                            Ok(Err(error)) => error.response(),
                                            Err(_) => {
                                                json!({"error":{"code":"SNAPSHOT_WORKER_FAILED"}})
                                            }
                                        }
                                    }
                                    SnapshotJob::ControlPack(req) => {
                                        let outcome =
                                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                                || crate::control_pack::render(&project, &req),
                                            ));
                                        match outcome {
                                            Ok(Ok(pack)) => json!({"result": pack}),
                                            Ok(Err(err)) => json!({"error":{
                                                "code": err.code,
                                                "message": err.message
                                            }}),
                                            Err(_) => {
                                                json!({"error":{"code":"SNAPSHOT_WORKER_FAILED"}})
                                            }
                                        }
                                    }
                                };
                                busy.store(false, Ordering::Release);
                                let _ = reply.try_send(response);
                            })
                            .is_err()
                        {
                            self.snapshot_busy.store(false, Ordering::Release);
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"SNAPSHOT_WORKER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::GetDesignBrief(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if p.max_bytes.is_some_and(|m| !(512..=16384).contains(&m)) {
                            json!({"error":{
                                "code":"INVALID_MAX_BYTES",
                                "message":"max_bytes must be within 512..=16384",
                                "fix_hint":"Omit max_bytes (defaults to 4096) or pass a value in 512..=16384"
                            }})
                        } else {
                            let (active_branch, branch_count) = match &branch_info {
                                Some((active, count)) => (active.clone(), *count),
                                None => (None, 0),
                            };
                            let max_bytes = p
                                .max_bytes
                                .unwrap_or(crate::design_brief::DEFAULT_MAX_BYTES);
                            let brief = crate::design_brief::build_design_brief(
                                &editor.project,
                                editor.revision,
                                &crate::design_brief::DesignBriefOptions {
                                    audit_profile: Some(
                                        p.audit_profile
                                            .unwrap_or(crate::model_audit::AuditProfile::Standard),
                                    ),
                                    active_branch,
                                    branch_count,
                                    max_bytes,
                                },
                            );
                            let compact = crate::design_brief::to_compact_json_within_budget(
                                &brief, max_bytes,
                            );
                            if compact.len() > max_bytes {
                                json!({"error":{
                                    "code":"BRIEF_OVER_BUDGET",
                                    "message":format!("Design brief compact JSON {} bytes exceeds max_bytes {}", compact.len(), max_bytes),
                                    "fix_hint":"Increase max_bytes up to 16384"
                                }})
                            } else {
                                let parsed: Value = serde_json::from_str(&compact)
                                    .expect("compact design brief JSON is valid");
                                json!({"result":{
                                    "brief": parsed,
                                    "bytes": compact.len(),
                                    "max_bytes": max_bytes
                                }})
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaInspectDesignContext(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            let (active_branch, branch_count) = match &branch_info {
                                Some((active, count)) => (active.as_deref(), *count),
                                None => (None, 0),
                            };
                            match crate::oadp::context::inspect_context(
                                &editor.project,
                                editor.revision,
                                &p,
                                active_branch,
                                branch_count,
                            ) {
                                Ok(val) => json!({"result": val}),
                                Err(err) => err.to_error_json(),
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaProposeZoneLayout(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::oadp::zone_layout::propose_zone_layout(editor, &p) {
                                Ok(val) => json!({"result": val}),
                                Err(err) => err.to_error_json(),
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaDefineProgramGraph(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if !p.dry_run
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(
                                        &p.spaces,
                                        &p.relations,
                                        &p.zoning_limits,
                                        &p.structural_intent,
                                    ))
                                    .unwrap_or_default()
                                )
                            );
                            let idem_key =
                                (!p.dry_run).then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_define_program_graph".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different payload"),
                                        "Reuse the original payload to inspect the prior result, or choose a new idempotency_key",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::program_graph::apply_program_graph(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if !p.dry_run {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_define_program_graph".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaManageDesignLocks(p) => {
                        let is_write =
                            !matches!(p.action, crate::oadp::locks::LockAction::List) && !p.dry_run;
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if is_write
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(
                                        format!("{:?}", p.action),
                                        &p.lock_id,
                                        &p.kind,
                                        &p.owner,
                                        &p.lock_target,
                                        &p.reason,
                                    ))
                                    .unwrap_or_default()
                                )
                            );
                            let idem_key = is_write.then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_manage_design_locks".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different payload"),
                                        "Use a fresh idempotency_key for a new lock operation",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::locks::manage_locks(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if is_write {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_manage_design_locks".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaLowlevelCatalogExec(p) => {
                        let is_write = matches!(
                            p.action,
                            crate::oadp::lowlevel::LowlevelAction::ExecuteBatch
                        ) && !p.dry_run;
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if is_write
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(&p.allowed_scopes, p.steps.len()))
                                        .unwrap_or_default()
                                )
                            );
                            let idem_key = is_write.then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_lowlevel_catalog_exec".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different batch"),
                                        "Use a fresh idempotency_key for a new batch",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::lowlevel::execute(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if is_write {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_lowlevel_catalog_exec".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaAuditArchitecture(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::oadp::audit::audit_architecture(
                                &editor.project,
                                editor.revision,
                                &p,
                            ) {
                                Ok(val) => json!({"result": val}),
                                Err(err) => err.to_error_json(),
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaCaptureAnnotatedView(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::oadp::annotated_view::capture_annotated_view(
                                &editor.project,
                                editor.revision,
                                &p,
                            ) {
                                Ok(val) => json!({"result": val}),
                                Err(err) => err.to_error_json(),
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaDefineSiteEnvelope(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if !p.dry_run
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(
                                        &p.plot_polygon,
                                        &p.north_angle_deg,
                                        &p.setbacks,
                                        &p.zoning_limits,
                                        &p.source,
                                    ))
                                    .unwrap_or_default()
                                )
                            );
                            let idem_key =
                                (!p.dry_run).then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_define_site_envelope".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different site envelope payload"),
                                        "Reuse the original payload or choose a new idempotency_key",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::site_envelope::define_site_envelope(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if !p.dry_run {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_define_site_envelope".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaApplySemanticEdit(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if !p.dry_run
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(&p.selector, &p.patch))
                                        .unwrap_or_default()
                                )
                            );
                            let idem_key =
                                (!p.dry_run).then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_apply_semantic_edit".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different semantic edit payload"),
                                        "Reuse the original payload or choose a new idempotency_key",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::semantic_edit::apply_semantic_edit(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if !p.dry_run {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_apply_semantic_edit".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaCompileZonesToBim(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if !p.dry_run
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let hash = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(
                                        &p.story,
                                        &p.zone_keys,
                                        &p.exterior_wall_thickness_m,
                                        &p.interior_wall_thickness_m,
                                        &p.wall_height_m,
                                        &p.facade_wwr_by_orientation,
                                        &p.generate_slabs,
                                        &p.slab_thickness_m,
                                        &p.door_width_m,
                                        &p.door_height_m,
                                        &p.window_sill_m,
                                        &p.window_height_m,
                                    ))
                                    .unwrap_or_default()
                                )
                            );
                            let idem_key =
                                (!p.dry_run).then(|| p.idempotency_key.clone()).flatten();
                            if let Some(key) = &idem_key
                                && let Some((prev_hash, prev_resp)) = self
                                    .idempotency_receipts
                                    .get(&("oa_compile_zones_to_bim".to_owned(), key.clone()))
                            {
                                if prev_hash == &hash {
                                    prev_resp.clone()
                                } else {
                                    crate::oadp::SteeringError::new(
                                        "IDEMPOTENCY_KEY_CONFLICT",
                                        format!("idempotency_key {key:?} was already used with a different compile payload"),
                                        "Reuse the original payload or choose a new idempotency_key",
                                    )
                                    .to_error_json()
                                }
                            } else {
                                let before_target = self.service.target(editor);
                                let before_revision = editor.revision;
                                match crate::oadp::compile::compile_zones_to_bim(editor, &p) {
                                    Ok(val) => {
                                        let resp = json!({"result": val});
                                        if !p.dry_run {
                                            self.changes.borrow_mut().finish_owned_file(
                                                &before_target,
                                                before_revision,
                                                editor,
                                                &resp,
                                            );
                                            if let Some(key) = idem_key {
                                                self.idempotency_receipts.insert(
                                                    ("oa_compile_zones_to_bim".to_owned(), key),
                                                    (hash, resp.clone()),
                                                );
                                            }
                                        }
                                        resp
                                    }
                                    Err(err) => err.to_error_json(),
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::OaExploreBranches(p) => {
                        if self.service.target(editor) != p.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != p.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        if branch_info.is_none() {
                            let _ = pending.reply.try_send(json!({"error":{
                                "code":"HOST_SESSION_UNAVAILABLE",
                                "message":"Multi-branch operations require an ApplicationHost session"
                            }}));
                            continue;
                        }
                        let mutating = matches!(
                            p.action,
                            crate::oadp::branches::ExploreBranchAction::Fork
                                | crate::oadp::branches::ExploreBranchAction::Switch
                                | crate::oadp::branches::ExploreBranchAction::Discard
                                | crate::oadp::branches::ExploreBranchAction::Promote
                        ) && !(matches!(
                            p.action,
                            crate::oadp::branches::ExploreBranchAction::Promote
                        ) && p.dry_run);
                        if mutating
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            let _ = pending.reply.try_send(err);
                            continue;
                        }
                        self.explore_branch_ops.push(ExploreBranchPending {
                            params: p,
                            reply: pending.reply,
                        });
                        break;
                    }
                    Request::SetElementGovernance(p) => {
                        let response = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if let Err(err) = self
                            .changes
                            .borrow()
                            .unrestricted_write_authorization(editor)
                        {
                            err
                        } else {
                            let resolved_id = match (p.element_id, &p.by_semantic_key) {
                                (Some(id), None) => Ok(id),
                                (None, Some(key)) => {
                                    let trimmed = key.trim();
                                    if trimmed.is_empty() {
                                        Err(json!({"error":{
                                            "code":"SEMANTIC_KEY_INVALID",
                                            "message":"by_semantic_key must not be empty",
                                            "fix_hint":"Provide a non-empty semantic_key or use element_id"
                                        }}))
                                    } else if let Some(el) =
                                        crate::governance::find_element_by_semantic_key(
                                            &editor.project,
                                            trimmed,
                                        )
                                    {
                                        Ok(el.id)
                                    } else {
                                        Err(json!({"error":{
                                            "code":"SEMANTIC_KEY_NOT_FOUND",
                                            "message":format!("No element has semantic_key {trimmed:?}"),
                                            "fix_hint":"Call get_design_brief or query_model to inspect existing semantic_keys"
                                        }}))
                                    }
                                }
                                _ => Err(json!({"error":{
                                    "code":"INVALID_GOVERNANCE_TARGET",
                                    "message":"Provide exactly one of element_id or by_semantic_key",
                                    "fix_hint":"Pass element_id (integer) OR by_semantic_key (string), not both or neither"
                                }})),
                            };
                            match resolved_id {
                                Err(err) => err,
                                Ok(id) => {
                                    let before_target = self.service.target(editor);
                                    let before_revision = editor.revision;
                                    let policy = crate::governance::MutationPolicy::agent_default();
                                    let already_locked = editor
                                        .project
                                        .elements
                                        .iter()
                                        .any(|e| e.id == id && e.manual_lock);
                                    if let Some(requested_lock) = p.manual_lock.flatten()
                                        && !(already_locked && !requested_lock)
                                    {
                                        json!({"error":{
                                            "code":"LOCK_PERMISSION_DENIED",
                                            "element_id":id,
                                            "message":"Automation callers cannot toggle manual_lock",
                                            "fix_hint":"Ask a human operator to toggle Manual lock in the desktop inspector"
                                        }})
                                    } else {
                                        let update = crate::governance::ElementGovernanceUpdate {
                                            semantic_key: p.semantic_key,
                                            scope: p.scope,
                                            manual_lock: p.manual_lock.flatten(),
                                        };
                                        match editor.set_element_governance(&policy, id, update) {
                                            Ok(()) => {
                                                let el = editor
                                                    .project
                                                    .elements
                                                    .iter()
                                                    .find(|e| e.id == id);
                                                let resp = json!({"result":{
                                                    "status":"updated",
                                                    "id":id,
                                                    "revision":editor.revision,
                                                    "semantic_key":el.and_then(|e| e.semantic_key.as_deref()),
                                                    "scope":el.and_then(|e| e.scope.as_deref()),
                                                    "manual_lock":el.is_some_and(|e| e.manual_lock)
                                                }});
                                                self.changes.borrow_mut().finish_owned_file(
                                                    &before_target,
                                                    before_revision,
                                                    editor,
                                                    &resp,
                                                );
                                                resp
                                            }
                                            Err(e) => {
                                                let mut err = json!({
                                                    "code":e.code,
                                                    "message":e.message,
                                                    "fix_hint":e.fix_hint
                                                });
                                                if let Some(eid) = e.element_id {
                                                    err["element_id"] = json!(eid);
                                                }
                                                json!({"error": err})
                                            }
                                        }
                                    }
                                }
                            }
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::ManageBranches(p) => {
                        if self.service.target(editor) != p.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != p.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        if branch_info.is_none() {
                            let _ = pending.reply.try_send(json!({"error":{
                                "code":"HOST_SESSION_UNAVAILABLE",
                                "message":"Multi-branch operations require an ApplicationHost session"
                            }}));
                            continue;
                        }
                        let mutating = !matches!(p.action, BranchAction::List | BranchAction::Diff);
                        if mutating
                            && let Err(err) = self
                                .changes
                                .borrow()
                                .unrestricted_write_authorization(editor)
                        {
                            let _ = pending.reply.try_send(err);
                            continue;
                        }
                        self.branch_ops.push(BranchPending {
                            params: p,
                            reply: pending.reply,
                        });
                        break;
                    }
                    Request::AuditModelGeometry(p) => {
                        if self.service.target(editor) != p.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != p.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        if self.audit_busy.swap(true, Ordering::AcqRel) {
                            let _ = pending.reply.try_send(json!({"error":{"code":"AUDIT_BUSY","message":"Another geometry audit is running; retry the same revision."}}));
                            continue;
                        }
                        let project = editor.project.clone();
                        let busy = self.audit_busy.clone();
                        let reply = pending.reply.clone();
                        let highlight_findings = p.highlight_findings;
                        let highlight = self.pending_highlight.clone();
                        if thread::Builder::new()
                            .name("openarchi-model-audit".into())
                            .spawn(move || {
                                let outcome =
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        crate::model_audit::audit(&project, &p)
                                    }));
                                let response = match outcome {
                                    Ok(Ok(value)) => {
                                        if highlight_findings {
                                            let ids =
                                                crate::model_audit::finding_element_ids(&value);
                                            if !ids.is_empty() {
                                                if let Ok(mut slot) = highlight.lock() {
                                                    *slot = Some(ids);
                                                }
                                            }
                                        }
                                        json!({"result": value})
                                    }
                                    Ok(Err(error)) => error.response(),
                                    Err(_) => json!({"error":{"code":"AUDIT_WORKER_FAILED"}}),
                                };
                                busy.store(false, Ordering::Release);
                                let _ = reply.try_send(response);
                            })
                            .is_err()
                        {
                            self.audit_busy.store(false, Ordering::Release);
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"AUDIT_WORKER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::HighlightElements(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if p.element_ids.is_empty()
                            || p.element_ids.len() > 256
                            || p.element_ids
                                .iter()
                                .collect::<std::collections::BTreeSet<_>>()
                                .len()
                                != p.element_ids.len()
                        {
                            json!({"error":{"code":"INVALID_HIGHLIGHT_REQUEST","message":"element_ids requires 1..=256 unique ids"}})
                        } else {
                            let unknown: Vec<u64> = p
                                .element_ids
                                .iter()
                                .copied()
                                .filter(|id| !editor.project.elements.iter().any(|e| e.id == *id))
                                .collect();
                            if !unknown.is_empty() {
                                json!({"error":{"code":"INVALID_HIGHLIGHT_REQUEST","message":format!("Unknown element ids: {unknown:?}")}})
                            } else {
                                editor.set_selection(p.element_ids.clone());
                                let selected = editor.selection_ids();
                                json!({"result":{"status":"highlighted","element_ids":selected,
                                    "count":selected.len(),"revision":editor.revision,
                                    "context_revision":self.service.context_revision(editor)}})
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareCamera(p) => {
                        let response = self.changes.borrow_mut().prepare_camera(editor, p);
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::PrepareViewpointExt(p) => {
                        let response = self.changes.borrow_mut().prepare_viewpoint_ext(editor, p);
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::QueryViewpoints(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::viewpoint_projections::query_all(
                                &editor.project,
                                p.include_projections,
                            ) {
                                Ok(value) => json!({"result": value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_VIEWPOINT_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareDrawing(p) => {
                        let response = self.changes.borrow_mut().prepare_drawing(editor, p);
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::QueryDrawings(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            json!({"result": crate::drawing_instance::query_all(&editor.project)})
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::QueryCameras(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::viewpoints::query(&editor.project, p.aspect) {
                                Ok(mut value) => {
                                    if let Some(camera) = &self.viewport_camera {
                                        value["viewport_camera"] = json!(camera);
                                    }
                                    json!({"result": value})
                                }
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_CAMERA_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::QueryViewportCamera(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if let Some(camera) = &self.viewport_camera {
                            json!({"result": camera})
                        } else {
                            json!({"error":{"code":"VIEWPORT_CAMERA_UNAVAILABLE","message":"No live desktop 3D viewport camera is bound to this host; saved cameras remain available through query_cameras"}})
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareFigure(p) => {
                        let response = self.changes.borrow_mut().prepare_figure(editor, p);
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::QueryFigures(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::figure::readback(&editor.project) {
                                Ok(value) => json!({"result": value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_FIGURE_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PublishPdf(p) => {
                        if self.service.target(editor) != p.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if editor.revision != p.expected_revision {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"REVISION_CONFLICT"}}));
                            continue;
                        }
                        if let Err(error) = self
                            .changes
                            .borrow_mut()
                            .unrestricted_write_authorization(editor)
                        {
                            let _ = pending.reply.try_send(error);
                            continue;
                        }
                        if self.publication_busy.load(Ordering::Acquire) {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"PUBLISHER_BUSY"}}));
                            continue;
                        }
                        let options = crate::publication::PublicationOptions {
                            auto_grid_dimensions: p.auto_grid_dimensions.unwrap_or(false),
                            title_block: p.title_block.clone(),
                        };
                        let plan = match crate::publication::output::prepare_with_options(
                            &editor.project,
                            p.set_id,
                            &options,
                        )
                        .and_then(|plan| plan.bind_request(&p))
                        {
                            Ok(plan) => plan,
                            Err(message) => {
                                let _ = pending.reply.try_send(json!({"error":{"code":"INVALID_PUBLICATION","message":message}}));
                                continue;
                            }
                        };
                        self.publication_busy.store(true, Ordering::Release);
                        let busy = self.publication_busy.clone();
                        let reply = pending.reply.clone();
                        if thread::Builder::new().name("openarchi-pdf".into()).spawn(move || {
                            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plan.execute(&p.output_dir, &p.request_id)));
                            let response = match result {
                                Ok(Ok(receipt)) => json!({"result":receipt}),
                                Ok(Err(message)) => json!({"error":{"code":"PUBLICATION_FAILED","message":message,"request_id":p.request_id}}),
                                Err(_) => json!({"error":{"code":"PUBLICATION_WORKER_FAILED","request_id":p.request_id}}),
                            };
                            busy.store(false, Ordering::Release);
                            let _ = reply.try_send(response);
                        }).is_err() {
                            self.publication_busy.store(false, Ordering::Release);
                            let _ = pending.reply.try_send(json!({"error":{"code":"PUBLICATION_WORKER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::PublicationResult(p) => {
                        if self.service.target(editor).instance_id != p.target.instance_id {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        let reply = pending.reply.clone();
                        if thread::Builder::new().name("openarchi-pdf-readback".into()).spawn(move || {
                            let response = match crate::publication::output::status(&p.output_dir, &p.request_id) {
                                Ok(receipt) => {
                                    let value=serde_json::to_value(receipt).expect("publication status serializes");
                                    let original=value.get("receipt").and_then(|v|v.get("original_request")).or_else(||value.get("original_request")).filter(|v|!v.is_null());
                                    if original.is_some_and(|v| v.get("target") != Some(&json!(p.target))) {
                                        json!({"error":{"code":"ORIGINAL_TARGET_MISMATCH"}})
                                    } else {json!({"result":value})}
                                },
                                Err(message) => json!({"error":{"code":"PUBLICATION_READBACK_FAILED","message":message}}),
                            };
                            let _ = reply.try_send(response);
                        }).is_err() {
                            let _ = pending.reply.try_send(json!({"error":{"code":"PUBLICATION_WORKER_UNAVAILABLE"}}));
                        }
                        continue;
                    }
                    Request::QueryModelFigures(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::diagrams::query(&editor.project, p.offset, p.limit) {
                                Ok(value) => json!({"result":value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_FIGURE_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::QueryDesignReviews(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if let Some(review_id) = &p.review_id {
                            match crate::design_process::review::detail(&editor.project, review_id)
                            {
                                Ok(value) => json!({"result":value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_REVIEW_QUERY","message":message}})
                                }
                            }
                        } else {
                            let limit = if p.limit == 0 { 20 } else { p.limit };
                            match crate::design_process::review::query(
                                &editor.project,
                                p.offset,
                                limit,
                            ) {
                                Ok(value) => json!({"result":value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_REVIEW_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::QueryTaskUpdates(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            match crate::design_process::update::query(
                                &editor.project,
                                repository,
                                p.offset,
                                p.limit,
                            ) {
                                Ok(value) => json!({"result":value}),
                                Err(message) => {
                                    json!({"error":{"code":"INVALID_TASK_UPDATE_QUERY","message":message}})
                                }
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareTaskUpdate(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if self.service.context_revision(editor)
                            != p.expected_context_revision
                        {
                            json!({"error":{"code":"CONTEXT_CONFLICT"}})
                        } else if crate::automation::sources::context(editor, repository)["sources_revision"]
                            != p.expected_sources_revision
                        {
                            json!({"error":{"code":"SOURCE_CONTEXT_CONFLICT"}})
                        } else {
                            let authorization =
                                self.changes.borrow().write_attempt_authorization(editor);
                            match authorization {
                                Err(error) => error,
                                Ok(()) => match p.draft.lower(editor).and_then(|draft| {
                                    crate::design_process::update::prepare(
                                        editor,
                                        repository,
                                        &p.update_id,
                                        &p.task_id,
                                        draft,
                                    )
                                }) {
                                    Err(message) => {
                                        json!({"error":{"code":"INVALID_TASK_UPDATE","message":message}})
                                    }
                                    Ok(prepared) => {
                                        self.changes.borrow_mut().prepare_task_proposal(
                                            editor,
                                            p.target,
                                            &p.task_id,
                                            "Scoped task update",
                                            prepared,
                                        )
                                    }
                                },
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::ObjectTaskOperations(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else {
                            self.changes
                                .borrow_mut()
                                .object_task_operations(editor, &p.request_id)
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareParametric(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if self.service.context_revision(editor)
                            != p.expected_context_revision
                        {
                            json!({"error":{"code":"CONTEXT_CONFLICT"}})
                        } else if crate::automation::sources::context(editor, repository)["sources_revision"]
                            != p.expected_sources_revision
                        {
                            json!({"error":{"code":"SOURCE_CONTEXT_CONFLICT"}})
                        } else {
                            let authorization =
                                self.changes.borrow().write_attempt_authorization(editor);
                            match authorization {
                                Err(error) => error,
                                Ok(()) => match p.proposal.prepare(editor, &p.task_id) {
                                    Err(message) => {
                                        json!({"error":{"code":"INVALID_PARAMETRIC_PROPOSAL","message":message}})
                                    }
                                    Ok(prepared) => {
                                        let checks = prepared.declared_check_previews();
                                        let mut result =
                                            self.changes.borrow_mut().prepare_task_proposal(
                                                editor,
                                                p.target,
                                                &p.task_id,
                                                "Parametric two-wing proposal",
                                                prepared,
                                            );
                                        if let Some(value) = result.get_mut("result") {
                                            value["declared_check_preview"] = json!({"checks":checks,"stored_reports_changed":false,"external_originals_read":false,"compliance_verdict":"not_evaluated"});
                                        }
                                        result
                                    }
                                },
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareMassIntent(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if self.service.context_revision(editor)
                            != p.expected_context_revision
                        {
                            json!({"error":{"code":"CONTEXT_CONFLICT"}})
                        } else if crate::automation::sources::context(editor, repository)["sources_revision"]
                            != p.expected_sources_revision
                        {
                            json!({"error":{"code":"SOURCE_CONTEXT_CONFLICT"}})
                        } else {
                            let authorization =
                                self.changes.borrow().write_attempt_authorization(editor);
                            match authorization {
                                Err(error) => error,
                                Ok(()) => match crate::design_process::intent::prepare_mass(
                                    editor,
                                    &p.task_id,
                                    p.draft.lower(),
                                ) {
                                    Err(message) => {
                                        json!({"error":{"code":"INVALID_MASS_INTENT","message":message}})
                                    }
                                    Ok(prepared) => {
                                        self.changes.borrow_mut().prepare_task_proposal(
                                            editor,
                                            p.target,
                                            &p.task_id,
                                            "Mass intent candidate proposal",
                                            prepared,
                                        )
                                    }
                                },
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareSpatialIntent(p) => {
                        let result = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if editor.revision != p.expected_revision {
                            json!({"error":{"code":"REVISION_CONFLICT"}})
                        } else if self.service.context_revision(editor)
                            != p.expected_context_revision
                        {
                            json!({"error":{"code":"CONTEXT_CONFLICT"}})
                        } else if crate::automation::sources::context(editor, repository)["sources_revision"]
                            != p.expected_sources_revision
                        {
                            json!({"error":{"code":"SOURCE_CONTEXT_CONFLICT"}})
                        } else {
                            let authorization =
                                self.changes.borrow().write_attempt_authorization(editor);
                            match authorization {
                                Err(error) => error,
                                Ok(()) => match crate::design_process::intent::prepare(
                                    editor,
                                    &p.task_id,
                                    p.draft.lower(),
                                ) {
                                    Err(message) => {
                                        json!({"error":{"code":"INVALID_SPATIAL_INTENT","message":message}})
                                    }
                                    Ok(prepared) => {
                                        self.changes.borrow_mut().prepare_task_proposal(
                                            editor,
                                            p.target,
                                            &p.task_id,
                                            "Spatial intent candidate proposal",
                                            prepared,
                                        )
                                    }
                                },
                            }
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::ReadProjectSource(p) => {
                        match crate::automation::sources::prepare_read(
                            &self.service,
                            editor,
                            repository,
                            p,
                        ) {
                            Err(error) => {
                                let _ = pending.reply.try_send(json!({"error":error}));
                            }
                            Ok(plan) => {
                                if self.source_read_busy.swap(true, Ordering::AcqRel) {
                                    let _ = pending
                                        .reply
                                        .try_send(json!({"error":{"code":"SOURCE_READER_BUSY"}}));
                                } else {
                                    let busy = self.source_read_busy.clone();
                                    let reply = pending.reply.clone();
                                    if thread::Builder::new()
                                        .name("openarchi-source-read".into())
                                        .spawn(move || {
                                            let response = plan.execute();
                                            busy.store(false, Ordering::Release);
                                            let _ = reply.try_send(response);
                                        })
                                        .is_err()
                                    {
                                        self.source_read_busy.store(false, Ordering::Release);
                                        let _ = pending.reply.try_send(
                                            json!({"error":{"code":"SOURCE_READER_UNAVAILABLE"}}),
                                        );
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    Request::RecoverDocument(p) => {
                        self.documents.push((p, pending.reply));
                        break;
                    }
                    Request::Recover(p) => {
                        let _ = pending
                            .reply
                            .try_send(self.changes.borrow_mut().recover(editor, p));
                        continue;
                    }
                    Request::Save(params) => {
                        if self.service.target(editor) != params.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if branch_info
                            .as_ref()
                            .is_some_and(|(active, _)| active.is_some())
                        {
                            let active = branch_info
                                .as_ref()
                                .and_then(|(name, _)| name.as_deref())
                                .unwrap_or("");
                            let _ = pending.reply.try_send(json!({"error":{
                                "code":"BRANCH_NOT_BASE",
                                "message":format!("Cannot save the main project file while active branch is {active:?}"),
                                "active_branch":active,
                                "fix_hint":"Switch back to base via manage_branches(action='switch', to_base=true) or commit the branch first"
                            }}));
                            continue;
                        }
                        if let Err(error) = self
                            .changes
                            .borrow_mut()
                            .unrestricted_write_authorization(editor)
                        {
                            let _ = pending.reply.try_send(error);
                            continue;
                        }
                        self.files.push(FilePending {
                            params,
                            reopen: false,
                            reply: pending.reply,
                        });
                        break;
                    }
                    Request::Reopen(params) => {
                        if self.service.target(editor) != params.target {
                            let _ = pending
                                .reply
                                .try_send(json!({"error":{"code":"TARGET_MISMATCH"}}));
                            continue;
                        }
                        if let Err(error) = self
                            .changes
                            .borrow_mut()
                            .unrestricted_write_authorization(editor)
                        {
                            let _ = pending.reply.try_send(error);
                            continue;
                        }
                        self.files.push(FilePending {
                            params,
                            reopen: true,
                            reply: pending.reply,
                        });
                        break;
                    }
                    Request::InvokeWorkbench(p) => {
                        self.enqueue_workbench(editor, p, pending.reply, object_tool);
                        break;
                    }
                    Request::WorkbenchOperation(p) => {
                        let _ = pending.reply.try_send(self.workbench_operation(p));
                        continue;
                    }
                    Request::WorkbenchCommands(target) => {
                        let response = if self.service.target(editor) != target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else {
                            json!({"result":{"target":target,"revision":editor.revision,"commands":crate::workbench::CommandRegistry::catalog(editor),"discovery_only":true}})
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::ObjectTool(target) => {
                        let response = if self.service.target(editor) != target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if let Some(session) = object_tool {
                            json!({"result":session.readback(editor.document_session())})
                        } else {
                            json!({"error":{"code":"HOST_SESSION_UNAVAILABLE"}})
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    Request::Instances => {
                        let _=pending.reply.try_send(json!({"result":{"instances":[{"target":self.service.target(editor),"build_version":env!("CARGO_PKG_VERSION"),"build_identity":self.build_identity,"capability_version":crate::automation::CAPABILITY_VERSION,"connected":true}]}}));
                        continue;
                    }
                    Request::NativeSchema => {
                        let _ = pending
                            .reply
                            .try_send(native_schema_response(environment.is_some()));
                        continue;
                    }
                    Request::NativeSchemaFull(_) => {
                        let _ = pending
                            .reply
                            .try_send(full_native_schema_response(environment.is_some()));
                        continue;
                    }
                    Request::Search(p) => {
                        let value = if self.service.target(editor) != p.target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if !(1..=100).contains(&p.limit) {
                            json!({"error":{"code":"INVALID_LIMIT","minimum":1,"maximum":100}})
                        } else {
                            let matches: Vec<_> = crate::automation_registry::command_names()
                                .into_iter()
                                .filter(|name| name.contains(&p.query.to_lowercase()))
                                .collect();
                            let binding = format!(
                                "{:x}",
                                Sha256::digest(
                                    serde_json::to_vec(&(
                                        &p.target,
                                        &p.query,
                                        p.limit,
                                        crate::automation::CAPABILITY_VERSION
                                    ))
                                    .unwrap()
                                )
                            );
                            let offset = if let Some(cursor) = p.cursor {
                                match cursor.split_once(':').and_then(|(hash, offset)| {
                                    if hash == binding {
                                        offset.parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                }) {
                                    Some(offset) => offset,
                                    None => {
                                        let _ = pending
                                            .reply
                                            .try_send(json!({"error":{"code":"INVALID_CURSOR"}}));
                                        continue;
                                    }
                                }
                            } else {
                                0
                            };
                            if offset > matches.len() {
                                json!({"error":{"code":"INVALID_CURSOR"}})
                            } else {
                                let end = (offset + p.limit).min(matches.len());
                                json!({"result":{"commands":matches[offset..end].iter().map(|name|json!({"name":name,"version":1,"native_type":crate::automation_registry::COMMANDS.contains(name)})).collect::<Vec<_>>(),"next_cursor":(end<matches.len()).then(||format!("{binding}:{end}"))}})
                            }
                        };
                        let _ = pending.reply.try_send(value);
                        continue;
                    }
                    Request::Describe(p) => {
                        let target = Target {
                            instance_id: p.instance_id,
                            project_id: p.project_id,
                            document_session_id: p.document_session_id,
                        };
                        let result = if self.service.target(editor) != target {
                            json!({"error":{"code":"TARGET_MISMATCH"}})
                        } else if let Some(name) = p.command.filter(|name| name != "batch_change") {
                            crate::automation_registry::describe(&name)
                                .map(|v| json!({"result":v}))
                                .unwrap_or_else(|| json!({"error":{"code":"COMMAND_NOT_FOUND"}}))
                        } else {
                            self.changes.borrow_mut().describe(editor, &target)
                        };
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareDiscovered(p) => {
                        let result = self.changes.borrow_mut().prepare_discovered_with_originals(
                            editor,
                            p.clone(),
                            admission.as_ref(),
                        );
                        if admission.is_none()
                            && result["error"]["code"] == "CITED_ORIGINAL_ADMISSION_REQUIRED"
                        {
                            match p.change.resolve().and_then(|native|native.lower(editor)).map_err(|message|json!({"error":{"code":"INVALID_NATIVE_COMMAND","message":message}})).and_then(|batch|editor.resolve_batch_commands(p.expected_revision,&batch).map(|(commands,_)|commands).map_err(|e|json!({"error":e}))) {
                                Ok(commands) => self.defer_cited_originals(editor, repository, Request::PrepareDiscovered(p), commands, pending.reply),
                                Err(error) => { let _ = pending.reply.try_send(error); }
                            }
                        } else {
                            let _ = pending.reply.try_send(result);
                        }
                        continue;
                    }
                    Request::PrepareScript(p) => {
                        let result = self.changes.borrow_mut().prepare_script(editor, p);
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::InspectScript(p) => {
                        let result = self.changes.borrow_mut().inspect_script(editor, p);
                        let _ = pending.reply.try_send(result);
                        continue;
                    }
                    Request::PrepareNative(p) => {
                        let catalogue = gsm_catalogue
                            .as_ref()
                            .and_then(|s| s.lock().ok().and_then(|s| s.clone()));
                        let result = self.changes.borrow_mut().prepare_native_with_catalogue(
                            editor,
                            p.clone(),
                            admission.as_ref(),
                            catalogue.as_deref(),
                        );
                        if admission.is_none()
                            && result["error"]["code"] == "CITED_ORIGINAL_ADMISSION_REQUIRED"
                        {
                            match p.change.lower_with_catalogue(editor,catalogue.as_deref()).map_err(|message|json!({"error":{"code":"INVALID_NATIVE_COMMAND","message":message}})).and_then(|batch|editor.resolve_batch_commands(p.expected_revision,&batch).map(|(commands,_)|commands).map_err(|e|json!({"error":e}))) {
                                Ok(commands) => self.defer_cited_originals(editor, repository, Request::PrepareNative(p), commands, pending.reply),
                                Err(error) => { let _ = pending.reply.try_send(error); }
                            }
                        } else {
                            let _ = pending.reply.try_send(result);
                        }
                        continue;
                    }
                    Request::Prepare(p) => {
                        let result = self.changes.borrow_mut().prepare_with_originals(
                            editor,
                            p.clone(),
                            admission.as_ref(),
                        );
                        if admission.is_none()
                            && result["error"]["code"] == "CITED_ORIGINAL_ADMISSION_REQUIRED"
                        {
                            match editor.resolve_batch_commands(p.expected_revision, &p.change) {
                                Ok((commands, _)) => self.defer_cited_originals(
                                    editor,
                                    repository,
                                    Request::Prepare(p),
                                    commands,
                                    pending.reply,
                                ),
                                Err(error) => {
                                    let _ = pending.reply.try_send(json!({"error":error}));
                                }
                            }
                        } else {
                            let _ = pending.reply.try_send(result);
                        }
                        continue;
                    }
                    Request::Commit(p) => {
                        let result = self.changes.borrow_mut().commit_with_originals(
                            editor,
                            p.clone(),
                            false,
                            admission.as_ref(),
                        );
                        if admission.is_none()
                            && result["error"]["code"] == "CITED_ORIGINAL_RECHECK_REQUIRED"
                        {
                            let commands =
                                self.changes.borrow().cited_preview_commands(&p.preview_id);
                            if let Some(commands) = commands {
                                self.defer_cited_originals(
                                    editor,
                                    repository,
                                    Request::Commit(p),
                                    commands,
                                    pending.reply,
                                );
                            } else {
                                let _ = pending.reply.try_send(json!({"error":{"code":"PREVIEW_NOT_FOUND"},"operation_submitted":false}));
                            }
                        } else {
                            let _ = pending.reply.try_send(result);
                        }
                        continue;
                    }
                    Request::Operation(p) => {
                        let _ = pending
                            .reply
                            .try_send(self.changes.borrow_mut().operation(editor, p));
                        continue;
                    }
                    Request::Undo(p) => {
                        let _ = pending
                            .reply
                            .try_send(self.changes.borrow_mut().undo(editor, p));
                        continue;
                    }
                    Request::Cancel(p) => {
                        let _ = pending
                            .reply
                            .try_send(self.changes.borrow_mut().cancel(editor, p));
                        continue;
                    }
                    Request::Query(wire) => {
                        let response = match self.query_with_governance(editor, wire) {
                            Ok(value) => json!({"result": value}),
                            Err(error) => json!({"error": error}),
                        };
                        let _ = pending.reply.try_send(response);
                        continue;
                    }
                    request => request,
                };
                let result = match request {
                    Request::ProjectSources(p) => {
                        crate::automation::sources::search(&self.service, editor, repository, &p)
                    }
                    Request::Validate(query) => self.service.validate(editor, &query),
                    Request::CitedReady { .. } => {
                        unreachable!("internal continuation was unwrapped before dispatch")
                    }
                    Request::InstalledGsm(_)
                    | Request::DetectGsm(_)
                    | Request::InspectSurfaceCatalog(_)
                    | Request::InspectGsm(_)
                    | Request::QueryGsm(_)
                    | Request::EvaluateGsm(_) => {
                        unreachable!()
                    }
                    Request::Target => Ok(json!({"target":self.service.target(editor)})),
                    Request::Context(target) => {
                        self.service.context(editor, &target).map(|mut value| {
                            value["viewport_camera"] = match &self.viewport_camera {
                                Some(camera) => json!(camera),
                                None => Value::Null,
                            };
                            value["project_sources"] =
                                crate::automation::sources::context(editor, repository);
                            value["task_updates"] =
                                crate::design_process::update::summary(&editor.project);
                            value["design_task_operations"] =
                                self.changes.borrow_mut().task_checkpoint(editor);
                            value["write_authorization"] =
                                self.changes.borrow_mut().authorization_status(editor);
                            value["permissions"] = if self
                                .changes
                                .borrow_mut()
                                .write_authorization(editor)
                                .is_ok()
                            {
                                json!(["read", "write"])
                            } else {
                                json!(["read"])
                            };
                            value
                        })
                    }
                    Request::QuerySchedule(query) => self.service.query_schedule(editor, &query),
                    Request::ProjectRules(request) => self.service.project_rules(editor, &request),
                    Request::SourceEvidence(request) => {
                        self.service.source_evidence(editor, &request)
                    }
                    Request::TerrainHeight(request) => {
                        self.service.terrain_height(editor, &request)
                    }
                    Request::AnalyzeSpaces(request) => {
                        self.service.analyze_spaces(editor, &request)
                    }
                    _ => unreachable!(),
                };
                let response = match result {
                    Ok(value) => json!({"result":value}),
                    Err(error) => json!({"error":error}),
                };
                let _ = pending.reply.try_send(response);
            }
        }
    }
    fn validate_control_pack_output_dir(
        raw_dir: &str,
        prefix: Option<&str>,
    ) -> Result<PathBuf, Value> {
        let dir = std::path::Path::new(raw_dir);
        if raw_dir.is_empty() || !dir.is_absolute() {
            return Err(json!({"error":{
                "code":"INVALID_OUTPUT_PATH",
                "message":"control_pack.output_dir must be an absolute directory path",
                "fix_hint":"Pass an absolute path (e.g. /path/to/control-pack) without relative '..' segments"
            }}));
        }
        if dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(json!({"error":{
                "code":"INVALID_OUTPUT_PATH",
                "message":"control_pack.output_dir must not contain '..' traversal components",
                "fix_hint":"Use a clean absolute path without '..'"
            }}));
        }
        if let Ok(meta) = fs::symlink_metadata(dir) {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(json!({"error":{
                    "code":"INVALID_OUTPUT_PATH",
                    "message":"control_pack.output_dir must name an ordinary directory, not a symlink or file"
                }}));
            }
        }
        if let Some(p) = prefix {
            if p.contains('/') || p.contains('\\') || p.contains("..") || p.contains('\0') {
                return Err(json!({"error":{
                    "code":"INVALID_OUTPUT_PATH",
                    "message":"control_pack.prefix must be a plain filename prefix without path separators"
                }}));
            }
        }
        Ok(dir.to_path_buf())
    }
    impl Endpoint {
        fn query_with_governance(&self, editor: &Editor, wire: QueryWire) -> Result<Value, Value> {
            let gov_semantic_key = wire.fields.iter().any(|f| f == "semantic_key");
            let gov_scope = wire.fields.iter().any(|f| f == "scope");
            let gov_manual_lock = wire.fields.iter().any(|f| f == "manual_lock");
            let any_gov = gov_semantic_key || gov_scope || gov_manual_lock;
            let requested_kind = wire.fields.iter().any(|f| f == "kind");

            let mut resolved_ids = wire.ids.clone();
            if let Some(keys) = &wire.semantic_keys {
                if self.service.target(editor) != wire.target {
                    return Err(json!({"code": "TARGET_MISMATCH"}));
                }
                if wire.expected_revision != editor.revision {
                    return Err(json!({"code": "REVISION_CONFLICT"}));
                }
                let mut key_ids = Vec::with_capacity(keys.len());
                for raw in keys {
                    let trimmed = raw.trim();
                    let found = if trimmed.is_empty() {
                        None
                    } else {
                        crate::governance::find_element_by_semantic_key(&editor.project, trimmed)
                    };
                    if let Some(el) = found {
                        key_ids.push(el.id);
                    } else {
                        return Err(json!({
                            "code": "SEMANTIC_KEY_NOT_FOUND",
                            "message": format!("No element has semantic_key {trimmed:?}"),
                            "fix_hint": "Call get_design_brief or query_model to inspect existing semantic_keys"
                        }));
                    }
                }
                if keys.is_empty() {
                    return Ok(json!({
                        "target": wire.target,
                        "revision": editor.revision,
                        "design_scope": wire.design_scope,
                        "elements": [],
                        "next_cursor": Value::Null,
                        "summary": {"scope": "all_matching_elements", "count": 0, "by_kind": {}}
                    }));
                }
                if resolved_ids.is_empty() {
                    resolved_ids = key_ids;
                } else {
                    resolved_ids.retain(|id| key_ids.contains(id));
                    if resolved_ids.is_empty() {
                        return Ok(json!({
                            "target": wire.target,
                            "revision": editor.revision,
                            "design_scope": wire.design_scope,
                            "elements": [],
                            "next_cursor": Value::Null,
                            "summary": {"scope": "all_matching_elements", "count": 0, "by_kind": {}}
                        }));
                    }
                }
            }

            let mut inner_fields: Vec<String> = wire
                .fields
                .into_iter()
                .filter(|f| f != "semantic_key" && f != "scope" && f != "manual_lock")
                .collect();
            let added_kind = if inner_fields.is_empty() && any_gov {
                inner_fields.push("kind".to_owned());
                true
            } else {
                false
            };
            let inner = Query {
                design_scope: wire.design_scope,
                target: wire.target,
                expected_revision: wire.expected_revision,
                ids: resolved_ids,
                kind: wire.kind,
                story: wire.story,
                region: wire.region,
                fields: inner_fields,
                limit: wire.limit,
                cursor: wire.cursor,
            };
            let mut value = self.service.query(editor, &inner).map_err(|err| {
                serde_json::to_value(err).unwrap_or_else(|_| json!({"code":"QUERY_FAILED"}))
            })?;
            if any_gov && let Some(rows) = value.get_mut("elements").and_then(Value::as_array_mut) {
                for row in rows {
                    if let Some(obj) = row.as_object_mut() {
                        let id = obj.get("id").and_then(Value::as_u64);
                        if added_kind && !requested_kind {
                            obj.remove("kind");
                        }
                        let el =
                            id.and_then(|eid| editor.project.elements.iter().find(|e| e.id == eid));
                        if gov_semantic_key {
                            obj.insert(
                                "semantic_key".to_owned(),
                                json!(el.and_then(|e| e.semantic_key.as_deref())),
                            );
                        }
                        if gov_scope {
                            obj.insert(
                                "scope".to_owned(),
                                json!(el.and_then(|e| e.scope.as_deref())),
                            );
                        }
                        if gov_manual_lock {
                            obj.insert(
                                "manual_lock".to_owned(),
                                json!(el.is_some_and(|e| e.manual_lock)),
                            );
                        }
                    }
                }
            }
            Ok(value)
        }
    }
    /// Shared wait budget and timeout contract for every transport. The desktop
    /// socket worker and the headless line loop classify identically.
    struct OperationTimeoutContext {
        request_id: String,
        target: Target,
    }
    impl OperationTimeoutContext {
        fn of(request: &Request) -> Option<Self> {
            match request {
                Request::Commit(p) => Some(Self {
                    request_id: p.request_id.clone(),
                    target: p.target.clone(),
                }),
                Request::Undo(p) => Some(Self {
                    request_id: p.request_id.clone(),
                    target: p.target.clone(),
                }),
                _ => None,
            }
        }
    }
    fn parse_timeout_env_ms(key: &str, default_ms: u64) -> Duration {
        let ms = std::env::var(key)
            .ok()
            .and_then(|raw| raw.trim().parse::<u64>().ok())
            .map(|value| value.clamp(10, 600_000))
            .unwrap_or(default_ms);
        Duration::from_millis(ms)
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum WaitKind {
        Snapshot,
        IfcExport,
        Audit,
        GsmEvaluation,
        SurfaceImport,
        GsmRead,
        JobRead,
        SourceRead,
        FastRead,
        Commit,
        Write,
    }
    impl WaitKind {
        fn of(request: &Request) -> Self {
            match request {
                Request::RenderViewSnapshot(_) | Request::OaCaptureAnnotatedView(_) => {
                    Self::Snapshot
                }
                Request::ExportIfc(_) => Self::IfcExport,
                Request::AuditModelGeometry(_) | Request::OaAuditArchitecture(_) => Self::Audit,
                Request::EvaluateGsm(_) => Self::GsmEvaluation,
                Request::InspectSurfaceCatalog(_) => Self::SurfaceImport,
                Request::InspectGsm(_) => Self::GsmRead,
                Request::PluginJobs(_) | Request::PluginJob(_) => Self::JobRead,
                Request::ReadProjectSource(_)
                | Request::ProjectRules(_)
                | Request::GetDesignBrief(_)
                | Request::OaInspectDesignContext(_) => Self::SourceRead,
                Request::OaProposeZoneLayout(_) => Self::FastRead,
                Request::Target
                | Request::Instances
                | Request::NativeSchema
                | Request::NativeSchemaFull(_)
                | Request::Describe(_)
                | Request::Search(_)
                | Request::Context(_)
                | Request::Query(_)
                | Request::QuerySchedule(_)
                | Request::Operation(_)
                | Request::WorkbenchCommands(_)
                | Request::WorkbenchOperation(_) => Self::FastRead,
                Request::Commit(_)
                | Request::PrepareScript(_)
                | Request::Prepare(_)
                | Request::PrepareNative(_)
                | Request::PrepareDiscovered(_)
                | Request::Save(_)
                | Request::Reopen(_)
                | Request::Undo(_)
                | Request::Recover(_)
                | Request::RecoverDocument(_)
                | Request::PublishPdf(_)
                | Request::OaDefineProgramGraph(_)
                | Request::OaManageDesignLocks(_)
                | Request::OaLowlevelCatalogExec(_)
                | Request::OaApplySemanticEdit(_) => Self::Commit,
                _ => Self::Write,
            }
        }
        fn timeout(self) -> Duration {
            match self {
                Self::Snapshot | Self::IfcExport | Self::Audit | Self::GsmRead => {
                    Duration::from_secs(120)
                }
                Self::GsmEvaluation => Duration::from_secs(30),
                Self::SurfaceImport => Duration::from_secs(600),
                Self::Commit => parse_timeout_env_ms("OPENARCHI_IPC_COMMIT_TIMEOUT_MS", 30_000),
                Self::Write => parse_timeout_env_ms("OPENARCHI_IPC_WRITE_TIMEOUT_MS", 10_000),
                Self::JobRead | Self::SourceRead | Self::FastRead => Duration::from_secs(5),
            }
        }
        fn timeout_response(
            self,
            publication: Option<&crate::publication_api::Publish>,
            op_ctx: Option<&OperationTimeoutContext>,
        ) -> Value {
            let timeout_ms = self.timeout().as_millis() as u64;
            match self {
                Self::Snapshot => {
                    json!({"error":{"code":"SNAPSHOT_TIMEOUT","retry_safe":true,"recovery":"Read-only image render may still finish; inspect output_path before retrying. No model change."}})
                }
                Self::IfcExport => {
                    json!({"error":{"code":"IFC_EXPORT_TIMEOUT","retry_safe":true,"recovery":"Read-only IFC export may still finish; inspect output_path before retrying. No model change."}})
                }
                Self::Audit => {
                    json!({"error":{"code":"AUDIT_TIMEOUT","retry_safe":true,"recovery":"Read-only geometry audit timed out; no model change. Retry the same revision."}})
                }
                Self::GsmEvaluation => {
                    json!({"error":{"code":"GSM_EVALUATION_TIMEOUT","recovery":"Read-only immutable evaluation; no project operation was submitted. Inspect the original input identity and current target before requesting another evaluation."}})
                }
                Self::SurfaceImport => {
                    json!({"error":{"code":"SURFACE_IMPORT_TIMEOUT","recovery":"No project change. Installation may still finish; query action list_installed before taking another action. Never automatically repeat an unknown installation."}})
                }
                Self::GsmRead => {
                    json!({"error":{"code":"GSM_READ_TIMEOUT","recovery":"Read-only file inspection; no model change. Native library loading may finish on its worker."}})
                }
                Self::JobRead => {
                    json!({"error":{"code":"JOB_READ_TIMEOUT","recovery":"Readonly query only; inspect the same original project/request identity. No dispatch or model effect."}})
                }
                Self::SourceRead | Self::FastRead => {
                    json!({"error":{"code":"SOURCE_READ_TIMEOUT","recovery":"Readonly; retry with the same source/context identity. No model effect."}})
                }
                Self::Commit | Self::Write => match publication {
                    Some(p) => {
                        json!({"error":{"code":"PUBLICATION_OUTCOME_UNKNOWN","retry_safe":false,"target":p.target,"request_id":p.request_id,"output_dir":p.output_dir,"read_tool":"get_publication_result","recovery":"Publication may still finish. Query the original request; never replay or change its identity."}})
                    }
                    None => match op_ctx {
                        Some(ctx) => {
                            json!({"error":{
                                "code":"OPERATION_OUTCOME_UNKNOWN",
                                "status":"in_progress",
                                "retry_safe":false,
                                "operation_id":ctx.request_id,
                                "request_id":ctx.request_id,
                                "target":ctx.target,
                                "wait_timeout_ms":timeout_ms,
                                "read_tool":"get_operation",
                                "message":format!("Operation {} is still in progress after waiting {} ms.", ctx.request_id, timeout_ms),
                                "recovery":"The host is still processing this operation. Poll get_operation with the same target and request_id before retrying.",
                                "fix_hint":"Call get_operation(target=..., request_id=operation_id) to confirm whether status reached 'committed' or 'undone'; never replay with a new request_id."
                            }})
                        }
                        None => {
                            json!({"error":{
                                "code":"OPERATION_OUTCOME_UNKNOWN",
                                "status":"in_progress",
                                "retry_safe":false,
                                "wait_timeout_ms":timeout_ms,
                                "read_tool":"get_operation",
                                "message":format!("Write operation exceeded the {} ms synchronous wait window and may still be finishing.", timeout_ms),
                                "recovery":"Query the original request_id via get_operation before replaying any write.",
                                "fix_hint":"Wait briefly and call get_operation or get_context to inspect the latest revision; raise OPENARCHI_IPC_COMMIT_TIMEOUT_MS if committing very large GSM payloads."
                            }})
                        }
                    },
                },
            }
        }
    }
    fn executable_identity() -> Value {
        let digest = || -> std::io::Result<String> {
            let mut file = fs::File::open(std::env::current_exe()?)?;
            let mut hasher = Sha256::new();
            let mut bytes = [0u8; 65536];
            loop {
                let n = file.read(&mut bytes)?;
                if n == 0 {
                    break;
                }
                hasher.update(&bytes[..n]);
            }
            Ok(format!("{:x}", hasher.finalize()))
        };
        match digest() {
            Ok(hash) => {
                json!({"status":"available","binary_sha256":hash,"package_version":env!("CARGO_PKG_VERSION"),"profile":if cfg!(debug_assertions){"debug"}else{"release"}})
            }
            Err(_) => json!({"status":"unknown","package_version":env!("CARGO_PKG_VERSION")}),
        }
    }
    #[cfg(unix)]
    fn read_frame(
        stream: &mut std::os::unix::net::UnixStream,
        stop: &AtomicBool,
    ) -> Result<Vec<u8>, &'static str> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("HOST_STOPPED");
            }
            if std::time::Instant::now() >= deadline {
                return Err("FRAME_TIMEOUT");
            }
            match stream.read(&mut buffer) {
                Ok(0) => return Err("INVALID_FRAME"),
                Ok(count) => {
                    bytes.extend_from_slice(&buffer[..count]);
                    if bytes.len() > 262144 {
                        return Err("INVALID_FRAME");
                    }
                    if let Some(end) = bytes.iter().position(|b| *b == b'\n') {
                        if end + 1 != bytes.len() {
                            return Err("INVALID_FRAME");
                        }
                        if bytes.len() > 65536
                            && serde_json::from_slice::<Value>(&bytes)
                                .ok()
                                .and_then(|frame| {
                                    frame
                                        .get("method")
                                        .and_then(Value::as_str)
                                        .map(str::to_owned)
                                })
                                .as_deref()
                                != Some("prepare_script")
                        {
                            return Err("INVALID_FRAME");
                        }
                        return Ok(bytes);
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) => {}
                Err(_) => return Err("INVALID_FRAME"),
            }
        }
    }
    impl Drop for Endpoint {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            #[cfg(unix)]
            if fs::symlink_metadata(&self.path)
                .is_ok_and(|m| (m.dev(), m.ino()) == self.socket_identity)
            {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
    #[cfg(all(test, unix))]
    mod gate_tests {
        use super::*;
        use std::{
            io::{BufRead, BufReader},
            os::unix::net::UnixStream,
            path::Path,
            sync::mpsc,
            time::Instant,
        };
        fn call(endpoint: &mut Endpoint, editor: &mut Editor, path: &Path, value: Value) -> Value {
            let path = path.to_owned();
            let (tx, rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let mut s = UnixStream::connect(path).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                writeln!(s, "{value}").unwrap();
                let mut line = String::new();
                BufReader::new(s).read_line(&mut line).unwrap();
                tx.send(serde_json::from_str::<Value>(&line).unwrap())
                    .unwrap();
            });
            let start = Instant::now();
            let result = loop {
                endpoint.poll(editor);
                if let Ok(v) = rx.try_recv() {
                    break v;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(2));
            };
            worker.join().unwrap();
            result
        }

        #[test]
        fn mass_space_default_host_socket_reads_previews_and_suspends_after_user_edit() {
            use crate::{
                application_host::ApplicationHost,
                command::ModelCommand,
                mass_spaces,
                model::{Material, Point, Project, Shape},
            };
            fn request(
                endpoint: &mut Endpoint,
                host: &mut ApplicationHost,
                path: &std::path::Path,
                value: Value,
            ) -> Value {
                let path = path.to_owned();
                let (tx, rx) = mpsc::channel();
                let worker = thread::spawn(move || {
                    let mut stream = UnixStream::connect(path).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    writeln!(stream, "{value}").unwrap();
                    let mut line = String::new();
                    BufReader::new(stream).read_line(&mut line).unwrap();
                    tx.send(serde_json::from_str::<Value>(&line).unwrap())
                        .unwrap();
                });
                let start = Instant::now();
                let response = loop {
                    endpoint.poll_with_host(host, None);
                    if let Ok(value) = rx.try_recv() {
                        break value;
                    }
                    assert!(start.elapsed() < Duration::from_secs(5));
                    thread::sleep(Duration::from_millis(2));
                };
                worker.join().unwrap();
                response
            }
            let root = PathBuf::from("/tmp").join(format!(
                "oa-ms-ipc-{}",
                &crate::storage::new_document_identity()[..16]
            ));
            fs::create_dir(&root).unwrap();
            let mut p = Project::default();
            p.add(
                0,
                Material::Plaster,
                Shape::ConceptMass {
                    spec: crate::concept_mass::ConceptMassSpec {
                        deformation: vec![],
                        polyhedron: None,
                        arcs: vec![],
                        hole_arcs: vec![],
                        outline: vec![
                            Point::new(0., 0.),
                            Point::new(4., 0.),
                            Point::new(4., 3.),
                            Point::new(0., 3.),
                        ],
                        holes: vec![],
                        height: 5.,
                        bottom_offset: 0.,
                        exclude_from_gfa: false,
                        imported_open_surface: false,
                    },
                },
            );
            let mut host = ApplicationHost::new(p);
            let path = root.join("ipc/app.sock");
            let mut endpoint =
                Endpoint::bind_for_host(path.clone(), false, Some(root.join("journal")), &mut host)
                    .unwrap();
            let target = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"get_target"}),
            )["result"]["target"]
                .clone();
            let query = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"query_mass_spaces","params":{"target":target,"expected_revision":0,"mass":1,"offset":0,"limit":4}}),
            );
            let stamp = query["result"]["source"]["expected_sha256"]
                .as_str()
                .unwrap();
            assert_eq!(query["result"]["source"]["authored_area_m2"], 12.);
            let change = json!({"version":1,"edits":[{"operation":"mass_space","edit":{"action":"create","mass":1,"expected_source_sha256":stamp,"name":"Assumed space","purpose":"Unknown","height":3.,"assumption":"Explicit concept assumption, not measured"}}]});
            let prepare = json!({"method":"prepare_native_change","params":{"target":target,"expected_revision":0,"change":change}});
            let denied = request(&mut endpoint, &mut host, &path, prepare.clone());
            assert_eq!(denied["error"]["code"], "WRITE_NOT_AUTHORIZED", "{denied}");
            endpoint.set_write_enabled(true, &host.document.editor); // explicit existing native authorization, no runner-only fence
            host.set_remote_interaction_blocked(true);
            let active = request(&mut endpoint, &mut host, &path, prepare.clone());
            assert_eq!(
                active["error"]["code"], "USER_INTERACTION_ACTIVE",
                "{active}"
            );
            host.set_remote_interaction_blocked(false);
            host.pause_remote_writes(true);
            let paused = request(&mut endpoint, &mut host, &path, prepare.clone());
            assert_eq!(paused["error"]["code"], "REMOTE_WRITES_PAUSED");
            let still_readable = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"get_target"}),
            );
            assert!(still_readable.get("result").is_some());
            assert_eq!(host.document.editor.project.elements.len(), 1);
            host.pause_remote_writes(false);
            let preview = request(&mut endpoint, &mut host, &path, prepare.clone());
            assert_eq!(
                preview["result"]["mass_space_change"]["after"][0]["mass"], 1,
                "{preview}"
            );
            assert_eq!(host.document.editor.project.elements.len(), 1);
            let commit = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"commit_change","params":{"target":target,"preview_id":preview["result"]["preview_id"],"request_id":"original-space-socket"}}),
            );
            assert_eq!(commit["result"]["status"], "committed", "{commit}");
            let before_user = host.document.editor.project.clone();
            let zone = before_user.design_process.mass_spaces[0].zone;
            let l = before_user.design_process.mass_spaces[0].clone();
            let mut user = host
                .document
                .editor
                .project
                .elements
                .iter()
                .find(|e| e.id == zone)
                .unwrap()
                .clone();
            user.name = "User protected name".into();
            host.document
                .editor
                .apply(ModelCommand::UpdateElement { element: user })
                .unwrap();
            let protected = host.document.editor.project.clone();
            let revision = host.document.editor.revision;
            let new_read = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"query_mass_spaces","params":{"target":target,"expected_revision":revision,"zone":zone,"offset":0,"limit":4}}),
            );
            assert_eq!(
                new_read["result"]["links"][0]["status"],
                "Linked space has user edits"
            );
            let refresh = json!({"method":"prepare_native_change","params":{"target":target,"expected_revision":revision,"change":{"version":1,"edits":[{"operation":"mass_space","edit":{"action":"refresh","zone":zone,"expected_sha256":mass_spaces::expected(&l)}}]}}});
            let suspended = request(&mut endpoint, &mut host, &path, refresh.clone());
            assert_eq!(
                suspended["error"]["code"], "WRITE_AUTHORIZATION_SUSPENDED",
                "{suspended}"
            );
            endpoint.set_write_enabled(true, &host.document.editor); // even a new native grant cannot authorize geometric overwrite of an edited Zone
            let refused = request(&mut endpoint, &mut host, &path, refresh);
            assert!(refused["error"].is_object(), "{refused}");
            assert!(refused.to_string().contains("user edits"), "{refused}");
            assert_eq!(host.document.editor.project, protected);
            let stale = request(
                &mut endpoint,
                &mut host,
                &path,
                json!({"method":"query_mass_spaces","params":{"target":target,"expected_revision":0,"zone":zone,"offset":0,"limit":4}}),
            );
            assert_eq!(stale["error"]["code"], "REVISION_CONFLICT");
            drop(endpoint);
            drop(host);
            fs::remove_dir_all(root).unwrap();
        }
        #[test]
        fn automation_queued_request_wakes_owner_before_any_editor_poll() {
            let root = PathBuf::from("/tmp").join(format!(
                "oa-wake-{}",
                &crate::storage::new_document_identity()[..16]
            ));
            fs::create_dir(&root).unwrap();
            let path = root.join("ipc/app.sock");
            let mut endpoint = Endpoint::bind_configured(path.clone(), false, None).unwrap();
            let (notify, wake) = mpsc::channel();
            endpoint.set_wake(move || {
                notify.send(()).unwrap();
            });
            let worker = thread::spawn(move || {
                let mut stream = UnixStream::connect(path).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                writeln!(stream, "{}", json!({"method":"get_target"})).unwrap();
                let mut line = String::new();
                BufReader::new(stream).read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            });
            wake.recv_timeout(Duration::from_secs(2)).unwrap();
            let mut editor = Editor::new(crate::model::Project::default());
            let before = editor.project.clone();
            endpoint.poll(&mut editor);
            let response = worker.join().unwrap();
            assert!(response["result"]["target"].is_object(), "{response}");
            assert_eq!(editor.project, before);
            assert_eq!(editor.revision, 0);
            assert!(!editor.dirty());
            drop(endpoint);
            fs::remove_dir_all(root).unwrap();
        }
        #[test]
        fn mcp_gate_two_instances_sessions_and_readonly_writes_are_independent() {
            let root = PathBuf::from("/tmp").join(format!(
                "oa-gate-{}",
                &crate::storage::new_document_identity()[..16]
            ));
            fs::create_dir(&root).unwrap();
            let a_path = root.join("a/app.sock");
            let b_path = root.join("b/app.sock");
            let mut a = Endpoint::bind_configured(a_path.clone(), false, None).unwrap();
            let mut b = Endpoint::bind_configured(b_path.clone(), false, None).unwrap();
            let mut ea = Editor::new(crate::model::Project::default());
            let mut eb = Editor::new(ea.project.clone());
            eb.adopt_document_identity(ea.project_identity().into())
                .unwrap();
            let target_a = call(&mut a, &mut ea, &a_path, json!({"method":"get_target"}))["result"]
                ["target"]
                .clone();
            let target_b = call(&mut b, &mut eb, &b_path, json!({"method":"get_target"}))["result"]
                ["target"]
                .clone();
            assert_ne!(target_a["instance_id"], target_b["instance_id"]);
            assert_eq!(target_a["project_id"], target_b["project_id"]);
            let before = (
                ea.project.clone(),
                eb.project.clone(),
                ea.revision,
                eb.revision,
            );
            assert_eq!(
                call(
                    &mut b,
                    &mut eb,
                    &b_path,
                    json!({"method":"get_context","params":target_a})
                )["error"]["code"],
                "TARGET_MISMATCH"
            );
            let change = json!({"version":1,"creates":[{"name":"wall","story":0,"layer":1,"material":"concrete","geometry":{"type":"wall","start":{"x":0.,"y":0.},"end":{"x":4.,"y":0.},"thickness":0.2,"height":3.}}]});
            for (target, expected) in [
                (&target_a, "TARGET_MISMATCH"),
                (&target_b, "WRITE_NOT_AUTHORIZED"),
            ] {
                assert_eq!(
                    call(
                        &mut b,
                        &mut eb,
                        &b_path,
                        json!({"method":"prepare_native_change","params":{"target":target,"expected_revision":0,"change":change}})
                    )["error"]["code"],
                    expected
                );
            }
            let build = call(&mut a, &mut ea, &a_path, json!({"method":"list_instances"}));
            assert_eq!(
                build["result"]["instances"][0]["build_identity"]["binary_sha256"]
                    .as_str()
                    .unwrap()
                    .len(),
                64
            );
            assert_eq!(
                (
                    ea.project.clone(),
                    eb.project.clone(),
                    ea.revision,
                    eb.revision
                ),
                before
            );
            assert!(!ea.dirty() && !eb.dirty());
            assert!(ea.undo.is_empty() && eb.undo.is_empty());
            let mut next = Editor::new(eb.project.clone());
            next.adopt_document_identity(eb.project_identity().into())
                .unwrap();
            eb = next;
            assert_eq!(
                call(
                    &mut b,
                    &mut eb,
                    &b_path,
                    json!({"method":"get_context","params":target_b})
                )["error"]["code"],
                "TARGET_MISMATCH"
            );
            drop(a);
            drop(b);
            fs::remove_dir_all(root).unwrap();
        }
    }
}
pub use service::{Endpoint, FileParams, WorkbenchInvoke};
