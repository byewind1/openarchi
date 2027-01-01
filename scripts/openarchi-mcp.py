#!/usr/bin/env python3
"""Local stdio MCP adapter for OpenArchi.

Defaults to a zero-resistance headless session (`openarchi-cli serve-stdio`): no
desktop window, no Unix socket and no PYTHONPATH setup. Passing --socket keeps
the original desktop collaboration mode. Never edits client settings and never
starts the GUI application.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import socket
import sys

PROTOCOL = '2025-11-25'
OADP_PRIMITIVE_TOOLS = (
    'oa_inspect_design_context',
    'oa_define_program_graph',
    'oa_manage_design_locks',
    'oa_audit_architecture',
    'oa_capture_annotated_view',
    'oa_lowlevel_catalog_exec',
    'oa_define_site_envelope',
    'oa_explore_branches',
    'oa_compile_zones_to_bim',
    'oa_propose_zone_layout',
    'oa_apply_semantic_edit',
)
OADP_PROFILE_TOOLS = ('get_target', 'get_context') + OADP_PRIMITIVE_TOOLS
TOOL_PROFILES = ('all', 'oadp')


def resolve_tool_profile(cli_value=None):
    raw = cli_value if cli_value is not None else os.environ.get('OPENARCHI_MCP_TOOL_PROFILE')
    if raw is None or not str(raw).strip():
        return 'all'
    profile = str(raw).strip().lower()
    if profile not in TOOL_PROFILES:
        raise ValueError('Invalid tool profile %r; expected one of %s' % (raw, ', '.join(TOOL_PROFILES)))
    return profile

INSTRUCTIONS = (
    'OpenArchi v0.5.0 headless BIM runtime (SDK v0.5.0). Real model, not a mock.\n'
    '1. ORIENT (<4KB): start with get_target -> get_design_brief (stories, grids, zones, '
    'semantic_keys, manual_locks, active branch, open findings). Avoid full-model dumps.\n'
    '2. BRANCHES: explore options on isolated branches with manage_branches(fork/switch/diff/commit/'
    'discard). Commit blocks with BRANCH_COMMIT_CONFLICT + fix_hint on base drift or manual_lock; '
    'save_project refuses on non-base branches.\n'
    '3. GOVERNED MODELING: prefer run_modeling_script with wall.chain, facade.ribbon_window, '
    'slab.parapet, column.grid, ramp.u_turn, zone.room. Assign semantic_key and scope (and '
    'allowed_scopes on batches); never touch manual_lock=true elements. Follow fix_hint on errors.\n'
    '4. AUDIT & CONTROL PACK: run audit_model_geometry(profile=standard) and clear every error. '
    'Use render_view_snapshot(arch_review|cutaway_axon) or pass control_pack:{output_dir,prefix} to '
    'export aligned shaded/line/depth/id_mask PNGs + legend JSON.\n'
    '5. SAFETY: prepare+commit once with a saved request_id; query get_operation on lost reply, '
    'never replay writes. SI units (m, m2, m3). Declared numbers are assumptions, not survey facts.\n'
    '6. OADP PHASE 1: prefer oa_inspect_design_context, oa_define_program_graph, '
    'oa_manage_design_locks, oa_audit_architecture (6-dim), oa_capture_annotated_view (overlays), '
    'and oa_lowlevel_catalog_exec (search_and_describe / execute_batch with $ref).'
)

MAX_INLINE_SCRIPT_BYTES = 16384
TARGET = {'type': 'object', 'properties': {'instance_id': {'type': 'string'}, 'project_id': {'type':'string','minLength':64,'maxLength':64}, 'document_session_id': {'type': 'integer', 'minimum': 1}}, 'required': ['instance_id', 'project_id', 'document_session_id'], 'additionalProperties': False}
TOOLS = [
    {'name':'list_installed_gsm_libraries','description':'List durable OA local GSM libraries; no original source, converter, project write or running Archicad required.','inputSchema':{'type':'object','additionalProperties':False}},
    {'name':'evaluate_gsm_object','description':'Read-only parameterized GSM evaluation through the native shared kernel, with target/revision guard and paginated local geometry. Preserves warnings; does not place, save, grant permission or require running Archicad.','inputSchema':{'type':'object'}},
    {'name':'query_gsm_library','description':'Search and inspect the same admitted GSM catalogue as native UI, without disk access or evaluation. Use definition_id to distinguish names; limit=1 for parameter pagination or compatible immutable instance. No project write or renewed authorization.','inputSchema':{'type':'object'}},
    {'name':'detect_gsm_libraries','description':'Explicit read-only detection in known Archicad installation folders. Does not launch Archicad or scan the entire disk. Returns library roots and selected converter identity.','inputSchema':{'type':'object','additionalProperties':False}},
    {'name':'inspect_surface_catalog','description':'Import Basic surface definitions once or browse the durable OA local library without source/converter access. Explicit install/update can take minutes; inspect the installed list after a timeout before any further action. Returns immutable candidate_id and metadata for shared import_surfaces preparation; no model write or running Archicad.','inputSchema':{'type':'object'}},
    {'name':'inspect_gsm_library','description':'Read explicitly selected GSM/folder/LCF/libpack through hash-pinned installed converter. No running Archicad. Admits only independently evaluated script subset; unsupported entries include errors and cannot be placed. Returns paged parameters and optionally typed gsm_object instance input for shared prepare_native_change. Does not modify project.','inputSchema':{'type':'object'}},
    {'name':'prepare_script','description':'Prepare a bounded script-generated batch of 1-32 new ConceptMass objects with declared source, frozen inputs and provenance. No code is executed by the app. Use exact Rust script_prepare_schema from get_native_schema; all existing target/revision/context/authorization checks apply. Inspect original run_id after response loss; never replay or change identity.', 'inputSchema':{'type':'object'}},
    {'name':'inspect_script','description':'Read original script preparation, current preview, original operation and persistent output provenance/status. Does not run code or renew authority.', 'inputSchema':{'type':'object','properties':{'target':TARGET,'run_id':{'type':'string','pattern':'^[a-f0-9]{64}$'}},'required':['target','run_id'],'additionalProperties':False}},

    {'name':'list_workbench_commands', 'description':'Read the native workbench command catalog for the exact current document target. Returns stable command IDs, effects, parameter schemas and current disabled reasons. Discovery only; does not enable remote execution or change model/write permissions.', 'inputSchema': TARGET},
    {'name':'query_project_rules','description':'Read original revisions, cited requirements, lifecycle declarations or condition verification needs in revision-bound pages (1-10 entries, up to1 MiB). Declarations, missing topics, stale decisions and links remain explicit. The checks section separates stored numerical values from current cited results. Cited results require exact bound-original verification; missing, changed or rejected originals remain unknown. Never a compliance or approval verdict.', 'inputSchema':{'type':'object','additionalProperties':False,'required':['target','expected_revision','section','offset','limit'],'properties':{'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'section':{'type':'string','enum':['sources','requirements','lifecycle','conditions','checks']},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':10}}}},
    {'name':'query_source_evidence','description':'Read complete declared source notes and typed link statuses in revision-bound pages (1-10 notes, up to1 MiB). Use next_offset; source text is unverified and not approval.', 'inputSchema':{'type':'object','additionalProperties':False,'required':['target','expected_revision','offset','limit'],'properties':{'topics':{'type':'boolean','default':False,'description':'True reads persistent object discussion history, topic_sha256, frozen inputs, declared Agent replies and current link/input statuses. Replies are suggestions with declared identity, not authenticated execution or approval. Optional assignment carries an explicitly submitted pull-task request and lifecycle. Read its mode and get_context write_authorization scope before claiming or writing; fresh reads never resume permission. Saved task records do not start a model or retain session write authority.'},'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':10}}}},
    {'name':'query_terrain_height','description':'Read-only revision-bound model XY terrain elevation in metres. Missing surface, holes and outside coverage remain unknown; declared numeric height is not survey approval.', 'inputSchema':{'type':'object','additionalProperties':False,'required':['target','expected_revision','xy_m'],'properties':{'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'xy_m':{'type':'array','items':{'type':'number'},'minItems':2,'maxItems':2}}}},
    {'name':'analyze_spaces','description':'Read-only spatial analysis at an explicit revision. Returns authored area/space volume totals, gross wall footprint overlap, same-story overlap and near-boundary relations within 0.25m (not door connectivity). Optional explicit boundary and holes require story; uncovered area includes walls/voids unless excluded. At most 256 spaces per request, 512 returned relations with explicit total/truncation. Explicit design_scope all/main/option binds spaces and gross-wall inputs; omitted means all (mixed alternatives, not comparison). Unknown option or option-specific wall joins reject. Does not update boundaries or model.', 'inputSchema':{'type':'object','additionalProperties':False,'required':['target','expected_revision','options'],'properties':{'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'options':{'type':'object','additionalProperties':False,'properties':{'design_scope':{'oneOf':[{'type':'object','properties':{'type':{'const':'all'}},'required':['type'],'additionalProperties':False},{'type':'object','properties':{'type':{'const':'main'}},'required':['type'],'additionalProperties':False},{'type':'object','properties':{'type':{'const':'option'},'id':{'type':'integer','minimum':1}},'required':['type','id'],'additionalProperties':False}]},'story':{'type':['integer','null'],'minimum':0},'boundary':{'type':['array','null'],'items':{'type':'object','properties':{'x':{'type':'number'},'y':{'type':'number'}},'required':['x','y'],'additionalProperties':False}},'holes':{'type':'array','items':{'type':'array','items':{'type':'object','properties':{'x':{'type':'number'},'y':{'type':'number'}},'required':['x','y'],'additionalProperties':False}}}}}}}},

    {'name': 'get_target', 'description': 'Discover the target on this explicitly configured local application endpoint. Does not start an application.', 'inputSchema': {'type': 'object', 'properties': {}, 'additionalProperties': False}},
    {'name': 'get_context', 'description': 'Read current revision, SI units, stories and selection on the bound document.', 'inputSchema': TARGET},
    {'name': 'query_model', 'description': 'Read a revision-bound page and full-filter count summary. Supports optional semantic_keys lookup and governance fields semantic_key, scope, manual_lock alongside standard fields. Fields bounds/quantities/validation use shared derived sources (source-only validation). Nominal area semantics vary by type; material, void, concept-envelope and habitable-space volumes are separate. Lengths in shape are metres. Continue only using returned next_cursor and identical query.', 'inputSchema': {'type': 'object', 'properties': {'target': TARGET, 'expected_revision': {'type': 'integer', 'minimum': 0}, 'ids': {'type': 'array', 'items': {'type': 'integer', 'minimum': 1}}, 'semantic_keys': {'type': 'array', 'items': {'type': 'string'}}, 'kind': {'type': ['string', 'null'], 'enum': ['GSM object', 'Wall', 'Slab', 'Column', 'Beam', 'Roof', 'Stair', 'Polyline', 'Zone', 'Concept mass', 'Door', 'Window', None]}, 'story': {'type': ['integer', 'null'], 'minimum': 0}, 'region': {'type':['object','null'],'description':'Inclusive project-space XYZ display-bounds overlap, metres; not exact solid intersection. min <= max. Source failures return diagnostics, never silent omissions.','properties':{'min':{'type':'array','items':{'type':'number'},'minItems':3,'maxItems':3},'max':{'type':'array','items':{'type':'number'},'minItems':3,'maxItems':3}},'required':['min','max'],'additionalProperties':False}, 'fields': {'type': 'array', 'minItems': 1, 'items': {'type': 'string', 'enum': ['id', 'kind', 'story', 'name', 'shape', 'slab_contour', 'wall_contour', 'opening_joinery', 'spatial_edit', 'gsm_object', 'layer', 'material', 'bounds', 'quantities', 'validation', 'semantic_key', 'scope', 'manual_lock']}}, 'limit': {'type': 'integer', 'minimum': 1, 'maximum': 100}, 'cursor': {'type': ['string', 'null']}}, 'required': ['target', 'expected_revision', 'fields', 'limit'], 'additionalProperties': False}}
]
# Optional local relation filter; the host shares this definition with native navigation.
next(t for t in TOOLS if t['name']=='query_source_evidence')['inputSchema']['properties']['object_targets'] = {
    'type':'array','maxItems':16,'uniqueItems':True,
    'description':'Only with topics=true. Empty/omitted retains all history. Filter by recorded object IDs, explicit mass-space links and task result mappings. Read-only relevance, never write authority or automatic task resume.',
    'items':{'oneOf':[
        {'type':'object','additionalProperties':False,'required':['type','id'],'properties':{'type':{'const':'element'},'id':{'type':'integer','minimum':1}}},
        {'type':'object','additionalProperties':False,'required':['type','sheet_id','key'],'properties':{'type':{'const':'program_row'},'sheet_id':{'type':'string','minLength':1,'maxLength':256},'key':{'type':'string','minLength':1,'maxLength':256}}}
    ]}
}

def object_schema(properties, required):
    return {'type': 'object', 'properties': properties, 'required': required, 'additionalProperties': False}


for name, description, schema in [
    ('get_object_tool','Read shared native Object defaults/settings draft and generation; use discovered tool.object_settings actions to edit. No model mutation or evaluation.',TARGET),
    ('query_object_task_operations','Read original journal phases/targets/request IDs for one persisted object task. This is recovery metadata, not current model effect or task reauthorization. Inspect unknown results by original identity; never replay a write. Task handoff is explicit connected-client pull, not an automatic outbound model call.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'request_id':{'type':'string','minLength':64,'maxLength':64}},['target','expected_revision','request_id'])),
    ('prepare_spatial_intent','Prepare two new editable Zone candidates from already-read imported unscaled spatial intent images and the requested outcome. All numerical geometry is declared design assumption, not survey/code fact. Preserves every existing element/task/choice; no complete brief/classification/2D tracing prerequisite. Requires existing explicit write authority and exact model/context/source revisions; reading fresh context never renews permission. Formal SDK discovery exposes the exact Rust schema (raw IPC get_native_schema); commit/cancel/inspect using existing operation tools and retain the original task/request identity. Source references and interpretation claims are declarations, not an automatic architectural verdict.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_context_revision':{'type':'string'},'expected_sources_revision':{'type':'string'},'task_id':{'type':'string','minLength':64,'maxLength':64},'draft':{'type':'object','description':'Typed spatial intent draft; formal SDK exposes exact Rust-generated schema. Geometry coordinates/height in metres; two corresponding candidate sets; existing image page IDs/SHA.'}},['target','expected_revision','expected_context_revision','expected_sources_revision','task_id','draft'])),
    ('query_mass_spaces','Read explicit mass/Zone association status, assumptions, source and target guards and authored area in the shared project. Optional mass/zone filters return current object stamps before creating or binding; no write or renewed authorization. Missing links remain inspectable without filters. Same story/option only; not net floor area or compliance.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'mass':{'type':['integer','null'],'minimum':1},'zone':{'type':['integer','null'],'minimum':1},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':4}},['target','expected_revision','offset','limit'])),
    ('query_schedule','Read saved interactive schedule definitions and, for one definition name, its live element table (id, kind, story, name, length/area/volume) recomputed from the authoritative model at the exact revision. Omit name for the definition list only. No write and no second model: edit definitions through prepare_native_change edits operation set_schedules (describe_command first); change element names through the existing patch_spatial name field. Quantities use the same derived sources as query_model; lengths metres, areas m2, volumes m3.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'name':{'type':['string','null'],'minLength':1,'maxLength':256}},['target','expected_revision'])),
    ('query_model_figures','Read project-owned linked figure IDs and report_templates (ordered chapter titles and figure references, exact original guards), scope, source hashes, cached quantities and current/stale/missing status. Paginate with exact model revision; no write, approval or task reauthorization.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':4}},['target','expected_revision','offset','limit'])),
    ('query_task_updates','Read immutable project task updates and current scoped geometry/source status. Declarations are not approval or authorization. Paginate with exact model revision; no replay or write.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':4}},['target','expected_revision','offset','limit'])),
    ('query_design_reviews','Read frozen design reviews over committed scoped updates: bounded paged summaries, one full detail with element diffs, and appended feedback. Briefs are declarations, not host verdicts; no geometry or write authority. Default page size 20, summary pages stay under 16KiB.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':20},'review_id':{'type':'string','maxLength':64,'description':'return the full frozen detail of this review instead of the page'}},['target','expected_revision'])),
    ('prepare_task_update','Prepare a bounded same-type geometry update of 1–16 existing members of the current task candidate, with explicit task instruction/source versions/interpretation/assumptions and comparison fingerprint. No creation, deletion or unrelated edits. Exact Rust schema through formal SDK/get_native_schema. Shared preview/commit/cancel/original operation and user-edit authorization protection; fresh context never renews authority. Source bindings are declarations, not proof of reading/approval. Commit and inspect with the original update_id.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_context_revision':{'type':'string'},'expected_sources_revision':{'type':'string'},'task_id':{'type':'string','minLength':64,'maxLength':64},'update_id':{'type':'string','minLength':64,'maxLength':64},'draft':{'type':'object','description':'Strict Rust-generated scoped update draft exposed by formal SDK.'}},['target','expected_revision','expected_context_revision','expected_sources_revision','task_id','update_id','draft'])),
    ('prepare_mass_intent','Prepare two new editable ConceptMass candidates from already-read imported unscaled intent images with an exterior/massing outcome and the requested outcome. All numerical geometry is declared design assumption, not survey/code fact. Preserves every existing element/task/choice; no complete brief/classification/2D tracing prerequisite. Requires existing explicit write authority and exact model/context/source revisions; reading fresh context never renews permission. Formal SDK discovery exposes the exact Rust schema (raw IPC get_native_schema); commit/cancel/inspect using existing operation tools and retain the original task/request identity. Source references and interpretation claims are declarations, not an automatic architectural verdict.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_context_revision':{'type':'string'},'expected_sources_revision':{'type':'string'},'task_id':{'type':'string','minLength':64,'maxLength':64},'draft':{'type':'object','description':'Typed mass intent draft; formal SDK exposes exact Rust-generated schema. Geometry coordinates/height in metres; two corresponding concept-mass sets with visual surface choices; existing image page IDs/SHA.'}},['target','expected_revision','expected_context_revision','expected_sources_revision','task_id','draft'])),
    ('prepare_parametric_proposal','Prepare one bounded L-shaped two-wing concept pair or regenerate its unchanged mapped members through the shared parametric service. Persisted rule v1, integer-mm parameters, source bindings and assumptions; rejects changed sources, manual edits or locks. Concept envelope only, not compliance, statutory area or global optimum. Exact Rust-generated schema is exposed by formal SDK discovery. Successful preparation also returns declared_check_preview for affected stored definitions, using proposed geometry; saved reports are unchanged and cited-original assessment remains unknown. Requires existing target/revision/context/source/write authority; commit/cancel/inspect through original operation identity. This inbound tool does not dispatch an external Agent.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_context_revision':{'type':'string'},'expected_sources_revision':{'type':'string'},'task_id':{'type':'string','minLength':64,'maxLength':64},'proposal':{'type':'object','description':'Rust ParametricAction create/update, see get_native_schema.parametric_proposal_schema; parameters in integer millimetres.'}},['target','expected_revision','expected_context_revision','expected_sources_revision','task_id','proposal'])),
    ('query_project_sources','Search existing attached repository and imported drawing metadata by name/ID/format. Metadata is not a content read. No classification or reupload. Keep distinct versions; use read_project_source and current model/task context before interpreting.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_sources_revision':{'type':['string','null']},'query':{'type':'string','maxLength':512},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':20}},['target','expected_revision','offset','limit'])),
    ('read_project_source','Actually read an existing source identified by query_project_sources, bound to current target/model/source-context revisions. Returns fully hash-verified original image content or explicit text extraction (UTF-8/DOCX body). Optional dxf_outline selects one strict closed model-space DXF record by handle, returning source-native vertices and separate original plane elevation, source/record hashes, units declarations and quality; explicit centerline interpretation is required for nonzero constant width. This allows a bounded derived record from a larger stored source without raising the2MiB original/representation limit. No OCR, measured dimensions, retain identity, interpretation or write grant inferred. Unsupported/changed content is explicit. Does not follow external source paths.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'sources_revision':{'type':'string'},'source_id':{'type':'string'},'representation':{'type':'string','enum':['original','text']},'dxf_outline':object_schema({'handle':{'type':'string','pattern':'^[0-9A-Fa-f]{1,16}$'},'allow_constant_width_centerline':{'type':'boolean','default':False}},['handle'])},['target','expected_revision','sources_revision','source_id','representation'])),
    ('validate_model','Validate the whole current project through the shared model service. Global validity/counts cover all diagnostics, even when this page is empty. Follow next_cursor with identical target/revision/limit.',object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':100},'cursor':{'type':['string','null']}},['target','expected_revision','limit'])),
    ('describe_command','Read the native BatchChange v1 contract, units, templates and edit examples for this active project. Read before prepare_change.',TARGET),
    ('save_project','Save the current project in the explicitly authorized output directory. Only a single filename; refuses overwriting unrelated existing files. Check revision.',object_schema({'target':TARGET,'expected_revision':{'type':'integer'},'filename':{'type':'string'}},['target','expected_revision','filename'])),
    ('reopen_project','Reopen the currently bound saved project, only when no unsaved changes exist. Rotates document_session_id; rediscover target afterwards.',object_schema({'target':TARGET,'expected_revision':{'type':'integer'},'filename':{'type':'string'}},['target','expected_revision','filename'])),
    ('prepare_change', 'Validate an atomic version-1 BatchChange using the shared model service. Creates use named templates with id=0; new opening host_wall=0 plus explicit temporary host. Does not change the model. Preview expires after 600s.', object_schema({'target': TARGET, 'expected_revision': {'type': 'integer'}, 'change': {'type': 'object', 'description': 'Native BatchChange {version:1,creates:[{name,template:{element,host}}],edits:[...]}. Full typed validation is performed by the application.'}}, ['target','expected_revision','change'])),
    ('commit_change', 'Commit exactly the immutable prepared preview. Persist request_id and preview_id before calling. On lost response call get_operation with the same request_id; never create a new operation identity to retry.', object_schema({'target': TARGET, 'preview_id': {'type':'string'}, 'request_id': {'type':'string','minLength':1,'maxLength':256}}, ['target','preview_id','request_id'])),
    ('recover_document','Open the original durable operation checkpoint in an idle unbound document. Refuses a loaded file or current edits/history. Preserves the original project identity, rotates session, requires Save As and cannot overwrite the original file. Use when recover_operation reports RECOVERY_DOCUMENT_REQUIRED.',object_schema({'target':TARGET,'expected_revision':{'type':'integer'},'original_target':TARGET,'request_id':{'type':'string'}},['target','expected_revision','original_target','request_id'])),
    ('recover_operation','Explicitly reconcile the original interrupted operation. Requires current target/revision plus saved original_target. Model changes require matching original file baseline and no intervening history; refuses user edits. Never accepts caller-supplied snapshots.',object_schema({'target':TARGET,'expected_revision':{'type':'integer'},'original_target':TARGET,'request_id':{'type':'string'}},['target','expected_revision','original_target','request_id'])),
    ('get_operation', 'Recover the original receipt after response loss, including after Undo. Does not replay any write.', object_schema({'target':TARGET,'request_id':{'type':'string'},'original_target':{**TARGET,'description':'Original saved target before interruption; current target must bind the same project.'}}, ['target','request_id'])),
    ('undo_operation', 'Safely undo this operation only if it is still the top unchanged model transaction. Returns UNDO_CONFLICT after intervening user changes.', object_schema({'target':TARGET,'request_id':{'type':'string'},'original_target':{**TARGET,'description':'Original saved target before interruption; current target must bind the same project.'}}, ['target','request_id'])),
    ('cancel_operation', 'Cancel an uncommitted preview. A committed operation returns already_committed and is not rolled back.', object_schema({'target':TARGET,'preview_id':{'type':'string'}}, ['target','preview_id'])),
]:
    TOOLS.append({'name':name,'description':description,'inputSchema':schema})

TOOLS.extend([
    {'name':'list_plugin_commands', 'description':'Read the same local plugin registrations as the native UI, including disabled declarations. Discovery only: does not enable/install a plugin or dispatch calculation. Paginate with returned catalog_sha256; declarations are not evidence of execution or approval.', 'inputSchema':object_schema({'target':TARGET,'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':4},'catalog_sha256':{'type':['string','null']}},['target','offset','limit'])},
    {'name':'list_plugin_jobs', 'description':'List original durable job request IDs in this exact current project. Read-only, no compute/replay, no renewed task authorization. Lexical ID order is not chronology. Paginate with returned index_sha256; read each original ID with read_plugin_job. Missing provider does not remove records.', 'inputSchema':object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':16},'index_sha256':{'type':['string','null']}},['target','expected_revision','offset','limit'])},
    {'name':'read_plugin_job', 'description':'Read and validate an original project job by request_id, even with missing/disabled provider. Returns phase/current/stale/unknown and a hex byte range of complete JSON intent/input/result/cancellation. Decode contiguous ranges, continue with content_sha256, and verify SHA256/total_bytes before using the complete artifact. Model/context versions are exact; no dispatch, cancel, file write or model effect. Use artifact=process for original exit/timeout/cancel status and bounded untrusted stdout/stderr. Missing diagnostics remain unknown. Unknown is not failure or permission to replay.', 'inputSchema':object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'expected_context_revision':{'type':'string'},'request_id':{'type':'string','pattern':'^[a-f0-9]{64}$'},'offset':{'type':'integer','minimum':0},'limit':{'type':'integer','minimum':1,'maximum':32768},'content_sha256':{'type':['string','null']},'artifact':{'type':'string','enum':['record','process'],'description':'record (default) is complete job input/result; process is the original bounded executable diagnostics receipt. Both are read-only, paginated and identity-bound.'}},['target','expected_revision','expected_context_revision','request_id','offset','limit'])},
    {'name':'invoke_workbench_command', 'description':'Invoke a supported native workbench UI command through the shared dispatcher. Requires enabled write permission, exact target/revision, command parameters from list_workbench_commands and a unique request_id saved before sending. Active user gestures and modal dialogs block execution. Object settings accept may update the selected object via the shared host transaction; other geometry and Save/global Undo/Redo use their existing transaction adapters. On response loss query get_workbench_operation with the original identity; do not replay unknown outcomes. Receipts last for this application process.', 'inputSchema':object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'request_id':{'type':'string','minLength':1,'maxLength':256},'command_id':{'type':'string'},'parameters':{'type':'object','properties':{},'additionalProperties':False}},['target','expected_revision','request_id','command_id','parameters'])},
    {'name':'get_workbench_operation', 'description':'Read the original process-local workbench invocation result by original target/request_id. No re-execution. OPERATION_UNKNOWN after missing receipt or restart is not permission to replay.', 'inputSchema':object_schema({'target':TARGET,'request_id':{'type':'string','minLength':1,'maxLength':256}},['target','request_id'])},
])

ENVIRONMENT_TOOLS = {'inspect_work_environment','propose_work_environment','get_environment_proposal','cancel_environment_proposal'}
TOOLS.extend([
    {'name':'inspect_work_environment','description':'Read the actual shared personal environment configuration and immutable snapshot. No model/configuration write. Registered command IDs are discovered with list_workbench_commands. Configuration is user-local, not part of the BIM model.', 'inputSchema':object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0}},['target','expected_revision'])},
    {'name':'propose_work_environment','description':'Persist one bounded original configuration proposal, never apply it or execute code. Requires current default write-task permission, exact project/config snapshot and an original request_id saved before sending. Native user review/Save is required to apply. Canonical proposal <=32 KiB and existing64 KiB transport-frame cap both apply. On response loss query get_environment_proposal with the SAME ID; unknown is not failure or permission to replay. No automatic baseline renewal after user edits.', 'inputSchema':object_schema({'target':TARGET,'expected_revision':{'type':'integer','minimum':0},'proposal':{'type':'object','additionalProperties':False,'required':['schema_version','request_id','project_id','expected_snapshot','configuration'],'properties':{'schema_version':{'const':1},'request_id':{'type':'string','minLength':1,'maxLength':128,'pattern':'^[A-Za-z0-9._-]+$'},'project_id':{'type':'string','pattern':'^[a-f0-9]{64}$'},'expected_snapshot':{'type':'string','pattern':'^[a-f0-9]{64}$'},'configuration':{'type':'object'}}}},['target','expected_revision','proposal'])},
    {'name':'get_environment_proposal','description':'Read the original durable configuration proposal, exact intended/applied configurations, diff and observed outcome. Reading never applies or restarts a write; unknown remains unknown. Use the current target of the same project after restart, retaining original request_id.', 'inputSchema':object_schema({'target':TARGET,'request_id':{'type':'string','minLength':1,'maxLength':128}},['target','request_id'])},
    {'name':'cancel_environment_proposal','description':'Cancel only an original pending configuration proposal. Does not undo an applied configuration, modify the model or restore task authority. Already applying/unknown outcomes are returned for inspection, never replayed.', 'inputSchema':object_schema({'target':TARGET,'request_id':{'type':'string','minLength':1,'maxLength':128}},['target','request_id'])},
])

query_tool = next(t for t in TOOLS if t['name'] == 'query_model')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Drafting primitive')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Railing')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Morph')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Lamp')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Curtain Wall')
for batch2_kind in ['Void Opening', 'Wall End', 'Corner-Window', 'Skylight', 'Mesh', 'Shell']:
    query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, batch2_kind)
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Spline')
query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, 'Grid Element')
for annotation_kind in ['Dimension', 'Level Dimension', 'Radial Dimension', 'Angle Dimension', 'Label']:
    query_tool['inputSchema']['properties']['kind']['enum'].insert(-1, annotation_kind)
space_tool = next(t for t in TOOLS if t['name'] == 'analyze_spaces')
query_tool['inputSchema']['properties']['design_scope'] = space_tool['inputSchema']['properties']['options']['properties']['design_scope']
query_tool['inputSchema']['properties']['fields']['items']['enum'].append('design_option')
query_tool['inputSchema']['properties']['fields']['items']['enum'].append('worksheet')
query_tool['inputSchema']['properties']['fields']['items']['enum'].append('annotation')
query_tool['inputSchema']['properties']['fields']['items']['enum'].append('spline')
query_tool['inputSchema']['properties']['fields']['items']['enum'].append('grid_element')
query_tool['description'] += ' Explicit design_scope all/main/option filters membership using the plan predicate; omitted is All, with mixed-alternative warning. Scope binds pagination cursors. Scoped geometry with alternative wall joins is unsupported.'

PUBLICATION_SCHEMAS = {'prepare_publication_change':'publication','query_publication':'query_publication','publish_pdf':'publish_pdf','get_publication_result':'get_publication_result'}
CAMERA_SCHEMAS = {'prepare_camera_change':'prepare_camera_change','query_cameras':'query_cameras','query_viewport_camera':'query_viewport_camera'}
VIEWPOINT_EXT_SCHEMAS = {'prepare_viewpoint_change':'prepare_viewpoint_change','query_viewpoints':'query_viewpoints'}
DRAWING_SCHEMAS = {'prepare_drawing_change':'prepare_drawing_change','query_drawings':'query_drawings'}
FIGURE_SCHEMAS = {'prepare_figure_change':'prepare_figure_change','query_figures':'query_figures'}
VIEW_SNAPSHOT_SCHEMAS = {'render_view_snapshot':'render_view_snapshot'}
MODEL_AUDIT_SCHEMAS = {'audit_model_geometry':'audit_model_geometry'}
HIGHLIGHT_SCHEMAS = {'highlight_elements':'highlight_elements'}
EXPORT_IFC_SCHEMAS = {'export_ifc':'export_ifc'}
TOOLS.append({'name':'export_ifc','description':'Pure read-only native IFC4 (STEP-21) export. Writes one immutable .ifc file to an absolute output_path (existing directory plus optional plain file_name, or an absolute .ifc file), rejects relative paths, parent-directory traversal and symlinked destinations, and returns the structured IfcExportReceipt plus a validate_ifc4_text summary. GSM stair/spiral objects map to IFCSTAIR and script DEFINE MATERIAL surfaces export as real IFCCOLOURRGB/IFCSURFACESTYLERENDERING/IFCSURFACESTYLE. Never changes revision, dirty state, selection, undo stack or project fields; no write authorization or receipt required.','inputSchema':object_schema({},[])})
TOOLS.append({'name':'prepare_native_change','description':'Prepare a typed native batch through the shared application service; commit or cancel the returned preview. Discover exact parameters with describe_command. No model write during preparation.', 'inputSchema':object_schema({},[])})
for name in PUBLICATION_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Project-bound saved views, A3 layouts, PDF publisher sets and original publication result. Layouts capture a saved view, an engineering viewpoint source (Section, Elevation, Interior Elevation with marker_id, Detail, 3D Document; pass view_id=0 with source), or a model schedule source (kind=schedule with schedule_name and optional 1-based page_index; rendered 1:1 as a vector table with explicit pagination and stale detection). publish_pdf accepts optional auto_grid_dimensions=true (two-tier adjacent/overall dimensions outside an orthogonal plan) and title_block={drawing_number,date,revision?,project_name?} (standard A3 bottom-right Chinese title block); omitting both keeps the historic byte-identical PDF. prepare_publication_change uses the shared prepare/commit/cancel/undo service; referenced viewpoints or schedules cannot be deleted while a layout uses them. publish_pdf requires output authorization and an immutable request ID; unknown outcome is queried with get_publication_result, never replayed.', 'inputSchema':object_schema({},[])})
for name in CAMERA_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Persistent named Camera viewpoints (eye_m/target_m/up, perspective/orthographic projection, near_m/far_m). prepare_camera_change uses the shared prepare/commit/cancel/undo service; query_cameras returns authoritative parameters and derived projection matrices at an optional aspect without moving saved eye_m.', 'inputSchema':object_schema({},[])})
for name in VIEWPOINT_EXT_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Persistent Section, Elevation, Interior Elevation (group + child markers), Detail (Independent/DerivedPlan) and 3D Document viewpoints. prepare_viewpoint_change uses the shared prepare/commit/cancel/undo service; query_viewpoints derives real 2D cut/elevation/3D orthographic projections with exact hidden-line removal (hidden_line_removal=true when within the triangle budget; over-budget keeps all edges with an explicit warning).', 'inputSchema':object_schema({},[])})
for name in DRAWING_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Document-tool Placed Drawing instances referencing SavedView, Viewpoint or RasterPage placed onto a ModelStory, Worksheet or Layout, with live source_hash staleness detection and explicit refresh.', 'inputSchema':object_schema({},[])})
for name in FIGURE_SCHEMAS:
    TOOLS.append({'name':name,'description': '2D placed raster Figure management over authoritative DrawingDocument SourcePage/DrawingPlacement and content-addressed drawing-assets. Never accepts arbitrary filesystem paths. prepare_figure_change uses the shared prepare/commit/cancel/undo service; query_figures returns metadata and corners without cache paths.', 'inputSchema':object_schema({},[])})
for name in VIEW_SNAPSHOT_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Pure read-only PNG snapshots (plan / axon_3d / elevation / section / perspective_3d / cutaway_axon / arch_review / 2x2 sheet) rendered through the shared publication capture and HLR projection pipeline plus a software perspective camera. Optional render_style defaults to line; shaded adds Z-buffered sun-lit Project.surfaces RGB/transparency fills plus Evaluation.custom_materials DEFINE MATERIAL colours for GSM objects, fine line overlay and a directional sun hard-shadow map for axon_3d/elevation/perspective_3d (plan/section explicitly return INVALID_VIEW_SNAPSHOT). perspective_3d {eye_m,target_m,fov_deg} is a true perspective camera (line is wireframe without perspective HLR). cutaway_axon clips a solid-capped horizontal band of one story (cut_offset_m default 1.2, floor_offset_m default -0.25) and renders it shaded or as an orthographic line net. arch_review is a one-shot labelled 2x2 architectural sheet: shaded SW perspective, shaded story cutaway, line story plan with Zone tints kept, and shaded south elevation. sheet takes four cells with per-cell view/style/label and composes a labelled 2x2 sheet. Optional show_zones defaults to false so 3D/cutaway/elevation/section solid Zone volumes never occlude interiors or cast shadows; Plan views always keep Zone labels and tints. Optional crop [x0,y0,x1,y1] is a normalised pixel-space local zoom applied after rendering. Structural GridElements print dash-dot axes with circle labels in plan and vertical axes in elevation/section; native straight and U/L turn Ramp are supported. No write authorization, receipt, model edit, revision change, recovery write or window focus. After modeling, inspect both 3D and plan via render_view_snapshot; never use osascript or screencapture.', 'inputSchema':object_schema({},[])})
for name in MODEL_AUDIT_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Pure read-only deterministic BIM geometry audit. profile=standard (default) evaluates all 12 rules and profile=core keeps the legacy six. Returns sorted findings with exact element ids, names, story, location, measured value, threshold and a human fix_hint for: OVERLAPPING_ELEMENTS, CIRCULATION_WALL_CLASH, COLUMN_BLOCKS_OPENING, BELOW_STORY_BASE, FLOATING_ELEMENT, FRAGMENT_WALL, BEAM_PROTRUDES_WALL, COLUMN_EMBEDDED_IN_WALL, RAMP_LANDING_STEP, WALL_ENDPOINT_GAP, CURTAIN_BEAM_Z_CLASH and ROOF_EDGE_UNPROTECTED. Optional story filter and max_findings (1..=200, default 100). Set highlight_findings=true to asynchronously select the unique element_ids of returned findings through the existing read-only selection mechanism. No write authorization, receipt, model edit, revision change or window focus. Run after modeling and clear all error findings before visual review.', 'inputSchema':object_schema({},[])})
for name in HIGHLIGHT_SCHEMAS:
    TOOLS.append({'name':name,'description': 'Read-only selection helper (Tapir highlight_failures style): pass 1..=256 unique existing element ids such as the flattened element_ids of audit_model_geometry findings and the host calls the same Editor::set_selection used by the desktop pointer/marquee selection. No write authorization, receipt, model edit, revision/dirty/undo change. audit_model_geometry accepts highlight_findings=true to apply the returned finding ids automatically on the next host poll.', 'inputSchema':object_schema({},[])})

TOOLS.append({
    'name': 'get_design_brief',
    'description': 'Pure read-only bounded <=4KB Design Brief for LLM cold-start orientation: stories, grids, zones, governance locks/scopes/semantic_keys, active branch state, and open findings.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'audit_profile': {'type': 'string', 'enum': ['core', 'standard']},
        'max_bytes': {'type': 'integer', 'minimum': 512, 'maximum': 16384},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'set_element_governance',
    'description': 'Attach, update, or clear semantic_key or scope on one element addressed by element_id or by_semantic_key. Enforces MutationPolicy::agent_default() and returns fix_hint on locked elements or conflicts.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'element_id': {'type': 'integer', 'minimum': 1},
        'by_semantic_key': {'type': 'string'},
        'semantic_key': {'type': ['string', 'null']},
        'scope': {'type': ['string', 'null']},
        'manual_lock': {'type': ['boolean', 'null']},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'manage_branches',
    'description': 'Fork, switch, list, diff, commit or discard parallel design branches in ApplicationHost. Fork defaults to the active branch (pass from_branch="base" to fork from Main) and returns source_branch. Non-base branches forbid save_project; commit conflicts return fix_hint.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'action': {'type': 'string', 'enum': ['fork', 'switch', 'list', 'diff', 'commit', 'discard']},
        'name': {'type': 'string'},
        'from_branch': {'type': 'string'},
        'to_base': {'type': 'boolean'},
    }, ['target', 'expected_revision', 'action']),
})
TOOLS.append({
    'name': 'oa_inspect_design_context',
    'description': 'Read-only architect context summary (site, program, skeleton, zones, locks, kpis, audit_digest, branches). Concise default <=4KB. Example: {"target":t,"expected_revision":r,"scope":["zones","locks","kpis"],"story_filter":0,"response_format":"concise"}',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'scope': {'type': 'array', 'items': {'type': 'string', 'enum': ['site', 'program', 'skeleton', 'zones', 'locks', 'kpis', 'audit_digest', 'branches']}},
        'story_filter': {'type': 'integer', 'minimum': 0},
        'zone_key': {'type': 'string'},
        'response_format': {'type': 'string', 'enum': ['concise', 'detailed']},
        'max_bytes': {'type': 'integer', 'minimum': 512, 'maximum': 32768},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'oa_define_program_graph',
    'description': 'Validate and persist ProgramGraph (spaces, relations, zoning_limits) in one undoable transaction. Requires idempotency_key when dry_run=false. Example: {"target":t,"expected_revision":r,"dry_run":true,"spaces":[{"key":"lobby","label":"Lobby","story":0,"category":"public","area_target_m2":60}],"relations":[]}',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'spaces': {'type': 'array'},
        'relations': {'type': 'array'},
        'zoning_limits': {'type': 'object'},
        'structural_intent': {'type': 'object'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'spaces']),
})
TOOLS.append({
    'name': 'oa_manage_design_locks',
    'description': 'List or declare element/region DesignLocks. AI cannot unlock human locks (returns lock_id + avoidance_boundary). Example: {"target":t,"expected_revision":r,"action":"list"}',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'action': {'type': 'string', 'enum': ['list', 'lock', 'unlock']},
        'lock_id': {'type': 'string'},
        'kind': {'type': 'string', 'enum': ['hard_lock', 'geometry_lock', 'program_lock']},
        'owner': {'type': 'string', 'enum': ['human', 'agent']},
        'lock_target': {'type': 'object'},
        'reason': {'type': 'string'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'action']),
})
TOOLS.append({
    'name': 'oa_lowlevel_catalog_exec',
    'description': 'Folded low-level escape hatch: search_and_describe commands or execute_batch declaratively with $ref:"step_0.id" chaining (atomic, single undo, dry_run, idempotency_key). Example: {"target":t,"expected_revision":r,"action":"search_and_describe","query":"wall","limit":3}',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'action': {'type': 'string', 'enum': ['search_and_describe', 'execute_batch']},
        'query': {'type': 'string'},
        'limit': {'type': 'integer', 'minimum': 1, 'maximum': 20},
        'steps': {'type': 'array'},
        'allowed_scopes': {'type': 'array', 'items': {'type': 'string'}},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'action']),
})
TOOLS.append({
    'name': 'oa_audit_architecture',
    'description': 'Read-only 7-dim architectural audit (geometry, program, topology, circulation, daylight_proportion, rule_pack, structure) returning overall_score, status, KPIs and Steering Errors.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'story': {'type': 'integer', 'minimum': 0},
        'dimensions': {'type': 'array', 'items': {'type': 'string', 'enum': ['geometry', 'program', 'topology', 'circulation', 'daylight_proportion', 'rule_pack', 'structure']}},
        'rule_pack': {'type': 'object'},
        'max_issues': {'type': 'integer', 'minimum': 1, 'maximum': 200},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'oa_capture_annotated_view',
    'description': 'Read-only semantic review PNG with high-contrast overlays (room_labels_and_area, grid_bubbles, audit_error_markers, human_locks, north_arrow_scale, flow_arrows, site_envelope, daylight_depth, structural_skeleton) and optional crop_to_entities.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'view_type': {'type': 'string', 'enum': ['plan', 'section', 'elevation', 'axonometric_cut']},
        'story': {'type': 'integer', 'minimum': 0},
        'elevation_side': {'type': 'string', 'enum': ['south', 'north', 'east', 'west']},
        'crop_to_entities': {'type': 'array', 'items': {'type': 'string'}},
        'overlays': {'type': 'array', 'items': {'type': 'string', 'enum': ['room_labels_and_area', 'grid_bubbles', 'audit_error_markers', 'human_locks', 'north_arrow_scale', 'flow_arrows', 'site_envelope', 'daylight_depth', 'structural_skeleton']}},
        'resolution': {'type': 'string'},
        'output_path': {'type': 'string'},
        'include_base64': {'type': 'boolean'},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'oa_define_site_envelope',
    'description': 'Validate and persist declarative SiteConstraints (plot_polygon, setbacks, zoning_limits, source credibility) in one undoable transaction. Declared inputs are not legal approval. Returns a unified proposal_apply receipt with undo_ref.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'plot_polygon': {'type': 'array'},
        'north_angle_deg': {'type': ['number', 'null']},
        'setbacks': {'type': 'array'},
        'zoning_limits': {'type': 'object'},
        'source': {'type': 'object'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'plot_polygon', 'zoning_limits', 'source']),
})
TOOLS.append({
    'name': 'oa_explore_branches',
    'description': 'Branch exploration (fork/switch/list/compare_kpis/promote/discard). compare_kpis is read-only; promote enforces human locks, dry_run, idempotency_key and single-step undo.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'action': {'type': 'string', 'enum': ['fork', 'switch', 'list', 'compare_kpis', 'promote', 'discard']},
        'name': {'type': 'string'},
        'from_branch': {'type': 'string'},
        'to_base': {'type': 'boolean'},
        'branches': {'type': 'array', 'items': {'type': 'string'}},
        'baseline': {'type': 'string'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'action']),
})
TOOLS.append({
    'name': 'oa_compile_zones_to_bim',
    'description': 'Compile orthogonal Zones into walls, WWR windows, flow/adjacent doors and optional slabs. Preserves manual_override/manual_lock, enforces human locks, dry_run, idempotency_key and single undo. Returns a unified proposal_apply receipt (affected/property_diff/replay_fingerprint/undo_ref/apply_id).',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'story': {'type': 'integer', 'minimum': 0},
        'zone_keys': {'type': 'array', 'items': {'type': 'string'}},
        'facade_wwr_by_orientation': {'type': 'object'},
        'generate_slabs': {'type': 'boolean'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'oa_propose_zone_layout',
    'description': 'Deterministic read-only rule engine: propose 2-3 orthogonal Zone layouts from ProgramGraph adjacency, orientation preferences and area tolerance. No LLM, no model write.',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'story': {'type': 'integer', 'minimum': 0},
        'origin': {'type': 'array', 'items': {'type': 'number'}, 'minItems': 2, 'maxItems': 2},
        'max_candidates': {'type': 'integer', 'minimum': 2, 'maximum': 3},
    }, ['target', 'expected_revision']),
})
TOOLS.append({
    'name': 'oa_apply_semantic_edit',
    'description': 'Batch edit parameters of elements selected by semantic key/kind/scope/source anchor. Atomic undo, dry_run, idempotency_key; hard-rejects locks with lock_id. Returns a unified proposal_apply receipt (affected/property_diff/replay_fingerprint/undo_ref/apply_id=idempotency_key).',
    'inputSchema': object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'selector': {'type': 'object'},
        'patch': {'type': 'object'},
        'dry_run': {'type': 'boolean'},
        'idempotency_key': {'type': 'string'},
    }, ['target', 'expected_revision', 'selector', 'patch']),
})
TOOLS.append({
    'name': 'run_modeling_script',
    'description': 'Run one bounded OpenArchi SDK v0.5.0 modeling script and commit it atomically. '
                   'Accepts script_path or inline script_code (exactly one). The bridge mounts the '
                   'bundled tools/python-sdk, builds the proposal in a trusted local Python process, '
                   'then prepares and commits it on this session (headless or socket). Prefer the '
                   'semantic assemblies wall.chain, facade.ribbon_window, slab.parapet, column.grid, '
                   'ramp.u_turn and zone.room with semantic_key/scope/allowed_scopes. Returns standard '
                   'JSON with run_id, committed counts, revision and fix_hint on error; no terminal or PYTHONPATH needed.',
    'inputSchema': object_schema({
        'script_path': {'type': 'string', 'description': 'Existing script file (<= 16384 bytes). Relative paths resolve against the repository root, then the working directory.'},
        'script_code': {'type': 'string', 'maxLength': MAX_INLINE_SCRIPT_BYTES, 'description': 'Inline build(ctx, proposal) source instead of a file.'},
        'parameters': {'type': 'object', 'description': 'ctx.parameters object; numeric values are declared design assumptions.'},
    }, []),
})


def publication_tools(tools, schema, path):
    groups = [
        (PUBLICATION_SCHEMAS, schema.get('publication_version') == 1),
        (CAMERA_SCHEMAS, schema.get('camera_version') == 1),
        (VIEWPOINT_EXT_SCHEMAS, schema.get('viewpoint_ext_version') == 1),
        (DRAWING_SCHEMAS, schema.get('drawing_version') == 1),
        (FIGURE_SCHEMAS, schema.get('figure_version') == 1),
        (VIEW_SNAPSHOT_SCHEMAS, 'render_view_snapshot' in schema.get('commands', [])),
        (MODEL_AUDIT_SCHEMAS, 'audit_model_geometry' in schema.get('commands', [])),
        (HIGHLIGHT_SCHEMAS, 'highlight_elements' in schema.get('commands', [])),
        (EXPORT_IFC_SCHEMAS, 'export_ifc' in schema.get('commands', [])),
    ]
    disabled = set()
    active = {}
    for mapping, enabled in groups:
        if enabled:
            active.update(mapping)
        else:
            disabled.update(mapping)
    target = call_host(path, 'get_target', {}).get('result', {}).get('target') if active else None
    if not target:
        disabled.update(active)
        active.clear()
    result = []
    for tool in tools:
        if tool['name'] in disabled:
            continue
        if tool['name'] in active:
            description = call_host(path, 'describe_command', {**target,'command':active[tool['name']]}).get('result',{})
            if 'input_schema' not in description:
                continue
            tool['inputSchema'] = description['input_schema']
        result.append(tool)
    return result

for tool in TOOLS:
    tool['annotations'] = {'readOnlyHint': tool['name'] not in {'run_modeling_script','commit_change','undo_operation','cancel_operation','save_project','reopen_project','recover_operation','recover_document','invoke_workbench_command','propose_work_environment','cancel_environment_proposal','inspect_surface_catalog','publish_pdf','set_element_governance','manage_branches','oa_define_program_graph','oa_manage_design_locks','oa_lowlevel_catalog_exec','oa_define_site_envelope','oa_explore_branches','oa_compile_zones_to_bim','oa_apply_semantic_edit'}, 'destructiveHint': tool['name'] in {'commit_change','undo_operation'}, 'openWorldHint': False}


_SCRIPT_MODULE = None
_HEADLESS_HOST = None


def script_module():
    """One shared implementation of the headless client and script pipeline."""
    global _SCRIPT_MODULE
    if _SCRIPT_MODULE is None:
        spec = importlib.util.spec_from_file_location(
            'openarchi_script', Path(__file__).with_name('openarchi-script.py'))
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _SCRIPT_MODULE = module
    return _SCRIPT_MODULE


def headless_host(cli=None, project=None, config_dir=None):
    """Lazy zero-argument headless session: exact same host as the desktop kernel."""
    global _HEADLESS_HOST
    if _HEADLESS_HOST is None:
        _HEADLESS_HOST = script_module().HeadlessClient(
            cli=cli, project=project, config_dir=config_dir)
    return _HEADLESS_HOST


def close_headless_host():
    global _HEADLESS_HOST
    if _HEADLESS_HOST is not None:
        _HEADLESS_HOST.close()
        _HEADLESS_HOST = None


def call_host(path, name, arguments):
    # A headless bridge object exposes call(method, params); a plain string is a
    # desktop Unix socket path. Both transports share this single dispatch point.
    if not isinstance(path, (str, bytes)) and hasattr(path, 'call'):
        return path.call(name, arguments)
    if name in {'get_target','list_instances','get_native_schema'} and arguments != {}:
        return {'error': {'code': 'INVALID_REQUEST'}}
    frame = {'method': name}
    if name not in {'get_target','list_instances','get_native_schema'}:
        frame['params'] = arguments
    data = (json.dumps(frame, separators=(',', ':')) + '\n').encode()
    if len(data) > 65536:
        return {'error': {'code': 'INVALID_FRAME'}}
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            # Match the host's bounded worker deadline. A valid independent
            # evaluation may outlive the short deadline for ordinary queries.
            connection.settimeout({
                'publish_pdf': 120,
                'inspect_surface_catalog': 600,
                'inspect_gsm_library': 120,
                'evaluate_gsm_object': 30,
                'render_view_snapshot': 120,
                'oa_capture_annotated_view': 120,
                'audit_model_geometry': 120,
                'oa_audit_architecture': 120,
                'export_ifc': 120,
                'commit_change': 45,
                'prepare_script': 45,
                'prepare_change': 45,
                'prepare_native_change': 45,
                'prepare_discovered_change': 45,
                'oa_define_program_graph': 45,
                'oa_manage_design_locks': 45,
                'oa_lowlevel_catalog_exec': 45,
                'oa_define_site_envelope': 45,
                'oa_explore_branches': 120,
                'oa_compile_zones_to_bim': 45,
                'oa_propose_zone_layout': 45,
                'oa_apply_semantic_edit': 45,
                'save_project': 45,
                'reopen_project': 45,
                'undo_operation': 45,
                'recover_operation': 45,
                'recover_document': 45,
            }.get(name, 10))
            connection.connect(path)
            connection.sendall(data)
            with connection.makefile('rb') as reader:
                line = reader.readline(4 * 1024 * 1024 + 1)
            if len(line) > 4 * 1024 * 1024 or not line.endswith(b'\n'):
                if name in {'publish_pdf','propose_work_environment','cancel_environment_proposal'}:
                    raise ValueError('Invalid response after dispatch')
                return {'error': {'code': 'INVALID_HOST_RESPONSE'}}
            response = json.loads(line)
            if name in {'publish_pdf','propose_work_environment','cancel_environment_proposal'} and (
                    not isinstance(response, dict) or ('result' in response) == ('error' in response)):
                raise ValueError('Invalid response after dispatch')
            return response
    except (FileNotFoundError, ConnectionRefusedError):
        return {'error': {'code': 'NO_INSTANCE'}}
    except (OSError, ValueError):
        if name == 'publish_pdf':
            return {'error': {'code':'PUBLICATION_OUTCOME_UNKNOWN','retry_safe':False,'target':arguments.get('target'),'request_id':arguments.get('request_id'),'output_dir':arguments.get('output_dir'),'read_tool':'get_publication_result','message':'Inspect the original request on the original service. Do not replay or change its identity.'}}
        if name in {'propose_work_environment','cancel_environment_proposal'}:
            original = arguments.get('proposal', {}) if name == 'propose_work_environment' else arguments
            return {'error': {'code': 'ENVIRONMENT_OUTCOME_UNKNOWN', 'retry_safe': False,
                'request_id': original.get('request_id'), 'target': arguments.get('target'),
                'read_tool': 'get_environment_proposal',
                'message': 'The response was lost or invalid. Query the original proposal on the same service; do not replay or change its identity.'}}
        return {'error': {'code': 'HOST_UNAVAILABLE'}}


def read_source_content(path, arguments, host_call=None):
    """Assemble bounded readonly ranges. Never expose partial bytes as an image/read success."""
    import hashlib
    import base64
    caller = host_call or call_host
    payload = bytearray()
    first = None
    while True:
        response = caller(path, 'read_project_source', {**arguments, 'offset':len(payload), 'limit':32768})
        if 'error' in response:
            return response, []
        part = response.get('result', {})
        try:
            if first is None:
                first = {k:v for k,v in part.items() if k not in {'data','offset','returned_bytes','next_offset'}}
                if not 0 <= first['total_bytes'] <= 2*1024*1024:
                    raise ValueError('Source representation limit')
            elif first != {k:v for k,v in part.items() if k not in {'data','offset','returned_bytes','next_offset'}}:
                raise ValueError('Source context/content changed during read')
            data = bytes.fromhex(part['data'])
            if part['encoding'] != 'hex' or part['offset'] != len(payload) or len(data) != part['returned_bytes'] or len(data)>32768:
                raise ValueError('Invalid source byte range')
            payload.extend(data)
            if len(payload)>first['total_bytes']:
                raise ValueError('Source byte range overflow')
            if part['next_offset'] is None:
                if len(payload)!=first['total_bytes'] or hashlib.sha256(payload).hexdigest()!=first['content_sha256']:
                    raise ValueError('Incomplete or changed source content')
                break
            if not data or part['next_offset']!=len(payload):
                raise ValueError('Noncontiguous source read')
        except (KeyError,ValueError,TypeError) as error:
            return {'error':{'code':'INVALID_SOURCE_CONTENT','message':str(error)}}, []
    receipt = {**first, 'assembled_bytes':len(payload),'complete_byte_read':True,'agent_understanding':'not_evaluated'}
    if first['mime_type'] in {'image/png','image/jpeg'}:
        content = [{'type':'image','mimeType':first['mime_type'],'data':base64.b64encode(payload).decode('ascii')}]
    elif first['mime_type'] in {'text/plain','application/json'}:
        try:
            content = [{'type':'text','text':payload.decode('utf-8')}]
        except UnicodeDecodeError:
            return {'error':{'code':'INVALID_SOURCE_CONTENT','message':'Invalid UTF-8 representation'}}, []
    else:
        content = [{'type':'text','text':'Verified original binary source; visual/text interpretation unsupported. Request an explicitly supported text representation when available.'}]
        receipt['original_base64'] = base64.b64encode(payload).decode('ascii')
    return {'result':receipt}, content


def compact_native_input_schema():
    """Lightweight discovery envelope: detailed geometry/edit schemas are on demand."""
    return object_schema({
        'target': TARGET,
        'expected_revision': {'type': 'integer', 'minimum': 0},
        'expected_context_revision': {'type': ['string', 'null']},
        'change': {'type': 'object', 'description': 'Native BatchChange v1. For each creates[].geometry.kind or edits[].operation call describe_command(command=<name>) with the target fields to obtain the complete validation schema. NEVER guess variant fields from this compact envelope.'},
    }, ['target', 'expected_revision', 'change'])


def dispatch(request, path, presentation='compact', tool_profile=None):
    method = request.get('method')
    params = request.get('params', {})
    if method == 'initialize':
        return {'protocolVersion': PROTOCOL, 'capabilities': {'tools': {}},
                'serverInfo': {'name': 'openarchi-local', 'version': '0.1.0'},
                'instructions': INSTRUCTIONS}
    if method == 'ping':
        return {}
    if method == 'tools/list':
        profile = resolve_tool_profile(tool_profile)
        if profile == 'oadp':
            by_name = {t['name']: t for t in TOOLS}
            return {'tools': [dict(by_name[n]) for n in OADP_PROFILE_TOOLS]}
        tools = [dict(t) for t in TOOLS]
        schema = call_host(path,'get_native_schema',{}).get('result',{})
        commands = schema.get('commands', [])
        tools = [t for t in tools if t['name'] not in OADP_PRIMITIVE_TOOLS or t['name'] in commands]
        if presentation == 'full' and schema.get('schema_mode') == 'catalog':
            full = call_host(path, 'get_native_schema_full', {})
            if isinstance(full, dict) and isinstance(full.get('result'), dict):
                schema = full['result']
        if schema.get('schema'):
            tool = next(t for t in tools if t['name']=='prepare_native_change')
            if presentation == 'full':
                native = dict(schema['schema'])
                definitions = native.pop('$defs', {})
                native.pop('$schema', None)
                parameters = object_schema({'target':TARGET, 'expected_revision':{'type':'integer','minimum':0},
                    'expected_context_revision':{'type':['string','null']}, 'change':native},
                    ['target','expected_revision','change'])
                parameters['$defs'] = definitions
                tool['inputSchema'] = parameters
                if schema.get('prepare_output_schema'):
                    tool['outputSchema'] = schema['prepare_output_schema']
            else:
                tool['inputSchema'] = compact_native_input_schema()
                tool['description'] = (tool.get('description','') +
                    ' COMPACT DISCOVERY: this envelope is not the full validation schema. Call describe_command '
                    'with instance_id/project_id/document_session_id and command=<geometry kind or edit operation> '
                    '(for example wall, curtain_wall, opening, upsert_surface), then use the returned input_schema.')
        else:
            tools = [t for t in tools if t['name'] != 'prepare_native_change']
        tools = publication_tools(tools, schema, path)
        if schema.get('workbench_invoke_schema'):
            next(t for t in tools if t['name']=='invoke_workbench_command')['inputSchema']=schema['workbench_invoke_schema']
        if schema.get('worksheet_navigation_schema'):
            workbench = next(t for t in tools if t['name']=='invoke_workbench_command')
            workbench['inputSchema'].setdefault('allOf', []).append({
                'if': {'properties': {'command_id': {'const': 'view.worksheet'}}, 'required': ['command_id']},
                'then': {'properties': {'parameters': schema['worksheet_navigation_schema']}}})
        if schema.get('object_tool_version') != 1:
            tools = [t for t in tools if t['name'] != 'get_object_tool']
        if schema.get('gsm_evaluation_version') != 1:
            tools = [t for t in tools if t['name'] != 'evaluate_gsm_object']
        else:
            next(t for t in tools if t['name']=='evaluate_gsm_object')['inputSchema']=schema['gsm_evaluation_schema']
        if schema.get('gsm_library_version') != 1:
            tools = [t for t in tools if t['name'] not in {'detect_gsm_libraries','inspect_gsm_library','query_gsm_library'}]
        else:
            next(t for t in tools if t['name']=='inspect_gsm_library')['inputSchema']=schema['gsm_inspect_schema']
            next(t for t in tools if t['name']=='query_gsm_library')['inputSchema']=schema['gsm_query_schema']
        if 'surface_catalog_schema' in schema:
            next(t for t in tools if t['name']=='inspect_surface_catalog')['inputSchema']=schema['surface_catalog_schema']
        else:
            tools=[t for t in tools if t['name']!='inspect_surface_catalog']
        if 'list_installed_gsm_libraries' not in schema.get('commands',[]):
            tools=[t for t in tools if t['name']!='list_installed_gsm_libraries']
        if schema.get('script_version') != 1:
            tools = [t for t in tools if t['name'] not in {'prepare_script','inspect_script'}]
        else:
            for t in tools:
                if t['name'] in {'prepare_script','inspect_script'}:
                    t['inputSchema'] = schema['script_prepare_schema' if t['name']=='prepare_script' else 'script_inspect_schema']
        if schema.get('environment_proposal_version') != 1:
            tools = [t for t in tools if t['name'] not in ENVIRONMENT_TOOLS]
        elif 'environment_proposal_schema' in schema:
            native = dict(schema['environment_proposal_schema']);native.pop('$schema',None)
            next(t for t in tools if t['name']=='propose_work_environment')['inputSchema']=native
        return {'tools': tools}
    if method == 'tools/call':
        name = params.get('name')
        if name not in {tool['name'] for tool in TOOLS}:
            raise ValueError('Unknown tool')
        arguments = params.get('arguments', {})
        if not isinstance(arguments, dict):
            raise ValueError('Invalid arguments')
        if name == 'run_modeling_script':
            return run_modeling_script(path, arguments)
        if name == 'read_project_source':
            response, content = read_source_content(path, arguments)
        else:
            response, content = call_host(path, name, arguments), []
        value = response.get('result', response)
        return {'content': content or [{'type': 'text', 'text': json.dumps(value, ensure_ascii=False)}], 'structuredContent': value, 'isError': 'error' in response}
    raise ValueError('Unknown method')


def resolve_script_path(script_path):
    candidate = Path(script_path).expanduser()
    if not candidate.is_absolute():
        root = script_module().repo_root() / candidate
        candidate = root if root.exists() else Path.cwd() / candidate
    candidate = candidate.resolve()
    if not candidate.is_file():
        raise ValueError('script_path does not exist: %s' % candidate)
    return candidate


def run_modeling_script(host, arguments):
    """Execute one SDK script through the shared session and commit it.

    Argument failures are tool-level errors, never JSON-RPC transport errors, so
    an agent always receives a structured SCRIPT_FAILED value it can react to.
    """
    try:
        script_path = arguments.get('script_path')
        script_code = arguments.get('script_code')
        if bool(script_path) == bool(script_code):
            raise ValueError('Provide exactly one of script_path or script_code')
        parameters = arguments.get('parameters') or {}
        if not isinstance(parameters, dict):
            raise ValueError('parameters must be a JSON object')
        if script_path is not None:
            source = resolve_script_path(script_path).read_bytes()
        else:
            source = str(script_code).encode('utf-8')
        if len(source) > MAX_INLINE_SCRIPT_BYTES:
            raise ValueError('script source exceeds %d bytes' % MAX_INLINE_SCRIPT_BYTES)
        headless = not isinstance(host, (str, bytes))
        result = script_module().run_semantic_script(
            lambda method, params=None: call_host(
                host, method, {} if params is None else params),
            source, parameters, persist_model=headless)
    except (RuntimeError, ValueError, OSError) as error:
        host_err = getattr(error, 'error', None)
        err_body = {'code': 'SCRIPT_FAILED', 'model_changed': False, 'message': str(error)}
        if isinstance(host_err, dict):
            if host_err.get('code'):
                err_body['host_code'] = host_err['code']
            if host_err.get('fix_hint'):
                err_body['fix_hint'] = host_err['fix_hint']
            err_body['host_error'] = host_err
        value = {'error': err_body}
        return {'content': [{'type': 'text', 'text': json.dumps(value, ensure_ascii=False)}],
                'structuredContent': value, 'isError': True}
    return {'content': [{'type': 'text', 'text': json.dumps(result, ensure_ascii=False)}],
            'structuredContent': result, 'isError': False}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--socket', help='Existing desktop application socket; omit for headless')
    parser.add_argument('--headless', action='store_true',
                        help='Explicitly use the headless CLI (also the default without --socket)')
    parser.add_argument('--cli', help='openarchi-cli binary for headless (auto-detected otherwise)')
    parser.add_argument('--project', help='Headless project directory')
    parser.add_argument('--config-dir', help='Headless journal/config directory')
    parser.add_argument('--presentation', choices=('compact','full'), default='compact',
                        help='compact (default): lightweight tools/list schema envelopes with describe_command guidance; full: legacy aggregate schema')
    parser.add_argument('--tool-profile', choices=TOOL_PROFILES, default=None,
                        help='all (default): full tool catalog; oadp: compact 8-tool OADP Phase 1 surface <=16KB (also configurable via OPENARCHI_MCP_TOOL_PROFILE)')
    args = parser.parse_args()
    try:
        tool_profile = resolve_tool_profile(args.tool_profile)
    except ValueError as exc:
        parser.error(str(exc))
    host = args.socket if args.socket else headless_host(
        cli=args.cli, project=args.project, config_dir=args.config_dir)
    initialized = False
    ready = False
    while True:
        line = sys.stdin.buffer.readline(65538)
        if not line:
            break
        request = None
        try:
            if len(line) > 65536:
                raise ValueError('Request too large')
            request = json.loads(line)
            if not isinstance(request, dict) or request.get('jsonrpc') != '2.0':
                raise ValueError('Invalid JSON-RPC request')
            if 'id' not in request:
                if request.get('method') == 'notifications/initialized' and initialized:
                    ready = True
                continue
            method = request.get('method')
            if method == 'initialize':
                if initialized:
                    raise ValueError('Already initialized')
                initialized = True
            elif method != 'ping' and not ready:
                raise ValueError('Not initialized')
            response = {'jsonrpc': '2.0', 'id': request['id'], 'result': dispatch(request, host, args.presentation, tool_profile=tool_profile)}
        except (ValueError, TypeError, AttributeError):
            response = {'jsonrpc': '2.0', 'id': request.get('id') if isinstance(request, dict) else None, 'error': {'code': -32600, 'message': 'Invalid request or unsupported method'}}
        print(json.dumps(response, ensure_ascii=False), flush=True)
    close_headless_host()
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    finally:
        close_headless_host()
