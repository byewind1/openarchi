"""M3 real CLI and stdio MCP read-only audit_model_geometry acceptance scenario.

Runs without OPENARCHI_AUTOMATION_WRITE and without --receipt. Verifies the
independent describe_command discovery, CLI alias, MCP readOnlyHint/schema
reuse, deterministic findings and that the model/revision/dirty/undo state is
untouched.
"""
import json
from pathlib import Path
import subprocess
import sys

cli, mcp_script, endpoint, directory, expected_path = sys.argv[1:]
root = Path(directory)
expected = json.loads(Path(expected_path).read_text())
mode = expected['mode']
prefix = mode
log = []


def cli_call(method, params, ok=True, alias=None):
    if alias:
        params_path = root / f'params-{alias}-{len(log)}.json'
        params_path.write_text(json.dumps(params))
        command = [sys.executable, cli, '--socket', endpoint, '--timeout', '90',
                   alias, '--params', str(params_path)]
        process = subprocess.run(command, text=True, capture_output=True, timeout=100)
    else:
        command = [sys.executable, cli, '--socket', endpoint, '--timeout', '90',
                   'call', method]
        process = subprocess.run(command, input=json.dumps(params), text=True,
                                 capture_output=True, timeout=100)
    try:
        value = json.loads(process.stdout)
    except ValueError:
        raise AssertionError((process.returncode, process.stdout, process.stderr))
    log.append({'method': method, 'alias': alias, 'params': params,
                'response': value, 'exit': process.returncode})
    (root / f'audit-{prefix}-scenario-log.json').write_text(
        json.dumps(log, ensure_ascii=False, indent=2))
    assert (process.returncode == 0) == ok, (value, process.stderr, process.returncode)
    assert ('error' not in value) == ok, value
    return value.get('result', value)


def audit(params, ok=True, alias=None):
    # Deliberately no --receipt and no write authorization: audit is read-only.
    return cli_call('audit_model_geometry', params, ok=ok, alias=alias)


def check_result(result, spec, label):
    assert result['revision'] == spec['revision'], (label, result)
    assert result['status'] == spec['status'], (label, result['status'])
    assert result['summary']['error_count'] == spec['error_count'], (label, result['summary'])
    assert result['summary']['warning_count'] == spec['warning_count'], (label, result['summary'])
    assert result['truncated'] is False, result
    assert result['audited_elements'] >= spec.get('min_audited', 1), result
    findings = result['findings']
    assert isinstance(findings, list)
    rank = {'error': 0, 'warning': 1}
    keys = [(rank[f['severity']], f['code'], f['element_ids']) for f in findings]
    assert keys == sorted(keys), ('deterministic order violated', keys)
    by_code = {}
    for finding in findings:
        assert set(finding) == {
            'code', 'severity', 'element_ids', 'element_names', 'story',
            'location_m', 'measured_value', 'threshold_or_expected', 'message',
            'fix_hint'}, finding
        assert len(finding['element_ids']) == len(finding['element_names']), finding
        assert len(finding['location_m']) == 3, finding
        assert finding['severity'] in {'error', 'warning'}, finding
        by_code.setdefault(finding['code'], []).append(finding)
    expected_codes = spec.get('codes', {})
    assert set(by_code) == set(expected_codes), (label, sorted(by_code), sorted(expected_codes))
    for code, code_spec in expected_codes.items():
        assert len(by_code[code]) == 1, (code, by_code[code])
        finding = by_code[code][0]
        assert finding['severity'] == code_spec['severity'], finding
        assert finding['element_ids'] == code_spec['element_ids'], (
            code, finding['element_ids'], code_spec['element_ids'])
        assert code_spec['measured_min'] <= finding['measured_value'] <= code_spec['measured_max'], (
            code, finding['measured_value'], code_spec)
        assert finding['threshold_or_expected'] == code_spec['threshold'], (
            code, finding['threshold_or_expected'], code_spec)
        assert isinstance(finding['message'], str) and finding['message'], finding
        if 'location' in code_spec:
            tolerance = code_spec.get('location_tolerance', 0.05)
            for got, want in zip(finding['location_m'], code_spec['location']):
                assert abs(got - want) <= tolerance, (code, finding['location_m'], code_spec)
    if not expected_codes:
        assert findings == [], findings
        assert result['summary']['by_code'] == {}, result['summary']
    else:
        assert result['summary']['by_code'] == {
            code: len(items) for code, items in by_code.items()}, result['summary']


target = cli_call('get_target', {})['target']
context = cli_call('get_context', target)
revision = context['revision']
assert context['dirty'] is False, context
assert context['undo_available'] is False, context
expected['revision'] = revision

commands = cli_call('search_commands', {
    'target': target, 'query': 'audit_model_geometry', 'limit': 10})
listed = next(item for item in commands['commands']
              if item['name'] == 'audit_model_geometry')
assert listed['native_type'] is False, listed

aggregate = cli_call('get_native_schema', {})
assert 'audit_model_geometry' in aggregate['commands'], 'command_names must list audit_model_geometry'
assert 'audit_model_geometry' not in json.dumps(aggregate['schema']), (
    'audit request schema must never enter the aggregate native schema')
assert 'audit_model_geometry' not in json.dumps(aggregate.get('discovered_schema', {}))

describe = cli_call('describe_command', {**target, 'command': 'audit_model_geometry'})
assert describe['name'] == 'audit_model_geometry', describe
assert describe['read_only'] is True, describe
assert describe['requires_write_authorization'] is False, describe
assert describe['requires_receipt'] is False, describe
schema = describe['input_schema']
assert set(schema.get('required', [])) == {'target', 'expected_revision'}, schema
assert set(schema['properties']) == {'target', 'expected_revision', 'story', 'max_findings',
                                      'highlight_findings', 'profile'}, schema
assert schema.get('additionalProperties') is False, schema
assert schema['properties']['max_findings']['minimum'] == 1, schema
assert schema['properties']['max_findings']['maximum'] == 200, schema
assert schema['properties']['highlight_findings']['type'] == 'boolean', schema
for code in ['OVERLAPPING_ELEMENTS', 'CIRCULATION_WALL_CLASH', 'COLUMN_BLOCKS_OPENING',
             'BELOW_STORY_BASE', 'FLOATING_ELEMENT', 'FRAGMENT_WALL']:
    assert code in describe['checks'], describe['checks']
    assert code in describe['semantics'], describe['semantics']

base_params = {'target': target, 'expected_revision': revision, 'profile': 'core'}
cli_result = audit(base_params)
check_result(cli_result, expected, 'cli')
(root / f'audit-{prefix}-cli.json').write_text(
    json.dumps(cli_result, ensure_ascii=False, indent=2))

# The `audit` CLI alias resolves to the same read-only command and payload.
alias_result = audit(base_params, alias='audit')
assert alias_result == cli_result, 'audit alias must match call audit_model_geometry'

# Optional story filter and max_findings truncation keep summary totals.
if expected.get('story1_codes') is not None:
    story_result = audit({**base_params, 'story': 1})
    assert {f['code'] for f in story_result['findings']} == set(expected['story1_codes']), story_result
    assert all(f['story'] == 1 or f['code'] in expected['story1_codes']
               for f in story_result['findings']), story_result
    assert story_result['revision'] == revision
if expected['error_count'] + expected['warning_count'] > 2:
    truncated = audit({**base_params, 'max_findings': 2})
    assert truncated['truncated'] is True, truncated
    assert len(truncated['findings']) == 2, truncated
    assert truncated['summary']['error_count'] == expected['error_count'], truncated['summary']
    assert truncated['summary']['warning_count'] == expected['warning_count'], truncated['summary']

# Invalid optional arguments are rejected without touching the model.
bad_max = audit({**base_params, 'max_findings': 0}, ok=False)
assert bad_max['error']['code'] == 'INVALID_AUDIT_REQUEST', bad_max
bad_story = audit({**base_params, 'story': 99}, ok=False)
assert bad_story['error']['code'] == 'INVALID_AUDIT_REQUEST', bad_story
stale = audit({**base_params, 'expected_revision': revision + 1}, ok=False)
assert stale['error']['code'] == 'REVISION_CONFLICT', stale

# MCP stdio subprocess: discovery, readOnlyHint, schema equality and a real call.
mcp_process = subprocess.Popen(
    [sys.executable, mcp_script, '--socket', endpoint],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    text=True, bufsize=1)


def mcp_send(message, expect=True):
    mcp_process.stdin.write(json.dumps(message) + '\n')
    mcp_process.stdin.flush()
    if not expect:
        return None
    line = mcp_process.stdout.readline()
    if not line:
        raise AssertionError(('MCP closed', mcp_process.stderr.read()))
    value = json.loads(line)
    log.append({'mcp': message, 'response': value})
    (root / f'audit-{prefix}-scenario-log.json').write_text(
        json.dumps(log, ensure_ascii=False, indent=2))
    return value


mcp_send({'jsonrpc': '2.0', 'id': 1, 'method': 'initialize', 'params': {}})
mcp_send({'jsonrpc': '2.0', 'method': 'notifications/initialized'}, expect=False)
listed_mcp = mcp_send({'jsonrpc': '2.0', 'id': 2, 'method': 'tools/list', 'params': {}})
tool = next(t for t in listed_mcp['result']['tools'] if t['name'] == 'audit_model_geometry')
assert tool['annotations']['readOnlyHint'] is True, tool['annotations']
assert tool['annotations']['destructiveHint'] is False, tool['annotations']
assert tool['inputSchema'] == schema, 'MCP must reuse the independent discovery schema'

called = mcp_send({'jsonrpc': '2.0', 'id': 3, 'method': 'tools/call', 'params': {
    'name': 'audit_model_geometry', 'arguments': base_params}})
assert called['result'].get('isError') is False, called
mcp_result = called['result']['structuredContent']
check_result(mcp_result, expected, 'mcp')
assert mcp_result == cli_result, 'CLI and MCP audit results must be identical'
(root / f'audit-{prefix}-mcp.json').write_text(
    json.dumps(mcp_result, ensure_ascii=False, indent=2))

mcp_stale = mcp_send({'jsonrpc': '2.0', 'id': 4, 'method': 'tools/call', 'params': {
    'name': 'audit_model_geometry',
    'arguments': {'target': target, 'expected_revision': revision + 1}}})
assert mcp_stale['result'].get('isError') is True, mcp_stale
assert mcp_stale['result']['structuredContent']['error']['code'] == 'REVISION_CONFLICT', mcp_stale

after = cli_call('get_context', target)
assert after['revision'] == revision, after
assert after['dirty'] is False, after
assert after['undo_available'] is False, after

mcp_process.stdin.close()
mcp_process.wait(timeout=10)
assert mcp_process.returncode == 0, mcp_process.stderr.read()
print(json.dumps({
    'status': 'pass', 'mode': mode, 'revision': revision,
    'status_value': cli_result['status'],
    'error_count': cli_result['summary']['error_count'],
    'warning_count': cli_result['summary']['warning_count'],
    'by_code': cli_result['summary']['by_code'],
    'audited_elements': cli_result['audited_elements'],
    'finding_ids': {f['code']: f['element_ids'] for f in cli_result['findings']},
    'measured': {f['code']: f['measured_value'] for f in cli_result['findings']},
}, ensure_ascii=False))
