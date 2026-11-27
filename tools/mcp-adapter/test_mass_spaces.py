"""Actual SDK/default-host association task; controlled actions, not AI or native acceptance."""
import asyncio
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from time import perf_counter
from mcp.client.session import ClientSession
from test_default_authorization import transport


async def scenario(repo, model, root, kind):
    root.mkdir()  # Never overwrite an earlier operation/result directory.
    runtime = tempfile.TemporaryDirectory(prefix='oa-ms-sdk-', dir='/tmp')
    socket = Path(runtime.name) / 'ipc/app.sock'
    original = hashlib.sha256(model.read_bytes()).hexdigest()
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1', 'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root/'journal')}
    host = subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'), str(socket), str(model), '--application-host'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    calls = []
    try:
        for _ in range(200):
            assert host.poll() is None
            if socket.exists():
                break
            await asyncio.sleep(.025)
        else:
            raise AssertionError('owned host unavailable; inspect, never replay unknown writes')
        async with transport(kind, root, socket) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                names = {t.name for t in (await client.list_tools()).tools}
                assert 'query_mass_spaces' in names

                async def call(name, args, error=None):
                    index = len(calls)
                    (root/f'{index:02}-{name}-request.json').write_text(json.dumps(args, ensure_ascii=False, indent=2)+'\n')
                    start = perf_counter()
                    response = await client.call_tool(name, args)
                    value = response.structured_content
                    record = {'tool': name, 'seconds': perf_counter()-start, 'error': response.is_error, 'result': value}
                    calls.append(record)
                    (root/f'{index:02}-{name}-result.json').write_text(json.dumps(record, ensure_ascii=False, indent=2)+'\n')
                    if error:
                        assert value['error']['code'] == error, (name, value)
                    else:
                        assert not response.is_error, (name, value, 'inspect original operation; do not replay')
                    return value

                target = (await call('get_target', {}))['target']

                async def context():
                    return await call('get_context', target)

                async def rows():
                    revision = (await context())['revision']
                    result, cursor = [], None
                    while True:
                        page = await call('query_model', {'target': target, 'expected_revision': revision, 'fields': ['id', 'name', 'shape', 'story', 'design_option'], 'limit': 25, 'cursor': cursor})
                        result.extend(page['elements'])
                        cursor = page['next_cursor']
                        if cursor is None:
                            return result

                async def links(**filters):
                    c = await context()
                    return await call('query_mass_spaces', {'target': target, 'expected_revision': c['revision'], 'offset': 0, 'limit': 4, **filters})

                async def prepare(edit, error=None):
                    c = await context()
                    return await call('prepare_discovered_change', {'target': target, 'expected_revision': c['revision'], 'expected_context_revision': c['context_revision'], 'change': {'version': 1, 'edits': [{'operation': 'mass_space', 'edit': edit}]}}, error)

                async def commit(proposal, request):
                    result = await call('commit_change', {'target': target, 'preview_id': proposal['preview_id'], 'request_id': request})
                    assert result['status'] == 'committed'

                initial = await context()
                before = await rows()
                source = next(e for e in before if e['shape']['kind'] == 'ConceptMass' and e['design_option'] == initial['active_design_option'])
                await call('describe_command', {**target, 'command': 'mass_space'})
                source_read = (await links(mass=source['id']))['source']
                draft = {'action': 'create', 'mass': source['id'], 'expected_source_sha256': source_read['expected_sha256'], 'name': 'SDK editable concept space', 'purpose': 'Unknown concept use', 'height': 2.8, 'assumption': 'Explicit single-level design assumption, not surveyed or approved use'}
                proposal = await prepare(draft)
                assert proposal['mass_space_change']['after'][0]['mass'] == source['id']
                assert await rows() == before
                await call('cancel_operation', {'target': target, 'preview_id': proposal['preview_id']})
                assert await rows() == before
                proposal = await prepare(draft)
                create_id = 'mass-space-create-'+kind
                await commit(proposal, create_id)
                record = next(r for r in (await links(mass=source['id']))['links'] if r['link']['assumption'] == draft['assumption'])
                assert record['status'] == 'Mass-space link is current'
                zone_id = record['link']['zone']
                created = await rows()
                zone = next(e for e in created if e['id'] == zone_id)
                assert zone['shape']['kind'] == 'Zone'
                zs, ms = zone['shape']['spec'], source['shape']['spec']
                assert (zs['outline'], zs['holes'], zs['bottom_offset'], zs['height']) == (ms['outline'], ms['holes'], ms['bottom_offset'], 2.8)
                assert all(e == next(n for n in created if n['id'] == e['id']) for e in before)
                c = await context()
                move = await call('prepare_discovered_change', {'target': target, 'expected_revision': c['revision'], 'expected_context_revision': c['context_revision'], 'change': {'version': 1, 'edits': [{'operation': 'move', 'targets': [{'kind': 'existing', 'value': source['id']}], 'offset': {'x': .25, 'y': 0.}}]}})
                move_id = 'mass-space-source-move-'+kind
                await commit(move, move_id)
                stale = next(r for r in (await links(zone=zone_id))['links'] if r['link']['zone'] == zone_id)
                assert stale['status'] == 'Mass-space source changed'
                moved = await rows()
                refresh_id = 'mass-space-refresh-'+kind
                await commit(await prepare({'action': 'refresh', 'zone': zone_id, 'expected_sha256': stale['expected_sha256']}), refresh_id)
                refreshed = await rows()
                updated = next(e for e in refreshed if e['id'] == zone_id)['shape']['spec']
                assert all(abs(a['x']+.25-b['x']) < 1e-9 and a['y'] == b['y'] for a, b in zip(zs['outline'], updated['outline'], strict=True))
                assert (await links(zone=zone_id))['links'][0]['status'] == 'Mass-space link is current'
                result = await call('undo_operation', {'target': target, 'request_id': refresh_id})
                assert result['status'] == 'undone'
                assert await rows() == moved
                assert (await links(zone=zone_id))['links'][0]['status'] == 'Mass-space source changed'
                # Existing operation undo is intentionally stricter than native history:
                # even an owned Undo advances revision, so older operations cannot auto-rebase.
                await call('undo_operation', {'target': target, 'request_id': move_id}, 'UNDO_CONFLICT')
                assert await rows() == moved
                assert (await call('get_operation', {'target': target, 'request_id': refresh_id}))['status'] == 'undone'
                assert (await call('get_operation', {'target': target, 'request_id': move_id}))['status'] == 'committed'
                draft['expected_source_sha256'] = (await links(mass=source['id']))['source']['expected_sha256']
                pending = await prepare(draft)
                host.stdin.write(b'fixture:manual-edit\n')
                host.stdin.flush()
                ack = json.loads(await asyncio.wait_for(asyncio.to_thread(host.stdout.readline), 4))
                assert ack['success']
                c = await context()
                assert c['permissions'] == ['read'] and c['write_authorization']['status'] == 'suspended'
                protected = await rows()
                # Reading current state (even the new source stamp) does not renew task authority.
                draft['expected_source_sha256'] = (await links(mass=source['id']))['source']['expected_sha256']
                await prepare(draft, 'WRITE_AUTHORIZATION_SUSPENDED')
                await call('commit_change', {'target': target, 'preview_id': pending['preview_id'], 'request_id': 'must-not-renew-'+kind}, 'REVISION_CONFLICT')
                assert (await context())['write_authorization']['status'] == 'suspended'
                await call('cancel_operation', {'target': target, 'preview_id': pending['preview_id']})
                assert await rows() == protected
                original_result = await call('get_operation', {'target': target, 'request_id': create_id})
                assert original_result['status'] == 'committed'
                report = {'transport': kind, 'entry': 'formal SDK/default ApplicationHost/Endpoint; no optional TaskGuard', 'input_sha256': original, 'target': target, 'source': source['id'], 'zone': zone_id, 'cancel_create_readback_source_refresh_immediate_undo': True, 'older_operation_after_revision_change': 'refused UNDO_CONFLICT with exact model retained', 'fresh_read_does_not_renew': True, 'original_identity_preserved': True, 'actual_AI': 'not_run', 'native': 'not_run', 'calls': calls}
                (root/'result.json').write_text(json.dumps(report, ensure_ascii=False, indent=2)+'\n')
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n')
            host.stdin.flush()
            host.wait(timeout=10)
        runtime.cleanup()
    assert hashlib.sha256(model.read_bytes()).hexdigest() == original
    return str(root/'result.json')


async def main():
    repo = Path(__file__).resolve().parents[2]
    model, root = (Path(p).resolve() for p in sys.argv[1:3])
    root.mkdir()
    for kind in ['stdio', 'http']:
        print(await scenario(repo, model, root/kind, kind), flush=True)


if __name__ == '__main__':
    asyncio.run(main())
