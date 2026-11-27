"""Finite linked-figure SDK regression on a protected copy; no actual AI/native-GPU claim."""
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


async def scenario(repo, model, root, kind, functional=False, axon=False, site=None):
    root.mkdir()
    runtime = tempfile.TemporaryDirectory(prefix='oa-fig-sdk-', dir='/tmp')
    socket = Path(runtime.name) / 'ipc/app.sock'
    original = hashlib.sha256(model.read_bytes()).hexdigest()
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '1', 'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(root / 'journal')}
    host = subprocess.Popen([str(repo / 'target/debug/examples/automation_protocol_host'), str(socket), str(model), '--application-host'], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    calls = []
    try:
        for _ in range(200):
            assert host.poll() is None
            if socket.exists(): break
            await asyncio.sleep(.025)
        else: raise AssertionError('owned host not ready; retain original requests')
        async with transport(kind, root, socket) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                await client.list_tools()
                async def call(name, args, error=None):
                    index = len(calls)
                    (root / f'{index:02}-{name}-request.json').write_text(json.dumps(args, ensure_ascii=False, indent=2)+'\n')
                    start = perf_counter()
                    response = await client.call_tool(name, args)
                    value = response.structured_content
                    record = {'tool': name, 'seconds': perf_counter()-start, 'error': response.is_error, 'result': value}
                    calls.append(record)
                    (root / f'{index:02}-{name}-result.json').write_text(json.dumps(record, ensure_ascii=False, indent=2)+'\n')
                    if error: assert value['error']['code'] == error, (name, value)
                    else: assert not response.is_error, (name, value, 'inspect original request identity; never replay unknown effects')
                    return value
                target = (await call('get_target', {}))['target']
                async def context(): return await call('get_context', target)
                initial = await context()
                assert initial['permissions'] == ['read', 'write']
                await call('describe_command', {**target, 'command': 'diagram'})
                async def model_rows():
                    revision = (await context())['revision']
                    rows, cursor = [], None
                    while True:
                        page = await call('query_model', {'target':target,'expected_revision':revision,'fields':['id','name','shape','design_option','story'],'limit':25,'cursor':cursor})
                        rows.extend(page['elements']); cursor=page['next_cursor']
                        if cursor is None: return rows
                before = await model_rows()
                async def figures():
                    ctx = await context()
                    return await call('query_model_figures', {'target':target,'expected_revision':ctx['revision'],'offset':0,'limit':4})
                async def prepare(edit, error=None):
                    ctx=await context()
                    return await call('prepare_discovered_change', {'target':target,'expected_revision':ctx['revision'],'expected_context_revision':ctx['context_revision'],'change':{'version':1,'edits':[{'operation':'diagram','edit':edit}]}},error)
                definition={'story':0,'option':None,'domain':'zones'}
                if functional: definition['presentation']={'type':'zone_functions','unknown_purposes':[]}
                if axon:
                    ids=sorted(e['id'] for e in before if e['shape']['kind']=='Zone' and e['story']==0 and e['design_option'] is None)
                    definition['presentation']={'type':'exploded_axon','offsets_mm':[{'element_id':eid,'xyz':[0,0,i*1000]} for i,eid in enumerate(ids)]}
                if site:
                    definition={'story':0,'option':None,'domain':'site','presentation':{'type':'site_location'} if site=='location' else {'type':'setback_study','distance_mm':3000,'assumption':'Explicit design study only; approval unknown'}}
                draft={'action':'create','name':'Shared figure · courtyard','definition':definition}
                preview=await prepare(draft)
                await call('cancel_operation', {'target':target,'preview_id':preview['preview_id']})
                assert (await figures())['figures']==[] and await model_rows()==before
                preview=await prepare(draft)
                request_id=('linked-site-'+site+'-create-' if site else 'linked-axon-create-' if axon else 'linked-function-create-' if functional else 'linked-figure-create-')+kind
                result=await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':request_id})
                assert result['status']=='committed'
                record=(await figures())['figures'][0]
                assert record['status']=='Figure matches model' and record['generation']==1
                assert record['definition']==definition and await model_rows()==before
                assert (await call('get_operation',{'target':target,'request_id':request_id}))['status']=='committed'
                if functional:
                    groups=record['function_groups'];assert len(groups)>1
                    assert sum(len(g['element_ids']) for g in groups)==len(record['source_element_ids'])
                    unknown=groups[0]['purpose']
                    style={'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':{'type':'zone_functions','unknown_purposes':[unknown]}}
                    preview=await prepare(style)
                    await call('cancel_operation',{'target':target,'preview_id':preview['preview_id']})
                    assert (await figures())['figures'][0]==record
                    preview=await prepare(style);annotation_id='linked-function-unknown-'+kind
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':annotation_id})
                    annotated=(await figures())['figures'][0]
                    assert annotated['id']==record['id'] and annotated['generation']==2
                    assert next(g for g in annotated['function_groups'] if g['purpose']==unknown)['color']==[160,160,160]
                    assert await model_rows()==before
                    source=next(e for e in before if e['id']==annotated['source_element_ids'][0])
                    params=copy.deepcopy(source['shape']['spec']);params['purpose']='SDK study (declared concept)';params['space_name']=source['name']
                    current=await context()
                    proposal=await call('prepare_discovered_change',{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'change':{'version':1,'edits':[{'operation':'update','target':{'kind':'existing','value':source['id']},'geometry':{'command':'zone','parameters':params}}]}})
                    source_id='linked-function-source-purpose-'+kind
                    await call('commit_change',{'target':target,'preview_id':proposal['preview_id'],'request_id':source_id})
                    stale=(await figures())['figures'][0];assert stale['status']=='Figure is out of date'
                    assert stale['function_groups']==annotated['function_groups']
                    proposal=await prepare({'action':'refresh','id':record['id'],'expected_sha256':stale['expected_sha256']})
                    refresh_id='linked-function-refresh-'+kind
                    await call('commit_change',{'target':target,'preview_id':proposal['preview_id'],'request_id':refresh_id})
                    record=(await figures())['figures'][0]
                    assert record['id']==annotated['id'] and record['generation']==3 and record['status']=='Figure matches model'
                    assert abs(record['area_m2']-annotated['area_m2'])<1e-9
                    assert next(g for g in record['function_groups'] if g['purpose']==params['purpose'])['element_ids']==[source['id']]
                    changed=await model_rows();assert all(e==next(n for n in changed if n['id']==e['id']) for e in before if e['id']!=source['id'])
                if axon:
                    assert record['function_groups']==[]
                    style=copy.deepcopy(definition['presentation'])
                    for off in style['offsets_mm']: off['xyz'][2]*=2
                    preview=await prepare({'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':style})
                    await call('cancel_operation',{'target':target,'preview_id':preview['preview_id']})
                    assert (await figures())['figures'][0]==record
                    preview=await prepare({'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':style})
                    configure_id='linked-axon-configure-'+kind
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':configure_id})
                    annotated=(await figures())['figures'][0]
                    assert annotated['generation']==2 and annotated['definition']['presentation']==style
                    assert annotated['area_m2']==record['area_m2'] and annotated['volume_m3']==record['volume_m3'] and await model_rows()==before
                    source=next(e for e in before if e['id']==record['source_element_ids'][0])
                    params=copy.deepcopy(source['shape']['spec']);params['height']+=.25;params['space_name']=source['name']
                    current=await context()
                    preview=await call('prepare_discovered_change',{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'change':{'version':1,'edits':[{'operation':'update','target':{'kind':'existing','value':source['id']},'geometry':{'command':'zone','parameters':params}}]}})
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'linked-axon-source-height-'+kind})
                    stale=(await figures())['figures'][0];assert stale['status']=='Figure is out of date'
                    preview=await prepare({'action':'refresh','id':record['id'],'expected_sha256':stale['expected_sha256']})
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'linked-axon-refresh-'+kind})
                    record=(await figures())['figures'][0]
                    assert record['id']==annotated['id'] and record['generation']==3 and record['status']=='Figure matches model'
                    assert abs(record['area_m2']-annotated['area_m2'])<1e-9 and record['volume_m3']>annotated['volume_m3']
                    changed=await model_rows();assert all(e==next(n for n in changed if n['id']==e['id']) for e in before if e['id']!=source['id'])
                if site:
                    summary=record['site_plan'];assert summary['boundary_approval']=='unknown' and summary['compliance']=='not_evaluated'
                    assert record['function_groups']==[]
                    if site=='setback':
                        assert summary['boundary_element_id'] in [e['id'] for e in before] and summary['inset_parts']>=0
                        changed_style=copy.deepcopy(definition['presentation']);changed_style['distance_mm']=5000
                        preview=await prepare({'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':changed_style})
                        await call('cancel_operation',{'target':target,'preview_id':preview['preview_id']});assert (await figures())['figures'][0]==record
                        preview=await prepare({'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':changed_style})
                        await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'linked-site-study-config-'+kind})
                        record=(await figures())['figures'][0];assert record['generation']==2 and record['definition']['presentation']==changed_style and await model_rows()==before
                        source_id=record['site_plan']['boundary_element_id']
                    else:
                        assert summary['boundary_element_id'] is None and summary['inset_area_m2'] is None
                        source_id=record['source_element_ids'][0]
                    annotated=record
                    current=await context()
                    preview=await call('prepare_discovered_change',{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'change':{'version':1,'edits':[{'operation':'move','targets':[{'kind':'existing','value':source_id}],'offset':{'x':1.0,'y':0.0}}]}})
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'linked-site-source-move-'+kind})
                    stale=(await figures())['figures'][0];assert stale['status']=='Figure is out of date'
                    preview=await prepare({'action':'refresh','id':record['id'],'expected_sha256':stale['expected_sha256']})
                    await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'linked-site-refresh-'+kind})
                    record=(await figures())['figures'][0];assert record['id']==annotated['id'] and record['generation']==annotated['generation']+1 and record['status']=='Figure matches model'
                    if site=='setback':
                        assert record['site_plan']['user_modified_boundary'] is True
                        assert record['site_plan']['declarations']==annotated['site_plan']['declarations']
                        assert abs(record['site_plan']['boundary_area_m2']-annotated['site_plan']['boundary_area_m2'])<1e-7
                    changed=await model_rows();assert all(e==next(n for n in changed if n['id']==e['id']) for e in before if e['id']!=source_id)
                # A manual edit in the test host represents the same shared Editor boundary,
                # not an optional TaskGuard and not a claim about native mouse delivery.
                host.stdin.write(b'fixture:manual-edit\n');host.stdin.flush()
                ack=json.loads(await asyncio.wait_for(asyncio.to_thread(host.stdout.readline),4))
                assert ack['success']
                ctx=await context();assert ctx['permissions']==['read'] and ctx['write_authorization']['status']=='suspended'
                after=await model_rows()
                await prepare({'action':'rename','id':record['id'],'expected_sha256':record['expected_sha256'],'name':'unauthorized'},'WRITE_AUTHORIZATION_SUSPENDED')
                if functional or axon or site: await prepare({'action':'configure','id':record['id'],'expected_sha256':record['expected_sha256'],'presentation':{'type':'model_quantities'}},'WRITE_AUTHORIZATION_SUSPENDED')
                assert await model_rows()==after
                original_result=await call('get_operation',{'target':target,'request_id':request_id})
                assert original_result['status']=='committed'
                await call('query_model_figures',{'target':target,'expected_revision':initial['revision'],'offset':0,'limit':1},'REVISION_CONFLICT')
                final=await figures();assert final['figures'][0]['name']==record['name']
                report={'functional':functional,'axon':axon,'site':site,'transport':kind,'entry':'default shared ApplicationHost/Endpoint/formal SDK; no optional TaskGuard','input_sha256':original,'target':target,'request_id':request_id,'figure':record,'create_cancel_readback':True,'model_unchanged_by_figure':True,'manual_edit_fresh_read_cannot_renew_authority':True,'source_input_preserved':True,'calls':calls,'actual_AI':'not_run','native_desktop':'not_run'}
                (root/'result.json').write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=10)
        runtime.cleanup()
    assert hashlib.sha256(model.read_bytes()).hexdigest()==original
    return str(root/'result.json')


async def main():
    repo=Path(__file__).resolve().parents[2]
    model=Path(sys.argv[1]).resolve();root=Path(sys.argv[2]).resolve()
    root.mkdir()  # Existing results do not authorize replay.
    flags=sys.argv[3:]
    assert sum(flag in flags for flag in ['--functional','--axon','--location','--setback'])<=1
    site='setback' if '--setback' in flags else 'location' if '--location' in flags else None
    for kind in ['stdio','http']: print(await scenario(repo,model,root/kind,kind,'--functional' in flags,'--axon' in flags,site),flush=True)


if __name__=='__main__': asyncio.run(main())
