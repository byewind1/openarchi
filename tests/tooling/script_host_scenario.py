"""End-to-end external script/CLI process against a real native host."""
import json
from pathlib import Path
import subprocess
import sys

cli, endpoint, root = sys.argv[1:]
root = Path(root)
repo = Path(cli).resolve().parents[1]
log = []
def run(action, *flags, ok=True):
    child=subprocess.run([sys.executable,cli,'--socket',endpoint,'script',action,*map(str,flags)],
                         text=True,capture_output=True,timeout=25)
    value=json.loads(child.stdout)
    log.append({'action':action,'result':value,'exit':child.returncode})
    (root/'script-scenario.json').write_text(json.dumps(log,ensure_ascii=False,indent=2))
    assert (child.returncode==0)==ok, (value,child.stderr)
    return value.get('result',value)

assert run('capabilities')['script_version']==1
snapshot=root/'input.json'
run('snapshot','--output',snapshot)
parameters=root/'parameters.json'
parameters.write_text(json.dumps({'origin_m':[0,0],'count':3,'spacing_m':30,'height_m':18}))
proposal=root/'build-run'
built=run('build','--source',repo/'examples/scripts/three_masses.py','--input',snapshot,'--parameters',parameters,'--run-dir',proposal)
assert built['count']==3 and not built['model_changed']
prepared=run('prepare','--run-dir',proposal)
assert len(prepared['changed_ids'])==3
inspected=run('inspect','--run-dir',proposal)
assert inspected['preview_current'] and inspected['provenance'] is None
committed=run('commit','--run-dir',proposal)
assert committed['status']=='committed'
inspected=run('result','--run-dir',proposal)
assert len(inspected['provenance']['outputs'])==3
assert all(o['status']=='unchanged' for o in inspected['provenance']['outputs'])
# Old snapshot cannot be re-prepared as a fresh script after a committed revision.
stale=root/'stale'
run('build','--source',repo/'examples/scripts/three_masses.py','--input',snapshot,'--parameters',parameters,'--run-dir',stale)
run('prepare','--run-dir',stale,ok=False)
assert run('undo','--run-dir',proposal)['status']=='undone'
assert run('result','--run-dir',proposal)['provenance'] is None
# Cancelled prepared result cannot be committed.
snapshot2=root/'input2.json';run('snapshot','--output',snapshot2)
cancelled=root/'cancelled'
run('build','--source',repo/'examples/scripts/three_masses.py','--input',snapshot2,'--run-dir',cancelled)
run('prepare','--run-dir',cancelled)
run('cancel','--run-dir',cancelled)
run('commit','--run-dir',cancelled,ok=False)
print(json.dumps({'status':'pass','run_id':built['run_id'],'steps':len(log),'count':3}))
