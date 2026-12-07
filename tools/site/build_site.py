#!/usr/bin/env python3
"""The project's homepage (GitHub Pages), built from README.md: one page, nothing written twice.

    python3 tools/site/build_site.py <output folder>

README.md is rendered by GitHub's own markdown service (the same HTML as on github.com: tables, alerts, code), then:
links to files of the repository point at github.com (the page carries the README only), the pictures the README shows are copied
next to the page, the headings get the anchors github.com gives them, and the page gets a header (download, source), a title and a
description (the README's first bold line). Python's standard library and the gh CLI (logged in, or GH_TOKEN set as the workflow does);
GITHUB_REPOSITORY names the repository (default jfbobier/AirFrameXR).
.github/workflows/pages.yml runs this on every push to main that touches the README, its pictures or this folder.
"""
import html
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REPO = os.environ.get("GITHUB_REPOSITORY") or "jfbobier/AirFrameXR"
BRANCH = "main"
OWNER, NAME = REPO.split("/")
SITE = f"https://{OWNER.lower()}.github.io/{NAME}/"
GITHUB = f"https://github.com/{REPO}"


def render(markdown):
    """README.md -> HTML, by GitHub's markdown service (GitHub-flavoured, as rendered on the repository's page), through the gh CLI:
    it is on GitHub's runners and on the development PCs, and it carries the login (GH_TOKEN in the workflow)."""
    r = subprocess.run(["gh", "api", "markdown", "--input", "-"], capture_output=True,
                       input=json.dumps({"text": markdown, "mode": "gfm", "context": REPO}).encode())
    if r.returncode != 0 or not r.stdout.strip():
        sys.exit(f"GitHub's markdown service did not answer: {r.stderr.decode().strip()}")
    return r.stdout.decode()


def slug(text):
    """github.com's heading anchor: lower case, punctuation dropped, spaces to hyphens."""
    text = html.unescape(re.sub(r"<[^>]+>", "", text)).strip().lower()
    return re.sub(r"\s", "-", re.sub(r"[^\w\s-]", "", text))


def is_relative(url):
    return not re.match(r"^(?:[a-z][a-z0-9+.-]*:|//|#)", url, re.I)


def build(out):
    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    body = render(readme)
    body = re.sub(r"</?markdown-accessiblity-table>", "", body)

    # pictures of the repository: copied next to the page, same relative path
    pictures = []
    for src in re.findall(r'<img[^>]*\ssrc="([^"]+)"', body):
        if is_relative(src):
            pictures.append(src)
    for src in sorted(set(pictures)):
        f = (ROOT / src).resolve()
        if ROOT not in f.parents or not f.is_file():
            sys.exit(f"README.md shows {src}, which is not a file of the repository")
        (out / src).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(f, out / src)

    # links to files and folders of the repository: to github.com
    def link(m):
        url = m.group(2)
        if not is_relative(url):
            return m.group(0)
        path = url.split("#")[0]
        if path in pictures:   # a picture the page carries: its link opens the page's own copy
            return m.group(0)
        kind = "tree" if (ROOT / path).is_dir() else "blob"
        if not (ROOT / path).exists():
            sys.exit(f"README.md links to {path}, which is not in the repository")
        return f'{m.group(1)}{GITHUB}/{kind}/{BRANCH}/{url}"'
    body = re.sub(r'(<a[^>]*\shref=")([^"]+)"', link, body)

    # heading anchors, as github.com names them (the README links to its own sections)
    seen = {}
    def heading(m):
        s = slug(m.group(3))
        n = seen.get(s, 0)
        seen[s] = n + 1
        return f'<h{m.group(1)}{m.group(2)} id="{s if n == 0 else f"{s}-{n}"}">{m.group(3)}</h{m.group(1)}>'
    body = re.sub(r"<h([1-4])([^>]*)>(.*?)</h\1>", heading, body, flags=re.S)
    for anchor in re.findall(r'<a[^>]*\shref="#([^"]+)"', body):
        if anchor not in {s if n == 0 else f"{s}-{n}" for s, c in seen.items() for n in range(c)}:
            sys.exit(f"README.md links to its section #{anchor}, which no heading has")

    # the description: the README's first bold line (the tagline)
    m = re.search(r"^\*\*(.+?)\*\*\s*$", readme, flags=re.M)
    description = m.group(1) if m else "Wireless PCVR for NVIDIA"
    banner = next((p for p in pictures if "banner" in p), pictures[0] if pictures else "")

    icon = ROOT / "tools" / "gui" / "res" / "airframexr.ico"
    if icon.is_file():
        shutil.copyfile(icon, out / "favicon.ico")

    page = (Path(__file__).parent / "template.html").read_text(encoding="utf-8")
    for key, value in {
        "{{title}}": "AirFrameXR",
        "{{description}}": html.escape(description, quote=True),
        "{{site}}": SITE,
        "{{image}}": SITE + banner,
        "{{github}}": GITHUB,
        "{{body}}": body,
    }.items():
        page = page.replace(key, value)
    (out / "index.html").write_text(page, encoding="utf-8")
    (out / ".nojekyll").write_text("")
    # Google Search Console ownership proof: any googleXXXX.html next to this script is served at the site root
    for proof in Path(__file__).parent.glob("google*.html"):
        shutil.copyfile(proof, out / proof.name)
    # for search engines: a sitemap (one page) and a robots.txt that points at it
    base = SITE
    (out / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        f"  <url><loc>{base}</loc></url>\n</urlset>\n", encoding="utf-8")
    (out / "robots.txt").write_text(f"User-agent: *\nAllow: /\nSitemap: {base}sitemap.xml\n", encoding="utf-8")
    print(f"{out / 'index.html'}: {len(page)} bytes, {len(set(pictures))} pictures, description: {description}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    target = Path(sys.argv[1]).resolve()
    target.mkdir(parents=True, exist_ok=True)
    build(target)
