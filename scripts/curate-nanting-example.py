#!/usr/bin/env python3
"""Explicit offline curation; builds consume the resulting public JSON only."""
import argparse
import copy
import json
from pathlib import Path

MAX_BYTES = 1024 * 1024 * 1024


def load(path):
    with path.open('rb') as stream:
        data = stream.read(MAX_BYTES + 1)
    if len(data) > MAX_BYTES:
        raise ValueError('Project exceeds the native 1 GiB limit')
    return json.loads(data)


def curate(source, public_seed):
    # Copy known public settings, never a private document minus a denylist.
    allowed_seed = {
        'design_options', 'drawings', 'edit_state', 'elements', 'grid_settings',
        'guide_settings', 'guides', 'layers', 'name', 'next_id', 'plan_options',
        'schema_version', 'stories', 'transfer_settings',
    }
    if set(public_seed) != allowed_seed:
        raise ValueError('Use the reviewed public seed, without extra metadata')
    if public_seed['drawings'].get('pages') or public_seed['drawings'].get('diagrams'):
        raise ValueError('Public seed must not depend on source assets or figures')
    if source.get('site'):
        raise ValueError('Site evidence requires a separate public review')
    book = source.get('rules', {})
    checks = book.get('checks', [])
    if not checks:
        raise ValueError('This format19 curation requires reviewed assumed checks')
    for check in checks:
        if check['definition']['basis']['type'] != 'design_assumption':
            raise ValueError('Only explicitly assumed checks are reviewed here')
        report = check.get('report')
        if report and report['input_definition']['basis']['type'] != 'design_assumption':
            raise ValueError('Historical citations must not enter the example')
    result = copy.deepcopy(public_seed)
    for key in ['elements', 'next_id', 'design_options', 'plan_options']:
        result[key] = copy.deepcopy(source[key])
    result['rules'] = {'context': {'jurisdiction': '', 'uses': '', 'assessment_date': '', 'stage': ''},
                       'sources': [], 'requirements': [], 'checks': copy.deepcopy(checks)}
    result['schema_version'] = 19
    # No document/save/operation identity, image, task history or provider transcript
    # is imported. Full geometry/check validity is still checked by JsonAdapter.
    serialized = json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + '\n'
    for marker in ['/' + 'Users' + '/', '/home/', 'file://', 'Bearer ', 'OPENAI_API_KEY', 'ANTHROPIC_API_KEY']:
        if marker in serialized:
            raise ValueError('Possible private path or credential requires review')
    if len(serialized.encode()) > MAX_BYTES:
        raise ValueError('Curated project exceeds the native 1 GiB limit')
    return serialized


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--source', type=Path, required=True)
    parser.add_argument('--seed', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    data = curate(load(args.source), load(args.seed))
    # Never replace an unknown previous output or alter either input.
    with args.output.open('x') as stream:
        stream.write(data)


if __name__ == '__main__':
    main()
