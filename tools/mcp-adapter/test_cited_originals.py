"""Actual SDK stdio/HTTP citation slice, default application Endpoint; no TaskGuard.

Create the protected fixture with the optional cited_originals Rust test exporter.
All originals/context/thresholds in that export are explicit software fixtures.
No installation, native GUI, AI modeling or regulatory acceptance is performed.
"""
import argparse
import asyncio
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from mcp.client.session import ClientSession
from test_default_authorization import transport


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


async def scenario(repo, fixture, root, kind):
    root.mkdir()
    project = root / 'project'
    shutil.copytree(fixture, project)
    metadata = json.loads((project / 'fixture.json').read_text())
    assert metadata['developer_fixture_only'] and not metadata['optional_task_guard']
    model = project / metadata['file']
    repository = project / metadata['repository']
    manifest = json.loads((repository / 'project.json').read_text())
    original = next(s for s in manifest['sources'] if s['id'] == metadata['original_sha256'])
    blob = repository / original['blob']['path']
    original_bytes = blob.read_bytes()
    (root / 'original-backup').write_bytes(original_bytes)
    (root / 'source-probe.json').write_text(json.dumps({'path': str(blob), 'original_sha256': digest(blob), 'scope': 'owned fixture only'}) + '\n')
    original_model_bytes = model.read_bytes()
    runtime = Path(tempfile.mkdtemp(prefix='oa-cited-sdk-', dir='/tmp'))
    socket_path = runtime / 'ipc/app.sock'
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1',
           'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root / 'journal'),
           'OPENARCHI_CONFIG_DIR': str(root / 'profile')}
    host_log = (root / 'host.log').open('w')
    host = subprocess.Popen([str(repo / 'target/debug/examples/automation_protocol_host'),
                             str(socket_path), str(model), '--application-host',
                             '--repository=' + str(repository)], env=env,
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=host_log)
    (root / 'runtime.json').write_text(json.dumps({'host_pid': host.pid, 'socket': str(socket_path), 'owned': True}) + '\n')
    operations = []
    try:
        for _ in range(200):
            assert host.poll() is None, 'owned host exited; inspect host.log'
            if socket_path.exists():
                break
            await asyncio.sleep(.02)
        else:
            raise AssertionError('owned endpoint not ready; do not launch another')
        async with transport(kind, root, socket_path) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                await client.list_tools()

                async def call(name, args, error=None):
                    # Persist identity before a possible write; an interrupted
                    # run is inspected from this ledger, never blindly replayed.
                    with (root / 'requests.jsonl').open('a') as ledger:
                        ledger.write(json.dumps({'phase': 'sent', 'tool': name, 'args': args}) + '\n')
                        ledger.flush()
                        os.fsync(ledger.fileno())
                    response = await client.call_tool(name, args)
                    value = response.structured_content
                    with (root / 'requests.jsonl').open('a') as ledger:
                        ledger.write(json.dumps({'phase': 'received', 'tool': name, 'result': value}) + '\n')
                    operations.append({'tool': name, 'result': value})
                    if error:
                        assert response.is_error and value['error']['code'] == error, (name, value)
                    else:
                        assert not response.is_error, (name, value)
                    return value

                target = (await call('get_target', {}))['target']
                await call('describe_command', {**target, 'command': 'constraint'})
                context = await call('get_context', target)
                assert context['permissions'] == ['read', 'write']
                start_revision = context['revision']

                async def geometry(revision):
                    entries, cursor = [], None
                    while True:
                        args = {'target': target, 'expected_revision': revision,
                                'design_scope': {'type': 'all'}, 'fields': ['id', 'name', 'shape'], 'limit': 100}
                        if cursor:
                            args['cursor'] = cursor
                        page = await call('query_model', args)
                        entries.extend(page['elements'])
                        cursor = page.get('next_cursor')
                        if not cursor:
                            return entries

                async def check(revision):
                    report = await call('query_project_rules', {
                        'target': target, 'expected_revision': revision, 'section': 'checks',
                        'offset': metadata['check_offset'], 'limit': 1})
                    assert report['compliance_verdict'] == 'not_evaluated'
                    row = report['entries'][0]
                    assert row['definition']['id'] == metadata['check_id']
                    return row

                before_geometry = await geometry(start_revision)
                assert len(before_geometry) == metadata['model_elements']
                before = await check(start_revision)
                assert before['original_verification']['status'] == 'verified'
                change = {'version': 1, 'creates': [], 'edits': [{'operation': 'constraint',
                          'edit': {'action': 'run', 'id': metadata['check_id'],
                                   'expected_sha256': before['expected_sha256']}}]}
                prepared = await call('prepare_discovered_change', {
                    'target': target, 'expected_revision': start_revision,
                    'expected_context_revision': context['context_revision'], 'change': change})
                request_id = 'original-cited-' + kind
                commit = {'target': target, 'preview_id': prepared['preview_id'], 'request_id': request_id}
                blob.write_bytes(b'Controlled corruption between SDK preview and commit')
                await call('commit_change', commit, 'CITED_ORIGINAL_UNAVAILABLE')
                await call('get_operation', {'target': target, 'request_id': request_id}, 'OPERATION_NOT_FOUND')
                assert (await call('get_context', target))['revision'] == start_revision
                assert await geometry(start_revision) == before_geometry
                blob.write_bytes(original_bytes)
                committed = await call('commit_change', commit)
                assert committed['status'] == 'committed'
                after_revision = committed['receipt']['revision_after']
                after = await check(after_revision)
                assert after['state'] == 'pass' and after['original_verification']['status'] == 'verified'
                assert after['report']['generation'] == before['report']['generation'] + 1
                assert await geometry(after_revision) == before_geometry
                # Repeating the original commit recovers its result, even with
                # the original absent. It cannot produce a second model effect.
                blob.unlink()
                recovered = await call('commit_change', commit)
                assert recovered['status'] == 'committed' and recovered['receipt'] == committed['receipt']
                assert (await call('get_context', target))['revision'] == after_revision
                unknown = await check(after_revision)
                assert unknown['state'] == 'unknown' and unknown['report'] == after['report']
                blob.write_bytes(original_bytes)
                # Actual native fixture insertion, not a TaskGuard hook.
                (root / 'manual-insertion.intent.json').write_text(json.dumps({'target': target, 'before_revision': after_revision, 'kind': 'owned fixture native insertion'}) + '\n')
                host.stdin.write(b'fixture:manual-edit\n')
                host.stdin.flush()
                ack = json.loads(await asyncio.wait_for(asyncio.to_thread(host.stdout.readline), 4))
                assert ack['success'] and ack['fixture_manual_revision'] == after_revision + 1
                user_context = await call('get_context', target)
                assert user_context['permissions'] == ['read']
                await call('prepare_discovered_change', {'target': target,
                    'expected_revision': user_context['revision'], 'change': change}, 'WRITE_AUTHORIZATION_SUSPENDED')
                original_result = await call('get_operation', {'target': target, 'request_id': request_id})
                assert original_result['status'] == 'committed'
                # Host is not asked to save; the protected input remains exact.
                assert model.read_bytes() == original_model_bytes
                result = {'transport': kind, 'entry': 'actual SDK -> default application Endpoint',
                          'optional_task_guard': False, 'target': target, 'input_sha256': digest(model),
                          'model_elements': len(before_geometry), 'original_request_id': request_id,
                          'source_change_refused_before_intent': True, 'same_id_recovered': True,
                          'geometry_preserved_by_cited_run': True, 'saved_report_retained_when_source_missing': True,
                          'native_user_insertion_stops_new_writes': True, 'new_revision_does_not_renew': True,
                          'native_package': 'not_run', 'real_AI': 'not_run', 'operations': operations}
                (root / 'result.json').write_text(json.dumps(result, ensure_ascii=False, indent=2) + '\n')
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n')
            host.stdin.flush()
            host.wait(timeout=5)
        host_log.close()
        shutil.rmtree(runtime)
        assert host.returncode == 0, 'owned host did not exit normally'


async def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--fixture', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    assert not args.output.exists(), 'preserve prior outcomes; use a new output'
    args.output.mkdir(parents=True)
    repo = Path(__file__).resolve().parents[2]
    for kind in ['stdio', 'http']:
        await scenario(repo, args.fixture.resolve(), args.output.resolve() / kind, kind)
    print('cited originals: actual SDK stdio + HTTP / default application Endpoint PASS', flush=True)


if __name__ == '__main__':
    asyncio.run(main())
