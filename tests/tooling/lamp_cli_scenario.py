"""Real CLI and stdio MCP processes for Lamp; no fake endpoint or second project state."""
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
            'clientInfo': {'name': 'lamp-integration', 'version': '1'}}},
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
    'position': {'x': 2.0, 'y': 3.0, 'z': 2.2},
    'rotation_degrees': 0.0,
    'fixture': {
        'kind': 'round_pendant',
        'diameter_m': 0.4,
        'body_height_m': 0.2,
        'suspension_m': 0.6,
        'stem_diameter_m': 0.02,
        'canopy_diameter_m': 0.12,
        'canopy_height_m': 0.03,
    },
    'light_rgb': [255, 244, 229],
    'luminous_flux_lm': 800.0,
    'is_on': True,
}

found = run('commands', {'target': target, 'query': 'lamp', 'limit': 100})
assert 'lamp' in [item['name'] for item in found['commands']], found
description = run('describe', {**target, 'command': 'lamp'})
assert description['name'] == 'lamp' and description['parameters_schema']


def create(specification):
    return {'version': 1, 'creates': [{'name': 'lamp', 'story': story, 'layer': 0,
            'material': 'plaster', 'geometry': {'type': 'lamp', 'spec': specification}}]}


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
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'lamp-cancelled'}, ok=False)

preview = prepare(create(spec))
elem_id = preview['resolved_references']['lamp']
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'lamp-create'})
context = run('context', target)
assert context['revision'] == initial['revision'] + 1
result = query([elem_id])
created = result['elements'][0]
assert created['kind'] == 'Lamp' and created['shape']['kind'] == 'Lamp'
assert created['shape']['spec'] == spec
assert created['quantities']['material_volume_m3'] is None
assert not result['page_quantities']['complete']
assert result['page_quantities']['unknown_material_volume_ids'] == [elem_id]
bounds = created['bounds']
assert math.isclose(bounds['min'][2], base + 2.2, abs_tol=1e-8)
assert math.isclose(bounds['max'][2], base + 2.2 + 0.2 + 0.6 + 0.03, abs_tol=1e-8)

bad_flux = copy.deepcopy(spec)
bad_flux['luminous_flux_lm'] = -10.0
prepare(create(bad_flux), ok=False)
bad_extra = copy.deepcopy(spec)
bad_extra['illuminance_lux'] = 300.0
prepare(create(bad_extra), ok=False)


def update(specification):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': elem_id},
            'geometry': {'type': 'lamp', 'spec': specification}}]}


wrong_type = update(spec)
wrong_type['edits'][0]['geometry'] = {'type': 'line', 'start': {'x': 0, 'y': 0}, 'end': {'x': 1, 'y': 0}}
prepare(wrong_type, ok=False)

catalogue = mcp()['tools']
q = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Lamp' in q['properties']['kind']['enum']
assert mcp('describe_command', {**target, 'command': 'lamp'}) == description

mcp_spec = {
    'position': {'x': 4.0, 'y': 5.0, 'z': 2.5},
    'rotation_degrees': 90.0,
    'fixture': {
        'kind': 'linear_pendant',
        'length_m': 1.8,
        'width_m': 0.25,
        'body_height_m': 0.16,
        'suspension_m': 0.7,
        'stem_diameter_m': 0.02,
        'canopy_diameter_m': 0.12,
        'canopy_height_m': 0.03,
    },
    'light_rgb': [255, 200, 150],
    'luminous_flux_lm': 1800.0,
    'is_on': False,
}
preview = mcp('prepare_native_change', params(update(mcp_spec)))
assert query([elem_id])['elements'] == [created]
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'lamp-mcp-update'})
context = run('context', target)
updated = query([elem_id])['elements'][0]
assert updated['shape']['spec'] == mcp_spec
mcp('undo_operation', {'target': target, 'request_id': 'lamp-mcp-update'})
context = run('context', target)
assert query([elem_id])['elements'] == [created]
