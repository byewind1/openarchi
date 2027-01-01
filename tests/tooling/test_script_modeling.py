import json
import os
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch, Mock

REPO=Path(__file__).resolve().parents[2]
CLI=REPO/'scripts/openarchi-cli.py'

class ScriptRunner(unittest.TestCase):
    def build(self, root, source, parameters=None, timeout='3'):
        root=Path(root)
        (root/'source.py').write_text(source)
        (root/'input.json').write_text(json.dumps({'version':1,'context':{
            'active_story':0,'selection':[],'revision':0,'context_revision':'abc',
            'target':{'instance_id':'fixture','project_id':'a'*64,'document_session_id':1}}}))
        (root/'params.json').write_text(json.dumps(parameters or {}))
        result=subprocess.run([sys.executable,str(CLI),'--timeout',timeout,'script','build',
            '--source',str(root/'source.py'),'--input',str(root/'input.json'),'--parameters',str(root/'params.json'),
            '--run-dir',str(root/'run')],capture_output=True,text=True,timeout=10)
        return result,json.loads(result.stdout)

    @unittest.skipIf(os.name == "nt", "Unix receipts and process-group runner")
    def test_real_python_loop_creates_only_proposal_and_freezes_source(self):
        with tempfile.TemporaryDirectory() as root:
            result, value=self.build(root,(REPO/'examples/scripts/three_masses.py').read_text(),{'count':3})
            self.assertEqual(result.returncode,0,value)
            self.assertFalse(value['result']['model_changed'])
            data=json.loads((Path(root)/'run/prepare.json').read_text())
            self.assertEqual(len(data['change']['creates']),3)
            self.assertEqual([c['name'] for c in data['change']['creates']],['building_1','building_2','building_3'])
            (Path(root)/'source.py').write_text('raise Exception("changed")')
            self.assertIn('def build',data['source']['source'])
            self.assertFalse((Path(root)/'run/commit-original.json').exists())

    @unittest.skipIf(os.name == "nt", "Unix receipts and process-group runner")
    def test_exception_and_timeout_leave_no_prepared_or_committed_model(self):
        for source,timeout,state in [('def build(ctx,p):\n raise ValueError("bad input")','3','build_failed'),
                                     ('def build(ctx,p):\n while True: pass','.1','timeout')]:
            with self.subTest(state=state),tempfile.TemporaryDirectory() as root:
                result,value=self.build(root,source,timeout=timeout)
                self.assertNotEqual(result.returncode,0)
                self.assertEqual(value['error']['state'],state)
                self.assertFalse((Path(root)/'run/prepare.json').exists())
                self.assertFalse(value['error']['model_changed'])

    @unittest.skipIf(os.name == "nt", "Unix receipts and process-group runner")
    def test_invalid_count_and_duplicate_keys_reject_without_partial_proposal(self):
        source='def build(ctx,p):\n p.mass.rectangle(key="same",origin=(0,0),width=1,depth=1,height=1)\n p.mass.rectangle(key="same",origin=(0,0),width=1,depth=1,height=1)'
        with tempfile.TemporaryDirectory() as root:
            result,value=self.build(root,source)
            self.assertNotEqual(result.returncode,0)
            self.assertFalse((Path(root)/'run/prepare.json').exists())

    def test_sdk_v21_semantic_aliases_accept_legacy_and_reject_conflicts(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        from openarchi import BuildContext, Proposal
        snapshot={'context':{'active_story':0,'selection':[],'revision':0},'objects':[]}
        def proposal():
            return Proposal(BuildContext(snapshot,{}))
        p=proposal()
        p.slab.rectangle(key='slab_a',origin=(0,0),width=4,depth=3,thickness=.2,top_offset=0.)
        self.assertEqual(p.creates[-1]['geometry']['elevation'],0.)
        p.slab.polygon(key='slab_b',outline=[(0,0),(2,0),(2,2),(0,2)],thickness=.2,elevation=.25)
        self.assertEqual(p.creates[-1]['geometry']['elevation'],.25)
        p.slab.rectangle(key='slab_equal',origin=(0,0),width=1,depth=1,thickness=.2,
                         top_offset=.5,elevation=.5)
        self.assertEqual(p.creates[-1]['geometry']['elevation'],.5)
        p.wall.segment(key='wall',start=(0,0),end=(4,0),thickness=.2,height=3.)
        p.opening.door(key='door',host='wall',center_offset=2.)
        self.assertEqual(p.creates[-1]['geometry']['offset'],2.)
        p.opening.window(key='window',host='wall',offset=1.5)
        self.assertEqual(p.creates[-1]['geometry']['offset'],1.5)
        p.opening.window(key='window_equal',host='wall',center_offset=1.,offset=1.)
        self.assertEqual(p.creates[-1]['geometry']['offset'],1.)
        for call,needle in [
            (lambda q:q.slab.rectangle(key='bad',origin=(0,0),width=1,depth=1,thickness=.2,
                                       top_offset=0.,elevation=1.),'top_offset conflicts with legacy elevation'),
            (lambda q:q.slab.polygon(key='bad',outline=[(0,0),(1,0),(1,1)],thickness=.2,
                                     top_offset=0.,elevation=1.),'top_offset conflicts with legacy elevation'),
            (lambda q:q.opening.door(key='bad',host='wall',center_offset=1.,offset=2.),
             'center_offset conflicts with legacy offset'),
            (lambda q:q.opening.window(key='bad',host='wall',center_offset=1.,offset=2.),
             'center_offset conflicts with legacy offset'),
        ]:
            q=proposal()
            q.wall.segment(key='wall',start=(0,0),end=(4,0),thickness=.2,height=3.)
            with self.assertRaisesRegex(ValueError,needle):
                call(q)
        for method,phrase in [
            (Proposal.slab_rectangle,'相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高'),
            (Proposal.slab_polygon,'相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高'),
            (Proposal.opening_door,'窗/门中心沿墙起点距离，不是左边缘'),
            (Proposal.opening_window,'窗/门中心沿墙起点距离，不是左边缘'),
        ]:
            self.assertIn(phrase,method.__doc__)


    def test_sdk_v25_gsm_place_and_turn_stairs_proposal_contract(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        from openarchi import __version__, BuildContext, Proposal
        self.assertEqual(__version__, '0.5.0')
        snapshot = {'context': {'active_story': 0, 'selection': [], 'revision': 0},
                    'objects': [], 'surfaces': {'next_id': 14, 'surfaces': []}}
        p = Proposal(BuildContext(snapshot, {}))
        p.gsm.place(key='spiral', library_path='/abs/hsf/旋转楼梯',
                    object_name='旋转楼梯', position=(1.5, 2.0),
                    rotation_degrees=15.0, parameters={'height': 3.2},
                    story=None, layer=0, material='concrete')
        p.gsm.place(key='spiral_default_name', library_path='/abs/hsf/旋转楼梯',
                    parameters={'num_steps': 14})
        p.stair.u_turn(key='u', start=(0, 0), end=(3.2, 4.6), width=1.3,
                       total_rise=3.0, risers=18)
        p.stair.l_turn(key='l', start=(5, 0), end=(8.5, 4.0), width=1.3,
                       total_rise=2.8, risers=17, material='timber')
        art = p.artifact()
        self.assertEqual(art['version'], 1)
        self.assertEqual([c['name'] for c in art['creates']],
                         ['spiral', 'spiral_default_name', 'u', 'l'])
        gsm = art['creates'][0]['geometry']
        self.assertEqual(gsm['type'], 'gsm_object')
        inst = gsm['instance']
        self.assertEqual(inst['library_path'], '/abs/hsf/旋转楼梯')
        self.assertEqual(inst['object_name'], '旋转楼梯')
        self.assertEqual(inst['parameters'], {'height': 3.2})
        self.assertEqual(inst['position'], {'x': 1.5, 'y': 2.0})
        self.assertEqual(inst['rotation_degrees'], 15.0)
        self.assertEqual(art['creates'][1]['geometry']['instance']['object_name'], '旋转楼梯')
        self.assertEqual(art['creates'][2]['geometry']['type'], 'stair')
        self.assertEqual(art['creates'][2]['geometry']['kind'], 'u_turn')
        self.assertEqual(art['creates'][3]['geometry']['kind'], 'l_turn')
        self.assertEqual(art['creates'][3]['material'], 'timber')
        self.assertNotIn('kind', p.stair.straight(
            key='s', start=(0, 0), end=(4.8, 0), width=1.1, total_rise=3.2)
            and p.creates[-1]['geometry'])
        for call in [
            lambda q: q.gsm.place(key='bad', library_path='relative/hsf'),
            lambda q: q.gsm.place(key='bad', library_path='/abs/hsf',
                                  parameters={'height': float('nan')}),
            lambda q: q.stair.l_turn(key='bad', start=(0, 0), end=(8, 8),
                                     width=1.3, total_rise=3.0, risers=0),
        ]:
            with self.assertRaises(ValueError):
                call(Proposal(BuildContext(snapshot, {})))

    def test_sdk_surface_inheritance_from_context_and_top_level(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        from openarchi import BuildContext, Proposal
        # Dict shape under context.surfaces (matches `openarchi-cli.py script snapshot`).
        snap_ctx_dict = {
            'context': {
                'active_story': 0,
                'selection': [],
                'revision': 1,
                'surfaces': {
                    'next_id': 15,
                    'surfaces': [{'id': 14, 'name': 'savoye_green'}],
                },
            },
            'objects': [],
        }
        p1 = Proposal(BuildContext(snap_ctx_dict, {}))
        p1.wall.segment(key='w1', start=(0, 0), end=(4, 0), thickness=0.2, height=3.0,
                        material='savoye_green')
        self.assertEqual(p1._surface_id_for('savoye_green'), 14)
        p1.surface.define(name='terracotta', color=(180, 90, 60))
        self.assertEqual(p1._surface_id_for('terracotta'), 15)

        # Raw list shape under context.surfaces + None top-level surfaces.
        snap_ctx_list = {
            'context': {
                'active_story': 0,
                'selection': [],
                'revision': 2,
                'surfaces': [{'id': 16, 'name': 'custom_slate'}],
            },
            'surfaces': None,
            'objects': [],
        }
        p2 = Proposal(BuildContext(snap_ctx_list, {}))
        self.assertEqual(p2._surface_id_for('custom_slate'), 16)
        p2.surface.define(name='warm_oak', color=(150, 110, 70))
        self.assertEqual(p2._surface_id_for('warm_oak'), 17)

    def test_sdk_v050_morph_mesh_validation_and_artifact(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        from openarchi import __version__, BuildContext, Proposal
        self.assertEqual(__version__, '0.5.0')
        snapshot = {'context': {'active_story': 0, 'selection': [], 'revision': 0},
                    'objects': []}
        vertices = [[0, 0, 0], [2, 0, 0], [0, 2, 0], [0, 0, 2]]
        faces = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
        p = Proposal(BuildContext(snapshot, {}))
        key = p.morph.mesh(key='sloped_roof', vertices=vertices, faces=faces,
                           story=1, material='glass', semantic_key='roof.slope',
                           scope='envelope')
        self.assertEqual(key, 'sloped_roof')
        create = p.creates[-1]
        self.assertEqual(create['name'], 'sloped_roof')
        self.assertEqual(create['story'], 1)
        self.assertEqual(create['material'], 'glass')
        self.assertEqual(create['semantic_key'], 'roof.slope')
        self.assertEqual(create['scope'], 'envelope')
        self.assertEqual(create['geometry'], {
            'type': 'morph',
            'spec': {'vertices': [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.], [0., 0., 2.]],
                     'faces': faces},
        })
        for call in [
            lambda q: q.morph.mesh(key='bad', vertices=vertices[:3], faces=faces),
            lambda q: q.morph.mesh(key='bad', vertices=vertices, faces=faces[:3]),
            lambda q: q.morph.mesh(key='bad', vertices=vertices, faces=[[0, 1, 9]] * 4),
            lambda q: q.morph.mesh(key='bad', vertices=vertices, faces=[[0, 0, 1]] * 4),
            lambda q: q.morph.mesh(key='bad', vertices=[[0, 0, float('nan')]] + vertices[1:],
                                   faces=faces),
            lambda q: q.morph.mesh(key='bad', vertices=[[0, 0]] + vertices[1:], faces=faces),
        ]:
            with self.assertRaises(ValueError):
                call(Proposal(BuildContext(snapshot, {})))

    def test_two_stage_cross_module_morph_mesh_then_second_script_adds_slab(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        script_spec = importlib.util.spec_from_file_location(
            'openarchi_script_morph', REPO / 'scripts/openarchi-script.py')
        script_mod = importlib.util.module_from_spec(script_spec)
        script_spec.loader.exec_module(script_mod)
        try:
            binary = script_mod.resolve_cli_binary()
        except RuntimeError:
            self.skipTest('openarchi-cli binary not built yet')
        with tempfile.TemporaryDirectory() as root:
            with script_mod.HeadlessClient(cli=str(binary), project=root, new=True) as client:
                call = client.call
                stage1 = (
                    "def build(ctx, p):\n"
                    "    p.morph.mesh(key='kaufmann_slope',\n"
                    "        vertices=[[0,0,0],[4,0,0],[0,3,0],[0,0,2.5]],\n"
                    "        faces=[[0,2,1],[0,1,3],[1,2,3],[2,0,3]],\n"
                    "        story=0, material='concrete', semantic_key='roof.fallingwater',\n"
                    "        scope='slope')\n"
                )
                r1 = script_mod.run_semantic_script(call, stage1, persist_model=True)
                self.assertEqual(r1['state'], 'committed')
                stage2 = (
                    "def build(ctx, p):\n"
                    "    p.slab.rectangle(key='terrace', origin=(0, 0), width=4, depth=3,\n"
                    "        thickness=0.2, top_offset=0.0, material='concrete')\n"
                )
                r2 = script_mod.run_semantic_script(call, stage2, persist_model=True)
                self.assertEqual(r2['state'], 'committed')
                target = call('get_target', {})['result']['target']
                ctx = call('get_context', target)['result']
                page = call('query_model', {
                    'target': target,
                    'expected_revision': ctx['revision'],
                    'fields': ['id', 'kind', 'shape', 'semantic_key'],
                    'limit': 20,
                })['result']
                by_name = {e['kind']: e for e in page['elements']}
                self.assertEqual(set(by_name), {'Morph', 'Slab'})
                morph = by_name['Morph']
                self.assertEqual(morph['semantic_key'], 'roof.fallingwater')
                self.assertEqual(morph['shape']['kind'], 'Morph')
                self.assertEqual(morph['shape']['spec']['vertices'][3], [0.0, 0.0, 2.5])
                self.assertEqual(r2['revision'], r1['revision'] + 1)

    def test_two_stage_cross_module_script_inherits_custom_surface(self):
        sys.path.insert(0, str(REPO/'tools/python-sdk'))
        script_spec = importlib.util.spec_from_file_location(
            'openarchi_script_inherit', REPO / 'scripts/openarchi-script.py')
        script_mod = importlib.util.module_from_spec(script_spec)
        script_spec.loader.exec_module(script_mod)
        try:
            binary = script_mod.resolve_cli_binary()
        except RuntimeError:
            self.skipTest('openarchi-cli binary not built yet')
        with tempfile.TemporaryDirectory() as root:
            with script_mod.HeadlessClient(cli=str(binary), project=root, new=True) as client:
                call = client.call
                # Stage 1: define a custom surface and place a wall using it.
                stage1 = (
                    "def build(ctx, p):\n"
                    "    surf = p.surface.define(name='kaufmann_ochre', color=(212, 188, 148))\n"
                    "    p.wall.segment(key='w1', start=(0, 0), end=(5, 0), thickness=0.25, "
                    "height=3.0, material=surf)\n"
                )
                r1 = script_mod.run_semantic_script(call, stage1, persist_model=True)
                self.assertEqual(r1['state'], 'committed')

                # Stage 2: read fresh snapshot (context.surfaces) and reuse the custom surface
                # without redefining it, plus define a second surface.
                stage2 = (
                    "def build(ctx, p):\n"
                    "    p.wall.segment(key='w2', start=(0, 3), end=(5, 3), thickness=0.25, "
                    "height=3.0, material='kaufmann_ochre')\n"
                    "    s2 = p.surface.define(name='steel_slate', color=(70, 82, 92))\n"
                    "    p.wall.segment(key='w3', start=(0, 6), end=(5, 6), thickness=0.25, "
                    "height=3.0, material=s2)\n"
                )
                r2 = script_mod.run_semantic_script(call, stage2, persist_model=True)
                self.assertEqual(r2['state'], 'committed')

                target = call('get_target', {})['result']['target']
                ctx = call('get_context', target)['result']
                custom = {
                    s['name']: s['id']
                    for s in ctx['surfaces']['surfaces']
                    if s['name'] in ('kaufmann_ochre', 'steel_slate')
                }
                self.assertEqual(custom, {'kaufmann_ochre': 14, 'steel_slate': 15})
                page = call('query_model', {
                    'target': target,
                    'expected_revision': ctx['revision'],
                    'fields': ['id', 'material'],
                    'limit': 20,
                })['result']
                materials = {e['id']: e['material'] for e in page['elements']}
                self.assertEqual(sorted(materials.values()), [14, 14, 15])

class ScriptPlatformBoundary(unittest.TestCase):
    def test_windows_refuses_before_run_directory_or_process(self):
        spec = importlib.util.spec_from_file_location('script_platform_test', REPO / 'scripts/openarchi-script.py')
        workflow = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(workflow)
        host, persist = Mock(), Mock()
        with patch.object(workflow.os, 'name', 'nt'), \
             patch.object(workflow, 'load') as load, \
             patch.object(workflow.subprocess, 'Popen') as process:
            response = workflow.workflow(None, host, persist)
        host.assert_not_called()
        persist.assert_not_called()
        load.assert_not_called()
        process.assert_not_called()
        self.assertEqual(response['error']['code'], 'SCRIPT_PLATFORM_UNAVAILABLE')
        self.assertFalse(response['error']['model_changed'])

if __name__=='__main__':unittest.main()
