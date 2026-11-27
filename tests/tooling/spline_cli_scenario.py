"""Real CLI and stdio MCP processes; no fake endpoint or second project state."""
import copy
import json
import math
import os
from pathlib import Path
import subprocess
import sys

cli, adapter, endpoint, folder = sys.argv[1:]
folder = Path(folder)
log = []


def record(value):
    log.append(value)
    (folder / '命令记录.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))


def run(command, params=None, method=None, ok=True, error_code=None):
    assert ok == (error_code is None), "Every negative call needs its exact business refusal code"
    args = [sys.executable, cli, '--socket', endpoint, command]
    if method:
        args.append(method)
    if command in {'prepare', 'commit', 'undo', 'cancel'} or method:
        args += ['--receipt', str(folder / f'cli-request-{len(log)}.json')]
    process = subprocess.run(args, input=json.dumps(params or {}), text=True,
                             capture_output=True, timeout=25)
    assert process.stdout, process.stderr
    value = json.loads(process.stdout)
    record({'transport': 'cli', 'command': command, 'method': method,
            'params': params, 'response': value, 'exit': process.returncode})
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    if not ok:
        assert value['error']['code'] == error_code, value
    return value.get('result', value)


def mcp(name=None, arguments=None, ok=True, error_code=None):
    assert ok == (error_code is None), "Every negative call needs its exact business refusal code"
    request = {'jsonrpc': '2.0', 'id': 2,
               'method': 'tools/call' if name else 'tools/list'}
    if name:
        request['params'] = {'name': name, 'arguments': arguments or {}}
    # Freeze exact write/target/operation identity before starting the subprocess.
    path = folder / f'mcp-request-{len(log)}.json'
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, 'w') as output:
        json.dump({'endpoint': endpoint, 'request': request}, output, ensure_ascii=False)
        output.flush()
        os.fsync(output.fileno())
    descriptor = os.open(folder, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)
    messages = [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'spline-integration', 'version': '1'}}},
        {'jsonrpc': '2.0', 'method': 'notifications/initialized'}, request,
    ]
    process = subprocess.run([sys.executable, adapter, '--socket', endpoint],
                             input=''.join(json.dumps(x) + '\n' for x in messages),
                             text=True, capture_output=True, timeout=25)
    assert process.returncode == 0, process.stderr
    replies = [json.loads(line) for line in process.stdout.splitlines()]
    value = next(reply for reply in replies if reply.get('id') == 2)
    record({'transport': 'mcp', 'request': request, 'response': value})
    assert 'error' not in value, value
    result = value['result']
    if name:
        assert result['isError'] == (not ok), result
        if not ok:
            assert result['structuredContent']['error']['code'] == error_code, result
        return result['structuredContent']
    return result


target = run('target')['target']
context = run('context', target)
initial = copy.deepcopy(context)
worksheet = context['active_worksheet']
story = context['active_story']
assert worksheet is not None
p = lambda x, y: {'x': x, 'y': y}
spec = {'basis': 'cubic_bezier', 'closed': False, 'segments': [
    {'start': p(0, 0), 'control1': p(1, 2), 'control2': p(2, 2), 'end': p(3, 0)}]}
style = {'line_rgb': [30, 80, 130], 'line_width_mm': 0.18}
found = run('commands', {'target': target, 'query': 'spline', 'limit': 100})
assert 'spline' in [row['name'] for row in found['commands']]
description = run('describe', {**target, 'command': 'spline'})
assert 'certified interval' in description['semantics']
assert description['parameters_schema']


def create(value):
    return {'version': 1, 'creates': [{'name': 'spline', 'story': story, 'layer': 0,
            'material': 'plaster', 'geometry': {'type': 'spline', 'spec': copy.deepcopy(value),
            'style': copy.deepcopy(style)}}]}


def params(change, token=None, revision=None):
    return {'target': target, 'expected_revision': context['revision'] if revision is None else revision,
            'expected_context_revision': context['context_revision'] if token is None else token,
            'change': change}


def prepare(change, **kwargs):
    token = kwargs.pop('token', None)
    revision = kwargs.pop('revision', None)
    return run('prepare', params(change, token, revision), **kwargs)


def refresh():
    global context
    context = run('context', target)


def navigate(scope, request_id):
    revision = context['revision']
    run('call', {'target': target, 'expected_revision': revision, 'request_id': request_id,
                'command_id': 'view.worksheet', 'parameters': {'worksheet': scope,
                'expected_context_revision': context['context_revision']}}, method='invoke_workbench_command')
    refresh()
    assert context['active_worksheet'] == scope and context['revision'] == revision


def query(ids, mcp_read=False):
    request = {'target': target, 'expected_revision': context['revision'], 'ids': list(ids),
               'kind': 'Spline', 'fields': ['id', 'kind', 'shape', 'spline', 'worksheet',
               'story', 'layer', 'quantities'], 'limit': 100}
    return (mcp('query_model', request) if mcp_read else run('query', request))['elements']


def bezier(segment, t):
    # Independent Bernstein evaluation of authored controls, not returned samples.
    weights = [(1-t)**3, 3*(1-t)**2*t, 3*(1-t)*t*t, t**3]
    return {axis: sum(w * segment[key][axis] for w, key in zip(weights,
            ['start', 'control1', 'control2', 'end'])) for axis in ['x', 'y']}


def distance(a, b):
    return math.hypot(a['x'] - b['x'], a['y'] - b['y'])


def point_to_segment(point, a, b):
    dx, dy = b['x'] - a['x'], b['y'] - a['y']
    norm = dx*dx + dy*dy
    t = max(0, min(1, ((point['x']-a['x'])*dx + (point['y']-a['y'])*dy)/norm)) if norm else 0
    return distance(point, p(a['x']+t*dx, a['y']+t*dy))


def check(rows, expected, analytic=None):
    assert len(rows) == 1, rows
    row = rows[0]
    assert row['id'] == ids['spline'] and row['kind'] == 'Spline'
    assert row['worksheet'] == worksheet and row['story'] == story and row['layer'] == 0
    shape = row['shape']
    assert shape['kind'] == 'Drafting' and shape['spec']['geometry']['type'] == 'Spline'
    assert shape['spec']['geometry']['spec'] == expected
    assert shape['spec']['style']['line_rgb'] == style['line_rgb']
    assert shape['spec']['style']['line_width_mm'] == style['line_width_mm']
    derived = row['spline']
    assert derived['basis'] == 'cubic_bezier' and derived['sampling_tolerance_m'] == 0.001
    path = derived['plan_path']
    assert 5 <= len(path) <= 8192
    assert path[0] == expected['segments'][0]['start']
    assert path[-1] == expected['segments'][-1]['end']
    # Dense authored-curve evaluations check display deviation and bounds independently.
    dense = [bezier(expected['segments'][0], i/1024) for i in range(1025)]
    for point in dense:
        assert min(point_to_segment(point, a, b) for a, b in zip(path, path[1:])) <= 0.00100001
        for axis in ['x', 'y']:
            assert derived['bounds'][0][axis] - 1e-10 <= point[axis] <= derived['bounds'][1][axis] + 1e-10
    if analytic:
        for bound, expected_bound in zip(derived['bounds'], analytic):
            for axis in ['x', 'y']:
                assert math.isclose(bound[axis], expected_bound[axis], abs_tol=1e-8), derived
    lower, upper = derived['length_lower_bound_m'], derived['length_upper_bound_m']
    estimate, error = derived['length_m'], derived['length_error_bound_m']
    assert 0 < lower <= estimate <= upper and 0 < error < 0.001
    assert math.isclose(error, (upper-lower)/2, abs_tol=1e-10)
    # Dense chord length is an independent lower approximation, never labelled exact.
    dense_chords = sum(distance(a, b) for a, b in zip(dense, dense[1:]))
    assert dense_chords <= upper + 1e-9
    assert abs(estimate-dense_chords) < error + 0.0001
    q = row['quantities']
    assert q['nominal']['unit'] == 'length_m'
    assert math.isclose(q['nominal']['value'], estimate, abs_tol=1e-10)
    assert q['length_status'] == 'numerical_estimate'
    assert math.isclose(q['length_error_bound_m'], error, abs_tol=1e-10)
    return row


missing = params(create(spec))
missing.pop('expected_context_revision')
run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')
missing['expected_context_revision'] = None
run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')
prepare(create(spec), token='stale', ok=False, error_code='CONTEXT_CONFLICT')
preview = prepare(create(spec))
assert run('context', target) == context
assert query(preview['resolved_references'].values()) == []
assert run('cancel', {'target': target, 'preview_id': preview['preview_id']})['status'] == 'cancelled'
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'spline-cancelled'},
    ok=False, error_code='PREVIEW_NOT_FOUND')
preview = prepare(create(spec))
token = context['context_revision']
navigate(None, 'spline-leave')
assert context['context_revision'] != token
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'spline-stale-scope'},
    ok=False, error_code='REVISION_CONFLICT')
prepare(create(spec), token=token, ok=False, error_code='CONTEXT_CONFLICT')
run('cancel', {'target': target, 'preview_id': preview['preview_id']})
navigate(worksheet, 'spline-return')
preview = prepare(create(spec))
ids = preview['resolved_references']
assert set(ids) == {'spline'}
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'spline-create'})
refresh()
created = check(query(ids.values()), spec, [p(0, 0), p(3, 1.5)])
exact_length = 1.5*math.sqrt(5) + 0.75*math.asinh(2)
assert abs(created['spline']['length_m']-exact_length) <= created['spline']['length_error_bound_m'] + 1e-10

for mutate in [lambda s: s.update(closed=True), lambda s: s['segments'].append(copy.deepcopy(s['segments'][0])),
               lambda s: s['segments'][0].update(control1=p(100000, 0)),
               lambda s: s.update(segments=[dict.fromkeys(['start', 'control1', 'control2', 'end'], p(0, 0))])]:
    bad = copy.deepcopy(spec)
    mutate(bad)
    prepare(create(bad), ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = create(spec)
bad['creates'][0]['geometry']['spec']['segments'][0]['control1']['z'] = 2
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(spec)
bad['creates'][0]['geometry']['spec']['basis'] = 'nurbs'
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(spec)
bad['creates'][0]['geometry']['style']['fill_rgb'] = [1, 2, 3]
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
costly = {'basis': 'cubic_bezier', 'closed': True, 'segments': [
    {'start': p(0, 0), 'control1': p(90000, 90000), 'control2': p(-90000, 90000), 'end': p(0, 0)} for _ in range(128)]}
prepare(create(costly), ok=False, error_code='INVALID_NATIVE_COMMAND')
assert query(ids.values()) == [created]


def update(value):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': ids['spline']},
            'geometry': {'type': 'spline', 'spec': copy.deepcopy(value)}}]}


cli_spec = copy.deepcopy(spec)
cli_spec['segments'][0].update(control1=p(1, 4), control2=p(2, 4))
prepare(update(cli_spec), revision=initial['revision'], ok=False, error_code='REVISION_CONFLICT')
prepare(update(cli_spec), token=initial['context_revision'], ok=False, error_code='CONTEXT_CONFLICT')
bad = update(cli_spec)
bad['edits'][0]['geometry'] = {'type': 'line', 'start': p(0, 0), 'end': p(3, 0)}
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
first = prepare(update(cli_spec))
stale_spec = copy.deepcopy(spec)
stale_spec['segments'][0]['control1']['y'] += 0.5
stale = prepare(update(stale_spec))
assert query(ids.values()) == [created]
run('commit', {'target': target, 'preview_id': first['preview_id'], 'request_id': 'spline-cli-update'})
refresh()
updated = check(query(ids.values()), cli_spec, [p(0, 0), p(3, 3)])
run('commit', {'target': target, 'preview_id': stale['preview_id'], 'request_id': 'spline-old-preview'},
    ok=False, error_code='REVISION_CONFLICT')
assert query(ids.values()) == [updated]
run('cancel', {'target': target, 'preview_id': stale['preview_id']})
assert run('operation', {'target': target, 'request_id': 'spline-cli-update'})['status'] == 'committed'
assert run('undo', {'target': target, 'request_id': 'spline-cli-update'})['status'] == 'undone'
refresh()
assert query(ids.values()) == [created]

catalogue = mcp()['tools']
schema = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Spline' in schema['properties']['kind']['enum']
assert {'spline', 'worksheet'} <= set(schema['properties']['fields']['items']['enum'])
assert mcp('describe_command', {**target, 'command': 'spline'})['name'] == 'spline'
# All four points change, including translation; same-endpoint closed cubic remains visible.
mcp_spec = {'basis': 'cubic_bezier', 'closed': True, 'segments': [
    {'start': p(10, 5), 'control1': p(14, 9), 'control2': p(6, 9), 'end': p(10, 5)}]}
request = params(update(mcp_spec))
bad = copy.deepcopy(request)
bad['change']['edits'][0]['geometry']['spec']['segments'] = []
mcp('prepare_native_change', bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
preview = mcp('prepare_native_change', request)
assert query(ids.values()) == [created]
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'spline-mcp-update'})
refresh()
read = query(ids.values(), mcp_read=True)
check(read, mcp_spec, [p(10-2/math.sqrt(3), 5), p(10+2/math.sqrt(3), 8)])
assert read == query(ids.values())
assert mcp('get_operation', {'target': target, 'request_id': 'spline-mcp-update'})['status'] == 'committed'
assert mcp('undo_operation', {'target': target, 'request_id': 'spline-mcp-update'})['status'] == 'undone'
refresh()
assert query(ids.values()) == [created]
(folder / '场景结果.json').write_text(json.dumps({'ids': ids, 'mcp_specs': {'spline': mcp_spec}}, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'pass', 'ids': ids, 'calls': len(log), 'shared_cli_mcp_host': True}, ensure_ascii=False))
