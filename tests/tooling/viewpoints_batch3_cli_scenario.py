"""Real CLI and stdio MCP processes for Batch 3 Viewpoints & Drawing against ApplicationHost."""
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
    if command in {'prepare', 'commit', 'undo', 'cancel'} or (
        command == 'call' and method not in {'query_viewpoints', 'query_drawings'}
    ):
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
            'clientInfo': {'name': 'viewpoints-batch3-integration', 'version': '1'}}},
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

# 1. Discover & describe all Batch 3 commands
for name in ['section', 'elevation', 'interior_elevation', 'detail', 'document_3d',
             'prepare_viewpoint_change', 'query_viewpoints',
             'drawing', 'prepare_drawing_change', 'query_drawings']:
    desc = run('describe', {**target, 'command': name})
    assert desc['name'] == name and desc['input_schema'], desc

# 2. Verify MCP exposes hydrated viewpoint & drawing tools
tools = {t['name']: t for t in mcp()['tools']}
for tname in ['prepare_viewpoint_change', 'query_viewpoints',
              'prepare_drawing_change', 'query_drawings']:
    assert tname in tools and tools[tname]['inputSchema'].get('properties'), tname

# 3. Create a real 3.2m tall wall so projections have concrete geometry
wall_preview = run('prepare', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'change': {
        'version': 1,
        'creates': [{
            'name': 'w1', 'story': story, 'layer': 0, 'material': 'concrete',
            'geometry': {
                'type': 'wall',
                'start': {'x': 0.0, 'y': 0.0},
                'end': {'x': 6.0, 'y': 0.0},
                'thickness': 0.3,
                'height': 3.2,
            },
        }],
    },
})
run('commit', {'target': target, 'preview_id': wall_preview['preview_id'], 'request_id': 'b3-wall-1'})
context = run('context', target)


def commit_vp(edit, req_id):
    global context
    prev = run('call', {
        'target': target,
        'expected_revision': context['revision'],
        'expected_context_revision': context['context_revision'],
        'edit': edit,
    }, method='prepare_viewpoint_change')
    run('commit', {'target': target, 'preview_id': prev['preview_id'], 'request_id': req_id})
    context = run('context', target)


# 4. Create Section, Elevation, Interior Elevation (2 markers), Detail (DerivedPlan), 3D Document
commit_vp({
    'operation': 'create_section',
    'name': 'S-01',
    'spec': {
        'start': {'x': 3.0, 'y': -2.0},
        'end': {'x': 3.0, 'y': 2.0},
        'look_side': 'right',
        'depth_m': 5.0,
        'z_min_m': -0.5,
        'z_max_m': 5.0,
        'scale': 100.0,
    },
}, 'b3-sec')

commit_vp({
    'operation': 'create_elevation',
    'name': 'E-South',
    'spec': {
        'start': {'x': -1.0, 'y': -3.0},
        'end': {'x': 7.0, 'y': -3.0},
        'look_side': 'left',
        'depth_m': 10.0,
        'z_min_m': -0.5,
        'z_max_m': 5.0,
        'scale': 100.0,
    },
}, 'b3-elev')

commit_vp({
    'operation': 'create_interior_elevation',
    'name': 'IE-Room1',
    'spec': {
        'markers': [
            {
                'name': 'North',
                'start': {'x': 0.5, 'y': -2.0},
                'end': {'x': 5.5, 'y': -2.0},
                'look_side': 'left',
                'depth_m': 4.0,
                'z_min_m': 0.0,
                'z_max_m': 4.0,
                'scale': 50.0,
            },
            {
                'name': 'West',
                'start': {'x': 4.0, 'y': -2.0},
                'end': {'x': 4.0, 'y': 2.0},
                'look_side': 'left',
                'depth_m': 5.0,
                'z_min_m': 0.0,
                'z_max_m': 4.0,
                'scale': 50.0,
            },
        ],
    },
}, 'b3-ie')

commit_vp({
    'operation': 'create_detail',
    'name': 'DT-01',
    'mode': {
        'mode': 'derived_plan',
        'source_story': story,
        'crop_m': [-1.0, -1.0, 4.0, 1.0],
        'scale': 20.0,
    },
}, 'b3-detail')

commit_vp({
    'operation': 'create_document3d',
    'name': '3D-Axon',
    'spec': {
        'origin_m': [0.0, 0.0, 0.0],
        'view_direction': [-1.0, -1.0, -0.8],
        'up': [0.0, 0.0, 1.0],
        'vertical_span_m': 15.0,
        'scale': 100.0,
    },
}, 'b3-doc3d')

# 5. Query all 5 viewpoints with real projections via MCP
vp_read = mcp('query_viewpoints', {
    'target': target,
    'expected_revision': context['revision'],
    'include_projections': True,
})
sec = vp_read['sections'][0]
assert sec['derived']['hidden_line_removal'] is True
assert sec['derived']['cut_edge_count'] > 0
assert sec['derived']['cut_fills'], 'real capped cut must produce fillable rings'
assert math.isclose(sec['derived']['bounds_2d'][1][1], 3.2, abs_tol=1e-4)

elev = vp_read['elevations'][0]
assert elev['derived']['hidden_line_removal'] is True
assert elev['derived']['cut_edge_count'] == 0
assert elev['derived']['background_edge_count'] > 0
assert math.isclose(elev['derived']['bounds_2d'][1][1], 3.2, abs_tol=1e-4)

ie = vp_read['interior_elevations'][0]
assert len(ie['markers']) == 2
assert ie['markers'][0]['derived']['background_edge_count'] > 0

detail = vp_read['details'][0]
assert detail['derived']['mode'] == 'derived_plan'
assert detail['derived']['path_count'] > 0

doc3d = vp_read['documents_3d'][0]
assert doc3d['derived']['background_edge_count'] > 0
assert doc3d['derived']['hidden_line_removal'] is True
assert doc3d['derived']['hlr']['occluder_triangles'] > 0
assert doc3d['derived']['hlr']['edges_after'] <= doc3d['derived']['hlr']['edges_before']

# 6. Place a Drawing referencing Section S-01 on story 0 via MCP
dwg_prev = mcp('prepare_drawing_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {
        'operation': 'create',
        'name': 'DWG-S01',
        'spec': {
            'source': {'kind': 'viewpoint', 'viewpoint_kind': 'section', 'id': sec['id']},
            'destination': {'kind': 'model_story', 'story': story},
            'position': [12.0, 0.0],
            'angle_degrees': 0.0,
            'scale': 100.0,
            'update_mode': 'manual',
        },
    },
})
mcp('commit_change', {'target': target, 'preview_id': dwg_prev['preview_id'], 'request_id': 'b3-dwg-create'})
context = run('context', target)

dwgs = mcp('query_drawings', {'target': target, 'expected_revision': context['revision']})
assert len(dwgs['drawings']) == 1
dwg_id = dwgs['drawings'][0]['id']
assert dwgs['drawings'][0]['source_available'] is True
assert dwgs['drawings'][0]['stale'] is False

# 7. Add a second wall -> Drawing becomes stale -> explicit MCP Refresh clears staleness
wall2_prev = run('prepare', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'change': {
        'version': 1,
        'creates': [{
            'name': 'w2', 'story': story, 'layer': 0, 'material': 'concrete',
            'geometry': {
                'type': 'wall',
                'start': {'x': 0.0, 'y': 2.0},
                'end': {'x': 6.0, 'y': 2.0},
                'thickness': 0.3,
                'height': 3.2,
            },
        }],
    },
})
run('commit', {'target': target, 'preview_id': wall2_prev['preview_id'], 'request_id': 'b3-wall-2'})
context = run('context', target)

dwgs_stale = run('call', {'target': target, 'expected_revision': context['revision']}, method='query_drawings')
assert dwgs_stale['drawings'][0]['stale'] is True

refresh_prev = mcp('prepare_drawing_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {
        'operation': 'refresh',
        'id': dwg_id,
        'expected_name': 'DWG-S01',
    },
})
mcp('commit_change', {'target': target, 'preview_id': refresh_prev['preview_id'], 'request_id': 'b3-dwg-refresh'})
context = run('context', target)

dwgs_fresh = mcp('query_drawings', {'target': target, 'expected_revision': context['revision']})
assert dwgs_fresh['drawings'][0]['stale'] is False

# 8. Undo refresh via CLI (Rust host verifies Redo restores stale=False + Format 57 save/reopen)
run('undo', {'target': target, 'request_id': 'b3-dwg-refresh'})
context = run('context', target)
dwgs_after_undo = mcp('query_drawings', {'target': target, 'expected_revision': context['revision']})
assert dwgs_after_undo['drawings'][0]['stale'] is True

