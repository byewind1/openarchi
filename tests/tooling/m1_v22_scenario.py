"""M1 SDK v2.2 end-to-end: 147-create pavilion, controlled re-runs and rejects."""
import json
from pathlib import Path
import subprocess
import sys
import hashlib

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
    (root / 'm1-v22-scenario-log.json').write_text(
        json.dumps(log, ensure_ascii=False, indent=2))
    assert (child.returncode == 0) == ok, (value, child.stderr)
    return value.get('result', value)


def script(action, *flags, ok=True):
    return invoke(['script', action, *flags], ok=ok)


def read(method, params):
    (root / f'{method}.json').write_text(json.dumps(params))
    return invoke(['--params', str(root / f'{method}.json'), 'call', method])


def write_source(name, lines):
    path = root / name
    path.write_text('\n'.join(lines) + '\n')
    return path


capability = script('capabilities')
assert capability['sdk_version'] == '0.2.5', capability
assert capability['source_version'] == 2 and capability['max_outputs'] == 256
assert {'wall', 'slab', 'railing', 'void_opening', 'corner_window'} <= set(capability['types'])

target = invoke(['target'])['target']
model = repo / 'tests/tooling/m1_sdk_v22_model.py'
first_snapshot = root / 'm1-snapshot-1.json'
script('snapshot', '--output', first_snapshot)
parameters = root / 'm1-parameters.json'
parameters.write_text(json.dumps({
    'material_shift': 0, 'arc_bottom_offset': 0.18, 'hero_material': 'white_plaster'}))
first_run = root / 'm1-run-1'
built = script('build', '--source', model, '--input', first_snapshot,
               '--parameters', parameters, '--run-dir', first_run)
count = built['count']
assert count >= 140 and count <= 256, count
prepared = script('prepare', '--run-dir', first_run)
assert len(prepared['changed_ids']) == count, prepared
script('commit', '--run-dir', first_run)
first_provenance = script('result', '--run-dir', first_run)['provenance']
first_ids = {item['key']: item['id'] for item in first_provenance['outputs']}
assert len(first_ids) == count
assert all(item['status'] == 'unchanged' for item in first_provenance['outputs'])
run_one = json.loads((first_run / 'run.json').read_text())['run_id']


def sample_query(tag):
    context = read('get_context', target)
    wanted = ['arc_wall_north', 'arc_wall_south', 'offset_wall', 'double_door',
              'corner_glazing', 'sky_void', 'roof_railing', 'curved_beam',
              'picture_window', 'mat_00', 'mat_10', 'mat_12', 'radial_deck']
    ids = [first_ids[key] for key in wanted]
    query = {
        'target': target, 'expected_revision': context['revision'], 'ids': ids,
        'fields': ['id', 'kind', 'name', 'material', 'shape', 'opening_joinery',
                   'wall_contour', 'slab_contour'], 'limit': len(ids)}
    value = read('query_model', query)
    (root / f'm1-query-{tag}.json').write_text(json.dumps(value, ensure_ascii=False, indent=2))
    by_name = {item['name']: item for item in value['elements']}
    return by_name


before = sample_query('before')
assert before['arc_wall_north']['material'] == 'WhitePlaster', before['arc_wall_north']
assert before['mat_00']['material'] == 'Concrete', before['mat_00']
assert before['double_door']['opening_joinery']['door_style'] == 'double'
assert before['arc_wall_north']['wall_contour']['kind'] == 'Arc', before['arc_wall_north']
assert before['corner_glazing']['kind'] == 'Corner-Window', before['corner_glazing']
assert before['sky_void']['kind'] == 'Void Opening', before['sky_void']
assert before['roof_railing']['kind'] == 'Railing', before['roof_railing']
assert before['radial_deck']['slab_contour']['arcs'], 'slab arcs missing'
assert any(arc is not None for arc in before['radial_deck']['slab_contour']['arcs'])
assert before['curved_beam']['shape']['arc'], 'beam arc missing'

# Controlled re-run: 147 same-key updates; material and bottom offsets change.
second_snapshot = root / 'm1-snapshot-2.json'
script('snapshot', '--output', second_snapshot)
parameters.write_text(json.dumps({
    'material_shift': 1, 'arc_bottom_offset': 0.48, 'hero_material': 'black_iron'}))
second_run = root / 'm1-run-2'
script('build', '--source', model, '--input', second_snapshot,
       '--parameters', parameters, '--run-dir', second_run, '--base-run', run_one)
script('prepare', '--run-dir', second_run)
script('commit', '--run-dir', second_run)
second_provenance = script('result', '--run-dir', second_run)['provenance']
second_ids = {item['key']: item['id'] for item in second_provenance['outputs']}
assert second_ids == first_ids, 'controlled re-run must retain stable element IDs'
assert all(item['status'] == 'unchanged' for item in second_provenance['outputs'])
run_two = json.loads((second_run / 'run.json').read_text())['run_id']

after = sample_query('after')
assert after['arc_wall_north']['material'] == 'BlackIron', after['arc_wall_north']
assert after['mat_00']['material'] == 'Plaster', after['mat_00']
assert after['mat_12']['material'] == 'Concrete', after['mat_12']
assert after['arc_wall_north']['wall_contour']['kind'] == 'Arc'
assert after['arc_wall_north']['shape']['height'] == 3.0

# Invalid arc chord/radius must be rejected by host-side wall geometry validation.
invalid_source = write_source('m1-invalid-arc.py', [
    'def build(ctx, proposal):',
    "    proposal.wall.arc(key='bad_arc', start=(0.0, 0.0), end=(12.0, 0.0),",
    "                      radius=1.0, clockwise=False, large_arc=False,",
    "                      thickness=0.2, height=3.0, story=0, material='white_plaster')",
])
# The SDK only checks positive radius; the impossible chord is a host geometry reject.
context = read('get_context', target)
invalid_snapshot = root / 'm1-snapshot-invalid.json'
script('snapshot', '--output', invalid_snapshot)
invalid_run = root / 'm1-run-invalid-arc'
script('build', '--source', invalid_source, '--input', invalid_snapshot,
       '--run-dir', invalid_run)
invalid = script('prepare', '--run-dir', invalid_run, ok=False)
assert 'error' in invalid, invalid
assert 'arc' in invalid['error'].get('message', '').lower(), invalid
(root / 'm1-invalid-arc-result.json').write_text(json.dumps(invalid, ensure_ascii=False))

# 256 is accepted by validation, 257 is rejected with the exact stable error code.
# The public builder stops at 256, so bypass only that client-side guard and send
# the 257-create change to the host; the request remains inside the 64KiB frame.
sys.path.insert(0, str(repo / 'tools/python-sdk'))
from openarchi import BuildContext, Proposal  # noqa: E402

sdk_builder = Proposal(BuildContext({'context': {'active_story': 0, 'selection': []}}, {}))
try:
    sdk_builder.wall.arc(
        key='zero_radius', start=(0.0, 0.0), end=(4.0, 0.0), radius=0.0,
        thickness=0.2, height=3.0, story=0)
except ValueError as error:
    assert 'radius' in str(error).lower(), error
else:
    raise AssertionError('SDK accepted a zero-radius arc')

builder = Proposal(BuildContext({'context': {'active_story': 0, 'selection': []}}, {}))
for i in range(256):
    builder.wall.segment(key=f'w{i}', start=(0.0, i * 0.01), end=(1.0, i * 0.01),
                         thickness=0.1, height=1.0, story=0, material='concrete')
import copy  # noqa: E402
extra = copy.deepcopy(builder.creates[0])
extra['name'] = 'overflow'
builder.creates.append(extra)
overflow_change = builder.artifact()
assert len(overflow_change['creates']) == 257
context = read('get_context', target)
source_text = 'def build(ctx, proposal):\n    pass\n'
overflow_request = {
    'target': target, 'expected_revision': context['revision'],
    'expected_context_revision': context['context_revision'],
    'source': {
        'version': 2,
        'run_id': hashlib.sha256((root.name + ':overflow').encode()).hexdigest(),
        'source': source_text,
        'source_sha256': hashlib.sha256(source_text.encode()).hexdigest(),
        'parameters': {}, 'input_sha256': hashlib.sha256(b'overflow').hexdigest(),
        'assumptions': [],
    },
    'change': overflow_change,
}
overflow_request_path = root / 'm1-overflow-prepare.json'
overflow_request_path.write_text(json.dumps(overflow_request))
overflow = invoke([
    '--params', overflow_request_path, '--receipt', root / 'm1-overflow-receipt.json',
    'call', 'prepare_script'], ok=False)
assert overflow['error']['code'] == 'SCRIPT_V2_EXCEEDS_256_ELEMENTS', overflow
(root / 'm1-overflow-result.json').write_text(json.dumps(overflow, ensure_ascii=False))

print(json.dumps({
    'status': 'pass', 'count': count, 'first_run': run_one, 'second_run': run_two,
    'invalid_arc_error': invalid['error']['code'],
    'overflow_error': overflow['error']['code'],
    'selected_ids': {key: first_ids[key] for key in [
        'arc_wall_north', 'offset_wall', 'double_door', 'corner_glazing', 'sky_void',
        'roof_railing', 'curved_beam', 'radial_deck', 'mat_00', 'mat_12']},
    'steps': len(log),
}, ensure_ascii=False))
