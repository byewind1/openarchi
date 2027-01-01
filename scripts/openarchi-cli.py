#!/usr/bin/env python3
"""Thin OpenArchi CLI. Desktop mode joins an existing Unix socket; --headless
drives `openarchi-cli serve-stdio` over pipes with no window or socket."""
import argparse
import json
import os
from pathlib import Path
import socket
import sys

# Packaged scripts live inside signed resources; never create __pycache__ there.
sys.dont_write_bytecode = True

# Explicit read-only methods only. New/unknown methods default to receipt-required.
READ_ONLY = frozenset('''get_target get_context get_native_schema list_instances
search_commands describe_command query_model validate_model list_workbench_commands
get_operation get_workbench_operation query_project_rules query_source_evidence
query_project_sources read_project_source query_terrain_height analyze_spaces
query_publication get_publication_result query_cameras query_viewport_camera query_viewpoints query_drawings query_figures query_mass_spaces query_model_figures query_task_updates query_design_reviews query_object_task_operations query_schedule
render_view_snapshot audit_model_geometry highlight_elements export_ifc
get_design_brief oa_inspect_design_context oa_audit_architecture oa_capture_annotated_view
list_plugin_commands list_plugin_jobs read_plugin_job inspect_work_environment
get_environment_proposal inspect_script get_object_tool list_installed_gsm_libraries inspect_surface_catalog detect_gsm_libraries inspect_gsm_library query_gsm_library evaluate_gsm_object'''.split())
ALIASES = dict(target='get_target', context='get_context', schema='get_native_schema',
               commands='search_commands', describe='describe_command', query='query_model',
               prepare='prepare_native_change', commit='commit_change',
               operation='get_operation', undo='undo_operation', cancel='cancel_operation',
               snapshot='render_view_snapshot', audit='audit_model_geometry', highlight='highlight_elements',
               brief='get_design_brief', branch='manage_branches',
               export_ifc='export_ifc')


def encode(value):
    return (json.dumps(value, ensure_ascii=False, allow_nan=False, separators=(',', ':')) + '\n').encode()


def persist_new(path, value):
    """Exclusive immutable record, durable before dispatch. Never overwrite an old identity."""
    data = encode(value)
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, 'wb') as output:
        output.write(data)
        output.flush()
        os.fsync(output.fileno())
    # Directory fsync is POSIX-only: Windows cannot open a directory with os.open
    # (it raises PermissionError), so the file durability above already suffices.
    if os.name == 'posix':
        descriptor = os.open(str(Path(path).absolute().parent), os.O_RDONLY)
        try:
            os.fsync(descriptor)
        finally:
            os.close(descriptor)


def call(endpoint, method, params, receipt=None, timeout=10):
    frame = {'method': method}
    if method not in {'get_target', 'get_native_schema', 'list_instances'}:
        frame['params'] = params
    elif params:
        raise ValueError('This method requires empty parameters')
    wire = encode(frame)
    limit = 262144 if method == 'prepare_script' else 65536
    if len(wire) > limit:
        raise ValueError(f'Request exceeds the host {limit}-byte limit')
    mutation = method not in READ_ONLY or (method == 'inspect_surface_catalog' and params.get('action',{}).get('kind') in {'install','update'})
    if mutation and not receipt:
        raise ValueError('Stateful commands require --receipt: a new, unused record path')
    if receipt:
        persist_new(receipt, {'version': 1, 'endpoint': endpoint, 'request': frame})
    sent = False
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.settimeout(timeout)
            connection.connect(endpoint)
            sent = True  # sendall may partially succeed before raising
            connection.sendall(wire)
            with connection.makefile('rb') as reader:
                line = reader.readline(4 * 1024 * 1024 + 1)
            if len(line) > 4 * 1024 * 1024 or not line.endswith(b'\n'):
                raise ValueError('Invalid or incomplete host response')
            response = json.loads(line)
            if not isinstance(response, dict) or ('result' in response) == ('error' in response):
                raise ValueError('Invalid host response envelope')
    except (OSError, ValueError) as error:
        response = {'error': {'code': 'OUTCOME_UNKNOWN' if mutation and sent else 'HOST_UNAVAILABLE',
                              'message': str(error), 'retry_safe': not mutation,
                              'request_id': params.get('request_id'),
                              'target': params.get('target'), 'receipt': receipt,
                              'guidance': 'Do not replay. Inspect the original operation on the original service.'}}
    if receipt:
        try:
            persist_new(str(receipt) + '.response.json', response)
        except OSError as error:
            # Keep the actual host outcome visible; never disguise a committed write as failure.
            print('Response record unavailable: ' + str(error), file=sys.stderr)
    return response


# Read-only host methods whose first argument is the document target. A one-shot
# headless invocation cannot reuse a previous process's target, so these are
# resolved inside the same session; explicit caller values always win.
# Methods whose params ARE the target object rather than an object holding `target`.
HEADLESS_TARGET_DIRECT = frozenset({'get_context'})

HEADLESS_TARGET_METHODS = frozenset('''get_context query_model audit_model_geometry validate_model
get_design_brief oa_inspect_design_context oa_audit_architecture oa_capture_annotated_view
query_schedule analyze_spaces query_mass_spaces query_viewpoints query_cameras
query_drawings query_figures query_publication query_project_rules
query_source_evidence query_task_updates query_model_figures query_design_reviews
query_project_sources query_terrain_height'''.split())


def headless_params(client, method, params):
    if method not in HEADLESS_TARGET_METHODS:
        return params
    if method in HEADLESS_TARGET_DIRECT:
        if params:
            return params
        target = client.call('get_target', None)
        return target['result']['target'] if 'result' in target else params
    resolved = dict(params)
    if 'target' not in resolved:
        target = client.call('get_target', None)
        if 'error' in target:
            return resolved
        resolved['target'] = target['result']['target']
    if method != 'get_context' and 'expected_revision' not in resolved:
        context = client.call('get_context', resolved['target'])
        if 'result' in context:
            resolved['expected_revision'] = context['result']['revision']
    return resolved


def load_script_module():
    import importlib.util
    spec = importlib.util.spec_from_file_location(
        'openarchi_script', Path(__file__).with_name('openarchi-script.py'))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def headless_session(args):
    """One persistent headless host for this CLI invocation."""
    module = load_script_module()
    return module, module.HeadlessClient(cli=args.cli, project=args.project,
                                        config_dir=args.config_dir)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--socket', help='Explicit existing application socket; never launches an app')
    parser.add_argument('--headless', action='store_true',
                        help='Drive a new headless openarchi-cli serve-stdio session (no socket, no window)')
    parser.add_argument('--cli', help='openarchi-cli binary for --headless (auto-detected otherwise)')
    parser.add_argument('--project', help='Headless project directory (default: a private temp dir)')
    parser.add_argument('--config-dir', help='Headless journal/config directory')
    parser.add_argument('--json', action='store_true', help='Structured JSON (also the default)')
    parser.add_argument('--receipt', help='New immutable request record; required for prepare/write/cancel/undo')
    parser.add_argument('--timeout', type=float, default=10)
    parser.add_argument('command', help='target/context/schema/commands/describe/query/prepare/commit/operation/undo/cancel/call/script')
    parser.add_argument('method', nargs='?', help='Exact host method, only with call')
    parser.add_argument('--params', default='-', help='JSON object file, or - for stdin; empty stdin means {}')
    for name in ['run-dir','source','input','parameters','output']:
        parser.add_argument('--'+name)
    parser.add_argument('--base-run', help='Committed script run_id used for a controlled re-run')
    parser.add_argument('--preserve-user-modified', action='store_true',
                        help='Keep user-modified outputs instead of rejecting the re-run')
    parser.add_argument('--remove-obsolete', action='store_true',
                        help='Remove unchanged outputs that disappeared from the script')
    args = parser.parse_args()
    try:
        if not 0 < args.timeout <= 600:
            raise ValueError('Timeout must be between 0 and 600 seconds')
        if args.headless:
            module, client = headless_session(args)
            try:
                if args.command == 'script':
                    response = module.workflow(args, client.call, persist_new)
                    print(json.dumps(response, ensure_ascii=False, allow_nan=False), flush=True)
                    return 1 if 'error' in response else 0
                if args.command == 'call':
                    if not args.method:
                        raise ValueError('call requires an exact host method')
                    method = args.method
                else:
                    if args.command not in ALIASES or args.method:
                        raise ValueError('Unknown command; use call METHOD for another host capability')
                    method = ALIASES[args.command]
                raw = ('' if sys.stdin.isatty() else sys.stdin.read()) if args.params == '-' else Path(args.params).read_text()
                params = json.loads(raw or '{}')
                if not isinstance(params, dict):
                    raise ValueError('Parameters must be a JSON object')
                if method in {'get_target', 'get_native_schema', 'list_instances'}:
                    response = client.call(method, None)
                else:
                    response = client.call(method, headless_params(client, method, params))
            finally:
                client.close()
            print(json.dumps(response, ensure_ascii=False, allow_nan=False), flush=True)
            return 1 if 'error' in response else 0
        if args.command == 'script':
            module = load_script_module()
            response=module.workflow(args,call,persist_new)
            print(json.dumps(response,ensure_ascii=False,allow_nan=False),flush=True)
            return 1 if 'error' in response else 0
        if not args.socket:
            raise ValueError('--socket is required for application commands, or pass --headless')
        if args.command == 'call':
            if not args.method:
                raise ValueError('call requires an exact host method')
            method = args.method
        else:
            if args.command not in ALIASES or args.method:
                raise ValueError('Unknown command; use call METHOD for another host capability')
            method = ALIASES[args.command]
        raw = ('' if sys.stdin.isatty() else sys.stdin.read()) if args.params == '-' else Path(args.params).read_text()
        params = json.loads(raw or '{}')
        if not isinstance(params, dict):
            raise ValueError('Parameters must be a JSON object')
        if method == 'render_view_snapshot' and args.timeout == 10:
            # HLR + resvg snapshots can exceed ordinary query latency.
            args.timeout = 60
        if method in ('audit_model_geometry', 'oa_audit_architecture', 'oa_capture_annotated_view') and args.timeout == 10:
            args.timeout = 60
        if method == 'export_ifc' and args.timeout == 10:
            args.timeout = 120
        if method in (
            'commit_change',
            'prepare_script',
            'save_project',
            'reopen_project',
            'undo_operation',
        ) and args.timeout == 10:
            args.timeout = 45
        response = call(args.socket, method, params, args.receipt, args.timeout)
    except (OSError, ValueError) as error:
        response = {'error': {'code': 'CLI_INPUT_ERROR', 'message': str(error)}}
    print(json.dumps(response, ensure_ascii=False, allow_nan=False), flush=True)
    return 1 if 'error' in response else 0


if __name__ == '__main__':
    sys.exit(main())
