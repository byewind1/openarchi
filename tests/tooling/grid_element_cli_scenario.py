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
            'clientInfo': {'name': 'grid-element-integration', 'version': '1'}}},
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
worksheet, story = context['active_worksheet'], context['active_story']
assert worksheet is not None
p = lambda x, y: {'x': x, 'y': y}
names = ['both', 'start', 'end', 'neither']
specs = {name: {'start': p(0, i*6), 'end': p(3, i*6+4), 'label': 'A',
               'marker_start': start, 'marker_end': end, 'radius_m': 0.5,
               'text_height_m': 0.25, 'line_pattern': 'solid'}
         for i, (name, start, end) in enumerate(zip(names, [True, True, False, False],
                                                   [True, False, True, False]))}
style = {'line_rgb': [30, 80, 130], 'line_width_mm': 0.18}
found = run('commands', {'target': target, 'query': 'grid_element', 'limit': 100})
assert 'grid_element' in [row['name'] for row in found['commands']]
description = run('describe', {**target, 'command': 'grid_element'})
assert description['parameters_schema'] and 'Duplicate labels are allowed' in description['semantics']
assert description['units']['radius_m'] == 'model m'


def create(values):
    return {'version': 1, 'creates': [{'name': name, 'story': story, 'layer': 0, 'material': 'plaster',
            'geometry': {'type': 'grid_element', 'spec': copy.deepcopy(value), 'style': copy.deepcopy(style)}}
            for name, value in values.items()]}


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
               'kind': 'Grid Element', 'fields': ['id', 'kind', 'shape', 'grid_element', 'worksheet',
               'story', 'layer', 'quantities'], 'limit': 100}
    return (mcp('query_model', request) if mcp_read else run('query', request))['elements']


def close(a, b):
    assert math.isclose(a, b, rel_tol=1e-10, abs_tol=1e-9), (a, b)


def point_close(a, b):
    close(a['x'], b['x'])
    close(a['y'], b['y'])


def check(rows, expected):
    assert len(rows) == 4, rows
    by_id = {row['id']: row for row in rows}
    for name, spec in expected.items():
        row = by_id[ids[name]]
        assert row['kind'] == 'Grid Element'
        assert row['worksheet'] == worksheet and row['story'] == story and row['layer'] == 0
        shape = row['shape']
        assert shape['kind'] == 'Drafting' and shape['spec']['geometry']['type'] == 'GridElement'
        assert shape['spec']['geometry']['spec'] == spec
        assert shape['spec']['style']['line_rgb'] == style['line_rgb']
        assert shape['spec']['style']['line_width_mm'] == style['line_width_mm']
        start, end, radius = spec['start'], spec['end'], spec['radius_m']
        dx, dy = end['x']-start['x'], end['y']-start['y']
        length = math.hypot(dx, dy)
        count = int(spec['marker_start']) + int(spec['marker_end'])
        a = p(start['x'] + (radius*dx/length if spec['marker_start'] else 0),
              start['y'] + (radius*dy/length if spec['marker_start'] else 0))
        b = p(end['x'] - (radius*dx/length if spec['marker_end'] else 0),
              end['y'] - (radius*dy/length if spec['marker_end'] else 0))
        derived = row['grid_element']
        close(derived['baseline_length_m'], length)
        close(derived['visible_axis_length_m'], length-count*radius)
        assert derived['visible_marker_count'] == count
        assert len(derived['plan_paths']) == 1+count
        point_close(derived['plan_paths'][0][0], a)
        point_close(derived['plan_paths'][0][1], b)
        centres = ([start] if spec['marker_start'] else []) + ([end] if spec['marker_end'] else [])
        assert derived['labels'] == [{'center': center, 'text': spec['label'], 'height': spec['text_height_m']}
                                     for center in centres]
        for path, center in zip(derived['plan_paths'][1:], centres):
            assert 17 <= len(path) <= 1025 and path[0] == path[-1]
            for first, second in zip(path, path[1:]):
                close(math.hypot(first['x']-center['x'], first['y']-center['y']), radius)
                mid = p((first['x']+second['x'])/2, (first['y']+second['y'])/2)
                sagitta = radius - math.hypot(mid['x']-center['x'], mid['y']-center['y'])
                assert -1e-9 <= sagitta <= 0.001000001
        # Axis quantity excludes marker circumferences and enabled-end inset.
        assert row['quantities']['nominal']['unit'] == 'length_m'
        close(row['quantities']['nominal']['value'], length)
    return by_id


missing = params(create(specs))
missing.pop('expected_context_revision')
run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')
missing['expected_context_revision'] = None
run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')
prepare(create(specs), token='stale', ok=False, error_code='CONTEXT_CONFLICT')
preview = prepare(create(specs))
assert run('context', target) == context
assert query(preview['resolved_references'].values()) == []
assert run('cancel', {'target': target, 'preview_id': preview['preview_id']})['status'] == 'cancelled'
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'grid-cancelled'},
    ok=False, error_code='PREVIEW_NOT_FOUND')
preview = prepare(create(specs))
token = context['context_revision']
navigate(None, 'grid-leave')
assert context['context_revision'] != token
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'grid-stale-scope'},
    ok=False, error_code='REVISION_CONFLICT')
prepare(create(specs), token=token, ok=False, error_code='CONTEXT_CONFLICT')
run('cancel', {'target': target, 'preview_id': preview['preview_id']})
navigate(worksheet, 'grid-return')
preview = prepare(create(specs))
ids = preview['resolved_references']
assert set(ids) == set(names) and len(set(ids.values())) == 4
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'grid-create'})
refresh()
created = check(query(ids.values()), specs)
assert {row['shape']['spec']['geometry']['spec']['label'] for row in created.values()} == {'A'}

for field, value in [('label', ' '), ('label', 'A\nB'), ('label', 'A\u2028B'), ('label', '轴'*33),
                     ('radius_m', 0), ('radius_m', 2.5), ('text_height_m', 101),
                     ('end', p(0.6, 0)), ('start', p(100000, 0))]:
    bad = copy.deepcopy(specs)
    bad['both'][field] = value
    prepare(create(bad), ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['auto_number'] = True
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['line_pattern'] = 'dash_dot'
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['start']['z'] = 2
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(specs)
bad['creates'][0]['geometry']['style']['fill_rgb'] = [1, 2, 3]
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
assert {row['id']: row for row in query(ids.values())} == created


def update(values):
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': ids[name]},
            'geometry': {'type': 'grid_element', 'spec': copy.deepcopy(spec)}} for name, spec in values.items()]}


cli_specs = copy.deepcopy(specs)
for name, label in zip(names, ['WWW', '轴1', '1', '隐藏文字']):
    cli_specs[name]['label'] = label
    cli_specs[name]['marker_start'] = not specs[name]['marker_start']
    cli_specs[name]['marker_end'] = not specs[name]['marker_end']
    cli_specs[name]['radius_m'] = 0.4
prepare(update(cli_specs), revision=initial['revision'], ok=False, error_code='REVISION_CONFLICT')
prepare(update(cli_specs), token=initial['context_revision'], ok=False, error_code='CONTEXT_CONFLICT')
bad = update(cli_specs)
bad['edits'][0]['geometry'] = {'type': 'line', 'start': p(0, 0), 'end': p(3, 0)}
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
first = prepare(update(cli_specs))
stale_specs = copy.deepcopy(specs)
stale_specs['both']['label'] = '旧预览'
stale = prepare(update(stale_specs))
assert {row['id']: row for row in query(ids.values())} == created
run('commit', {'target': target, 'preview_id': first['preview_id'], 'request_id': 'grid-cli-update'})
refresh()
updated = check(query(ids.values()), cli_specs)
run('commit', {'target': target, 'preview_id': stale['preview_id'], 'request_id': 'grid-old-preview'},
    ok=False, error_code='REVISION_CONFLICT')
assert {row['id']: row for row in query(ids.values())} == updated
run('cancel', {'target': target, 'preview_id': stale['preview_id']})
assert run('operation', {'target': target, 'request_id': 'grid-cli-update'})['status'] == 'committed'
assert run('undo', {'target': target, 'request_id': 'grid-cli-update'})['status'] == 'undone'
refresh()
assert {row['id']: row for row in query(ids.values())} == created

catalogue = mcp()['tools']
schema = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert 'Grid Element' in schema['properties']['kind']['enum']
assert {'grid_element', 'worksheet'} <= set(schema['properties']['fields']['items']['enum'])
assert mcp('describe_command', {**target, 'command': 'grid_element'})['name'] == 'grid_element'
mcp_specs = copy.deepcopy(specs)
for i, name in enumerate(names):
    mcp_specs[name].update(start=p(10, 5+i*6), end=p(16, 13+i*6), label='轴2',
                           marker_start=True, marker_end=True, radius_m=0.6, text_height_m=0.3)
request = params(update(mcp_specs))
bad = copy.deepcopy(request)
bad['change']['edits'][0]['geometry']['spec']['label'] = ''
mcp('prepare_native_change', bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
preview = mcp('prepare_native_change', request)
assert {row['id']: row for row in query(ids.values())} == created
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'grid-mcp-update'})
refresh()
read = query(ids.values(), mcp_read=True)
check(read, mcp_specs)
assert read == query(ids.values())
assert mcp('get_operation', {'target': target, 'request_id': 'grid-mcp-update'})['status'] == 'committed'
assert mcp('undo_operation', {'target': target, 'request_id': 'grid-mcp-update'})['status'] == 'undone'
refresh()
assert {row['id']: row for row in query(ids.values())} == created
(folder / '场景结果.json').write_text(json.dumps({'ids': ids, 'mcp_specs': mcp_specs}, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'pass', 'ids': ids, 'calls': len(log), 'shared_cli_mcp_host': True}, ensure_ascii=False))
