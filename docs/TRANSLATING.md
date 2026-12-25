# Translating the window (2.0.2)

AirFrameXR's window (`AirFrameXR.exe`, C# WinForms on .NET Framework 4.8) is in English, Simplified Chinese, French, Spanish, Italian, Russian and
Portuguese (Brazilian wording). Only the window's texts are translated: numbers, units, the logs, the `.json` files, Windows' own dialogs and the
headset app stay as they are.

## How it works

- **The texts:** `tools/gui/i18n/Strings.resx` holds every English text (the reference); `Strings.<culture>.resx` holds a translation
  (`zh-Hans`, `fr`, `es`, `it`, `ru`, `pt`). Each entry has a key (`Wizard_PairHeadset`), the text, and a comment: the kind (below) and a note.
- **The code** reads `L.Key` (the text in the chosen language) or `LE.Key` (always English, for what also goes to a log). `tools/gui/L.cs` is
  generated from `Strings.resx` by `python3 tools/gui/i18n/i18n.py gen`; never edit it by hand.
- **The build** (`tools/remote/build_gui.ps1`, `tools/wsl/check_gui.sh`, `harness/uibuild.py`) turns the resx files into .NET resources with
  .NET's own classes (`tools/remote/i18n_resources.ps1`, no SDK tool): the English is embedded in `AirFrameXR.exe`, each translation becomes a
  satellite assembly `bin\<culture>\AirFrameXR.resources.dll`, found through `AirFrameXR.exe.config` (`<probing privatePath="bin"/>`).
  A missing satellite shows English.
- **The choice** is `system.ui_language` in `config\airframexr.json` (`en`, `zh-Hans`, `fr`, `es`, `it`, `ru`, `pt`; the windows' own section,
  the host does not read it). Read once at start (`tools/gui/Lang.cs`); changing it in Settings, System, Language takes effect at the next start.
  `AirFrameXR.exe --lang <code>` shows one run in a language without saving it (screenshots).
- **The first start:** when no language is saved and Windows' display language is one of the six (Simplified Chinese only: a Windows in
  Traditional Chinese is not asked), a small window asks once, in that language and in English. Closing it keeps English. A personal bundle
  whose `airframexr.json` sets `system.ui_language` is never asked.
- The thread's culture is not changed: number formats, exception messages and everything written to files stay what they were before 2.0.2.

## The length rule

The window must look the same in every language (owner, 2026-12-12). Each text's kind says how it is measured, in pixels with the window's font:

| kind | where | rule |
|---|---|---|
| `ui` | one line in a fixed place: button, tab, check box, label, list column, status line, chart label | not wider than the English |
| `roomy` | one line in a column known to have slack: a check box or radio in a settings form's control column, which the 520-560 px notes in the same column keep wide (owner, 2026-12-25) | at most 120 % of the English width |
| `wrap` | a text that wraps (`Ui.Line`, a label with a maximum width) | not more lines than the English, at 520 and 760 px |
| `free` | window title, message box, tool tip | sized by Windows; reported when much longer |

When the natural word is too wide: the shorter word gamers use (often the English loanword), a shorter construction, then a standard
abbreviation. `tools/gui/i18n/GLOSSARY.md` has the terms and the style of each language.

The rule is the target; the gate is the window: no page may have anything cut off, clipped or overlapping that its English page does not
have (`harness/i18n_audit.py`, `harness/ui_matrix.py`). Some short labels stay a few pixels wider than their English where the control has
room (a button wider than its text, a list column): a Chinese two-character word is wider than "ok", a French "Fermer" wider than "Close".
Where a page has no room (the Settings table, the wizard's pages, the header's tabs), `i18n.py widths <culture> --keys ... --strict` checks the
audit's SHORTEN list: no wider and no more lines than the English, wrapped at 760 px.

## Changing or adding a text

1. In the code, use `L.Prefix_Name` (or `string.Format(L.Prefix_Name, a, b)` for a text with `{0}` `{1}`); add the entry to `Strings.resx`
   with its kind (`ui`, `roomy`, `wrap`, `free`) and a note saying what each `{n}` is.
2. `python3 tools/gui/i18n/i18n.py gen` (L.cs), then translate the new key in each `Strings.<culture>.resx` (until then that language shows
   the English for it).
3. `python3 tools/gui/i18n/i18n.py check`: placeholders, valid format strings, kept names, line breaks, no unknown key.

## Translating or fixing a language

    python3 tools/gui/i18n/i18n.py export fr fr.json      # key, English, kind, note, current translation
    python3 tools/gui/i18n/i18n.py import fr fr.json      # {key: text} or the export with "tr" filled
    python3 tools/gui/i18n/i18n.py widths fr              # WSL + Windows: each translation against its English, with the window's font
    python3 tools/gui/i18n/i18n.py check --culture fr

Any resx editor works on the files directly as well. Keep `{0}` placeholders, line breaks, leading and trailing spaces, product names, file and
settings names, key names and units exactly.

## Contributing

Better wording or a new language is welcome (README, "Languages"): a pull request on `tools/gui/i18n/Strings.<culture>.resx`, or the edited
`.resx` file (it is XML) attached to an issue. Any XML or resx editor works: change only the text inside `<value>`, keep the `name`.

**Adding a language** (a maintainer's part, after the file arrives): `Strings.<culture>.resx` beside the others (the .NET culture name: `de`,
`ja`, `ko`, `pt-PT` for a European Portuguese next to the Brazilian `pt`...); the language in `Lang.All` (`tools/gui/Lang.cs`, by its own name)
and, if Windows should offer it at the first start, in `Lang.Proposal`; the culture in `CULTURES` (`tools/gui/i18n/i18n.py`) and in the
package's missing-file check (`tools/remote/package.ps1`). The build makes its satellite assembly by itself. Then `i18n.py check`, `i18n.py
widths`, and the checks below.

## Checking the window

- `tools/wsl/i18n_lab.sh [culture ...]` (this PC's Windows side, nothing streams): builds the window and uitest with every language, renders
  every window and page in English and in each language, measures every text, checks that each satellite loads, then runs
  `harness/i18n_audit.py`: a control or window larger than in English, a new layout finding (clipped, cut off), a `ui` text wider or a `wrap`
  text with more lines than the English. Results in `harness/results/i18n/<time>/` (PNGs to look at, `i18n_audit_<culture>.txt`).
- `harness/ui_matrix.py` (on the builder): every window in English at every resolution and scale, then each translation at 1080p 100 %
  (`--langs`): because no translated text is wider than its English, one case per language is enough; a finding the English page does not
  have fails that language.
- `uitest --lang-selftest`: each satellite loads, English stays English, the first start asks for the right language per Windows language.
- `i18n.py verify --base <ref>` proves that moving texts into resources left the English unchanged: it puts each `L.Key` back as the literal
  it stands for and compares the code with `<ref>` token by token.
- The lab's own selectors read English texts: uitest runs in English unless `--lang` is given.
