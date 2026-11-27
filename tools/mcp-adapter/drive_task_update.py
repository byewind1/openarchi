"""Execute one explicit Agent-authored existing-candidate update; preserve original identities.
The driver reads sources/model but does not interpret them, invent geometry, or replay unknown writes.
"""
import argparse
import asyncio
import base64
import copy
import hashlib
import json
from pathlib import Path
from time import perf_counter
from mcp.client.session import ClientSession
from test_default_authorization import transport


async def main(args):
    root=Path(args.output).resolve();root.mkdir()
    plan=json.loads(Path(args.plan).read_text());calls=[]
    async with transport(args.kind,root,Path(args.socket)) as (read,write,*_):
        async with ClientSession(read,write) as client:
            await client.initialize();catalog=await client.list_tools()
            schema=next(t.input_schema for t in catalog.tools if t.name=='prepare_task_update')
            assert '$defs' in schema,'exact Rust typed schema required'
            async def call(name,arguments,expected_error=None):
                n=len(calls);stem=root/f'{n:02}-{name}'
                stem.with_name(stem.name+'-request.json').write_text(json.dumps(arguments,ensure_ascii=False,indent=2)+'\n')
                start=perf_counter();response=await client.call_tool(name,arguments)
                record={'name':name,'seconds':perf_counter()-start,'error':response.is_error,'result':response.structured_content}
                calls.append(record);stem.with_name(stem.name+'-result.json').write_text(json.dumps(record,ensure_ascii=False,indent=2)+'\n')
                if expected_error:
                    assert response.is_error and response.structured_content['error']['code']==expected_error,record
                else:assert not response.is_error,(record,'inspect original operation; never replay unknown')
                return response
            target=(await call('get_target',{})).structured_content['target']
            async def context():return (await call('get_context',target)).structured_content
            ctx=await context();assert ctx['permissions']==['read','write']
            assert ctx['design_process']['current_task']['id']==plan['task_id']
            token=ctx['project_sources']['sources_revision'];entries=[];offset=0
            while True:
                page=(await call('query_project_sources',{'target':target,'expected_revision':ctx['revision'],'expected_sources_revision':token,'query':'','offset':offset,'limit':20})).structured_content
                entries.extend(page['entries']);offset=page['next_offset']
                if offset is None:break
            reads=[]
            for source in plan['draft']['sources']:
                source_id=f"drawing:{source['page']}" if source['origin']=='drawing' else f"repository:{source['sha256']}"
                entry=next(e for e in entries if e['source_id']==source_id and e['sha256']==source['sha256'])
                response=await call('read_project_source',{'target':target,'expected_revision':ctx['revision'],'sources_revision':token,'source_id':source_id,'representation':'original' if source['origin']=='drawing' else 'text'})
                receipt=response.structured_content;assert receipt['original_sha256']==source['sha256'] and receipt['complete_byte_read']
                item=response.content[0]
                if item.type=='image':payload=base64.b64decode(item.data,validate=True);suffix='.png'
                else:assert item.type=='text';payload=item.text.encode();suffix='.txt'
                # This finite fixture uses PNG and exact UTF8 sources, no derived extraction or inferred hidden text.
                assert hashlib.sha256(payload).hexdigest()==source['sha256']==receipt['content_sha256']
                saved=root/(source_id.replace(':','-')+suffix);saved.write_bytes(payload)
                reads.append({'source_id':source_id,'sha256':source['sha256'],'names':entry['names'],'saved':str(saved),'receipt':receipt,'interpretation':'Agent-authored claims are separate from byte receipt'})
            async def model():
                elements=[];cursor=None
                while True:
                    page=(await call('query_model',{'target':target,'expected_revision':(await context())['revision'],'fields':['id','name','story','layer','material','shape','design_option','slab_contour','wall_contour','opening_joinery'],'limit':30,'cursor':cursor,'design_scope':{'type':'all'}})).structured_content
                    elements.extend(page['elements']);cursor=page['next_cursor']
                    if cursor is None:return elements
            before=await model();query=(await call('query_task_updates',{'target':target,'expected_revision':ctx['revision'],'offset':0,'limit':1})).structured_content
            draft=copy.deepcopy(plan['draft']);draft['expected_comparison']=query['comparison']['fingerprint']
            async def prepare():
                current=await context()
                return (await call('prepare_task_update',{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'expected_sources_revision':token,'task_id':plan['task_id'],'update_id':plan['update_id'],'draft':draft})).structured_content
            preview=await prepare();await call('cancel_operation',{'target':target,'preview_id':preview['preview_id']});assert await model()==before
            preview=await prepare()
            await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':plan['update_id']})
            operation=(await call('get_operation',{'target':target,'request_id':plan['update_id']})).structured_content;assert operation['status']=='committed'
            after=await model();affected=sorted(item['id'] for item in draft['updates']);assert len(before)==len(after)
            by_id={e['id']:e for e in after};assert all(by_id[e['id']]==e for e in before if e['id'] not in affected)
            assert sorted(e['id'] for e in before if by_id[e['id']]!=e)==affected
            current=await context();history=(await call('query_task_updates',{'target':target,'expected_revision':current['revision'],'offset':query['total'],'limit':1})).structured_content
            record=history['records'][0];assert record['record']['id']==plan['update_id'] and record['record']['affected_ids']==affected
            assert record['current_effect']=='Task update matches current elements'
            await call('undo_operation',{'target':target,'request_id':plan['update_id']});assert await model()==before
            current=await context();undone=(await call('query_task_updates',{'target':target,'expected_revision':current['revision'],'offset':query['total'],'limit':1})).structured_content
            assert undone['records'][0]['current_effect']=='Task update is not applied'
            result={'target':target,'task_id':plan['task_id'],'update_id':plan['update_id'],'sources':reads,'before_elements':before,'after_elements':after,'affected_ids':affected,'history':history,'undone_history':undone,'operation':operation,'calls':calls,'authorship':plan.get('authorship'),'state':'undone; actual workspace Redo/history/file-text Save follows','acceptance':'not end-user feedback or independent architectural judgment; check actual saved output/visual features separately'}
            (root/'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n');print(root/'result.json',flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--socket',required=True);parser.add_argument('--plan',required=True);parser.add_argument('--output',required=True);parser.add_argument('--kind',choices=['stdio','http'],default='stdio');asyncio.run(main(parser.parse_args()))
