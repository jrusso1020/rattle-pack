#!/usr/bin/env python3
"""Build the local HTTP package pilot; requires Python 3, cargo and rustdoc."""
from pathlib import Path
import sys
import html
import os
import re
import shutil
import subprocess

ROOT = Path(__file__).resolve().parent.parent
SHA = "625db5ee3c708a4fd07b05e54f0f7d15cf71b887"
SOURCE = "https://github.com/jrusso1020/rattle-pack/blob/" + SHA
OUT = ROOT / "target/package-docs"


def logging_guide():
    """Build from this checkout independently of the pinned HTTP source."""
    output = OUT / "log"
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cargo", "doc", "--locked", "--offline", "--no-deps", "-p", "pack_log",
                    "--target-dir", str(output)], cwd=ROOT, check=True,
                   env={**os.environ, "RUSTDOCFLAGS": "-D warnings"})
    guide = (ROOT / "crates/log/README.md").read_text()
    example = (ROOT / "crates/log/examples/structured.rs").read_text()
    page = guide.replace("## Choosing", "## Runnable example\n\n```rust\n" + example +
                         "```\n\n[Compatibility API](doc/pack_log/index.html)\n\n## Choosing")
    (output / "index.md").write_text("% pack_log\n" + page)
    subprocess.run(["rustdoc", str(output / "index.md"), "-o", str(output)], check=True)
    print("Open " + str(output / "index.html"))


def main():
    if sys.argv[1:] == ["log"]:
        return logging_guide()
    subprocess.run(["git", "merge-base", "--is-ancestor", SHA, "HEAD"], cwd=ROOT, check=True)
    subprocess.run(["git", "diff", "--exit-code", SHA, "--", "crates/http", "crates/http_server",
                    "examples/http-server", "scripts/test-http-quickstart.py", "scripts/test-http-serving.py"],
                   cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    OUT.mkdir(parents=True, exist_ok=True)
    subprocess.run(["cargo", "doc", "--locked", "--offline", "-p", "pack_http_server",
                    "--target-dir", str(ROOT / "target/docs-pilot")], cwd=ROOT, check=True,
                   env={**os.environ, "RUSTDOCFLAGS": "-D warnings"})
    shutil.copytree(ROOT / "target/docs-pilot/doc", OUT / "api", dirs_exist_ok=True)
    (OUT / "api/index.html").write_text('<html><body><h1>API reference</h1><a href="pack_http_server/index.html">pack_http_server</a> · <a href="pack_http/index.html">pack_http</a></body></html>')
    # Each rustdoc page gets a depth-correct return link, including source pages.
    for page in (OUT / "api").rglob("*.html"):
        back = os.path.relpath(OUT / "index.html", page.parent).replace(os.sep, "/")
        banner = ('<aside style="padding:1em;border:2px solid #777">'
                  '<strong>Rust-compat API reference · source preview ' + SHA[:12] + '</strong> '
                  '— generated with rust-compat; not a native proof report. '
                  '<a href="' + html.escape(back) + '">Package guide and native quickstart</a></aside>')
        text = page.read_text()
        text = re.sub(r"(<body[^>]*>)", lambda m: m[0] + banner, text, count=1)
        page.write_text(text)
    guide = (ROOT / "examples/http-server/README.md").read_text()
    # Guide links are relative to its source directory, not to the generated page.
    def link(match):
        label, target = match.groups()
        if "://" not in target and not target.startswith("#"):
            path, sep, fragment = target.partition("#")
            resolved = (ROOT / "examples/http-server" / path).resolve().relative_to(ROOT)
            target = SOURCE + "/" + resolved.as_posix() + (sep + fragment if sep else "")
        return "[" + label + "](" + target + ")"
    guide = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", link, guide)
    guide = re.sub(r"^(#+) ", r"##\1 ", guide, flags=re.M)
    content = (ROOT / "docs/packages/http-server.md").read_text()
    content = content.replace("{{quickstart}}", guide)
    content = content.replace("{{example}}", "```rust\n" + (ROOT / "examples/http-server/src/main.rs").read_text() + "\n```")
    content = content.replace("{{source}}", SOURCE)
    (OUT / "index.md").write_text(content)
    subprocess.run(["rustdoc", str(OUT / "index.md"), "-o", str(OUT)], cwd=ROOT, check=True)
    (OUT / "plan.md").write_text((ROOT / "docs/plans/2026-12-20-package-docs.md").read_text())
    subprocess.run(["rustdoc", str(OUT / "plan.md"), "-o", str(OUT)], cwd=ROOT, check=True)
    print("Open " + str(OUT / "index.html"))


if __name__ == "__main__":
    main()
