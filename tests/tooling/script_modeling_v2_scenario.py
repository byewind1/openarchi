"""D2-S2 end-to-end: SDK v2 two-storey pavilion, controlled re-run and protection."""
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, root = sys.argv[1:]
root = Path(root)
repo = Path(cli).resolve().parents[1]
log = []


def invoke(args, ok=True):
    child = subprocess.run([sys.executable, cli, '--socket', endpoint, *map(str, args)],
                           text=True, capture_output=True, timeout=60)
    value = json.loads(child.stdout)
    log.append({'args': [str(item) for item in args], 'result': value, 'exit': child.returncode})
    (root / 'script-v2-scenario.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (child.returncode == 0) == ok, (value, child.stderr)
    return value.get('result', value)


def script(action, *flags, ok=True):
    return invoke(['script', action, *flags], ok=ok)


def read(method, params):
    (root / f'{method}.json').write_text(json.dumps(params))
    return invoke(['--params', str(root / f'{method}.json'), 'call', method])


def host(method, params, receipt, ok=True):
    (root / f'{receipt}.json').write_text(json.dumps(params))
    return invoke(['--params', str(root / f'{receipt}.json'), '--receipt', str(root / f'{receipt}.original.json'),
                   'call', method], ok=ok)


capability = script('capabilities')
assert capability['source_version'] == 2 and capability['max_outputs'] == 256
assert 'wall' in capability['types'] and 'stair' in capability['types']

target = invoke(['target'])['target']
first_snapshot = root / 'snapshot-1.json'
script('snapshot', '--output', first_snapshot)
parameters = root / 'parameters.json'
parameters.write_text(json.dumps({'length_m': 12.0, 'width_m': 8.0, 'storey_height_m': 3.2,
                                  'window_width_m': 1.4}))
source = repo / 'examples/scripts/two_story_pavilion.py'
first_run = root / 'run-1'
built = script('build', '--source', source, '--input', first_snapshot,
               '--parameters', parameters, '--run-dir', first_run)
count = built['count']
assert count >= 20 and not built['model_changed']
prepared = script('prepare', '--run-dir', first_run)
assert len(prepared['changed_ids']) == count
committed = script('commit', '--run-dir', first_run)
assert committed['status'] == 'committed'
provenance = script('result', '--run-dir', first_run)['provenance']
first_ids = {item['key']: item['id'] for item in provenance['outputs']}
assert len(first_ids) == count
assert all(item['status'] == 'unchanged' for item in provenance['outputs'])
run_one = json.loads((first_run / 'run.json').read_text())['run_id']

# A parameter change re-runs against the base run and keeps every existing id.
second_snapshot = root / 'snapshot-2.json'
script('snapshot', '--output', second_snapshot)
parameters.write_text(json.dumps({'length_m': 12.0, 'width_m': 8.0, 'storey_height_m': 3.2,
                                  'window_width_m': 1.8}))
second_run = root / 'run-2'
script('build', '--source', source, '--input', second_snapshot, '--parameters', parameters,
       '--run-dir', second_run, '--base-run', run_one)
script('prepare', '--run-dir', second_run)
script('commit', '--run-dir', second_run)
second = script('result', '--run-dir', second_run)['provenance']
second_ids = {item['key']: item['id'] for item in second['outputs']}
assert second_ids == first_ids, 'parameter re-run must keep every stable element id'
assert all(item['status'] == 'unchanged' for item in second['outputs'])
run_two = json.loads((second_run / 'run.json').read_text())['run_id']

# User moves one script-owned wall via a normal native transaction.
context = read('get_context', target)
wall_id = first_ids['l0_outer_1']
wall_height = 3.7
change = {'version': 1, 'creates': [], 'edits': [{
    'operation': 'update', 'target': {'kind': 'existing', 'value': wall_id},
    'geometry': {'type': 'wall', 'start': {'x': 0, 'y': 0}, 'end': {'x': 12, 'y': 0},
                 'thickness': 0.2, 'height': wall_height}}]}
user_prepared = host('prepare_native_change', {
    'target': target, 'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'], 'change': change}, 'user-prepare')
host('commit_change', {'target': target, 'preview_id': user_prepared['preview_id'],
                       'request_id': 'd2-s2-user-edit'}, 'user-commit')
context = read('get_context', target)
wall_query = {'target': target, 'expected_revision': context['revision'], 'ids': [wall_id],
              'fields': ['id', 'kind', 'shape'], 'limit': 1}
before_preserve = read('query_model', wall_query)['elements']

# Preserving policy must keep the user-edited wall byte-for-byte while updating the rest.
third_snapshot = root / 'snapshot-3.json'
script('snapshot', '--output', third_snapshot)
third_run = root / 'run-3'
script('build', '--source', source, '--input', third_snapshot, '--parameters', parameters,
       '--run-dir', third_run, '--base-run', run_two, '--preserve-user-modified')
script('prepare', '--run-dir', third_run)
script('commit', '--run-dir', third_run)
third = script('result', '--run-dir', third_run)['provenance']
assert third['skipped_user_modified'] == ['l0_outer_1'], third
third_ids = {item['key']: item['id'] for item in third['outputs']}
assert third_ids == first_ids
assert next(item for item in third['outputs'] if item['key'] == 'l0_outer_1')['status'] == 'user_modified'
run_three = json.loads((third_run / 'run.json').read_text())['run_id']
context = read('get_context', target)
(root / 'wall-query.json').write_text(json.dumps({
    'target': target, 'expected_revision': context['revision'], 'ids': [wall_id],
    'fields': ['id', 'kind', 'shape'], 'limit': 1}))
queried = read('query_model', json.loads((root / 'wall-query.json').read_text()))
assert abs(queried['elements'][0]['shape']['height'] - wall_height) < 1e-9, queried
assert queried['elements'] == before_preserve, 'preserve policy must leave the wall bytes untouched'
run_four = root / 'run-4'
fourth_snapshot = root / 'snapshot-4.json'
script('snapshot', '--output', fourth_snapshot)
script('build', '--source', source, '--input', fourth_snapshot, '--parameters', parameters,
       '--run-dir', run_four, '--base-run', run_three)
rejected = script('prepare', '--run-dir', run_four, ok=False)
assert rejected['error']['code'] == 'SCRIPT_USER_MODIFIED_CONFLICT', rejected
assert rejected['error']['keys'] == ['l0_outer_1'], rejected
print(json.dumps({'status': 'pass', 'count': count, 'first_run': run_one,
                  'second_run': run_two, 'third_run': run_three, 'steps': len(log)}, ensure_ascii=False))
