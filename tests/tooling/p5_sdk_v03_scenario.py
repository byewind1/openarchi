"""P5-D1 SDK v0.3.0 semantic assembly acceptance scenario.

Drives the real CLI/socket host: builds a two-storey modern villa with the
high-level SDK (grid + column.grid, wall.chain, facade.ribbon_window,
slab.parapet, ramp.u_turn, zone.room), proves a clean standard audit, performs a
controlled set_base_run re-run (sill change) with identical core element ids,
renders the arch_review 2x2 sheet, and records the result JSON.
"""
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, root_arg = sys.argv[1:]
root = Path(root_arg)
root.mkdir(parents=True, exist_ok=True)
repo = Path(cli).resolve().parents[1]
accept = repo / 'target/p5-d1-acceptance'
accept.mkdir(parents=True, exist_ok=True)
log = []


def write_json(path, value):
    Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2) + '\n')


def invoke(args, ok=True):
    child = subprocess.run(
        [sys.executable, cli, '--socket', endpoint, '--timeout', '240', *map(str, args)],
        text=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=300)
    try:
        value = json.loads(child.stdout)
    except Exception as error:
        raise AssertionError(f'non-JSON CLI output for {args}: {child.stdout!r} '
                             f'{child.stderr!r}') from error
    log.append({'args': [str(item) for item in args], 'response': value,
                'exit': child.returncode})
    write_json(accept / 'p5-d1-scenario-log.json', log)
    if (child.returncode == 0) != ok:
        raise AssertionError(f'CLI exit {child.returncode} for {args}: {value} {child.stderr}')
    return value.get('result', value)


def read(method, params):
    path = root / f'p5-params-{len(log)}.json'
    write_json(path, params)
    return invoke(['--params', str(path), 'call', method])


def script(action, *flags):
    return invoke(['script', action, *flags])


def target():
    return invoke(['target'])['target']


def ids_of(provenance):
    return {item['key']: item['id'] for item in provenance['outputs']}


SCENE = '''"""P5-D1 SDK v0.3.0 semantic villa scene."""


def build(ctx, proposal):
    params = ctx.parameters
    sill = float(params.get('sill', 0.9))

    # 4 x 3 orthogonal grid (7 axis GridElements) reused by both column grids.
    grid = proposal.grid.orthogonal(xs=[1.0, 4.0, 7.0, 9.0], ys=[1.0, 4.0, 7.0],
                                    key_prefix='p5grid', story=0)

    # Raised ground plate whose top matches the ramp's low walking top (0.18 m).
    proposal.slab.rectangle(key='ground_slab', origin=(0.0, 0.0), width=10.0,
                            depth=8.0, thickness=0.15, top_offset=0.18, story=0,
                            material='paving')

    # Ground-floor enclosure: three side walls + a ribbon-window south facade.
    proposal.wall.segment(key='g_east', start=(10.0, 0.0), end=(10.0, 8.0),
                         thickness=0.25, height=3.02, bottom_offset=0.18,
                         align='outer', story=0, material='white_plaster')
    proposal.wall.segment(key='g_north', start=(10.0, 8.0), end=(0.0, 8.0),
                         thickness=0.25, height=3.02, bottom_offset=0.18,
                         align='outer', story=0, material='white_plaster')
    proposal.wall.segment(key='g_west', start=(0.0, 8.0), end=(0.0, 0.0),
                         thickness=0.25, height=3.02, bottom_offset=0.18,
                         align='outer', story=0, material='white_plaster')

    # South facade: one full-height host wall with two glazed bays + one open bay.
    proposal.facade.ribbon_window(
        key_prefix='g_south', start=(0.0, 0.0), end=(10.0, 0.0),
        wall_thickness=0.25, wall_height=3.02, sill=sill, window_height=1.6,
        bays=[{'offset': 1.8, 'width': 3.0, 'glazed': True},
              {'offset': 5.0, 'width': 3.0, 'glazed': True},
              {'offset': 8.2, 'width': 3.0, 'glazed': False}],
        align='outer', bottom_offset=0.18, frame_material='black_iron',
        panel_material='glass', story=0)

    # Ground-floor columns, skipping the four bays the switchback ramp occupies.
    proposal.column.grid(key_prefix='col0', grid=grid, diameter=0.40,
                        top_to_slab=3.20, slab_thickness=0.15, bottom_offset=0.18,
                        story=0, skip={('A', '1'), ('B', '1'), ('A', '2'), ('B', '2')})

    # Native U-turn ramp flush double-run from the ground plate to the first floor.
    proposal.ramp.u_turn(key='ramp_u', start=(1.0, 1.0), end=(4.0, 6.0),
                        width=1.2, total_rise=3.2, slab_thickness=0.18, story=0)

    # First-floor plate (top at 3.2 m) supported by ground-floor walls/columns.
    proposal.slab.rectangle(key='floor1_slab', origin=(0.0, 0.0), width=10.0,
                            depth=8.0, thickness=0.15, top_offset=0.0, story=1,
                            material='concrete')
    # First-floor enclosure is a single closed outside-aligned wall chain.
    proposal.wall.chain(key_prefix='ext', points=[(0.0, 0.0), (10.0, 0.0),
                                                  (10.0, 8.0), (0.0, 8.0)],
                        thickness=0.25, height=2.8, closed=True, align='outer',
                        story=1, material='white_plaster')

    # First-floor columns run from the floor plate up to the roof soffit.
    proposal.column.grid(key_prefix='col1', grid=grid, diameter=0.40, height=2.6,
                        story=1)

    # Roof slab (top 6.0 m) overhangs by 0.1 m and covers the first-floor plate.
    roof_outline = [(-0.1, -0.1), (10.1, -0.1), (10.1, 8.1), (-0.1, 8.1)]
    proposal.slab.polygon(key='roof_slab', outline=roof_outline, thickness=0.2,
                         top_offset=2.8, story=1, material='concrete')
    # Parapet ring with a 1.2 m roof-access gap on the south edge.
    proposal.slab.parapet(key_prefix='parapet', outline=roof_outline, height=0.9,
                         thickness=0.25, align='outer', bottom_offset=2.8,
                         gaps=[(0, 4.4, 1.2)], story=1)

    # A named room with its true 2.8 m clear height (no 0.04 m trick height).
    proposal.zone.room(key='living', outline=[(5.0, 0.5), (9.0, 0.5), (9.0, 7.5),
                                              (5.0, 7.5)],
                       space_name='Living Room', purpose='living',
                       height=2.8, story=1)
'''


def snapshot(name):
    path = root / name
    script('snapshot', '--output', str(path))
    return path


def build_commit(tag, snap, params_path, *extra):
    run_dir = root / f'run-{tag}'
    built = script('build', '--source', root / 'p5_v03_scene.py', '--input', snap,
                   '--parameters', params_path, '--run-dir', run_dir, *extra)
    assert built['model_changed'] is False, built
    script('prepare', '--run-dir', run_dir)
    committed = script('commit', '--run-dir', run_dir)
    assert committed['status'] == 'committed', committed
    run_id = json.loads((run_dir / 'run.json').read_text())['run_id']
    prov = script('result', '--run-dir', run_dir)['provenance']
    return run_id, prov


def main():
    tgt = target()
    capability = script('capabilities')
    assert capability['sdk_version'] == '0.4.0', capability
    for name in ('ramp', 'wall', 'column', 'curtain_wall'):
        assert name in capability['types'], (name, capability['types'])

    # Materialise the SDK scene source inside the scratch run root.
    (root / 'p5_v03_scene.py').write_text(SCENE)

    params1 = root / 'params-1.json'
    write_json(params1, {'sill': 0.9})
    run1_id, prov1 = build_commit('1', snapshot('snap-1.json'), params1)
    ids1 = ids_of(prov1)
    for required in ('ramp_u', 'ext_1', 'ext_4', 'g_south_wall', 'g_south_glaze_1',
                     'g_south_void_3', 'living', 'roof_slab', 'parapet_1_1',
                     'parapet_1_2', 'col0_A_3', 'col1_A_3'):
        assert required in ids1, (required, sorted(ids1))

    context = read('get_context', tgt)
    rev1 = context['revision']
    audit1 = read('audit_model_geometry',
                  {'target': tgt, 'expected_revision': rev1, 'profile': 'standard'})
    write_json(accept / 'p5-d1-audit-first.json', audit1)
    assert audit1['status'] == 'ok', audit1
    assert audit1['summary']['error_count'] == 0, audit1['findings']
    assert audit1['summary']['warning_count'] == 0, audit1['findings']

    # Controlled re-run: change window sill only; every core id must survive.
    params2 = root / 'params-2.json'
    write_json(params2, {'sill': 1.1})
    run2_id, prov2 = build_commit('2', snapshot('snap-2.json'), params2,
                                  '--base-run', run1_id)
    ids2 = ids_of(prov2)
    assert set(ids2) == set(ids1), (set(ids2) ^ set(ids1))
    assert ids2 == ids1, 'controlled re-run must preserve every element id'
    assert prov2['base_run_id'] == run1_id, prov2

    context = read('get_context', tgt)
    rev2 = context['revision']
    assert rev2 > rev1, (rev1, rev2)
    audit2 = read('audit_model_geometry',
                  {'target': tgt, 'expected_revision': rev2, 'profile': 'standard'})
    write_json(accept / 'p5-d1-audit-final.json', audit2)
    assert audit2['status'] == 'ok', audit2
    assert audit2['summary']['error_count'] == 0, audit2['findings']
    assert audit2['summary']['warning_count'] == 0, audit2['findings']

    window = read('query_model', {
        'target': tgt, 'expected_revision': rev2,
        'ids': [ids2['g_south_void_1']],
        'fields': ['id', 'kind', 'shape'], 'limit': 10})
    write_json(accept / 'p5-d1-window-query.json', window)
    assert window['elements'], window
    assert window['elements'][0]['shape']['sill'] == 1.1, window['elements'][0]

    # arch_review 2x2 sheet for visual acceptance.
    png = accept / 'p5-d1-arch-review.png'
    if png.exists():
        png.unlink()
    rendered = read('render_view_snapshot', {
        'target': tgt, 'expected_revision': rev2,
        'view': {'kind': 'arch_review', 'story': 1},
        'output_path': str(png), 'max_width': 1400, 'render_style': 'shaded'})
    assert rendered.get('status') == 'rendered', rendered
    assert Path(rendered['path']).is_file(), rendered

    result = {
        'status': 'passed',
        'target': tgt,
        'sdk_version': capability['sdk_version'],
        'run_1': run1_id,
        'run_2': run2_id,
        'revision_first': rev1,
        'revision_final': rev2,
        'ids': ids1,
        'count': len(ids1),
        'audit_first': audit1,
        'audit_final': audit2,
        'window': window['elements'][0],
        'arch_review': rendered,
        'arch_review_file': str(png),
    }
    write_json(accept / 'p5-d1-scenario-result.json', result)
    print(json.dumps({'status': 'passed', 'count': len(ids1),
                      'revision_first': rev1, 'revision_final': rev2,
                      'arch_review': str(png)}, ensure_ascii=False))


main()
