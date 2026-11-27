"""Actual default SDK source reads on one explicitly prepared saved case; no AI/TaskGuard."""
import asyncio
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from time import perf_counter
from mcp.client.session import ClientSession
from test_default_authorization import transport


async def scenario(repo, case, root, kind):
    root.mkdir()
    path = root / 'ipc/app.sock'
    model = case / 'context.openarchi.json'
    baseline = hashlib.sha256(model.read_bytes()).hexdigest()
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE':'0', 'OPENARCHI_AUTOMATION_JOURNAL_DIR':str(root/'journal')}
    host = subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'),str(path),str(model),'--application-host','--repository='+str(case/'repository')],env=env,stdin=subprocess.PIPE)
    reports=[]
    try:
        for _ in range(200):
            assert host.poll() is None, 'owned host exited'
            if path.exists(): break
            await asyncio.sleep(.025)
        else: raise AssertionError('fixture not ready')
        async with transport(kind,root,path) as (read,write,*rest):
            async with ClientSession(read,write) as client:
                await client.initialize()
                catalog=await client.list_tools()
                assert {'query_project_sources','read_project_source'} <= {t.name for t in catalog.tools}
                async def call(name,args):
                    start=perf_counter()
                    result=await client.call_tool(name,args)
                    assert not result.is_error,(name,result.structured_content)
                    reports.append({'tool':name,'seconds':perf_counter()-start})
                    return result
                target=(await call('get_target',{})).structured_content['target']
                ctx=(await call('get_context',target)).structured_content
                assert ctx['permissions']==['read'] and ctx['project_sources']['repository_attached']
                search=(await call('query_project_sources',{'target':target,'expected_revision':ctx['revision'],'offset':0,'limit':20,'query':''})).structured_content
                entries=search['entries']
                assert search['next_offset'] is None
                assert all(e['content_read'] is False for e in entries)
                token=search['source_context']['sources_revision']
                images=[e for e in entries if e['origin']=='drawing']
                notes=[e for e in entries if 'declared-concept-notes.md' in e['names']]
                html=[e for e in entries if e.get('format')=='html']
                assert len(images)==2 and len(notes)==2 and len({n['sha256'] for n in notes})==2
                reads=[]
                for entry in images+notes+html[:1]:
                    representation='original' if entry in images else 'text'
                    result=await call('read_project_source',{'target':target,'expected_revision':ctx['revision'],'sources_revision':token,'source_id':entry['source_id'],'representation':representation})
                    receipt=result.structured_content
                    assert receipt['complete_byte_read'] and receipt['original_sha256']==entry['sha256']
                    content=[item.model_dump(by_alias=True) for item in result.content]
                    assert len(content)==1
                    if entry in images:
                        assert content[0]['type']=='image'
                        payload=base64.b64decode(content[0]['data'],validate=True)
                        destination=root/(entry['source_id'].replace(':','-')+'.png')
                    else:
                        assert content[0]['type']=='text'
                        payload=content[0]['text'].encode()
                        destination=root/(entry['sha256']+'.txt')
                    assert hashlib.sha256(payload).hexdigest()==entry['sha256']==receipt['content_sha256']
                    destination.write_bytes(payload)
                    reads.append({'source_id':entry['source_id'],'names':entry['names'],'sha256':receipt['original_sha256'],'bytes':len(payload),'saved':str(destination),'receipt':receipt,'actual_MCP_content_type':content[0]['type'],'intent_understanding':'not_evaluated'})
                # Read the existing geometry/current-option context rather than recreate a project.
                model_result=(await call('query_model',{'target':target,'expected_revision':ctx['revision'],'fields':['id','name','shape','design_option'],'limit':10,'design_scope':{'type':'option','id':ctx['active_design_option']}})).structured_content
                assert model_result['summary']['count']>0
                after=(await call('get_context',target)).structured_content
                for field in ['revision','selection','active_design_option','design_process','write_authorization','project_sources']:
                    assert after[field]==ctx[field],field
                report={'transport':kind,'entry':'default ApplicationHost Endpoint; actual SDK transport; no TaskGuard','model':str(model),'model_sha256':baseline,'target':target,'source_context':ctx['project_sources'],'task':ctx['design_process'],'selected_model_page':model_result,'reads':reads,'calls':reports,'model_selection_authorization_unchanged':True,'AI_design':'not_run','image_modeling':'not_run','native_desktop':'not_run','measured_boundary':'actual source SDK request including all native byte ranges; not pure IO/GPU or AI time'}
                (root/'result.json').write_text(json.dumps(report,ensure_ascii=False,indent=2)+'\n')
                assert hashlib.sha256(model.read_bytes()).hexdigest()==baseline
    finally:
        if host.poll() is None:
            host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=10)
    return str(root/'result.json')


async def main():
    repo=Path(__file__).resolve().parents[2]
    case=Path(sys.argv[1]).resolve();root=Path(sys.argv[2]).resolve()
    root.mkdir() # Never overwrite/replay an existing evidence output.
    for kind in ['stdio','http']:
        print(await scenario(repo,case,root/kind,kind),flush=True)


if __name__=='__main__':asyncio.run(main())
