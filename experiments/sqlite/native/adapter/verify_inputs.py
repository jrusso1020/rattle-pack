"""Verify the complete staged source closure before the one proof attempt."""
import hashlib
import json
from pathlib import Path

NATIVE = Path('experiments/sqlite/native/adapter')
NAMES = ('adapter.rs', 'driver.rs', 'boundary.rt', 'main.rs', 'lifecycle.rs',
         'shim.c', 'test.c', 'run.py')

def verify(repo):
    manifest = json.loads((repo / NATIVE / 'proof-inputs.json').read_text())
    expected = {'scripts/stage', 'scripts/fetch-rattle'}
    for package in ('crates/db', 'crates/db/model', 'crates/db/pg_wire'):
        for folder in ('src', 'specs', 'proofs', 'lemmas'):
            root = repo / package / folder
            if root.exists():
                expected.update(str(p.relative_to(repo)) for p in root.rglob('*') if p.is_file())
    expected.update(str(NATIVE / name) for name in NAMES)
    peers = {p.name for p in (repo / NATIVE).iterdir() if p.suffix in ('.rs', '.rt')}
    if peers != {name for name in NAMES if Path(name).suffix in ('.rs', '.rt')}:
        raise RuntimeError('unexpected staged native peer source')
    if set(manifest) != expected:
        raise RuntimeError('proof input scope differs from audited manifest')
    for name, digest in manifest.items():
        if hashlib.sha256((repo / name).read_bytes()).hexdigest() != digest:
            raise RuntimeError('proof input digest mismatch: ' + name)
    print('PASS exact proof-input manifest:', len(manifest), 'files')

if __name__ == '__main__':
    verify(Path(__file__).resolve().parents[4])
