"""Scoped actual SDK/default-host regression; authored actions, no AI/native claim."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from mcp.client.session import ClientSession
from test_default_authorization import transport


async def scenario(repo, model, root, kind):
    root.mkdir()  # Existing requests/results are never replay permission.
    original = hashlib.sha256(model.read_bytes()).hexdigest()
    with tempfile.TemporaryDirectory(prefix='oa-space-figure-sdk-', dir='/tmp') as runtime:
        socket = Path(runtime) / 'ipc/app.sock'
        env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1', 'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root/'journal')}
        host = subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'), str(socket), str(model), '--application-host'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        calls = []
        try:
            for _ in range(200):
                assert host.poll() is None
                if socket.exists(): break
                await asyncio.sleep(.025)
            else: raise AssertionError('owned host unavailable; inspect original state')
            async with transport(kind, root, socket) as (read, write, *rest):
                async with ClientSession(read, write) as client:
                    await client.initialize()
                    await client.list_tools()

                    async def call(name, args, error=None):
                        index = len(calls)
                        (root/f'{index:02}-{name}-request.json').write_text(json.dumps(args, ensure_ascii=False, indent=2)+'\n')
                        response = await client.call_tool(name, args)
                        value = response.structured_content
                        record = {'tool': name, 'error': response.is_error, 'result': value}
                        calls.append(record)
                        (root/f'{index:02}-{name}-result.json').write_text(json.dumps(record, ensure_ascii=False, indent=2)+'\n')
                        if error: assert response.is_error and value['error']['code'] == error, (name, value)
                        else: assert not response.is_error, (name, value, 'query original operation; do not replay')
                        return value

                    target = (await call('get_target', {}))['target']
                    async def context(): return await call('get_context', target)
                    async def rows():
                        c = await context(); result, cursor = [], None
                        while True:
                            page = await call('query_model', {'target': target, 'expected_revision': c['revision'], 'fields': ['id', 'name', 'shape', 'story', 'design_option'], 'limit': 25, 'cursor': cursor})
                            result.extend(page['elements']); cursor = page['next_cursor']
                            if cursor is None: return result
                    async def figures():
                        c = await context(); result, offset = [], 0
                        while True:
                            page = await call('query_model_figures', {'target': target, 'expected_revision': c['revision'], 'offset': offset, 'limit': 4})
                            result.extend(page['figures']); offset = page['next_offset']
                            if offset is None: return result
                    async def links():
                        c = await context()
                        return await call('query_mass_spaces', {'target': target, 'expected_revision': c['revision'], 'offset': 0, 'limit': 4})
                    async def prepare(operation, edit, error=None):
                        c = await context()
                        return await call('prepare_discovered_change', {'target': target, 'expected_revision': c['revision'], 'expected_context_revision': c['context_revision'], 'change': {'version': 1, 'edits': [{'operation': operation, 'edit': edit}]}}, error)
                    async def commit(preview, identity):
                        value = await call('commit_change', {'target': target, 'preview_id': preview['preview_id'], 'request_id': identity})
                        assert value['status'] == 'committed'; return value

                    initial = await context(); before = await rows(); old_figures = await figures()
                    link = next(r for r in (await links())['links'] if r['link']['option'] == initial['active_design_option'])
                    assert link['status'] == 'Mass-space link is current'
                    zone = next(e for e in before if e['id'] == link['link']['zone'])
                    draft = {'action': 'create', 'name': 'Current candidate space quantities', 'definition': {'story': zone['story'], 'option': zone['design_option'], 'domain': 'zones'}}
                    await call('describe_command', {**target, 'command': 'diagram'})
                    proposal = await prepare('diagram', draft)
                    await call('cancel_operation', {'target': target, 'preview_id': proposal['preview_id']})
                    assert await rows() == before and await figures() == old_figures
                    create_id = 'candidate-space-figure-create-'+kind
                    await commit(await prepare('diagram', draft), create_id)
                    created = (await figures())[-1]
                    assert created['definition'] == draft['definition']
                    assert created['source_element_ids'] == [zone['id']]
                    assert created['mass_space_links'] == [link['link']]
                    assert abs(created['area_m2']-38.25) < 1e-8 and abs(created['volume_m3']-107.1) < 1e-8
                    assert await rows() == before
                    c = await context()
                    move = await call('prepare_discovered_change', {'target': target, 'expected_revision': c['revision'], 'expected_context_revision': c['context_revision'], 'change': {'version': 1, 'edits': [{'operation': 'move', 'targets': [{'kind': 'existing', 'value': link['link']['mass']}], 'offset': {'x': .25, 'y': 0.}}]}})
                    await commit(move, 'candidate-space-source-move-'+kind)
                    stale = (await figures())[-1]
                    assert stale['status'] == 'Figure is out of date' and stale['volume_m3'] == created['volume_m3']
                    rejected = await prepare('diagram', {'action': 'refresh', 'id': stale['id'], 'expected_sha256': stale['expected_sha256']}, 'VALIDATION_FAILED')
                    assert 'Update or detach' in rejected['error']['message']
                    current_link = (await links())['links'][0]
                    await commit(await prepare('mass_space', {'action': 'refresh', 'zone': zone['id'], 'expected_sha256': current_link['expected_sha256']}), 'candidate-space-link-refresh-'+kind)
                    assert (await figures())[-1]['status'] == 'Figure is out of date'
                    refresh_id = 'candidate-space-figure-refresh-'+kind
                    await commit(await prepare('diagram', {'action': 'refresh', 'id': stale['id'], 'expected_sha256': stale['expected_sha256']}), refresh_id)
                    fresh = (await figures())[-1]
                    assert fresh['id'] == created['id'] and fresh['generation'] == 2 and fresh['status'] == 'Figure matches model'
                    assert fresh['volume_m3'] == created['volume_m3']
                    actual = await rows()
                    assert all(e == next(n for n in actual if n['id'] == e['id']) for e in before if e['id'] not in [link['link']['mass'], zone['id']])
                    assert (await call('undo_operation', {'target': target, 'request_id': refresh_id}))['status'] == 'undone'
                    assert (await figures())[-1] == stale
                    # Real shared manual Editor mutation; fresh reads must not renew this grant.
                    host.stdin.write(b'fixture:manual-edit\n'); host.stdin.flush()
                    ack = json.loads(await asyncio.wait_for(asyncio.to_thread(host.stdout.readline), 4)); assert ack['success']
                    c = await context(); assert c['permissions'] == ['read'] and c['write_authorization']['status'] == 'suspended'
                    protected = await rows()
                    await prepare('diagram', {'action': 'refresh', 'id': stale['id'], 'expected_sha256': stale['expected_sha256']}, 'WRITE_AUTHORIZATION_SUSPENDED')
                    assert await rows() == protected
                    assert (await call('get_operation', {'target': target, 'request_id': create_id}))['status'] == 'committed'
                    (root/'result.json').write_text(json.dumps({'status': 'pass scoped candidate Zone source→association→figure', 'transport': kind, 'entry': 'formal SDK/default ApplicationHost/Endpoint, no TaskGuard', 'input_sha256': original, 'target': target, 'created': created, 'fresh': fresh, 'original_operations': [create_id, refresh_id], 'fresh_read_does_not_renew': True, 'actual_AI': 'not_run', 'native': 'not_run', 'calls': calls}, ensure_ascii=False, indent=2)+'\n')
        finally:
            if host.poll() is None:
                host.stdin.write(b'\n'); host.stdin.flush(); host.wait(timeout=10)
    assert hashlib.sha256(model.read_bytes()).hexdigest() == original
    return str(root/'result.json')


async def main():
    repo = Path(__file__).resolve().parents[2]
    model, root = (Path(p).resolve() for p in sys.argv[1:3])
    root.mkdir()
    for kind in ['stdio', 'http']: print(await scenario(repo, model, root/kind, kind), flush=True)


if __name__ == '__main__': asyncio.run(main())
