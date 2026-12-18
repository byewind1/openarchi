"""Trusted local script runner. Process separation is not an OS sandbox."""
import json
from pathlib import Path
import runpy
import sys
from . import BuildContext, Proposal


def main():
    root = Path(sys.argv[1])
    ctx = BuildContext(json.loads((root/'input.json').read_text()), json.loads((root/'parameters.json').read_text()))
    proposal = Proposal(ctx)
    namespace = runpy.run_path(str(root/'source.py'), run_name='openarchi_user_script')
    entry = namespace.get('build')
    if not callable(entry):
        raise ValueError('Script must define build(ctx, proposal)')
    entry(ctx, proposal)
    value = {'change':proposal.artifact(),'assumptions':proposal.assumptions,
             'source_version':proposal.source_version,
             'base_run_id':proposal.base_run_id,
             'update_policy':proposal.update_policy}
    data = json.dumps(value, ensure_ascii=False, allow_nan=False).encode()
    if len(data) > 262144:
        raise ValueError('Proposal exceeds the bounded host frame budget')
    with (root/'build.json').open('xb') as output:
        output.write(data)


if __name__ == '__main__':
    main()
