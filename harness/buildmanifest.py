"""The build manifest (harness/build_manifest.json): what each build target reads from the repository and where the build stages
(tools/remote/build_*.ps1, package.ps1) expect it under the builder's root. Read by harness/run.py build (uploads to the builder), harness/live.py build
(overlays the PC's checkout) and harness/build_manifest_check.py (compares build.ps1's own list with it). Stdlib only, no builder access."""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = Path(__file__).resolve().parent / "build_manifest.json"


def load():
    return json.load(open(MANIFEST))


def files(target, root=ROOT):
    """A target's entries as [(local path, destination under the builder's root, flags)]: a pattern becomes one row per matching file (sorted),
    a `tree` entry stays one row (the folder), an `optional` entry the checkout lacks is left out."""
    out = []
    for e in load()["targets"][target]:
        src, dst, flags = e[0], e[1], set(e[2]) if len(e) > 2 else set()
        if "tree" in flags:
            out.append((root / src, dst.rstrip("/"), flags))
            continue
        if any(c in src for c in "*?["):
            hits = [p for p in sorted(root.glob(src)) if p.is_file()]
        else:
            hits = [root / src]
            if not hits[0].exists():
                if "optional" in flags:
                    continue
                raise SystemExit(f"build manifest: {src} (target {target}) is not in this checkout")
        out += [(p, dst + p.name if dst.endswith("/") else dst, flags) for p in hits]
    return out


def sources(target, root=ROOT, skip_flags=()):
    """Every repository file a target reads, relative to the repository (a `tree` entry expanded to its files): what an overlay of a checkout copies.
    Entries carrying one of `skip_flags` are left out."""
    out = []
    for src, _dst, flags in files(target, root):
        if flags & set(skip_flags):
            continue
        out += [p.relative_to(root).as_posix() for p in (sorted(x for x in src.rglob("*") if x.is_file()) if "tree" in flags else [src])]
    return out
