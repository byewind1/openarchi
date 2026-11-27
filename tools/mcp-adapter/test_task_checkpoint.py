"""Readonly real SDK stdio/HTTP checkpoint lookup on an explicit saved fixture.

Run the case writer once beforehand; this script never recreates an operation.
No optional TaskGuard, user application, AI invocation or remote grant is used.
"""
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


async def scenario(repo, case, scratch, kind):
    scratch.mkdir()
    path = scratch / 'ipc/app.sock'
    model = case / 'committed.openarchi.json'
    baseline = hashlib.sha256(model.read_bytes()).hexdigest()
    plan = json.loads((case / 'operation-plan.json').read_text())
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '0',
           'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(case / 'journal')}
    host = subprocess.Popen([str(repo / 'target/debug/examples/automation_protocol_host'),
                             str(path), str(model)] + (['--application-host'] if '--application-host' in sys.argv else []), env=env, stdin=subprocess.PIPE)
    try:
        for _ in range(200):
            assert host.poll() is None, 'owned host exited'
            if path.exists():
                break
            await asyncio.sleep(.025)
        else:
            raise AssertionError('owned fixture socket not ready')
        async with transport(kind, scratch, path) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                await client.list_tools()

                async def call(name, args):
                    result = await client.call_tool(name, args)
                    assert not result.is_error, (name, result.structured_content)
                    return result.structured_content

                target = (await call('get_target', {}))['target']
                started = perf_counter()
                context = await call('get_context', target)
                cold_ms = (perf_counter() - started) * 1000
                assert context['permissions'] == ['read'], context
                cp = context['design_task_operations']
                assert cp['status'] == 'available' and cp['total'] == 1, cp
                assert cp['task_id'] == plan['task_id']
                operation = cp['operations'][0]
                assert operation['original_target'] == plan['target']
                assert operation['operation_identity']['request_id'] == plan['request_id']
                assert operation['phase'] == 'committed' and operation['current_effect'] == 'AfterImage'
                lookup = await call('get_operation', {'target': target,
                    'request_id': plan['request_id'], 'original_target': operation['original_target']})
                assert lookup['status'] == 'committed' and lookup['operation_identity'] == operation['operation_identity']
                started = perf_counter()
                fresh = await call('get_context', target)
                hot_ms = (perf_counter() - started) * 1000
                assert fresh['design_task_operations'] == cp and fresh['permissions'] == ['read']
                assert fresh['revision'] == 0 and not fresh['undo_available']
                print(json.dumps({'transport': kind, 'default_optional_task_guard': False, 'application_host_shared_coordinator': '--application-host' in sys.argv,
                    'original_task_identity_discovery': 'pass', 'original_operation_lookup': 'pass',
                    'replay_or_regrant': False, 'context_cold_end_to_end_ms': cold_ms,
                    'context_hot_end_to_end_ms': hot_ms, 'real_ai': 'not_run'}), flush=True)
    finally:
        if host.poll() is None:
            host.stdin.write(b'quit\n')
            host.stdin.flush()
        host.wait(timeout=10)
    assert hashlib.sha256(model.read_bytes()).hexdigest() == baseline


async def main():
    repo = Path(__file__).resolve().parents[2]
    case = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix='oa-task-sdk-') as scratch:
        for kind in ['stdio', 'http']:
            await scenario(repo, case, Path(scratch) / kind, kind)


if __name__ == '__main__':
    asyncio.run(main())
