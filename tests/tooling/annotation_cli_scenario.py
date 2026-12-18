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
            'clientInfo': {'name': 'annotation-integration', 'version': '1'}}},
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
assert worksheet is not None, 'isolated worksheet fixture was not activated'
story = context['active_story']
p = lambda x, y: {'x': x, 'y': y}
names = ['dimension', 'level_dimension', 'radial_dimension', 'angle_dimension', 'label']
kinds = dict(zip(names, ['Dimension', 'Level Dimension', 'Radial Dimension', 'Angle Dimension', 'Label']))
geometry = {
    'dimension': {'kind': 'linear', 'start': p(0, 0), 'end': p(3, 4), 'axis_degrees': 0, 'offset_m': -1},
    'level_dimension': {'kind': 'level', 'position': p(5, 0), 'elevation_m': -1.2, 'datum_m': 0.3},
    'radial_dimension': {'kind': 'radial', 'center': p(10, 0), 'radius_m': 2.5, 'angle_degrees': 30},
    'angle_dimension': {'kind': 'angular', 'center': p(15, 0), 'start_angle_degrees': 350,
                        'end_angle_degrees': 10, 'clockwise': True, 'arc_radius_m': 2},
    'label': {'kind': 'label', 'position': p(20, 1), 'anchor': p(19, 0), 'text': '独立静态标签'},
}
specs = {name: {'mode': 'static', 'geometry': value, 'text_height_m': 0.25,
                'marker_size_m': 0.08, 'length_decimals': 3, 'angle_decimals': 2}
         for name, value in geometry.items()}
style = {'line_rgb': [30, 80, 130], 'line_width_mm': 0.18}
for name in names:
    found = run('commands', {'target': target, 'query': name, 'limit': 100})
    assert name in [row['name'] for row in found['commands']], found
    description = run('describe', {**target, 'command': name})
    assert description['parameters_schema'] and 'mode=static' in description['semantics']


def create(values):
    return {'version': 1, 'creates': [{'name': name, 'story': story, 'layer': 0, 'material': 'plaster',
            'geometry': {'type': name, 'spec': copy.deepcopy(spec), 'style': copy.deepcopy(style)}} for name, spec in values.items()]}


def params(change, token=None, revision=None):
    return {'target': target, 'expected_revision': context['revision'] if revision is None else revision,
            'expected_context_revision': context['context_revision'] if token is None else token, 'change': change}


def prepare(change, ok=True, token=None, revision=None, error_code=None):
    return run('prepare', params(change, token, revision), ok=ok, error_code=error_code)


def refresh():
    global context
    context = run('context', target)


def navigate(scope, request_id):
    revision = context['revision']
    run('call', {'target': target, 'expected_revision': context['revision'], 'request_id': request_id,
                 'command_id': 'view.worksheet', 'parameters': {'worksheet': scope,
                 'expected_context_revision': context['context_revision']}}, method='invoke_workbench_command')
    refresh()
    assert context['active_worksheet'] == scope, context
    assert context['active_story'] == story, context
    assert context['revision'] == revision, context


fields = ['id', 'kind', 'shape', 'annotation', 'worksheet', 'story', 'layer', 'quantities']


def query(ids, kind=None, mcp_read=False):
    request = {'target': target, 'expected_revision': context['revision'], 'ids': list(ids),
               'fields': fields, 'limit': 100}
    if kind:
        request['kind'] = kind
    return (mcp('query_model', request) if mcp_read else run('query', request))['elements']


def check_rows(rows, values, measured, texts):
    assert len(rows) == 5, rows
    by_id = {row['id']: row for row in rows}
    for name in names:
        row = by_id[ids[name]]
        assert row['kind'] == kinds[name], row
        assert row['worksheet'] == worksheet and row['story'] == story and row['layer'] == 0
        assert row['shape']['kind'] == 'Drafting'
        assert row['shape']['spec']['geometry']['type'] == 'Annotation'
        assert row['shape']['spec']['geometry']['spec'] == values[name]
        assert row['shape']['spec']['style']['line_rgb'] == style['line_rgb']
        assert row['shape']['spec']['style']['line_width_mm'] == style['line_width_mm']
        derived = row['annotation']
        assert derived['mode'] == 'static' and derived['plan_paths'], derived
        value = measured[name]
        if value is None:
            assert derived['measurement'] is None
        else:
            assert derived['measurement']['unit'] == ('degrees' if name == 'angle_dimension' else 'metres')
            assert math.isclose(derived['measurement']['value'], value, rel_tol=1e-10, abs_tol=1e-9), derived
        assert len(derived['text_runs']) == 1
        assert derived['text_runs'][0]['text'] == texts[name], derived
        assert derived['text_runs'][0]['height'] == values[name]['text_height_m']
        assert derived['text_runs'][0]['width_factor'] == 1
        assert row['quantities']['nominal'] is None, 'annotation linework is not its measured dimension'
        assert row['quantities']['nominal_status'] == 'not_applicable_annotation'
        assert row['quantities']['annotation_measurement'] == derived['measurement']
    return by_id


initial_measure = dict(zip(names, [3, -1.5, 2.5, 340, None]))
initial_text = dict(zip(names, ['3.000 m', '-1.500 m', 'R 2.500 m', '340.00°', '独立静态标签']))
missing = params(create(specs))
missing.pop('expected_context_revision')
assert run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')['error']['code'] == 'CONTEXT_REQUIRED'
missing['expected_context_revision'] = None
assert run('prepare', missing, ok=False, error_code='CONTEXT_REQUIRED')['error']['code'] == 'CONTEXT_REQUIRED'
assert prepare(create(specs), ok=False, token='stale-context', error_code='CONTEXT_CONFLICT')['error']['code'] == 'CONTEXT_CONFLICT'
cancelled = prepare(create(specs))
assert set(cancelled['resolved_references']) == set(names)
assert run('context', target) == context
assert query(cancelled['resolved_references'].values()) == []
assert run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})['status'] == 'cancelled'
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'annotation-cancelled'}, ok=False, error_code='PREVIEW_NOT_FOUND')
assert run('context', target) == context
assert query(cancelled['resolved_references'].values()) == []

# Model revision stays fixed while scope changes; a prepared annotation must stay bound to its original scope.
preview = prepare(create(specs))
old_scope_token = context['context_revision']
navigate(None, 'annotation-leave-scope')
assert context['revision'] == initial['revision']
assert context['context_revision'] != old_scope_token
refused = run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'annotation-stale-scope'}, ok=False, error_code='REVISION_CONFLICT')
assert refused['error']['code'] == 'REVISION_CONFLICT', refused
assert run('cancel', {'target': target, 'preview_id': preview['preview_id']})['status'] == 'cancelled'
navigate(worksheet, 'annotation-restore-scope')
preview = prepare(create(specs))
ids = preview['resolved_references']
assert set(ids) == set(names)
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'annotation-create'})
refresh()
created = check_rows(query(ids.values()), specs, initial_measure, initial_text)
# Independent coordinates: true projection is 3m although the source diagonal is 5m.
paths = created[ids['dimension']]['annotation']['plan_paths']
assert [p(0, -1), p(3, -1)] in paths, paths
radial = created[ids['radial_dimension']]['annotation']['plan_paths'][0]
assert radial[0] == p(10, 0)
assert math.isclose(radial[1]['x'], 10 + 2.5 * math.cos(math.radians(30)), abs_tol=1e-9)
assert math.isclose(radial[1]['y'], 1.25, abs_tol=1e-9)
assert [p(19, 0), p(20, 1)] in created[ids['label']]['annotation']['plan_paths']
for name in names:
    assert query(ids.values(), kind=kinds[name]) == [created[ids[name]]]

for name, field, value in [('dimension', 'end', p(0, 4)), ('radial_dimension', 'radius_m', 0),
                         ('angle_dimension', 'end_angle_degrees', 350), ('label', 'text', '   ')]:
    bad = copy.deepcopy(specs)
    bad[name]['geometry'][field] = value
    prepare(create(bad), ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['geometry']['text_override'] = '99m'
prepare(bad, ok=False, error_code='INVALID_REQUEST')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['geometry'] = copy.deepcopy(geometry['level_dimension'])
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
bad = create(specs)
bad['creates'][0]['geometry']['spec']['mode'] = 'associative'
# Associative is now implemented: a source-less associative spec is a native
# command validation failure, not an unknown-mode wire error.
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
assert {row['id']: row for row in query(ids.values())} == created


def update(values):
    # Deliberately omit style: existing pens must survive complete spec replacement.
    return {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': ids[name]},
            'geometry': {'type': name, 'spec': copy.deepcopy(spec)}} for name, spec in values.items()]}


cli_specs = copy.deepcopy(specs)
cli_specs['dimension']['geometry']['axis_degrees'] = 90
cli_specs['level_dimension']['geometry']['elevation_m'] = 2.3
cli_specs['radial_dimension']['geometry']['radius_m'] = 4.5
cli_specs['angle_dimension']['geometry']['clockwise'] = False
cli_specs['label']['geometry']['text'] = 'CLI 完整更新标签'
assert prepare(update(cli_specs), ok=False, revision=initial['revision'], error_code='REVISION_CONFLICT')['error']['code'] == 'REVISION_CONFLICT'
assert prepare(update(cli_specs), ok=False, token=initial['context_revision'], error_code='CONTEXT_CONFLICT')['error']['code'] == 'CONTEXT_CONFLICT'
bad = update(cli_specs)
bad['edits'][0]['geometry'] = {'type': 'level_dimension', 'spec': cli_specs['level_dimension']}
prepare(bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
first = prepare(update(cli_specs))
stale_specs = copy.deepcopy(cli_specs)
stale_specs['label']['geometry']['text'] = '另一份尚未提交的旧草案'
stale = prepare(update(stale_specs))
assert {row['id']: row for row in query(ids.values())} == created
run('commit', {'target': target, 'preview_id': first['preview_id'], 'request_id': 'annotation-cli-update'})
refresh()
cli_updated = check_rows(query(ids.values()), cli_specs, dict(zip(names, [4, 2, 4.5, 20, None])),
           dict(zip(names, ['4.000 m', '+2.000 m', 'R 4.500 m', '20.00°', 'CLI 完整更新标签'])))
run('commit', {'target': target, 'preview_id': stale['preview_id'], 'request_id': 'annotation-old-preview'}, ok=False, error_code='REVISION_CONFLICT')
assert {row['id']: row for row in query(ids.values())} == cli_updated
assert run('cancel', {'target': target, 'preview_id': stale['preview_id']})['status'] == 'cancelled'
assert {row['id']: row for row in query(ids.values())} == cli_updated
assert run('operation', {'target': target, 'request_id': 'annotation-cli-update'})['status'] == 'committed'
assert run('undo', {'target': target, 'request_id': 'annotation-cli-update'})['status'] == 'undone'
refresh()
assert {row['id']: row for row in query(ids.values())} == created

catalogue = mcp()['tools']
schema = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
assert set(kinds.values()) <= set(schema['properties']['kind']['enum'])
assert {'annotation', 'worksheet'} <= set(schema['properties']['fields']['items']['enum'])
for name in names:
    assert mcp('describe_command', {**target, 'command': name})['name'] == name
mcp_specs = copy.deepcopy(specs)
mcp_specs['dimension']['geometry']['axis_degrees'] = math.degrees(math.atan2(4, 3))
mcp_specs['level_dimension']['geometry']['elevation_m'] = -2.2
mcp_specs['radial_dimension']['geometry']['radius_m'] = 6.5
mcp_specs['angle_dimension']['geometry'].update(start_angle_degrees=10, end_angle_degrees=350, clockwise=False)
mcp_specs['label']['geometry']['text'] = 'MCP 标签已更新'
request = params(update(mcp_specs))
bad = copy.deepcopy(request)
bad['change']['edits'][0]['geometry']['spec']['text_height_m'] = 0
mcp('prepare_native_change', bad, ok=False, error_code='INVALID_NATIVE_COMMAND')
preview = mcp('prepare_native_change', request)
assert {row['id']: row for row in query(ids.values())} == created
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'annotation-mcp-update'})
refresh()
read = query(ids.values(), mcp_read=True)
check_rows(read, mcp_specs, dict(zip(names, [5, -2.5, 6.5, 340, None])),
           dict(zip(names, ['5.000 m', '-2.500 m', 'R 6.500 m', '340.00°', 'MCP 标签已更新'])))
assert read == query(ids.values()), 'CLI/MCP do not independently read the same annotations'
assert mcp('get_operation', {'target': target, 'request_id': 'annotation-mcp-update'})['status'] == 'committed'
assert mcp('undo_operation', {'target': target, 'request_id': 'annotation-mcp-update'})['status'] == 'undone'
refresh()
assert {row['id']: row for row in query(ids.values())} == created
(folder / '场景结果.json').write_text(json.dumps({'ids': ids, 'mcp_specs': mcp_specs}, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'pass', 'ids': ids, 'calls': len(log), 'shared_cli_mcp_host': True}, ensure_ascii=False))
