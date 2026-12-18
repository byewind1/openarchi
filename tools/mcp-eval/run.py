#!/usr/bin/env python3
"""Sequential real Codex -> MCP -> native AtelierApp evaluations. Never repairs task payloads."""
import argparse,datetime,hashlib,importlib.util,json,os,shutil,subprocess,sys,tempfile,time
from pathlib import Path
from verify import assess,assess_hard
from client import arguments as client_arguments
REPO=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('transport',REPO/'scripts/openarchi-mcp.py');transport=importlib.util.module_from_spec(spec);spec.loader.exec_module(transport)

def dump(path,value):path.write_text(json.dumps(value,ensure_ascii=False,indent=2)+'\n')
def utc():return datetime.datetime.now(datetime.timezone.utc).isoformat()
def call(socket,method,params):
 result=transport.call_host(str(socket),method,params)
 if 'error' in result:raise RuntimeError((method,result))
 return result['result']
def native_ready(proc,socket):
 start=time.monotonic();last=None
 while True:
  if proc.poll() is not None:raise RuntimeError(('native exited before ready',proc.returncode))
  if time.monotonic()-start>15:raise RuntimeError(('native readiness unknown; inspect original process, no automatic relaunch',last))
  if socket.exists():
   response=transport.call_host(str(socket),'get_target',{})
   if 'result' in response:return response['result']['target']
   last=response
   if response.get('error',{}).get('code') not in {'NO_INSTANCE','HOST_TIMEOUT','HOST_BUSY','HOST_UNAVAILABLE'}:raise RuntimeError(('native readiness rejected',response))
  time.sleep(.05)

def trial(manifest,task,repeat,mode,destination,comparison=False):
 if manifest['state']=='frozen':
  from freeze import verify
  verify(manifest['_manifest_path'])
 from freeze import sources
 if destination.exists():raise RuntimeError('preserve existing trial '+str(destination))
 destination.mkdir(parents=True)
 root=Path(tempfile.mkdtemp(prefix='oa-m4-',dir='/tmp')).resolve();os.chmod(root,0o700)
 for d in ['config','projects']: (root/d).mkdir()
 baseline_path=(Path(__file__).parent/manifest['native_fixture']).resolve();baseline=json.loads(baseline_path.read_text())
 shutil.copy2(baseline_path,root/'fixture.json');(root/'config/language').write_text('en')
 dump(root/'start.json',{'story':task.get('active_story',0),'selected_ids':task.get('selected_ids',[])})
 env=os.environ.copy();env.update(OPENARCHI_CONFIG_DIR=str(root/'config'),OPENARCHI_AUTOMATION_SOCKET=str(root/'ipc/app.sock'),OPENARCHI_AUTOMATION_WRITE='1',OPENARCHI_AUTOMATION_PROJECT_DIR=str(root/'projects'),OPENARCHI_AUTOMATION_JOURNAL_DIR=str(root/'journal'))
 binary=REPO/'target/debug/examples/automation_native_eval';native_log=(root/'native.log').open('wb');native=subprocess.Popen([str(binary),str(root)],env=env,stdout=native_log,stderr=subprocess.STDOUT,cwd=REPO)
 processes={'driver_pid':os.getpid(),'native_pid':native.pid,'root':str(root),'destination':str(destination),'started':utc(),'model':manifest['model'],'reasoning':manifest['reasoning'],'catalog_mode':mode,'task':task['id'],'repeat':repeat,'manifest_sha256':manifest['_manifest_sha256'],'native_binary_sha256':hashlib.file_digest(binary.open('rb'),'sha256').hexdigest(),'source_files':sources()}
 dump(root/'processes.json',processes);dump(destination/'active.json',processes)
 try:
  initial=native_ready(native,root/'ipc/app.sock')
 except Exception as error:
  dump(destination/'preflight-failure.json',{'error':str(error),'native_exit_code':native.poll(),'root':str(root),'no_model_launched':True})
  if native.poll() is not None:
   shutil.copy2(root/'native.log',destination/'native.log');(destination/'active.json').rename(destination/'ended-processes.json')
  raise
 capture=[str(REPO/'tools/mcp-adapter/.venv/bin/python'),str(REPO/'tools/mcp-eval/capture_catalog.py'),'--socket',str(root/'ipc/app.sock'),'--mode',mode,'--out',str(root/'catalog.json')]
 subprocess.run(capture,check=True)
 if manifest['state']=='frozen':
  receipt=verify(manifest['_manifest_path']);assert json.loads((root/'catalog.json').read_text())==receipt['catalogs'][mode],'actual catalog changed'
 server_args=[str(REPO/'tools/mcp-adapter/server.py'),'--socket',str(root/'ipc/app.sock'),'--catalog-mode',mode]
 if task.get('fault_request_id'):server_args+=['--fault-once',str(root/'fault-once.json'),'--fault-request-id',task['fault_request_id']]
 task_prompt=task['prompt']
 mode_instruction='Use discovered command parameter schemas and task-level batches.' if mode=='progressive' else 'Use full native schemas and task-level batches.'
 if comparison and mode=='full':
  mode_instruction='COMPARISON CONTROL: create each element in its own separate committed transaction. Use returned existing host IDs for later openings. Overall task atomicity is not assessed in this control; each transaction is still atomic.'
  task_prompt=task_prompt.replace('In ONE atomic batch create','Create').replace('Use temporary host reference.','Use the existing host ID returned from its earlier creation.')
 common=manifest['common']
 if comparison and mode=='full':common=common.replace('Atomic tasks use one batch.','')
 prompt=common+'\n\n'+mode_instruction+'\n\nTask '+task['id']+': '+task_prompt
 (root/'prompt.txt').write_text(prompt)
 schema={'type':'object','properties':{'status':{'type':'string'},'operation_ids':{'type':'array','items':{'type':'string'}},'created_ids':{'type':'array','items':{'type':'integer'}},'modified_ids':{'type':'array','items':{'type':'integer'}},'removed_ids':{'type':'array','items':{'type':'integer'}},'diagnostics':{'type':'array','items':{'type':'string'}},'checks':{'type':'array','items':{'type':'string'}}},'required':['status','operation_ids','created_ids','modified_ids','removed_ids','diagnostics','checks'],'additionalProperties':False}
 dump(root/'response-schema.json',schema)
 args=client_arguments(root,server_args,manifest['model'],manifest['reasoning'],root/'response-schema.json',root/'answer.json')
 dump(root/'launch.json',{'started':utc(),'args':args,'initial_target':initial,'note':'native fixture only; all task modeling must be actual model MCP calls'})
 started=time.monotonic()
 with (root/'events.jsonl').open('w') as output,(root/'stderr.txt').open('w') as error:
  model=subprocess.Popen(args,stdin=subprocess.PIPE,stdout=output,stderr=error,text=True);processes['model_pid']=model.pid;dump(root/'processes.json',processes);dump(destination/'active.json',processes)
  model.communicate(prompt)
 elapsed=time.monotonic()-started;dump(root/'model-exit.json',{'exit_code':model.returncode,'elapsed_seconds':elapsed,'ended':utc()})
 # Independent post-model snapshot and validation. This save is audit/cleanup, never credited as an AI save or modeling action.
 current=call(root/'ipc/app.sock','get_target',{})['target'];context=call(root/'ipc/app.sock','get_context',current)
 report=call(root/'ipc/app.sock','validate_model',{'target':current,'expected_revision':context['revision'],'limit':100})
 snapshot=call(root/'ipc/app.sock','save_project',{'target':current,'expected_revision':context['revision'],'filename':'audit-snapshot.json'})
 dump(root/'audit.json',{'initial_target':initial,'context':context,'validation':report,'snapshot_save':snapshot,'credit_as_model_success':False})
 verdict=assess(task,root,baseline,comparison=comparison);verdict['hard_invariants']=assess_hard(task,root,baseline);verdict['elapsed_seconds']=elapsed;verdict['model_exit_code']=model.returncode;verdict['success']=verdict['success'] and model.returncode==0 and verdict['hard_invariants']['passed']
 dump(root/'verdict.json',verdict)
 (root/'STOP').write_text('close clean self-owned native evaluation instance\n')
 try:exit_code=native.wait(timeout=15)
 except subprocess.TimeoutExpired:
  dump(root/'stop-unknown.json',{'native_pid':native.pid,'state':'still live; no kill/relaunch; inspect original instance'});raise
 dump(root/'native-exit.json',{'exit_code':exit_code,'closing_record':json.loads((root/'closing.json').read_text()),'normal_native_loop_exit':exit_code==0})
 verdict['modeling_success']=verdict['success'];verdict['native_exit_code']=exit_code;verdict['hard_invariants']['checks']['normal_native_exit']=exit_code==0;verdict['hard_invariants']['passed']=verdict['hard_invariants']['passed'] and exit_code==0;verdict['checks']['normal_native_exit']=exit_code==0;verdict['success']=verdict['success'] and exit_code==0
 if exit_code!=0:verdict['failures'].append({'check':'normal_native_exit','reason':str(exit_code)})
 source_unchanged=sources()==processes['source_files'];verdict['source_unchanged']=source_unchanged;verdict['success']=verdict['success'] and source_unchanged
 if not source_unchanged:verdict['failures'].append({'check':'source_unchanged','reason':'software inputs changed during trial'})
 events=[json.loads(l) for l in (root/'events.jsonl').read_text().splitlines()]
 messages=' '.join(str(e.get('message',e.get('error',''))) for e in events if e.get('type') in {'error','turn.failed'}).lower()
 verdict['external_blocker']=model.returncode!=0 and any(term in messages for term in ['usage limit','usage_limit','quota','rate limit','required mcp','failed to initialize'])
 dump(root/'verdict.json',verdict)
 native_log.close()
 # Keep the isolated root and archive exact evidence; never overwrite a previous trial.
 for item in root.iterdir():
  if item.name=='ipc':continue
  if item.is_dir():shutil.copytree(item,destination/item.name)
  else:shutil.copy2(item,destination/item.name)
 (destination/'active.json').unlink();dump(destination/'finished.json',{'root_preserved':str(root),'native_exit_code':exit_code,'finished':utc()})
 print(json.dumps({'task':task['id'],'repeat':repeat,'manifest_sha256':manifest['_manifest_sha256'],'mode':mode,'success':verdict['success'],'hard':verdict['hard_invariants']['passed'],'seconds':elapsed,'usage':verdict['usage'],'destination':str(destination)},ensure_ascii=False),flush=True)
 return verdict

def main():
 p=argparse.ArgumentParser();p.add_argument('--manifest',type=Path,default=Path(__file__).with_name('tasks-draft.json'));p.add_argument('--output',type=Path,required=True);p.add_argument('--task');p.add_argument('--catalog-mode',choices=['full','progressive'],default='progressive');p.add_argument('--run-all',action='store_true');p.add_argument('--comparison',action='store_true');a=p.parse_args()
 manifest=json.loads(a.manifest.read_text());manifest['_manifest_path']=str(a.manifest.resolve());manifest['_manifest_sha256']=hashlib.file_digest(a.manifest.open('rb'),'sha256').hexdigest()
 if manifest['state']=='frozen':
  from freeze import verify
  verify(a.manifest)
  if not a.comparison and a.catalog_mode!=manifest['chosen_mode']:p.error('mode differs from frozen chosen profile')
 if a.run_all and manifest['state']!='frozen':p.error('freeze manifest, source, catalogs, independent checker and protocol gates before60')
 tasks=[t for t in manifest['tasks'] if a.task is None or t['id']==a.task]
 if not tasks:p.error('unknown task')
 if not a.run_all and not a.task:p.error('select one pilot task or explicit frozen run-all')
 a.output.mkdir(parents=True,exist_ok=True);verdicts=[]
 for task in tasks:
  for repeat in range(1,(manifest['repetitions'] if a.run_all else 1)+1):
   verdicts.append(trial(manifest,task,repeat,a.catalog_mode,a.output/f"{task['id']}-r{repeat}-{a.catalog_mode}",a.comparison));dump(a.output/'summary.json',{'state':'running','completed':len(verdicts),'success':sum(v['success'] for v in verdicts),'hard_all':all(v['hard_invariants']['passed'] for v in verdicts),'verdicts':verdicts})
   if verdicts[-1].get('external_blocker'):
    dump(a.output/'external-blocker.json',{'state':'stopped_after_verified_client_error','last_case':task['id'],'no_automatic_retry':True});raise SystemExit(2)
 dump(a.output/'summary.json',{'state':'finished','completed':len(verdicts),'success':sum(v['success'] for v in verdicts),'hard_all':all(v['hard_invariants']['passed'] for v in verdicts),'verdicts':verdicts})
if __name__=='__main__':main()
