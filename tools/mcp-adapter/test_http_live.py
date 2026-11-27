"""Real official SDK HTTP + native protocol host. No AI/native UI credit."""
import asyncio, json, os, socket, subprocess, sys, tempfile
from pathlib import Path
import httpx2
from mcp.client.streamable_http import streamable_http_client
from mcp.client.session import ClientSession

async def scenario(repo, root, writable):
    root.mkdir(); socket_path=root/'ipc/app.sock'
    env={**os.environ,'OPENARCHI_AUTOMATION_WRITE':str(int(writable)), 'OPENARCHI_AUTOMATION_JOURNAL_DIR':str(root/'journal')}
    host=subprocess.Popen([str(repo/'target/debug/examples/automation_protocol_host'),str(socket_path)],env=env,stdin=subprocess.PIPE)
    bridge=None
    try:
        for _ in range(100):
            if socket_path.exists(): break
            assert host.poll() is None
            await asyncio.sleep(.02)
        with socket.socket() as reservation:
            reservation.bind(('127.0.0.1',0)); port=reservation.getsockname()[1]
        token_file=root/'token'; token_file.write_text('a'*64); token_file.chmod(0o600)
        status_file=root/'status.json'
        bridge=subprocess.Popen([sys.executable,str(Path(__file__).with_name('server.py')),'--socket',str(socket_path),'--http-port',str(port),'--token-file',str(token_file),'--status-file',str(status_file)],stdout=subprocess.DEVNULL)
        for _ in range(200):
            assert bridge.poll() is None,'bridge exited'
            if status_file.exists() and json.loads(status_file.read_text())['listening']:break
            await asyncio.sleep(.025)
        else:raise AssertionError('no actual listener readiness')
        url=f'http://127.0.0.1:{port}/mcp'
        async with httpx2.AsyncClient() as http:
            assert (await http.post(url,json={})).status_code==401
            assert (await http.post(url,json={},headers={'Authorization':'Bearer '+'a'*64,'Origin':'https://attacker.example'})).status_code==403
        # A second server cannot claim success or displace this listener.
        duplicate=subprocess.Popen([sys.executable,str(Path(__file__).with_name('server.py')),'--socket',str(socket_path),'--http-port',str(port),'--token-file',str(token_file),'--status-file',str(root/'conflict.json')],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
        assert await asyncio.to_thread(duplicate.wait,5) != 0
        assert not (root/'conflict.json').exists()
        async with httpx2.AsyncClient(headers={'Authorization':'Bearer '+'a'*64}) as http:
            async with streamable_http_client(url,http_client=http) as (read,write):
                async with ClientSession(read,write) as client:
                    await client.initialize()
                    tools=await client.list_tools();assert any(t.name=='prepare_discovered_change' for t in tools.tools)
                    async def call(name,args):
                        return await client.call_tool(name,args)
                    target=(await call('get_target',{})).structured_content['target']
                    await call('describe_command',{**target,'command':'wall'})
                    change={'version':1,'creates':[{'name':'http-wall','story':0,'layer':1,'material':'concrete','geometry':{'command':'wall','parameters':{'start':{'x':0,'y':0},'end':{'x':5,'y':0},'thickness':.2,'height':3}}}]}
                    result=await call('prepare_discovered_change',{'target':target,'expected_revision':0,'change':change})
                    if writable:
                        assert not result.is_error,result
                        preview=result.structured_content
                        committed=await call('commit_change',{'target':target,'preview_id':preview['preview_id'],'request_id':'http-fixture'})
                        assert not committed.is_error,committed
                        query=await call('query_model',{'target':target,'expected_revision':1,'fields':['id','name','shape'],'limit':10})
                        assert len(query.structured_content['elements'])==1,query
                        undone=await call('undo_operation',{'target':target,'request_id':'http-fixture','original_target':target})
                        assert not undone.is_error,undone
                    else:
                        assert result.is_error and result.structured_content['error']['code']=='WRITE_NOT_AUTHORIZED',result
        assert json.loads(status_file.read_text())['requests']>0
        print('HTTP authenticated SDK + native host: writable=',writable,'PASS',flush=True)
    finally:
        if bridge:
            bridge.terminate();bridge.wait(timeout=5)
        host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=5)

async def main():
    repo=Path(__file__).resolve().parents[2]
    with tempfile.TemporaryDirectory(prefix='oa-http-',dir='/tmp') as root:
        await scenario(repo,Path(root)/'read',False)
        await scenario(repo,Path(root)/'write',True)
if __name__=='__main__':asyncio.run(main())
