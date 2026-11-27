"""Worksheet lifecycle through real CLI/MCP subprocesses and one shared host."""
import copy
import json
import os
from pathlib import Path
import subprocess
import sys

cli, adapter, endpoint, folder, referenced_id = sys.argv[1:]
folder = Path(folder)
referenced_id = int(referenced_id)
log = []


def record(value):
    log.append(value)
    (folder / '命令记录.json').write_text(json.dumps(log, ensure_ascii=False, indent=2))


def run(command, params=None, method=None, ok=True):
    args = [sys.executable, cli, '--socket', endpoint, command]
    if method:
        args.append(method)
    if command in {'prepare', 'commit', 'undo', 'cancel'} or method:
        args += ['--receipt', str(folder / f'cli-request-{len(log)}.json')]
    process = subprocess.run(args, input=json.dumps(params or {}), text=True,
                             capture_output=True, timeout=25)
    assert process.stdout, process.stderr
    value = json.loads(process.stdout)
    record({'transport': 'cli', 'command': command, 'method': method,
            'params': params, 'response': value, 'exit': process.returncode})
    assert (process.returncode == 0) == ok, value
    assert ('error' not in value) == ok, value
    return value.get('result', value)


def mcp(name, arguments, ok=True):
    request = {'jsonrpc': '2.0', 'id': 2, 'method': 'tools/call',
               'params': {'name': name, 'arguments': arguments}}
    path = folder / f'mcp-request-{len(log)}.json'
    descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(descriptor, 'w') as output:
        json.dump({'endpoint': endpoint, 'request': request}, output, ensure_ascii=False)
        output.flush()
        os.fsync(output.fileno())
    descriptor = os.open(folder, os.O_RDONLY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)
    messages = [
        {'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {
            'protocolVersion': '2025-11-25', 'capabilities': {},
            'clientInfo': {'name': 'worksheet-integration', 'version': '1'}}},
        {'jsonrpc': '2.0', 'method': 'notifications/initialized'}, request,
    ]
    process = subprocess.run([sys.executable, adapter, '--socket', endpoint],
                             input=''.join(json.dumps(x) + '\n' for x in messages),
                             text=True, capture_output=True, timeout=25)
    assert process.returncode == 0, process.stderr
    replies = [json.loads(line) for line in process.stdout.splitlines()]
    value = next(reply for reply in replies if reply.get('id') == 2)
    record({'transport': 'mcp', 'request': request, 'response': value})
    assert 'error' not in value, value
    result = value['result']
    assert result['isError'] == (not ok), result
    return result['structuredContent']


target = run('target')['target']
context = run('context', target)
original_context = copy.deepcopy(context)
original = context['worksheets']
referenced = next(row for row in original if row['id'] == referenced_id)
suffix = folder.name[-10:]
created_name = f'Agent 新建工作表 {suffix}'
cli_name = f'CLI 已改名 {suffix}'
mcp_name = f'MCP 已改名 {suffix}'
assert all(row['name'] not in {created_name, cli_name, mcp_name} for row in original)
found = run('commands', {'target': target, 'query': 'worksheet', 'limit': 100})
assert 'worksheet' in [item['name'] for item in found['commands']], found
description = run('describe', {**target, 'command': 'worksheet'})
assert description['name'] == 'worksheet' and description['parameters_schema']


def params(edit, revision=None):
    return {'target': target,
            'expected_revision': context['revision'] if revision is None else revision,
            'expected_context_revision': context['context_revision'],
            'change': {'version': 1, 'edits': [{'operation': 'worksheet', 'edit': edit}]}}


def prepare(edit, ok=True, discovered=False, revision=None):
    return run('call' if discovered else 'prepare', params(edit, revision),
               method='prepare_discovered_change' if discovered else None, ok=ok)


def commit(preview, request_id):
    return run('commit', {'target': target, 'preview_id': preview['preview_id'],
                         'request_id': request_id})


def refreshed():
    global context
    context = run('context', target)
    return context['worksheets']


prepare({'action': 'create', 'name': '   '}, ok=False)
prepare({'action': 'create', 'name': 'bad\nname'}, ok=False)
prepare({'action': 'create', 'name': '名' * 100}, ok=False)
prepare({'action': 'remove', 'id': referenced_id, 'expected_name': referenced['name']}, ok=False)
assert run('context', target) == context, 'refusal changed authoritative state'
create = {'action': 'create', 'name': created_name}
missing_scope = params(create)
missing_scope.pop('expected_context_revision')
run('prepare', missing_scope, ok=False)
cancelled = prepare(create)
assert run('context', target) == context, 'prepare changed worksheet list/history'
run('cancel', {'target': target, 'preview_id': cancelled['preview_id']})
run('commit', {'target': target, 'preview_id': cancelled['preview_id'],
               'request_id': 'worksheet-cancelled'}, ok=False)
preview = prepare(create)
commit(preview, 'worksheet-create')
sheets = refreshed()
created = [row for row in sheets if row['id'] not in {item['id'] for item in original}]
assert len(created) == 1 and created[0]['name'] == created_name, sheets
created_id = created[0]['id']
assert [row for row in sheets if row['id'] != created_id] == original
assert context['active_worksheet'] == original_context['active_worksheet'], 'creation silently switched active scope'
assert context['revision'] == original_context['revision'] + 1
rename = {'action': 'rename', 'id': created_id, 'expected_name': created_name, 'name': cli_name}
prepare(rename, ok=False, revision=original_context['revision'])
prepare({**rename, 'expected_name': 'stale name'}, ok=False)
prepare({**rename, 'unknown': True}, ok=False)
preview = prepare(rename, discovered=True)
assert run('context', target) == context
commit(preview, 'worksheet-cli-rename')
sheets = refreshed()
assert next(row for row in sheets if row['id'] == created_id)['name'] == cli_name
prepare(rename, ok=False)  # current revision, obsolete name must still refuse
prepare({'action': 'remove', 'id': referenced_id, 'expected_name': referenced['name']}, ok=False)
before_remove = copy.deepcopy(sheets)
preview = prepare({'action': 'remove', 'id': created_id, 'expected_name': cli_name})
assert run('context', target) == context
commit(preview, 'worksheet-cli-remove')
assert refreshed() == original
run('undo', {'target': target, 'request_id': 'worksheet-cli-remove'})
assert refreshed() == before_remove
assert run('operation', {'target': target, 'request_id': 'worksheet-cli-remove'})['status'] == 'undone'

assert mcp('describe_command', {**target, 'command': 'worksheet'}) == description
assert mcp('get_context', target)['worksheets'] == before_remove
edit = {'action': 'rename', 'id': created_id, 'expected_name': cli_name, 'name': mcp_name}
bad = params({**edit, 'expected_name': created_name})
mcp('prepare_native_change', bad, ok=False)
preview = mcp('prepare_native_change', params(edit))
assert run('context', target) == context
mcp('commit_change', {'target': target, 'preview_id': preview['preview_id'],
                      'request_id': 'worksheet-mcp-rename'})
sheets = refreshed()
assert next(row for row in sheets if row['id'] == created_id)['name'] == mcp_name
assert mcp('get_context', target)['worksheets'] == sheets
mcp('undo_operation', {'target': target, 'request_id': 'worksheet-mcp-rename'})
assert refreshed() == before_remove
assert [row for row in context['worksheets'] if row['id'] != created_id] == original
result = {'status': 'pass', 'created_id': created_id, 'created_name': created_name,
          'cli_name': cli_name, 'mcp_name': mcp_name, 'commands': len(log)}
(folder / '场景结果.json').write_text(json.dumps(result, ensure_ascii=False, indent=2))
print(json.dumps(result, ensure_ascii=False))
