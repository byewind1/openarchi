"""Real CLI subprocess to authoritative host; proprietary inputs stay private."""
import copy,json,subprocess,sys
from pathlib import Path
cli,socket,folder=sys.argv[1:];folder=Path(folder);inputs=json.loads((folder/'input.json').read_text());log=[]
def run(command,p=None,method=None,ok=True):
    args=[sys.executable,cli,'--socket',socket,'--timeout','120',command]
    if method:args.append(method)
    if command in {'prepare','commit','cancel','undo'} or (method=='inspect_surface_catalog' and (p or {}).get('action',{}).get('kind') in {'install','update'}):args+=['--receipt',str(folder/f'request-{len(log)}.json')]
    cp=subprocess.run(args,input=json.dumps(p or {}),text=True,capture_output=True,timeout=125)
    try:r=json.loads(cp.stdout)
    except Exception:raise AssertionError((cp.stdout,cp.stderr))
    log.append({'command':command,'method':method,'params':p,'response':r});(folder/'真实CLI记录.json').write_text(json.dumps(log,ensure_ascii=False,indent=2))
    assert (cp.returncode==0)==ok,r;assert ('error' not in r)==ok,r
    return r.get('result',r)
target=run('target')['target'];context=run('context',target)
run('describe',{**target,'command':'list_installed_gsm_libraries'});
installed_objects=run('call',{},method='list_installed_gsm_libraries');assert any(s['path']==inputs['object_library']['path'] for s in installed_objects)
objects=run('call',inputs['object_library'],method='inspect_gsm_library');assert objects['total']>=48
run('describe',{**target,'command':'inspect_surface_catalog'});run('describe',{**target,'command':'import_surfaces'})
installation={'path':inputs['source'],'converter':inputs['converter'],'converter_sha256':inputs['hash'],'action':{'kind':'install'}}
installed=run('call',installation,method='inspect_surface_catalog');assert installed['installed_id'] and installed['cache_reused']
bad_installation={**installation,'converter_sha256':'0'*64}
run('call',bad_installation,method='inspect_surface_catalog',ok=False)
libraries=run('call',{'action':{'kind':'list_installed'}},method='inspect_surface_catalog')['libraries']
assert libraries, 'install-once real resource test must run first'
request={'action':{'kind':'installed','id':libraries[0]['id']},'limit':40}
listing=run('call',request,method='inspect_surface_catalog');assert listing['total']>=851 and listing['cache_reused']
candidates=[]
for member in ['Surface Catalog/Wood/Wood - Oak Dark.gsm','Surface Catalog/Metal/Metal - Low Carbon Steel.gsm']:
    r=run('call',{**request,'member':member},method='inspect_surface_catalog');candidates.append(r['selected']['candidate_id']);assert r['requires_archicad_running'] is False

def prepare(change,ok=True):return run('prepare',{'target':target,'expected_revision':context['revision'],'expected_context_revision':context['context_revision'],'change':change},ok=ok)
change={'version':1,'edits':[{'operation':'import_surfaces','candidate_ids':candidates}]}
prepare({'version':1,'edits':[{'operation':'import_surfaces','candidate_ids':['0'*64]}]},ok=False)
preview=prepare(change);assert len(preview['surface_change']['after']['surfaces'])==15
assert run('context',target)==context
run('cancel',{'target':target,'preview_id':preview['preview_id']});run('commit',{'target':target,'preview_id':preview['preview_id'],'request_id':'cancelled-material'},ok=False)
preview=prepare(change);run('commit',{'target':target,'preview_id':preview['preview_id'],'request_id':'import-real-surfaces'})
context=run('context',target);surfaces=context['surfaces']['surfaces'];wood=next(s['id'] for s in surfaces if s['name']=='Wood - Oak Dark');metal=next(s['id'] for s in surfaces if s['name']=='Metal - Low Carbon Steel')
assert len(surfaces)==15 and 'png_hex' not in json.dumps(context)
assert run('operation',{'target':target,'request_id':'import-real-surfaces'})['status']=='committed'
rows=run('query',{'target':target,'expected_revision':context['revision'],'kind':'GSM object','fields':['id','gsm_object'],'limit':10})['elements'];first=rows[0];instance=copy.deepcopy(first['gsm_object']['instance']);instance['material_bindings']={'gs_top_mat':wood,'gs_frame_mat':metal}
edit={'version':1,'edits':[{'operation':'update','target':{'kind':'existing','value':first['id']},'geometry':{'type':'gsm_object','instance':instance}}]}
preview=prepare(edit);run('commit',{'target':target,'preview_id':preview['preview_id'],'request_id':'change-desk-parts'});context=run('context',target)
result=run('call',{'target':target,'expected_revision':context['revision'],'instance':instance,'section':'triangles','limit':512},method='evaluate_gsm_object')
assert result['summary']['effective_material_bindings']==instance['material_bindings'];assert wood in result['triangle_materials']
run('undo',{'target':target,'request_id':'change-desk-parts'});context=run('context',target)
rows=run('query',{'target':target,'expected_revision':context['revision'],'kind':'GSM object','fields':['id','gsm_object'],'limit':10})['elements'];assert not rows[0]['gsm_object']['instance'].get('material_bindings')
preview=prepare(edit);run('commit',{'target':target,'preview_id':preview['preview_id'],'request_id':'final-desk-parts'});context=run('context',target)
bad=copy.deepcopy(instance);bad['material_bindings']['gs_top_mat']=999999
prepare({'version':1,'edits':[{'operation':'update','target':{'kind':'existing','value':first['id']},'geometry':{'type':'gsm_object','instance':bad}}]},ok=False)
assert run('context',target)==context
print('PASS: real catalog worker, import preview/cancel/commit, explicit part binding, query, safe undo, invalid reference rejection')
