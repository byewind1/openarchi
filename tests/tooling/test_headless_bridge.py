"""Zero-resistance acceptance: MCP bridge defaults to headless, no socket, no PYTHONPATH.

Every assertion drives real subprocesses. Nothing opens a desktop window and no
Unix socket path is ever supplied: the bridge must auto-address openarchi-cli,
mount tools/python-sdk and run a 100-line semantic script end to end.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest

READ_TIMEOUT = 120

REPO = Path(__file__).resolve().parents[2]
MCP = REPO / 'scripts' / 'openarchi-mcp.py'
SCRIPT_MODULE = REPO / 'scripts' / 'openarchi-script.py'
VILLA = REPO / 'examples' / 'scripts' / 'villa_savoye_semantic.py'


def import_script_module():
    import importlib.util
    spec = importlib.util.spec_from_file_location('oa_script_headless', SCRIPT_MODULE)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def find_cli():
    """Same documented order the bridge uses; a missing binary is a hard failure."""
    module = import_script_module()
    return module.resolve_cli_binary()


def base_environment(cli, project):
    environment = dict(os.environ)
    for name in ('DISPLAY', 'WAYLAND_DISPLAY', 'OPENARCHI_AUTOMATION_WRITE',
                 'OPENARCHI_AUTOMATION_PROJECT_DIR', 'OPENARCHI_AUTOMATION_JOURNAL_DIR',
                 'PYTHONPATH'):
        environment.pop(name, None)
    environment['OPENARCHI_CLI_BIN'] = str(cli)
    environment['OPENARCHI_PROJECT'] = str(project)
    # Force UTF-8 stdio in the child: on Windows the default console codec is
    # cp1252, which would emit bytes like 0x96 that break the JSON-RPC reader.
    environment['PYTHONUTF8'] = '1'
    environment['PYTHONIOENCODING'] = 'utf-8'
    return environment


class McpSession:
    """Persistent MCP process with no --socket and no --headless flag."""

    def __init__(self, cli, project):
        self.process = subprocess.Popen(
            [sys.executable, str(MCP), '--project', str(project)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding='utf-8', bufsize=1, env=base_environment(cli, project))
        # Drain stderr in the background: a full stderr pipe would otherwise
        # block the child (and deadlock this reader) on Windows.
        self._stderr_lines = []
        self._stderr_thread = threading.Thread(
            target=self._drain_stderr, name='mcp-stderr', daemon=True)
        self._stderr_thread.start()
        self.next_id = 1
        self.initialize()

    def _drain_stderr(self):
        try:
            for line in self.process.stderr:
                self._stderr_lines.append(line)
        except (ValueError, OSError):
            pass

    def _read_line(self, timeout=READ_TIMEOUT):
        result = {}

        def read():
            result['line'] = self.process.stdout.readline()

        reader = threading.Thread(target=read, name='mcp-stdout', daemon=True)
        reader.start()
        reader.join(timeout)
        if reader.is_alive():
            self.process.kill()
            raise TimeoutError(
                'MCP stdout stalled for %ss (possible deadlock)' % timeout)
        return result.get('line', '')

    def send(self, method, params=None, notification=False):
        message = {'jsonrpc': '2.0', 'method': method}
        if params is not None:
            message['params'] = params
        if not notification:
            message['id'] = self.next_id
            self.next_id += 1
        self.process.stdin.write(json.dumps(message) + '\n')
        self.process.stdin.flush()
        if notification:
            return None
        line = self._read_line()
        assert line, 'MCP process closed stdout'
        reply = json.loads(line)
        assert 'error' not in reply, reply
        return reply['result']

    def initialize(self):
        result = self.send('initialize', {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'p55a-headless', 'version': '1'}})
        self.send('notifications/initialized', notification=True)
        return result

    def tool(self, name, arguments):
        return self.send('tools/call', {'name': name, 'arguments': arguments})

    def close(self):
        try:
            self.process.stdin.close()
        except (ValueError, OSError):
            pass
        try:
            code = self.process.wait(timeout=60)
        except subprocess.TimeoutExpired:
            self.process.kill()
            code = self.process.wait(timeout=10)
        self._stderr_thread.join(timeout=10)
        stderr = ''.join(self._stderr_lines)
        if not self.process.stdout.closed:
            self.process.stdout.close()
        if not self.process.stderr.closed:
            self.process.stderr.close()
        return code, stderr


def run_mcp(cli, project, messages):
    """One-shot MCP process for independent message batches."""
    environment = base_environment(cli, project)
    payload = ''.join(json.dumps(message) + '\n' for message in messages)
    child = subprocess.run(
        [sys.executable, str(MCP), '--project', str(project)],
        input=payload, text=True, encoding='utf-8', capture_output=True, timeout=420,
        env=environment)
    assert child.returncode == 0, child.stderr
    replies = [json.loads(line) for line in child.stdout.splitlines() if line.strip()]
    return replies, child.stderr


def initialize_messages(extra):
    return [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'p55a-headless', 'version': '1'}}},
        {'jsonrpc': '2.0', 'method': 'notifications/initialized'},
    ] + extra


class HeadlessBridge(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cli = find_cli()

    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix='oa-p55a-bridge-'))
        self.project = self.root / 'project'

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def test_default_headless_initialize_carries_bounded_instructions(self):
        replies, stderr = run_mcp(self.cli, self.project,
                                 initialize_messages([]))
        initialize = next(reply for reply in replies if reply.get('id') == 1)
        self.assertNotIn('error', initialize, initialize)
        instructions = initialize['result']['instructions']
        self.assertIsInstance(instructions, str)
        self.assertTrue(instructions.strip())
        self.assertLessEqual(len(instructions.encode()), 2560,
                             'MCP instructions must stay within 2.5 KB')
        for needle in ('run_modeling_script', 'audit_model_geometry', 'profile=standard',
                       'render_view_snapshot', 'arch_review', 'wall.chain',
                       'facade.ribbon_window', 'slab.parapet', 'column.grid',
                       'ramp.u_turn', 'zone.room'):
            self.assertIn(needle, instructions)
        # Headless really started: the CLI logs to stderr, never into the protocol.
        self.assertIn('serve-stdio', stderr)
        self.assertNotIn('Exception', stderr)

    def test_run_modeling_script_and_standard_audit_are_clean_without_socket(self):
        session = McpSession(self.cli, self.project)
        try:
            tools = session.send('tools/list')['tools']
            names = {tool['name'] for tool in tools}
            self.assertIn('run_modeling_script', names)
            runner = next(tool for tool in tools if tool['name'] == 'run_modeling_script')
            self.assertFalse(runner['annotations']['readOnlyHint'])
            self.assertIn('script_path', runner['inputSchema']['properties'])
            self.assertIn('script_code', runner['inputSchema']['properties'])

            call = session.tool('run_modeling_script', {'script_path': str(VILLA)})
            self.assertFalse(call['isError'], call)
            result = call['structuredContent']
            self.assertEqual(result['state'], 'committed')
            self.assertGreaterEqual(result['creates'], 1)
            self.assertEqual(result['source_version'], 2)
            self.assertTrue(result['saved'], 'headless runs persist the project model')
            self.assertTrue((self.project / 'model.openarchi.json').is_file())

            target = session.tool('get_target', {})['structuredContent']['target']
            context = session.tool('get_context', target)['structuredContent']
            audit = session.tool('audit_model_geometry', {
                'target': target, 'expected_revision': context['revision'],
                'profile': 'standard'})
            self.assertFalse(audit['isError'], audit)
            report = audit['structuredContent']
            self.assertEqual(report['summary']['error_count'], 0, report['findings'][:3])
            self.assertEqual(report['summary']['warning_count'], 0, report['findings'][:3])
            self.assertGreater(report['audited_elements'], 50,
                               'the semantic villa benchmark must really be modeled')
        finally:
            code, stderr = session.close()
        self.assertEqual(code, 0, stderr)
        self.assertIn('serve-stdio', stderr)
        self.assertNotIn('socket', stderr.lower())

    def test_thin_cli_headless_resolves_target_within_one_session(self):
        thin = REPO / 'scripts' / 'openarchi-cli.py'
        environment = base_environment(self.cli, self.project)
        for command in ('target', 'context', 'audit'):
            child = subprocess.run(
                [sys.executable, str(thin), '--headless', '--project', str(self.project),
                 command],
                text=True, encoding='utf-8', capture_output=True, timeout=180, env=environment)
            self.assertEqual(child.returncode, 0, (command, child.stdout, child.stderr))
            value = json.loads(child.stdout)
            self.assertNotIn('error', value, (command, value))
            self.assertIn('result', value)
        self.assertTrue(child.stderr.strip(), 'headless logs belong on stderr')
        self.assertIn('serve-stdio', child.stderr)

    def test_run_modeling_script_validates_its_arguments(self):
        for arguments in ({}, {'script_path': str(VILLA), 'script_code': 'def build(c,p): pass'},
                          {'script_code': 'x' * 20000}):
            replies, _ = run_mcp(self.cli, self.project, initialize_messages([
                {'jsonrpc': '2.0', 'id': 7, 'method': 'tools/call',
                 'params': {'name': 'run_modeling_script', 'arguments': arguments}}]))
            value = next(reply for reply in replies if reply.get('id') == 7)['result']
            self.assertTrue(value['isError'], value)
            self.assertEqual(value['structuredContent']['error']['code'], 'SCRIPT_FAILED')


if __name__ == '__main__':
    unittest.main()
