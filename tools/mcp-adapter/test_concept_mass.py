"""Default shared host SDK prism regression; explicit input copy, no TaskGuard/AI/native UI claim."""
import asyncio
import copy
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
    root.mkdir()
    runtime = tempfile.TemporaryDirectory(prefix='oa-ms-', dir='/tmp')
    path = Path(runtime.name) / 'ipc/app.sock'
    before_hash = hashlib.sha256(model.read_bytes()).hexdigest()
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1', 'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root / 'journal')}
    host = subprocess.Popen([str(repo / 'target/debug/examples/automation_protocol_host'), str(path), str(model), '--application-host'], env=env, stdin=subprocess.PIPE)
    calls = []
    try:
        for _ in range(200):
            assert host.poll() is None
            if path.exists():
                break
            await asyncio.sleep(.025)
        else:
            raise AssertionError('owned host not ready')
        async with transport(kind, root, path) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                await client.list_tools()
                async def call(name, args):
                    index = len(calls)
                    (root / f'{index:02}-{name}-request.json').write_text(json.dumps(args, ensure_ascii=False, indent=2)+'\n')
                    start = perf_counter()
                    response = await client.call_tool(name, args)
                    content = response.structured_content
                    record = {'tool': name, 'seconds': perf_counter()-start, 'error': response.is_error, 'result': content}
                    calls.append(record)
                    (root / f'{index:02}-{name}-result.json').write_text(json.dumps(record, ensure_ascii=False, indent=2)+'\n')
                    assert not response.is_error, (name, content, 'retain original identity; never replay unknown effects')
                    return content
                target = (await call('get_target', {}))['target']
                async def ctx():
                    return await call('get_context', target)
                initial = await ctx()
                assert initial['permissions'] == ['read', 'write'] and initial['active_design_option'] is None
                command = await call('describe_command', {**target, 'command': 'concept_mass'})
                assert command['concept_mass_semantics']['volume'].startswith('geometric envelope')
                async def model_rows(kind_filter=None):
                    rows = []
                    cursor = None
                    revision = (await ctx())['revision']
                    while True:
                        page = await call('query_model', {'target': target, 'expected_revision': revision, 'kind': kind_filter, 'fields': ['id', 'name', 'shape', 'design_option', 'quantities'], 'limit': 25, 'cursor': cursor})
                        rows.extend(page['elements'])
                        cursor = page['next_cursor']
                        if cursor is None:
                            return rows
                before = await model_rows()
                spec = {'outline': [{'x':50., 'y':50.}, {'x':58., 'y':50.}, {'x':58., 'y':56.}, {'x':50., 'y':56.}], 'holes': [[{'x':52., 'y':52.}, {'x':54., 'y':52.}, {'x':54., 'y':54.}, {'x':52., 'y':54.}]], 'height':6., 'bottom_offset':.5}
                change = {'version': 1, 'creates': [{'name':'controlled_concept_mass', 'story':0, 'layer':0, 'material':'plaster', 'geometry': {'command':'concept_mass', 'parameters':spec}}]}
                async def prepare(change):
                    current = await ctx()
                    return await call('prepare_discovered_change', {'target':target, 'expected_revision':current['revision'], 'expected_context_revision':current['context_revision'], 'change':change})
                cancelled = await prepare(change)
                await call('cancel_operation', {'target':target, 'preview_id':cancelled['preview_id']})
                assert (await ctx())['revision'] == initial['revision']
                preview = await prepare(change)
                identity = 'controlled-mass-create-'+kind
                creation = await call('commit_change', {'target':target, 'request_id':identity, 'preview_id':preview['preview_id']})
                assert creation['status'] == 'committed'
                assert (await call('get_operation', {'target':target, 'request_id':identity}))['status']=='committed'
                rows = await model_rows()
                new = next(e for e in rows if e['id'] not in {e['id'] for e in before})
                assert new['shape']['kind']=='ConceptMass' and new['shape']['spec']==spec
                assert new['quantities']['concept_volume_m3']==264. and new['quantities']['material_volume_m3'] is None and new['quantities']['space_volume_m3'] is None
                assert len(rows)==len(before)+1 and all(e==next(n for n in rows if n['id']==e['id']) for e in before)
                queried = await model_rows('Concept mass')
                assert any(e['id']==new['id'] for e in queried)
                feedback = copy.deepcopy(spec)
                feedback['height']=7.
                preview = await prepare({'version':1, 'edits':[{'operation':'update', 'target':{'kind':'existing','value':new['id']}, 'geometry':{'command':'concept_mass','parameters':feedback}}]})
                feedback_id='controlled-mass-feedback-'+kind
                await call('commit_change', {'target':target, 'preview_id':preview['preview_id'], 'request_id':feedback_id})
                updated=await model_rows()
                changed=next(e for e in updated if e['id']==new['id'])
                assert changed['shape']['spec']==feedback and changed['quantities']['concept_volume_m3']==308.
                assert all(e==next(n for n in updated if n['id']==e['id']) for e in before)
                await call('undo_operation', {'target':target,'request_id':feedback_id})
                undone=await model_rows()
                assert undone==rows
                current=await ctx()
                assert current['design_process']==initial['design_process']
                report={'transport':kind, 'entry':'default ApplicationHost/Endpoint/formal SDK; no TaskGuard', 'input':str(model), 'input_sha256':before_hash, 'target':target, 'creation_request_id':identity, 'feedback_request_id':feedback_id, 'before':before,'created':rows,'feedback':updated,'after_feedback_undo':undone,'calls':calls,'original_elements_and_task_preserved':True,'manual_controlled_geometry':True,'real_AI':'not_run','image_interpretation':'not_run','native_desktop':'not_run'}
                (root/'result.json').write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=10)
        runtime.cleanup()
    assert hashlib.sha256(model.read_bytes()).hexdigest()==before_hash
    return str(root/'result.json')


async def main():
    repo=Path(__file__).resolve().parents[2]
    model=Path(sys.argv[1]).resolve()
    root=Path(sys.argv[2]).resolve()
    root.mkdir()  # Refuse to overwrite an original request/result or replay an unknown write.
    for kind in ['stdio','http']:
        print(await scenario(repo,model,root/kind,kind),flush=True)


if __name__=='__main__':
    asyncio.run(main())
