"""Inventory integrity checks use synthetic bytes, never real drawing samples."""
import argparse
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

SCRIPT = Path(__file__).resolve().parents[2] / 'scripts/reconstruction-samples.py'
spec = importlib.util.spec_from_file_location('samples', SCRIPT)
samples = importlib.util.module_from_spec(spec)
spec.loader.exec_module(samples)


class SampleTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.manifest = self.root / 'inventory.json'
        self.manifest.write_text('{"schema_version":1,"samples":[]}')
        self.source = self.root / 'scan.bin'
        self.source.write_bytes(b'synthetic source, not a drawing')

    def args(self, **changes):
        values = dict(source=str(self.source), id='sample-1', project='building-a',
                      split='acceptance', authorization='Synthetic test fixture',
                      content='scan', kind='plan')
        values.update(changes)
        return argparse.Namespace(**values)

    def test_roundtrip_ready_then_source_and_reference_tampering(self):
        self.assertEqual(samples.add(self.manifest, self.args())['status'], 'pending')
        data = samples.read(self.manifest)
        reference = self.root / 'reference.json'
        reference.write_text('{"manual":true}')
        data['samples'][0].update(reference={'path': reference.name,
            'sha256': samples.fingerprint(reference)['sha256']},
            endpoint_tolerance_mm=15, manual_minutes=60)
        samples.write_atomic(self.manifest, data)
        self.assertEqual(samples.inspect(samples.read(self.manifest), self.manifest)['status'], 'ready')
        reference.write_text('changed')
        with self.assertRaisesRegex(ValueError, 'reference fingerprint'):
            samples.inspect(data, self.manifest)
        reference.write_text('{"manual":true}')
        self.source.write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'source fingerprint'):
            samples.inspect(data, self.manifest)

    def test_duplicate_and_cross_split_rejected_without_mutation(self):
        samples.add(self.manifest, self.args())
        before = self.manifest.read_bytes()
        with self.assertRaisesRegex(ValueError, 'duplicate source'):
            samples.add(self.manifest, self.args(id='sample-2'))
        self.assertEqual(self.manifest.read_bytes(), before)
        second = self.root / 'other.bin'
        second.write_bytes(b'another synthetic source')
        with self.assertRaisesRegex(ValueError, 'spans dataset splits'):
            samples.add(self.manifest, self.args(source=str(second), id='sample-2', split='train'))
        self.assertEqual(self.manifest.read_bytes(), before)

    def test_missing_asset_and_invalid_schema(self):
        samples.add(self.manifest, self.args())
        self.source.unlink()
        with self.assertRaises(FileNotFoundError):
            samples.inspect(samples.read(self.manifest), self.manifest)
        for data in (None, [], {'schema_version': True, 'samples': []},
                     {'schema_version': 2, 'samples': []}):
            with self.subTest(data=data), self.assertRaises(ValueError):
                samples.inspect(data, self.manifest)

    def test_invalid_tolerance_is_not_readiness(self):
        samples.add(self.manifest, self.args())
        data = samples.read(self.manifest)
        for value in (True, 0, -1, float('inf'), float('nan'), '10'):
            data['samples'][0]['endpoint_tolerance_mm'] = value
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, 'finite and positive'):
                samples.inspect(data, self.manifest)

    def test_failed_replace_keeps_manifest_and_removes_temp(self):
        before = self.manifest.read_bytes()
        with patch.object(samples.os, 'replace', side_effect=OSError('test disk failure')):
            with self.assertRaises(OSError):
                samples.add(self.manifest, self.args())
        self.assertEqual(self.manifest.read_bytes(), before)
        self.assertFalse(list(self.root.glob('.samples-*.tmp')))

    def test_cli_pending_and_no_overwrite_or_self_reference(self):
        before = self.manifest.read_bytes()
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(samples.main(['init', str(self.manifest)]), 1)
            self.assertEqual(samples.main(['check', str(self.manifest)]), 2)
        self.assertEqual(self.manifest.read_bytes(), before)
        with self.assertRaisesRegex(ValueError, 'Manifest cannot be a source'):
            samples.add(self.manifest, self.args(source=str(self.manifest)))
        self.assertEqual(self.manifest.read_bytes(), before)

    def test_relative_paths_survive_inventory_folder_move(self):
        samples.add(self.manifest, self.args(content='unknown'))
        moved = self.root / 'moved'
        moved.mkdir()
        self.source.rename(moved / self.source.name)
        self.manifest.rename(moved / self.manifest.name)
        report = samples.inspect(samples.read(moved / self.manifest.name), moved / self.manifest.name)
        self.assertEqual(report['status'], 'pending')
        self.assertIn('content/kind classification', report['pending'][0]['missing'])


if __name__ == '__main__':
    unittest.main()
