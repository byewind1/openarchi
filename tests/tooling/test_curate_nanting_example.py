import copy
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/curate-nanting-example.py'
spec = importlib.util.spec_from_file_location('curate_example', SCRIPT)
curator = importlib.util.module_from_spec(spec)
spec.loader.exec_module(curator)
SEED = ROOT / 'assets/examples/archive/nanting-villa-zones-20261108.openarchi.json'


class CurationTests(unittest.TestCase):
    def test_allowlist_excludes_private_records_without_altering_geometry(self):
        seed = curator.load(SEED)
        source = curator.load(ROOT / 'assets/examples/nanting-villa.openarchi.json')
        source.update(_openarchi_document_id='private-document',
                      job_archive={'transcript': '/Us' 'ers/private/secret.txt'},
                      design_process={'private': 'private-question'})
        source['rules']['sources'] = [{'private': 'private-source'}]
        result = json.loads(curator.curate(source, seed))
        self.assertEqual(result['elements'], source['elements'])
        self.assertEqual(result['design_options'], source['design_options'])
        self.assertFalse(result['rules']['sources'])
        self.assertNotIn('private-', json.dumps(result))
        self.assertEqual(source['job_archive']['transcript'], '/Us' 'ers/private/secret.txt')

    def test_cited_current_or_historical_check_and_unreviewed_site_refuse(self):
        seed = curator.load(SEED)
        with self.assertRaises(ValueError):
            curator.curate(seed, seed)
        for check in [
            {'definition': {'basis': {'type': 'cited_requirement'}}},
            {'definition': {'basis': {'type': 'design_assumption'}},
             'report': {'input_definition': {'basis': {'type': 'cited_requirement'}}}},
        ]:
            with self.assertRaises(ValueError):
                curator.curate({**seed, 'rules': {'checks': [check]}}, seed)
        with self.assertRaises(ValueError):
            curator.curate({**seed, 'site': {'boundary': 'private survey'}}, seed)

    def test_public_seed_and_geometry_path_require_review_and_output_is_not_replaced(self):
        seed = curator.load(SEED)
        with self.assertRaises(ValueError):
            curator.curate(seed, {**seed, 'job_archive': {}})
        source = copy.deepcopy(seed)
        source['elements'][0]['name'] = '/Us' 'ers/private/unreviewed'
        with self.assertRaises(ValueError):
            curator.curate(source, seed)
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / 'existing.json'
            output.write_text('previous output, outcome unknown')
            before = SEED.read_bytes()
            result = subprocess.run([sys.executable, str(SCRIPT), '--source', str(ROOT / 'assets/examples/nanting-villa.openarchi.json'),
                                     '--seed', str(SEED), '--output', str(output)],
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(output.read_text(), 'previous output, outcome unknown')
            self.assertEqual(SEED.read_bytes(), before)
