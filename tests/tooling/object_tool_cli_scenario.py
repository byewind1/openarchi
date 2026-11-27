"""Real CLI subprocess to an AtelierApp dispatcher; authored fixture only."""
import copy
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import sys
import threading
import time

cli, endpoint, denied_endpoint, directory, fixture_path = sys.argv[1:]
directory = Path(directory)
fixture = json.loads(Path(fixture_path).read_text())
log = []


def publish_json(path, value):
    """Publish a complete same-filesystem document; never expose an empty marker."""
    pending = path.with_name(f'.{path.name}.{os.getpid()}.pending')
    with pending.open('x') as output:
        json.dump(value, output, ensure_ascii=False, indent=2)
    os.replace(pending, path)


def run(method, params=None, *, transport=endpoint, ok=True):
    command = [sys.executable, cli, '--socket', transport, '--timeout', '20',
               '--receipt', str(directory / f'request-{len(log):03d}.json'),
               'call', method]
    process = subprocess.run(command, input=json.dumps(params or {}), text=True,
                             capture_output=True, timeout=25)
    value = json.loads(process.stdout)
    log.append({'method': method, 'params': params, 'response': value,
                'exit': process.returncode, 'transport': transport})
    publish_json(directory / 'object-tool-cli-evidence.json', log)
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    return value.get('result', value)


target = run('get_target')['target']
denied_target = run('get_target', transport=denied_endpoint)['target']
initial_context = run('get_context', target)
initial = run('get_object_tool', target)
assert initial['state_scope'] == 'document_session'
assert initial['model_authority'] == 'project'
assert initial['preview_is_derived'] is True


def model(transport=endpoint, identity=target):
    context = run('get_context', identity, transport=transport)
    return run('query_model', {'target': identity, 'expected_revision': context['revision'],
                             'kind': 'GSM object', 'fields': ['id', 'shape', 'bounds'],
                             'limit': 20}, transport=transport)['elements']


original = model()
original_item = next(item for item in original if item['id'] == fixture['element_id'])
assert math.isclose(original_item['bounds']['max'][0] - original_item['bounds']['min'][0], 2.0, abs_tol=1e-9)
denied_original = model(denied_endpoint, denied_target)
counter = 0


def invoke(parameters, *, ok=True, transport=endpoint, request_id=None):
    global counter
    context = run('get_context', target)
    identifier = request_id or f'object-settings-{counter:03d}'
    counter += 1
    request = {'target': target, 'expected_revision': context['revision'],
               'request_id': identifier, 'command_id': 'tool.object_settings',
               'parameters': parameters}
    return run('invoke_workbench_command', request, ok=ok, transport=transport)


# Direct local-resource choice uses the same host-owned settings session.
invoke({'action': 'open_selection', 'element_id': fixture['element_id']})
surface_opened = run('get_object_tool', target)
invoke({'action': 'choose_material', 'expected_generation': surface_opened['generation'],
        'parameter': 'top', 'surface': {'kind':'installed', 'candidate_id':fixture['surface_candidate_id']}})
surface_chosen = run('get_object_tool', target)
assert surface_chosen['draft']['value']['instance']['material_bindings']['top']
assert model() == original
invoke({'action': 'choose_material', 'expected_generation': surface_chosen['generation'],
        'parameter':'missing', 'surface':{'kind':'project','id':'Timber'}}, ok=False)
assert run('get_object_tool', target) == surface_chosen
invoke({'action':'cancel','expected_generation':surface_chosen['generation']})
assert model() == original

invoke({'action': 'open_defaults'})
opened = run('get_object_tool', target)
assert opened['open'] and opened['draft']['element_id'] is None
candidate = copy.deepcopy(opened['draft']['value']['instance'])
candidate['parameters']['a'] = 4.25
stale = invoke({'action': 'set', 'expected_generation': opened['generation'] - 1,
                'instance': candidate, 'story': 0}, ok=False)
assert stale['error']['code'] in {'COMMAND_BLOCKED', 'USER_INTERACTION_ACTIVE'}
if stale['error']['code'] == 'COMMAND_BLOCKED':
    assert 'GSM_SETTINGS_GENERATION_CONFLICT' in stale['error']['message']
assert run('get_object_tool', target) == opened
invoke({'action': 'set', 'expected_generation': opened['generation'],
        'instance': candidate, 'story': 0})
changed = run('get_object_tool', target)
assert changed['draft']['value']['instance']['parameters']['a'] == 4.25
assert model() == original, 'settings draft changed the authoritative model'

# Lose one completed default-accept response. Query its original operation ID
# through the same service path; never replay the submitted action.
proxy_path = str(directory / 'fault.sock')
server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
server.bind(proxy_path)
server.listen()
proxy_errors = []


def proxy():
    try:
        with server:
            for index in range(2):
                connection, _ = server.accept()
                with connection, socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as backend:
                    connection.settimeout(20)
                    backend.settimeout(20)
                    with connection.makefile('rb') as reader:
                        request = reader.readline(65537)
                    backend.connect(endpoint)
                    backend.sendall(request)
                    with backend.makefile('rb') as reader:
                        response = reader.readline(4 * 1024 * 1024 + 1)
                    if index == 0:
                        assert json.loads(response)['result']['status'] == 'completed'
                    else:
                        connection.sendall(response)
    except Exception as error:
        proxy_errors.append(str(error))


worker = threading.Thread(target=proxy, daemon=True)
worker.start()
identifier = 'object-default-accept-lost-response'
unknown = invoke({'action': 'accept', 'expected_generation': changed['generation']},
                 transport=proxy_path, request_id=identifier, ok=False)
assert unknown['error']['code'] == 'OUTCOME_UNKNOWN'
receipt = run('get_workbench_operation', {'target': target, 'request_id': identifier},
              transport=proxy_path)
assert receipt['status'] == 'completed' and receipt['model_changed'] is False
worker.join(timeout=25)
assert not worker.is_alive() and not proxy_errors, proxy_errors
accepted = run('get_object_tool', target)
assert not accepted['open'] and accepted['draft'] is None
assert accepted['generation'] == changed['generation'] + 1
assert accepted['defaults']['instance']['parameters']['a'] == 4.25
assert model() == original

invoke({'action': 'open_defaults'})
opened = run('get_object_tool', target)
cancelled_candidate = copy.deepcopy(candidate)
cancelled_candidate['parameters']['a'] = 9.0
invoke({'action': 'set', 'expected_generation': opened['generation'],
        'instance': cancelled_candidate, 'story': 0})
draft = run('get_object_tool', target)
invoke({'action': 'cancel', 'expected_generation': draft['generation']})
cancelled = run('get_object_tool', target)
assert cancelled['defaults']['instance']['parameters']['a'] == 4.25
assert not cancelled['open'] and model() == original
assert run('get_context', target)['revision'] == initial_context['revision']

# The Rust harness makes one explicit native parameter edit while this remote
# session is open. Its generation and manual draft must survive a stale request.
invoke({'action': 'open_defaults'})
prior_manual = run('get_object_tool', target)
publish_json(directory / 'manual-edit-request.json', prior_manual)


def wait_for(name):
    path = directory / name
    deadline = time.monotonic() + 15
    while not path.exists():
        assert time.monotonic() < deadline, f'harness timeout: {name}'
        time.sleep(0.002)
    return json.loads(path.read_text())


manual = wait_for('manual-edit-applied.json')
assert manual['generation'] > prior_manual['generation']
assert manual['remote_controlled'] is False
assert manual['draft']['value']['instance']['parameters']['a'] == 7.0
rejected = invoke({'action': 'set', 'expected_generation': prior_manual['generation'],
                   'instance': candidate, 'story': 0}, ok=False)
assert rejected['error']['code'] in {'USER_INTERACTION_ACTIVE', 'COMMAND_BLOCKED'}
assert run('get_object_tool', target) == manual, 'stale remote request overwrote a manual edit'
publish_json(directory / 'manual-denial-observed.json', {})
wait_for('manual-cancelled.json')
assert not run('get_object_tool', target)['open']
assert model() == original

# An independently configured read-only host cannot prepare a real GSM edit or
# start the tool settings write path. These requests never grant permissions.
denied_context = run('get_context', denied_target, transport=denied_endpoint)
denied_change = copy.deepcopy(fixture['instance'])
denied_change['parameters']['a'] = 99.0
rejected = run('prepare_native_change', {
    'target': denied_target, 'expected_revision': denied_context['revision'],
    'expected_context_revision': denied_context['context_revision'],
    'change': {'version': 1, 'edits': [{'operation': 'update',
        'target': {'kind': 'existing', 'value': fixture['element_id']},
        'geometry': {'type': 'gsm_object', 'instance': denied_change}}]}},
    transport=denied_endpoint, ok=False)
assert rejected['error']['code'] == 'WRITE_NOT_AUTHORIZED', rejected
rejected = run('invoke_workbench_command', {
    'target': denied_target, 'expected_revision': denied_context['revision'],
    'request_id': 'read-only-object-settings-rejected',
    'command_id': 'tool.object_settings', 'parameters': {'action': 'open_defaults'}},
    transport=denied_endpoint, ok=False)
assert rejected['error']['code'] == 'WRITE_NOT_AUTHORIZED', rejected
assert model(denied_endpoint, denied_target) == denied_original

# Confirm a selected instance through the same typed settings session. It must
# change real evaluated geometry and exactly one authoritative model revision.
invoke({'action': 'open_selection', 'element_id': fixture['element_id']})
selected = run('get_object_tool', target)
assert selected['draft']['element_id'] == fixture['element_id']
edited = copy.deepcopy(selected['draft']['value']['instance'])
edited['parameters']['a'] = 5.5
invoke({'action': 'set', 'expected_generation': selected['generation'],
        'instance': edited, 'story': 0})
edited_state = run('get_object_tool', target)
assert model() == original
receipt = invoke({'action': 'accept', 'expected_generation': edited_state['generation']},
                 request_id='object-selected-parameter-accept')
assert receipt['model_changed'] is True
assert receipt['revision_after'] == receipt['revision_before'] + 1
updated = model()
assert len(updated) == len(original)
item = next(item for item in updated if item['id'] == fixture['element_id'])
assert item['shape']['spec']['parameters']['a'] == 5.5
assert math.isclose(item['bounds']['max'][0] - item['bounds']['min'][0], 5.5, abs_tol=1e-9)
assert updated != original
assert run('get_workbench_operation', {'target': target,
    'request_id': 'object-selected-parameter-accept'}) == receipt
# A library change uses the same host settings draft, preserves the placed
# identity/transform and commits only after explicit acceptance.
replacement_id=fixture['replacement_definition_id']
invoke({'action':'open_selection','element_id':fixture['element_id']})
opened=run('get_object_tool',target)
refused=invoke({'action':'choose_definition','expected_generation':opened['generation'],'definition_id':'missing'},ok=False)
assert run('get_object_tool',target)==opened
invoke({'action':'choose_definition','expected_generation':opened['generation'],'definition_id':replacement_id})
chosen=run('get_object_tool',target)
assert chosen['draft']['value']['instance']['definition_id']==replacement_id
assert chosen['draft']['value']['instance']['parameters']=={}
assert model()==updated
invoke({'action':'cancel','expected_generation':chosen['generation']})
assert model()==updated
invoke({'action':'open_selection','element_id':fixture['element_id']})
opened=run('get_object_tool',target)
invoke({'action':'choose_definition','expected_generation':opened['generation'],'definition_id':replacement_id})
chosen=run('get_object_tool',target)
replacement_receipt=invoke({'action':'accept','expected_generation':chosen['generation']},request_id='object-library-replacement-accept')
assert replacement_receipt['model_changed']
replacement_model=model()
assert len(replacement_model)==len(updated)
placed=next(e for e in replacement_model if e['id']==fixture['element_id'])
old=next(e for e in updated if e['id']==fixture['element_id'])
for field in ['position','rotation_degrees','bottom_offset','random_seed']:
    assert placed['shape']['spec'].get(field)==old['shape']['spec'].get(field),field
assert placed['shape']['spec']['bundle']!=old['shape']['spec']['bundle']
assert placed['shape']['spec']['parameters']=={}
assert math.isclose(placed['bounds']['max'][0]-placed['bounds']['min'][0],1.25,abs_tol=1e-9)
assert run('get_workbench_operation',{'target':target,'request_id':'object-library-replacement-accept'})==replacement_receipt
# Explicitly restore the authored sample for the existing harness assertions;
# this is a separate settings operation, not presented as Undo.
invoke({'action':'open_selection','element_id':fixture['element_id']})
opened=run('get_object_tool',target)
invoke({'action':'set','expected_generation':opened['generation'],'instance':old['shape']['spec'],'story':0})
edited_state=run('get_object_tool',target)
invoke({'action':'accept','expected_generation':edited_state['generation']})
assert model()==updated
# The native Option gesture has a semantic CLI transaction, sharing the same
# pure GSM edit planner and the existing authoritative creation commands.
description=run('describe_command',{**target,'command':'copy_gsm'})
assert description['name']=='copy_gsm'
copy_change={'version':1,'edits':[{'operation':'copy_gsm','targets':[fixture['element_id']],'offset':{'x':2.,'y':-1.},'copies':1}]}
def prepare_copy(change,ok=True):
    c=run('get_context',target)
    return run('prepare_native_change',{'target':target,'expected_revision':c['revision'],'expected_context_revision':c['context_revision'],'change':change},ok=ok)
bad=copy.deepcopy(copy_change);bad['edits'][0]['targets']=[999999]
rejected=prepare_copy(bad,False)
assert 'GSM_COPY_TARGET_NOT_FOUND' in rejected['error'].get('message',''),rejected
assert model()==updated
cancelled=prepare_copy(copy_change)
assert model()==updated
run('cancel_operation',{'target':target,'preview_id':cancelled['preview_id']})
run('commit_change',{'target':target,'preview_id':cancelled['preview_id'],'request_id':'cancelled-object-copy'},ok=False)
assert model()==updated
denied_context=run('get_context',denied_target,transport=denied_endpoint)
denied_copy=run('prepare_native_change',{'target':denied_target,'expected_revision':denied_context['revision'],'expected_context_revision':denied_context['context_revision'],'change':copy_change},transport=denied_endpoint,ok=False)
assert denied_copy['error']['code']=='WRITE_NOT_AUTHORIZED',denied_copy
copy_preview=prepare_copy(copy_change)
run('commit_change',{'target':target,'preview_id':copy_preview['preview_id'],'request_id':'object-copy-cli'})
copied=model()
assert len(copied)==len(updated)+1
for original in updated:
    assert next(e for e in copied if e['id']==original['id'])==original
new=next(e for e in copied if e['id'] not in {v['id'] for v in updated})
source=next(e for e in updated if e['id']==fixture['element_id'])
assert new['shape']['spec']['bundle']==source['shape']['spec']['bundle']
assert new['shape']['spec']['parameters']==source['shape']['spec']['parameters']
assert new['shape']['spec']['position']=={'x':source['shape']['spec']['position']['x']+2.,'y':source['shape']['spec']['position']['y']-1.}
assert new['shape']['spec'].get('random_seed',0)>0
meta_context=run('get_context',target)
metadata=run('query_model',{'target':target,'expected_revision':meta_context['revision'],'kind':'GSM object','fields':['id','name','story','layer','material','design_option'],'limit':20})['elements']
original_meta=next(e for e in metadata if e['id']==fixture['element_id'])
copied_meta=next(e for e in metadata if e['id']==new['id'])
for field in ['name','story','layer','material','design_option']:
    assert copied_meta.get(field)==original_meta.get(field),field
assert run('get_operation',{'target':target,'request_id':'object-copy-cli'})['status']=='committed'
run('undo_operation',{'target':target,'request_id':'object-copy-cli'})
assert model()==updated
# Native model changes still suspend the old remote grant; no context read or
# operation query may renew it after the owned confirmations above.
publish_json(directory/'native-takeover-request.json',{})
wait_for('native-takeover-applied.json')
protected=model()
assert next(e for e in protected if e['id']==fixture['element_id'])['shape']['spec']['parameters']['a']==5.5
refused=invoke({'action':'open_defaults'},ok=False)
assert refused['error']['code']=='WRITE_AUTHORIZATION_SUSPENDED'
run('get_context',target)
assert run('get_workbench_operation',{'target':target,'request_id':'object-library-replacement-accept'})==replacement_receipt
refused=invoke({'action':'open_defaults'},ok=False)
assert refused['error']['code']=='WRITE_AUTHORIZATION_SUSPENDED'
assert model()==protected
print(json.dumps({'status': 'pass', 'steps': len(log), 'parameter': 'a',
                  'default_value_m': 4.25, 'instance_value_m': 5.5,
                  'unknown_outcome_recovered_by_original_request': True,
                  'manual_generation_conflict_preserved': True,
                  'automatic_replays': 0, 'library_replacement_verified': True, 'copy_cli_verified': True, 'native_takeover_still_suspends': True}))
