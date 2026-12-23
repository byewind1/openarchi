"""Direction 7 (v0.5.0) MCP end-to-end headless scenario with empty PYTHONPATH.

Drives scripts/openarchi-mcp.py directly over JSON-RPC stdio (no socket, no GUI,
no PYTHONPATH) using the built openarchi-cli binary and exercises:
  - initialize.instructions <= 2,500 UTF-8 bytes
  - get_design_brief <= 4,096 bytes
  - run_modeling_script (SDK v0.4.0 with semantic_key, scope, allowed_scopes)
  - query_model by semantic_keys and governance fields
  - audit_model_geometry(standard) 0 errors / 0 warnings
  - manage_branches fork -> switch -> edit -> BRANCH_NOT_BASE save guard -> commit
  - render_view_snapshot(control_pack=...) 4 aligned PNGs
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import unittest

READ_TIMEOUT = 120
ADAPTER_PORTS = (17890, 17891)


def assert_no_residual_listener(port):
    """Fail if anything still accepts loopback connections on `port`.

    A freshly bound socket wins only when no other socket is LISTENing on the
    address; an active listener holds the port and the bind raises. This is the
    same probe style the POSIX host tests use and is skipped on Windows.
    """
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    try:
        probe.bind(('127.0.0.1', port))
    except OSError as exc:
        raise AssertionError(
            'port %d still has a residual LISTEN after adapter exit: %s'
            % (port, exc))
    finally:
        probe.close()

REPO = Path(__file__).resolve().parents[2]
MCP = REPO / 'scripts' / 'openarchi-mcp.py'
SCRIPT_MODULE = REPO / 'scripts' / 'openarchi-script.py'


def resolve_cli():
    import importlib.util
    spec = importlib.util.spec_from_file_location('oa_script_v050', SCRIPT_MODULE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.resolve_cli_binary()


class McpClient:
    def __init__(self, cli, project):
        env = dict(os.environ)
        for key in ('DISPLAY', 'WAYLAND_DISPLAY', 'OPENARCHI_AUTOMATION_WRITE',
                    'OPENARCHI_AUTOMATION_PROJECT_DIR', 'OPENARCHI_AUTOMATION_JOURNAL_DIR',
                    'PYTHONPATH'):
            env.pop(key, None)
        env['OPENARCHI_CLI_BIN'] = str(cli)
        env['OPENARCHI_PROJECT'] = str(project)
        # Force UTF-8 stdio in the child (Windows default cp1252 emits 0x96).
        env['PYTHONUTF8'] = '1'
        env['PYTHONIOENCODING'] = 'utf-8'
        self.proc = subprocess.Popen(
            [sys.executable, str(MCP), '--project', str(project)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding='utf-8', bufsize=1, env=env)
        # Drain stderr concurrently so a full stderr pipe cannot deadlock the
        # child and this stdout reader (notably on Windows).
        self._stderr_lines = []
        self._stderr_thread = threading.Thread(
            target=self._drain_stderr, name='mcp-stderr', daemon=True)
        self._stderr_thread.start()
        self.next_id = 1
        self.init_result = self.send('initialize', {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'p7-v050-e2e', 'version': '1'}})
        self.send('notifications/initialized', notification=True)

    def _drain_stderr(self):
        try:
            for line in self.proc.stderr:
                self._stderr_lines.append(line)
        except (ValueError, OSError):
            pass

    def _read_line(self, timeout=READ_TIMEOUT):
        result = {}

        def read():
            result['line'] = self.proc.stdout.readline()

        reader = threading.Thread(target=read, name='mcp-stdout', daemon=True)
        reader.start()
        reader.join(timeout)
        if reader.is_alive():
            self.proc.kill()
            raise TimeoutError(
                'MCP stdout stalled for %ss (possible deadlock)' % timeout)
        return result.get('line', '')

    def send(self, method, params=None, notification=False):
        msg = {'jsonrpc': '2.0', 'method': method}
        if params is not None:
            msg['params'] = params
        if not notification:
            msg['id'] = self.next_id
            self.next_id += 1
        self.proc.stdin.write(json.dumps(msg) + '\n')
        self.proc.stdin.flush()
        if notification:
            return None
        line = self._read_line()
        assert line, 'MCP process closed stdout'
        reply = json.loads(line)
        assert 'error' not in reply, reply
        return reply['result']

    def call_tool(self, name, arguments):
        res = self.send('tools/call', {'name': name, 'arguments': arguments})
        return res

    def close(self):
        if self.proc:
            try:
                if self.proc.stdin and not self.proc.stdin.closed:
                    self.proc.stdin.close()
                try:
                    self.proc.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    self.proc.kill()
                    self.proc.wait(timeout=10)
            finally:
                self._stderr_thread.join(timeout=10)
                if self.proc.stdout and not self.proc.stdout.closed:
                    self.proc.stdout.close()
                if self.proc.stderr and not self.proc.stderr.closed:
                    self.proc.stderr.close()


SCRIPT = """
from openarchi import __version__

def build(ctx, p):
    assert __version__ == '0.4.0'
    p.set_allowed_scopes(['shell', 'interior'])
    p.wall.chain(
        key_prefix='ext',
        points=[(0, 0), (8, 0), (8, 6), (0, 6)],
        thickness=0.25, height=3.0, closed=True, align='outer',
        story=0, material='white_plaster', scope='shell',
    )
    p.tag_governance('ext_1', semantic_key='shell.south')
    p.slab.rectangle(
        key='slab_floor', origin=(0, 0), width=8, depth=6, thickness=0.20,
        top_offset=0.0, story=0, material='concrete',
        semantic_key='shell.floor', scope='shell',
    )
    p.wall.segment(
        key='int_1', start=(4, 1.5), end=(4, 4.5), thickness=0.15, height=2.8,
        story=0, material='plaster', semantic_key='int.divider', scope='interior',
    )
    p.zone.room(
        key='z_main', outline=[(0.5, 0.5), (7.5, 0.5), (7.5, 5.5), (0.5, 5.5)],
        space_name='Studio', purpose='studio', height=2.8, story=0,
        semantic_key='zone.studio', scope='interior',
    )
"""


class P7V050McpE2ETest(unittest.TestCase):
    def test_v050_mcp_headless_golden_path(self):
        cli = resolve_cli()
        root = Path(tempfile.mkdtemp(prefix='oa-p7-mcp-'))
        proj = root / 'project'
        cp_dir = root / 'control-pack'
        proj.mkdir(parents=True)
        cp_dir.mkdir(parents=True)
        client = McpClient(cli, proj)
        try:
            instr = client.init_result['instructions']
            self.assertLessEqual(len(instr.encode('utf-8')), 2500)

            tools = {t['name']: t for t in client.send('tools/list')['tools']}
            for expected in ('get_design_brief', 'set_element_governance',
                             'manage_branches', 'render_view_snapshot', 'query_model'):
                self.assertIn(expected, tools)
            self.assertIn('control_pack', tools['render_view_snapshot']['inputSchema']['properties'])
            self.assertIn('semantic_keys', tools['query_model']['inputSchema']['properties'])

            run_res = client.call_tool('run_modeling_script', {'script_code': SCRIPT})
            self.assertFalse(run_res['isError'], run_res)

            tgt = client.call_tool('get_target', {})['structuredContent']['target']
            rev = client.call_tool('get_context', tgt)['structuredContent']['revision']

            brief = client.call_tool('get_design_brief', {
                'target': tgt, 'expected_revision': rev, 'audit_profile': 'standard',
            })
            self.assertFalse(brief['isError'], brief)
            self.assertLessEqual(brief['structuredContent']['bytes'], 4096)

            audit = client.call_tool('audit_model_geometry', {
                'target': tgt, 'expected_revision': rev, 'profile': 'standard',
            })
            self.assertFalse(audit['isError'], audit)
            self.assertEqual(audit['structuredContent']['summary']['error_count'], 0)
            self.assertEqual(audit['structuredContent']['summary']['warning_count'], 0)

            q = client.call_tool('query_model', {
                'target': tgt, 'expected_revision': rev,
                'semantic_keys': ['shell.south', 'int.divider'],
                'fields': ['id', 'semantic_key', 'scope', 'manual_lock'],
                'limit': 10,
            })
            self.assertFalse(q['isError'], q)
            self.assertEqual(len(q['structuredContent']['elements']), 2)

            # Branch workflow via MCP
            self.assertFalse(client.call_tool('manage_branches', {
                'target': tgt, 'expected_revision': rev,
                'action': 'fork', 'name': 'mcp_opt',
            })['isError'])
            sw = client.call_tool('manage_branches', {
                'target': tgt, 'expected_revision': rev,
                'action': 'switch', 'name': 'mcp_opt',
            })['structuredContent']
            self.assertFalse(sw['is_on_base'])
            b_tgt, b_rev = sw['target'], sw['revision']

            save_blocked = client.call_tool('save_project', {
                'target': b_tgt, 'expected_revision': b_rev,
                'filename': 'model.openarchi.json',
            })
            self.assertTrue(save_blocked['isError'])
            self.assertEqual(save_blocked['structuredContent']['error']['code'], 'BRANCH_NOT_BASE')

            com = client.call_tool('manage_branches', {
                'target': b_tgt, 'expected_revision': b_rev,
                'action': 'commit', 'name': 'mcp_opt',
            })
            self.assertFalse(com['isError'], com)
            tgt = com['structuredContent']['target']
            rev = com['structuredContent']['revision']

            cp = client.call_tool('render_view_snapshot', {
                'target': tgt, 'expected_revision': rev,
                'view': {'kind': 'perspective_3d', 'eye_m': [-8.0, -7.5, 6.0],
                         'target_m': [4.0, 3.0, 1.5], 'fov_deg': 40.0},
                'max_width': 640,
                'control_pack': {'output_dir': str(cp_dir), 'prefix': 'mcp_'},
            })
            self.assertFalse(cp['isError'], cp)
            self.assertEqual(len(cp['structuredContent']['files']), 4)
            for ch in ('shaded', 'line', 'depth', 'id_mask'):
                self.assertTrue((cp_dir / f'mcp_{ch}.png').is_file())
        finally:
            client.close()
            if os.name == 'posix':
                for port in ADAPTER_PORTS:
                    assert_no_residual_listener(port)
            shutil.rmtree(root, ignore_errors=True)


if __name__ == '__main__':
    unittest.main()
