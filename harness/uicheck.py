"""What the *_check.py wrappers around uitest.exe (tools/gui/UiTest.cs) share: build it from this checkout on the builder, run one of its self-tests,
fetch the text file it wrote, count the failed lines. Every wrapper builds first (harness/uibuild.py): until 1.5.4 seven of them ran whatever
uitest.exe the builder last built, and could pass on the GUI code of an older tree."""
import json, sys, tempfile
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib, uibuild

EXE = "_tmp\\uitest\\run\\uitest.exe"


def build(rid):
    """uitest.exe of this checkout in the builder's _tmp\\uitest\\run, and the run folder runs\\<rid>. Returns rid; prints the compiler's errors and
    exits 2 (the wrappers' "could not run") when it does not build."""
    errs = uibuild.build(rid)
    if errs:
        print("uitest.exe does not build:\n" + "\n".join(errs[:10]))
        sys.exit(2)
    return rid


def put_json(rid, name, doc):
    """Uploads `doc` as runs\\<rid>\\<name> (a self-test's input, e.g. its cases) and returns that path as the builder sees it."""
    loc = Path(tempfile.mkdtemp(prefix="uicheck_")) / name
    loc.write_text(json.dumps(doc))
    lib.b_put(loc, f"runs/{rid}/{name}")
    return f"runs\\{rid}\\{name}"


def run(rid, args, out_name, timeout=600):
    """Runs `uitest.exe <args>` on the builder (from the SSH session: the self-tests that need no desktop) and returns the lines of the text file
    it wrote, runs\\<rid>\\<out_name>; None when it wrote none."""
    lib.b_run(f"{EXE} {args}", timeout=timeout)
    loc = Path(tempfile.mkdtemp(prefix="uicheck_")) / out_name
    lib.b_get(f"runs/{rid}/{out_name}", loc)
    return loc.read_text(errors="replace").splitlines() if loc.exists() else None


def fails(lines):
    """How many lines of a self-test's output say CHECK FAIL."""
    return sum(1 for l in lines or [] if l.startswith("CHECK FAIL"))
