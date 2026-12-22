"""M2 SDK v2.3 end-to-end: grid.orthogonal → point columns → native Ramp."""
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, root = sys.argv[1:]
root = Path(root)
log = []


def invoke(args, ok=True):
    child = subprocess.run(
        [sys.executable, cli, '--socket', endpoint, '--timeout', '180', *map(str, args)],
        text=True, capture_output=True, timeout=240)
    value = json.loads(child.stdout)
    log.append({'args': [str(item) for item in args], 'result': value,
                'exit': child.returncode})
    (root / 'm2-grid-scenario-log.json').write_text(
        json.dumps(log, ensure_ascii=False, indent=2))
    assert (child.returncode == 0) == ok, (value, child.stderr)
    return value.get('result', value)


def script(action, *flags, ok=True):
    return invoke(['script', action, *flags], ok=ok)


def read(method, params):
    (root / f'{method}.json').write_text(json.dumps(params))
    return invoke(['--params', str(root / f'{method}.json'), 'call', method])


capability = script('capabilities')
assert capability['sdk_version'] == '0.4.0', capability
assert {'ramp', 'grid_element'} <= set(capability['types'])
target = invoke(['target'])['target']
snapshot = root / 'm2-grid-snapshot.json'
script('snapshot', '--output', snapshot)
source = Path(cli).resolve().parents[1] / 'tests/tooling/m2_grid_v23_model.py'
run = root / 'm2-grid-run'
built = script('build', '--source', source, '--input', snapshot, '--run-dir', run)
count = built['count']
assert count == 39, built
script('prepare', '--run-dir', run)
script('commit', '--run-dir', run)
context = read('get_context', target)
summary = read('query_model', {
    'target': target, 'expected_revision': context['revision'],
    'fields': ['id'], 'limit': 1})['summary']
by_kind = summary['by_kind']
assert by_kind.get('Ramp') == 1 and by_kind.get('Roof', 0) == 0, by_kind
assert by_kind.get('Grid Element') == 11, by_kind
assert by_kind.get('Column') == 25, by_kind
print(json.dumps({
    'status': 'pass', 'count': count, 'sdk': capability['sdk_version'],
    'by_kind': by_kind,
    'selected_points': {'B3': [4.0, 5.0], 'E5': [16.0, 10.0]},
}, ensure_ascii=False))
