#!/usr/bin/env python3
"""Install an immutable HEAD-verified native source closure into a new directory."""
import argparse, hashlib, json, pathlib, subprocess
p=argparse.ArgumentParser();p.add_argument('destination',type=pathlib.Path);a=p.parse_args()
repo=pathlib.Path(__file__).resolve().parents[2]
head=subprocess.check_output(['git','rev-parse','HEAD'],cwd=repo,text=True).strip()
def committed(name):
    return subprocess.check_output(['git','show',head+':'+name],cwd=repo)
name='native/sqlite/adapter/proof-inputs.json'
manifest=json.loads(committed(name))
files=set(manifest)|{name,'native/sqlite/adapter/verify_inputs.py'}
contents={}
for name in sorted(files):
    data=committed(name)
    if (repo/name).is_symlink() or (repo/name).read_bytes()!=data:
        p.error('source differs from committed HEAD: '+name)
    if name in manifest and hashlib.sha256(data).hexdigest()!=manifest[name]:
        p.error('committed proof digest mismatch: '+name)
    contents[name]=data
# Validate scope with the verified script before any output creation.
subprocess.run(['python3','-c',"import sys; exec(compile(sys.stdin.read(), sys.argv[1], 'exec'), {'__name__':'__main__','__file__':sys.argv[1]})",str(repo/'native/sqlite/adapter/verify_inputs.py')],input=contents['native/sqlite/adapter/verify_inputs.py'],cwd=repo,check=True)
modes={}
for line in subprocess.check_output(['git','ls-tree','-r',head],cwd=repo,text=True).splitlines():
    metadata,path=line.split('\t',1);modes[path]=int(metadata.split()[0],8)&0o777
# Atomic reservation rejects existing files, directories and dangling symlinks.
a.destination.mkdir()
for name,data in contents.items():
    dest=a.destination/name;dest.parent.mkdir(parents=True,exist_ok=True)
    with dest.open('xb') as output:output.write(data)
    dest.chmod(modes[name])
(a.destination/'SOURCE.json').write_text(json.dumps({'upstream_head':head,'sha256':{n:hashlib.sha256(data).hexdigest() for n,data in contents.items()}},indent=2)+'\n')
print('Installed standalone native source consumer:',a.destination.resolve())
print('Set RATTLE_HOME to pinned compiler; run native/sqlite/adapter/run.py in the new directory.')
