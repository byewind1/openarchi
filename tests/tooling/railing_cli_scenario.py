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
            'clientInfo': {'name': 'railing-integration', 'version': '1'}}},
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
assert context['active_worksheet'] is None
story = context['active_story']
base = next(row['elevation'] for row in context['stories'] if row['id'] == story)
p = lambda x, y: {'x': x, 'y': y}
spec = {'start': p(10, 20), 'end': p(14, 20), 'bottom_offset': 0.2,
        'height': 1.1, 'post_spacing': 1.5, 'post_width': 0.06, 'post_depth': 0.08,
        'rail_width': 0.04, 'rail_height': 0.05, 'rail_top_heights': []}
found = run('commands', {'target': target, 'query': 'railing', 'limit': 100})
assert 'railing' in [item['name'] for item in found['commands']], found
description = run('describe', {**target, 'command': 'railing'})
assert description['name'] == 'railing' and description['parameters_schema']


def create(specification):
    return {'version': 1, 'creates': [{'name': 'railing', 'story': story, 'layer': 0,
            'material': 'timber', 'geometry': {'type': 'railing', 'spec': specification}}]}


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


def check_row(row, expected):
    assert row['kind'] == 'Railing' and row['shape']['kind'] == 'Railing', row
    assert row['shape']['spec'] == expected, row
    assert row['story'] == story and row['layer'] == 0 and row['worksheet'] is None
    assert row['quantities']['nominal'] == {'unit': 'length_m', 'value': 4}, row
    assert row['quantities']['material_volume_m3'] is None, 'overlapping members are not a net volume'
    bounds = row['bounds']
    want_min = [10 - expected['post_depth'] / 2, 20 - max(expected['post_width'], expected['rail_width']) / 2,
                base + expected['bottom_offset']]
    want_max = [14 + expected['post_depth'] / 2, 20 + max(expected['post_width'], expected['rail_width']) / 2,
                base + expected['bottom_offset'] + expected['height']]
    for actual, wanted in zip(bounds['min'] + bounds['max'], want_min + want_max):
        assert math.isclose(actual, wanted, rel_tol=1e-10, abs_tol=1e-8), (bounds, want_min, want_max)


missing = params(create(spec))
missing.pop('expected_context_revision')
run('prepare', missing, ok=False)
prepare(create(spec), ok=False, token='stale-scope-token')
cancelled = prepare(create(spec))
assert run('context', target) == context, 'prepare consumed model/ID/history'
id = cancelled['resolved_references']['railing']
assert query([id])['elements'] == []
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'railing-cancelled'}, ok=False)
preview = prepare(create(spec))
id = preview['resolved_references']['railing']
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'railing-create'})
context = run('context', target)
assert context['revision'] == initial['revision'] + 1
result = query([id])
created = result['elements'][0]
check_row(created, spec)
assert not result['page_quantities']['complete'], 'unknown Railing material volume cannot be complete zero'
assert result['page_quantities']['material_volume_m3'] is None
assert result['page_quantities']['unknown_material_volume_ids'] == [id]

for field, value in [('height', 0), ('rail_height', 2), ('post_spacing', 0),
                     ('post_width', -1), ('post_depth', 0.001), ('rail_top_heights', [2])]:
    invalid = copy.deepcopy(spec)
    invalid[field] = value
    prepare(create(invalid), ok=False)
invalid = copy.deepcopy(spec)
invalid['end'] = p(2000, 20)
invalid['post_spacing'] = 0.01
prepare(create(invalid), ok=False)
invalid = copy.deepcopy(spec)
invalid['unknown'] = True
prepare(create(invalid), ok=False)
assert query([id])['elements'] == [created], 'rejected candidates changed Railing'


def update(specification):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': id},
            'geometry': {'type': 'railing', 'spec': specification}}]}


cli_spec = {**spec, 'height': 1.5, 'post_spacing': 0.8, 'rail_top_heights': [0.45, 0.9]}
prepare(update(cli_spec), ok=False, revision=initial['revision'])
prepare(update(cli_spec), ok=False, token=initial['context_revision'])
wrong_type = update(cli_spec)
wrong_type['edits'][0]['geometry'] = {'type': 'polyline', 'points': [p(10, 20), p(14, 20)]}
prepare(wrong_type, ok=False)
preview = prepare(update(cli_spec))
assert query([id])['elements'] == [created]
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'railing-cli-update'})
context = run('context', target)
check_row(query([id])['elements'][0], cli_spec)
assert run('operation', {'target': target, 'request_id': 'railing-cli-update'})['status'] == 'committed'
run('undo', {'target': target, 'request_id': 'railing-cli-update'})
context = run('context', target)
assert query([id])['elements'] == [created]

catalogue = mcp()['tools']
q = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Railing' in q['properties']['kind']['enum']
assert mcp('describe_command', {**target, 'command': 'railing'}) == description
mcp_spec = {**spec, 'height': 1.8, 'post_spacing': 0.6, 'rail_top_heights': [0.6, 1.2]}
request = params(update(mcp_spec))
bad = copy.deepcopy(request)
bad['change']['edits'][0]['geometry']['spec']['height'] = -1
mcp('prepare_native_change', bad, ok=False)
preview = mcp('prepare_native_change', request)
assert query([id])['elements'] == [created]
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'railing-mcp-update'})
context = run('context', target)
changed = query([id])['elements'][0]
check_row(changed, mcp_spec)
read = mcp('query_model', {'target': target, 'expected_revision': context['revision'], 'ids': [id],
                         'kind': 'Railing', 'fields': ['id', 'shape', 'kind', 'layer', 'story',
                                                     'worksheet', 'bounds', 'quantities'], 'limit': 1})
assert read['elements'] == [changed]
assert mcp('get_operation', {'target': target, 'request_id': 'railing-mcp-update'})['status'] == 'committed'
mcp('undo_operation', {'target': target, 'request_id': 'railing-mcp-update'})
context = run('context', target)
assert query([id])['elements'] == [created]
print(json.dumps({'status': 'pass', 'id': id, 'calls': len(log), 'shared_cli_mcp_host': True}, ensure_ascii=False))
