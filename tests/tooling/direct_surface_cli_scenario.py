"""Real CLI surface override transactions against one isolated application host."""
import json, subprocess, sys
from pathlib import Path
cli, socket, folder = sys.argv[1:]
folder = Path(folder)
log = []
def call(command, params=None, ok=True):
    args = [sys.executable, cli, '--socket', socket, command]
    if command in {'prepare', 'commit', 'cancel', 'undo'}:
        args += ['--receipt', str(folder / f'request-{len(log)}.json')]
    p = subprocess.run(args, input=json.dumps(params or {}), text=True, capture_output=True, timeout=15)
    r = json.loads(p.stdout)
    log.append({'command': command, 'params': params, 'response': r})
    (folder / 'CLI记录.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (p.returncode == 0) == ok, r
    return r.get('result', r)
target = call('target')['target']
context = call('context', target)
call('describe', {**target, 'command': 'use_surface'})
def query():
    return call('query', {'target': target, 'expected_revision': context['revision'], 'ids': [1], 'fields': ['id', 'wall_surfaces'], 'limit': 1})['elements'][0]
before = query()
edit = {'operation': 'use_surface', 'target': 1, 'slot': {'kind':'wall_left'}, 'surface': {'kind':'installed','candidate_id':json.loads((folder/'candidate.json').read_text())}}
def prepare(change, ok=True):
    return call('prepare', {'target': target, 'expected_revision': context['revision'], 'expected_context_revision': context['context_revision'], 'change': {'version': 1, 'edits': change if isinstance(change,list) else [change]}}, ok)
preview = prepare(edit)
assert query() == before
call('cancel', {'target': target, 'preview_id': preview['preview_id']})
call('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'cancelled-wall-surfaces'}, False)
preview = prepare([edit, {**edit, 'slot': {'kind':'wall_right'}}])
call('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'wall-surfaces'})
context = call('context', target)
actual = query()['wall_surfaces']
assert actual['override_surfaces'] and actual['left_surface'] == 14 and actual['right_surface'] == 14, actual
assert len(context['surfaces']['surfaces']) == 14
prepare({**edit, 'surface': {'kind':'project','id':999999}}, False)
prepare({**edit, 'surface': {'kind':'installed','candidate_id':'missing'}}, False)
prepare({**edit, 'target': 999999}, False)
call('operation', {'target': target, 'request_id': 'wall-surfaces'})
call('undo', {'target': target, 'request_id': 'wall-surfaces'})
context = call('context', target)
assert query() == before
assert len(context['surfaces']['surfaces']) == 13
print('PASS: wall surface preview/cancel/commit/readback/refusal/original operation/undo')
