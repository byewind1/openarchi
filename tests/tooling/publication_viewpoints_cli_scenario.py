"""Real CLI/MCP subprocesses for multi-source (viewpoint) publication layouts."""
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, directory = sys.argv[1:]
root = Path(directory)
log = []


def run(command, params=None, method=None, ok=True, transport=None):
    args = [sys.executable, cli, '--socket', transport or endpoint, '--timeout', '60', command]
    if method:
        args.append(method)
    if command in {'prepare', 'commit', 'undo', 'cancel'} or method:
        args += ['--receipt', str(root / f'request-{len(log)}.json')]
    process = subprocess.run(args, input=json.dumps(params or {}), text=True, capture_output=True, timeout=70)
    value = json.loads(process.stdout)
    log.append({'command': command, 'method': method, 'params': params, 'response': value})
    (root / 'scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (process.returncode == 0) == ok, (value, process.stderr)
    assert ('error' not in value) == ok, value
    return value.get('result', value)


target = run('target')['target']


def context():
    return run('context', target)


def query():
    return run('call', {'target': target, 'expected_revision': context()['revision']}, 'query_publication')


def prepare(edit, ok=True):
    c = context()
    return run('call', {'target': target, 'expected_revision': c['revision'],
        'expected_context_revision': c['context_revision'],
        'edit': edit}, 'prepare_publication_change', ok=ok)


def change(edit):
    preview = prepare(edit)
    return run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': f'edit-{len(log)}'})


schema = run('schema')
assert schema['publication_version'] == 1
for name in ['publication', 'prepare_publication_change', 'query_publication', 'publish_pdf', 'get_publication_result']:
    assert run('describe', {**target, 'command': name})['name'] == name
# Discover real MCP contracts from this same application, without a duplicated schema.
spec = importlib.util.spec_from_file_location('publication_mcp', Path(cli).with_name('openarchi-mcp.py'))
mcp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mcp)
catalogue = mcp.dispatch({'method': 'tools/list'}, endpoint)['tools']
for method in mcp.PUBLICATION_SCHEMAS:
    actual = next(t['inputSchema'] for t in catalogue if t['name'] == method)
    expected = run('describe', {**target, 'command': method})['input_schema']
    assert actual == expected, method

section_id = json.loads((root / 'fixture.json').read_text())['section_id']
# 1. Create a viewpoint A3 layout through the real prepare/commit service.
change(dict(action='create_layout', name='A-201 剖面图', view_id=0, update_mode='automatic',
            source={'kind': 'viewpoint', 'viewpoint_kind': 'section', 'id': section_id, 'scale': 100}))
row = query()['layouts'][0]
assert row['layout']['view_id'] == 0, row
assert row['layout']['source']['viewpoint_kind'] == 'section', row
assert row['layout']['source']['id'] == section_id, row
assert row['status'] == 'current', row
assert row['snapshot']['primitive_count'] > 0, row
# 2. The referenced viewpoint cannot be deleted while the layout exists.
c = context()
rejected = run('call', {'target': target, 'expected_revision': c['revision'],
    'expected_context_revision': c['context_revision'],
    'edit': {'operation': 'remove_section', 'id': section_id, 'expected_name': '剖面 A-A'}},
    'prepare_viewpoint_change', ok=False)
assert 'referenced by publication layout' in json.dumps(rejected, ensure_ascii=False), rejected
# 3. Publish the viewpoint layout to a real PDF and read back the original result.
change(dict(action='create_set', name='视点布局验收', layout_ids=[row['layout']['id']]))
set_id = query()['sets'][0]['set']['id']
receipt = run('call', {'target': target, 'expected_revision': context()['revision'],
    'set_id': set_id, 'output_dir': str(root), 'request_id': 's2-viewpoint'}, 'publish_pdf')
assert len(receipt['pages']) == 1 and receipt['pages'][0]['paper_mm'] == [420.0, 297.0], receipt
assert receipt['pages'][0]['scale'] == 100, receipt
pdf = Path(receipt['path']).read_bytes()
assert pdf.startswith(b'%PDF-')
assert hashlib.sha256(pdf).hexdigest() == receipt['pdf_sha256']
result = run('call', {'target': target, 'output_dir': str(root), 'request_id': 's2-viewpoint'}, 'get_publication_result')
assert result['status'] == 'succeeded' and result['receipt'] == receipt
print(json.dumps({'passed': True, 'artifacts': [receipt['path']]}, ensure_ascii=False))
