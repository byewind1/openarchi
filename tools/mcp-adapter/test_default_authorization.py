"""Actual SDK stdio/HTTP -> default Endpoint grant. No optional TaskGuard or AI claim."""
import asyncio
from contextlib import asynccontextmanager
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile

import httpx2
from mcp.client.session import ClientSession
from mcp.client.stdio import stdio_client, StdioServerParameters
from mcp.client.streamable_http import streamable_http_client


@asynccontextmanager
async def transport(kind, root, path):
    server = Path(__file__).with_name('server.py')
    if kind == 'stdio':
        async with stdio_client(StdioServerParameters(command=sys.executable, args=[str(server), '--socket', str(path)])) as streams:
            yield streams
        return
    with socket.socket() as reservation:
        reservation.bind(('127.0.0.1', 0))
        port = reservation.getsockname()[1]
    token = root / 'token'
    token.write_text('a' * 64)
    token.chmod(0o600)
    status = root / 'http-status.json'
    bridge = subprocess.Popen([sys.executable, str(server), '--socket', str(path), '--http-port', str(port), '--token-file', str(token), '--status-file', str(status)], stdout=subprocess.DEVNULL)
    try:
        for _ in range(200):
            assert bridge.poll() is None, 'owned bridge exited'
            if status.exists() and json.loads(status.read_text())['listening']:
                break
            await asyncio.sleep(.025)
        else:
            raise AssertionError('owned HTTP listener not ready')
        async with httpx2.AsyncClient(headers={'Authorization': 'Bearer ' + 'a' * 64}) as http:
            async with streamable_http_client(f'http://127.0.0.1:{port}/mcp', http_client=http) as streams:
                yield streams
    finally:
        bridge.terminate()
        bridge.wait(timeout=5)


async def scenario(repo, root, kind):
    root.mkdir()
    path = root / 'ipc/app.sock'
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1', 'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root / 'journal')}
    host = subprocess.Popen([str(repo / 'target/debug/examples/automation_protocol_host'), str(path)] + (['--application-host'] if '--application-host' in sys.argv else []), env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        for _ in range(100):
            assert host.poll() is None, 'owned host exited'
            if path.exists():
                break
            await asyncio.sleep(.02)
        async with transport(kind, root, path) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                await client.list_tools()
                async def call(name, args, error=None):
                    response = await client.call_tool(name, args)
                    content = response.structured_content
                    if error:
                        assert response.is_error and content['error']['code'] == error, (name, content)
                    else:
                        assert not response.is_error, (name, content)
                    return content
                target = (await call('get_target', {}))['target']
                await call('describe_command', {**target, 'command': 'wall'})
                change = {'version': 1, 'creates': [{'name': 'owned-wall', 'story': 0, 'layer': 1, 'material': 'concrete', 'geometry': {'command': 'wall', 'parameters': {'start': {'x': 0, 'y': 0}, 'end': {'x': 5, 'y': 0}, 'thickness': .2, 'height': 3}}}]}
                receipts = []
                for revision in range(2):
                    preview = await call('prepare_discovered_change', {'target': target, 'expected_revision': revision, 'change': change})
                    receipts.append(await call('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': f'owned-{revision}'}))
                pending = await call('prepare_discovered_change', {'target': target, 'expected_revision': 2, 'change': change})
                host.stdin.write(b'fixture:manual-edit\n')
                host.stdin.flush()
                ack = json.loads(await asyncio.wait_for(asyncio.to_thread(host.stdout.readline), 4))
                assert ack == {'fixture_manual_revision': 3, 'success': True}, ack
                before = await call('query_model', {'target': target, 'expected_revision': 3, 'fields': ['id', 'shape'], 'limit': 100})
                for _ in range(2):
                    context = await call('get_context', target)
                    assert context['revision'] == 3 and context['permissions'] == ['read'], context
                    assert context['write_authorization']['status'] == 'suspended', context
                    await call('prepare_discovered_change', {'target': target, 'expected_revision': 3, 'change': change}, 'WRITE_AUTHORIZATION_SUSPENDED')
                original = await call('get_operation', {'target': target, 'request_id': 'owned-1'})
                assert original['status'] == 'committed' and original['receipt'] == receipts[1]['receipt']
                cancelled = await call('cancel_operation', {'target': target, 'preview_id': pending['preview_id']})
                assert cancelled['status'] == 'cancelled'
                await call('undo_operation', {'target': target, 'request_id': 'owned-1'}, 'UNDO_CONFLICT')
                await call('save_project', {'target': target, 'expected_revision': 3, 'filename': 'unauthorized.json'}, 'WRITE_AUTHORIZATION_SUSPENDED')
                await call('invoke_workbench_command', {'target': target, 'expected_revision': 3, 'request_id': 'no-new-context-grant', 'command_id': 'project.space_options', 'parameters': {}}, 'WRITE_AUTHORIZATION_SUSPENDED')
                after = await call('query_model', {'target': target, 'expected_revision': 3, 'fields': ['id', 'shape'], 'limit': 100})
                assert after == before
                print(json.dumps({'transport': kind, 'optional_task_guard': False, 'application_host_shared_coordinator': '--application-host' in sys.argv, 'owned_sequence': 'pass', 'manual_edit_fresh_read_reprepare': 'suspended', 'original_operation_and_preview_cancel': 'pass', 'file_and_workbench_bypass': 'refused', 'user_model_preserved': True, 'real_ai': 'not_run'}), flush=True)
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n')
            host.stdin.flush()
        host.wait(timeout=5)


async def main():
    repo = Path(__file__).resolve().parents[2]
    with tempfile.TemporaryDirectory(prefix='oa-grant-', dir='/tmp') as directory:
        for kind in ['stdio', 'http']:
            await scenario(repo, Path(directory) / kind, kind)


if __name__ == '__main__':
    asyncio.run(main())
