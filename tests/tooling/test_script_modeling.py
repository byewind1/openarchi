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

@unittest.skipIf(os.name == "nt", "Unix receipts and process-group runner")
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

    def test_exception_and_timeout_leave_no_prepared_or_committed_model(self):
        for source,timeout,state in [('def build(ctx,p):\n raise ValueError("bad input")','3','build_failed'),
                                     ('def build(ctx,p):\n while True: pass','.1','timeout')]:
            with self.subTest(state=state),tempfile.TemporaryDirectory() as root:
                result,value=self.build(root,source,timeout=timeout)
                self.assertNotEqual(result.returncode,0)
                self.assertEqual(value['error']['state'],state)
                self.assertFalse((Path(root)/'run/prepare.json').exists())
                self.assertFalse(value['error']['model_changed'])

    def test_invalid_count_and_duplicate_keys_reject_without_partial_proposal(self):
        source='def build(ctx,p):\n p.mass.rectangle(key="same",origin=(0,0),width=1,depth=1,height=1)\n p.mass.rectangle(key="same",origin=(0,0),width=1,depth=1,height=1)'
        with tempfile.TemporaryDirectory() as root:
            result,value=self.build(root,source)
            self.assertNotEqual(result.returncode,0)
            self.assertFalse((Path(root)/'run/prepare.json').exists())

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
