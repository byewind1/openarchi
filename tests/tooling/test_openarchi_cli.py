import importlib.util
import json
import os
from pathlib import Path
import socket
import tempfile
import threading
import unittest

spec = importlib.util.spec_from_file_location('oa_cli', Path(__file__).resolve().parents[2] / 'scripts/openarchi-cli.py')
cli = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cli)


class CliSafety(unittest.TestCase):
    @unittest.skipUnless(os.name == "posix", "requires POSIX AF_UNIX host socket")
    def test_catalog_install_requires_receipt_but_installed_query_is_readonly(self):
        with self.assertRaises(ValueError):
            cli.call('/not-present','inspect_surface_catalog',{'action':{'kind':'install'}})
        with self.assertRaises(ValueError):
            cli.call('/not-present','inspect_surface_catalog',{'action':{'kind':'update'}})
        result=cli.call('/not-present','inspect_surface_catalog',{'action':{'kind':'list_installed'}})
        self.assertEqual(result['error']['code'],'HOST_UNAVAILABLE')
        self.assertTrue(result['error']['retry_safe'])

    @unittest.skipUnless(os.name == "posix", "requires POSIX AF_UNIX host socket")
    def test_write_requires_original_record_and_existing_record_cannot_replay(self):
        with tempfile.TemporaryDirectory() as root:
            record = str(Path(root) / 'request.json')
            params = {'request_id': 'original', 'target': {'project_id': 'project'}}
            with self.assertRaises(ValueError):
                cli.call('/not-present', 'commit_change', params)
            response = cli.call('/not-present', 'commit_change', params, record)
            self.assertEqual(response['error']['code'], 'HOST_UNAVAILABLE')
            self.assertEqual(json.loads(Path(record).read_text())['request']['params'], params)
            with self.assertRaises(FileExistsError):
                cli.call('/not-present', 'commit_change', params, record)
            with self.assertRaises(ValueError):
                cli.call('/not-present', 'future_unknown_mutation', {})

    @unittest.skipUnless(os.name == "posix", "requires POSIX AF_UNIX host socket")
    def test_lost_and_malformed_responses_are_unknown_and_never_retried(self):
        for body in [b'', b'{"result":{}}', b'{"result":{},"error":{}}\n', b'[]\n']:
            with self.subTest(body=body), tempfile.TemporaryDirectory() as root:
                path = str(Path(root) / 's')
                server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                server.bind(path)
                server.listen()
                seen = []
                def serve():
                    with server:
                        stream, _ = server.accept()
                        with stream:
                            seen.append(stream.recv(65536))
                            stream.sendall(body)
                worker = threading.Thread(target=serve)
                worker.start()
                record = str(Path(root) / 'original.json')
                response = cli.call(path, 'commit_change', {'request_id': 'same'}, record)
                worker.join(timeout=2)
                self.assertFalse(worker.is_alive())
                self.assertEqual(len(seen), 1)
                self.assertEqual(response['error']['code'], 'OUTCOME_UNKNOWN')
                self.assertFalse(response['error']['retry_safe'])
                self.assertEqual(response['error']['request_id'], 'same')
                self.assertEqual(json.loads(Path(record + '.response.json').read_text()), response)

    @unittest.skipUnless(os.name == "posix", "requires POSIX AF_UNIX host socket")
    def test_audit_model_geometry_is_readonly_and_aliased(self):
        self.assertIn('audit_model_geometry', cli.READ_ONLY)
        self.assertEqual(cli.ALIASES['audit'], 'audit_model_geometry')
        result = cli.call('/not-present', 'audit_model_geometry',
                          {'target': {}, 'expected_revision': 0})
        self.assertEqual(result['error']['code'], 'HOST_UNAVAILABLE')
        self.assertTrue(result['error']['retry_safe'])

    @unittest.skipUnless(os.name == "posix", "requires POSIX AF_UNIX host socket")
    def test_design_brief_and_oadp_queries_are_readonly_without_receipt(self):
        readonly_methods = [
            'get_design_brief',
            'oa_inspect_design_context',
            'oa_audit_architecture',
            'oa_capture_annotated_view',
        ]
        for method in readonly_methods:
            with self.subTest(method=method):
                self.assertIn(method, cli.READ_ONLY)
                self.assertIn(method, cli.HEADLESS_TARGET_METHODS)
                result = cli.call('/not-present', method, {'target': {}, 'expected_revision': 0})
                self.assertEqual(result['error']['code'], 'HOST_UNAVAILABLE')
                self.assertTrue(result['error']['retry_safe'])
        self.assertEqual(cli.ALIASES['brief'], 'get_design_brief')
        self.assertEqual(cli.ALIASES['branch'], 'manage_branches')
        self.assertNotIn('manage_branches', cli.READ_ONLY)
        with self.assertRaises(ValueError):
            cli.call('/not-present', 'manage_branches', {'action': 'list'})

    def test_invalid_payload_is_rejected_before_record_or_connection(self):
        with tempfile.TemporaryDirectory() as root:
            record = str(Path(root) / 'request.json')
            for params in [{'x': float('nan')}, {'x': 'a' * 65536}]:
                with self.assertRaises(ValueError):
                    cli.call('/not-present', 'prepare_native_change', params, record)
                self.assertFalse(Path(record).exists())


if __name__ == '__main__':
    unittest.main()
