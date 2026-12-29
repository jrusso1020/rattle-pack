"""Cheap exact-scope/digest rejection checks; no theorem generation."""
import importlib.util
import json
import pathlib
import tempfile
import sys
sys.dont_write_bytecode = True
ROOT = pathlib.Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location("inputs", pathlib.Path(__file__).with_name("verify_inputs.py"))
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)
manifest = json.loads((ROOT / "native/sqlite/adapter/proof-inputs.json").read_text())
with tempfile.TemporaryDirectory(prefix="proof-input-negative-") as directory:
    work = pathlib.Path(directory)
    for name in [*manifest, "native/sqlite/adapter/proof-inputs.json"]:
        target = work / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes((ROOT / name).read_bytes())
    module.verify(work)
    unchanged = work / "crates/db/model/src/schema.rs"
    original = unchanged.read_bytes()
    unchanged.write_bytes(original + b"\n")
    try:
        module.verify(work)
    except RuntimeError as error:
        assert "digest mismatch" in str(error)
    else:
        raise AssertionError("unreviewed mutation accepted")
    unchanged.write_bytes(original)
    added = work / "crates/db/model/src/unreviewed.rs"
    added.write_text("fn unreviewed() {}\n")
    try:
        module.verify(work)
    except RuntimeError as error:
        assert "scope differs" in str(error)
    else:
        raise AssertionError("new unreviewed source accepted")
    added.unlink()
    blob=work/"native/sqlite/adapter/blob.rs"
    old=blob.read_bytes();blob.write_bytes(old+b"\n")
    try:
        module.verify(work)
    except RuntimeError as error:
        assert "digest mismatch" in str(error)
    else:
        raise AssertionError("unreviewed BLOB fixture mutation accepted")
    blob.write_bytes(old)
    module.verify(work)
print("PASS exact manifest; unreviewed digest and scope mutations rejected")
