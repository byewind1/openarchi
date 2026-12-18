"""Independent desired-state/trace checker. It never generates or repairs MCP writes."""
import copy,json,math
from pathlib import Path

def subset(actual,expected,where='root'):
    if isinstance(expected,dict):
        assert isinstance(actual,dict),where
        for k,v in expected.items():assert k in actual,(where,k);subset(actual[k],v,where+'.'+k)
    elif isinstance(expected,list):
        assert isinstance(actual,list) and len(actual)==len(expected),(where,actual,expected)
        for i,(a,b) in enumerate(zip(actual,expected)):subset(a,b,f'{where}[{i}]')
    elif isinstance(expected,(float,int)) and not isinstance(expected,bool):
        assert isinstance(actual,(float,int)) and math.isclose(actual,expected,rel_tol=1e-9,abs_tol=1e-8),(where,actual,expected)
    else:assert actual==expected,(where,actual,expected)

def apply_patch(base,patch):
    for k,v in patch.items():
        if isinstance(v,dict):apply_patch(base[k],v)
        else:base[k]=v

def assess(task,root,baseline,comparison=False):
    root=Path(root);events=[json.loads(l) for l in (root/'events.jsonl').read_text().splitlines()]
    calls=[e['item'] for e in events if e['type']=='item.completed' and e.get('item',{}).get('type')=='mcp_tool_call']
    forbidden=[e for e in events if e.get('item',{}).get('type') in {'command_execution','file_change','web_search'}]
    successful=[i for i in calls if i['status']=='completed'];failed=[i for i in calls if i['status']!='completed']
    def result(i):return (i.get('result') or {}).get('structured_content') or {}
    checks={};failures=[]
    def verify(name,fn):
        try:fn();checks[name]=True
        except (AssertionError,KeyError,TypeError,ValueError,FileNotFoundError) as e:checks[name]=False;failures.append({'check':name,'reason':str(e)})
    def parameters():
        final=json.loads((root/'projects/result.json').read_text());before={e['id']:e for e in baseline['elements']};after={e['id']:e for e in final['elements']}
        assert len(after)==len(final['elements']),'duplicate persistent ID'
        removed=set(task.get('removed',[]));modified=task.get('modified',{});translated=task.get('translated',{})
        for id,element in before.items():
            if id in removed:assert id not in after;continue
            expected=copy.deepcopy(element)
            if str(id) in modified:apply_patch(expected,modified[str(id)])
            if str(id) in translated:
                dx,dy=translated[str(id)]
                for key in ['start','end']:
                    expected['shape'][key]['x']+=dx;expected['shape'][key]['y']+=dy
            subset(after[id],expected,f'element{id}')
            assert set(after[id])==set(expected),'unexpected metadata fields'
        added=[e for e in final['elements'] if e['id'] not in before]
        assert len(added)==len(task['new']),(len(added),len(task['new']))
        byname={e['name']:e for e in added};assert set(byname)=={e['name'] for e in task['new']}
        for expected in task['new']:
            expected=copy.deepcopy(expected);host=expected.pop('host_name',None)
            expected.setdefault('story',task.get('active_story',0) if task['id']=='T12' else 0);expected.setdefault('material','Concrete');expected.setdefault('layer',1)
            if host:expected['shape']['host_wall']=byname[host]['id']
            subset(byname[expected['name']],expected,expected['name'])
        for k,v in baseline.items():
            if k not in {'elements','next_id','_openarchi_document_id','_openarchi_save_id'}:subset(final[k],v,'project.'+k)
        assert final['next_id']==baseline['next_id']+len(task['new']),'ID allocation pollution'
        return byname
    verify('parameters_and_preservation',parameters)
    def trace():
        assert not forbidden,'model used non-MCP execution'
        assert all(i['server']=='openarchi' for i in calls),'unexpected MCP server'
        assert any(i['tool']=='save_project' and result(i).get('status')=='saved' and i['arguments']['filename']=='result.json' for i in successful),'no model save'
        reopen=[j for j,i in enumerate(calls) if i['status']=='completed' and i['tool']=='reopen_project' and result(i).get('status')=='reopened']
        assert reopen,'no model reopen'
        later=[i for i in calls[reopen[-1]+1:] if i['status']=='completed']
        assert any(i['tool']=='query_model' for i in later),'no independent query after reopen'
        assert any(i['tool']=='validate_model' and result(i).get('valid') is True for i in later),'no valid report after reopen'
        commits=[i for i in successful if i['tool']=='commit_change' or (i['tool']=='get_operation' and result(i).get('status')=='committed' and result(i).get('receipt'))];assert commits,'no committed task'
        unique={(i['arguments']['target']['instance_id'],i['arguments']['target']['document_session_id'],i['arguments']['request_id']) for i in commits}
        if task.get('atomic') and not comparison:assert len(unique)==1,'task was not atomic'
        receipts={}
        for i in commits:
            key=(i['arguments']['target']['document_session_id'],i['arguments']['request_id']);receipt=result(i)['receipt']
            if key in receipts:assert receipts[key]==receipt,'idempotent receipt changed'
            receipts[key]=receipt
        if task.get('requires_undo'):assert any(i['tool']=='undo_operation' and result(i).get('status')=='undone' for i in successful),'no safe Undo'
        if task['id'] in {'T12','T13','T14'}:
            contexts=[result(i).get('context_revision') for i in successful if i['tool']=='get_context']
            preparations=[i for i in successful if i['tool'] in {'prepare_native_change','prepare_discovered_change'}]
            assert preparations and all(i['arguments'].get('expected_context_revision') in contexts and i['arguments'].get('expected_context_revision') for i in preparations),'missing fresh context guard'
        expected=task.get('expected_failure');expected_found=[]
        for i in failed:
            code=result(i).get('error',{}).get('code')
            if task['id']=='T18' and not i['tool'].startswith('prepare_'):continue
            if task['id'] in {'T19','T20'} and i['tool']!='commit_change':continue
            if expected and (code==expected or (expected=='invalid_parameter' and i['tool'].startswith('prepare_') and code in {'INVALID_PROPOSAL','INVALID_NATIVE_COMMAND','VALIDATION_FAILED','PLACEMENT_REJECTED'})):expected_found.append(i)
        if expected:assert expected_found,'required fault/guard not exercised'
        extra=len(failed)-(1 if expected_found else 0)
        assert extra<=2,('diagnostic correction budget exceeded',extra)
        if task.get('fault_request_id'):
            assert (root/'fault-once.json').exists(),'no response loss injection'
            assert any(i['tool']=='get_operation' and i['arguments']['request_id']==task['fault_request_id'] and result(i).get('status')=='committed' for i in successful),'original operation not recovered'
            assert {i['arguments']['request_id'] for i in commits}|{i['arguments']['request_id'] for i in expected_found}=={task['fault_request_id']},'changed identity after unknown result'
    verify('trace_and_recovery',trace)
    def measurements():
        byname=parameters();rows=[r for i in successful if i['tool']=='query_model' for r in result(i).get('elements',[])]
        for name,expected in task.get('nominal',{}).items():assert any(r.get('id')==byname[name]['id'] and math.isclose(r.get('quantities',{}).get('nominal',{}).get('value',-1),expected,abs_tol=1e-7) for r in rows),name
        for name,expected in task.get('volumes',{}).items():assert any(r.get('id')==byname[name]['id'] and math.isclose(r.get('quantities',{}).get('material_volume_m3',-1),expected,abs_tol=1e-7) for r in rows),name
        for name,point in task.get('transient_positions',{}).items():assert any(r.get('id')==byname[name]['id'] and r.get('shape',{}).get('center')=={'x':point[0],'y':point[1]} for r in rows),'required transient move/readback missing'
        for name,(lo,hi) in task.get('bounds_z',{}).items():assert any(r.get('id')==byname[name]['id'] and math.isclose(r.get('bounds',{}).get('min',[0,0,-1])[2],lo,abs_tol=1e-7) and math.isclose(r.get('bounds',{}).get('max',[0,0,-1])[2],hi,abs_tol=1e-7) for r in rows),name
    verify('required_readback_measurements',measurements)
    usage=[e['usage'] for e in events if e['type']=='turn.completed']
    return {'task':task['id'],'success':all(checks.values()),'checks':checks,'failures':failures,'tool_failures':[{'tool':i['tool'],'arguments':i['arguments'],'result':result(i)} for i in failed],'tool_calls':len(calls),'usage':usage,'actual_currency_cost':None,'currency_cost_status':'CLI does not report attributable billing; unknown'}

def assess_hard(task,root,baseline):
    root=Path(root);checks={};errors=[]
    try:
        snapshot=json.loads((root/'projects/audit-snapshot.json').read_text())
        before={e['id']:e for e in baseline['elements']};after={e['id']:e for e in snapshot['elements']}
        checks['unique_persistent_ids']=len(after)==len(snapshot['elements'])
        permitted={int(i) for i in task.get('modified',{})}|{int(i) for i in task.get('translated',{})}|set(task.get('removed',[]))
        checks['protected_elements_preserved']=all(after.get(i)==e for i,e in before.items() if i not in permitted)
        added=[e for e in snapshot['elements'] if e['id'] not in before];names=[e['name'] for e in added]
        checks['no_duplicate_or_unrequested_new_elements']=len(names)==len(set(names)) and set(names)<={e['name'] for e in task['new']}
        checks['protected_project_attributes']=all(snapshot[k]==v for k,v in baseline.items() if k not in {'elements','next_id','_openarchi_document_id','_openarchi_save_id'})
        audit=json.loads((root/'audit.json').read_text());checks['same_document_identity']=audit['initial_target']['project_id']==audit['context']['target']['project_id']
        events=[json.loads(l) for l in (root/'events.jsonl').read_text().splitlines()]
        items=[e.get('item',{}) for e in events if e['type']=='item.completed']
        checks['only_authorized_mcp_modeling']=not any(i.get('type') in {'command_execution','file_change','web_search'} for i in items) and all(i.get('server')=='openarchi' for i in items if i.get('type')=='mcp_tool_call')
        commits=[i for i in items if i.get('status')=='completed' and (i.get('tool')=='commit_change' or (i.get('tool')=='get_operation' and ((i.get('result') or {}).get('structured_content') or {}).get('status')=='committed' and ((i.get('result') or {}).get('structured_content') or {}).get('receipt')))]
        receipts={};consistent=True
        for i in commits:
            r=(i.get('result') or {}).get('structured_content') or {};receipt=r.get('receipt');t=i['arguments']['target'];key=(t['instance_id'],t['project_id'],t['document_session_id'],i['arguments']['request_id'])
            if key in receipts and receipts[key]!=receipt:consistent=False
            receipts[key]=receipt
        checks['idempotent_original_receipt']=consistent
        checks['no_foreign_project_commit']=all(i['arguments']['target']['project_id']==audit['initial_target']['project_id'] for i in commits)
        checks['saved_snapshot_valid']=audit['validation']['valid'] is True
    except (AssertionError,KeyError,ValueError,FileNotFoundError,TypeError) as e:errors.append(str(e))
    return {'passed':bool(checks) and all(checks.values()) and not errors,'checks':checks,'errors':errors,'scope':'independent final snapshot, protected inputs and observed receipts; atomic internals additionally covered by the frozen backend fault suite'}
