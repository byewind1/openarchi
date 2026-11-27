"""Actual default transports against an owned headless host; no AI/native acceptance claim."""
import asyncio,hashlib,json,os,subprocess,sys,tempfile
from pathlib import Path
from mcp.client.session import ClientSession
from test_plugin_job_reads import connected

async def scenario(repo,model,output,kind):
    root=output/kind;root.mkdir();profile=root/'profile';profile.mkdir();original=hashlib.sha256(model.read_bytes()).hexdigest();identity=None;calls=[]
    async def phase(name,write_enabled):
        nonlocal identity
        folder=root/name;folder.mkdir();runtime=tempfile.TemporaryDirectory(prefix='oa-env-sdk-',dir='/tmp');socket=Path(runtime.name)/'ipc/app.sock';env={**os.environ,'OPENARCHI_AUTOMATION_WRITE':'1' if write_enabled else '0','OPENARCHI_AUTOMATION_JOURNAL_DIR':str(folder/'journal')};command=[str(repo/'target/debug/examples/automation_protocol_host'),str(socket),str(model),'--application-host','--environment='+str(profile)];(folder/'host-intent.json').write_text(json.dumps({'command':command,'write_role':write_enabled,'scope':'default shared ApplicationHost/Endpoint, no optional TaskGuard; proposal records only; no native app or AI'},ensure_ascii=False,indent=2));host=subprocess.Popen(command,env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
        try:
            for _ in range(200):
                assert host.poll() is None
                if socket.exists():break
                await asyncio.sleep(.02)
            assert socket.exists()
            async with connected(repo,kind,folder,socket) as (read,write,*rest):
                async with ClientSession(read,write) as client:
                    await client.initialize();catalog=await client.list_tools();assert next(t for t in catalog.tools if t.name=='inspect_work_environment').annotations.read_only_hint;assert not next(t for t in catalog.tools if t.name=='propose_work_environment').annotations.read_only_hint
                    async def call(tool,args,error=None):
                        n=len(calls);calls.append(tool);(folder/f'{n:03}-request.json').write_text(json.dumps({'tool':tool,'args':args},ensure_ascii=False,indent=2));response=await client.call_tool(tool,args);result=response.structured_content;(folder/f'{n:03}-result.json').write_text(json.dumps({'is_error':response.is_error,'result':result},ensure_ascii=False,indent=2))
                        if error:assert response.is_error and result['error']['code']==error,result
                        else:assert not response.is_error,result
                        return result
                    target=(await call('get_target',{}))['target'];context=await call('get_context',target);inspection=await call('inspect_work_environment',{'target':target,'expected_revision':context['revision']});assert not inspection['remote_apply'];assert inspection['inspection']['configuration']['active']=='openarchi.architecture'
                    if write_enabled:
                        commands=await call('list_workbench_commands',target);ids={x['id'] for x in commands['commands']};assert {'project.site_reference','project.space_options','workspace.environment'}<=ids
                        config=inspection['inspection']['configuration'];config['profiles'].append({'id':'user.task-design','base_mode':'SiteConcept','name':'场地和方案一起','commands':['project.site_reference','project.space_options','view.model','workspace.environment']});config['active']='user.task-design';identity='original-'+kind;proposal={'schema_version':1,'request_id':identity,'project_id':target['project_id'],'expected_snapshot':inspection['inspection']['snapshot'],'configuration':config};args={'target':target,'expected_revision':context['revision'],'proposal':proposal};original_proposal=await call('propose_work_environment',args);assert original_proposal['proposal']['status']=='pending' and not original_proposal['remote_apply'];assert await call('propose_work_environment',args)==original_proposal
                        conflict=json.loads(json.dumps(args));conflict['proposal']['configuration']['active']='openarchi.architecture';await call('propose_work_environment',conflict,'ENVIRONMENT_PROPOSAL_REFUSED');saved=await call('get_environment_proposal',{'target':target,'request_id':identity});assert saved['proposal']==original_proposal['proposal'];assert (await call('inspect_work_environment',{'target':target,'expected_revision':context['revision']}))['project_proposals'][0]['request_id']==identity
                    else:
                        assert context['permissions']==['read'];assert inspection['project_proposals'][0]['request_id']==identity;saved=await call('get_environment_proposal',{'target':target,'request_id':identity});assert saved['proposal']['status']=='pending'
                        denied={'target':target,'expected_revision':context['revision'],'proposal':saved['proposal']['request']};denied['proposal']['request_id']='no-read-only-write';await call('propose_work_environment',denied,'WRITE_NOT_AUTHORIZED');cancelled=await call('cancel_environment_proposal',{'target':target,'request_id':identity});assert cancelled['proposal']['status']=='cancelled';assert (await call('get_environment_proposal',{'target':target,'request_id':identity}))['proposal']['status']=='cancelled'
                    assert await call('get_context',target)==context;assert not (profile/'work-environment.json').exists();assert hashlib.sha256(model.read_bytes()).hexdigest()==original
        finally:
            host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=5);(folder/'host-terminal.json').write_text(json.dumps({'pid':host.pid,'exit_code':host.returncode}));runtime.cleanup()
    await phase('original-write-role',True);await phase('fresh-process-read-role',False);(root/'result.json').write_text(json.dumps({'status':'pass','transport':kind,'original_request':identity,'actual_input_sha256':original,'model_and_active_config':'unchanged','receipt':'original persists across fresh process; cancelled without applying','grant':'read mode refuses staging; no optional guard','AI':'not_run','native_package':'not_run'},ensure_ascii=False,indent=2));print(kind+' passed',flush=True)
async def main():
    repo=Path(__file__).resolve().parents[2];model=Path(sys.argv[1]).resolve();output=Path(sys.argv[2]).resolve();output.mkdir()
    for kind in ['rawstdio','stdio','http']:await scenario(repo,model,output,kind)
    (output/'summary.json').write_text(json.dumps({'status':'pass','transports':['rawstdio','SDKstdio','SDKhttp'],'source_model_sha256':hashlib.sha256(model.read_bytes()).hexdigest(),'effects':'owned proposal creation/cancel only; no configuration apply or model mutation','real_AI':'not_run','native':'not_run'},indent=2))
if __name__=='__main__':asyncio.run(main())
