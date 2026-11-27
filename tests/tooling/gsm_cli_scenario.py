"""Real CLI subprocess → live ApplicationHost; private GSM path supplied by harness."""
import copy
import json
from pathlib import Path
import subprocess
import sys
import os
import math

cli, endpoint, folder, source, converter, tool_hash = sys.argv[1:]
folder = Path(folder)
log = []
stock=os.environ.get('OPENARCHI_GSM_STOCK_OBJECT')
height=os.environ.get('OPENARCHI_GSM_HEIGHT_PARAMETER') or ('zzyzx' if stock else 'height')



def run(command, params=None, method=None, ok=True):
    args = [sys.executable, cli, '--socket', endpoint, '--timeout', '60', command]
    if method:
        args.append(method)
    if command in {'prepare', 'commit', 'undo', 'cancel'}:
        args += ['--receipt', str(folder / f'request-{len(log)}.json')]
    completed = subprocess.run(args, input=json.dumps(params or {}), text=True,
                               capture_output=True, timeout=65)
    response = json.loads(completed.stdout)
    log.append({'command': command, 'method': method, 'params': params, 'response': response})
    (folder / 'cli-evidence.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))
    assert (completed.returncode == 0) == ok, response
    assert ('error' not in response) == ok, response
    return response.get('result', response)


target = run('target')['target']
context = run('context', target)
run('commands', {'target': target, 'query': 'gsm', 'limit': 10})
run('describe', {**target, 'command': 'gsm_object'})
run('describe', {**target, 'command': 'inspect_gsm_library'})
dependencies=[]
if stock:
    installations=run('call',{},method='detect_gsm_libraries')
    dependencies=installations[0]['shared_dependencies']
catalogue = run('call', {'path': source, 'converter': converter,
                       'converter_sha256': tool_hash, 'dependency_roots':dependencies,'limit':1,'include_instance': not bool(stock)},
                method='inspect_gsm_library')
if stock:
    entry=run('call',{'search':stock,'limit':1,'include_parameters':True,'include_instance':False},method='query_gsm_library')['entries'][0]
    assert entry['name']==stock and entry['can_insert'] and entry['error'] is None,entry
    assert not entry['compatible'] and entry['warnings'],entry # Appearance remains explicitly partial.
else:
    assert catalogue['total'] == 1
    entry = catalogue['entries'][0]
    assert entry['compatible'] and entry['error'] is None, entry
catalogue_query=run('call', {'definition_id':entry['definition_id'],'limit':1,'include_parameters':True,'include_instance':not bool(stock)},method='query_gsm_library')
assert catalogue_query['entries'][0]['instance']==entry['instance']
assert catalogue_query['entries'][0]['parameters']==entry['parameters']
instance = copy.deepcopy(entry['instance_ref'] if stock else entry['instance'])
second = copy.deepcopy(instance)
second['parameters'][height] = 1.2
second['position'] = {'x': 4, 'y': 0}
evaluation_request={'target':target,'expected_revision':context['revision'],'instance':instance}
evaluated=run('call',evaluation_request,method='evaluate_gsm_object')
changed_evaluation=run('call',{**evaluation_request,'instance':second},method='evaluate_gsm_object')
assert math.isclose(changed_evaluation['summary']['bounds_m'][1][2], 1.2, rel_tol=0, abs_tol=1e-9)
assert changed_evaluation['summary']['bounds_m'] != evaluated['summary']['bounds_m']
assert evaluated['evaluation_input_sha256'] != changed_evaluation['evaluation_input_sha256']
assert evaluated['coordinate_space']=='definition_local' and evaluated['read_only']
page=run('call',{**evaluation_request,'section':'triangles','limit':2},method='evaluate_gsm_object')
assert len(page['items'])==2 and page['next_offset']==2
assert page['evaluation_input_sha256']==evaluated['evaluation_input_sha256']
if os.environ.get('OPENARCHI_GSM_SDK_PYTHON'):
    request_path=folder/'sdk-evaluation-request.json'
    request_path.write_text(json.dumps({**evaluation_request,'section':'triangles','limit':2}))
    sdk=subprocess.run([os.environ['OPENARCHI_GSM_SDK_PYTHON'],str(Path(__file__).with_name('gsm_mcp_evaluation.py')),endpoint,str(request_path),str(folder/'sdk-evaluation-result.json')],capture_output=True,text=True,timeout=45)
    (folder/'sdk-evaluation-stdout.txt').write_text(sdk.stdout)
    (folder/'sdk-evaluation-stderr.txt').write_text(sdk.stderr)
    assert sdk.returncode==0,(sdk.stdout,sdk.stderr)
    assert json.loads((folder/'sdk-evaluation-result.json').read_text())['success']['evaluation_input_sha256']==evaluated['evaluation_input_sha256']
invalid=copy.deepcopy(instance);invalid['parameters'][height]=-1
run('call',{**evaluation_request,'instance':invalid},method='evaluate_gsm_object',ok=False)
run('call',{**evaluation_request,'expected_revision':context['revision']+1},method='evaluate_gsm_object',ok=False)
wrong_target={**target,'project_id':'different-project'}
run('call',{**evaluation_request,'target':wrong_target},method='evaluate_gsm_object',ok=False)
assert run('context',target)==context
change = {'version': 1, 'creates': [
    {'name': name, 'story': 0, 'layer': 0, 'material': 'timber',
     'geometry': {'type': 'gsm_object', 'instance': value}}
    for name, value in [('first', instance), ('second', second)]]}


def prepare(change, ok=True):
    return run('prepare', {'target': target, 'expected_revision': context['revision'],
                          'expected_context_revision': context['context_revision'], 'change': change}, ok=ok)


if stock:
    run('describe',{**target,'command':'gsm_libraries'})
    registration={'path':source,'converter':converter,'converter_sha256':tool_hash,'dependency_roots':dependencies}
    source_preview=prepare({'version':1,'edits':[{'operation':'gsm_libraries','sources':[registration]}]})
    run('commit',{'target':target,'preview_id':source_preview['preview_id'],'request_id':'gsm-library-source'})
    context=run('context',target)
    assert context['gsm_libraries']==[registration]
    missing=copy.deepcopy(change)
    missing['creates'][0]['geometry']['instance']['definition_id']='0'*64
    prepare(missing,ok=False)
    assert run('context',target)==context
bad = copy.deepcopy(change)
bad['creates'][0]['geometry']['instance']['parameters'][height] = -1
prepare(bad, ok=False)
assert run('context', target) == context
cancelled = prepare(change)
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'], 'request_id': 'cancelled-gsm'}, ok=False)
assert run('context', target) == context
preview = prepare(change)
assert run('context', target) == context
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'gsm-pair'})
assert run('operation', {'target': target, 'request_id': 'gsm-pair'})['status'] == 'committed'
context = run('context', target)


def query():
    rows=run('query', {'target': target, 'expected_revision': context['revision'], 'kind': 'GSM object',
                         'fields': ['id','gsm_object','bounds'] if stock else ['id', 'shape'], 'limit': 10})['elements']
    return [{'id':r['id'],'shape':{'spec':r['gsm_object']['instance']},'bounds':r['bounds']} for r in rows] if stock else rows


elements = query()
assert len(elements) == 2
first = next(e for e in elements if not e['shape']['spec']['parameters'])
other = next(e for e in elements if e['id'] != first['id'])
assert other['shape']['spec']['parameters'][height] == 1.2
updated = copy.deepcopy(first['shape']['spec'])
updated['parameters'][height] = 1.0
edit = {'version': 1, 'edits': [{'operation': 'update', 'target': {'kind': 'existing', 'value': first['id']},
                                'geometry': {'type': 'gsm_object', 'instance': updated}}]}
preview = prepare(edit)
assert query() == elements
run('commit', {'target': target, 'preview_id': preview['preview_id'], 'request_id': 'gsm-parameter-edit'})
context = run('context', target)
changed = query()
assert next(e for e in changed if e['id'] == first['id'])['shape']['spec']['parameters'][height] == 1.0
assert next(e for e in changed if e['id'] == other['id']) == other
run('undo', {'target': target, 'request_id': 'gsm-parameter-edit'})
context = run('context', target)
assert query() == elements
if os.environ.get('OPENARCHI_GSM_UPDATE_FILE'):
    updated_catalogue=run('call',{'path':os.environ['OPENARCHI_GSM_UPDATE_FILE'],'converter':converter,
                                'converter_sha256':tool_hash,'include_instance':True},method='inspect_gsm_library')
    updated_entry=updated_catalogue['entries'][0]
    assert updated_entry['can_insert'] and updated_entry['main_guid']==entry['main_guid']
    assert updated_entry['definition_id']!=entry['definition_id']
    assert query()==elements, 'Reload must not rewrite either saved instance'
    old_eval=run('call',{**evaluation_request,'expected_revision':context['revision']},method='evaluate_gsm_object')
    assert old_eval['definition_id']==entry['definition_id']
    assert old_eval['summary']['effective_parameters']['oa_top']==0.1
    replacement=copy.deepcopy(updated_entry['instance_ref'])
    replacement['parameters'][height]=1.2
    update={'version':1,'edits':[{'operation':'update','target':{'kind':'existing','value':first['id']},
                                'geometry':{'type':'gsm_object','instance':replacement}}]}
    cancelled_update=prepare(update)
    run('cancel',{'target':target,'preview_id':cancelled_update['preview_id']})
    assert query()==elements
    accepted=prepare(update)
    run('commit',{'target':target,'preview_id':accepted['preview_id'],'request_id':'explicit-source-revision-update'})
    context=run('context',target)
    current_eval=run('call',{**evaluation_request,'expected_revision':context['revision'],'instance':replacement},method='evaluate_gsm_object')
    assert current_eval['summary']['effective_parameters']['oa_top']==0.15
    assert next(e for e in query() if e['id']==other['id'])==other
    run('undo',{'target':target,'request_id':'explicit-source-revision-update'})
    context=run('context',target)
    assert query()==elements
print(json.dumps({'status': 'pass', 'steps': len(log), 'ids': [e['id'] for e in elements]}))
