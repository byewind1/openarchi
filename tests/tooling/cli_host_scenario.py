"""Real subprocess acceptance scenario, driven by tests/cli_control.rs."""
import json
from pathlib import Path
import socket
import threading
import subprocess
import sys

cli, endpoint, root = sys.argv[1:]
root = Path(root)
log = []


def run(command, params=None, method=None, ok=True, transport=None):
    args = [sys.executable, cli, '--socket', transport or endpoint, '--json', command]
    if method:
        args.append(method)
    if command in {'prepare', 'commit', 'undo', 'cancel'} or method:
        args += ['--receipt', str(root / f'request-{len(log)}.json')]
    process = subprocess.run(args, input=json.dumps(params or {}), text=True, capture_output=True, timeout=20)
    value = json.loads(process.stdout)
    log.append({'command': command, 'params': params, 'response': value, 'exit': process.returncode})
    (root / 'scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    return value.get('result', value)


target = run('target')['target']
context = run('context', target)
run('schema')
run('commands', {'target': target, 'query': 'patch_spatial', 'limit': 10})
run('describe', {**target, 'command': 'patch_spatial'})
query = {'target': target, 'expected_revision': context['revision'], 'kind': 'Concept mass',
         'fields': ['id', 'shape', 'spatial_edit'], 'limit': 100}
original = run('query', query)
element = original['elements'][0]
identifier = element['id']
height = element['spatial_edit']['height']


def prepare(value, ok=True, revision=None):
    return run('prepare', {'target': target, 'expected_revision': context['revision'] if revision is None else revision,
                          'expected_context_revision': context['context_revision'],
                          'change': {'version': 1, 'edits': [{'operation': 'patch_spatial',
                              'target': {'kind': 'existing', 'value': identifier},
                              'patch': {'type': 'concept_mass', 'height': value}}]}}, ok=ok)


prepare(0, ok=False)
assert run('context', target) == context
cancelled = prepare(height + 1)
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'cancelled-op'}, ok=False)
preview = prepare(height + 1)
assert run('query', query) == original, 'prepare changed the project'
assert run('context', target) == context
operation = {'target': target, 'request_id': 'cli-height-acceptance'}
commit = {**operation, 'preview_id': preview['preview_id']}
# Fault-injection proxy talks to the real Endpoint, discards ONLY the first
# committed response, then forwards original-ID lookup and Undo on the same path.
proxy_path = str(root / 'fault.sock')
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(proxy_path)
server.listen()
proxy_errors = []
def proxy():
    try:
        with server:
            for index in range(3):
                client, _ = server.accept()
                with client, socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as backend:
                    client.settimeout(10)
                    backend.settimeout(10)
                    with client.makefile('rb') as reader:
                        request = reader.readline(65537)
                    backend.connect(endpoint)
                    backend.sendall(request)
                    with backend.makefile('rb') as reader:
                        response = reader.readline(4 * 1024 * 1024 + 1)
                    if index == 0:
                        assert json.loads(response)['result']['status'] == 'committed'
                    else:
                        client.sendall(response)
    except Exception as error:
        proxy_errors.append(str(error))
worker = threading.Thread(target=proxy, daemon=True)
worker.start()
unknown = run('commit', commit, ok=False, transport=proxy_path)
assert unknown['error']['code'] == 'OUTCOME_UNKNOWN'
assert run('operation', operation, transport=proxy_path)['status'] == 'committed'
new_context = run('context', target)
assert new_context['revision'] == context['revision'] + 1
query['expected_revision'] = new_context['revision']
changed = run('query', query)
changed_element = next(e for e in changed['elements'] if e['id'] == identifier)
assert changed_element['spatial_edit']['height'] == height + 1
assert [e for e in changed['elements'] if e['id'] != identifier] == [e for e in original['elements'] if e['id'] != identifier]
prepare(height + 2, ok=False)  # stale baseline cannot overwrite current work
run('undo', operation, transport=proxy_path)
worker.join(timeout=10)
assert not worker.is_alive() and not proxy_errors, proxy_errors
query['expected_revision'] = run('context', target)['revision']
assert run('query', query)['elements'] == original['elements'], 'shared Undo did not restore complete queried geometry'
print(json.dumps({'status': 'pass', 'element': identifier, 'old_height_m': height,
                  'new_height_m': height + 1, 'steps': len(log)}))
