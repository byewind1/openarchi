"""Real CLI and stdio MCP processes for Curtain Wall; no fake endpoint or second state."""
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


def run(command, params=None, method=None, ok=True):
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
    return value.get('result', value)


def mcp(name=None, arguments=None, ok=True):
    request = {'jsonrpc': '2.0', 'id': 2,
               'method': 'tools/call' if name else 'tools/list'}
    if name:
        request['params'] = {'name': name, 'arguments': arguments or {}}
    path = folder / f'mcp-request-{len(log)}.json'
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, 'w') as output:
        json.dump({'endpoint': endpoint, 'request': request}, output, ensure_ascii=False)
        output.flush()
        os.fsync(output.fileno())
    messages = [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'curtain-wall-integration', 'version': '1'}}},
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
        return result['structuredContent']
    return result


target = run('target')['target']
context = run('context', target)
initial = copy.deepcopy(context)
story = context['active_story']
base = next(row['elevation'] for row in context['stories'] if row['id'] == story)

spec = {
    'start': {'x': 0.0, 'y': 0.0},
    'end': {'x': 6.0, 'y': 0.0},
    'bottom_offset': 0.2,
    'height': 3.0,
    'column_count': 3,
    'row_count': 2,
    'boundary_frame': {'width_m': 0.06, 'depth_m': 0.15},
    'mullion': {'width_m': 0.05, 'depth_m': 0.12},
    'transom': {'width_m': 0.05, 'depth_m': 0.12},
    'panel_thickness_m': 0.008,
}

found = run('commands', {'target': target, 'query': 'curtain_wall', 'limit': 100})
assert 'curtain_wall' in [item['name'] for item in found['commands']], found
description = run('describe', {**target, 'command': 'curtain_wall'})
assert description['name'] == 'curtain_wall' and description['parameters_schema']


def create(specification):
    return {'version': 1, 'creates': [{'name': 'cw', 'story': story, 'layer': 0,
            'material': 'concrete', 'geometry': {'type': 'curtain_wall', 'spec': specification}}]}


def params(change, token=None, revision=None):
    return {'target': target,
            'expected_revision': context['revision'] if revision is None else revision,
            'expected_context_revision': context['context_revision'] if token is None else token,
            'change': change}


def prepare(change, ok=True, token=None, revision=None):
    return run('prepare', params(change, token, revision), ok=ok)


def query(ids):
    return run('query', {'target': target, 'expected_revision': context['revision'],
                        'ids': list(ids), 'fields': ['id', 'shape', 'kind', 'layer', 'story',
                                                     'worksheet', 'bounds', 'quantities'],
                        'limit': 100})


cancelled = prepare(create(spec))
assert run('context', target) == context
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'cw-cancelled'}, ok=False)

preview = prepare(create(spec))
elem_id = preview['resolved_references']['cw']
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'cw-create'})
context = run('context', target)
assert context['revision'] == initial['revision'] + 1
result = query([elem_id])
created = result['elements'][0]
assert created['kind'] == 'Curtain Wall' and created['shape']['kind'] == 'CurtainWall'
assert created['shape']['spec'] == spec
assert math.isclose(created['quantities']['nominal']['value'], 18.0, abs_tol=1e-8)
assert created['quantities']['material_volume_m3'] is None
assert not result['page_quantities']['complete']
assert result['page_quantities']['unknown_material_volume_ids'] == [elem_id]
bounds = created['bounds']
assert math.isclose(bounds['min'][2], base + 0.2, abs_tol=1e-8)
assert math.isclose(bounds['max'][2], base + 3.2, abs_tol=1e-8)

bad_thick = copy.deepcopy(spec)
bad_thick['panel_thickness_m'] = 0.25
prepare(create(bad_thick), ok=False)
bad_extra = copy.deepcopy(spec)
bad_extra['curved_radius'] = 5.0
prepare(create(bad_extra), ok=False)


def update(specification):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': elem_id},
            'geometry': {'type': 'curtain_wall', 'spec': specification}}]}


wrong_type = update(spec)
wrong_type['edits'][0]['geometry'] = {'type': 'line', 'start': {'x': 0, 'y': 0}, 'end': {'x': 1, 'y': 0}}
prepare(wrong_type, ok=False)

catalogue = mcp()['tools']
q = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Curtain Wall' in q['properties']['kind']['enum']

updated_spec = copy.deepcopy(spec)
updated_spec['column_count'] = 4
updated_spec['row_count'] = 3
updated_spec['height'] = 4.2
mcp_preview = mcp('prepare_native_change', params(update(updated_spec)))
mcp('commit_change', {'target': target, 'preview_id': mcp_preview['preview_id'], 'request_id': 'cw-mcp-update'})
context = run('context', target)
readback = mcp('query_model', {'target': target, 'expected_revision': context['revision'],
                               'kind': 'Curtain Wall', 'fields': ['id', 'shape', 'bounds', 'quantities'],
                               'limit': 100})
assert len(readback['elements']) == 1 and readback['elements'][0]['id'] == elem_id
assert readback['elements'][0]['shape']['spec'] == updated_spec
assert math.isclose(readback['elements'][0]['quantities']['nominal']['value'], 25.2, abs_tol=1e-8)

run('undo', {'target': target, 'request_id': 'cw-mcp-update'})
context = run('context', target)
after_undo = query([elem_id])['elements'][0]
assert after_undo['shape']['spec'] == spec
