"""Execute an explicit Agent-authored plan through normal SDK operations; never invent/replay a plan."""
import argparse
import asyncio
import copy
import json
from pathlib import Path
from time import perf_counter
from mcp.client.session import ClientSession
from test_default_authorization import transport


async def main(args):
    root=Path(args.output).resolve();root.mkdir()
    plan=json.loads(Path(args.plan).read_text())
    calls=[]
    mass=args.geometry_kind=='mass'
    prepare_tool='prepare_mass_intent' if mass else 'prepare_spatial_intent'
    member_key='initial_mass_ids' if mass else 'initial_zone_ids'
    async with transport(args.kind,root,Path(args.socket)) as (read,write,*rest):
        async with ClientSession(read,write) as client:
            await client.initialize()
            tools=await client.list_tools()
            intent=next(t for t in tools.tools if t.name==prepare_tool)
            assert '$defs' in intent.input_schema, 'exact native typed schema required'
            assert any(t.name=='prepare_discovered_change' for t in tools.tools),'legacy modeling discovery regressed'
            async def call(name,arguments):
                sequence=len(calls)
                # Preserve original identity/arguments before any dispatch, including commit/Undo.
                (root/f'{sequence:02}-{name}-request.json').write_text(json.dumps(arguments,ensure_ascii=False,indent=2)+'\n')
                start=perf_counter();response=await client.call_tool(name,arguments)
                record={'name':name,'seconds':perf_counter()-start,'error':response.is_error,'result':response.structured_content}
                calls.append(record);(root/f'{sequence:02}-{name}-result.json').write_text(json.dumps(record,ensure_ascii=False,indent=2)+'\n')
                if response.is_error:
                    raise AssertionError((name,response.structured_content,'inspect original operation; never replay unknown'))
                return response
            target=(await call('get_target',{})).structured_content['target']
            async def context(): return (await call('get_context',target)).structured_content
            ctx=await context();assert ctx['permissions']==['read','write']
            source_token=ctx['project_sources']['sources_revision']
            async def model(scope):
                rows=[];cursor=None
                while True:
                    page=(await call('query_model',{'target':target,'expected_revision':(await context())['revision'],'fields':['id','name','story','layer','material','shape','slab_contour','wall_contour','opening_joinery','design_option'],'limit':30,'cursor':cursor,'design_scope':scope})).structured_content
                    rows.extend(page['elements']);cursor=page['next_cursor']
                    if cursor is None:return rows
            before=await model({'type':'all'})
            for image in plan['draft']['images']:
                result=await call('read_project_source',{'target':target,'expected_revision':ctx['revision'],'sources_revision':source_token,'source_id':'drawing:'+str(image['page']),'representation':'original'})
                assert result.structured_content['original_sha256']==image['sha256']
                assert any(item.type=='image' for item in result.content)
            async def prepare():
                current=await context()
                return (await call(prepare_tool,{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'expected_sources_revision':current['project_sources']['sources_revision'],'task_id':plan['task_id'],'draft':plan['draft']})).structured_content
            first=await prepare();await call('cancel_operation',{'target':target,'preview_id':first['preview_id']})
            assert (await context())['revision']==ctx['revision']
            second=await prepare()
            creation=(await call('commit_change',{'target':target,'preview_id':second['preview_id'],'request_id':plan['task_id']})).structured_content
            assert creation['status']=='committed'
            original=(await call('get_operation',{'target':target,'request_id':plan['task_id']})).structured_content
            assert original['status']=='committed'
            active=await context();task=active['design_process']['current_task'];assert task['id']==plan['task_id'] and task['entry']=='agent_proposal'
            alpha,beta=task['candidates'];created=await model({'type':'all'})
            by_id={e['id']:e for e in created}
            assert all(by_id[e['id']]==e for e in before),'original elements changed'
            beta_before=await model({'type':'option','id':beta['option']})
            alpha_before=await model({'type':'option','id':alpha['option']})
            edited_id=alpha[member_key][plan['feedback']['object_index' if mass else 'space_index']]
            old=next(e for e in alpha_before if e['id']==edited_id)
            spec=copy.deepcopy(old['shape']['spec'])
            if mass:
                spec['height']+=plan['feedback']['height_delta_m']
                parameters=spec
            else:
                top=max(p['y'] for p in spec['outline'])
                for point in spec['outline']:
                    if abs(point['y']-top)<1e-9:point['y']+=plan['feedback']['raise_top_y_m']
                spec['label_position']=None
                parameters={'space_name':old['name'],**spec}
            command='concept_mass' if mass else 'zone'
            await call('describe_command',{**target,'command':command})
            current=await context()
            feedback=(await call('prepare_discovered_change',{'target':target,'expected_revision':current['revision'],'expected_context_revision':current['context_revision'],'change':{'version':1,'creates':[],'edits':[{'operation':'update','target':{'kind':'existing','value':edited_id},'geometry':{'command':command,'parameters':parameters}}]}})).structured_content
            feedback_id=plan['feedback_request_id']
            await call('commit_change',{'target':target,'preview_id':feedback['preview_id'],'request_id':feedback_id})
            alpha_feedback=await model({'type':'option','id':alpha['option']})
            assert (await model({'type':'option','id':beta['option']}))==beta_before
            for element in alpha_feedback:
                if element['id']!=edited_id:assert element==next(e for e in alpha_before if e['id']==element['id'])
            await call('undo_operation',{'target':target,'request_id':feedback_id})
            assert (await model({'type':'option','id':alpha['option']}))==alpha_before
            result={'task_id':plan['task_id'],'creation_request_id':plan['task_id'],'feedback_request_id':feedback_id,'target':target,'source_reads':'actual SDK image content before prepare','before_elements':before,'created_elements':created,'alpha_before':alpha_before,'alpha_feedback':alpha_feedback,'beta_unchanged':beta_before,'edited_id':edited_id,'feedback_state':'undone; normal native Redo/save follows in product-path walk','calls':calls,'plan_authorship':plan.get('authorship'),'feedback_authorship':plan['feedback'].get('authorship'),'AI_judgement':'not an independent architectural acceptance; inspect model/feature oracle separately'}
            (root/'result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n')
            print(root/'result.json',flush=True)


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--geometry-kind',choices=['space','mass'],default='space');parser.add_argument('--socket',required=True);parser.add_argument('--plan',required=True);parser.add_argument('--output',required=True);parser.add_argument('--kind',choices=['stdio','http'],default='stdio')
    asyncio.run(main(parser.parse_args()))
