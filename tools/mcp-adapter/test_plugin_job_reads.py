"""Read existing protected project jobs through default SDK transports; never dispatches a job."""
import asyncio
from contextlib import asynccontextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from time import perf_counter
from mcp.client.session import ClientSession
from mcp.client.stdio import stdio_client, StdioServerParameters
from test_default_authorization import transport


@asynccontextmanager
async def connected(repo, kind, output, path):
    if kind == 'rawstdio':
        args=[str(repo/'scripts/openarchi-mcp.py'),'--socket',str(path)]
        async with stdio_client(StdioServerParameters(command=sys.executable,args=args)) as streams:
            yield streams
    else:
        async with transport(kind,output,path) as streams:
            yield streams


def fingerprint_tree(root):
    return {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in root.rglob('*') if p.is_file()}


def polygon(points):
    # Independent translated shoelace, not the application quantity engine.
    x0, y0 = points[0]['x'], points[0]['y']
    q = [(p['x'] - x0, p['y'] - y0) for p in points]
    return abs(sum(a[0]*b[1] - a[1]*b[0] for a, b in zip(q, q[1:]+q[:1]))) / 2


async def scenario(repo, model, config, output, kind, expected_count=4):
    output.mkdir()
    calls = []
    runtime = tempfile.TemporaryDirectory(prefix='oa-jobs-sdk-', dir='/tmp')
    path = Path(runtime.name) / 'ipc/app.sock'
    env = {**os.environ, 'OPENARCHI_AUTOMATION_WRITE': '0',
           'OPENARCHI_AUTOMATION_JOURNAL_DIR': str(output / 'journal')}
    command = [str(repo / 'target/debug/examples/automation_protocol_host'), str(path), str(model),
               '--application-host', '--plugins=' + str(config)]
    (output / 'host-intent.json').write_text(json.dumps({'command':command,'effects':'read existing project and job store only'},ensure_ascii=False,indent=2)+'\n')
    host = subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    before = fingerprint_tree(config)
    try:
        for _ in range(200):
            assert host.poll() is None, 'owned host stopped; do not restart without inspecting result'
            if path.exists(): break
            await asyncio.sleep(.025)
        else: raise AssertionError('owned host not ready')
        async with connected(repo, kind, output, path) as (read, write, *rest):
            async with ClientSession(read, write) as client:
                await client.initialize()
                catalog = await client.list_tools()
                for name in ['list_plugin_commands', 'list_plugin_jobs', 'read_plugin_job']:
                    assert next(t for t in catalog.tools if t.name == name).annotations.read_only_hint

                async def call(name, args, error=None):
                    n=len(calls)
                    (output / f'{n:03}-{name}-request.json').write_text(json.dumps(args,ensure_ascii=False,indent=2)+'\n')
                    start=perf_counter();response=await client.call_tool(name,args)
                    record={'tool':name,'seconds':perf_counter()-start,'error':response.is_error,'result':response.structured_content}
                    calls.append(record)
                    (output / f'{n:03}-{name}-result.json').write_text(json.dumps(record,ensure_ascii=False,indent=2)+'\n')
                    if error: assert response.is_error and record['result']['error']['code']==error,record
                    else: assert not response.is_error,record
                    return record['result']

                target=(await call('get_target',{}))['target']
                context=await call('get_context',target)
                assert context['permissions']==['read']
                commands=await call('list_plugin_commands',{'target':target,'offset':0,'limit':4})
                assert commands['discovery_only'] and not commands['remote_dispatch']
                # Only job artifacts were copied: external provider is absent here.
                assert [r['manifest']['id'] for r in commands['entries']]==['org.openarchi.quantities']
                ids=[];index=None
                while True:
                    page=await call('list_plugin_jobs',{'target':target,'expected_revision':context['revision'],
                        'offset':len(ids),'limit':2,'index_sha256':index})
                    ids.extend(page['request_ids']);index=page['index_sha256']
                    if page['next_offset'] is None: break
                    assert page['next_offset']==len(ids)
                assert len(ids)==expected_count and ids==sorted(ids)
                public_model=json.loads(model.read_text())
                all_elements=public_model['elements']
                recovered=[]
                for request_id in ids:
                    raw=bytearray();hash_=None;first=None
                    while True:
                        part=await call('read_plugin_job',{'target':target,'expected_revision':context['revision'],
                            'expected_context_revision':context['context_revision'],'request_id':request_id,
                            'offset':len(raw),'limit':1024,'content_sha256':hash_})
                        if first is None: first=part
                        else:
                            for key in ['identity','input_status','current_input_sha256','phase','total_bytes','content_sha256']:
                                assert part[key]==first[key],(key,part)
                        assert part['input_status']=='current' and part['phase']=='Completed' and not part['dispatch']
                        data=bytes.fromhex(part['data']);assert len(data)==part['returned_bytes']
                        raw.extend(data);hash_=part['content_sha256']
                        if part['next_offset'] is None:
                            assert len(raw)==part['total_bytes'] and hashlib.sha256(raw).hexdigest()==hash_
                            break
                        assert part['next_offset']==len(raw)
                    bundle=json.loads(raw);identity=bundle['intent']['identity']
                    assert identity['request_id']==request_id and identity['project_id']==target['project_id']
                    inputs=bundle['intent']['input'];members=inputs['elements']
                    expected=[e for e in all_elements if e['story']==inputs['story'] and e['design_option']==inputs['option']
                        and e.get('worksheet') is None and e['shape']['kind'] in ['Zone','ConceptMass']]
                    assert members==sorted(expected,key=lambda e:e['id'])
                    assert len(members)==4 and all(e['shape']['kind']=='ConceptMass' for e in members)
                    areas=[polygon(e['shape']['spec']['outline'])-sum(polygon(h) for h in e['shape']['spec']['holes']) for e in members]
                    volumes=[a*e['shape']['spec']['height'] for a,e in zip(areas,members)]
                    report=bundle['result']['terminal']['report']
                    assert abs(report['concept_masses']['area_m2']-sum(areas))<1e-8
                    assert abs(report['concept_masses']['volume_m3']-sum(volumes))<1e-8
                    assert abs(sum(areas)-69.648)<1e-8 and abs(sum(volumes)-397.2438)<1e-8
                    assert report['zones']['element_ids']==[] and report['zones']['area_m2']==0
                    if bundle['intent'].get('execution'):
                        assert inputs['program']=={'sheets':[]}
                        assert report['program_review']['rows']==[] and report['program_review']['unassigned_zone_ids']==[]
                        process_raw=bytearray();process_hash=None
                        while True:
                            part=await call('read_plugin_job',{'target':target,'expected_revision':context['revision'],
                                'expected_context_revision':context['context_revision'],'request_id':request_id,
                                'artifact':'process','offset':len(process_raw),'limit':1024,'content_sha256':process_hash})
                            assert part['artifact']=='process'
                            process_raw.extend(bytes.fromhex(part['data']));process_hash=part['content_sha256']
                            if part['next_offset'] is None:
                                assert len(process_raw)==part['total_bytes'] and hashlib.sha256(process_raw).hexdigest()==process_hash
                                break
                            assert part['next_offset']==len(process_raw)
                        receipt=json.loads(process_raw)
                        assert receipt['identity']==identity and receipt['exit_code']==0
                        assert not receipt['cancelled'] and not receipt['timed_out'] and receipt['protocol_error'] is None
                        (output / f'{request_id}.process.json').write_bytes(process_raw)
                    (output / f'{request_id}.recovered.json').write_bytes(raw)
                    recovered.append(request_id)
                args={'target':target,'expected_revision':context['revision'],'expected_context_revision':context['context_revision'],
                    'request_id':ids[0],'offset':0,'limit':1024}
                await call('read_plugin_job',{**args,'content_sha256':'wrong'},'ARTIFACT_CHANGED')
                await call('read_plugin_job',{**args,'expected_context_revision':'old'},'CONTEXT_CONFLICT')
                wrong={**target,'project_id':'0'*64}
                await call('read_plugin_job',{**args,'target':wrong},'TARGET_MISMATCH')
                assert (await call('get_context',target))==context
                assert fingerprint_tree(config)==before
                (output / 'result.json').write_text(json.dumps({'status':'pass','transport':kind,'recovered':recovered,
                    'provider':'absent, original records still readable','mutations':'none','readonly_permissions':True,
                    'seconds':[c['seconds'] for c in calls],'limits':'headless default host, not actual AI or final native package'},indent=2)+'\n')
    finally:
        host.stdin.write(b'\n');host.stdin.flush();host.wait(timeout=5)
        (output / 'host-terminal.json').write_text(json.dumps({'pid':host.pid,'exit_code':host.returncode})+'\n')
        runtime.cleanup()


async def main():
    repo=Path(__file__).resolve().parents[2]
    model=Path(sys.argv[1]).resolve();job_root=Path(sys.argv[2]).resolve();output=Path(sys.argv[3]).resolve()
    output.mkdir()
    original=hashlib.sha256(model.read_bytes()).hexdigest()
    source_jobs=fingerprint_tree(job_root)
    config=output/'read-profile';config.mkdir()
    shutil.copytree(job_root,config/'plugin-jobs')
    # No provider config, no replay: both fresh processes read exactly the same four original IDs.
    expected_count=int(sys.argv[4]) if len(sys.argv)>4 else 4
    for kind in ['rawstdio','stdio','http']: await scenario(repo,model,config,output/kind,kind,expected_count)
    assert hashlib.sha256(model.read_bytes()).hexdigest()==original
    assert fingerprint_tree(job_root)==source_jobs
    (output/'summary.json').write_text(json.dumps({'status':'pass','input_sha256':original,
        'source_job_tree':'unchanged','transports':['raw stdio','SDK stdio','SDK HTTP'],'AI':'not_run','native_package':'not_run'},indent=2)+'\n')


if __name__=='__main__': asyncio.run(main())
