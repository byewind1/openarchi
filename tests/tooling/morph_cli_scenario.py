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
            'clientInfo': {'name': 'morph-integration', 'version': '1'}}},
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
assert context['active_worksheet'] is None
story = context['active_story']
base = next(row['elevation'] for row in context['stories'] if row['id'] == story)
worksheet = json.loads((folder / 'fixture.json').read_text())['worksheet']
spec = {'vertices': [[10, 20, 1], [12, 20, 1], [10, 22, 1], [10, 20, 3]],
        'faces': [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]}
found = run('commands', {'target': target, 'query': 'morph', 'limit': 100})
assert 'morph' in [row['name'] for row in found['commands']]
description = run('describe', {**target, 'command': 'morph'})
assert description['parameters_schema'] and 'closed' in description['semantics']


def create(value):
    return {'version': 1, 'creates': [{'name': 'morph', 'story': story, 'layer': 0,
            'material': 'plaster', 'geometry': {'type': 'morph', 'spec': copy.deepcopy(value)}}]}


def params(change, token=None, revision=None):
    return {'target': target, 'expected_revision': context['revision'] if revision is None else revision,
            'expected_context_revision': context['context_revision'] if token is None else token, 'change': change}


def prepare(change, **kwargs):
    token, revision = kwargs.pop('token', None), kwargs.pop('revision', None)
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
               'kind': 'Morph', 'fields': ['id', 'kind', 'shape', 'bounds', 'worksheet',
               'story', 'layer', 'quantities'], 'limit': 100}
    return (mcp('query_model', request) if mcp_read else run('query', request))['elements']


def close(a, b):
    assert math.isclose(a, b, rel_tol=1e-10, abs_tol=1e-8), (a, b)


def check(rows, expected, volume, area):
    assert len(rows) == 1, rows
    row = rows[0]
    assert row['id'] == element_id and row['kind'] == 'Morph'
    assert row['worksheet'] is None and row['story'] == story and row['layer'] == 0
    assert row['shape']['kind'] == 'Morph'
    actual = row['shape']['spec']
    assert actual['faces'] == expected['faces']
    assert len(actual['vertices']) == len(expected['vertices'])
    for point, authored in zip(actual['vertices'], expected['vertices']):
        for value, wanted in zip(point, authored):
            close(value, wanted)
    q = row['quantities']
    assert q['nominal']['unit'] == 'area_m2'
    close(q['nominal']['value'], area)
    close(q['material_volume_m3'], volume)
    bounds = row['bounds']
    assert bounds['unit'] == 'm' and bounds['space'] == 'project'
    for axis in range(3):
        elevation = base if axis == 2 else 0
        close(bounds['min'][axis], min(p[axis] for p in expected['vertices']) + elevation)
        close(bounds['max'][axis], max(p[axis] for p in expected['vertices']) + elevation)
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
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'morph-cancelled'},
    ok=False, error_code='PREVIEW_NOT_FOUND')
preview = prepare(create(spec))
old_token = context['context_revision']
navigate(worksheet, 'morph-worksheet')
assert context['context_revision'] != old_token
# Registry rejects architectural Morph creation in a worksheet before proposal application.
prepare(create(spec), ok=False, error_code='INVALID_NATIVE_COMMAND')
prepare(create(spec), token=old_token, ok=False, error_code='CONTEXT_CONFLICT')
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'morph-old-scope'},
    ok=False, error_code='REVISION_CONFLICT')
run('cancel', {'target': target, 'preview_id': preview['preview_id']})
navigate(None, 'morph-return-model')
preview = prepare(create(spec))
element_id = preview['resolved_references']['morph']
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'morph-create'})
refresh()
created = check(query([element_id]), spec, 4/3, 6+2*math.sqrt(3))

# Wire lowering calls validate_input: size, finite coordinates and indices map
# to INVALID_NATIVE_COMMAND. Full shell checks happen in candidate.apply and
# are wrapped as VALIDATION_FAILED by model_service::prepare_change_admitted.
bad = copy.deepcopy(spec)
bad['faces'][0][0] = 99
prepare(create(bad), ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = copy.deepcopy(spec)
bad['vertices'][0][0] = 100000
prepare(create(bad), ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = create(spec)
bad['creates'][0]['geometry']['spec']['repair'] = True
prepare(bad, ok=False, error_code='INVALID_REQUEST')
for modify in [lambda s: s['faces'].append(copy.deepcopy(s['faces'][0])),
               lambda s: s['faces'][0].reverse(),
               lambda s: s['vertices'].__setitem__(1, copy.deepcopy(s['vertices'][0]))]:
    bad = copy.deepcopy(spec)
    modify(bad)
    prepare(create(bad), ok=False, error_code='VALIDATION_FAILED')


def prism(outline, caps, origin=(0, 0, 0)):
    n = len(outline)
    vertices = [[x+origin[0], y+origin[1], z+origin[2]] for z in [0, 1] for x, y in outline]
    faces = []
    for a, b, c in caps:
        faces += [[a, c, b], [a+n, b+n, c+n]]
    for i in range(n):
        j = (i+1) % n
        faces += [[i, j, j+n], [i, j+n, i+n]]
    return {'vertices': vertices, 'faces': faces}


crossed = prism([[0, 0], [1, 0], [1, 1], [0, 1]], [[0, 1, 2], [0, 2, 3]])
crossed['vertices'][4] = [0.4, 0.4, -0.5]
prepare(create(crossed), ok=False, error_code='VALIDATION_FAILED')
assert query([element_id]) == [created]


def update(value):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': element_id},
            'geometry': {'type': 'morph', 'spec': copy.deepcopy(value)}}]}


cli_spec = copy.deepcopy(spec)
cli_spec['vertices'] = [[2*x+5, 2*y-3, 2*z+1] for x, y, z in spec['vertices']]
prepare(update(cli_spec), revision=initial['revision'], ok=False, error_code='REVISION_CONFLICT')
prepare(update(cli_spec), token=initial['context_revision'], ok=False, error_code='CONTEXT_CONFLICT')
bad = update(cli_spec)
bad['edits'][0]['geometry'] = {'type': 'line', 'start': {'x': 0, 'y': 0}, 'end': {'x': 3, 'y': 0}}
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
first = prepare(update(cli_spec))
other = copy.deepcopy(cli_spec)
other['vertices'] = [[x+1, y, z] for x, y, z in other['vertices']]
stale = prepare(update(other))
assert query([element_id]) == [created]
run('commit', {'target': target, 'preview_id': first['preview_id'], 'request_id': 'morph-cli-update'})
refresh()
updated = check(query([element_id]), cli_spec, 32/3, 4*(6+2*math.sqrt(3)))
run('commit', {'target': target, 'preview_id': stale['preview_id'], 'request_id': 'morph-old-preview'},
    ok=False, error_code='REVISION_CONFLICT')
assert query([element_id]) == [updated]
run('cancel', {'target': target, 'preview_id': stale['preview_id']})
assert run('operation', {'target': target, 'request_id': 'morph-cli-update'})['status'] == 'committed'
assert run('undo', {'target': target, 'request_id': 'morph-cli-update'})['status'] == 'undone'
refresh()
assert query([element_id]) == [created]

catalogue = mcp()['tools']
schema = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Morph' in schema['properties']['kind']['enum']
assert mcp('describe_command', {**target, 'command': 'morph'})['name'] == 'morph'
mcp_spec = prism([[0, 0], [2, 0], [2, 1], [1, 1], [1, 2], [0, 2]],
                 [[0, 1, 3], [1, 2, 3], [0, 3, 5], [3, 4, 5]], (30, 40, 0.5))
request = params(update(mcp_spec))
bad = copy.deepcopy(request)
bad['change']['edits'][0]['geometry']['spec']['faces'][0][0] = 999
mcp('prepare_native_change', bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
preview = mcp('prepare_native_change', request)
assert query([element_id]) == [created]
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'morph-mcp-update'})
refresh()
read = query([element_id], mcp_read=True)
check(read, mcp_spec, 3, 14)
assert read == query([element_id])
assert mcp('get_operation', {'target': target, 'request_id': 'morph-mcp-update'})['status'] == 'committed'
assert mcp('undo_operation', {'target': target, 'request_id': 'morph-mcp-update'})['status'] == 'undone'
refresh()
assert query([element_id]) == [created]
(folder / '场景结果.json').write_text(json.dumps({'id': element_id, 'mcp_spec': mcp_spec}, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'pass', 'id': element_id, 'calls': len(log), 'shared_cli_mcp_host': True}, ensure_ascii=False))
