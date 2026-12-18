"""Real CLI and stdio MCP subprocess scenario for persistent Camera viewpoints."""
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


def call_cli(method, params, ok=True):
    args = [sys.executable, cli, '--socket', endpoint, 'call', method]
    if method.startswith('prepare') or method in {'commit_change', 'cancel_operation', 'undo_operation'}:
        args += ['--receipt', str(folder / f'cli-request-{len(log)}.json')]
    process = subprocess.run(args, input=json.dumps(params), text=True,
                             capture_output=True, timeout=25)
    assert process.stdout, process.stderr
    value = json.loads(process.stdout)
    record({'transport': 'cli', 'method': method, 'params': params, 'response': value})
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    return value.get('result', value)


def mcp(name=None, arguments=None, ok=True):
    request = {'jsonrpc': '2.0', 'id': 2,
               'method': 'tools/call' if name else 'tools/list'}
    if name:
        request['params'] = {'name': name, 'arguments': arguments or {}}
    messages = [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'camera-integration', 'version': '1'}}},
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


target = call_cli('get_target', {})['target']
context = call_cli('get_context', target)

desc = call_cli('describe_command', {**target, 'command': 'camera'})
assert desc['method'] == 'prepare_camera_change' and desc['input_schema']

spec = {
    'eye_m': [10.0, -12.0, 5.0],
    'target_m': [0.0, 0.0, 1.5],
    'up': [0.0, 0.0, 1.0],
    'projection': {'type': 'perspective', 'vertical_fov_degrees': 50.0},
    'near_m': 0.2,
    'far_m': 500.0,
}

# Prepare + cancel leaves project unchanged.
cancelled = call_cli('prepare_camera_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'create', 'name': '临时相机', 'spec': spec},
})
call_cli('cancel_operation', {'target': target, 'preview_id': cancelled['preview_id']})
assert call_cli('query_cameras', {'target': target, 'expected_revision': context['revision']})['cameras'] == []

# Invalid degenerate camera (eye == target) refuses.
bad_spec = dict(spec, target_m=spec['eye_m'])
call_cli('prepare_camera_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'create', 'name': '坏相机', 'spec': bad_spec},
}, ok=False)

# Create real perspective camera.
preview = call_cli('prepare_camera_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'create', 'name': '南入口透视', 'spec': spec},
})
call_cli('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'cam-create'})
context = call_cli('get_context', target)

# Query at two aspects: eye_m stays identical while projection matrix adapts!
q1 = call_cli('query_cameras', {'target': target, 'expected_revision': context['revision'], 'aspect': 1.0})
q2 = call_cli('query_cameras', {'target': target, 'expected_revision': context['revision'], 'aspect': 2.0})
assert len(q1['cameras']) == 1
cam_id = q1['cameras'][0]['id']
assert q1['cameras'][0]['spec'] == spec
assert q1['cameras'][0]['snapshot']['eye_m'] == q2['cameras'][0]['snapshot']['eye_m']
assert math.isclose(q1['cameras'][0]['snapshot']['projection'][0][0],
                    q2['cameras'][0]['snapshot']['projection'][0][0] * 2.0, rel_tol=1e-9)

# MCP tools/list exposes prepare_camera_change and query_cameras with schemas!
tools = {t['name']: t for t in mcp()['tools']}
assert 'prepare_camera_change' in tools and 'query_cameras' in tools

# Update via MCP to Orthographic, verify stale expected_name rejects first.
ortho = dict(spec, projection={'type': 'orthographic', 'vertical_span_m': 24.0})
mcp('prepare_camera_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'update', 'id': cam_id, 'expected_name': '错名', 'name': '正交', 'spec': ortho},
}, ok=False)
mcp_prev = mcp('prepare_camera_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'update', 'id': cam_id, 'expected_name': '南入口透视', 'name': '正交南立面', 'spec': ortho},
})
mcp('commit_change', {'target': target, 'preview_id': mcp_prev['preview_id'], 'request_id': 'cam-mcp-update'})
context = call_cli('get_context', target)
readback = mcp('query_cameras', {'target': target, 'expected_revision': context['revision']})
assert readback['cameras'][0]['name'] == '正交南立面'
assert readback['cameras'][0]['spec'] == ortho

# Undo leaves the created perspective camera and a redoable orthographic update.
call_cli('undo_operation', {'target': target, 'request_id': 'cam-mcp-update'})
context = call_cli('get_context', target)
after_undo = call_cli('query_cameras', {'target': target, 'expected_revision': context['revision']})
assert after_undo['cameras'][0]['name'] == '南入口透视'
assert after_undo['cameras'][0]['spec'] == spec
