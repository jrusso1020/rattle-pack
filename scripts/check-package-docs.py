#!/usr/bin/env python3
"""Check generated documentation navigation, assets, anchors and source inclusion."""
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit
import html
import re
import subprocess

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target/package-docs"

class Page(HTMLParser):
    def __init__(self, text):
        super().__init__()
        self.ids, self.links, self.text = set(), [], []
        self.feed(text)
    def handle_data(self, data):
        self.text.append(data)
    def handle_starttag(self, tag, attrs):
        values = dict(attrs)
        if "id" in values:
            self.ids.add(values["id"])
        for key in ("href", "src"):
            if key in values:
                self.links.append(values[key])


def main():
    pages = {p.resolve(): Page(p.read_text()) for p in OUT.rglob("*.html")}
    assert (OUT / "index.html").resolve() in pages, "Build docs first"
    failures, count = [], 0
    for path, page in pages.items():
        for link in page.links:
            url = urlsplit(link)
            if url.scheme or url.netloc:
                continue
            target = (path.parent / unquote(url.path)).resolve() if url.path else path
            if target.is_dir():
                target /= "index.html"
            count += 1
            if not target.exists():
                failures.append(f"{path.relative_to(OUT)}: missing {link}")
            elif url.fragment and target in pages:
                ids = pages[target].ids
                fragment = url.fragment
                # rustdoc uses encoded IDs for generic impls and JS line ranges.
                valid = fragment in ids or unquote(fragment) in ids
                if "-" in fragment:
                    start, end = fragment.split("-", 1)
                    valid = valid or (start.isdigit() and end.isdigit() and start in ids and end in ids)
                if not valid:
                    failures.append(f"{path.relative_to(OUT)}: missing anchor {link}")
    text = (OUT / "index.html").read_text()
    for anchor in ("install", "quickstart", "api-reference", "evidence-and-limits", "rebuild"):
        assert anchor in pages[(OUT / "index.html").resolve()].ids, anchor
    for symbol in ("Dispatcher", "HandlerFn", "Response", "ServerLimits", "Shutdown"):
        assert any(symbol in p.name for p in pages), symbol
    rendered = html.unescape(text)
    assert (ROOT / "examples/http-server/src/main.rs").read_text().strip() in "".join(pages[(OUT / "index.html").resolve()].text)
    assert "625db5ee3c708a4fd07b05e54f0f7d15cf71b887" in rendered
    for path in pages:
        if "api" in path.relative_to(OUT).parts:
            assert "Rust-compat API reference" in path.read_text(), path
    source_prefix = "https://github.com/jrusso1020/rattle-pack/blob/625db5ee3c708a4fd07b05e54f0f7d15cf71b887/"
    source_links = {link for page in pages.values() for link in page.links if link.startswith(source_prefix)}
    for link in source_links:
        url = urlsplit(link)
        path = unquote(url.path.split("/", 5)[5])
        result = subprocess.run(["git", "show", "625db5ee3c708a4fd07b05e54f0f7d15cf71b887:" + path],
                                cwd=ROOT, capture_output=True, text=True)
        if result.returncode:
            failures.append("Missing pinned source: " + link)
        elif url.fragment and path.endswith(".md"):
            headings = re.findall(r"^#+ (.+)$", result.stdout, re.M)
            slugs = {re.sub(r"[^a-z0-9 _-]", "", h.lower()).replace(" ", "-") for h in headings}
            if url.fragment not in slugs:
                failures.append("Missing pinned source heading: " + link)
    assert not failures, "\n".join(failures[:50])
    print(f"PASS: {len(pages)} HTML pages, {count} local links/assets/anchors, navigation, API labels, {len(source_links)} pinned source links")

if __name__ == "__main__":
    main()
