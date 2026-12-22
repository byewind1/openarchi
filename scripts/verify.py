#!/usr/bin/env python3
"""Independent public-source checks; generated evidence stays under target/."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

root=Path(__file__).resolve().parents[1]
cargo=['cargo'] if os.name=='nt' else [str(root/'scripts/cargo.sh')]
steps=[cargo+['fmt','--all','--','--check'],cargo+['check','--locked','--all-targets'],
       [sys.executable,'scripts/check-localization.py'],cargo+['test','--locked','--all-targets','--no-fail-fast']]
formatter=subprocess.check_output(['rustup','which','--toolchain','stable','rustfmt'],text=True).strip()
included=set()
for source in (root/'src').rglob('*.rs'):
    for name in re.findall(r'include!\s*\(\s*"([^"\n]+\.rs)"\s*\)',source.read_text(encoding='utf-8')):
        included.add((source.parent/name).resolve())
steps[1:1]=[[formatter,'--edition','2024','--check',str(source)] for source in sorted(included)]
for command in steps:subprocess.run(command,cwd=root,check=True)
# The tooling suite drives the real headless kernel binary; build it explicitly
# (`cargo test` only compiles test harnesses) and hand the exact path to the
# tests through OPENARCHI_CLI_BIN (Windows `.exe` / custom CARGO_TARGET_DIR aware).
subprocess.run(cargo+['build','--locked','-p','openarchi-cli'],cwd=root,check=True)
names=['openarchi-cli.exe','openarchi-cli'] if os.name=='nt' else ['openarchi-cli']
target_dirs=[]
if os.environ.get('CARGO_TARGET_DIR'):
    target_dirs.append(Path(os.environ['CARGO_TARGET_DIR']))
target_dirs.append(root/'target')
cli=None
for directory in target_dirs:
    for profile in ('debug','release'):
        for name in names:
            candidate=directory/profile/name
            if candidate.is_file():
                cli=candidate
                break
        if cli:break
    if cli:break
if cli is None:
    raise SystemExit('openarchi-cli build produced no runnable binary under %s' % ', '.join(str(d) for d in target_dirs))
environment=dict(os.environ)
environment['OPENARCHI_CLI_BIN']=str(cli)
environment['PYTHONUNBUFFERED']='1'
subprocess.run([sys.executable,'-X','faulthandler','-m','unittest','discover','-s','tests/tooling','-v'],cwd=root,check=True,env=environment)
print('Public-source verification passed')
