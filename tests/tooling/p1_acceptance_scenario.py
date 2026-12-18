"""P1 acceptance: compact discovery, MCP presentation, 256 KiB script frame, custom surfaces,
true-arc dual-material curtain walls, wall Void and real shaded/plan snapshots."""
import hashlib
import json
import socket
import subprocess
import sys
import threading
import time
from pathlib import Path

cli, endpoint, root_arg = sys.argv[1:]
root = Path(root_arg)
root.mkdir(parents=True, exist_ok=True)
repo = Path(cli).resolve().parents[1]
accept = repo / 'target/p1-acceptance'
accept.mkdir(parents=True, exist_ok=True)
mcp = repo / 'scripts/openarchi-mcp.py'
scene = repo / 'tests/tooling/p1_modern_facade_scene.py'
log = []
state = {'stdout': ''}
counter = [0]
metrics = {}


def write_json(path, value):
    Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def invoke(args, ok=True, note=None):
    child = subprocess.run(
        [sys.executable, cli, '--socket', endpoint, '--timeout', '240', *map(str, args)],
        text=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=300)
    state['stdout'] = child.stdout
    try:
        value = json.loads(child.stdout)
    except Exception as error:
        raise AssertionError(f'non-JSON CLI output for {args}: {child.stdout!r} {child.stderr!r}') from error
    log.append({'args': [str(item) for item in args], 'response': value,
                'exit': child.returncode, **({'note': note} if note else {})})
    write_json(accept / 'p1-scenario-log.json', log)
    if (child.returncode == 0) != ok:
        raise AssertionError(f'CLI exit {child.returncode} for {args}: {value} {child.stderr}')
    return value.get('result', value)


def read(method, params):
    counter[0] += 1
    path = root / f'p1-params-{counter[0]:04d}.json'
    write_json(path, params)
    return invoke(['--params', str(path), 'call', method])


def script(action, *flags):
    return invoke(['script', action, *flags])


target = invoke(['target'])['target']


def context():
    return read('get_context', target)


# ---- a) compact aggregate schema + on-demand describe_command -------------
schema_result = invoke(['schema'])
schema_compact_bytes = len(json.dumps({'result': schema_result}, ensure_ascii=False,
                                      separators=(',', ':')).encode())
schema_cli_stdout_bytes = len(state['stdout'].encode())
assert schema_compact_bytes <= 40000, schema_compact_bytes
assert schema_result['schema_mode'] == 'catalog'
assert '$defs' not in schema_result['schema']
assert 'describe_command' in schema_result['schema']['description']
assert 'describe_command' in schema_result['workflow']
assert schema_result['target_schema'] == schema_result['object_tool_schema']
metrics['schema'] = {
    'compact_bytes': schema_compact_bytes,
    'raw_compact_response_bytes': schema_compact_bytes,
    'cli_stdout_bytes': schema_cli_stdout_bytes,
    'commands': len(schema_result['commands']),
    'has_native_defs': '$defs' in schema_result['schema'],
    'schema_mode': schema_result['schema_mode'],
    'raw_schema': schema_result,
}
descriptions = {}
for name in ('wall', 'curtain_wall', 'opening', 'upsert_surface'):
    description = read('describe_command', {**target, 'command': name})
    assert 'input_schema' in description and 'parameters_schema' in description, description
    descriptions[name] = description
for token in ('frame_surface', 'panel_surface', 'arc'):
    assert token in json.dumps(descriptions['curtain_wall']), token
assert 'upsert_surface' in json.dumps(descriptions['upsert_surface'])
assert 'void' in json.dumps(descriptions['opening']).lower()
write_json(accept / 'p1-describe.json', descriptions)

# ---- MCP --presentation compact/full actual stdio server -----------------
def mcp_tools(presentation=None):
    args = [sys.executable, mcp, '--socket', endpoint]
    if presentation is not None:
        args += ['--presentation', presentation]
    child = subprocess.Popen(args, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE)
    messages = [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {}},
        {'jsonrpc': '2.0', 'method': 'notifications/initialized'},
        {'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list', 'params': {}},
    ]
    try:
        for message in messages:
            child.stdin.write(json.dumps(message) + '\n')
            child.stdin.flush()
        initialize = json.loads(child.stdout.readline())
        assert initialize.get('id') == 1 and 'result' in initialize, initialize
        # notifications/initialized has no JSON-RPC reply; the next line is tools/list.
        tools_line = child.stdout.readline()
        parsed = json.loads(tools_line)
        assert parsed.get('id') == 2 and 'result' in parsed, parsed
        tools = parsed['result']['tools']
        compact = next(t for t in tools if t['name'] == 'prepare_native_change')
        schema = compact['inputSchema']
        return {
            'tool_count': len(tools),
            'bytes': len(tools_line.encode()),
            'prepare_schema_bytes': len(json.dumps(schema, ensure_ascii=False).encode()),
            'has_defs': '$defs' in schema,
            'description_mentions_describe': 'describe_command' in compact.get('description', ''),
            'change_description_mentions_describe': 'describe_command' in
                json.dumps(schema.get('properties', {}).get('change', {})),
            'tools': tools,
        }
    finally:
        child.stdin.close()
        child.wait(timeout=10)


mcp_compact = mcp_tools('compact')
mcp_full = mcp_tools('full')
mcp_default = mcp_tools(None)
assert mcp_compact['bytes'] < mcp_full['bytes']
assert not mcp_compact['has_defs']
assert mcp_full['has_defs']
assert mcp_compact['description_mentions_describe']
assert mcp_default['bytes'] == mcp_compact['bytes']
metrics['mcp'] = {
    'compact': {k: v for k, v in mcp_compact.items() if k != 'tools'},
    'full': {k: v for k, v in mcp_full.items() if k != 'tools'},
    'default': {k: v for k, v in mcp_default.items() if k != 'tools'},
}
write_json(accept / 'p1-mcp-metrics.json', metrics['mcp'])

# ---- b) client CLI limits and real host read_frame limits ----------------
big_payload = {'pad': 'a' * 70000}


def cli_probe(method, params_path, receipt=None):
    args = [sys.executable, cli, '--socket', endpoint, '--params', str(params_path),
            'call', method, '--timeout', '60']
    if receipt is not None:
        args += ['--receipt', str(receipt)]
    child = subprocess.run(args, text=True, capture_output=True, stdin=subprocess.DEVNULL,
                           timeout=120)
    try:
        body = json.loads(child.stdout)
    except Exception:
        body = {'unparseable': child.stdout}
    return {'exit': child.returncode, 'error_code': body.get('error', {}).get('code'),
            'stdout': child.stdout[:500]}


big = root / 'p1-big-params.json'
write_json(big, big_payload)
normal_big = cli_probe('query_model', big)
script_big = cli_probe('prepare_script', big, root / 'p1-big-prepare-receipt.json')
assert normal_big['error_code'] == 'CLI_INPUT_ERROR', normal_big
assert script_big['error_code'] != 'CLI_INPUT_ERROR', script_big
metrics['cli_limits'] = {'normal_70000': normal_big, 'prepare_script_70000': script_big}
write_json(accept / 'p1-cli-limit-probes.json', metrics['cli_limits'])


def raw_frame_probe(payload):
    result = {}

    def worker():
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
                stream.settimeout(4)
                stream.connect(endpoint)
                stream.sendall(payload)
                try:
                    result['reply'] = stream.recv(65536).decode('utf-8', 'replace')
                except (socket.timeout, ConnectionResetError) as error:
                    result['recv'] = type(error).__name__
        except BaseException as error:
            result['worker_error'] = repr(error)

    thread = threading.Thread(target=worker)
    thread.start()
    time.sleep(0.15)
    invoke(['target'])  # pump the Rust host endpoint loop while the socket probe runs
    thread.join(5)
    assert not thread.is_alive()
    reply = result.get('reply', '')
    try:
        reply_value = json.loads(reply) if reply else {}
    except ValueError:
        reply_value = {}
    return {'reply_bytes': len(reply), 'reply_head': reply[:200],
            'error_code': reply_value.get('error', {}).get('code'),
            'has_result': '"result"' in reply, 'has_error': '"error"' in reply,
            **({'recv': result['recv']} if 'recv' in result else {}),
            **({'worker_error': result['worker_error']} if 'worker_error' in result else {})}


def padded(method, length):
    base = json.dumps({'method': method}, separators=(',', ':'))
    if method == 'prepare_script':
        base = json.dumps({'method': 'prepare_script', 'params': {}}, separators=(',', ':'))
    if len(base) + 2 > length:
        raise ValueError(length)
    return (base[:-1].rstrip() + ' ' * (length - len(base)) + '}\n').encode()


raw_normal = raw_frame_probe(padded('target', 70000))
raw_script = raw_frame_probe(padded('prepare_script', 70000))
raw_over = raw_frame_probe(padded('prepare_script', 262145))
assert raw_normal.get('error_code') == 'INVALID_FRAME', raw_normal
assert raw_script.get('error_code') == 'INVALID_REQUEST', raw_script
assert raw_over.get('error_code') == 'INVALID_FRAME', raw_over
metrics['host_limits'] = {'normal_70000': raw_normal,
                          'prepare_script_70000': raw_script,
                          'prepare_script_262145': raw_over}
write_json(accept / 'p1-host-frame-probes.json', metrics['host_limits'])

# ---- c) real SDK script build / commit / controlled re-run ----------------
first_snapshot = root / 'p1-snapshot-1.json'
script('snapshot', '--output', str(first_snapshot))
params1 = root / 'p1-parameters-1.json'
write_json(params1, {'dark_color': [32, 68, 42], 'dark_transparency': 0, 'arc_height': 2.9})
run1 = root / 'p1-run-1'
built1 = script('build', '--source', str(scene), '--input', str(first_snapshot),
                '--parameters', str(params1), '--run-dir', str(run1))
count = built1['count']
assert count >= 8, built1
prepared1 = script('prepare', '--run-dir', str(run1))
assert prepared1.get('preview_id'), prepared1
script('commit', '--run-dir', str(run1))
run1_id = json.loads((run1 / 'run.json').read_text())['run_id']
prov1 = script('result', '--run-dir', str(run1))['provenance']
outputs1 = {item['key']: item['id'] for item in prov1['outputs']}
assert len(outputs1) == count
ctx1 = context()
surfs1 = ctx1['surfaces']['surfaces']
custom1 = [s for s in surfs1 if s['name'] == 'savoye_dark_green']
assert len(custom1) == 1 and custom1[0]['color'] == [32, 68, 42], custom1
custom_id = custom1[0]['id']
assert custom1[0]['transparency'] == 0

query_fields = ['id', 'kind', 'name', 'material', 'shape', 'opening_joinery', 'wall_contour']
query1 = read('query_model', {'target': target, 'expected_revision': ctx1['revision'],
                              'ids': sorted(outputs1.values()), 'fields': query_fields,
                              'limit': 100})
write_json(accept / 'p1-model-query-first.json', query1)
by_name1 = {item['name']: item for item in query1['elements']}
assert by_name1['dark_green_wall']['material'] == custom_id
assert by_name1['dark_green_wall']['kind'] == 'Wall'
assert by_name1['true_arc_glazing']['kind'] == 'Curtain Wall'
arc_spec1 = by_name1['true_arc_glazing']['shape']['spec']
assert arc_spec1['arc']['radius'] == 3.0 and arc_spec1['frame_surface'] == 'BlackIron'
assert arc_spec1['panel_surface'] == 'Glass'
assert by_name1['portal_void']['kind'] == 'Void'
assert by_name1['true_arc_glazing']['shape']['height'] if 'height' in by_name1['true_arc_glazing']['shape'] else True

# Controlled re-run: same keys/IDs, custom surface is re-declared by the script, arc grows slightly.
second_snapshot = root / 'p1-snapshot-2.json'
script('snapshot', '--output', str(second_snapshot))
params2 = root / 'p1-parameters-2.json'
write_json(params2, {'dark_color': [32, 68, 42], 'dark_transparency': 0, 'arc_height': 3.1})
run2 = root / 'p1-run-2'
built2 = script('build', '--source', str(scene), '--input', str(second_snapshot),
                '--parameters', str(params2), '--run-dir', str(run2),
                '--base-run', str(run1_id))
prepared2 = script('prepare', '--run-dir', str(run2))
assert prepared2.get('preview_id'), prepared2
script('commit', '--run-dir', str(run2))
run2_id = json.loads((run2 / 'run.json').read_text())['run_id']
prov2 = script('result', '--run-dir', str(run2))['provenance']
outputs2 = {item['key']: item['id'] for item in prov2['outputs']}
assert outputs2 == outputs1, (outputs1, outputs2)
ctx2 = context()
custom2 = [s for s in ctx2['surfaces']['surfaces'] if s['name'] == 'savoye_dark_green']
assert len(custom2) == 1 and custom2[0]['id'] == custom_id, custom2
assert custom2[0]['color'] == [32, 68, 42]
assert ctx2['surfaces']['next_id'] == ctx1['surfaces']['next_id']
query2 = read('query_model', {'target': target, 'expected_revision': ctx2['revision'],
                              'ids': sorted(outputs2.values()), 'fields': query_fields,
                              'limit': 100})
write_json(accept / 'p1-model-query-final.json', query2)
by_name2 = {item['name']: item for item in query2['elements']}
assert by_name2['true_arc_glazing']['shape']['spec']['arc']['radius'] == 3.0
assert abs(by_name2['true_arc_glazing']['shape']['spec']['height'] - 3.1) < 1e-9
assert by_name2['dark_green_wall']['material'] == custom_id
assert by_name2['portal_void']['kind'] == 'Void'

# User-surface undo/redo can be inspected through the ordinary editor later; here record both revisions.
# ---- d) audit and required in-real-scene snapshots ------------------------
audit = read('audit_model_geometry', {'target': target, 'expected_revision': ctx2['revision']})
write_json(accept / 'p1-audit.json', audit)
metrics['audit'] = audit.get('summary', {})

views = [
    ('p1-shaded-axon.png', {'kind': 'axon_3d', 'view_direction': [-0.85, 1.15, -0.45]}, 'shaded'),
    ('p1-shaded-south.png', {'kind': 'elevation', 'side': 'south'}, 'shaded'),
    ('p1-shaded-east.png', {'kind': 'elevation', 'side': 'east'}, 'shaded'),
    ('p1-plan-l0.png', {'kind': 'plan', 'story': 0}, 'line'),
]
snapshots = []
for filename, view, style in views:
    output = accept / filename
    if output.exists():
        output.unlink()
    rendered = read('render_view_snapshot', {
        'target': target, 'expected_revision': ctx2['revision'], 'view': view,
        'output_path': str(output), 'max_width': 1400, 'render_style': style})
    assert rendered.get('status') == 'rendered', rendered
    assert Path(rendered['path']).is_file()
    snapshots.append({'file': filename, 'view': view, 'render_style': style,
                      'result': rendered})
write_json(accept / 'p1-snapshots.json', snapshots)

metrics.update({
    'status': 'passed',
    'target': target,
    'first_revision': ctx1['revision'],
    'final_revision': ctx2['revision'],
    'first_run_id': run1_id,
    'second_run_id': run2_id,
    'keys': sorted(outputs1),
    'output_ids': outputs1,
    'custom_surface': {'id': custom_id, 'after_first': custom1[0], 'after_rerun': custom2[0]},
    'audit': audit,
    'snapshots': [{'file': s['file'], 'view': s['view'], 'render_style': s['render_style'],
                   'result': s['result']} for s in snapshots],
    'model_query': by_name2,
})
write_json(accept / 'p1-scenario-result.json', metrics)
print(json.dumps({'status': 'passed', 'schema_bytes': schema_compact_bytes,
                  'mcp_compact_bytes': mcp_compact['bytes'],
                  'mcp_full_bytes': mcp_full['bytes'], 'element_count': count,
                  'final_revision': ctx2['revision']}, ensure_ascii=False))
