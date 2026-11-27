"""Cutaway acceptance through real CLI subprocesses and the live Rust Endpoint."""
import json
from pathlib import Path
import subprocess
import sys
import time

cli, endpoint, root = sys.argv[1:]
root = Path(root)
log = []


def run(command, params=None, *, ok=True):
    args = [sys.executable, cli, '--socket', endpoint, '--json', command]
    receipt = None
    if command in {'prepare', 'commit', 'undo', 'cancel'}:
        receipt = root / f'request-{len(log)}.json'
        args += ['--receipt', str(receipt)]
    process = subprocess.run(args, input=json.dumps(params or {}), text=True,
                             capture_output=True, timeout=20)
    assert process.stdout.strip(), process.stderr
    value = json.loads(process.stdout)
    if receipt is not None:
        recorded = json.loads(receipt.read_text())
        assert recorded['endpoint'] == endpoint
        assert recorded['request']['params'] == (params or {}), 'immutable request differs from dispatched input'
        assert json.loads(Path(str(receipt) + '.response.json').read_text()) == value
    log.append({'command': command, 'params': params, 'response': value,
                'exit': process.returncode})
    (root / 'scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    return value.get('result', value)


assert 'cutaway' in run('schema')['commands']
target = run('target')['target']
context = run('context', target)
baseline = context['cutaway']
assert context['cutaway_display']['mode'] == 'model_projection'
assert run('commands', {'target': target, 'query': 'cutaway', 'limit': 10})
descriptor = run('describe', {**target, 'command': 'cutaway'})
assert descriptor['units'] == {'length': 'm', 'angle': 'degrees'}


def edit(action, **params):
    return {'operation': 'cutaway', 'edit': {'action': action, **params}}


def prepare(edits, *, ok=True, revision=None, target_override=None):
    return run('prepare', {'target': target_override or target,
                          'expected_revision': context['revision'] if revision is None else revision,
                          'expected_context_revision': context['context_revision'],
                          'change': {'version': 1, 'edits': edits}}, ok=ok)


# Start from actual stored state; the fixture need not be a blank document.
setup = [edit('set_enabled', enabled=True), edit('delete_all')]
prepare(setup + [edit('add_plane', normal=[0, 0, 0], offset_m=3)], ok=False)
prepare(setup + [edit('set_attributes', attributes={
    'use_element_attributes': False, 'surface': 4294967295, 'pen': 1})], ok=False)
foreign = {**target, 'document_session_id': target['document_session_id'] + 1}
run('context', foreign, ok=False)
prepare(setup, ok=False, target_override=foreign)
assert run('context', target) == context
identifier = baseline['next_id']
accepted = setup + [edit('add_plane', normal=[0, 0, 2], offset_m=6),
                    edit('offset_plane', id=identifier, distance_m=1),
                    edit('set_show_planes', show_planes=False)]
preview = prepare(accepted)
assert preview['changed_ids'] == []
assert preview['cutaway_change']['before'] == baseline
expected = preview['cutaway_change']['after']
assert expected['planes'] == [{'id': identifier, 'normal': [0, 0, 1], 'offset_m': 4}]
assert expected['enabled'] and not expected['show_planes']
assert run('context', target) == context, 'prepare mutated project or revision'
run('cancel', {'target': target, 'preview_id': preview['preview_id']})
run('commit', {'target': target, 'preview_id': preview['preview_id'],
               'request_id': 'cutaway-cancelled'}, ok=False)
assert run('context', target) == context
preview = prepare(accepted)
operation = {'target': target, 'request_id': 'cutaway-real-cli'}
committed = run('commit', {**operation, 'preview_id': preview['preview_id']})
assert committed['status'] == 'committed'
assert run('operation', operation)['status'] == 'committed'
current = run('context', target)
assert current['revision'] == context['revision'] + 1
assert current['cutaway'] == expected
frame = current['cutaway_display']
assert frame['length_unit'] == 'm' and frame['margin_ratio'] == 0.03
assert frame['has_source_geometry'] and not frame['skipped_element_ids']
rectangle = frame['rectangles'][0]
assert rectangle['plane_id'] == identifier
corners = rectangle['corners_m']
assert len(corners) == 4 and all(abs(p[2] - 4) < 1e-7 for p in corners)
u = [corners[1][i] - corners[0][i] for i in range(3)]
v = [corners[3][i] - corners[0][i] for i in range(3)]
assert sum(x*x for x in u) > 0 and sum(x*x for x in v) > 0
assert abs(sum(x*y for x, y in zip(u, v))) <= 1e-9 * (sum(x*x for x in u) * sum(x*x for x in v))**0.5
assert frame['fit'] == 'minimum_area_rectangle'
prepare([edit('reverse_plane', id=identifier)], ok=False)  # stale baseline
assert run('undo', operation)['status'] == 'undone'
assert run('operation', operation)['status'] == 'undone'
restored = run('context', target)
assert restored['cutaway'] == baseline
assert restored['revision'] == current['revision'] + 1
# A real host-side user pause rejects the same command independently of syntax.
(root / 'pause-requested').write_text('pause remote writes for refusal case')
start = time.monotonic()
while not (root / 'pause-ready').exists():
    assert time.monotonic() - start < 10
    time.sleep(0.01)
context = run('context', target)
assert prepare([edit('set_enabled', enabled=not baseline['enabled'])], ok=False)['error']['code'] == 'REMOTE_WRITES_PAUSED'
assert run('context', target)['cutaway'] == baseline
print(json.dumps({'status': 'pass', 'steps': len(log), 'plane_id': identifier,
                  'readback': expected, 'restored': baseline}))
