"""Official SDK protocol fixture; not real AI or native GUI evidence."""
import asyncio
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import socket
import json
import re
from mcp.client.stdio import stdio_client,StdioServerParameters
from mcp.client.session import ClientSession
from jsonschema import Draft202012Validator

async def main(mode="full"):
    repo=Path(__file__).resolve().parents[2]
    expected_capability=int(re.search(r'pub const CAPABILITY_VERSION: u32 = (\d+);',(repo/'src/automation.rs').read_text()).group(1))
    with tempfile.TemporaryDirectory(prefix='oa-sdk-live-',dir='/tmp') as folder:
        path=Path(folder)/'ipc/app.sock'
        env=os.environ.copy();env['OPENARCHI_AUTOMATION_WRITE']='1';env['OPENARCHI_AUTOMATION_JOURNAL_DIR']=str(Path(folder)/'journal')
        host=subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'),str(path)],env=env,stdin=subprocess.PIPE)
        try:
            for _ in range(50):
                if path.exists():break
                assert host.poll() is None,'host exited'
                await asyncio.sleep(.02)
            server=StdioServerParameters(command=sys.executable,args=[str(Path(__file__).with_name('server.py')),'--socket',str(path),'--catalog-mode',mode])
            async with stdio_client(server) as (read,write):
                async with ClientSession(read,write) as client:
                    await client.initialize()
                    tools=(await client.list_tools()).tools
                    schemas={t.name:t.input_schema for t in tools}
                    prepare_tool='prepare_discovered_change' if mode=='progressive' else 'prepare_native_change'
                    assert prepare_tool in schemas and ('prepare_native_change' if mode=='progressive' else 'prepare_discovered_change') not in schemas
                    if mode=='progressive': assert 'Geometry' not in schemas[prepare_tool]['$defs']
                    async def call(name,args):
                        result=await client.call_tool(name,args)
                        assert not result.is_error,(name,result)
                        return result.structured_content
                    target=(await call('get_target',{}))['target']
                    validation_args={'target':target,'expected_revision':0,'limit':10}
                    Draft202012Validator(schemas['validate_model']).validate(validation_args)
                    report=await call('validate_model',validation_args)
                    assert report['valid'] and report['input_checked'] and report['diagnostic_count']==0
                    instances=await call('list_instances',{});assert instances['instances'][0]['target']==target
                    assert len(instances['instances'][0]['build_identity']['binary_sha256'])==64
                    commands=await call('search_commands',{'target':target,'limit':50})
                    # Current native catalog, including implemented project commands; the old ten-entry count was a historical snapshot.
                    assert {entry['name'] for entry in commands['commands']} == {'wall','slab','column','beam','roof','stair','opening','polyline','zone','story_elevation','site_context','program','evidence','terrain','apply_site_boundary','detach_site_boundary'}
                    bad_limit=await client.call_tool('search_commands',{'target':target,'limit':101})
                    assert bad_limit.is_error and bad_limit.structured_content['error']['code']=='INVALID_LIMIT'
                    first=await call('search_commands',{'target':target,'limit':2})
                    second=await call('search_commands',{'target':target,'limit':2,'cursor':first['next_cursor']})
                    assert not ({c['name'] for c in first['commands']} & {c['name'] for c in second['commands']})
                    invalid=await client.call_tool('search_commands',{'target':target,'query':'wall','limit':2,'cursor':first['next_cursor']})
                    assert invalid.is_error and invalid.structured_content['error']['code']=='INVALID_CURSOR'
                    foreign=await client.call_tool('get_context',{**target,'project_id':'0'*64})
                    assert foreign.is_error and foreign.structured_content['error']['code']=='TARGET_MISMATCH'
                    assert 'command' in schemas['describe_command']['required']
                    descriptions={}
                    for entry in commands['commands']:
                        description=await call('describe_command',{**target,'command':entry['name']})
                        Draft202012Validator.check_schema(description['input_schema'])
                        descriptions[entry['name']]=description
                        assert 'Geometry' not in description['input_schema'].get('$defs',{})
                    p=lambda x,y:{'x':x,'y':y}
                    geometry=[
                        {'type':'wall','start':p(0,0),'end':p(8,0),'thickness':.2,'height':3},
                        {'type':'slab','outline':[p(0,0),p(8,0),p(8,6),p(0,6)],'holes':[[p(2,2),p(3,2),p(3,3),p(2,3)]],'thickness':.2},
                        {'type':'column','center':p(20,0),'section':{'section':'circular','diameter':.4},'height':3},
                        {'type':'beam','start':p(20,0),'end':p(25,0),'width':.3,'height':.5,'top_offset':3},
                        {'type':'roof','outline':[p(0,0),p(8,0),p(8,6),p(0,6)],'pivot_start':p(0,0),'pivot_end':p(8,0),'rise_left':True,'pitch_degrees':20,'thickness':.2,'pivot_offset':3},
                        {'type':'stair','start':p(12,0),'end':p(16.8,0),'width':1.1,'total_rise':3.2,'risers':18,'slab_thickness':.1,'handrail_height':1},
                        {'type':'opening','host':{'kind':'temporary','value':'wall'},'opening':'door','width':.9,'height':2.1,'sill':0,'offset':2},
                        {'type':'polyline','points':[p(0,10),p(4,10),p(4,12)]}]
                    for g in geometry:
                        Draft202012Validator(descriptions[g['type']]['input_schema']).validate(g)
                    change={'version':1,'creates':[{'name':g['type'],'story':0,'layer':1,'material':'concrete','geometry':g} for g in geometry]}
                    if mode=='progressive':
                        for c in change['creates']:
                            g=c['geometry']; c['geometry']={'command':g['type'],'parameters':{k:v for k,v in g.items() if k!='type'}}
                            Draft202012Validator(descriptions[g['type']]['parameters_schema']).validate(c['geometry']['parameters'])
                    context=await call('get_context',target)
                    assert context['capability_version']==expected_capability and context['view_relative_coordinates_supported'] is False and context['layers']
                    args={'target':target,'expected_revision':0,'expected_context_revision':context['context_revision'],'change':change}
                    stale=await client.call_tool(prepare_tool,{**args,'expected_context_revision':'stale'})
                    assert stale.is_error and stale.structured_content['error']['code']=='CONTEXT_CONFLICT'

                    Draft202012Validator(schemas[prepare_tool]).validate(args)
                    preview=await call(prepare_tool,args)
                    Draft202012Validator(descriptions['wall']['output_schema']).validate(preview)
                    cancelled=preview
                    assert (await call('cancel_operation',{'target':target,'preview_id':cancelled['preview_id']}))['status']=='cancelled'
                    rejected=await client.call_tool('commit_change',{'target':target,'preview_id':cancelled['preview_id'],'request_id':'cancelled'})
                    assert rejected.is_error and rejected.structured_content['error']['code']=='PREVIEW_NOT_FOUND'
                    preview=await call(prepare_tool,args)
                    commit={'target':target,'preview_id':preview['preview_id'],'request_id':'sdk-eight-types'}
                    # Handwritten fault injection, never an AI-success assertion: discard the actual commit response.
                    with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as dropped:
                        dropped.connect(str(path));dropped.sendall((json.dumps({'method':'commit_change','params':commit})+'\n').encode())
                    original=await call('get_operation',{'target':target,'request_id':'sdk-eight-types'})
                    assert original['status']=='committed'
                    receipt=await call('commit_change',commit)
                    assert len(receipt['receipt']['changed_ids'])==8
                    await call('commit_change',commit)
                    assert (await call('cancel_operation',{'target':target,'preview_id':preview['preview_id']}))['status']=='already_committed'
                    query={'region':{'min':[-100,-100,-100],'max':[100,100,100]},'target':target,'expected_revision':1,'fields':['id','kind','layer','material','bounds','quantities','validation'],'limit':100}
                    Draft202012Validator(schemas['query_model']).validate(query)
                    page=await call('query_model',query)
                    elements=page['elements'];assert len(elements)==8
                    assert page['summary']['count']==8 and page['page_quantities']['complete']
                    assert all(e['validation']['status']=='valid' for e in elements)
                    assert next(e for e in elements if e['kind']=='Polyline')['quantities']['material_volume_m3'] is None
                    assert next(e for e in elements if e['kind']=='Door')['quantities']['material_volume_m3'] is None
                    contour_args={'target':target,'expected_revision':1,'kind':'Slab','fields':['id','shape','slab_contour','wall_contour'],'limit':100}
                    Draft202012Validator(schemas['query_model']).validate(contour_args)
                    contour_page=await call('query_model',contour_args)
                    contour=contour_page['elements'][0]['slab_contour']
                    assert contour['points']==[p(0,0),p(8,0),p(8,6),p(0,6)]
                    assert contour['holes'][0]['points']==[p(2,2),p(3,2),p(3,3),p(2,3)]
                    assert contour_page['elements'][0]['wall_contour'] is None
                    assert {e['kind'] for e in elements}=={'Wall','Slab','Column','Beam','Roof','Stair','Door','Polyline'}
                    report=await call('validate_model',{'target':target,'expected_revision':1,'limit':10})
                    assert report['valid'] and report['inspected_elements']==8
                    # Story editing is a shared project edit, not a ninth
                    # geometry create. All eight current sources move in Z.
                    storychange={'version':1,'edits':[{'operation':'set_story_elevation','story':0,'elevation':0.3}]}
                    storyargs={'target':target,'expected_revision':1,'change':storychange}
                    Draft202012Validator(schemas[prepare_tool]).validate(storyargs)
                    storypreview=await call(prepare_tool,storyargs)
                    assert storypreview['story_changes'][0]['before_elevation_m']==0
                    assert storypreview['story_changes'][0]['after_elevation_m']==0.3
                    assert len(storypreview['changed_ids'])==8
                    storyreceipt=await call('commit_change',{'target':target,'preview_id':storypreview['preview_id'],'request_id':'sdk-story-elevation'})
                    assert len(storyreceipt['receipt']['changed_ids'])==8
                    query['expected_revision']=2
                    shifted=(await call('query_model',query))['elements']
                    oldbyid={e['id']:e for e in elements}
                    for element in shifted:
                        for side in ['min','max']:
                            assert abs(element['bounds'][side][2]-oldbyid[element['id']]['bounds'][side][2]-0.3)<1e-9
                    assert (await call('get_context',target))['stories'][0]['elevation']==0.3
                    assert (await call('undo_operation',{'target':target,'request_id':'sdk-story-elevation'}))['status']=='undone'
                    assert (await call('get_context',target))['stories'][0]['elevation']==0
                    refused=await client.call_tool('undo_operation',{'target':target,'request_id':'sdk-eight-types'})
                    assert refused.is_error and refused.structured_content['error']['code']=='UNDO_CONFLICT'
                    remove={'version':1,'edits':[{'operation':'remove','targets':[{'kind':'existing','value':e['id']} for e in elements]}]}
                    removal=await call(prepare_tool,{'target':target,'expected_revision':3,'change':remove})
                    await call('commit_change',{'target':target,'preview_id':removal['preview_id'],'request_id':'sdk-cleanup'})
                    query['expected_revision']=4;assert (await call('query_model',query))['elements']==[]
                    print(mode,'official SDK + generated schemas + eight native types + spatial/quantity queries + whole-project validation + response loss/retry/cancel + safe Undo passed; headless only')
        finally:
            host.communicate(b'quit\n',timeout=6)
            assert host.returncode==0

if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('--catalog-mode',choices=['full','progressive'],default='full');parser.add_argument('--task-guard-check',action='store_true');args=parser.parse_args()
    if args.task_guard_check:
        from test_task_guard_live import main as guard_main
        asyncio.run(guard_main())
    else:
        asyncio.run(main(args.catalog_mode))
