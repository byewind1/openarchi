"""Script workflow used by the thin CLI. Does not own a live model."""
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time


def digest(data):
    return hashlib.sha256(data).hexdigest()


def load(path, maximum):
    data = Path(path).read_bytes()
    if len(data) > maximum:
        raise ValueError('Input exceeds bounded script limit')
    return data


def workflow(args, call, persist):
    # Directory receipts and process-group cancellation are currently Unix-only.
    # Reject before creating a run directory or executing user code on Windows.
    if os.name == 'nt':
        return {'error': {'code': 'SCRIPT_PLATFORM_UNAVAILABLE',
                          'state': 'platform_unavailable', 'model_changed': False,
                          'message': 'The local script workflow currently requires Unix.'}}
    action = args.method
    def host(method, params, receipt=None):
        if not args.socket:
            raise ValueError('A running application --socket is required')
        result = call(args.socket, method, params, receipt=receipt, timeout=args.timeout)
        if 'error' in result:
            return result
        return result
    if action == 'capabilities':
        result=host('get_native_schema',{})
        if 'error' in result:return result
        return {'result':{'script_version':result['result'].get('script_version'),'sdk_version':'0.2.5',
                          'source_version':result['result'].get('script_max_source_version',1),
                          'types':['concept_mass','wall','slab','opening','column','beam','roof','curtain_wall','stair','ramp','railing','void_opening','corner_window','zone','grid_element','gsm_object'],
                          'max_outputs':result['result'].get('script_max_outputs',32),
                          'runner':'trusted local Python; not an OS sandbox',
                          'build_writes_project':False,'controlled_rerun':True,'auto_rerun':False}}
    if action == 'snapshot':
        if not args.output:
            raise ValueError('snapshot requires --output FILE')
        target=host('get_target',{})
        if 'error' in target:return target
        target=target['result']['target']
        context=host('get_context',target)
        if 'error' in context:return context
        context=context['result']
        ids=context['selection']
        objects=[]
        if ids:
            compact=context.get('capability_version',0)>=50
            result=host('query_model',{'target':target,'expected_revision':context['revision'],'ids':ids,
                                      'fields':['id','kind','spatial_edit','gsm_object'] if compact else ['id','kind','shape','spatial_edit'],'limit':100})
            if 'error' in result:return result
            if result['result']['next_cursor'] is not None:
                raise ValueError('Snapshot selection exceeds v1 bound; select at most 100 objects')
            objects=result['result']['elements']
            if compact:
                ordinary=[o['id'] for o in objects if o['kind']!='GSM object']
                if ordinary:
                    result=host('query_model',{'target':target,'expected_revision':context['revision'],'ids':ordinary,
                                              'fields':['id','shape'],'limit':100})
                    if 'error' in result:return result
                    if result['result']['next_cursor'] is not None:
                        raise ValueError('Snapshot geometry exceeds the bounded page; reduce the selection')
                    shapes={o['id']:o['shape'] for o in result['result']['elements']}
                    for o in objects:
                        if o['id'] in shapes:o['shape']=shapes[o['id']]
                for o in objects:
                    if o['kind']!='GSM object':o.pop('gsm_object',None)
        value={'version':1,'context':context,'objects':objects}
        persist(args.output,value)
        return {'result':{'input':str(Path(args.output).absolute()),'input_sha256':digest(Path(args.output).read_bytes()),
                          'target':target,'revision':context['revision'],'object_count':len(objects)}}
    if action == 'build':
        if not args.source or not args.input or not args.run_dir:
            raise ValueError('build requires --source FILE --input SNAPSHOT --run-dir NEW_DIRECTORY')
        source=load(args.source,16384)
        snapshot=load(args.input,2*1024*1024)
        input_value=json.loads(snapshot)
        if input_value.get('version')!=1 or not isinstance(input_value.get('context'),dict):
            raise ValueError('Unsupported snapshot')
        params=json.loads(load(args.parameters,8192)) if args.parameters else {}
        if not isinstance(params,dict):raise ValueError('Parameters must be an object')
        root=Path(args.run_dir).absolute()
        root.mkdir(mode=0o700,parents=False,exist_ok=False)
        run_id=os.urandom(32).hex()
        persist(root/'run.json',{'version':1,'run_id':run_id,'state':'registered','source_sha256':digest(source),
                                 'input_sha256':digest(snapshot)})
        (root/'source.py').write_bytes(source)
        (root/'input.json').write_bytes(snapshot)
        persist(root/'parameters.json',params)
        sdk=Path(__file__).resolve().parents[1]/'tools/python-sdk'
        # The child receives no endpoint or credentials. This is NOT OS isolation.
        environment={'PATH':os.environ.get('PATH','/usr/bin:/bin'), 'PYTHONPATH':str(sdk), 'PYTHONIOENCODING':'utf-8', 'PYTHONDONTWRITEBYTECODE':'1'}
        output=(root/'stdout.txt').open('wb');errors=(root/'stderr.txt').open('wb')
        with output,errors:
            child=subprocess.Popen([sys.executable,'-m','openarchi.runner',str(root)],cwd=root,
                                   env=environment,stdout=output,stderr=errors,start_new_session=True)
            start=time.monotonic();reason=None
            try:
                while child.poll() is None:
                    if (root/'cancel.request').exists():reason='cancelled'
                    if time.monotonic()-start>args.timeout:reason='timeout'
                    if (root/'stdout.txt').stat().st_size+(root/'stderr.txt').stat().st_size>131072:reason='log_limit'
                    if reason:
                        os.killpg(child.pid,signal.SIGKILL);child.wait();break
                    time.sleep(.02)
            except BaseException:
                if child.poll() is None:os.killpg(child.pid,signal.SIGKILL);child.wait()
                raise
        if reason or child.returncode:
            state=reason or 'build_failed'
            persist(root/'terminal.json',{'state':state,'exit_code':child.returncode})
            return {'error':{'code':'SCRIPT_BUILD_FAILED','state':state,'run_dir':str(root),
                             'diagnostic':str(root/'stderr.txt'),'model_changed':False}}
        built=json.loads(load(root/'build.json',262144))
        base_run_id=getattr(args,'base_run',None) or built.get('base_run_id')
        if base_run_id:
            source_version=2
            update_policy=({'conflict':'preserve_user_modified' if getattr(args,'preserve_user_modified',False) else 'reject_user_modified',
                            'remove_obsolete':bool(getattr(args,'remove_obsolete',False))}
                           if getattr(args,'base_run',None) else built.get('update_policy') or
                           {'conflict':'reject_user_modified','remove_obsolete':False})
        else:
            source_version=built.get('source_version',1)
            update_policy=None
        source_record={'version':source_version,'run_id':run_id,'source':source.decode('utf-8'),
                       'source_sha256':digest(source),'parameters':params,'input_sha256':digest(snapshot),
                       'assumptions':built['assumptions']}
        if base_run_id:
            source_record['base_run_id']=base_run_id
            source_record['update_policy']=update_policy
        context=input_value['context']
        request={'target':context['target'],'expected_revision':context['revision'],
                 'expected_context_revision':context['context_revision'],'source':source_record,'change':built['change']}
        if len((json.dumps({'method':'prepare_script','params':request},ensure_ascii=False)+'\n').encode())>262144:
            raise ValueError('Script source and proposal exceed host frame budget')
        persist(root/'prepare.json',request)
        persist(root/'terminal.json',{'state':'built','model_changed':False})
        return {'result':{'run_id':run_id,'run_dir':str(root),'state':'built','count':len(built['change']['creates']),
                          'model_changed':False,'next':'script prepare --run-dir '+str(root)}}
    if action in {'prepare','inspect','commit','result','undo','cancel'}:
        if not args.run_dir:raise ValueError('A saved --run-dir is required')
        root=Path(args.run_dir)
        run=json.loads(load(root/'run.json',8192))
        request=json.loads(load(root/'prepare.json',262144)) if (root/'prepare.json').exists() else None
        if action=='cancel' and not (root/'prepare-original.json').exists():
            persist(root/'cancel.request',{'run_id':run['run_id']})
            return {'result':{'state':'cancel_requested','model_changed':False}}
        if request is None:
            return {'result':{'run':run,'terminal':json.loads(load(root/'terminal.json',8192)) if (root/'terminal.json').exists() else None}}
        if action=='prepare':
            return host('prepare_script',request,str(root/'prepare-original.json'))
        target=host('get_target',{})
        if 'error' in target:return target
        target=target['result']['target']
        if target!=request['target'] and (action not in {'inspect','result'} or target['project_id']!=request['target']['project_id']):
            # Preserve original service and target; restart recovery uses the existing operation protocol explicitly.
            return {'error':{'code':'TARGET_MISMATCH','original_target':request['target'],'run_id':run['run_id']}}
        inspected=host('inspect_script',{'target':target,'run_id':run['run_id']})
        if 'error' in inspected or action in {'inspect','result'}:return inspected
        info=inspected['result'];preview=info.get('preview_id')
        operation={'target':target,'request_id':'script-'+run['run_id']}
        if action=='commit':return host('commit_change',{**operation,'preview_id':preview},str(root/'commit-original.json'))
        if action=='undo':return host('undo_operation',operation,str(root/'undo-original.json'))
        if action=='cancel':return host('cancel_operation',{'target':target,'preview_id':preview},str(root/'cancel-original.json'))
    raise ValueError('Unknown script action')
