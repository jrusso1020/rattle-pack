#!/usr/bin/env python3
"""Vendor an independent native SQLite source consumer; never edits an existing target."""
import argparse, hashlib, json, pathlib, shutil, subprocess
p=argparse.ArgumentParser();p.add_argument('destination',type=pathlib.Path);a=p.parse_args()
repo=pathlib.Path(__file__).resolve().parents[2]
if a.destination.exists() or a.destination.is_symlink():p.error('destination must not exist')
# A pinned source checkout is required only for installation provenance.
head=subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip()
# Validate audited inputs before copying any sources.
subprocess.run(['python3',str(repo/'native/sqlite/adapter/verify_inputs.py')],cwd=repo,check=True)
manifest=json.loads((repo/'native/sqlite/adapter/proof-inputs.json').read_text())
# Checkout provenance is required at installation time, before creating output.
head=subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip()
files=set(manifest)|{'native/sqlite/adapter/verify_inputs.py','native/sqlite/adapter/proof-inputs.json'}
for name in sorted(files):
 dest=a.destination/name;dest.parent.mkdir(parents=True,exist_ok=True);shutil.copy2(repo/name,dest)
# Keep the audited acceptance target intact. A consumer supplies its entry point
# by replacing only the vendored main.rs, then regenerates its own input inventory.
(a.destination/'SOURCE.json').write_text(json.dumps({'upstream_head':head,'sha256':{n:hashlib.sha256((a.destination/n).read_bytes()).hexdigest() for n in sorted(files)}},indent=2)+'\n')
print('Installed standalone native source consumer:',a.destination.resolve())
print('RATTLE_HOME must identify the pinned compiler; run native/sqlite/adapter/run.py from the new directory.')
