"""Real CLI and stdio MCP subprocesses for the read-only render_view_snapshot tool."""
import json
import os
from pathlib import Path
import subprocess
import sys

cli, mcp_script, endpoint, directory = sys.argv[1:]
root = Path(directory)
log = []


def cli_call(method, params, ok=True, raw_method=True):
    if raw_method:
        command = [sys.executable, cli, '--socket', endpoint, '--timeout', '90', 'call', method]
    else:
        command = [sys.executable, cli, '--socket', endpoint, '--timeout', '90', method]
    process = subprocess.run(command, input=json.dumps(params), text=True, capture_output=True, timeout=100)
    try:
        value = json.loads(process.stdout)
    except ValueError:
        raise AssertionError((process.returncode, process.stdout, process.stderr))
    log.append({'method': method, 'params': params, 'response': value, 'exit': process.returncode})
    (root / 'scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (process.returncode == 0) == ok, (value, process.stderr, process.returncode)
    assert ('error' not in value) == ok, value
    return value.get('result', value)


def snapshot(params, ok=True):
    # Deliberately no --receipt: render_view_snapshot is read-only.
    return cli_call('render_view_snapshot', params, ok=ok)


def png_ok(path, value):
    data = Path(path).read_bytes()
    assert data[:8] == b'\x89PNG\r\n\x1a\n', path
    assert len(data) == value['bytes'], (len(data), value)
    assert value['status'] == 'rendered', value
    assert value['width'] == int(value['width']) and value['height'] == int(value['height'])
    assert value['width'] >= 320 and value['height'] > 0, value
    assert isinstance(value['sha256'], str) and len(value['sha256']) == 64, value
    assert isinstance(value['warnings'], list), value
    assert Path(value['path']).resolve() == Path(path).resolve(), (value['path'], path)


target = cli_call('get_target', {})['target']
context = cli_call('get_context', target)
revision = context['revision']
assert context['dirty'] is False, context
assert context['undo_available'] is False, context
describe = cli_call('describe_command', {**target, 'command': 'render_view_snapshot'})
assert describe['name'] == 'render_view_snapshot'
assert describe['read_only'] is True
assert describe['requires_write_authorization'] is False
assert 'view' in describe['input_schema']['properties']

manifest = {}
paths = {}
views = {
    'plan': {'kind': 'plan', 'story': 0, 'crop_m': None, 'scale': None},
    'axon_3d': {'kind': 'axon_3d', 'origin_m': None, 'view_direction': None, 'crop_m': None, 'scale': None},
    'elevation': {'kind': 'elevation', 'side': 'south', 'scale': None},
    'section': {'kind': 'section', 'start': {'x': -2.0, 'y': 4.0}, 'end': {'x': 14.0, 'y': 4.0},
                'look_side': 'left', 'depth_m': 12.0, 'z_min_m': -1.0, 'z_max_m': 6.0, 'scale': None},
}
for kind, view in views.items():
    out = root / f'cli-{kind}.png'
    params = {'target': target, 'expected_revision': revision, 'view': view, 'output_path': str(out)}
    if kind != 'plan':
        params['max_width'] = 640
    value = snapshot(params)
    assert value['view_kind'] == kind, value
    assert value['scale'] > 0, value
    if kind == 'plan':
        assert value['width'] == 1200, value  # default max_width
    else:
        assert value['width'] == 640, value
    png_ok(out, value)
    manifest[kind] = value
    paths[kind] = out

# MCP stdio subprocess: discovery, readOnlyHint, schema equality and a real call.
mcp_process = subprocess.Popen(
    [sys.executable, mcp_script, '--socket', endpoint],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, bufsize=1)


def mcp_send(message, expect=True):
    mcp_process.stdin.write(json.dumps(message) + '\n')
    mcp_process.stdin.flush()
    if not expect:
        return None
    line = mcp_process.stdout.readline()
    if not line:
        raise AssertionError(('MCP closed', mcp_process.stderr.read()))
    value = json.loads(line)
    log.append({'mcp': message, 'response': value})
    (root / 'scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    return value


mcp_send({'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {}})
mcp_send({'jsonrpc': '2.0', 'method': 'notifications/initialized'}, expect=False)
listed = mcp_send({'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list', 'params': {}})
tools = listed['result']['tools']
tool = next(t for t in tools if t['name'] == 'render_view_snapshot')
assert tool['annotations']['readOnlyHint'] is True, tool['annotations']
assert tool['inputSchema'] == describe['input_schema'], 'MCP must reuse the independent discovery schema'

mcp_out = root / 'mcp-plan-story1.png'
called = mcp_send({'jsonrpc': '2.0', 'id': 3, 'method': 'tools/call', 'params': {
    'name': 'render_view_snapshot',
    'arguments': {'target': target, 'expected_revision': revision,
                  'view': {'kind': 'plan', 'story': 1, 'crop_m': None, 'scale': None},
                  'output_path': str(mcp_out), 'max_width': 640}}})
assert called['result'].get('isError') is False, called
structured = called['result']['structuredContent']
assert structured['view_kind'] == 'plan' and structured['status'] == 'rendered', structured
png_ok(mcp_out, structured)
manifest['mcp_plan_story1'] = structured

# Reject bad request shapes and invalid output destinations without changing the model.
bad = snapshot({'target': target, 'expected_revision': revision,
                'view': views['plan'], 'output_path': str(root / 'bad-max.png'), 'max_width': 319}, ok=False)
assert bad['error']['code'] == 'INVALID_VIEW_SNAPSHOT', bad

stale = snapshot({'target': target, 'expected_revision': revision + 1,
                  'view': views['plan'], 'output_path': str(root / 'stale.png')}, ok=False)
assert stale['error']['code'] == 'REVISION_CONFLICT', stale

non_png = snapshot({'target': target, 'expected_revision': revision,
                    'view': views['plan'], 'output_path': str(root / 'out.jpg')}, ok=False)
assert non_png['error']['code'] == 'INVALID_OUTPUT_PATH', non_png

traversal = snapshot({'target': target, 'expected_revision': revision,
                      'view': views['plan'], 'output_path': str(root / '..' / 'escape.png')}, ok=False)
assert traversal['error']['code'] == 'INVALID_OUTPUT_PATH', traversal
assert not (root.parent / 'escape.png').exists()

victim = root / 'victim.txt'
victim.write_text('unchanged')
link = root / 'linked.png'
if link.exists() or link.is_symlink():
    link.unlink()
os.symlink(victim, link)
linked = snapshot({'target': target, 'expected_revision': revision,
                   'view': views['plan'], 'output_path': str(link)}, ok=False)
assert linked['error']['code'] == 'INVALID_OUTPUT_PATH', linked
assert victim.read_text() == 'unchanged'
assert link.is_symlink(), 'the rejected symlink must not be modified'

missing_parent = snapshot({'target': target, 'expected_revision': revision,
                           'view': views['plan'], 'output_path': str(root / 'missing' / 'out.png')}, ok=False)
assert missing_parent['error']['code'] == 'INVALID_OUTPUT_PATH', missing_parent

after = cli_call('get_context', target)
assert after['revision'] == revision, after
assert after['dirty'] is False, after
assert after['undo_available'] is False, after

mcp_process.stdin.close()
mcp_process.wait(timeout=10)
assert mcp_process.returncode == 0, mcp_process.stderr.read()
print(json.dumps({'status': 'pass', 'revision': revision, 'views': list(manifest),
                  'outputs': {k: str(v) for k, v in paths.items()}}, ensure_ascii=False))
