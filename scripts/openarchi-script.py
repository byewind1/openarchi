"""Script workflow shared by the thin CLI, the MCP bridge and headless runs.

Headless mode drives `openarchi-cli serve-stdio` over pipes: no desktop window,
no Unix socket and no PYTHONPATH setup. The SDK proposal is still built by a
separate trusted Python process; the host commits one bounded prepare.
"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time

SDK_VERSION = '0.5.0'
# Unit-variant methods take no params at all; `{}` would be rejected by the host.
NO_PARAM_METHODS = frozenset({'get_target', 'list_instances', 'get_native_schema'})
MAX_SCRIPT_SOURCE_BYTES = 16384


def digest(data):
    return hashlib.sha256(data).hexdigest()


def repo_root():
    """Repository root that owns this script, independent of the caller's cwd."""
    return Path(__file__).resolve().parents[1]


def sdk_directory():
    """Bundled tools/python-sdk; callers never set PYTHONPATH by hand."""
    override = os.environ.get('OPENARCHI_SDK_PATH')
    path = Path(override) if override else repo_root() / 'tools' / 'python-sdk'
    if not (path / 'openarchi' / '__init__.py').exists():
        raise RuntimeError(
            'OpenArchi Python SDK not found at %s; set OPENARCHI_SDK_PATH' % path)
    return path


def _runnable(path):
    return path.is_file() and os.access(str(path), os.X_OK)


def resolve_cli_binary(explicit=None):
    """Find openarchi-cli: flag > OPENARCHI_CLI_BIN > cargo targets > PATH."""
    names = ['openarchi-cli.exe', 'openarchi-cli'] if os.name == 'nt' else ['openarchi-cli']
    if explicit:
        candidate = Path(explicit).expanduser()
        for name in names:
            if (candidate / name).is_file():
                candidate = candidate / name
                break
        if not candidate.is_file():
            raise RuntimeError(
                'openarchi-cli not found at %s. Build it with '
                './scripts/cargo.sh build --locked -p openarchi-cli or pass --cli.' % candidate)
        return candidate
    environment = os.environ.get('OPENARCHI_CLI_BIN')
    if environment:
        return resolve_cli_binary(environment)
    directories = []
    target_dir = os.environ.get('CARGO_TARGET_DIR')
    if target_dir:
        directories += [Path(target_dir) / 'release', Path(target_dir) / 'debug']
    root = repo_root()
    directories += [root / 'target' / 'release', root / 'target' / 'debug']
    for directory in directories:
        for name in names:
            candidate = directory / name
            if _runnable(candidate):
                return candidate
    found = shutil.which('openarchi-cli')
    if found:
        return Path(found)
    raise RuntimeError(
        'openarchi-cli was not found. Build it with '
        './scripts/cargo.sh build --locked -p openarchi-cli, then rerun; or pass '
        '--cli <path> / set OPENARCHI_CLI_BIN. Checked: %s and PATH.'
        % ', '.join(str(directory) for directory in directories))


class HeadlessClient:
    """One persistent `serve-stdio` session over pipes. No socket, no window."""

    def __init__(self, cli=None, project=None, config_dir=None, new=False, timeout=600):
        self.project = Path(project).expanduser().resolve() if project else Path(
            tempfile.mkdtemp(prefix='openarchi-headless-'))
        self.project.mkdir(parents=True, exist_ok=True)
        self.timeout = timeout
        self.binary = resolve_cli_binary(cli)
        command = [str(self.binary), 'serve-stdio', '--project', str(self.project)]
        if config_dir:
            command += ['--config-dir', str(Path(config_dir).expanduser().resolve())]
        if new or not (self.project / 'model.openarchi.json').exists():
            command.append('--new')
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            encoding='utf-8', bufsize=1)

    def call(self, method, params=None):
        if self.process.poll() is not None:
            return {'error': {'code': 'HOST_UNAVAILABLE',
                              'message': 'headless host exited before the request'}}
        frame = {'method': method}
        if params is not None and method not in NO_PARAM_METHODS:
            frame['params'] = params
        try:
            self.process.stdin.write(json.dumps(frame, ensure_ascii=False) + '\n')
            self.process.stdin.flush()
            line = self.process.stdout.readline()
        except (BrokenPipeError, OSError, ValueError):
            return {'error': {'code': 'HOST_UNAVAILABLE',
                              'message': 'headless host pipe closed'}}
        if not line:
            return {'error': {'code': 'HOST_UNAVAILABLE',
                              'message': 'headless host closed stdout'}}
        try:
            return json.loads(line)
        except ValueError:
            return {'error': {'code': 'INVALID_HOST_RESPONSE'}}

    def close(self):
        """Never leak the child: EOF first, then terminate, then kill."""
        process = getattr(self, 'process', None)
        if process is None:
            return
        try:
            if process.stdin and not process.stdin.closed:
                process.stdin.close()
        except OSError:
            pass
        try:
            process.wait(timeout=10)
            return
        except subprocess.TimeoutExpired:
            process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
        finally:
            if process.stdout and not process.stdout.closed:
                process.stdout.close()
        self.process = None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def __del__(self):
        try:
            self.close()
        except Exception:
            pass


class HostCallError(RuntimeError):
    def __init__(self, method, error):
        self.method = method
        self.error = error
        super().__init__('%s failed: %s' % (method, json.dumps(error, ensure_ascii=False)))


def _result(response, method):
    if not isinstance(response, dict):
        raise RuntimeError('%s returned a non-JSON response' % method)
    if 'error' in response:
        error = response['error']
        raise HostCallError(method, error)
    return response.get('result', {})


def build_proposal(source_bytes, snapshot_bytes, parameters, timeout=120):
    """Run the trusted SDK builder in its own process over a private run dir."""
    root = Path(tempfile.mkdtemp(prefix='openarchi-script-run-'))
    (root / 'source.py').write_bytes(source_bytes)
    (root / 'input.json').write_bytes(snapshot_bytes)
    (root / 'parameters.json').write_text(json.dumps(parameters), encoding='utf-8')
    environment = {
        'PATH': os.environ.get('PATH', '/usr/bin:/bin'),
        'PYTHONPATH': str(sdk_directory()),
        'PYTHONIOENCODING': 'utf-8',
        'PYTHONDONTWRITEBYTECODE': '1',
    }
    child = subprocess.run(
        [sys.executable, '-m', 'openarchi.runner', str(root)],
        cwd=str(root), env=environment, capture_output=True, timeout=timeout)
    if child.returncode:
        message = child.stderr.decode('utf-8', 'replace')[-4000:]
        raise RuntimeError('script build failed: %s' % (message or 'unknown error'))
    data = (root / 'build.json').read_bytes()
    if len(data) > 262144:
        raise RuntimeError('proposal exceeds the bounded host frame budget')
    return json.loads(data)


def run_semantic_script(call, source_bytes, parameters=None, timeout=120,
                        persist_model=False, model_filename='model.openarchi.json'):
    """Snapshot -> trusted build -> prepare_script -> inspect -> commit.

    Works on any transport exposing `call(method, params)`, so the desktop
    socket session and the headless stdio session share this one pipeline.
    """
    if isinstance(source_bytes, str):
        source_bytes = source_bytes.encode('utf-8')
    if not source_bytes:
        raise ValueError('script source is empty')
    if len(source_bytes) > MAX_SCRIPT_SOURCE_BYTES:
        raise ValueError('script source exceeds %d bytes' % MAX_SCRIPT_SOURCE_BYTES)
    parameters = parameters or {}
    if not isinstance(parameters, dict):
        raise ValueError('parameters must be a JSON object')
    target = _result(call('get_target', {}), 'get_target')['target']
    context = _result(call('get_context', target), 'get_context')
    objects = []
    selection = context.get('selection') or []
    if selection:
        page = _result(call('query_model', {
            'target': target, 'expected_revision': context['revision'], 'ids': selection,
            'fields': ['id', 'kind', 'shape', 'spatial_edit'], 'limit': 100}), 'query_model')
        objects = page.get('elements', [])
    snapshot = json.dumps({'version': 1, 'context': context, 'objects': objects},
                          ensure_ascii=False)
    snapshot_bytes = snapshot.encode('utf-8')
    built = build_proposal(source_bytes, snapshot_bytes, parameters, timeout=timeout)
    run_id = os.urandom(32).hex()
    source_record = {
        'version': int(built.get('source_version') or 1),
        'run_id': run_id,
        'source': source_bytes.decode('utf-8'),
        'source_sha256': digest(source_bytes),
        'parameters': parameters,
        'input_sha256': digest(snapshot_bytes),
        'assumptions': built.get('assumptions') or [],
    }
    request = {
        'target': target,
        'expected_revision': context['revision'],
        'expected_context_revision': context['context_revision'],
        'source': source_record,
        'change': built['change'],
    }
    wire = json.dumps({'method': 'prepare_script', 'params': request}, ensure_ascii=False)
    if len(wire.encode('utf-8')) > 262144:
        raise ValueError('script source and proposal exceed the host frame budget')
    _result(call('prepare_script', request), 'prepare_script')
    inspected = _result(call('inspect_script', {'target': target, 'run_id': run_id}),
                        'inspect_script')
    preview_id = inspected.get('preview_id')
    if not preview_id:
        raise RuntimeError('script preview is unavailable after preparation')
    committed = _result(call('commit_change', {
        'target': target, 'preview_id': preview_id, 'request_id': 'script-' + run_id}),
        'commit_change')
    context = _result(call('get_context', target), 'get_context')
    saved = False
    if persist_model:
        save = call('save_project', {'target': target,
                                     'expected_revision': context['revision'],
                                     'filename': model_filename})
        saved = isinstance(save, dict) and 'result' in save
    return {
        'run_id': run_id,
        'state': 'committed',
        'source_version': source_record['version'],
        'creates': len(built['change'].get('creates') or []),
        'edits': len(built['change'].get('edits') or []),
        'preview_id': preview_id,
        'commit_request_id': 'script-' + run_id,
        'revision': context['revision'],
        'document_session_id': context['target']['document_session_id'],
        'saved': saved,
        'commit': committed,
    }


def load(path, maximum):
    data = Path(path).read_bytes()
    if len(data) > maximum:
        raise ValueError('Input exceeds bounded script limit')
    return data


def headless_snapshot(call, selection):
    target = _result(call('get_target', {}), 'get_target')['target']
    context = _result(call('get_context', target), 'get_context')
    objects = []
    ids = selection or context.get('selection') or []
    if ids:
        page = _result(call('query_model', {
            'target': target, 'expected_revision': context['revision'], 'ids': ids,
            'fields': ['id', 'kind', 'shape', 'spatial_edit', 'quantities'], 'limit': 100}),
            'query_model')
        objects = page.get('elements', [])
        if page.get('next_cursor') is not None:
            raise ValueError('Snapshot selection exceeds the v1 bound; select at most 100 objects')
    return target, {'version': 1, 'context': context, 'objects': objects}


def headless_workflow(args, call, persist):
    """One-shot headless actions. No desktop socket and no run directory required."""
    action = args.method
    if action == 'capabilities':
        return {'result': {'script_version': 1, 'sdk_version': SDK_VERSION,
                           'source_version': 2, 'max_outputs': 256,
                           'runner': 'trusted local Python; not an OS sandbox',
                           'build_writes_project': False,
                           'transport': 'headless-stdio', 'auto_rerun': False}}
    if action == 'snapshot':
        if not args.output:
            raise ValueError('snapshot requires --output FILE')
        _, value = headless_snapshot(call, None)
        persist(args.output, value)
        return {'result': {'input': str(Path(args.output).absolute()),
                           'input_sha256': digest(Path(args.output).read_bytes()),
                           'object_count': len(value['objects'])}}
    if action == 'build':
        if not args.source:
            raise ValueError('build requires --source FILE')
        source = load(args.source, MAX_SCRIPT_SOURCE_BYTES)
        parameters = json.loads(load(args.parameters, 8192)) if args.parameters else {}
        if not isinstance(parameters, dict):
            raise ValueError('Parameters must be an object')
        result = run_semantic_script(call, source, parameters, timeout=args.timeout,
                                     persist_model=True)
        if args.run_dir:
            root = Path(args.run_dir).absolute()
            root.mkdir(mode=0o700, parents=False, exist_ok=True)
            persist(root / 'run.json', {'version': 1, 'run_id': result['run_id'],
                                        'state': 'committed', 'transport': 'headless',
                                        'source_sha256': digest(source),
                                        'revision': result['revision']})
        return {'result': result}
    return {'error': {'code': 'SCRIPT_HEADLESS_UNSUPPORTED', 'state': 'unsupported',
                      'model_changed': False,
                      'message': 'In headless mode build commits one bounded prepare atomically. '
                                 'Use audit_model_geometry or get_operation on the returned '
                                 'commit_request_id to inspect it; use a desktop --socket '
                                 'session for the staged inspect/undo workflow.'}}


def workflow(args, call, persist):
    # Directory receipts and process-group cancellation are currently Unix-only.
    # Reject before creating a run directory or executing user code on Windows.
    if os.name == 'nt':
        return {'error': {'code': 'SCRIPT_PLATFORM_UNAVAILABLE',
                          'state': 'platform_unavailable', 'model_changed': False,
                          'message': 'The local script workflow currently requires Unix.'}}
    if getattr(args, 'headless', False):
        return headless_workflow(args, call, persist)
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
        return {'result':{'script_version':result['result'].get('script_version'),'sdk_version':SDK_VERSION,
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
