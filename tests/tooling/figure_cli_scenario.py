"""Real CLI and stdio MCP subprocess scenario for placed raster Figures."""
import base64
import hashlib
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import zlib

cli, adapter, endpoint, folder = sys.argv[1:]
folder = Path(folder)
log = []


def make_png(width, height, rgb=(40, 120, 200)):
    def chunk(kind, data):
        crc = zlib.crc32(kind + data) & 0xffffffff
        return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', crc)
    raw = b''.join(b'\x00' + bytes(rgb) * width for _ in range(height))
    return (
        b'\x89PNG\r\n\x1a\n'
        + chunk(b'IHDR', struct.pack('>IIBBBBB', width, height, 8, 2, 0, 0, 0))
        + chunk(b'IDAT', zlib.compress(raw))
        + chunk(b'IEND', b'')
    )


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
            'clientInfo': {'name': 'figure-integration', 'version': '1'}}},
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


png_bytes = make_png(8, 4)
sha256 = hashlib.sha256(png_bytes).hexdigest()
b64 = base64.b64encode(png_bytes).decode('ascii')

target = call_cli('get_target', {})['target']
context = call_cli('get_context', target)
story = context['active_story']

desc = call_cli('describe_command', {**target, 'command': 'figure'})
assert desc['method'] == 'prepare_figure_change' and desc['input_schema']

params = {
    'name': '方案总图',
    'story': story,
    'worksheet': None,
    'origin_m': [10.0, 20.0],
    'angle_degrees': 90.0,
    'size_m': [4.0, 2.0],
    'visible': True,
    'opacity': 200,
    'frame_pixels': None,
}

# Mismatched SHA-256 refuses before project mutation.
call_cli('prepare_figure_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {
        'action': 'create_from_authorized_bytes',
        'display_name': '方案总图',
        'expected_sha256': '0' * 64,
        'base64_bytes': b64,
        'parameters': params,
    },
}, ok=False)

# Prepare + cancel leaves project unchanged.
cancelled = call_cli('prepare_figure_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {
        'action': 'create_from_authorized_bytes',
        'display_name': '方案总图',
        'expected_sha256': sha256,
        'base64_bytes': b64,
        'parameters': params,
    },
})
call_cli('cancel_operation', {'target': target, 'preview_id': cancelled['preview_id']})
assert call_cli('query_figures', {'target': target, 'expected_revision': context['revision']})['figures'] == []

# Commit valid figure creation.
preview = call_cli('prepare_figure_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {
        'action': 'create_from_authorized_bytes',
        'display_name': '方案总图',
        'expected_sha256': sha256,
        'base64_bytes': b64,
        'parameters': params,
    },
})
page_id = preview['resolved_references']['figure']
call_cli('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'fig-create'})
context = call_cli('get_context', target)

readback = call_cli('query_figures', {'target': target, 'expected_revision': context['revision']})
assert len(readback['figures']) == 1
fig = readback['figures'][0]
assert fig['page_id'] == page_id and fig['source_sha256'] == sha256
assert fig['pixels'] == [8, 4]
assert math.isclose(fig['size_m'][0], 4.0, abs_tol=1e-6)
assert math.isclose(fig['size_m'][1], 2.0, abs_tol=1e-6)
assert 'path' not in fig

# MCP tools/list exposes prepare_figure_change and query_figures.
tools = {t['name']: t for t in mcp()['tools']}
assert 'prepare_figure_change' in tools and 'query_figures' in tools

# Update via MCP with stale hash refuses; valid hash succeeds.
updated_params = dict(params, name='更新后总图', angle_degrees=30.0, size_m=[8.0, 4.0])
mcp('prepare_figure_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'update', 'page_id': page_id, 'expected_source_sha256': 'f' * 64, 'parameters': updated_params},
}, ok=False)
mcp_prev = mcp('prepare_figure_change', {
    'target': target,
    'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'edit': {'action': 'update', 'page_id': page_id, 'expected_source_sha256': sha256, 'parameters': updated_params},
})
mcp('commit_change', {'target': target, 'preview_id': mcp_prev['preview_id'], 'request_id': 'fig-mcp-update'})
context = call_cli('get_context', target)
after_update = mcp('query_figures', {'target': target, 'expected_revision': context['revision']})
assert after_update['figures'][0]['name'] == '更新后总图'
assert math.isclose(after_update['figures'][0]['angle_degrees'], 30.0, abs_tol=1e-9)

# Undo returns to original placement and leaves redo available.
call_cli('undo_operation', {'target': target, 'request_id': 'fig-mcp-update'})
context = call_cli('get_context', target)
after_undo = call_cli('query_figures', {'target': target, 'expected_revision': context['revision']})
assert after_undo['figures'][0]['name'] == '方案总图'
assert math.isclose(after_undo['figures'][0]['angle_degrees'], 90.0, abs_tol=1e-9)
