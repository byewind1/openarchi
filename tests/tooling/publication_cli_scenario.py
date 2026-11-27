"""Real CLI subprocesses, existing shared host and immutable PDF readback."""
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import socket
import threading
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
initial = query()
fixture = json.loads((root / 'fixture.json').read_text())
view = dict(action='create_view', name='中文总平面', story=fixture['story'], worksheet=fixture['worksheet'], crop_m=fixture['crop'], scale=fixture['scale'])
c = context()
stale = run('call', {'target': target, 'expected_revision': c['revision'],
    'expected_context_revision': 'stale-context', 'edit': view}, 'prepare_publication_change', ok=False)
assert stale['error']['code'] == 'CONTEXT_CONFLICT', stale
cancel = prepare(view)
assert query() == initial
run('cancel', {'target': target, 'preview_id': cancel['preview_id']})
run('commit', {'target': target, 'preview_id': cancel['preview_id'], 'request_id': 'cancelled'}, ok=False)
prepare({**view, 'scale': 0}, ok=False)
change(view)
view_row = query()['views'][0]
view_id = view_row['view']['id']
for mode in ['automatic', 'manual']:
    change(dict(action='create_layout', name='A3 '+('自动图纸' if mode == 'automatic' else '手动图纸'), view_id=view_id, update_mode=mode))
rows = query()['layouts']
layout_ids = [row['layout']['id'] for row in rows]
change(dict(action='create_set', name='PDF验收', layout_ids=layout_ids))
set_id = query()['sets'][0]['set']['id']
prepare(dict(action='delete', kind='view', id=view_id, expected_sha256=view_row['expected_sha256']), ok=False)
prepare(dict(action='refresh_layout', id=layout_ids[0], expected_sha256='0'*64), ok=False)


def publish(request_id, ok=True, revision=None):
    return run('call', {'target': target, 'expected_revision': context()['revision'] if revision is None else revision,
        'set_id': set_id, 'output_dir': str(root), 'request_id': request_id}, 'publish_pdf', ok=ok)


publish('wrong-revision', ok=False, revision=0)
# Lose only the publish response, then recover by reading the exact original request.
proxy_path = str(root / 'fault.sock')
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(proxy_path)
server.listen()
proxy_errors = []
def lose_response():
    try:
        with server:
            client, _ = server.accept()
            with client, socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as backend:
                client.settimeout(60)
                backend.settimeout(60)
                wire = client.makefile('rb').readline(65537)
                backend.connect(endpoint)
                backend.sendall(wire)
                value = json.loads(backend.makefile('rb').readline(4 * 1024 * 1024 + 1))
                assert 'result' in value, value
                # Deliberately discard the actual successful response.
    except Exception as error:
        proxy_errors.append(str(error))
worker = threading.Thread(target=lose_response, daemon=True)
worker.start()
unknown = run('call', {'target':target,'expected_revision':context()['revision'],'set_id':set_id,'output_dir':str(root),'request_id':'first'}, 'publish_pdf', ok=False, transport=proxy_path)
worker.join(65)
assert not proxy_errors, proxy_errors
assert unknown['error']['code'] == 'OUTCOME_UNKNOWN'
first = run('call', {'target':target,'output_dir':str(root),'request_id':'first'},'get_publication_result')['receipt']
original_bytes = Path(first['path']).read_bytes()
assert original_bytes.startswith(b'%PDF-')
assert hashlib.sha256(original_bytes).hexdigest() == first['pdf_sha256']
assert len(first['pages']) == 2 and first['pages'][0]['paper_mm'] == [420.0, 297.0]
assert run('call', {'target': target, 'output_dir': str(root), 'request_id': 'first'}, 'get_publication_result')['status'] == 'succeeded'
run('call', {'target': {**target,'document_session_id':target['document_session_id']+1},'output_dir':str(root),'request_id':'first'},'get_publication_result',ok=False)
# Modify the original source through the same model service, not a file rewrite.
c = context()
mass = run('query', {'target': target, 'expected_revision': c['revision'], 'kind': 'Concept mass', 'fields': ['id', 'shape', 'spatial_edit'], 'limit': 10})['elements'][0]
preview = run('prepare', {'target': target, 'expected_revision': c['revision'], 'expected_context_revision': c['context_revision'],
    'change': {'version': 1, 'edits': [{'operation': 'patch_spatial', 'target': {'kind': 'existing', 'value': mass['id']}, 'patch': {'type': 'concept_mass', 'height': mass['spatial_edit']['height'] + 1}}, {'operation':'move','targets':[{'kind':'existing','value':mass['id']}],'offset':{'x':0.5,'y':0.25}}]}})
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'source-change'})
assert all(row['status'] == 'stale' for row in query()['layouts'])
second = publish('second')
assert second['pages'][0]['source_sha256'] != first['pages'][0]['source_sha256']
assert second['pages'][1]['source_sha256'] == first['pages'][1]['source_sha256']
assert any('changed' in warning for warning in second['pages'][1]['warnings'])
assert Path(first['path']).read_bytes() == original_bytes
manual = query()['layouts'][1]
operation = change(dict(action='refresh_layout', id=layout_ids[1], expected_sha256=manual['expected_sha256']))
third = publish('third')
assert third['pages'][0]['source_sha256'] == third['pages'][1]['source_sha256']
assert third['pages'][1]['source_sha256'] != first['pages'][1]['source_sha256']
assert query()['layouts'][1]['status'] == 'current'
print(json.dumps({'passed': True, 'artifacts': [first['path'], second['path'], third['path']]}, ensure_ascii=False))
