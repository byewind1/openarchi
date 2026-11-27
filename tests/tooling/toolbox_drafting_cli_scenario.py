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
            'clientInfo': {'name': 'toolbox-integration', 'version': '1'}}},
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
story = context['active_story']
layer = 0  # The protected native Archicad layer cannot be hidden or locked.
assert any(row['id'] == layer for row in context['layers']['layers'])
p = lambda x, y: {'x': x, 'y': y}
style = {'line_rgb': [31, 81, 131], 'line_width_mm': 0.35}
geometries = {
    'text': {'position': p(1, 2), 'text': 'Agent 文字', 'height': 0.4,
             'angle_degrees': 30, 'width_factor': 1.25, 'style': style},
    'line': {'start': p(0, 0), 'end': p(4, 3), 'style': style},
    'arc': {'center': p(10, 10), 'radius': 2, 'start_angle_degrees': 0,
            'sweep_degrees': 90, 'style': style},
    'circle': {'center': p(20, 10), 'radius': 3, 'style': style},
    'fill': {'outline': [p(0, 10), p(8, 10), p(8, 16), p(0, 16)],
             'holes': [[p(2, 12), p(3, 12), p(3, 13), p(2, 13)]],
             'style': {**style, 'fill_rgb': [161, 181, 201]}},
    'hotspot': {'position': p(30, 10), 'style': style},
}
for name in geometries:
    found = run('commands', {'target': target, 'query': name, 'limit': 100})
    assert name in [item['name'] for item in found['commands']], found
    description = run('describe', {**target, 'command': name})
    assert description['name'] == name and description['parameters_schema'], description


def create_batch():
    return {'version': 1, 'creates': [
        {'name': name, 'story': story, 'layer': layer, 'material': 'plaster',
         'geometry': {'type': name, **parameters}}
        for name, parameters in geometries.items()]}


def prepare(change, ok=True, revision=None):
    return run('prepare', {'target': target,
                          'expected_revision': context['revision'] if revision is None else revision,
                          'expected_context_revision': context['context_revision'],
                          'change': change}, ok=ok)


def query(ids):
    return run('query', {'target': target, 'expected_revision': context['revision'],
                        'ids': list(ids), 'fields': ['id', 'shape', 'kind', 'layer', 'story'],
                        'limit': 100})['elements']


run('prepare', {'target': target, 'expected_revision': context['revision'],
                'change': create_batch()}, ok=False)
cancelled = prepare(create_batch())
assert run('context', target) == context, 'prepare mutated context/model/history'
ids = cancelled['resolved_references']
assert query(ids.values()) == [], 'prepare allocated real elements'
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'],
               'request_id': 'toolbox-cancelled'}, ok=False)
preview = prepare(create_batch())
ids = preview['resolved_references']
assert set(ids) == set(geometries)
run('commit', {'target': target, 'preview_id': preview['preview_id'],
               'request_id': 'toolbox-create'})
old_context = context
context = run('context', target)
assert context['revision'] == old_context['revision'] + 1
created = {row['id']: row for row in query(ids.values())}
assert len(created) == 6
for row in created.values():
    assert row['shape']['kind'] == 'Drafting'
    assert row['story'] == story and row['layer'] == layer
    assert row['shape']['spec'].get('source_identity') is None
    assert row['shape']['spec']['style']['line_rgb'] == style['line_rgb']


def geometry(name):
    return created[ids[name]]['shape']['spec']['geometry']


assert geometry('text') == {'type': 'Text', 'position': p(1, 2), 'text': 'Agent 文字',
                            'height': 0.4, 'angle_degrees': 30, 'width_factor': 1.25}
assert geometry('line')['points'] == [p(0, 0), p(4, 3)]
arc = geometry('arc')
assert math.isclose(arc['points'][0]['x'], 12) and math.isclose(arc['points'][0]['y'], 10)
assert math.isclose(arc['points'][-1]['x'], 10) and math.isclose(arc['points'][-1]['y'], 12)
assert arc['arcs'][0] == {'radius': 2, 'clockwise': False, 'large_arc': False}
circle = geometry('circle')
assert len(circle['points']) == 5 and circle['points'][0] == circle['points'][-1]
assert len(circle['arcs']) == 4 and all(a['radius'] == 3 for a in circle['arcs'])
assert geometry('fill')['rings'] == [geometries['fill']['outline'], *geometries['fill']['holes']]
assert geometry('hotspot') == {'type': 'Point', 'position': p(30, 10)}

invalid = create_batch()
invalid['creates'][0]['geometry']['height'] = 0
prepare(invalid, ok=False)
invalid = create_batch()
invalid['creates'][2]['geometry']['sweep_degrees'] = 360
prepare(invalid, ok=False)
invalid = create_batch()
invalid['creates'][3]['geometry']['radius'] = -1
prepare(invalid, ok=False)
invalid = create_batch()
invalid['creates'][0]['geometry']['unknown_parameter'] = True
prepare(invalid, ok=False)
assert {row['id']: row for row in query(ids.values())} == created


def edit_text(content, height):
    parameters = {k: v for k, v in geometries['text'].items() if k != 'style'}
    return {'version': 1, 'edits': [{'operation': 'update',
        'target': {'kind': 'existing', 'value': ids['text']},
        'geometry': {'type': 'text', **parameters, 'text': content, 'height': height}}]}


update = edit_text('CLI 已更新', 0.6)
prepare(update, ok=False, revision=old_context['revision'])
wrong_type = copy.deepcopy(update)
wrong_type['edits'][0]['geometry'] = {'type': 'hotspot', **geometries['hotspot']}
prepare(wrong_type, ok=False)
preview = prepare(update)
assert {row['id']: row for row in query(ids.values())} == created
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'toolbox-cli-update'})
context = run('context', target)
changed = query([ids['text']])[0]['shape']['spec']
assert changed['geometry']['text'] == 'CLI 已更新' and changed['geometry']['height'] == 0.6
assert changed['style'] == created[ids['text']]['shape']['spec']['style'], 'omitted style lost existing values'
assert run('operation', {'target': target, 'request_id': 'toolbox-cli-update'})['status'] == 'committed'
run('undo', {'target': target, 'request_id': 'toolbox-cli-update'})
context = run('context', target)
assert {row['id']: row for row in query(ids.values())} == created

native_schema = run('schema')
assert native_schema.get('schema'), native_schema
tools = mcp()['tools']
names = {tool['name'] for tool in tools}
assert {'describe_command', 'prepare_native_change', 'commit_change', 'query_model', 'undo_operation'} <= names
query_schema = next(tool['inputSchema'] for tool in tools if tool['name'] == 'query_model')
assert 'Drafting primitive' in query_schema['properties']['kind']['enum']
filtered = mcp('query_model', {'target': target, 'expected_revision': context['revision'],
                             'kind': 'Drafting primitive', 'ids': list(ids.values()),
                             'fields': ['id', 'shape', 'kind', 'layer', 'story'], 'limit': 100})
assert {row['id']: row for row in filtered['elements']} == created
description = mcp('describe_command', {**target, 'command': 'text'})
assert description == run('describe', {**target, 'command': 'text'})
mcp_context = mcp('get_context', target)
assert mcp_context == context
params = {'target': target, 'expected_revision': context['revision'],
          'expected_context_revision': context['context_revision'],
          'change': edit_text('MCP 已更新', 0.8)}
bad = copy.deepcopy(params)
bad['change']['edits'][0]['geometry']['height'] = -1
mcp('prepare_native_change', bad, ok=False)
preview = mcp('prepare_native_change', params)
assert {row['id']: row for row in query(ids.values())} == created
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'],
                      'request_id': 'toolbox-mcp-update'})
context = run('context', target)
request = {'target': target, 'expected_revision': context['revision'], 'ids': [ids['text']],
           'fields': ['id', 'shape', 'kind', 'layer', 'story'], 'limit': 1}
assert mcp('query_model', request)['elements'] == query([ids['text']])
assert query([ids['text']])[0]['shape']['spec']['geometry']['text'] == 'MCP 已更新'
mcp('undo_operation', {'target': target, 'request_id': 'toolbox-mcp-update'})
context = run('context', target)
assert {row['id']: row for row in query(ids.values())} == created
print(json.dumps({'status': 'pass', 'ids': ids, 'commands': len(log),
                  'cli_and_mcp_same_host': True}, ensure_ascii=False))
