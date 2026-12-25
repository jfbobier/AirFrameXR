#!/usr/bin/env python3
"""The window's translations (2.0.2, docs/TRANSLATING.md): tools/gui/i18n/Strings.resx is the English (the reference, compiled into AirFrameXR.exe),
Strings.<culture>.resx the translations (compiled into bin\\<culture>\\AirFrameXR.resources.dll, .NET's satellite assemblies), tools/gui/L.cs the
generated accessors (L.Key = the text in the language chosen at start, LE.Key = always the English, for what also goes to a log).

  python3 tools/gui/i18n/i18n.py gen                          # Strings.resx -> L.cs
  python3 tools/gui/i18n/i18n.py check [--culture C]          # L.cs in step; every language: no unknown key, the same {0} placeholders, the names kept
  python3 tools/gui/i18n/i18n.py verify [--base REF] [FILE..] # the English did not change: each L.Key / string.Format(L.Key, ..) put back gives REF's code
  python3 tools/gui/i18n/i18n.py export CULTURE [OUT.json]    # what a translator needs: key, English, kind, note, the current translation
  python3 tools/gui/i18n/i18n.py import CULTURE IN.json       # {key: translation} -> Strings.<culture>.resx (keys in the English order)
  python3 tools/gui/i18n/i18n.py merge                        # parts/*.json (the extraction's fragments) -> Strings.resx
  python3 tools/gui/i18n/i18n.py widths CULTURE [--all] [--keys K1,K2] [--strict] [--tsv OUT]  # (WSL + Windows) each translation against its English
                                                            # --strict: no wider and no more lines than the English wrapped at 760 px (the layout audit's SHORTEN keys)

Kinds (the resx comment, before an optional " | note"): ui = one line in a fixed place (button, tab, check box, label, column, status): the translation
must not be wider than the English; roomy = one line in a column known to have slack (a check box or radio in a settings form's control column,
which the 520-560 px notes beside it keep wide): up to 120 % of the English width; wrap = a text that wraps: no more lines than the English at the same width (and, when the English is one line,
not wider either: the label is then as wide as its text); free = a window title, a message box,
a tool tip: sized by Windows, reported only. The measurement is harness-side (tools/gui/i18n/measure.ps1, uitest --lang).
"""
import json, re, subprocess, sys
from difflib import SequenceMatcher
from pathlib import Path
import xml.etree.ElementTree as ET

HERE = Path(__file__).resolve().parent
GUI = HERE.parent
ROOT = GUI.parent.parent
RESX = HERE / "Strings.resx"
LCS = GUI / "L.cs"
CULTURES = ["zh-Hans", "fr", "es", "it", "ru", "pt"]
KINDS = ("ui", "roomy", "wrap", "free")
KEY_RE = re.compile(r"^[A-Z][A-Za-z0-9]*_[A-Za-z0-9_]+$")

# ---------------------------------------------------------------------------------------------------- resx


def read_resx(path):
    """[(key, value, comment)] in file order"""
    if not Path(path).exists():
        return []
    out = []
    for d in ET.parse(path).getroot().findall("data"):
        v = d.find("value")
        c = d.find("comment")
        out.append((d.get("name"), (v.text or "") if v is not None else "", (c.text or "") if c is not None else ""))
    return out


def _x(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\r", "&#xD;")


RESX_HEAD = """<?xml version="1.0" encoding="utf-8"?>
<root>
  <!-- AirFrameXR's window texts ({what}). Edit with any resx editor or a text editor; docs/TRANSLATING.md says how, tools/gui/i18n/i18n.py check verifies. -->
  <resheader name="resmimetype"><value>text/microsoft-resx</value></resheader>
  <resheader name="version"><value>2.0</value></resheader>
  <resheader name="reader"><value>System.Resources.ResXResourceReader, System.Windows.Forms, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089</value></resheader>
  <resheader name="writer"><value>System.Resources.ResXResourceWriter, System.Windows.Forms, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089</value></resheader>
"""


def write_resx(path, entries, what):
    lines = [RESX_HEAD.format(what=what)]
    for k, v, c in entries:
        lines.append(f'  <data name="{k}" xml:space="preserve"><value>{_x(v)}</value>' + (f"<comment>{_x(c)}</comment>" if c else "") + "</data>\n")
    lines.append("</root>\n")
    Path(path).write_text("".join(lines), encoding="utf-8", newline="\n")


def english():
    return read_resx(RESX)


def values(with_parts=True):
    v = {k: val for k, val, _ in english()}
    if with_parts:
        for k, e in parts().items():
            v[k] = e["en"]
    return v


def parts():
    out = {}
    for p in sorted(x for x in (HERE / "parts").glob("*.json") if not x.name.endswith(".old.json")):
        for e in json.loads(p.read_text(encoding="utf-8")):
            out[e["key"]] = dict(e, file=p.name)
    return out


def kind_of(comment):
    return comment.split("|")[0].strip()

# ---------------------------------------------------------------------------------------------------- C# lexer (enough to compare string literals)


ESC = {"'": "'", '"': '"', "\\": "\\", "0": "\0", "a": "\a", "b": "\b", "f": "\f", "n": "\n", "r": "\r", "t": "\t", "v": "\v"}
HEX = "0123456789abcdefABCDEF"


class Tok:
    __slots__ = ("kind", "val", "line")

    def __init__(self, kind, val, line):
        self.kind, self.val, self.line = kind, val, line

    def key(self):
        if self.kind == "interp":
            return ("interp", tuple(("t", p[1]) if p[0] == "t" else ("h", tuple(t.key() for t in p[1]), p[2], p[3]) for p in self.val))
        return (self.kind, self.val)


def _esc(s, i):
    c = s[i + 1]
    if c in ESC:
        return ESC[c], i + 2
    if c == "u":
        return chr(int(s[i + 2:i + 6], 16)), i + 6
    if c == "U":
        return chr(int(s[i + 2:i + 10], 16)), i + 10
    if c == "x":
        j = i + 2
        while j < i + 6 and j < len(s) and s[j] in HEX:
            j += 1
        return chr(int(s[i + 2:j], 16)), j
    raise ValueError(f"unknown escape \\{c}")


class Lexer:
    def __init__(self, src):
        self.s = src
        self.i = 0
        self.line = 1

    def _adv(self, j):
        self.line += self.s.count("\n", self.i, j)
        self.i = j

    def tokens(self, stop=None):
        """tokens until the end, or (stop given) until one of the stop characters at depth 0 (not consumed)"""
        s = self.s
        out = []
        depth = 0
        while self.i < len(s):
            c = s[self.i]
            if stop is not None and depth == 0 and c in stop:
                if not (c == ":" and s[self.i:self.i + 2] == "::"):
                    return out
            if c in " \t\r\n":
                self._adv(self.i + 1)
                continue
            if s.startswith("//", self.i):
                j = s.find("\n", self.i)
                self._adv(len(s) if j < 0 else j)
                continue
            if s.startswith("/*", self.i):
                j = s.find("*/", self.i + 2)
                self._adv(len(s) if j < 0 else j + 2)
                continue
            line = self.line
            if c == '"':
                out.append(Tok("str", self._regular(), line))
                continue
            if c == "@" and s.startswith('@"', self.i):
                out.append(Tok("str", self._verbatim(), line))
                continue
            if c == "$" and s.startswith('$"', self.i):
                parts = self._interp()
                if all(p[0] == "t" for p in parts):
                    out.append(Tok("str", "".join(p[1] for p in parts), line))
                else:
                    out.append(Tok("interp", parts, line))
                continue
            if c == "'":
                j = self.i + 1
                if s[j] == "\\":
                    _, j = _esc(s, j)
                else:
                    j += 1
                out.append(Tok("chr", s[self.i:j + 1], line))
                self._adv(j + 1)
                continue
            m = re.compile(r"@?[A-Za-z_][A-Za-z0-9_]*").match(s, self.i)
            if m:
                out.append(Tok("id", m.group(0).lstrip("@"), line))
                self._adv(m.end())
                continue
            m = re.compile(r"[0-9][0-9A-Za-z_.]*").match(s, self.i)
            if m:
                out.append(Tok("num", m.group(0), line))
                self._adv(m.end())
                continue
            if stop is not None:
                if c in "([{":
                    depth += 1
                elif c in ")]}":
                    depth -= 1
            out.append(Tok("p", c, line))
            self._adv(self.i + 1)
        return out

    def _regular(self):
        s = self.s
        j = self.i + 1
        buf = []
        while s[j] != '"':
            if s[j] == "\\":
                ch, j = _esc(s, j)
                buf.append(ch)
            else:
                buf.append(s[j])
                j += 1
        self._adv(j + 1)
        return "".join(buf)

    def _verbatim(self):
        s = self.s
        j = self.i + 2
        buf = []
        while True:
            if s[j] == '"':
                if s.startswith('""', j):
                    buf.append('"')
                    j += 2
                    continue
                break
            buf.append(s[j])
            j += 1
        self._adv(j + 1)
        return "".join(buf)

    def _interp(self):
        s = self.s
        self._adv(self.i + 2)
        parts = []
        buf = []
        while True:
            c = s[self.i]
            if c == '"':
                self._adv(self.i + 1)
                break
            if c == "\\":
                ch, j = _esc(s, self.i)
                buf.append(ch)
                self._adv(j)
                continue
            if s.startswith("{{", self.i) or s.startswith("}}", self.i):
                buf.append(c)
                self._adv(self.i + 2)
                continue
            if c == "{":
                if buf:
                    parts.append(("t", "".join(buf)))
                    buf = []
                self._adv(self.i + 1)
                expr = self.tokens(stop=",:}")
                align = fmt = ""
                if s[self.i] == ",":
                    j = self.i + 1
                    while s[j] not in ":}":
                        j += 1
                    align = s[self.i + 1:j].strip()
                    self._adv(j)
                if s[self.i] == ":":
                    j = s.index("}", self.i)
                    fmt = s[self.i + 1:j]
                    self._adv(j)
                self._adv(self.i + 1)   # the }
                parts.append(("h", expr, align, fmt))
                continue
            buf.append(c)
            self._adv(self.i + 1)
        if buf:
            parts.append(("t", "".join(buf)))
        return parts


def lex(src):
    return Lexer(src).tokens()

# ---------------------------------------------------------------------------------------------------- verify


FMT_HOLE = re.compile(r"\{\{|\}\}|\{(\d+)(?:,\s*(-?\d+))?(?::([^}]*))?\}|[{}]")


def format_parts(fmt, args, line):
    """a composite format string + the argument token lists -> interpolation parts (None if it does not parse)"""
    parts = []
    buf = []
    for m in FMT_HOLE.finditer(fmt):
        pass
    pos = 0
    for m in FMT_HOLE.finditer(fmt):
        buf.append(fmt[pos:m.start()])
        pos = m.end()
        t = m.group(0)
        if t == "{{":
            buf.append("{")
        elif t == "}}":
            buf.append("}")
        elif m.group(1) is not None:
            n = int(m.group(1))
            if n >= len(args):
                return None
            if "".join(buf):
                parts.append(("t", "".join(buf)))
            buf = []
            parts.append(("h", args[n], (m.group(2) or "").strip(), m.group(3) or ""))
        else:
            return None   # a lone brace
    buf.append(fmt[pos:])
    if "".join(buf):
        parts.append(("t", "".join(buf)))
    return parts


def _split_args(toks, i):
    """toks[i] is '(' : the top-level comma-separated argument token lists and the index after the matching ')'"""
    depth = 0
    args = [[]]
    j = i + 1
    while j < len(toks):
        t = toks[j]
        if t.kind == "p" and t.val in "([{":
            depth += 1
        elif t.kind == "p" and t.val in ")]}":
            if depth == 0:
                return args, j + 1
            depth -= 1
        if t.kind == "p" and t.val == "," and depth == 0:
            args.append([])
        else:
            args[-1].append(t)
        j += 1
    return args, j


def normalize(toks, vals):
    out = []
    i = 0
    n = len(toks)

    def is_lkey(j):
        return j + 2 < n and toks[j].kind == "id" and toks[j].val in ("L", "LE") and toks[j + 1].kind == "p" and toks[j + 1].val == "." \
            and toks[j + 2].kind == "id" and toks[j + 2].val in vals and not (j > 0 and toks[j - 1].kind == "p" and toks[j - 1].val == ".")

    while i < n:
        t = toks[i]
        if t.kind == "id" and t.val in ("string", "String") and i + 3 < n and toks[i + 1].val == "." and toks[i + 2].val == "Format" and toks[i + 3].val == "(":
            args, after = _split_args(toks, i + 3)
            first = args[0]
            if len(first) == 3 and is_lkey_list(first, vals):
                fparts = format_parts(vals[first[2].val], [normalize(a, vals) for a in args[1:]], t.line)
                if fparts is not None:
                    out.append(Tok("interp", fparts, t.line) if any(p[0] == "h" for p in fparts) else Tok("str", "".join(p[1] for p in fparts), t.line))
                    i = after
                    continue
        if is_lkey(i):
            out.append(Tok("str", vals[toks[i + 2].val], t.line))
            i += 3
            continue
        if t.kind == "interp":
            out.append(Tok("interp", [p if p[0] == "t" else ("h", normalize(p[1], vals), p[2], p[3]) for p in t.val], t.line))
            i += 1
            continue
        out.append(t)
        i += 1
    # adjacent text parts of an interpolation are one text
    for k, t in enumerate(out):
        if t.kind == "interp":
            merged = []
            for p in t.val:
                if p[0] == "t" and merged and merged[-1][0] == "t":
                    merged[-1] = ("t", merged[-1][1] + p[1])
                else:
                    merged.append(p)
            out[k] = Tok("interp", merged, t.line)
    return out


def is_lkey_list(toks, vals):
    return toks[0].kind == "id" and toks[0].val in ("L", "LE") and toks[1].val == "." and toks[2].kind == "id" and toks[2].val in vals


def verify_file(path, base, vals, show=True):
    rel = Path(path).resolve().relative_to(ROOT).as_posix()
    try:
        old = subprocess.run(["git", "show", f"{base}:{rel}"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    except subprocess.CalledProcessError:
        print(f"{rel}: not in {base} (new file), skipped")
        return 0
    new = Path(path).read_text(encoding="utf-8-sig")
    a = normalize(lex(old), vals)
    b = normalize(lex(new), vals)
    ak = [t.key() for t in a]
    bk = [t.key() for t in b]
    if ak == bk:
        if show:
            print(f"{rel}: OK (the English is {base}'s)")
        return 0
    sm = SequenceMatcher(None, ak, bk, autojunk=False)
    oldl = old.splitlines()
    newl = new.splitlines()
    diffs = [op for op in sm.get_opcodes() if op[0] != "equal"]
    print(f"{rel}: {len(diffs)} difference(s) from {base} once the texts are put back")
    for tag, i1, i2, j1, j2 in diffs:
        la = (a[i1].line if i1 < len(a) else a[-1].line, a[max(i1, i2 - 1)].line if i2 > i1 else None)
        lb = (b[j1].line if j1 < len(b) else b[-1].line, b[max(j1, j2 - 1)].line if j2 > j1 else None)
        print(f"  {tag}: {base} line {la[0]}" + (f"-{la[1]}" if la[1] and la[1] != la[0] else "") + f" / now line {lb[0]}" + (f"-{lb[1]}" if lb[1] and lb[1] != lb[0] else ""))
        if show:
            for ln in range(la[0], (la[1] or la[0]) + 1):
                if 0 < ln <= len(oldl):
                    print(f"    - {oldl[ln - 1].strip()[:220]}")
            for ln in range(lb[0], (lb[1] or lb[0]) + 1):
                if 0 < ln <= len(newl):
                    print(f"    + {newl[ln - 1].strip()[:220]}")
    return len(diffs)

# ---------------------------------------------------------------------------------------------------- generate, check


def gen_lcs():
    keys = [k for k, _, _ in english()]
    body = ["// Generated by tools/gui/i18n/i18n.py gen from tools/gui/i18n/Strings.resx: do not edit (i18n.py check fails when it is out of step).",
            "// L.Key = the text in the language chosen at start (Lang.cs), LE.Key = always the English (for what also goes to a log).",
            "namespace AirFrameXR",
            "{",
            "    static class L",
            "    {"]
    body += [f'        public static string {k} => Lang.Text("{k}");' for k in keys]
    body += ["    }", "", "    static class LE", "    {"]
    body += [f'        public static string {k} => Lang.English("{k}");' for k in keys]
    body += ["    }", "}", ""]
    return "\n".join(body)


PLACE = re.compile(r"\{\d+(?:,\s*-?\d+)?(?::[^}]*)?\}")
# what a translation keeps as is: file names, settings keys, product and protocol names
KEEP = re.compile(r"[\w\\./-]*\.(?:json|exe|log|dll|txt|csv|bat|ps1|jsonl)\b|\b[a-z]+(?:_[a-z0-9]+)+\b|\b[a-z]{2,}\.[a-z_]{2,}(?:\.[a-z_]+)*\b|"
                  r"AirFrameXR|NVENC|NVIDIA|ALVR|UEVR|OpenXR|OpenVR|OpenComposite|SteamVR|VB-CABLE|Vision Pro|Quest|RTX|HEVC|DLSS|RIFE")


def check(only=None):
    eng = english()
    ev = {k: v for k, v, _ in eng}
    ec = {k: c for k, _, c in eng}
    problems = 0
    warn = 0
    gen = gen_lcs()
    if not LCS.exists() or LCS.read_text(encoding="utf-8") != gen:
        print("FAIL L.cs is out of step with Strings.resx: run i18n.py gen")
        problems += 1
    for k, v, c in eng:
        if not KEY_RE.match(k):
            print(f"FAIL key {k}: not Prefix_Name")
            problems += 1
        if kind_of(c) not in KINDS:
            print(f"FAIL key {k}: kind '{c}' is not one of {KINDS}")
            problems += 1
    for cul in CULTURES:
        if only and cul != only:
            continue
        p = HERE / f"Strings.{cul}.resx"
        tr = read_resx(p)
        if not tr:
            print(f"WARN {cul}: no translation yet ({p.name})")
            warn += 1
            continue
        tv = {k: v for k, v, _ in tr}
        unknown = [k for k in tv if k not in ev]
        missing = [k for k in ev if k not in tv and "[en]" not in ec[k]]   # [en] in the comment: always shown in English, never translated
        for k in unknown:
            print(f"FAIL {cul} {k}: not an English key")
            problems += 1
        if missing:
            print(f"WARN {cul}: {len(missing)} of {len(ev)} texts not translated (English shown): {', '.join(missing[:8])}{' ...' if len(missing) > 8 else ''}")
            warn += 1
        for k, v in tv.items():
            if k not in ev:
                continue
            e = ev[k]
            if sorted(PLACE.findall(e)) != sorted(PLACE.findall(v)):
                print(f"FAIL {cul} {k}: placeholders {sorted(PLACE.findall(v))} != English {sorted(PLACE.findall(e))}")
                problems += 1
            if PLACE.search(e) and format_parts(v, [[]] * 20, 0) is None:
                print(f"FAIL {cul} {k}: not a valid format string (a lone {{ or }}): {v!r}")
                problems += 1
            if "|" in e and "*." in e:   # a file dialog filter ("Name (*.json)|*.json|..."): the same pipes and patterns, or the dialog throws
                ep, vp = e.split("|"), v.split("|")
                if len(ep) != len(vp) or ep[1::2] != vp[1::2]:
                    print(f"FAIL {cul} {k}: a file filter must keep its | and patterns {ep[1::2]}: {v!r}")
                    problems += 1
            for tok in set(KEEP.findall(e)):
                if tok not in v:
                    print(f"WARN {cul} {k}: '{tok}' is not kept as is")
                    warn += 1
            if e.endswith((" ", "\n")) != v.endswith((" ", "\n")) or e.startswith(" ") != v.startswith(" "):
                print(f"WARN {cul} {k}: leading/trailing space differs from the English")
                warn += 1
            if e.count("\n") != v.count("\n"):
                print(f"WARN {cul} {k}: {v.count(chr(10))} line breaks, English {e.count(chr(10))}")
                warn += 1
    print(f"i18n check: {len(ev)} texts, {problems} failure(s), {warn} warning(s)")
    return 1 if problems else 0


def merge():
    ps = parts()
    eng = english()
    have = {k: (v, c) for k, v, c in eng}
    out = list(eng)
    bad = 0
    for k, e in ps.items():
        if not KEY_RE.match(k):
            print(f"FAIL {e['file']}: key {k} is not Prefix_Name")
            bad += 1
        if e.get("kind") not in KINDS:
            print(f"FAIL {e['file']}: key {k} kind {e.get('kind')!r}")
            bad += 1
        c = e["kind"] + (" | " + e["note"] if e.get("note") else "")
        if k in have:
            if have[k][0] != e["en"]:
                print(f"FAIL {e['file']}: key {k} already exists with another English text")
                bad += 1
            continue
        out.append((k, e["en"], c))
        have[k] = (e["en"], c)
    if bad:
        return 1
    write_resx(RESX, out, "English, the reference")
    print(f"merge: {len(out)} texts in {RESX.name}")
    return 0


def win_temp():
    users = Path("/mnt/c/Users")
    for u in sorted(users.iterdir()) if users.exists() else []:
        if u.name.lower() in ("public", "default", "default user", "all users") or not (u / "AppData/Local/Temp").is_dir():
            continue
        return u / "AppData/Local/Temp"
    raise SystemExit("widths: no Windows temp folder under /mnt/c/Users (WSL with Windows only)")


def measure(rows, tag):
    """rows [(id, text)] -> {id: (width, lines520, lines760)} through measure.ps1 (Windows PowerShell via WSL interop)"""
    d = win_temp() / f"airframexr_i18n_{tag}"
    d.mkdir(parents=True, exist_ok=True)
    (d / "in.json").write_text(json.dumps([{"k": k, "t": t} for k, t in rows], ensure_ascii=False), encoding="utf-8")
    wp = lambda p: subprocess.run(["wslpath", "-w", str(p)], capture_output=True, text=True).stdout.strip()
    r = subprocess.run(["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", wp(HERE / "measure.ps1"), "-In", wp(d / "in.json"), "-Out", wp(d / "out.tsv")],
                       cwd=str(d), capture_output=True, text=True)
    if not (d / "out.tsv").exists():
        raise SystemExit("widths: measure.ps1 failed: " + (r.stdout + r.stderr)[-800:])
    out = {}
    for line in (d / "out.tsv").read_text(encoding="utf-8").splitlines():
        p = line.split("\t")
        if len(p) == 5:
            out[p[0]] = (int(p[1]), int(p[2]), int(p[3]), int(p[4]))
    (d / "out.tsv").unlink()
    return out


def strict_verdict(e, t):
    """where the layout has no room (the layout audit's SHORTEN list): no more lines and no wider than the English, wrapped at 760 px"""
    if t[2] > e[2] or t[3] > e[3]:
        return "FAIL", f"strict: {t[3]}px x {t[2]} line(s) > English {e[3]}px x {e[2]} (wrapped at 760 px)"
    return "OK", f"strict: {t[3]}px x {t[2]} / English {e[3]}px x {e[2]}"


def verdict(kind, e, t):
    """English and translation measures -> (status, detail): FAIL = wider (ui) or more lines (wrap) than the English"""
    if kind == "ui" and t[0] > e[0]:
        return "FAIL", f"{t[0]}px > English {e[0]}px (+{t[0] - e[0]})"
    if kind == "roomy" and t[0] > 1.2 * e[0]:
        return "FAIL", f"{t[0]}px > 120 % of English {e[0]}px ({100 * t[0] / e[0]:.0f} %)"
    if kind == "wrap" and (t[1] > e[1] or t[2] > e[2]):
        return "FAIL", f"lines {t[1]}/{t[2]} > English {e[1]}/{e[2]} (at 520/760 px)"
    if kind == "wrap" and e[2] <= 1 and t[0] > e[0]:   # one line in English: the label is as wide as its text, so the width counts too
        return "INFO", f"one line, wider: {t[0]}px > English {e[0]}px (+{t[0] - e[0]}): fine where the label has room (the layout audit says where it has not)"
    if kind == "free" and t[0] > e[0] * 1.15 and t[2] > e[2]:
        return "INFO", f"{t[0]}px vs English {e[0]}px, {t[2]} lines vs {e[2]} (sized by Windows)"
    return "OK", f"{t[0]}px / English {e[0]}px"


def widths(cul, show_all=False, keys=None, tsv=None, strict=False):
    eng = english()
    tv = {k: v for k, v, _ in read_resx(HERE / f"Strings.{cul}.resx")}
    todo = [(k, v, kind_of(c)) for k, v, c in eng if k in tv and (keys is None or k in keys)]
    m = measure([(k + "|en", v) for k, v, _ in todo] + [(k + "|tr", tv[k]) for k, _, _ in todo], cul)
    fails = infos = 0
    lines = []
    for k, v, kind in todo:
        st, det = strict_verdict(m[k + "|en"], m[k + "|tr"]) if strict else verdict(kind, m[k + "|en"], m[k + "|tr"])
        fails += st == "FAIL"
        infos += st == "INFO"
        lines.append((k, kind, st, det, v, tv[k]))
        if st == "FAIL" or show_all or (st == "INFO" and keys):
            print(f"{st} {k} [{kind}] {det}\n    en: {v[:160]!r}\n    {cul}: {tv[k][:160]!r}")
    if tsv:
        Path(tsv).write_text("".join(f"{k}\t{kind}\t{st}\t{det}\n" for k, kind, st, det, _, _ in lines), encoding="utf-8")
    print(f"widths {cul}: {len(todo)} translated texts measured, {fails} too wide/long (ui/wrap), {infos} notably longer free texts")
    return 1 if fails else 0


def main(argv):
    if not argv:
        print(__doc__)
        return 2
    cmd = argv[0]
    if cmd == "gen":
        LCS.write_text(gen_lcs(), encoding="utf-8", newline="\n")
        print(f"gen: {LCS.relative_to(ROOT)} ({len(english())} texts)")
        return 0
    if cmd == "check":
        return check(argv[argv.index("--culture") + 1] if "--culture" in argv else None)
    if cmd == "merge":
        return merge()
    if cmd == "verify":
        base = "HEAD"
        rest = argv[1:]
        if rest[:1] == ["--base"]:
            base = rest[1]
            rest = rest[2:]
        files = rest or [str(p) for p in sorted(GUI.glob("*.cs")) if p.name not in ("L.cs", "Lang.cs")]
        vals = values()
        total = sum(verify_file(f, base, vals, show=True) for f in files)
        print(f"verify: {total} difference(s) in {len(files)} file(s)")
        return 1 if total else 0
    if cmd == "export":
        cul = argv[1]
        tv = {k: v for k, v, _ in read_resx(HERE / f"Strings.{cul}.resx")}
        rows = [{"key": k, "en": v, "kind": kind_of(c), "note": c.split("|", 1)[1].strip() if "|" in c else "", "tr": tv.get(k, "")} for k, v, c in english()]
        text = json.dumps(rows, ensure_ascii=False, indent=1)
        if len(argv) > 2:
            Path(argv[2]).write_text(text, encoding="utf-8")
        else:
            print(text)
        return 0
    if cmd == "import":
        cul, src = argv[1], argv[2]
        tr = json.loads(Path(src).read_text(encoding="utf-8"))
        if isinstance(tr, list):
            tr = {r["key"]: r["tr"] for r in tr if r.get("tr")}
        old = {k: v for k, v, _ in read_resx(HERE / f"Strings.{cul}.resx")}
        old.update({k: v for k, v in tr.items() if v})
        entries = [(k, old[k], "") for k, _, _ in english() if k in old]
        names = {"zh-Hans": "Chinese, Simplified", "fr": "French", "es": "Spanish", "it": "Italian", "ru": "Russian", "pt": "Portuguese, Brazilian wording"}
        write_resx(HERE / f"Strings.{cul}.resx", entries, names.get(cul, cul))
        print(f"import: {len(entries)} texts in Strings.{cul}.resx")
        return 0
    if cmd == "widths":
        cul = argv[1]
        keys = None
        tsv = None
        if "--keys" in argv:
            keys = set(argv[argv.index("--keys") + 1].split(","))
        if "--tsv" in argv:
            tsv = argv[argv.index("--tsv") + 1]
        return widths(cul, "--all" in argv, keys, tsv, "--strict" in argv)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
