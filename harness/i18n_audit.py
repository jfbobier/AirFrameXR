#!/usr/bin/env python3
"""2.0.2 translations: does a language change the window's layout? (docs/TRANSLATING.md; the owner's rule: the UI looks the same in every language)

    python3 harness/i18n_audit.py DIR [culture ...]

DIR is what tools/wsl/i18n_lab.sh fetched: renders_en/ and renders_<culture>/ (uitest --dump: per window or page a PNG, a .controls.json and the
layout audit's results.json) and measure_<culture>.tsv (uitest --measure). Three checks per language:
  1. layout: the same window or page in English and in the language, control by control: a larger window, or a control pushed right or
     down (something before it grew); a control that only grows into room it had moves nothing and is fine;
  2. the layout audit (clipped, cut off, overlapping, too wide for the screen): findings the English renders do not have, and controls that
     overlap in the language and not in English (e.g. tabs drawn over the logo: the sibling test does not see across a table's cells);
  3. every text, including the status lines and messages no render shows: kind ui wider than the English, kind wrap with more lines (520 / 760 px).
Writes DIR/i18n_audit_<culture>.txt (each finding with the key, the English and the translation) and prints a summary. Exit 1 when a language has
a finding in 2 (overflow: the owner's goal); 1 and 3 are listed to review (a page a few pixels different, a short word wider than its English:
Chinese characters are twice as wide as Latin letters, so a two-character word is wider than "ok").
"""
import json, re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
I18N = ROOT / "tools/gui/i18n"
sys.path.insert(0, str(I18N))
import i18n   # noqa: E402


def load(p):
    return json.loads(p.read_text(encoding="utf-8-sig"), strict=False)


def size(s):
    w, h = s.split("x")
    return int(w), int(h)


def norm_issue(s):
    """an audit finding without its texts and numbers (they differ between languages by nature)"""
    s = re.sub(r"'[^']*'", "''", s)
    s = re.sub(r"\{[^}]*\}", "{}", s)
    return re.sub(r"\d+", "#", s)


class Keys:
    """the key(s) a displayed text comes from: exact, or a format text with its {n} filled"""

    def __init__(self, cul):
        self.en = {k: v for k, v, _ in i18n.english()}
        self.kind = {k: i18n.kind_of(c) for k, _, c in i18n.english()}
        self.tr = {k: v for k, v, _ in i18n.read_resx(I18N / f"Strings.{cul}.resx")} if cul != "en" else dict(self.en)
        self.exact = {}
        self.pats = []
        for k, v in self.tr.items():
            self.exact.setdefault(v, k)
            if i18n.PLACE.search(v):
                pat = "".join(".*?" if i18n.PLACE.fullmatch(p) else re.escape(p.replace("{{", "{").replace("}}", "}")) for p in re.split(r"(\{\d+(?:,\s*-?\d+)?(?::[^}]*)?\})", v))
                self.pats.append((k, re.compile(pat, re.S)))

    def of(self, text):
        if not text:
            return None
        if text in self.exact:
            return self.exact[text]
        for k, p in self.pats:
            if p.fullmatch(text):
                return k
        for v, k in self.exact.items():   # a text built from a key and something else ("Cannot save: " + the error)
            if len(v) > 12 and v in text:
                return k
        return None


def layout(dest, cul, keys, out):
    """what the language moves: a window larger than in English, or a control pushed right or down (something before it grew). A control that only
    grows into room it already had (a wrapped paragraph using more of its maximum width, a button text inside the button's minimum size) moves
    nothing: not a finding (clipping or overlap from it is the layout audit's, check 2)."""
    en_dir, tr_dir = dest / "renders_en", dest / f"renders_{cul}"
    findings = 0
    for ef in sorted(en_dir.glob("*.controls.json")):
        tf = tr_dir / ef.name
        case = ef.name.replace(".controls.json", "")
        if not tf.exists():
            out.append(f"LAYOUT {case}: no render in {cul}")
            findings += 1
            continue
        E, X = load(ef), load(tf)
        ew, eh = size(E["window"])
        xw, xh = size(X["window"])
        ec = {c["path"]: c for c in E["controls"]}
        xc = {c["path"]: c for c in X["controls"]}
        pushed = [p for p in ec if p in xc and (xc[p]["x"] > ec[p]["x"] or xc[p]["y"] > ec[p]["y"])]
        grown = [p for p in ec if p in xc and (xc[p]["w"] > ec[p]["w"] or xc[p]["h"] > ec[p]["h"])]
        lines = []
        if pushed or xw > ew or xh > eh:
            # the cause: the larger controls with text, before the first pushed one or anywhere when only the window grew
            gs = set(grown)
            for p in [q for q in grown if not any(r.startswith(q + "/") for r in gs)]:
                a, b = ec[p], xc[p]
                if not b["text"]:
                    continue
                k = keys.of(b["text"])
                lines.append(f"  {p.split('/')[-1]} +{b['w'] - a['w']}w +{b['h'] - a['h']}h  key {k or '?'} [{keys.kind.get(k, '?')}]\n"
                             f"      en: {a['text'][:200]!r}\n      {cul}: {b['text'][:200]!r}")
            out.append(f"LAYOUT {case}: window {E['window']} -> {X['window']}, {len(pushed)} control(s) pushed right/down; larger with text:")
            out.extend(lines or ["  (none with text: see the PNGs)"])
            findings += 1
    return findings


def to_shorten(dest, cul, keys, cases):
    """on the pages with an overflow finding: the texts whose control now ends further right than in English (the ones to shorten), by key"""
    found = {}
    for case in cases:
        ef, tf = dest / "renders_en" / f"{case}.controls.json", dest / f"renders_{cul}" / f"{case}.controls.json"
        if not ef.exists() or not tf.exists():
            continue
        ec = {c["path"]: c for c in load(ef)["controls"]}
        for c in load(tf)["controls"]:
            e = ec.get(c["path"])
            if not e or not c["text"] or c["text"] == e["text"]:
                continue
            grow = (c["x"] + c["w"]) - (e["x"] + e["w"])
            if grow > 0:
                k = keys.of(c["text"])
                if k:
                    found[k] = max(found.get(k, 0), grow)
    return found


def overlaps(en_dir, tr_dir, out):
    """leaf controls (no child) that overlap in the language and did not in English: what the layout audit's sibling test cannot see, e.g.
    the page tabs drawn over the logo when the header's table squeezes its first column (Russian, 2026-12-12)"""
    findings = 0
    for ef in sorted(Path(en_dir).glob("*.controls.json")):
        tf = Path(tr_dir) / ef.name
        if not tf.exists():
            continue
        def leaves(f):
            """the leaf controls, each clipped by its ancestors (a scrolling page's content under the footer is hidden by the page's viewport)"""
            cs = load(f)["controls"]
            by = {c["path"]: c for c in cs}
            out = {}
            for c in cs:
                if c["w"] <= 0 or c["h"] <= 0 or any(q.startswith(c["path"] + "/") for q in by):
                    continue
                x0, y0, x1, y1 = c["x"], c["y"], c["x"] + c["w"], c["y"] + c["h"]
                parts = c["path"].split("/")
                for n in range(2, len(parts)):
                    a = by.get("/".join(parts[:n]))
                    if a:
                        x0, y0, x1, y1 = max(x0, a["x"]), max(y0, a["y"]), min(x1, a["x"] + a["w"]), min(y1, a["y"] + a["h"])
                if x1 - x0 > 0 and y1 - y0 > 0:
                    out[c["path"]] = {"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0, "text": c["text"]}
            return out
        def inter(a, b):
            return min(a["x"] + a["w"], b["x"] + b["w"]) - max(a["x"], b["x"]) > 2 and min(a["y"] + a["h"], b["y"] + b["h"]) - max(a["y"], b["y"]) > 2
        E, X = leaves(ef), leaves(tf)
        ks = [k for k in X if k in E]
        new = []
        for i, a in enumerate(ks):
            for b in ks[i + 1:]:
                if a.startswith(b) or b.startswith(a):
                    continue
                if inter(X[a], X[b]) and not inter(E[a], E[b]):
                    new.append((a, b))
        if new:
            case = ef.name.replace(".controls.json", "")
            out.append(f"OVERLAP {case}: {len(new)} pair(s) of controls overlap that do not in English, e.g. "
                       + "; ".join(f"{a.split('/')[-1]} '{X[a]['text'][:30]}' x {b.split('/')[-1]} '{X[b]['text'][:30]}'" for a, b in new[:3]))
            findings += 1
    return findings


def audit(dest, cul, out):
    try:
        E = load(dest / "renders_en" / "results.json")
        X = load(dest / f"renders_{cul}" / "results.json")
    except FileNotFoundError:
        out.append("AUDIT: no results.json")
        return 1
    findings = 0
    audit.cases = set()
    for x in X:
        e = next((r for r in E if r["form"] == x["form"] and r["screen"] == x["screen"] and r["scale"] == x["scale"]), None)
        known = {norm_issue(i) for i in (e["issues"] if e else [])}
        for i in x["issues"]:
            if norm_issue(i) not in known:
                out.append(f"AUDIT {x['form']}: {i[:300]}")
                findings += 1
                audit.cases.add(f"{x['form']}_{x['screen']}@{x['scale']}")
    return findings


def texts(dest, cul, keys, out):
    p = dest / f"measure_{cul}.tsv"
    if not p.exists():
        out.append(f"TEXTS: no {p.name}")
        return 1, 0, 0
    fails = infos = untranslated = 0
    for line in p.read_text(encoding="utf-8-sig").splitlines()[1:]:
        k, ew, tw, e5, t5, e7, t7, has = line.split("\t")
        if has != "1":
            untranslated += 1
            continue
        kind = keys.kind.get(k, "?")
        st, det = i18n.verdict(kind, (int(ew), int(e5), int(e7)), (int(tw), int(t5), int(t7)))
        if st != "OK":
            out.append(f"TEXT {st} {k} [{kind}] {det}\n      en: {keys.en.get(k, '')[:200]!r}\n      {cul}: {keys.tr.get(k, '')[:200]!r}")
            fails += st == "FAIL"
            infos += st == "INFO"
    return fails, infos, untranslated


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    dest = Path(argv[0])
    culs = argv[1:] or i18n.CULTURES
    bad = 0
    for cul in culs:
        keys = Keys(cul)
        out = []
        lay = layout(dest, cul, keys, out)
        aud = audit(dest, cul, out) + overlaps(dest / "renders_en", dest / f"renders_{cul}", out)
        tf, ti, tu = texts(dest, cul, keys, out)
        fix = to_shorten(dest, cul, keys, getattr(audit, "cases", set()))
        for k, g in sorted(fix.items(), key=lambda kv: -kv[1]):
            out.append(f"SHORTEN {k} [{keys.kind.get(k, '?')}] ends {g}px further right than the English\n      en: {keys.en.get(k, '')[:200]!r}\n      {cul}: {keys.tr.get(k, '')[:200]!r}")
        if fix:
            print(f"{cul:8} to shorten (pages with an overflow): {', '.join(sorted(fix))}")
        (dest / f"i18n_audit_{cul}.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
        verdict = "PASS" if aud == 0 else "FAIL"   # the gate is overflow (the owner's goal: nothing cut off or overlapping); the rest is to review
        bad += verdict == "FAIL"
        print(f"{cul:8} {verdict}: {aud} new layout finding(s) (clipped, cut off, overlapping); to review: {lay} page(s) shifted, "
              f"{tf} text(s) wider/longer than the English, {ti} other text(s) longer (free texts, one-line labels with room), {tu} untranslated  -> {dest.name}/i18n_audit_{cul}.txt")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
