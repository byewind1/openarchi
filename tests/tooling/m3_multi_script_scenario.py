"""M3 multi-module script isolation and controlled base_run_id re-run scenario.

Module A (grid + columns) and module B (exterior walls + ramp) commit
independently. Module A is then re-run with its own run_id as base_run_id and
remove_obsolete=true, deleting one column and recolouring another. Module B's
elements must be 100% untouched and a stale revision audit must conflict.
"""
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, root = sys.argv[1:]
root = Path(root)
repo = Path(cli).resolve().parents[1]
log = []


def invoke(args, ok=True):
    child = subprocess.run(
        [sys.executable, cli, '--socket', endpoint, '--timeout', '180', *map(str, args)],
        text=True, capture_output=True, timeout=240)
    value = json.loads(child.stdout)
    log.append({'args': [str(item) for item in args], 'result': value,
                'exit': child.returncode})
    (root / 'multi-script-scenario-log.json').write_text(
        json.dumps(log, ensure_ascii=False, indent=2))
    assert (child.returncode == 0) == ok, (value, child.stderr)
    return value.get('result', value)


def script(action, *flags, ok=True):
    return invoke(['script', action, *flags], ok=ok)


def read(method, params):
    path = root / f'{method}-{len(log)}.json'
    path.write_text(json.dumps(params))
    return invoke(['--params', path, 'call', method])


def snapshot(name):
    path = root / name
    script('snapshot', '--output', path)
    return path


def run_id(run_dir):
    return json.loads((run_dir / 'run.json').read_text())['run_id']


def commit_run(name, source, snap, *extra):
    run_dir = root / name
    built = script('build', '--source', repo / source, '--input', snap,
                   '--run-dir', run_dir, *extra)
    assert built['model_changed'] is False, built
    script('prepare', '--run-dir', run_dir)
    committed = script('commit', '--run-dir', run_dir)
    assert committed['status'] == 'committed', committed
    provenance = script('result', '--run-dir', run_dir)['provenance']
    return run_dir, provenance


def ids_of(provenance):
    return {item['key']: item['id'] for item in provenance['outputs']}


target = invoke(['target'])['target']
assert script('capabilities')['sdk_version'] == '0.4.0'

# Module A: structural grid + column grid.
run_a1, prov_a1 = commit_run('run-a', 'tests/tooling/m3_module_a.py', snapshot('snap-a1.json'))
a_ids = ids_of(prov_a1)
assert set(a_ids) == {'col_A1', 'col_E1', 'col_A5', 'col_E5', 'col_C3'} | {
    key for key in a_ids if key.startswith('m3grid')}, a_ids
a1_run_id = run_id(run_a1)

# Module B: exterior walls + grade-level ramp, committed independently.
run_b1, prov_b1 = commit_run('run-b', 'tests/tooling/m3_module_b.py', snapshot('snap-b1.json'))
b_ids = ids_of(prov_b1)
assert set(b_ids) == {'mod_b_wall_south', 'mod_b_wall_east', 'mod_b_wall_north',
                      'mod_b_wall_west', 'mod_b_ramp'}, b_ids
assert not (set(a_ids.values()) & set(b_ids.values())), 'modules must own disjoint ids'

fields = ['id', 'kind', 'name', 'story', 'material', 'shape']
context = read('get_context', target)
rev_before = context['revision']
b_before = read('query_model', {
    'target': target, 'expected_revision': rev_before,
    'ids': sorted(b_ids.values()), 'fields': fields, 'limit': 100})['elements']
a_before = read('query_model', {
    'target': target, 'expected_revision': rev_before,
    'ids': sorted(a_ids.values()), 'fields': fields, 'limit': 100})['elements']
assert len(b_before) == len(b_ids) and len(a_before) == len(a_ids)
assert read('audit_model_geometry', {
    'target': target, 'expected_revision': rev_before, 'profile': 'core'})['status'] == 'ok'

# Controlled re-run of module A only: delete col_C3, recolour col_A1.
run_a2, prov_a2 = commit_run(
    'run-a2', 'tests/tooling/m3_module_a_v2.py', snapshot('snap-a2.json'),
    '--base-run', a1_run_id, '--remove-obsolete')
a2_ids = ids_of(prov_a2)
assert prov_a2['base_run_id'] == a1_run_id, prov_a2
assert prov_a2['removed_keys'] == ['col_C3'], prov_a2
assert 'col_C3' not in a2_ids, a2_ids
assert set(a2_ids) == set(a_ids) - {'col_C3'}, (set(a2_ids), set(a_ids))
for key, value in a2_ids.items():
    assert value == a_ids[key], (key, value, a_ids[key])

context = read('get_context', target)
rev_after = context['revision']
assert rev_after > rev_before, (rev_before, rev_after)

# Module B elements are byte-identical after module A's controlled re-run.
b_after = read('query_model', {
    'target': target, 'expected_revision': rev_after,
    'ids': sorted(b_ids.values()), 'fields': fields, 'limit': 100})['elements']
assert b_after == b_before, 'module B elements must be 100% untouched by module A re-run'
a_after = read('query_model', {
    'target': target, 'expected_revision': rev_after,
    'ids': sorted(a2_ids.values()), 'fields': fields, 'limit': 100})['elements']
a_after_by_id = {item['id']: item for item in a_after}
a_before_by_id = {item['id']: item for item in a_before}
changed = []
for key, element_id in a2_ids.items():
    if a_after_by_id[element_id] != a_before_by_id[element_id]:
        changed.append(key)
assert changed == ['col_A1'], changed
assert a_after_by_id[a2_ids['col_A1']]['material'] == 'WhitePlaster', a_after_by_id[a2_ids['col_A1']]
assert a_after_by_id[a2_ids['col_A1']]['shape'] == a_before_by_id[a_ids['col_A1']]['shape']

all_elements = read('query_model', {
    'target': target, 'expected_revision': rev_after,
    'fields': ['id'], 'limit': 100})['elements']
all_ids = {item['id'] for item in all_elements}
assert a_ids['col_C3'] not in all_ids, 'remove_obsolete must delete col_C3'
assert all_ids == set(a2_ids.values()) | set(b_ids.values()), (
    len(all_ids), len(a2_ids) + len(b_ids))

# Stale revision audit conflicts; current revision audit is clean.
stale_params = root / 'audit-stale-params.json'
stale_params.write_text(json.dumps({'target': target, 'expected_revision': rev_before,
                                    'profile': 'core'}))
stale_response = json.loads(subprocess.run(
    [sys.executable, cli, '--socket', endpoint, '--timeout', '90',
     '--params', str(stale_params), 'call', 'audit_model_geometry'],
    text=True, capture_output=True, timeout=100).stdout)
log.append({'method': 'audit_model_geometry', 'params': {'expected_revision': rev_before},
            'response': stale_response, 'exit': 1})
assert stale_response['error']['code'] == 'REVISION_CONFLICT', stale_response
fresh = read('audit_model_geometry', {
    'target': target, 'expected_revision': rev_after, 'profile': 'core'})
assert fresh['status'] == 'ok', fresh
assert fresh['summary']['error_count'] == 0 and fresh['summary']['warning_count'] == 0, fresh
assert fresh['revision'] == rev_after

result = {
    'status': 'pass', 'a_ids': a_ids, 'a2_ids': a2_ids, 'b_ids': b_ids,
    'run_a1': a1_run_id, 'run_b1': run_id(run_b1), 'run_a2': run_id(run_a2),
    'revision_before_rerun': rev_before, 'revision_after_rerun': rev_after,
    'removed_keys': prov_a2['removed_keys'], 'changed_keys': changed,
    'audit_after': fresh,
}
(root / 'multi-script-result.json').write_text(
    json.dumps(result, ensure_ascii=False, indent=2))
print(json.dumps({'status': 'pass', 'a': len(a_ids), 'a2': len(a2_ids),
                  'b': len(b_ids), 'removed': prov_a2['removed_keys'],
                  'changed': changed, 'revision': rev_after}, ensure_ascii=False))
