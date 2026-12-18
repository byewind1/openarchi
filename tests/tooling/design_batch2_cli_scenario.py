"""Real CLI and stdio MCP processes for Batch 2 Design tools against ApplicationHost."""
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
            'clientInfo': {'name': 'design-batch2-integration', 'version': '1'}}},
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

# 1. Verify commands discovery and describe for all 6 tools
for cmd_name in ['void_opening', 'wall_end', 'corner_window', 'skylight', 'mesh', 'shell']:
    found = run('commands', {'target': target, 'query': cmd_name, 'limit': 100})
    assert cmd_name in [item['name'] for item in found['commands']], found
    desc = run('describe', {**target, 'command': cmd_name})
    assert desc['name'] == cmd_name and desc['parameters_schema'], desc

# 2. Verify MCP query_model kind enum exposes all 6 kinds
catalogue = mcp()['tools']
q_schema = next(tool['inputSchema'] for tool in catalogue if tool['name'] == 'query_model')
for kind_name in ['Void Opening', 'Wall End', 'Corner-Window', 'Skylight', 'Mesh', 'Shell']:
    assert kind_name in q_schema['properties']['kind']['enum'], kind_name

# 3. Prepare + Cancel inert check
void_spec = {
    'position': [1.0, 2.0, 1.2],
    'rotation_degrees': 0.0,
    'extrusion_length_m': 0.5,
    'orientation': 'horizontal',
    'profile': {'kind': 'rectangular', 'width_m': 0.8, 'height_m': 0.8},
}
wall_end_spec = {
    'side': 'end',
    'position': {'x': 5.0, 'y': 0.0},
    'angle_degrees': 0.0,
    'extension_m': 0.3,
    'width_m': 0.3,
    'height_m': 3.0,
    'bottom_offset': 0.0,
    'profile': 'chamfered',
}
corner_window_spec = {
    'corner': {'x': 10.0, 'y': 0.0},
    'wing1_angle_degrees': 0.0,
    'wing2_angle_degrees': 90.0,
    'wing1_length_m': 1.5,
    'wing2_length_m': 1.5,
    'height_m': 1.5,
    'sill_height_m': 0.9,
    'frame_width_m': 0.06,
    'frame_depth_m': 0.14,
    'glass_thickness_m': 0.02,
    'corner_post': True,
}
skylight_spec = {
    'center': {'x': 0.0, 'y': 10.0},
    'width_m': 1.2,
    'length_m': 1.5,
    'frame_width_m': 0.08,
    'frame_depth_m': 0.14,
    'glass_thickness_m': 0.024,
    'azimuth_degrees': 90.0,
    'pitch_degrees': 25.0,
    'elevation_offset_m': 3.0,
}
mesh_spec = {
    'boundary': [[0.0, 0.0, 0.0], [10.0, 0.0, 0.5], [10.0, 8.0, 1.2], [0.0, 8.0, 0.3]],
    'skirt_depth_m': 1.0,
}
shell_spec = {
    'origin': [15.0, 5.0, 2.0],
    'rotation_degrees': 0.0,
    'thickness_m': 0.18,
    'geometry': {
        'method': 'extruded',
        'profile': [[-3.0, 0.0], [-1.5, 2.0], [0.0, 2.5], [1.5, 2.0], [3.0, 0.0]],
        'extrusion_length_m': 6.0,
    },
}

batch_create = {
    'version': 1,
    'creates': [
        {'name': 'vo', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'void_opening', 'spec': void_spec}},
        {'name': 'we', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'wall_end', 'spec': wall_end_spec}},
        {'name': 'cw', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'corner_window', 'spec': corner_window_spec}},
        {'name': 'sk', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'skylight', 'spec': skylight_spec}},
        {'name': 'ms', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'mesh', 'spec': mesh_spec}},
        {'name': 'sh', 'story': story, 'layer': 0, 'material': 'concrete',
         'geometry': {'type': 'shell', 'spec': shell_spec}},
    ],
}


def make_params(change):
    return {
        'target': target,
        'expected_revision': context['revision'],
        'expected_context_revision': context['context_revision'],
        'change': change,
    }


cancelled = run('prepare', make_params(batch_create))
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
assert run('context', target)['revision'] == context['revision']

# 4. Commit all 6 via CLI
preview = run('prepare', make_params(batch_create))
refs = preview['resolved_references']
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'b2-create-all'})
context = run('context', target)

# 5. Query and verify quantities/types
queried = run('query', {
    'target': target,
    'expected_revision': context['revision'],
    'ids': [refs['vo'], refs['we'], refs['cw'], refs['sk'], refs['ms'], refs['sh']],
    'fields': ['id', 'kind', 'shape', 'bounds', 'quantities'],
    'limit': 100,
})
by_id = {row['id']: row for row in queried['elements']}
assert by_id[refs['vo']]['kind'] == 'Void Opening'
assert math.isclose(by_id[refs['vo']]['quantities']['void_volume_m3'], 0.32, abs_tol=1e-6)
assert by_id[refs['vo']]['quantities']['material_volume_m3'] is None
assert by_id[refs['we']]['kind'] == 'Wall End'
assert by_id[refs['we']]['quantities']['material_volume_m3'] > 0.2
assert by_id[refs['cw']]['kind'] == 'Corner-Window'
assert by_id[refs['cw']]['quantities']['material_volume_m3'] is None
assert by_id[refs['sk']]['kind'] == 'Skylight'
assert by_id[refs['sk']]['quantities']['material_volume_m3'] is None
assert by_id[refs['ms']]['kind'] == 'Mesh'
assert by_id[refs['ms']]['quantities']['material_volume_m3'] > 80.0
assert by_id[refs['sh']]['kind'] == 'Shell'
assert by_id[refs['sh']]['quantities']['material_volume_m3'] > 5.0

# 6. Update Shell via MCP + read back via MCP + Undo via CLI (so Rust test can Redo)
updated_shell = copy.deepcopy(shell_spec)
updated_shell['thickness_m'] = 0.28
mcp_preview = mcp('prepare_native_change', make_params({
    'version': 1,
    'edits': [{
        'operation': 'update',
        'target': {'kind': 'existing', 'value': refs['sh']},
        'geometry': {'type': 'shell', 'spec': updated_shell},
    }],
}))
mcp('commit_change', {'target': target, 'preview_id': mcp_preview['preview_id'], 'request_id': 'b2-mcp-shell-update'})
context = run('context', target)
shell_read = mcp('query_model', {
    'target': target,
    'expected_revision': context['revision'],
    'kind': 'Shell',
    'fields': ['id', 'shape', 'quantities'],
    'limit': 100,
})
assert len(shell_read['elements']) == 1
assert math.isclose(shell_read['elements'][0]['shape']['spec']['thickness_m'], 0.28, abs_tol=1e-9)

run('undo', {'target': target, 'request_id': 'b2-mcp-shell-update'})
context = run('context', target)
after_undo = mcp('query_model', {
    'target': target,
    'expected_revision': context['revision'],
    'kind': 'Shell',
    'fields': ['id', 'shape'],
    'limit': 100,
})
assert math.isclose(after_undo['elements'][0]['shape']['spec']['thickness_m'], 0.18, abs_tol=1e-9)
