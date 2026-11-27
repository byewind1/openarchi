#!/usr/bin/env python3
"""Service fault injection only, never counted as an AI modeling success."""
import argparse
import json
import socket
from pathlib import Path


def probe(path, project_path):
    log=[]
    def call(method, params=None, lose=False):
        frame={'method':method}
        if params is not None:frame['params']=params
        with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as stream:
            stream.settimeout(6);stream.connect(path)
            stream.sendall((json.dumps(frame)+'\n').encode())
            if lose:
                log.append({'method':method,'request':params,'response':'intentionally discarded'})
                return
            with stream.makefile('rb') as reader:response=json.loads(reader.readline())
        log.append({'method':method,'response':response})
        assert 'error' not in response,response
        return response['result']
    target=call('get_target')['target'];context=call('get_context',target)
    project=json.loads(Path(project_path).read_text())
    baseline=json.loads(json.dumps(project))
    element=next(e for e in project['elements'] if e['shape']['kind']=='Wall' and e['shape']['start']=={'x':30.,'y':30.} and e['shape']['end']=={'x':38.,'y':30.})
    wall_id=element['id'];element['id']=0;element['shape']['height']=3.2
    batch={'version':1,'creates':[],'edits':[{'operation':'update','target':{'kind':'existing','value':wall_id},'template':{'element':element,'host':None}}]}
    # Rejected input must preserve the project/revision/history.
    element['shape']['height']=0.
    with socket.socket(socket.AF_UNIX,socket.SOCK_STREAM) as stream:
        stream.settimeout(6);stream.connect(path);stream.sendall((json.dumps({'method':'prepare_change','params':{'target':target,'expected_revision':context['revision'],'change':batch}})+'\n').encode())
        with stream.makefile('rb') as reader:invalid=json.loads(reader.readline())
    assert 'error' in invalid,invalid
    assert call('get_context',target)==context,'invalid prepare polluted context/history'
    log.append({'invalid_parameter':invalid,'unchanged_context':True})
    element['shape']['height']=3.2
    preview=call('prepare_change',{'target':target,'expected_revision':context['revision'],'change':batch})
    commit={'target':target,'preview_id':preview['preview_id'],'request_id':'m1-response-loss-check-v1'}
    call('commit_change',commit,lose=True)
    original={'target':target,'request_id':commit['request_id']}
    # The serialized server accepts the recovery request after processing the lost response.
    recovered=call('get_operation',original)
    assert recovered['status']=='committed'
    retry=call('commit_change',commit)
    assert retry['receipt']==recovered['receipt']
    now=call('get_context',target);assert now['revision']==context['revision']+1
    read=call('query_model',{'target':target,'expected_revision':now['revision'],'ids':[wall_id],'fields':['id','shape'],'limit':1})
    assert read['elements'][0]['shape']['height']==3.2
    call('undo_operation',original)
    now=call('get_context',target)
    read=call('query_model',{'target':target,'expected_revision':now['revision'],'ids':[wall_id],'fields':['id','shape'],'limit':1})
    assert read['elements'][0]['shape']['height']==3.
    call('save_project',{'target':target,'expected_revision':now['revision'],'filename':Path(project_path).name})
    final=json.loads(Path(project_path).read_text())
    before_nonce=baseline.pop('_openarchi_save_id',None)
    after_nonce=final.pop('_openarchi_save_id',None)
    assert final==baseline,"fault probe failed to restore complete parameter document and persistent identity"
    if before_nonce is not None:assert after_nonce!=before_nonce,'explicit save must advance its file generation'
    return {'classification':'handwritten service fault injection; not AI success','lost_response_recovery':'pass','duplicate_commit_count':0,'invalid_parameter_no_pollution':'pass','undo_restored_height':3.,'log':log}


if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('socket');parser.add_argument('project');args=parser.parse_args()
    print(json.dumps(probe(args.socket,args.project),indent=2))
