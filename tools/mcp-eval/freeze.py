"""Finite evaluation binding; no model calls or implicit application launches."""
import argparse,hashlib,json,shutil,subprocess
from pathlib import Path
REPO=Path(__file__).resolve().parents[2]
def sha(path):return hashlib.file_digest(path.open('rb'),'sha256').hexdigest()
def sources():
 files=[REPO/'Cargo.toml',REPO/'Cargo.lock',REPO/'AGENTS.md',REPO/'scripts/openarchi-mcp.py',REPO/'scripts/ac29-workflow.py',REPO/'scripts/package-macos.sh',REPO/'scripts/package-mcp-adapter.py']
 for folder in ['src','locales','vendor','examples','tools/mcp-adapter','tools/mcp-eval']:
  files += [p for p in (REPO/folder).rglob('*') if p.is_file() and not any(s in {'.venv','target','__pycache__'} for s in p.parts) and p.suffix not in {'.pyc','.log'} and p.name not in {'tasks-draft.json','tasks-frozen.json','freeze.json'}]
 files.append(REPO/'docs/development/mcp-native-modeling/runs/20261107-m3-sdk-ai/projects/baseline.json')
 return {str(p.relative_to(REPO)):sha(p) for p in sorted(set(files))}
def verify(manifest_path):
 manifest_path=Path(manifest_path);manifest=json.loads(manifest_path.read_text());receipt=json.loads((manifest_path.parent/manifest['freeze_receipt']).read_text())
 assert sha(manifest_path)==receipt['manifest_sha256'],'manifest changed'
 actual=sources();assert actual==receipt['source_files'],'frozen source set/content changed'
 for file,digest in receipt['binaries'].items():assert sha(REPO/file)==digest,('frozen binary changed',file)
 assert sha(Path(shutil.which('codex')).resolve())==receipt['client_sha256'],'client binary changed'
 return receipt
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('--catalog-full',type=Path,required=True);p.add_argument('--catalog-progressive',type=Path,required=True);p.add_argument('--chosen-mode',choices=['full','progressive'],required=True);p.add_argument('--comparison-receipt',type=Path,required=True);a=p.parse_args()
 folder=Path(__file__).parent;manifest_path=folder/'tasks-frozen.json';receipt_path=folder/'freeze.json'
 assert not manifest_path.exists() and not receipt_path.exists(),'preserve previous frozen evaluation'
 manifest=json.loads((folder/'tasks-draft.json').read_text());assert len(manifest['tasks'])==20 and manifest['repetitions']==3
 manifest.update(state='frozen',freeze_receipt='freeze.json',chosen_mode=a.chosen_mode)
 manifest_path.write_text(json.dumps(manifest,ensure_ascii=False,indent=2)+'\n')
 receipt={'manifest_sha256':sha(manifest_path),'source_files':sources(),'binaries':{p:sha(REPO/p) for p in ['target/debug/examples/automation_native_eval','target/debug/examples/automation_protocol_host']},'catalogs':{mode:json.loads(file.read_text()) for mode,file in [('full',a.catalog_full),('progressive',a.catalog_progressive)]},'comparison_receipt':str(a.comparison_receipt.resolve()),'comparison_receipt_sha256':sha(a.comparison_receipt),'client_version':subprocess.check_output(['codex','--version'],text=True).strip(),'client_sha256':sha(Path(shutil.which('codex')).resolve()),'actual_currency_cost_status':'CLI does not report per-run billing; record tokens and unknown currency, never0'}
 receipt_path.write_text(json.dumps(receipt,ensure_ascii=False,indent=2)+'\n');verify(manifest_path);print('Frozen20 tasks x3; sources, binaries, catalogs and client bound')
