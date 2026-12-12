#!/usr/bin/env python3
"""2.0.2 translations: does a language change the window's layout? (docs/TRANSLATING.md; the owner's rule: the UI looks the same in every language)

    python3 harness/i18n_audit.py DIR [culture ...]

DIR is what tools/wsl/i18n_lab.sh fetched: renders_en/ and renders_<culture>/ (uitest --dump: per window or page a PNG, a .controls.json and the
layout audit's results.json) and measure_<culture>.tsv (uitest --measure). Three checks per language:
  1. layout: the same window or page in English and in the language, control by control: a control that is larger (its text is wider or takes
     more lines than the English) or a larger window;
  2. the layout audit (clipped, cut off, overlapping, too wide for the screen): findings the English renders do not have;
  3. every text, including the status lines and messages no render shows: kind ui wider than the English, kind wrap with more lines (520 / 760 px).
Writes DIR/i18n_audit_<culture>.txt (each finding with the key, the English and the translation) and prints a summary. Exit 1 when a language has
a finding in 1, 2 or 3 (free texts are listed, not counted).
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
        grown = [p for p in ec if p in xc and (xc[p]["w"] > ec[p]["w"] or xc[p]["h"] > ec[p]["h"])]
        gs = set(grown)
        leaves = [p for p in grown if not any(q.startswith(p + "/") for q in gs)]
        lines = []
        for p in leaves:
            a, b = ec[p], xc[p]
            k = keys.of(b["text"])
            lines.append(f"  {p.split('/')[-1]} +{b['w'] - a['w']}w +{b['h'] - a['h']}h  key {k or '?'} [{keys.kind.get(k, '?')}]\n"
                         f"      en: {a['text'][:200]!r}\n      {cul}: {b['text'][:200]!r}")
        if xw > ew or xh > eh or lines:
            out.append(f"LAYOUT {case}: window {E['window']} -> {X['window']}, {len(lines)} control(s) larger")
            out.extend(lines)
            findings += max(1, len(lines))
    return findings


def audit(dest, cul, out):
    try:
        E = load(dest / "renders_en" / "results.json")
        X = load(dest / f"renders_{cul}" / "results.json")
    except FileNotFoundError:
        out.append("AUDIT: no results.json")
        return 1
    findings = 0
    for x in X:
        e = next((r for r in E if r["form"] == x["form"] and r["screen"] == x["screen"] and r["scale"] == x["scale"]), None)
        known = {norm_issue(i) for i in (e["issues"] if e else [])}
        for i in x["issues"]:
            if norm_issue(i) not in known:
                out.append(f"AUDIT {x['form']}: {i[:300]}")
                findings += 1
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
        aud = audit(dest, cul, out)
        tf, ti, tu = texts(dest, cul, keys, out)
        (dest / f"i18n_audit_{cul}.txt").write_text("\n".join(out) + "\n", encoding="utf-8")
        verdict = "PASS" if lay == aud == tf == 0 else "FAIL"
        bad += verdict == "FAIL"
        print(f"{cul:8} {verdict}: layout {lay} larger control(s)/window(s), audit {aud} new finding(s), texts {tf} too wide/long, "
              f"{ti} longer free text(s), {tu} untranslated  -> {dest.name}/i18n_audit_{cul}.txt")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
