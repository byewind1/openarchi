#!/usr/bin/env python3
"""Local, read-only source inventory. No recognition or model writes."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import tempfile


CONTENT = ('scan', 'vector', 'mixed', 'photo', 'unknown')
KINDS = ('plan', 'elevation', 'section', 'detail', 'unknown')
SPLITS = ('train', 'tune', 'acceptance')


def fingerprint(path):
    digest = hashlib.sha256()
    size = 0
    with path.open('rb') as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            digest.update(block)
            size += len(block)
    return {'sha256': digest.hexdigest(), 'bytes': size}


def nonempty(value):
    return isinstance(value, str) and bool(value.strip())


def positive(value):
    return type(value) in (int, float) and math.isfinite(value) and value > 0


def relative(path, manifest):
    return os.path.relpath(path.resolve(), manifest.parent.resolve())


def referenced(manifest, value):
    if not nonempty(value) or Path(value).is_absolute():
        raise ValueError('Asset paths must be nonempty and relative to the manifest')
    return (manifest.parent / value).resolve()


def inspect(data, manifest):
    if (not isinstance(data, dict) or type(data.get('schema_version')) is not int
            or data['schema_version'] != 1 or not isinstance(data.get('samples'), list)):
        raise ValueError('Expected sample inventory schema_version 1')
    ids, hashes, groups = set(), set(), {}
    pending = []
    for sample in data['samples']:
        if not isinstance(sample, dict):
            raise ValueError('Sample must be an object')
        for key in ('id', 'project', 'authorization', 'path'):
            if not nonempty(sample.get(key)):
                raise ValueError(f'Missing sample field: {key}')
        sid = sample['id']
        if sid in ids:
            raise ValueError(f'Duplicate sample ID: {sid}')
        ids.add(sid)
        if (sample.get('content') not in CONTENT or sample.get('kind') not in KINDS
                or sample.get('split') not in SPLITS):
            raise ValueError(f'{sid}: invalid content/kind/split')
        project = sample['project']
        if project in groups and groups[project] != sample['split']:
            raise ValueError(f'{project}: project spans dataset splits')
        groups[project] = sample['split']
        source = referenced(manifest, sample['path'])
        if source == manifest.resolve():
            raise ValueError('Manifest cannot be a source asset')
        actual = fingerprint(source)
        if (type(sample.get('bytes')) is not int or sample['bytes'] != actual['bytes']
                or sample.get('sha256') != actual['sha256']):
            raise ValueError(f'{sid}: source fingerprint mismatch')
        if actual['sha256'] in hashes:
            raise ValueError(f'{sid}: duplicate source content')
        hashes.add(actual['sha256'])
        missing = []
        if sample['content'] == 'unknown' or sample['kind'] == 'unknown':
            missing.append('content/kind classification')
        reference = sample.get('reference')
        if reference is None:
            missing.append('manual reference')
        else:
            if not isinstance(reference, dict):
                raise ValueError(f'{sid}: reference must be an object or null')
            path = referenced(manifest, reference.get('path'))
            if path == manifest.resolve():
                raise ValueError('Manifest cannot be a manual reference')
            if fingerprint(path)['sha256'] != reference.get('sha256'):
                raise ValueError(f'{sid}: manual reference fingerprint mismatch')
        for field in ('endpoint_tolerance_mm', 'manual_minutes'):
            value = sample.get(field)
            if value is None:
                missing.append(field)
            elif not positive(value):
                raise ValueError(f'{sid}: {field} must be finite and positive')
        if missing:
            pending.append({'id': sid, 'missing': missing})
    if not data['samples']:
        pending.append({'id': None, 'missing': ['authorized samples']})
    return {'status': 'pending' if pending else 'ready', 'samples': len(ids),
            'projects': len(groups), 'pending': pending,
            'limits': 'Readiness of inventory only; recognition quality and reference content not evaluated.'}


def read(manifest):
    return json.loads(manifest.read_text(encoding='utf-8'))


def write_atomic(manifest, data):
    name = None
    try:
        with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=manifest.parent,
                                         prefix='.samples-', suffix='.tmp', delete=False) as stream:
            name = stream.name
            json.dump(data, stream, ensure_ascii=False, indent=2, allow_nan=False)
            stream.write('\n')
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(name, manifest)
    finally:
        if name and os.path.exists(name):
            os.unlink(name)


def add(manifest, args):
    data = read(manifest)
    inspect(data, manifest)
    source = Path(args.source).resolve()
    if source == manifest.resolve():
        raise ValueError('Manifest cannot be a source asset')
    data['samples'].append({
        'id': args.id, 'project': args.project, 'split': args.split,
        'authorization': args.authorization, 'path': relative(source, manifest),
        **fingerprint(source), 'content': args.content, 'kind': args.kind,
        'reference': None, 'endpoint_tolerance_mm': None, 'manual_minutes': None,
    })
    result = inspect(data, manifest)
    write_atomic(manifest, data)
    return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    init = sub.add_parser('init', help='Create an empty inventory without overwriting')
    init.add_argument('manifest', type=Path)
    register = sub.add_parser('add', help='Register a source; classification is supplied by a person')
    register.add_argument('manifest', type=Path)
    register.add_argument('source')
    for field in ('id', 'project', 'authorization'):
        register.add_argument('--' + field, required=True)
    register.add_argument('--split', choices=SPLITS, required=True)
    register.add_argument('--content', choices=CONTENT, default='unknown')
    register.add_argument('--kind', choices=KINDS, default='unknown')
    check = sub.add_parser('check', help='Check source integrity and inventory readiness')
    check.add_argument('manifest', type=Path)
    args = parser.parse_args(argv)
    try:
        # Do not follow an output symlink when updating a manifest.
        if args.manifest.is_symlink():
            raise ValueError('Manifest symlinks are not supported')
        if args.command == 'init':
            with args.manifest.open('x', encoding='utf-8') as stream:
                json.dump({'schema_version': 1, 'samples': []}, stream, indent=2)
                stream.write('\n')
            result = {'status': 'created'}
        elif args.command == 'add':
            result = add(args.manifest, args)
        else:
            result = inspect(read(args.manifest), args.manifest)
        print(json.dumps(result, ensure_ascii=False, allow_nan=False))
        return 2 if args.command == 'check' and result['status'] == 'pending' else 0
    except (OSError, ValueError, TypeError, OverflowError) as error:
        print(json.dumps({'status': 'error', 'error': str(error)}, ensure_ascii=False))
        return 1


if __name__ == '__main__':
    raise SystemExit(main())
