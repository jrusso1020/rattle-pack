#!/usr/bin/env python3
"""Create and test a fresh Rust-compat quickstart consumer. Destination must not exist."""
from pathlib import Path
import argparse
import json
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent.parent


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    app = args.destination.resolve()
    app.mkdir()  # Do not overwrite an existing consumer.
    (app / "src").mkdir()
    shutil.copyfile(ROOT / "examples/http-server/src/main.rs", app / "src/main.rs")
    (app / "Cargo.toml").write_text('[package]\nname = "docs-reader"\nversion = "0.0.0"\nedition = "2021"\n'
        '[workspace]\n[dependencies]\npack_http = { path = ' + json.dumps(str(ROOT / "crates/http")) + ' }\n'
        'pack_http_server = { path = ' + json.dumps(str(ROOT / "crates/http_server")) + ' }\n')
    subprocess.run(["cargo", "build", "--offline"], cwd=app, check=True)
    binary = app / "target/debug/docs-reader"
    subprocess.run(["python3", str(ROOT / "scripts/test-http-quickstart.py"), str(binary)], cwd=app, check=True)
    print("Fresh Rust-compat reader passed. Run locally: " + str(binary) + " 8080")


if __name__ == "__main__":
    main()
