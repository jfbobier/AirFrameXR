// The window's language (2.0.2, docs/TRANSLATING.md). English is the texts of i18n/Strings.resx compiled into AirFrameXR.exe; a translation is .NET's own
// satellite assembly, bin\<culture>\AirFrameXR.resources.dll (AirFrameXR.exe.config's probing path), read by the same ResourceManager. Chosen once at start,
// before any window: config\airframexr.json system.ui_language (a key of the windows' own section, the host does not read it), or `--lang <code>` for a
// screenshot. Only our texts change: the thread's culture is left alone, so numbers, units, Windows' own dialogs, exception messages, the logs and the
// .json files are what they were.
using System;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Resources;
using System.Windows.Forms;

[assembly: NeutralResourcesLanguage("en")]           // English is in the exe: no satellite is looked for when English is chosen
[assembly: SatelliteContractVersion("1.0.0.0")]      // the satellites' version, whatever the exe's (build_gui.ps1 stamps them 1.0.0.0)

namespace AirFrameXR
{
    public static class Lang
    {
        public sealed class Language { public string Code, Name, English; }

        /// the Settings list, each language by its own name (never translated: a person looks for their own)
        public static readonly Language[] All =
        {
            new Language { Code = "en", Name = "English", English = "English" },
            new Language { Code = "es", Name = "Español", English = "Spanish" },
            new Language { Code = "fr", Name = "Français", English = "French" },
            new Language { Code = "it", Name = "Italiano", English = "Italian" },
            new Language { Code = "pt", Name = "Português", English = "Portuguese" },
            new Language { Code = "ru", Name = "Русский", English = "Russian" },
            new Language { Code = "zh-Hans", Name = "简体中文", English = "Chinese (Simplified)" },
        };

        static readonly ResourceManager Rm = new ResourceManager("AirFrameXR.i18n.Strings", typeof(Lang).Assembly);
        static CultureInfo ui = CultureInfo.GetCultureInfo("en");

        /// the language in use ("en" until Apply)
        public static string Current { get; private set; } = "en";
        /// `--lang` was given: this run's language, nothing asked, nothing saved
        static bool fromArgs;

        /// InEnglish's override, for its thread only
        [ThreadStatic] static CultureInfo forced;

        /// a text in the language in use (L.Key); a key the resources lack shows as itself rather than failing
        public static string Text(string key) => Rm.GetString(key, forced ?? ui) ?? key;

        /// InEnglish is building its English copy on this thread
        public static bool ForcedEnglish => forced != null;

        /// `make` with every L.Key in English, on this thread only: what is shown and also logged is built twice, the English copy goes to the log
        public static T InEnglish<T>(Func<T> make)
        {
            var was = forced;
            forced = CultureInfo.InvariantCulture;
            try { return make(); } finally { forced = was; }
        }
        /// a text in English whatever the language (LE.Key: what also goes to a log)
        public static string English(string key) => Rm.GetString(key, CultureInfo.InvariantCulture) ?? key;
        /// a text in a given language (the first start asks in the language Windows shows)
        public static string In(string code, string key) => Rm.GetString(key, CultureInfo.GetCultureInfo(code)) ?? key;

        public static bool Known(string code) => code != null && All.Any(l => l.Code == code);
        public static Language Of(string code) => All.FirstOrDefault(l => l.Code == code) ?? All[0];

        public static void Apply(string code)
        {
            if (!Known(code)) code = "en";
            Current = code;
            ui = CultureInfo.GetCultureInfo(code);
        }

        /// what config\airframexr.json says (null = not chosen yet)
        public static string Saved()
        {
            try { var s = new AppSettings().UiLanguage; return Known(s) ? s : null; } catch { return null; }
        }

        public static void Save(string code)
        {
            try { AppSettings.Update(st => st.UiLanguage = code); Log.Write("INFO", "window language: " + code + " (saved)"); }
            catch (Exception e) { Log.Write("WARN", "the window language could not be saved: " + e.Message); }
        }

        /// The start of AirFrameXR.exe, before any window or message: `--lang <code>` (a screenshot, not saved), else the saved choice, else English.
        public static void Start(string[] args)
        {
            var i = Array.IndexOf(args, "--lang");
            if (i >= 0 && i + 1 < args.Length && Known(args[i + 1])) { fromArgs = true; Apply(args[i + 1]); return; }
            Apply(Saved() ?? "en");
        }

        /// The language Windows shows, when it is one of ours and not English. Simplified Chinese only: a Windows in Traditional Chinese is not asked
        /// (Settings still lists Simplified Chinese).
        public static string Proposal(CultureInfo windows)
        {
            for (var c = windows; c != null && !string.IsNullOrEmpty(c.Name); c = c.Parent)
            {
                if (c.Name == "zh-Hans" || c.Name == "zh-CHS") return "zh-Hans";
                if (c.Name == "zh-Hant" || c.Name == "zh-CHT") return null;
            }
            var two = windows?.TwoLetterISOLanguageName;
            return new[] { "fr", "es", "it", "ru", "pt" }.Contains(two) ? two : null;
        }

        /// The first start of the main window (not a test): no language chosen yet and Windows shows one of ours: ask once, in that language and in English.
        /// The answer is saved (closing the question = English) and applies at once: no window exists yet.
        public static void AskOnce(bool testing)
        {
            if (testing || fromArgs || Saved() != null) return;
            var code = Proposal(CultureInfo.CurrentUICulture);
            if (code == null) return;
            string chosen;
            using (var f = new LanguageForm(code)) { f.ShowDialog(); chosen = f.Chosen ?? "en"; }
            Save(chosen);
            Apply(chosen);
        }
    }

    /// The first start's question: in the language Windows shows, then the same in English, and two buttons: that language, English.
    public class LanguageForm : DpiForm
    {
        public string Chosen { get; private set; }

        public LanguageForm(string code)
        {
            var lang = Lang.Of(code);
            Text = "AirFrameXR"; Font = Ui.Body; Icon = Ui.AppIcon(); BackColor = Color.White;
            FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = false; MinimizeBox = false; StartPosition = FormStartPosition.CenterScreen;
            var col = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Padding = new Padding(14) };
            col.Controls.Add(new Label { Text = Lang.In(code, "Lang_Ask"), AutoSize = true, Font = Ui.Big, MaximumSize = new Size(520, 0) });
            col.Controls.Add(new Label { Text = Lang.In(code, "Lang_AskNote"), AutoSize = true, MaximumSize = new Size(520, 0), Margin = new Padding(3, 6, 3, 6) });
            col.Controls.Add(new Label { Text = string.Format(LE.Lang_AskEnglish, lang.English), AutoSize = true, ForeColor = Color.DimGray, MaximumSize = new Size(520, 0), Margin = new Padding(3, 8, 3, 6) });
            var row = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 8, 0, 0) };
            var yes = new Button { Text = lang.Name, AutoSize = true, Font = Ui.Bold, MinimumSize = new Size(120, 30) };
            var en = new Button { Text = "English", AutoSize = true, MinimumSize = new Size(120, 30) };
            yes.Click += (s, e) => { Chosen = code; Close(); };
            en.Click += (s, e) => { Chosen = "en"; Close(); };
            row.Controls.Add(yes); row.Controls.Add(en);
            col.Controls.Add(row);
            AcceptButton = yes;
            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            col.Dock = DockStyle.None; col.Location = Point.Empty;
            scroller.Controls.Add(col);
            Controls.Add(scroller);
            Ui.AutoFitWindow(this, null, col);
        }
    }
}
