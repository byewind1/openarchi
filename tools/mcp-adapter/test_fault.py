"""Protocol fault injection, not an AI/native acceptance substitute."""
import asyncio,json,os,subprocess,sys,tempfile
from pathlib import Path
from mcp.client.stdio import stdio_client,StdioServerParameters
from mcp.client.session import ClientSession
async def main():
 repo=Path(__file__).resolve().parents[2]
 with tempfile.TemporaryDirectory(prefix='oa-fault-',dir='/tmp') as folder:
  root=Path(folder);path=root/'ipc/app.sock';marker=root/'lost.json';env=os.environ.copy();env.update(OPENARCHI_AUTOMATION_WRITE='1',OPENARCHI_AUTOMATION_JOURNAL_DIR=str(root/'journal'))
  host=subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'),str(path)],env=env,stdin=subprocess.PIPE)
  try:
   for _ in range(100):
    if path.exists():break
    assert host.poll() is None;await asyncio.sleep(.02)
   params=StdioServerParameters(command=sys.executable,args=[str(Path(__file__).with_name('server.py')),'--socket',str(path),'--catalog-mode','progressive','--fault-once',str(marker),'--fault-request-id','lost'])
   async with stdio_client(params) as (read,write):
    async with ClientSession(read,write) as client:
     await client.initialize();await client.list_tools()
     async def call(name,args):
      result=await client.call_tool(name,args);assert not result.is_error,(name,result);return result.structured_content
     target=(await call('get_target',{}))['target']
     preview=await call('prepare_discovered_change',{'target':target,'expected_revision':0,'change':{'version':1,'creates':[{'name':'wall','story':0,'layer':1,'material':'concrete','geometry':{'command':'wall','parameters':{'start':{'x':0,'y':0},'end':{'x':4,'y':0},'thickness':.2,'height':3}}}]}})
     commit={'target':target,'preview_id':preview['preview_id'],'request_id':'lost'}
     lost=await client.call_tool('commit_change',commit);assert lost.is_error and lost.structured_content['error']['code']=='OUTCOME_UNKNOWN_AFTER_DISPATCH'
     first=marker.read_bytes();record=json.loads(first);assert record['discarded_host_result']['result']['status']=='committed'
     assert (await call('get_operation',{'target':target,'request_id':'lost'}))['status']=='committed'
     await call('commit_change',commit);assert marker.read_bytes()==first
     page=await call('query_model',{'target':target,'expected_revision':1,'fields':['id'],'limit':100});assert len(page['elements'])==1
     assert (await call('undo_operation',{'target':target,'request_id':'lost'}))['status']=='undone'
     print('progressive SDK simulated response loss -> original operation/retry exactly one commit -> safe Undo passed')
  finally:
   host.communicate(b'quit\n',timeout=6);assert host.returncode==0
if __name__=='__main__':asyncio.run(main())
