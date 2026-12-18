// uitest.exe (harness/ui_matrix.py): builds every window, dialog and wizard page of the GUI, pretends the display is each of a list of
// resolutions at a Windows scale, and audits the layout: does the window fit the work area, is any control clipped by its parent, do siblings
// overlap, is text cut off (buttons, labels, list headers and cells). Writes a PNG per case and results.json. Not shipped.
//
//   uitest.exe --out <dir> [--matrix 1920x1080@100,1920x1080@125,...] [--only <form name>]
//
// Emulation: the forms are built and shown (off screen) at the real display's dpi, which is what the framework scales them to; then everything
// is scaled by target/real (sizes, margins, fonts) and re-laid out. List columns are not scaled by the framework: the code gives them through
// Ui.Col, which follows Ui.DpiOverride, so a column that was left in raw pixels shows up as cut-off text. Close to the real thing, not the real
// thing: real Windows lays out from scratch at the new dpi; a final look on a real display at each scale is still worth it.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Windows.Forms;
using J = AirFrameXR.Json;   // inside UiTest, `Json` is the matrix's result list

namespace AirFrameXR
{
    /// The suggestions panel on its own, fed with fixture metrics and the fixture logs (what the results page shows below the verdict).
    class AdviceHost : DpiForm
    {
        public AdviceHost()
        {
            Text = "AirFrameXR - suggestions"; Font = Ui.Body; BackColor = Color.White; Icon = Ui.AppIcon();
            var res = new Results { EncodeP95 = 9.0, SceneRan = true, HeadSamplesPerS = 60, HeadGapP95Ms = 22, SameTsPct = 9 };
            var panel = Advice.Panel(Advice.From(res, new Handshake { Rates = new List<double> { 90, 100 } }, 90, true, LogFacts.Read(Paths.Logs, Games.Dir), null));
            var col = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Padding = new Padding(14) };
            col.Controls.Add(panel);
            col.Dock = DockStyle.None; col.Location = Point.Empty;
            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            scroller.Controls.Add(col); Controls.Add(scroller);
            Ui.AutoFitWindow(this, null, col);
        }
    }

    /// The launcher's FOV card on its own, with a pretend headset box and the harness's own profile file (ui_matrix cases and the self-tests).
    class FovPanelTestForm : DpiForm
    {
        public readonly FovRestrictionPanel Panel;
        public FovPanelTestForm(double[] client, bool tick, int[] eye, bool fit, string store)
        {
            Text = "AirFrameXR \u2013 FOV restriction (test)"; Font = Ui.Body; BackColor = Color.White; StartPosition = FormStartPosition.CenterScreen;
            Padding = new Padding(12); Width = 760; Height = 600;
            Ui.FitToWorkArea(this);
            Panel = new FovRestrictionPanel(client, tick, eye, fit, store) { Dock = DockStyle.Top };
            Controls.Add(Panel);
            Ui.ScreenshotWhenShown(this, 1200);
        }
    }

    static class UiTest
    {
        class Case { public string Name; public Func<Form> Make; public Action<Form> Prepare; }
        static readonly List<string> Json = new List<string>();

        /// the window's streamer page (2.0: the streamer is a page of AirFrameXR.exe)
        static StreamerPage S(Form f) => ((MainForm)f).Streamer;

        static IEnumerable<Case> Cases()
        {
            yield return new Case { Name = "streamer", Make = () => new MainForm(null), Prepare = f => S(f).ApplyDemoState() };
            yield return new Case { Name = "streamer-clean", Make = () => new MainForm(null), Prepare = f => S(f).ApplyDemoState(false) };
            yield return new Case { Name = "streamer-empty", Make = () => new MainForm(null) };
            yield return new Case { Name = "streamer-guard", Make = () => new MainForm(null), Prepare = f => { S(f).ApplyDemoState(false); S(f).DemoGuard(); } };   // the VR guard panel with findings
            yield return new Case { Name = "streamer-avp-auto", Make = () => new MainForm(null), Prepare = f => S(f).ApplyDemoState(false) };   // the fixture config has no height set: a Vision Pro starts on Auto
            yield return new Case { Name = "streamer-quest", Make = () => new MainForm(null), Prepare = f => { S(f).ApplyDemoState(false); S(f).HostEvent("client_connected", new Dictionary<string, object> { { "name", "Meta Quest 3" }, { "ip", "192.168.1.60" } }); } };
            yield return new Case { Name = "streamer-debug-on", Make = () => new MainForm(null), Prepare = f => { S(f).ApplyDemoState(true); S(f).DemoDebugOn(); } };
            yield return new Case { Name = "streamer-headset-seen", Make = () => new MainForm(null), Prepare = f => { S(f).ApplyDemoState(false); S(f).HostEvent("client_disconnected", new Dictionary<string, object>()); S(f).HostEvent("headset_seen", new Dictionary<string, object> { { "hostname", "1234.client.alvr" }, { "ip", "192.168.1.50" } }); } };
            yield return new Case { Name = "streamer-headset-lost", Make = () => new MainForm(null), Prepare = f => { S(f).ApplyDemoState(false); S(f).HostEvent("client_disconnected", new Dictionary<string, object>()); } };
            yield return new Case { Name = "advanced-switches", Make = () => new MainForm(null, MainForm.Tab.Advanced), Prepare = f => S(f).ApplyDemoState(false) };   // the demo footer (the README)
            // 2.0.7: a GPU before the RTX 40 series (a stand-in system check answer, Ampere): the synthesis list holds edge only, greyed, with the note under it
            yield return new Case { Name = "advanced-switches-rtx30", Make = () => { SystemCheck.ForTest(new Dictionary<string, object> { ["gpu"] = new Dictionary<string, object> { ["arch"] = 7, ["arch_name"] = "Ampere" } }); return new MainForm(null, MainForm.Tab.Advanced); },
                                    Prepare = f =>
                                    {
                                        S(f).ApplyDemoState(false); SystemCheck.ForTest(null);
                                        // what the case is for (a wrong state fails the render: "crashed"); the picture needs a tall screen to show the row (--matrix 1920x3000@100)
                                        var co = Descend(f).OfType<ComboBox>().FirstOrDefault(c => c.AccessibleName == L.Advanced_Synthesis);
                                        if (co == null || co.Enabled || co.Items.Count != 1 || (string)co.Items[0] != "edge" || (string)co.SelectedItem != "edge")
                                            throw new Exception("the synthesis list on a GPU before the RTX 40 series: want edge only, selected, greyed");
                                        if (!Descend(f).OfType<Label>().Any(l => l.Text.Contains(L.Advanced_SynthesisNeedsRtx40.Trim())))
                                            throw new Exception("the synthesis explanation lacks the RTX 40 note");
                                    } };
            var avpBox = new[] { 1.045, 0.800, 0.759, 0.871 };   // the AirFrameXR client's declared box
            yield return new Case { Name = "fov-panel-off", Make = () => new FovPanelTestForm(avpBox, false, new[] { 3552, 3200 }, false, FovManagerForm.DemoStore()) };
            yield return new Case { Name = "fov-panel-on", Make = () => new FovPanelTestForm(avpBox, true, new[] { 3552, 3200 }, false, FovManagerForm.DemoStore()) };
            yield return new Case { Name = "fov-panel-spend-on", Make = () => new FovPanelTestForm(new[] { 1.7879, 1.0207, 1.2196, 1.0207 }, true, new[] { 2720, 2144 }, false, FovManagerForm.DemoStore()), Prepare = f => ((FovPanelTestForm)f).Panel.SpendForTest(100, false) };
            yield return new Case { Name = "fov-panel-supersample", Make = () => new FovPanelTestForm(new[] { 1.7879, 1.0207, 1.2196, 1.0207 }, true, new[] { 2720, 2144 }, false, FovManagerForm.DemoStore()), Prepare = f => ((FovPanelTestForm)f).Panel.SpendForTest(130, true) };
            yield return new Case { Name = "fov-panel-spend", Make = () => new FovPanelTestForm(new[] { 1.7879, 1.0207, 1.2196, 1.0207 }, true, new[] { 2720, 2144 }, false, FovManagerForm.DemoStore()) };
            yield return new Case { Name = "fov-panel-fit", Make = () => new FovPanelTestForm(avpBox, true, new[] { 3552, 3200 }, true, FovManagerForm.DemoStore()) };
            yield return new Case { Name = "fov-panel-sharper", Make = () => new FovPanelTestForm(new[] { 1.4327, 0.8174, 0.9280, 0.7766 }, true, new[] { 3648, 3200 }, false, FovManagerForm.DemoStore()), Prepare = f => ((FovPanelTestForm)f).Panel.DensityForTest("sharp") };   // docs/FOV_CONTRACT_PLAN.md phase 0: the sliders at H 0.80 / V 0.76   // the stream fit on, the fold open: the quality row and the preview
            yield return new Case { Name = "fov-panel-empty", Make = () => new FovPanelTestForm(avpBox, false, new[] { 3552, 3200 }, false, Path.Combine(Path.GetTempPath(), "airframexr_fovpanel_empty_" + Guid.NewGuid().ToString("N") + ".json")) };
            yield return new Case { Name = "calibrate-intro", Make = () => new CalibrateForm(Path.Combine(Path.GetTempPath(), "airframexr_calibrate_demo_" + Guid.NewGuid().ToString("N"))) };   // the fit's first page (the mouse's gestures, the light seal)
            yield return new Case { Name = "calibrate-running", Make = () => new CalibrateForm(Path.Combine(Path.GetTempPath(), "airframexr_calibrate_demo_" + Guid.NewGuid().ToString("N"))), Prepare = f => ((CalibrateForm)f).ApplyDemoRunning() };   // the scene runs: the eye, the line held, the percentages
            yield return new Case { Name = "calibrate-saved", Make = () => new CalibrateForm(Path.Combine(Path.GetTempPath(), "airframexr_calibrate_demo_" + Guid.NewGuid().ToString("N"))), Prepare = f => ((CalibrateForm)f).ApplyDemoSaved() };   // after a fit: the map, the percentages, the mask
            yield return new Case { Name = "calibrate-capture", Make = () => { var c = new CalibrateCapture(new Rectangle(0, 0, 1280, 720), _ => { }, () => { }, true); c.SetStatus("LEFT EYE: close your right eye.", "Holding the outer edge: 72 % of what the headset can show\n\nPoint the ring at a line (white), hold the left button or click (green), move it out until it just disappears, back until you just see it. Lost a line: point at it and right-click. All eight lines done: SPACE or ENTER."); return c; } };   // the black screen that holds the mouse
            yield return new Case { Name = "calibrate-result", Make = () => new CalibrateForm(Path.Combine(Path.GetTempPath(), "airframexr_calibrate_demo_" + Guid.NewGuid().ToString("N"))), Prepare = f => ((CalibrateForm)f).ApplyDemoResult() };   // the README picture: the rays, the window, the rectangle
            yield return new Case { Name = "performance", Make = () => new MainForm(null, MainForm.Tab.Statistics, game: "Cyberpunk2077.exe"), Prepare = f => S(f).ApplyDemoState(false) };
            yield return new Case { Name = "performance-pipeline", Make = () => new MainForm(null, MainForm.Tab.Statistics, game: "LiesOfP-Win64-Shipping.exe") };   // a record whose pipeline block says split encoding did not engage
            for (int p = 0; p <= 7; p++)
            {
                int page = p;
                yield return new Case { Name = "wizard-page" + page, Make = () => new WizardForm(null, true), Prepare = f => ((WizardForm)f).ForTest(page) };
            }
            for (int p = 0; p <= 7; p++)   // the same pages with a Quest 3: nothing Vision Pro specific is expected, and nothing clipped
            {
                int page = p;
                yield return new Case { Name = "wizard-quest-page" + page, Make = () => { WizardForm.DemoHeadsetForTest = "quest3"; return new WizardForm(null, true); }, Prepare = f => { ((WizardForm)f).ForTest(page); WizardForm.DemoHeadsetForTest = null; } };
            }
            yield return new Case { Name = "settings", Make = () => new MainForm(null, MainForm.Tab.Settings), Prepare = f => S(f).ApplyDemoState(false) };
            yield return new Case { Name = "settings-tests", Make = () => new MainForm(null, MainForm.Tab.Settings), Prepare = f => { foreach (var b in Descend(f).OfType<Button>().Where(x => x.Text.Contains("Single tests")).ToList()) b.PerformClick(); } };   // the single tests unfolded
            var quest3 = new[] { 1.376, 0.839, 0.966, 1.428 };
            yield return new Case { Name = "fov-manager", Make = () => new FovManagerForm(FovManagerForm.DemoStore(), new[] { 1.045, 0.800, 0.759, 0.871 }) };
            yield return new Case { Name = "fov-manager-red", Make = () => new FovManagerForm(FovManagerForm.DemoStore(), quest3), Prepare = f => ((FovManagerForm)f).Card.TypeForTest("Degrees", "95", "40", "43", "54") };
            yield return new Case { Name = "fov-manager-yellow", Make = () => new FovManagerForm(FovManagerForm.DemoStore(), quest3), Prepare = f => ((FovManagerForm)f).Card.TypeForTest("Tangents", "1.3", "0.5", "0.9", "1.0") };
            yield return new Case { Name = "fov-manager-valid", Make = () => new FovManagerForm(FovManagerForm.DemoStore(), quest3), Prepare = f => ((FovManagerForm)f).Card.TypeForTest("Degrees", "51", "40", "43", "54") };
            yield return new Case { Name = "fov-manager-empty", Make = () => new FovManagerForm(Path.Combine(Path.GetTempPath(), "airframexr_fov_empty_" + Guid.NewGuid().ToString("N") + ".json"), quest3) };
            yield return new Case { Name = "find-headset", Make = () => new FindHeadsetForm(Tuple.Create("1234.client.alvr", "Apple Vision Pro", "192.168.100.123")) };
            yield return new Case { Name = "cable-missing", Make = () => new CableForm() };
            yield return new Case { Name = "chroma-step", Make = () => new ChromaStepForm() };
            yield return new Case { Name = "openxr-layers", Make = () => new LayersForm() };
            yield return new Case { Name = "suggestions", Make = () => new AdviceHost() };
            yield return new Case { Name = "firewall-rules", Make = () => new FirewallForm(DemoFirewall()) };
            foreach (var code in new[] { "fr", "ru", "zh-Hans" })   // the first start's question (2.0.2), asked in the language Windows shows and in English
                yield return new Case { Name = "language-ask-" + code, Make = () => new LanguageForm(code) };
        }

        // 2.0.2: the visible controls of a render, as JSON lines: a path of type[index] from the window, the bounds in window coordinates, the text.
        // harness/i18n_audit.py matches the same path in two languages' renders: a control or window that grew is a translation wider than the English.
        static void DumpControls(Form f, string path)
        {
            var sb = new StringBuilder();
            sb.Append("{\"window\":\"" + f.Width + "x" + f.Height + "\",\"controls\":[\n");
            bool first = true;
            void walk(Control c, string p)
            {
                for (int i = 0; i < c.Controls.Count; i++)
                {
                    var k = c.Controls[i];
                    if (!k.Visible) continue;
                    var kp = p + "/" + k.GetType().Name + "[" + i + "]";
                    var at = f.PointToClient(k.Parent.PointToScreen(k.Location));
                    var t = k is TextBoxBase || k is NumericUpDown ? "" : (k.Text ?? "");
                    if (!first) sb.Append(",\n");
                    first = false;
                    sb.Append("{\"path\":" + Q(kp) + ",\"x\":" + at.X + ",\"y\":" + at.Y + ",\"w\":" + k.Width + ",\"h\":" + k.Height + ",\"text\":" + Q(t.Length > 400 ? t.Substring(0, 400) : t) + "}");
                    walk(k, kp);
                }
            }
            walk(f, "");
            sb.Append("\n]}\n");
            File.WriteAllText(path, sb.ToString(), new UTF8Encoding(false));
        }

        // 2.0.2: every text of the resources in English and in one language, measured with the window's body font (TextRenderer, as the labels draw):
        // the width on one line, and the lines at the two wrap widths the pages use (520 and 760 px at 96 dpi). harness/i18n_audit.py compares them by kind.
        static int MeasureTexts(string outDir, string code)
        {
            var rm = new System.Resources.ResourceManager("AirFrameXR.i18n.Strings", typeof(Lang).Assembly);
            var en = rm.GetResourceSet(CultureInfo.InvariantCulture, true, false);
            var tr = rm.GetResourceSet(CultureInfo.GetCultureInfo(code), true, false);   // the satellite's own texts only (null: none)
            double dpi; using (var g = Graphics.FromHwnd(IntPtr.Zero)) dpi = g.DpiX;
            var flags = TextFormatFlags.NoPrefix;
            int lineH = TextRenderer.MeasureText("Ag", Ui.Body, Size.Empty, flags).Height;
            int Width(string s) => s.Length == 0 ? 0 : TextRenderer.MeasureText(s, Ui.Body, Size.Empty, flags).Width;
            int Lines(string s, int w) => s.Length == 0 ? 0 : (int)Math.Round(TextRenderer.MeasureText(s, Ui.Body, new Size((int)(w * dpi / 96), 0), flags | TextFormatFlags.WordBreak).Height / (double)lineH);
            var sb = new StringBuilder("key\ten_w\ttr_w\ten_l520\ttr_l520\ten_l760\ttr_l760\ttranslated\n");
            foreach (System.Collections.DictionaryEntry e in en)
            {
                var k = (string)e.Key; var a = (string)e.Value; var b = tr?.GetString(k); var has = b != null; if (!has) b = a;
                sb.Append($"{k}\t{Width(a)}\t{Width(b)}\t{Lines(a, 520)}\t{Lines(b, 520)}\t{Lines(a, 760)}\t{Lines(b, 760)}\t{(has ? 1 : 0)}\n");
            }
            File.WriteAllText(Path.Combine(outDir, $"measure_{code}.tsv"), sb.ToString(), new UTF8Encoding(false));
            Console.WriteLine($"measure {code}: dpi {dpi}, line {lineH}px");
            return 0;
        }

        // 2.0.2: two folders of renders (the English before and after the texts moved into resources): which PNGs differ, by how many pixels, where
        static int ComparePngs(string a, string b, string outDir)
        {
            var o = new StringBuilder(); int same = 0, diff = 0, missing = 0;
            foreach (var fa in Directory.GetFiles(a, "*.png").OrderBy(x => x))
            {
                var name = Path.GetFileName(fa); var fb = Path.Combine(b, name);
                if (!File.Exists(fb)) { missing++; o.AppendLine("MISSING " + name); continue; }
                using (var x = new Bitmap(fa)) using (var y = new Bitmap(fb))
                {
                    if (x.Width != y.Width || x.Height != y.Height) { diff++; o.AppendLine($"DIFF {name}: size {x.Width}x{x.Height} vs {y.Width}x{y.Height}"); continue; }
                    var r = new Rectangle(0, 0, x.Width, x.Height);
                    var dx = x.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb); var dy = y.LockBits(r, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
                    var px = new int[x.Width * x.Height]; var py = new int[px.Length];
                    System.Runtime.InteropServices.Marshal.Copy(dx.Scan0, px, 0, px.Length); System.Runtime.InteropServices.Marshal.Copy(dy.Scan0, py, 0, py.Length);
                    x.UnlockBits(dx); y.UnlockBits(dy);
                    int n = 0, x0 = int.MaxValue, y0 = int.MaxValue, x1 = -1, y1 = -1;
                    for (int i = 0; i < px.Length; i++) if (px[i] != py[i]) { n++; int cx = i % x.Width, cy = i / x.Width; x0 = Math.Min(x0, cx); y0 = Math.Min(y0, cy); x1 = Math.Max(x1, cx); y1 = Math.Max(y1, cy); }
                    if (n == 0) { same++; o.AppendLine("SAME " + name); } else { diff++; o.AppendLine($"DIFF {name}: {n} pixels in ({x0},{y0})-({x1},{y1})"); }
                }
            }
            o.AppendLine($"compare: {same} identical, {diff} different, {missing} missing");
            File.WriteAllText(Path.Combine(outDir, "compare.txt"), o.ToString());
            Console.Write(o.ToString());
            return diff == 0 && missing == 0 ? 0 : 1;
        }

        // 2.0.2 (tools/gui/Lang.cs): each language's satellite assembly loads (beside the exe, or in bin\<culture>\ through the .config's probing path) and gives
        // its own text, English comes from the exe, and the first start asks for the right language on each Windows display language
        static int LangSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok ? "" : ": " + detail)); }
            foreach (var l in Lang.All)
            {
                Lang.Apply(l.Code);
                var t = L.Lang_Row;
                check($"{l.Code}: the Language row reads \"{t}\"", l.Code == "en" ? t == "Language" : t != "Language" && t != "Lang_Row", t);
                check($"{l.Code}: LE stays English", LE.Lang_Row == "Language", LE.Lang_Row);
            }
            Lang.Apply("en");
            var map = new[] { "fr-FR:fr", "fr-CA:fr", "es-ES:es", "es-MX:es", "it-IT:it", "ru-RU:ru", "pt-BR:pt", "pt-PT:pt", "zh-CN:zh-Hans", "zh-SG:zh-Hans",
                              "zh-TW:", "zh-HK:", "en-US:", "en-GB:", "de-DE:", "ja-JP:" };
            foreach (var m in map)
            {
                var p = m.Split(':'); var got = Lang.Proposal(CultureInfo.GetCultureInfo(p[0])) ?? "";
                check($"Windows in {p[0]}: asks for \"{p[1]}\"", got == p[1], got);
            }
            File.WriteAllText(Path.Combine(outDir, "lang_selftest.txt"), o.ToString(), new UTF8Encoding(false));
            Console.Write(o.ToString());
            Console.WriteLine($"lang selftest: {fails} failure(s)");
            return fails == 0 ? 0 : 1;
        }

        // harness/advice_check.py: every suggestion rule against synthetic wizard metrics and fixture logs; a clean setup must stay quiet
        static int AdviceSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok ? "" : ": " + detail)); }
            string Titles(List<Suggestion> l) => string.Join(" | ", l.Select(x => x.Sev + ": " + x.Title));
            var hs = new Handshake { Rates = new List<double> { 90, 100 } };
            // fixture logs: a noisy link, a laptop GPU in P8, four games
            var root = Path.Combine(Path.GetTempPath(), "advice_" + Guid.NewGuid().ToString("N"));
            string MakeLogs(string name, double encP95, double gap95, int over15, string pstate, double videoMhz, double gpuPct)
            {
                var d = Path.Combine(root, name, "logs", "debug", "20261019-120000"); Directory.CreateDirectory(d);
                var ev = new List<string>();
                for (int i = 0; i < 6; i++)
                {
                    ev.Add("{\"data\":{\"fps\":88.0,\"encode_ms_p95\":" + encP95.ToString(CultureInfo.InvariantCulture) + ",\"tracking_gap_ms\":{\"p95\":" + gap95.ToString(CultureInfo.InvariantCulture) + ",\"over_15ms\":" + over15 + ",\"n\":500}},\"event\":\"encoder_stats\"}");
                }
                ev.Add("{\"data\":{\"fps\":30.0,\"encode_ms_p95\":2.0},\"event\":\"encoder_stats\"}");   // a menu window: ignored
                File.WriteAllLines(Path.Combine(d, "host_events.jsonl"), ev);
                var gpu = new List<string> { "time,gpu_pct,mem_pct,enc_pct,dec_pct,graphics_mhz,memory_mhz,video_mhz,power_w,temp_c,pstate,vram_used_mb,clock_event_reasons" };
                for (int i = 0; i < 8; i++) gpu.Add($"12:00:0{i}.000,{gpuPct.ToString(CultureInfo.InvariantCulture)},10,5,0,300,810,{videoMhz.ToString(CultureInfo.InvariantCulture)},20,40,{pstate},900,0x1");
                File.WriteAllLines(Path.Combine(d, "gpu.csv"), gpu);
                return Path.Combine(root, name, "logs");
            }
            string MakeGames(string name, params string[] games)
            {
                var d = Path.Combine(root, name, "config", "games"); Directory.CreateDirectory(d);
                for (int i = 0; i < games.Length; i++) File.WriteAllText(Path.Combine(d, "g" + i + ".json"), games[i]);
                return d;
            }
            string Game(string exe, string name, string level, double fps, double rep, double hostRep, long start) =>
                "{\"exe\":\"" + exe + "\",\"name\":\"" + name + "\",\"sessions\":[{\"start\":" + start + ",\"headset\":\"Apple Vision Pro\",\"level\":\"" + level + "\",\"display_hz\":90,\"rendered_fps\":" + fps.ToString(CultureInfo.InvariantCulture) +
                ",\"headset_repeated_typ\":" + (rep / 100).ToString(CultureInfo.InvariantCulture) + ",\"headset_repeated_p90\":" + (rep / 50).ToString(CultureInfo.InvariantCulture) + ",\"host_repeats_typ\":" + (hostRep / 100).ToString(CultureInfo.InvariantCulture) +
                ",\"net\":{\"latency_ms\":60}}]}";
            long now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();

            var clean = Advice.From(new Results { EncodeP95 = 4, SceneRan = true, HeadSamplesPerS = 270, HeadGapP95Ms = 5, SameTsPct = 0.5 }, hs, 90, false, new LogFacts());
            check("a clean setup raises nothing above Info", clean.All(x => x.Sev == Sev.Info), Titles(clean));
            var none = Advice.From(null, null, 90, false, null);
            check("no measurement at all: an empty list, no crash", none.Count == 0, Titles(none));

            var slow = Advice.From(new Results { EncodeP95 = 9.0 }, hs, 90, false, new LogFacts());
            check("a slow encoder is flagged with its numbers", slow.Any(x => x.Sev == Sev.Warn && x.Title.Contains("encoder") && x.Measured.Contains("9") && x.Source.Contains("wizard")), Titles(slow));
            var wifi = Advice.From(new Results { EncodeP95 = 4, SceneRan = true, HeadSamplesPerS = 60, HeadGapP95Ms = 22 }, hs, 90, false, new LogFacts());
            check("bursty tracking from the scene test points at the Wi-Fi", wifi.Any(x => x.Sev == Sev.Warn && x.Title.Contains("bursts") && x.Source.Contains("scene test")), Titles(wifi));
            var same = Advice.From(new Results { EncodeP95 = 4, SceneRan = true, HeadSamplesPerS = 270, HeadGapP95Ms = 5, SameTsPct = 9 }, hs, 90, false, new LogFacts());
            check("repeated head samples are explained (known Vision Pro issue)", same.Any(x => x.Title.Contains("same head sample")), Titles(same));

            // logs: noisy link, laptop GPU, debug on, games
            var logs = MakeLogs("noisy", 9.5, 21, 40, "P8", 555, 10);
            var games = MakeGames("noisy",
                Game("a.exe", "Game A", "off", 55, 12, 0, now - 400),
                Game("b.exe", "Game B", "half", 44, 0.4, 20, now - 300),
                Game("c.exe", "Game C", "half", 44, 0.5, 0.2, now - 200),
                Game("d.exe", "Game D", "third", 30, 7, 0.2, now - 100));
            var f = LogFacts.Read(logs, games);
            check("the newest debug session with a game streaming is read", f.Windows == 6 && Math.Abs(f.EncodeP95 - 9.5) < 0.01 && f.GpuSamples == 8, $"windows {f.Windows} enc {f.EncodeP95} gpu samples {f.GpuSamples}");
            check("the four newest games are read, newest first", f.Games.Count == 4 && f.Games[0].Name == "Game D", string.Join(",", f.Games.Select(g => g.Name)));
            bool off = false;
            var all = Advice.From(null, hs, 90, true, f, () => off = true);
            check("logs: the encoder headroom", all.Any(x => x.Title.Contains("encoder") && x.Source.Contains("logs")), Titles(all));
            check("logs: bursty tracking", all.Any(x => x.Title.Contains("bursts") && x.Source.Contains("logs")), Titles(all));
            check("logs: the GPU in P8 gets the keepalive", all.Any(x => x.Title.Contains("low power state") && x.Apply != null), Titles(all));
            var dbg = all.FirstOrDefault(x => x.Title.Contains("Debug logging is on") && x.Apply != null); dbg?.Apply();   // by its title: other suggestions with a button come first
            check("debug logging: a button that turns it off", dbg != null && off, Titles(all));
            check("game A (55 fps raw, headset repeats 12 %): frame generation suggested", all.Any(x => x.Title.Contains("Game A") && x.Title.Contains("frame generation")), Titles(all));
            check("game B (host repeats 20 % at 1/2): a lower rate", all.Any(x => x.Title.Contains("Game B") && x.Do.Contains("lower rate")), Titles(all));
            check("every suggestion says what it measured and where from", all.All(x => x.Measured.Length > 0 && x.Source.Length > 0 && x.Title.Length > 0), "");
            check("warnings come first", all.Count > 1 && (int)all[0].Sev >= (int)all[all.Count - 1].Sev, Titles(all).Substring(0, Math.Min(120, Titles(all).Length)));

            var fine = LogFacts.Read(MakeLogs("fine", 4.0, 6, 3, "P0", 1500, 55), MakeGames("fine"));
            var good = Advice.From(null, hs, 90, false, fine);
            check("a healthy session: nothing above Info", good.All(x => x.Sev == Sev.Info), Titles(good));

            // a 60 fps game clock submitting at the headset's rate (Gravity Rush 2, field 2026-12-04, docs/OPENXR_APP_BEHAVIORS.md row 12): the headset decodes the
            // resubmits as new frames (1 % repeated) while the streamer sent 99.3 frames for 59.5 new pictures. Shown and repeated count new pictures (HeadsetShown);
            // the frame generation rule sees it as any 60 fps game. Controls: the Dead Space record of the fixtures (98.0 rendered, 99.3 streamed: unchanged) and
            // the same clock with generation on (the host's outputs are the pictures: unchanged).
            string Rec(string exe, string level, double rendered, double streamed, double rep) =>
                "{\"exe\":\"" + exe + "\",\"name\":\"" + exe + "\",\"sessions\":[{\"start\":" + now + ",\"headset\":\"Apple Vision Pro\",\"level\":\"" + level + "\",\"display_hz\":100,\"rendered_fps\":" +
                rendered.ToString(CultureInfo.InvariantCulture) + ",\"streamed_fps\":" + streamed.ToString(CultureInfo.InvariantCulture) + ",\"headset_repeated_typ\":" + (rep / 100).ToString(CultureInfo.InvariantCulture) +
                ",\"headset_repeated_p90\":" + (rep / 50).ToString(CultureInfo.InvariantCulture) + ",\"host_repeats_typ\":0,\"net\":{\"displayed_fps\":57,\"latency_ms\":60}}]}";
            Dictionary<string, object> S(string json) => (J.Parse(json)["sessions"] as object[])[0] as Dictionary<string, object>;
            var clock = S(Rec("clock60.exe", "off", 59.5, 99.3, 1.0));
            check("a resubmitting 60 fps clock: shown 59.5 (not 99), repeated 40.5 %, resubmits 39.5 %",
                Math.Abs(HeadsetShown.Fps(clock) - 59.5) < 0.01 && Math.Abs(HeadsetShown.Repeated(clock) - 0.405) < 1e-6 && Math.Abs(HeadsetShown.Resubmits(clock) - 0.395) < 1e-6,
                $"shown {HeadsetShown.Fps(clock)} repeated {HeadsetShown.Repeated(clock)} resubmits {HeadsetShown.Resubmits(clock)}");
            var ds = S(Rec("deadspace.exe", "off", 98.0, 99.3, 3.0));
            check("an ordinary run is unchanged (98.0 rendered, 99.3 streamed: shown 97, repeated 3 %)", Math.Abs(HeadsetShown.Fps(ds) - 97.0) < 0.01 && Math.Abs(HeadsetShown.Repeated(ds) - 0.03) < 1e-6,
                $"shown {HeadsetShown.Fps(ds)} repeated {HeadsetShown.Repeated(ds)}");
            var gen = S(Rec("clock60.exe", "half", 49.5, 99.1, 0.8));
            check("with generation the figure is the headset's count (shown 99.2)", Math.Abs(HeadsetShown.Fps(gen) - 99.2) < 0.01 && HeadsetShown.Resubmits(gen) == 0, $"shown {HeadsetShown.Fps(gen)}");
            var cf = LogFacts.Read(MakeLogs("clock", 4.0, 6, 3, "P0", 1500, 55), MakeGames("clock", Rec("clock60.exe", "off", 59.5, 99.3, 1.0)));
            var ca = Advice.From(null, hs, 100, false, cf);
            check("the resubmitting 60 fps clock gets the frame generation suggestion", ca.Any(x => x.Title.Contains("clock60.exe") && x.Title.Contains("frame generation")), Titles(ca));

            File.WriteAllText(Path.Combine(outDir, "advice.txt"), o.ToString());
            return fails == 0 ? 0 : 1;
        }

        // harness/settings_save_check.py: a save never destroys what it does not own. (1) A settings file that cannot be read (a typing mistake after a hand edit) is
        // kept aside, every byte, before the first save over it, and said once; no file is not an error. (2) Two windows that each change a key of airframexr.json
        // both keep theirs (AppSettings.Change / Update). (3) An encode profile the forms do not offer (the lab's qp-map) survives a save, and is the whole frame
        // with the mask. It writes broken files into the config\ next to this exe: only in a folder made for it (the wrapper's), never where settings exist.
        /// 2.0.5 (audit 2026-12-17 Q1, owner: "harness testing related to setting change"): sequences of settings changes and headset connections through the
        /// real compiler (SessionCompiler.Compile, as the streamer's start runs it), in the config\ next to this exe (harness/settings_change_check.py made the
        /// folder: the golden master and the Vision Pro profile). Each case starts from its settings, with no views file; each step sets / removes settings keys,
        /// writes the views file as the host would after a connection, and compiles. One JSON line per step (the stream's eye, the box sent to the headset app,
        /// the compile's line); the checks are the harness's.
        static int SettingsChangeSelfTest(string casesPath, string outDir)
        {
            var rows = new List<string>();
            var viewsPath = Path.Combine(Paths.Config, "airframexr_views.json");
            var root = J.Parse(File.ReadAllText(casesPath));
            foreach (var o in (object[])root["cases"])
            {
                var c = (Dictionary<string, object>)o;
                var name = (string)c["name"];
                File.WriteAllText(Paths.Settings, J.Serialize(c["settings"]));
                if (File.Exists(viewsPath)) File.Delete(viewsPath);
                if (File.Exists(Paths.Session)) File.Delete(Paths.Session);
                int k = 0;
                foreach (var so in (object[])c["steps"])
                {
                    var s = (Dictionary<string, object>)so; k++;
                    var st = new AppSettings();
                    if (s.TryGetValue("set", out var set) && set is Dictionary<string, object> sd) foreach (var kv in sd) J.Set(st.Root, kv.Key, kv.Value);
                    if (s.TryGetValue("remove", out var rem) && rem is object[] ra) foreach (var r in ra) J.Remove(st.Root, (string)r);
                    st.Save();
                    if (s.TryGetValue("views", out var vw) && vw != null) File.WriteAllText(viewsPath, J.Serialize(vw));
                    string line;
                    try { line = SessionCompiler.Compile(new AppSettings(), AppSettings.ReadClientFov()); }
                    catch (Exception e) { line = "EXCEPTION " + e.Message; }
                    var ses = J.Load(Paths.Session);
                    var w = J.Num(ses, "session_settings.video.transcoding_view_resolution.Absolute.width", 0);
                    var h = J.Num(ses, "session_settings.video.transcoding_view_resolution.Absolute.height.content", 0);
                    rows.Add(J.Serialize(new Dictionary<string, object> { ["case"] = name, ["step"] = k, ["eye"] = new object[] { w, h }, ["client_box"] = J.Get(new AppSettings().Root, "video.client_box"), ["line"] = line ?? "" }));
                }
            }
            File.WriteAllLines(Path.Combine(outDir, "settings_change.jsonl"), rows);
            return 0;
        }

        /// 2.0.5 (owner, 2026-12-17): the Settings page's unsaved values and the window's notice bar (MainForm.SettingsUnsaved): the bar asks for the save on any
        /// page while a value differs from the files, Save writes and Discard goes back, a value put back by hand clears it. In the config\ next to this exe.
        static int SettingsUnsavedSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok || detail.Length == 0 ? "" : ": " + detail)); }
            StreamerPage.NoHost = true;
            using (var f = new MainForm(null))
            {
                var sp = f.Settings; var b = sp.BitrateBox; var was = b.Value;
                var other = was + 10 <= b.Maximum ? was + 10 : was - 10;
                string State() => $"dirty {sp.Dirty}, the bar asks {f.NoticeAsksSave}, '{f.NoticeText}', value {b.Value}, text '{b.Text}'";
                check("loaded: nothing unsaved, the bar asks nothing", !sp.Dirty && !f.NoticeAsksSave, State());
                b.Value = other;
                check("a value changed: the page is unsaved and the bar asks for the save", sp.Dirty && f.NoticeAsksSave && f.NoticeText == L.Main_Unsaved, State());
                b.Value = was;
                check("the value put back by hand: nothing unsaved", !sp.Dirty && !f.NoticeAsksSave, State());
                b.Text = other.ToString(CultureInfo.CurrentCulture);
                check("a number being typed (the box not left yet) counts", sp.Dirty && f.NoticeAsksSave, State());
                f.NoticeDiscard();
                check("Discard: the saved value back, nothing unsaved", b.Value == was && b.Text == was.ToString(CultureInfo.CurrentCulture) && !sp.Dirty && !f.NoticeAsksSave, State());
                b.Value = other;
                f.Select(MainForm.Tab.Advanced);
                check("unsaved and another page in front: the bar still asks for the save", f.NoticeAsksSave && f.Current == MainForm.Tab.Advanced, State());
                f.Select(MainForm.Tab.Settings);
                check("back on Settings: the change is still there", b.Value == other && sp.Dirty, State());
                f.NoticeSave();
                var saved = J.Num(Session.Load(), "session_settings.video.bitrate.mode.ConstantMbps", -1);
                check("Save: the value is in the files, nothing unsaved, the bar gone (no streamer running: nothing to restart)", (decimal)saved == other && !sp.Dirty && !f.NoticeAsksSave, State() + $", saved {saved}");
                b.Value = was; f.NoticeSave();
                check("Save again: back to the first value", (decimal)J.Num(Session.Load(), "session_settings.video.bitrate.mode.ConstantMbps", -1) == was && !sp.Dirty, State());
            }
            File.WriteAllText(Path.Combine(outDir, "settings_unsaved.txt"), o.ToString());
            return fails == 0 ? 0 : 1;
        }

        static int SettingsSaveSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok || detail.Length == 0 ? "" : ": " + detail)); }
            int done() { File.WriteAllText(Path.Combine(outDir, "settings_save.txt"), o.ToString()); return fails == 0 ? 0 : 1; }
            var fovFile = UserFovStore.FilePath;
            var three = new[] { Paths.Settings, Paths.SessionBase, fovFile };
            if (three.Any(File.Exists) || File.Exists(Paths.Session))
            {
                check("not run: config\\ already holds settings (this self-test writes broken files: run it from a folder made for it, harness/settings_save_check.py)", false);
                return done();
            }
            Directory.CreateDirectory(Paths.Config);
            string[] Bad(string file) => Directory.GetFiles(Paths.Config, Path.GetFileName(file) + ".bad-*").OrderBy(f => f, StringComparer.OrdinalIgnoreCase).ToArray();
            bool SameBytes(string file, byte[] want) { try { return File.ReadAllBytes(file).SequenceEqual(want); } catch { return false; } }
            var utf8 = new UTF8Encoding(false);

            // ---- no file: not an error, nothing kept aside
            var st0 = new AppSettings(); var s0 = Session.Load(); var f0 = UserFovStore.Load();
            check("no file: nothing is unreadable", !three.Any(J.LoadFailed) && J.TakeUnreadable().Count == 0);
            AppSettings.Update(x => x.Debug = true); Session.Save(s0); UserFovStore.Save(f0);
            check("no file: a save writes the file and keeps nothing aside", three.All(File.Exists) && three.All(f => Bad(f).Length == 0), string.Join(", ", three.Select(f => Path.GetFileName(f) + ":" + File.Exists(f) + "/" + Bad(f).Length)));
            foreach (var f in three) File.Delete(f);

            // ---- the three files broken by hand
            var broken = new Dictionary<string, byte[]>
            {
                // a comma missing between two sections (and a name with an accent: the copy must have every byte)
                [Paths.Settings] = utf8.GetBytes("{\r\n  \"headset\": { \"name\": \"Apple Vision Pro de René\", \"ip\": \"192.168.1.50\" }\r\n  \"video\": { \"frame_gen\": true, \"encode_profile\": \"qp-map\" }\r\n}\r\n"),
                // cut in the middle (the pairing)
                [Paths.SessionBase] = utf8.GetBytes("{\n \"client_connections\": {\n  \"1234.client.alvr\": { \"display_name\": \"Apple Vision Pro\", \"current_ip\": \"192.168.1.50\", \"trusted\": true"),
                // a comma missing in a list (a calibration)
                [fovFile] = utf8.GetBytes("{ \"version\": 2.0, \"profiles\": [ { \"id\": \"mine\", \"name\": \"My calibration\", \"source\": \"calibrated\", \"tan\": [0.97, 0.71 0.69, 0.63] } ] }"),
            };
            foreach (var kv in broken) File.WriteAllBytes(kv.Key, kv.Value);
            var st = new AppSettings(); var s = Session.Load(); var fov = UserFovStore.Load();
            check("broken files: each load is seen as failed", three.All(J.LoadFailed), string.Join(", ", three.Where(f => !J.LoadFailed(f)).Select(Path.GetFileName)));
            check("broken files: the programs continue from the defaults", st.Root.Count == 0 && s.Count == 0 && fov.Count == 0 && st.EncodeProfile == "foveated" && Session.Headset(s) == null);
            var tell = J.TakeUnreadable();
            check("broken files: the three are handed to the window that tells the user", tell.Count == 3 && three.All(f => tell.Any(t => string.Equals(t.Key, Path.GetFullPath(f), StringComparison.OrdinalIgnoreCase))), string.Join(", ", tell.Select(t => t.Key)));
            check("broken files: told once", J.TakeUnreadable().Count == 0);
            var text = Ui.UnreadableText(tell);
            check("the message names each file and says why", three.All(f => text.Contains("config\\" + Path.GetFileName(f))) && tell.All(t => t.Value.Length > 0 && text.Contains(t.Value)), text.Replace("\n", " / "));
            check("the message of one file", Ui.UnreadableText(tell.Take(1).ToList()).StartsWith("config\\" + Path.GetFileName(tell[0].Key) + " could not be read"));
            check("a load alone changes nothing on disk", three.All(f => SameBytes(f, broken[f]) && Bad(f).Length == 0));
            // the save paths the windows use: one change to the settings, a pairing, a profile added
            AppSettings.Update(x => x.Debug = true);
            Session.Pair(s, "5678.client.alvr", "Apple Vision Pro", "192.168.1.60"); Session.Save(s);
            UserFovStore.Add(new UserFov { Id = "new", Name = "Added after", Tan = new[] { 0.9, 0.7, 0.6, 0.6 }, Created = "2026-12-02T10:00:00" });
            foreach (var f in three)
            {
                var b = Bad(f); var n = Path.GetFileName(f);
                check($"{n}: one copy kept aside before the first save", b.Length == 1, b.Length + " copies");
                check($"{n}: the copy has the original bytes", b.Length == 1 && SameBytes(b[0], broken[f]));
                check($"{n}: the copy is named <name>.bad-<yyyyMMdd-HHmmss>", b.Length == 1 && System.Text.RegularExpressions.Regex.IsMatch(Path.GetFileName(b[0]), "^" + System.Text.RegularExpressions.Regex.Escape(n) + @"\.bad-\d{8}-\d{6}$"), b.Length == 1 ? Path.GetFileName(b[0]) : "");
            }
            var st2 = new AppSettings(); var s2 = Session.Load(); var fov2 = UserFovStore.Load();
            check("after the save the files read again, with what was saved", !three.Any(J.LoadFailed) && st2.Debug && Session.Headset(s2)?.Item1 == "5678.client.alvr" && fov2.Count == 1 && fov2[0].Id == "new");
            AppSettings.Update(x => x.Debug = false); Session.Save(s2); UserFovStore.Add(new UserFov { Id = "new2", Name = "Second", Tan = new[] { 0.9, 0.7, 0.6, 0.6 } });
            check("a second save keeps nothing more aside", three.All(f => Bad(f).Length == 1), string.Join(", ", three.Select(f => Bad(f).Length)));
            global::AirFrameXR.Log.Flush();
            string general = ""; try { using (var fs = new FileStream(Path.Combine(Paths.Logs, "AirFrameXR.log"), FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) using (var sr = new StreamReader(fs)) general = sr.ReadToEnd(); } catch { }
            check("the general log has one warning per file that names the copy", three.All(f => general.Split('\n').Count(l => l.Contains(" WARN ") && l.Contains("kept as") && l.Contains(Path.GetFileName(Bad(f)[0]))) == 1));

            // ---- at most five copies per file: the oldest go
            for (int i = 0; i < 6; i++) File.WriteAllText(Paths.Settings + ".bad-2025010" + (i + 1) + "-000000", "old " + i);
            var again = utf8.GetBytes("{ \"debug\": tru }");
            File.WriteAllBytes(Paths.Settings, again);
            System.Threading.Thread.Sleep(1100);   // the copies are named to the second
            var st3 = new AppSettings(); AppSettings.Update(x => x.Debug = true);
            var kept = Bad(Paths.Settings);
            check("five copies stay, the newest ones", kept.Length == J.BadCopiesKept && SameBytes(kept[kept.Length - 1], again) && SameBytes(kept[kept.Length - 2], broken[Paths.Settings]) && !kept.Any(k => k.EndsWith("20250101-000000") || k.EndsWith("20250103-000000")),
                string.Join(", ", kept.Select(Path.GetFileName)));
            J.TakeUnreadable();

            // ---- what is not a broken settings file
            File.WriteAllText(Paths.Settings, "");
            var empty = new AppSettings();
            check("an empty file is not an error", !J.LoadFailed(Paths.Settings));
            File.WriteAllText(Paths.Settings, "[1, 2]");
            var list = new AppSettings();
            check("a file that is not an object is unreadable", J.LoadFailed(Paths.Settings));
            File.WriteAllText(Paths.Settings, "{ \"debug\": true }");
            var repaired = new AppSettings(); int before = Bad(Paths.Settings).Length;
            AppSettings.Update(x => x.FrameGen = true);
            check("a file repaired before the next load is not kept aside", !J.LoadFailed(Paths.Settings) && Bad(Paths.Settings).Length == before && new AppSettings().Debug);
            var other = Path.Combine(outDir, "not_a_settings_file.json"); File.WriteAllText(other, "{ nope");
            J.Load(other);
            check("an unreadable file outside config\\ is not told to the user, and is kept aside all the same", J.LoadFailed(other) && J.TakeUnreadable().Count == 0);
            J.Save(other, new Dictionary<string, object> { ["a"] = 1 });
            check("its copy", Directory.GetFiles(outDir, "not_a_settings_file.json.bad-*").Length == 1);

            // ---- two windows, one file (AppSettings.Change): each changes a key, both survive
            File.WriteAllText(Paths.Settings, "{ \"video\": { \"frame_gen\": false, \"gpu_keepalive\": 0.0 }, \"debug\": false }");
            var winA = new AppSettings(); var winB = new AppSettings();
            winA.Change(x => x.FrameGen = true);
            winB.Change(x => x.Debug = true);
            var both = new AppSettings();
            check("two windows change a key each through Change: both keys are in the file", both.FrameGen && both.Debug);
            check("each window's copy has its own change", winA.FrameGen && winB.Debug && !winB.FrameGen);
            winA.FrameGenRate = "third"; winA.Save(); winB.GpuKeepalive = 90; winB.Save();
            var lost = new AppSettings();
            check("(why: the plain Save of a copy read earlier puts the other window's key back)", lost.GpuKeepalive == 90 && lost.FrameGenRate == "half" && !lost.FrameGen);
            // the settings form (SettingsValues.Save): its copy is from when it opened
            File.WriteAllText(Paths.Settings, "{ \"audio\": { \"mute_pc\": true } }");
            var form = new AppSettings();
            AppSettings.Update(x => x.GpuKeepalive = 90);   // another window, meanwhile
            var vals = SettingsValues.Load(form, Session.Load()); vals.Mute = false; vals.Bitrate = 180;
            var err = vals.Save(form, SettingsValues.SettingsWindow);
            var after = new AppSettings();
            check("the settings form's save keeps a key another window wrote since it opened", err == null && after.GpuKeepalive == 90 && !after.MuteSpeakers && J.Num(Session.Load(), "session_settings.video.bitrate.mode.ConstantMbps", 0) == 180, err ?? J.Serialize(after.Root));
            check("the form's copy is what was saved", form.GpuKeepalive == 90 && !form.MuteSpeakers);

            // ---- the encode profiles: the three the forms offer (foveated, qp-map, full-frame: 2.0.3), the retired full-split read as qp-map, and one they do not offer (session)
            check("qp-map and full-frame: the whole frame; full-frame alone as rendered; the retired full-split: read as qp-map; foveated: the warp; session: not offered",
                EncodeProfiles.WholeFrame("qp-map") && EncodeProfiles.WholeFrame("full-split") && EncodeProfiles.WholeFrame("qp_map") && !EncodeProfiles.WholeFrame("foveated")
                && EncodeProfiles.WholeFrame("full-frame") && EncodeProfiles.AsRendered("full_frame") && !EncodeProfiles.AsRendered("qp-map") && !EncodeProfiles.AsRendered("full-split")
                && EncodeProfiles.Offered("qp-map") && EncodeProfiles.Offered("full-split") && EncodeProfiles.Offered("foveated") && EncodeProfiles.Offered("full-frame")
                && !EncodeProfiles.Offered("session") && EncodeProfiles.Name("full_split") == "qp-map");
            foreach (var lab in new[] { "session" })
            {
                AppSettings.Update(x => x.EncodeProfile = lab);
                var gm = Session.Load(); J.Set(gm, "session_settings.video.foveated_encoding.enabled", true); Session.Save(gm);
                var fm = new AppSettings();
                var v = SettingsValues.Load(fm, Session.Load());
                check($"{lab}: read as a lab profile", v.LabProfile == lab && v.Foveated == !EncodeProfiles.WholeFrame(lab));
                v.Bitrate = 200;
                var e1 = v.Save(fm, SettingsValues.SettingsWindow);
                check($"{lab}: a save that did not touch the choice keeps it, and the session's foveation flag", e1 == null && new AppSettings().EncodeProfile == lab && J.Bool(Session.Load(), "session_settings.video.foveated_encoding.enabled", false) && J.Num(Session.Load(), "session_settings.video.bitrate.mode.ConstantMbps", 0) == 200, e1 ?? new AppSettings().EncodeProfile);
                v.LabProfile = null; v.Profile = "qp-map";
                var e2 = v.Save(fm, SettingsValues.SettingsWindow);
                check($"{lab}: choosing one of the three replaces it", e2 == null && new AppSettings().EncodeProfile == "qp-map" && !J.Bool(Session.Load(), "session_settings.video.foveated_encoding.enabled", true), e2 ?? new AppSettings().EncodeProfile);
            }
            // the pipeline model and the compile: the whole frame in 3 strips, the mask as for foveated (the retired name too)
            var prof = new UserFov { Id = "p1", Name = "Fit", Tan = new[] { 0.97, 0.71, 0.69, 0.63 }, MaskLeft = new[] { 0.8, 0.8, 0.8, 0.8 }, MaskRight = new[] { 0.8, 0.8, 0.8, 0.8 } };
            var store = new List<UserFov> { prof };
            var view = new[] { 1.0, 0.75, 0.72, 0.66 };
            foreach (var name in new[] { "foveated", "full-split", "qp-map", "full-frame" })
            {
                var sc = new AppSettings(); sc.Root = new Dictionary<string, object>();
                sc.EncodeProfile = name; UserFovStore.Apply(prof, sc, null, "Apple Vision Pro");
                var ses = new Dictionary<string, object>(); J.Set(ses, "session_settings.video.foveated_encoding.enabled", name != "foveated");   // the compile must set it
                var line = PipelineModel.MaskEncoding.Apply(sc, ses, view, store);
                bool warp = J.Bool(ses, "session_settings.video.foveated_encoding.enabled", name != "foveated");
                bool mask = J.Get(sc.Root, PipelineModel.MaskEncoding.Key) != null;
                var inp = new PipelineModel.Inputs(); J.Set(ses, "session_settings.video.foveated_encoding.enabled", true); sc.SplitEncode = false;
                PipelineModel.ReadEncoder(sc, ses, inp);
                bool wantWarp = name == "foveated", wantMask = name != "full-frame";   // full-frame: the frame as rendered, no QP map and so no mask
                check($"compile, {name}: the warp {(wantWarp ? "on" : "off")}, the mask {(wantMask ? "compiled" : "none")}", warp == wantWarp && mask == wantMask, $"warp {warp} mask {mask}: {line}");
                check($"pipeline model, {name}: {(wantWarp ? "foveated" : "the full frame in 3 strips")}", inp.Foveated == wantWarp && inp.SplitMode == (wantWarp ? 15 : 3), $"foveated {inp.Foveated} split {inp.SplitMode}");
                check($"compile, {name}: the log line says it", name == "full-frame" ? line.StartsWith("encoding: full frame as rendered, no QP map, no mask") : name == "foveated" ? line.StartsWith("encoding: foveated from the mask of 'Fit'") : line.StartsWith("encoding: full frame, foveated by the encoder's QP map only from the mask of 'Fit'"), line);
            }
            // the form: neither radio checked, a line names the profile, a save keeps it; a click on one of the two replaces it
            AppSettings.Update(x => x.EncodeProfile = "session");
            using (var panel = new SettingsPanel(new AppSettings()))
            {
                panel.Load();
                Label Line(Control c) { foreach (Control k in c.Controls) { if (k is Label l && (l.Text.StartsWith("Lab profile") || l.Text.StartsWith("This choice replaces"))) return l; var r = Line(k); if (r != null) return r; } return null; }
                var note = Line(panel);
                check("the form: no Foveation radio is checked and a line names the lab profile", !panel.ProfFov.Checked && !panel.ProfFull.Checked && !panel.ProfAsRendered.Checked && note != null && note.Visible && note.Text.StartsWith("Lab profile: session"), note?.Text ?? "no line");
                var ok1 = panel.Save(out var pe1);
                check("the form: its save keeps the lab profile", ok1 && new AppSettings().EncodeProfile == "session", pe1 ?? new AppSettings().EncodeProfile);
                panel.ProfFov.Checked = true;
                check("the form: a choice says it replaces the lab profile", note != null && note.Text.StartsWith("This choice replaces the lab profile session"), note?.Text ?? "");
                var ok2 = panel.Save(out var pe2);
                check("the form: a choice replaces it, and the line goes", ok2 && new AppSettings().EncodeProfile == "foveated" && note != null && !note.Visible, pe2 ?? new AppSettings().EncodeProfile);
            }
            AppSettings.Update(x => x.EncodeProfile = "foveated");
            using (var panel = new SettingsPanel(new AppSettings()))
            {
                panel.Load();
                check("the form, an offered profile: the radio is checked as before", panel.ProfFov.Checked && !panel.ProfFull.Checked && !panel.ProfAsRendered.Checked);
            }
            foreach (var full in new[] { "qp-map", "full-split" })
            {
                AppSettings.Update(x => x.EncodeProfile = full);
                using (var panel = new SettingsPanel(new AppSettings()))
                {
                    panel.Load();
                    check($"the form, {full}: the Full frame with QP map radio is checked", !panel.ProfFov.Checked && panel.ProfFull.Checked && !panel.ProfAsRendered.Checked);
                    var okf = panel.Save(out var pef);
                    check($"the form, {full}: a save writes qp-map", okf && new AppSettings().EncodeProfile == "qp-map", pef ?? new AppSettings().EncodeProfile);
                }
            }
            // 2.0.3: the frame as rendered, and the codec
            AppSettings.Update(x => { x.EncodeProfile = "full-frame"; x.Codec = "av1"; x.HevcUnidirB = true; });
            using (var panel = new SettingsPanel(new AppSettings()))
            {
                panel.Load();
                check("the form, full-frame: the Full frame radio is checked", !panel.ProfFov.Checked && !panel.ProfFull.Checked && panel.ProfAsRendered.Checked);
                check("the form, codec av1: the AV1 radio is checked", panel.CodecAv1.Checked && !panel.CodecHevc.Checked);
                check("the form, codec av1: HEVC's unidirectional B-frames box is greyed, and keeps its saved value", !panel.HevcUnidirB.Enabled && panel.HevcUnidirB.Checked);
                panel.CodecHevc.Checked = true;
                check("the form, codec hevc: the box is offered (the GPU's capability unknown or present)", panel.HevcUnidirB.Enabled == (PipelineModel.ReadUnidirBCap() != false));
                panel.HevcUnidirB.Checked = false;
                var okc = panel.Save(out var pec);
                check("the form: a save writes full-frame, the codec and the B-frames box chosen", okc && new AppSettings().EncodeProfile == "full-frame" && new AppSettings().Codec == "hevc" && !new AppSettings().HevcUnidirB, pec ?? $"{new AppSettings().EncodeProfile} {new AppSettings().Codec} {new AppSettings().HevcUnidirB}");
            }
            AppSettings.Update(x => { x.EncodeProfile = "foveated"; x.Codec = "hevc"; x.HevcUnidirB = false; });
            return done();
        }
        // harness/host_errors_check.py: what the host writes to its error output reaches the general log as "[host] ERROR" and the window that started it (HostProcess,
        // SystemCheck). The host is this exe under the name bin\alvr_host.exe (the wrapper copies it): it answers the two command lines below and ends by itself.
        static readonly string[] ChildSays = { "cannot apply the encode profile to session.json: the file is locked", "", "thread 'main' panicked at src\\main.rs:404:13:", "cannot open the OVRShim IPC objects", "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace" };
        static int HostErrorsChild(string[] args)
        {
            if (args.Contains("--system-check")) { Console.Error.WriteLine("NVML: the driver did not answer"); Console.Out.WriteLine("{\"event\":\"system_check\",\"data\":{\"ok\":false,\"reason\":\"no NVIDIA GPU\"}}"); return 0; }
            Console.Out.WriteLine("{\"event\":\"setup_error\",\"data\":{\"message\":\"stand-in\"}}");
            foreach (var l in ChildSays) Console.Error.WriteLine(l);
            return 3;
        }

        static int HostErrorsSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok || detail.Length == 0 ? "" : ": " + detail)); }
            int done() { File.WriteAllText(Path.Combine(outDir, "host_errors.txt"), o.ToString()); return fails == 0 ? 0 : 1; }
            bool standIn = false;
            try { standIn = File.Exists(Paths.Host) && new FileInfo(Paths.Host).Length == new FileInfo(Application.ExecutablePath).Length; } catch { }
            if (!standIn) { check("not run: bin\\alvr_host.exe is not this exe's copy (run it from the folder harness/host_errors_check.py makes)", false); return done(); }
            var h = new HostProcess();
            int code = -99; string ev = null; var said = new List<string>();
            var exited = new System.Threading.ManualResetEvent(false);
            h.OnEvent += (n, d) => ev = n;
            h.OnStderr += l => { lock (said) said.Add(l); };
            h.OnExit += c => { code = c; exited.Set(); };
            var err = h.Start("--host-errors-child");   // started here and waited for: nothing is left running when the self-test ends
            check("the stand-in host starts", err == null, err ?? "");
            check("its exit is raised", exited.WaitOne(20000) && code == 3, "code " + code);
            var want = ChildSays.Where(l => l.Length > 0).ToArray();
            check("the window that listens gets every line", said.Count >= want.Length && want.All(said.Contains), string.Join(" | ", said));
            check("the last line that says something is kept for the window's message (not the note about backtraces)", h.LastError == "cannot open the OVRShim IPC objects", h.LastError ?? "null");
            for (int i = 0; i < 40 && ev == null; i++) System.Threading.Thread.Sleep(50);   // the standard output is read on its own thread: its last event can follow the exit
            check("its events are still read", ev == "setup_error", ev ?? "none");
            var chk = SystemCheck.Run();
            check("the system check still reads its answer", chk != null && chk.TryGetValue("reason", out var why) && (why as string) == "no NVIDIA GPU");
            global::AirFrameXR.Log.Flush();
            string general = ""; try { using (var fs = new FileStream(Path.Combine(Paths.Logs, "AirFrameXR.log"), FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) using (var sr = new StreamReader(fs)) general = sr.ReadToEnd(); } catch { }
            var hostLines = general.Split('\n').Where(l => l.Contains(" [host] ERROR ")).Select(l => l.Trim()).ToList();
            foreach (var l in want) check("general log: [host] ERROR " + l, hostLines.Count(x => x.EndsWith(" [host] ERROR " + l)) == 1, hostLines.Count + " host lines");
            check("general log: the system check's error output too", hostLines.Count(x => x.EndsWith(" [host] ERROR NVML: the driver did not answer")) == 1);
            check("general log: nothing else under [host], no empty line", hostLines.Count == want.Length + 1, string.Join(" | ", hostLines));
            return done();
        }

        // harness/settings_parity_check.py: the windows and the host read config\airframexr.json with the same key names and the same defaults. The fixture
        // (harness/fixtures/settings_parity.json) is the host's side: {"settings": an airframexr.json in which every key the host reads has a valid value that is not
        // its default, "host_defaults": {"<dotted.key>": the host's default, null = absent}, "notes": {"<dotted.key>": why the windows' default differs on purpose}}.
        // The table below is the windows' side: every key AppSettings has a typed property for, and that property.
        sealed class ParityKey
        {
            public Func<AppSettings, object> Get;
            /// the file's value (null = absent) as the property gives it, where the property is not the file's value itself (a text read as a switch, a number kept inside limits, 0 for "not set")
            public Func<object, object> AsProperty = v => v;
        }
        static ParityKey K(Func<AppSettings, object> get, Func<object, object> asProperty = null) { var k = new ParityKey { Get = get }; if (asProperty != null) k.AsProperty = asProperty; return k; }
        static double Dn(object v) => Convert.ToDouble(v, CultureInfo.InvariantCulture);
        static object NotSet0(object v) => v ?? (object)0.0;
        static object Two(object v) { var a = v as System.Collections.IList; if (a == null || a.Count < 2) return null; var r = new[] { (int)Dn(a[0]), (int)Dn(a[1]) }; return r[0] > 0 && r[1] > 0 ? r : null; }
        static readonly Dictionary<string, ParityKey> ParityKeys = new Dictionary<string, ParityKey>
        {
            ["headset.hostname"] = K(s => s.HeadsetHost), ["headset.name"] = K(s => s.HeadsetName), ["headset.ip"] = K(s => s.HeadsetIp),
            ["headset.height_m"] = K(s => s.Height),
            ["video.encode_profile"] = K(s => s.EncodeProfile),
            ["video.hevc_unidir_b"] = K(s => s.HevcUnidirB),
            ["video.codec"] = K(s => s.Codec),
            ["video.split_encode"] = K(s => s.SplitEncode, v => v == null ? null : (object)(Convert.ToString(v, CultureInfo.InvariantCulture) != "off")),   // "3" | "off" in the file, a switch in the windows
            ["video.idle_rgb"] = K(s => s.IdleRgb),
            ["video.frame_gen"] = K(s => s.FrameGen), ["video.frame_gen_rate"] = K(s => s.FrameGenRate), ["video.frame_gen_synthesis"] = K(s => s.FrameGenSynthesis),
            ["video.frame_gen_cap_fps"] = K(s => s.FrameGenCapFps), ["video.frame_gen_recommended"] = K(s => s.FrameGenRecommended),
            ["video.fov_override"] = K(s => s.FovOverride),
            // the tangents: the property's 0 is "not set" (AppSettings.FovOuter), which is the host's absent value
            ["video.fov_outer"] = K(s => s.FovOuter, NotSet0), ["video.fov_inner"] = K(s => s.FovInner, NotSet0), ["video.fov_upper"] = K(s => s.FovUpper, NotSet0), ["video.fov_lower"] = K(s => s.FovLower, NotSet0),
            ["video.fov_for"] = K(s => s.FovFor), ["video.fov_for_headset"] = K(s => s.FovForHeadset),
            ["video.fov_render_quality"] = K(s => s.FovRenderQuality, v => v == null ? null : (object)Math.Max(0, Math.Min(1, Dn(v)))),
            ["video.foveation_manual"] = K(s => s.FoveationManual), ["video.stream_size_manual"] = K(s => s.StreamSizeManual),
            ["video.render_reference_eye"] = K(s => s.RenderReferenceEye, Two), ["video.render_spend_pct"] = K(s => s.RenderSpendPct), ["video.render_allow_above"] = K(s => s.RenderAboveStream),
            ["video.stream_keep_panel_size"] = K(s => s.StreamKeepPanelSize), ["video.stream_fit_window"] = K(s => s.StreamFitWindow),
            ["video.stream_reference_eye"] = K(s => s.StreamReferenceEye, Two), ["video.stream_reference_fov"] = K(s => s.StreamReferenceFov),
            ["video.gpu_keepalive"] = K(s => s.GpuKeepalive, v => v == null ? null : (object)(int)Dn(v)),
            ["system.power_plan"] = K(s => s.PowerPlan),
            ["audio.mute_pc"] = K(s => s.MuteSpeakers), ["audio.capture"] = K(s => s.AudioCapture, v => v == null ? null : (object)(v as string == "device" ? "device" : "process")),
            ["debug"] = K(s => s.Debug),
            ["display.gamma"] = K(s => s.Gamma), ["display.brightness"] = K(s => s.Brightness), ["display.contrast"] = K(s => s.Contrast), ["display.saturation"] = K(s => s.Saturation),
            ["display.sharpening"] = K(s => s.Sharpening), ["display.height_mode"] = K(s => s.HeightMode), ["display.mirror_desktop"] = K(s => s.MirrorDesktop),
            ["controls.recenter_key"] = K(s => s.RecenterKey), ["chroma.asked"] = K(s => s.ChromaAsked), ["logs.auto_delete_uninstalled"] = K(s => s.AutoDeleteGameLogs),
        };

        /// the same value: numbers by value, lists element by element, null only with null
        static bool SameValue(object a, object b)
        {
            if (a == null || b == null) return a == null && b == null;
            if (a is bool || b is bool) return a is bool x && b is bool y && x == y;
            if (a is string || b is string) return a is string p && b is string q && p == q;
            if (a is System.Collections.IEnumerable ea && b is System.Collections.IEnumerable eb)
            {
                var la = ea.Cast<object>().ToList(); var lb = eb.Cast<object>().ToList();
                return la.Count == lb.Count && Enumerable.Range(0, la.Count).All(i => SameValue(la[i], lb[i]));
            }
            if (a is System.Collections.IEnumerable || b is System.Collections.IEnumerable || a is Dictionary<string, object> || b is Dictionary<string, object>) return false;
            try { return Math.Abs(Dn(a) - Dn(b)) <= 1e-9; } catch { return false; }
        }
        static string Show(object v) { try { return J.Serialize(v); } catch { return Convert.ToString(v, CultureInfo.InvariantCulture); } }

        static int SettingsParitySelfTest(string fixture, string outDir)
        {
            var o = new StringBuilder(); int fails = 0, checkedKeys = 0;
            void check(string name, bool ok, string detail = "") { if (!ok) fails++; o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {name}" + (ok || detail.Length == 0 ? "" : ": " + detail)); }
            int done() { File.WriteAllText(Path.Combine(outDir, "settings_parity.txt"), o.ToString()); return fails == 0 ? 0 : 1; }
            Dictionary<string, object> root;
            try { root = J.Parse(File.ReadAllText(fixture)); } catch (Exception e) { check("the fixture reads", false, e.Message); return done(); }
            var settings = J.Obj(root, "settings"); var defaults = J.Obj(root, "host_defaults"); var notes = J.Obj(root, "notes") ?? new Dictionary<string, object>();
            check("the fixture has \"settings\" and \"host_defaults\"", settings != null && defaults != null);
            if (settings == null || defaults == null) return done();
            var given = new AppSettings { Root = settings };                              // the windows over the fixture's file
            var none = new AppSettings { Root = new Dictionary<string, object>() };       // the windows over an empty file
            foreach (var kv in ParityKeys.OrderBy(k => k.Key, StringComparer.Ordinal))
            {
                var key = kv.Key; var inFile = J.Get(settings, key);
                if (inFile == null) { o.AppendLine($"INFO {key}: a window property, not in the fixture's settings (the host does not read it, or the fixture leaves it out)"); continue; }
                checkedKeys++;
                object got, want;
                try { got = kv.Value.Get(given); want = kv.Value.AsProperty(inFile); } catch (Exception e) { check($"{key}: the fixture's value through the window's property", false, e.Message); continue; }
                check($"{key}: the windows read the fixture's value", SameValue(got, want), $"the windows read {Show(got)}, the file has {Show(inFile)}" + (SameValue(kv.Value.Get(none), got) ? " (the windows' default: another key name?)" : ""));
                if (!defaults.ContainsKey(key)) { o.AppendLine($"INFO {key}: no host default in the fixture (not compared)"); continue; }
                object mine, host;
                try { mine = kv.Value.Get(none); host = kv.Value.AsProperty(defaults[key]); } catch (Exception e) { check($"{key}: the defaults", false, e.Message); continue; }
                bool same = SameValue(mine, host);
                if (!same && notes.ContainsKey(key)) o.AppendLine($"INFO {key}: the windows' default {Show(mine)}, the host's {Show(defaults[key])}: {notes[key]}");
                else check($"{key}: the same default with no file" + (same && notes.ContainsKey(key) ? " (the fixture's note is not needed: the windows' " + Show(mine) + " is the host's default)" : ""), same, $"the windows {Show(mine)}, the host {Show(defaults[key])} (a note in the fixture says when that is on purpose)");
            }
            // what the fixture has and no window property reads: listed, not failed (the windows read some keys straight from the tree, and some are the host's alone)
            var leaves = new List<string>();
            void Walk(Dictionary<string, object> d, string prefix)
            {
                foreach (var kv in d)
                {
                    var key = prefix + kv.Key;
                    if (ParityKeys.ContainsKey(key)) continue;
                    if (kv.Value is Dictionary<string, object> sub && sub.Count > 0 && !defaults.ContainsKey(key)) Walk(sub, key + "."); else leaves.Add(key);
                }
            }
            Walk(settings, "");
            foreach (var key in leaves.OrderBy(k => k, StringComparer.Ordinal)) o.AppendLine($"INFO {key}: no window property (not compared)");
            foreach (var key in notes.Keys.Where(k => !ParityKeys.ContainsKey(k)).OrderBy(k => k, StringComparer.Ordinal)) o.AppendLine($"INFO {key}: a note in the fixture, no window property");
            check("the fixture holds keys the windows have a property for", checkedKeys > 0, "none of the " + ParityKeys.Count + " keys of the table is in the fixture's settings");
            o.AppendLine($"INFO {checkedKeys} of the {ParityKeys.Count} window properties compared, {leaves.Count} fixture keys without one");
            return done();
        }

        static FwReport DemoFirewall()
        {
            var r = new FwReport { State = FirewallState.Allowed, Headline = "Windows Firewall lets this folder's alvr_host.exe in. 3 leftover rule(s) can be removed." };
            r.Rules.Add(new FwRule { Name = "{1}", DisplayName = "AirFrameXR (alvr_host)", Direction = "Inbound", Action = "Allow", Profile = "Any", Protocol = "Any", Enabled = true, InPlace = true, Status = "in place: lets this folder in", Program = @"C:\Users\Someone With A Long Name\Downloads\AirFrameXR-0.5\AirFrameXR\bin\alvr_host.exe" });
            r.Rules.Add(new FwRule { Name = "{2}", DisplayName = "alvr_host.exe", Direction = "Inbound", Action = "Allow", Profile = "Public", Protocol = "TCP", Enabled = true, Propose = true, Status = "redundant: the rule above already covers all protocols", Program = @"C:\x\alvr_host.exe" });
            r.Rules.Add(new FwRule { Name = "{3}", DisplayName = "alvr_host.exe", Direction = "Inbound", Action = "Allow", Profile = "Public", Protocol = "UDP", Enabled = true, Propose = true, Status = "stale: the file is gone (C:\\Old\\AirFrameXR\\bin\\alvr_host.exe)", Program = @"C:\Old\alvr_host.exe" });
            r.Rules.Add(new FwRule { Name = "{4}", DisplayName = "ALVR Streamer (other copy)", Direction = "Inbound", Action = "Allow", Profile = "Private, Public", Protocol = "Any", Enabled = true, Status = "another copy of alvr_host.exe (left alone)", Program = @"D:\ALVR\alvr_host.exe" });
            return r;
        }

        /// Text of every visible control, one line each, in tree order: what a person would read in the window.
        static void DumpControls(Control c, StringBuilder o, int depth)
        {
            if (!c.Visible) return;
            var t = (c is Label || c is ButtonBase || c is GroupBox) ? c.Text : "";
            string kind = c is CheckBox cb ? "check[" + (cb.Checked ? "x" : " ") + "]" : c is RadioButton ? "radio" : c is Button ? "button" : c is LinkLabel ? "link" : c is Label ? "label" : c is GroupBox ? "group" : c.GetType().Name;
            if (c is ToggleSwitch ts) o.AppendLine(new string(' ', depth) + "switch " + (c.AccessibleName ?? "") + " " + (ts.Checked ? "on" : "off"));
            else if (t.Length > 0) o.AppendLine(new string(' ', depth) + kind + " " + t.Replace("\r", "").Replace("\n", " / "));
            if (c is ListBox lb) foreach (var it in lb.Items) o.AppendLine(new string(' ', depth) + "item " + it);
            if (c is ListView lv) foreach (ListViewItem r in lv.Items) o.AppendLine(new string(' ', depth) + "row " + string.Join("|", r.SubItems.Cast<ListViewItem.ListViewSubItem>().Select(x => x.Text)));
            foreach (Control k in c.Controls) DumpControls(k, o, depth + 1);
        }

        /// harness/performance_check.py: the Statistics page on the fixture records, as text.
        static int DumpPerformance(string game, string outDir)
        {
            var o = new StringBuilder();
            using (var f = new MainForm(null, MainForm.Tab.Statistics, game: game))
            {
                f.StartPosition = FormStartPosition.Manual; f.Location = new Point(0, 0); f.ShowInTaskbar = false; f.Opacity = 0;
                f.Show();
                DumpControls(f.Statistics, o, 0);
            }
            File.WriteAllText(Path.Combine(outDir, "performance.txt"), o.ToString());
            return 0;
        }

        /// One JSON object per line: {"event":...,"data":{...}} goes to StreamerPage.HostEvent (the function the live host drives); {"dump":"label"} writes the window's text
        /// under that label. The last state is always dumped, and a screenshot written.
        static int Replay(string file, string outDir)
        {
            var o = new StringBuilder();
            Ui.WorkAreaOverride = new Rectangle(0, 0, 3840, 2100);   // a big pretend screen: window sizes are the content's, never the builder's screen
            using (var w = new MainForm(null))
            {
                var f = w.Streamer;
                w.StartPosition = FormStartPosition.Manual; w.Location = new Point(0, 0); w.ShowInTaskbar = false; w.Opacity = 0;
                w.Show();   // no message loop: Shown (which would start the streamer) never runs
                void dump(string label) { o.AppendLine("== " + label); o.AppendLine("clientsize " + w.ClientSize.Width + "x" + w.ClientSize.Height + " at " + w.Location.X + "," + w.Location.Y); DumpControls(w, o, 0); }
                int n = 0;
                foreach (var line in File.ReadAllLines(file))
                {
                    if (line.Trim().Length == 0 || line.TrimStart().StartsWith("#")) continue;
                    var d = global::AirFrameXR.Json.Parse(line);
                    n++;
                    if (d.TryGetValue("dump", out var lab)) { dump(Convert.ToString(lab)); foreach (var c in f.Sent) o.AppendLine("sent " + c); continue; }
                    if (d.TryGetValue("ui", out var ui)) { f.Sent.Clear(); f.UiAction(Convert.ToString(ui), d.TryGetValue("value", out var uv) ? Convert.ToString(uv) : ""); continue; }
                    if (!d.TryGetValue("event", out var ev)) continue;
                    f.HostEvent(Convert.ToString(ev), d.TryGetValue("data", out var x) ? x as Dictionary<string, object> : null);
                }
                dump("end");
                o.AppendLine("range height " + f.HeightMin.ToString(CultureInfo.InvariantCulture) + " " + f.HeightMax.ToString(CultureInfo.InvariantCulture));
                try { using (var bmp = new Bitmap(w.Width, w.Height)) { w.DrawToBitmap(bmp, new Rectangle(0, 0, w.Width, w.Height)); bmp.Save(Path.Combine(outDir, "replay.png"), ImageFormat.Png); } } catch { }
            }
            File.WriteAllText(Path.Combine(outDir, "replay.txt"), o.ToString());
            return 0;
        }

        // harness/center_check.py: a window that starts centred (CenterScreen) is centred on its screen's work area once its content has sized it
        static int CenterSelfTest(string outDir)
        {
            var o = new StringBuilder(); int fails = 0;
            foreach (var make in new Func<Form>[] { () => new MainForm(null), () => new MainForm(null, MainForm.Tab.Statistics, game: "Cyberpunk2077.exe") })
                using (var f = make())
                {
                    f.Opacity = 0; f.ShowInTaskbar = false; f.Show();
                    var wa = Screen.FromControl(f).WorkingArea;
                    int dx = (f.Left + f.Width / 2) - (wa.Left + wa.Width / 2), dy = (f.Top + f.Height / 2) - (wa.Top + wa.Height / 2);
                    bool ok = Math.Abs(dx) <= 2 && (Math.Abs(dy) <= 2 || f.Height >= wa.Height - 2) && f.Left >= wa.Left && f.Top >= wa.Top && f.Right <= wa.Right && f.Bottom <= wa.Bottom;
                    if (!ok) fails++;
                    o.AppendLine($"CHECK {(ok ? "PASS" : "FAIL")} {f.GetType().Name}: window {f.Bounds}, work area {wa}, off centre ({dx},{dy})");
                }
            File.WriteAllText(Path.Combine(outDir, "center.txt"), o.ToString());
            return fails == 0 ? 0 : 1;
        }

        [STAThread]
        static int Main(string[] args)
        {
            if (args.Contains("--host-errors-child") || (args.Contains("--system-check") && string.Equals(Path.GetFileName(Application.ExecutablePath), "alvr_host.exe", StringComparison.OrdinalIgnoreCase))) return HostErrorsChild(args);   // this exe as the stand-in host of --host-errors-selftest
            Ui.Quiet = true;   // no message box of the windows' own accord: nobody is there to close it
            global::AirFrameXR.Log.Component = "uitest";   // the UI log (logs\\ui\\<time>-uitest.log) carries one line per case and per finding; harness/ui_matrix.py fetches it
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            string Arg(string k) { for (int i = 0; i + 1 < args.Length; i++) if (args[i] == k) return args[i + 1]; return null; }
            Lang.Apply(Arg("--lang") ?? "en");   // English unless asked (the selectors below look for English texts); the fixture config's choice is not read
            var outDir = Arg("--out") ?? Path.Combine(Paths.Dir, "uitest");
            if (Arg("--profiles") is string profDir) HmdProfiles.ShippedDirOverride = Path.GetFullPath(profDir);   // the shipped profiles, as an install has them (README pictures)
            var showCase = args.Contains("--show-streamer") ? "streamer-clean" : Arg("--show");   // a person looks at a window as the matrix renders it (its demo state, no host); closes with the window
            if (showCase != null)
            {
                var c = Cases().FirstOrDefault(x => x.Name == showCase);
                if (c == null) { Console.Error.WriteLine("no such case: " + showCase); return 2; }
                StreamerPage.NoHost = true;   // the demo state stays: no streamer is started from the test folder
                var f = c.Make(); f.StartPosition = FormStartPosition.CenterScreen;
                f.Shown += (o, e) => c.Prepare?.Invoke(f);
                Application.Run(f); return 0;
            }
            Directory.CreateDirectory(outDir);
            var only = Arg("--only");
            if (args.Contains("--advice-selftest")) return AdviceSelfTest(outDir);
            if (args.Contains("--lang-selftest")) return LangSelfTest(outDir);
            if (Arg("--measure") is string measureCode) return MeasureTexts(outDir, measureCode);
            if (Arg("--compare") is string cmpA) return ComparePngs(cmpA, args[Array.IndexOf(args, "--compare") + 2], outDir);
            var dump = args.Contains("--dump");   // 2.0.2: each render's controls (path, bounds, text) beside its PNG: harness/i18n_audit.py compares languages
            if (args.Contains("--settings-save-selftest")) return SettingsSaveSelfTest(outDir);
            if (Arg("--settings-change-selftest") is string changeCases) return SettingsChangeSelfTest(changeCases, outDir);   // harness/settings_change_check.py
            if (args.Contains("--settings-unsaved-selftest")) return SettingsUnsavedSelfTest(outDir);                         // harness/settings_change_check.py
            if (args.Contains("--host-errors-selftest")) return HostErrorsSelfTest(outDir);
            var parity = Arg("--settings-parity-selftest");   // harness/settings_parity_check.py: the fixture's path
            if (parity != null) return SettingsParitySelfTest(parity, outDir);
            if (args.Contains("--center-selftest")) return CenterSelfTest(outDir);
            var rmCases = Arg("--ratemap-selftest");   // harness/ratemap_check.py: the C# rate-map foveation (PipelineModel.RateMapFoveation) against the Python oracle
            if (rmCases != null)
            {
                var lines = new List<string>(); var ic = CultureInfo.InvariantCulture;
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(rmCases));
                var rm = global::AirFrameXR.PipelineModel.RateMapFoveation.FromProfile(global::AirFrameXR.Json.Parse(File.ReadAllText(Convert.ToString(root["profile"]))));
                double[] Arr(object o) => ((object[])o).Select(x => Convert.ToDouble(x, ic)).ToArray();
                foreach (var o in (object[])root["cases"])
                {
                    var c = (Dictionary<string, object>)o; var view = Arr(c["view"]); var eyeD = Arr(c["eye"]); var eye = new[] { (int)eyeD[0], (int)eyeD[1] }; var m = Convert.ToDouble(c["m"], ic);
                    var rule = global::AirFrameXR.PipelineModel.RateMapFoveation.RuleGeometry(view, rm);
                    var zl = global::AirFrameXR.PipelineModel.RateMapFoveation.ZeroLoss(view, eye, rm, m);
                    var de = global::AirFrameXR.PipelineModel.RateMapFoveation.DensityEye(view, rm, 1.0, null);
                    string J(double[] v) => string.Join(",", v.Select(x => x.ToString("0.0000", ic)));
                    lines.Add($"{c["name"]}|rule={J(rule)}|zero={J(zl)}|density={de[0]}x{de[1]}");
                }
                File.WriteAllLines(Path.Combine(outDir, "ratemap.txt"), lines);
                return 0;
            }
            var mildCases = Arg("--milder-selftest");   // harness/milder_check.py: the foveation the stream gets (RateMapFoveation.Milder), case by case
            if (mildCases != null)
            {
                var lines = new List<string>(); var ic = CultureInfo.InvariantCulture;
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(mildCases));
                var rm = global::AirFrameXR.PipelineModel.RateMapFoveation.FromProfile(global::AirFrameXR.Json.Parse(File.ReadAllText(Convert.ToString(root["profile"]))));
                double[] Arr(object o) => ((object[])o).Select(x => Convert.ToDouble(x, ic)).ToArray();
                foreach (var o in (object[])root["cases"])
                {
                    var c = (Dictionary<string, object>)o; var view = Arr(c["view"]); var eyeD = Arr(c["eye"]); var eye = new[] { (int)eyeD[0], (int)eyeD[1] };
                    var win = c.ContainsKey("window") && c["window"] != null ? Arr(c["window"]) : null;
                    var g = global::AirFrameXR.PipelineModel.RateMapFoveation.Milder(view, eye, rm, win);
                    lines.Add(c["name"] + "|" + string.Join(",", g.Select(x => x.ToString("0.0000", ic))));
                }
                File.WriteAllLines(Path.Combine(outDir, "milder.txt"), lines);
                return 0;
            }
            if (args.Contains("--session-compile-selftest"))   // harness/session_compile_check.py: SessionCompiler over the config\ folder next to this exe (session.base.json, airframexr.json, airframexr_views.json, the live session.json)
            {
                var line = global::AirFrameXR.SessionCompiler.Compile(new global::AirFrameXR.AppSettings(), global::AirFrameXR.AppSettings.ReadClientFov());
                File.WriteAllText(Path.Combine(outDir, "session_compile.txt"), line ?? "null");
                return 0;
            }
            var planCases = Arg("--render-plan-selftest");   // harness/render_plan_check.py: PipelineModel.RenderPlan against the Python oracle
            if (planCases != null)
            {
                var lines = new List<string>(); var ic = CultureInfo.InvariantCulture;
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(planCases));
                double[] Arr(object o) => ((object[])o).Select(x => Convert.ToDouble(x, ic)).ToArray();
                foreach (var o in (object[])root["cases"])
                {
                    var c = (Dictionary<string, object>)o;
                    int[] I(object x) { var a2 = Arr(x); return new[] { (int)a2[0], (int)a2[1] }; }
                    var p = global::AirFrameXR.PipelineModel.RenderPlan.Make(I(c["reference"]), Arr(c["declared"]), Arr(c["box"]), I(c["stream"]), Convert.ToDouble(c["pct"], ic), Convert.ToBoolean(c["above"]));
                    string Z(int[] z) => z[0] + "x" + z[1];
                    lines.Add(c["name"] + "|" + (p == null ? "null" : $"q={p.Quality.ToString("0.000", ic)};chosen={Z(p.Chosen)};floor={Z(p.Floor)};ceiling={Z(p.Ceiling)};p4p={Z(p.PixelForPixel)};floorpct={p.FloorPct.ToString("0.00", ic)};maxpct={p.MaxPct.ToString("0.00", ic)};chosenpct={p.ChosenPct.ToString("0.00", ic)};saving={p.SavingPct.ToString("0.00", ic)}"));
                }
                File.WriteAllLines(Path.Combine(outDir, "render_plan.txt"), lines);
                return 0;
            }
            var tlLog = Arg("--log-timeline-selftest");   // harness/log_timeline_check.py: what the stats window reads from the general log, for a game
            if (tlLog != null)
            {
                var lines = new List<string>();
                foreach (var exe in (Arg("--exes") ?? "").Split(','))
                {
                    var r = System.IO.Directory.Exists(tlLog) ? global::AirFrameXR.LogTimeline.ForGame(tlLog, exe) : global::AirFrameXR.LogTimeline.Last(tlLog, exe);   // a folder = the logs folder (run logs first), a file = a general log
                    lines.Add(r == null ? exe + "|none" : string.Format(CultureInfo.InvariantCulture, "{0}|start={1:yyyy-MM-dd HH:mm:ss}|end={2:yyyy-MM-dd HH:mm:ss}|ended={3}|perf={4}|gpu={5}|app_max={6:0.0}|gpu_max={7:0}", exe, r.Start, r.End, r.Ended, r.PerfT.Count, r.GpuT.Count, r.App.Count > 0 ? r.App.Max() : 0, r.GpuMb.Count > 0 ? r.GpuMb.Max() : 0));
                }
                Directory.CreateDirectory(outDir); File.WriteAllLines(Path.Combine(outDir, "log_timeline.txt"), lines);
                return 0;
            }
            var ocDir = Arg("--opencomposite-selftest");   // harness/opencomposite_check.py: the switch with the package's DLLs, in a temporary folder, never the real OpenVR files
            if (ocDir != null)
            {
                var lines = new List<string>();
                var tmp = Path.Combine(ocDir, "oc"); Directory.CreateDirectory(tmp);
                global::AirFrameXR.OpenComposite.Root = Path.Combine(tmp, "opencomposite");
                global::AirFrameXR.OpenComposite.VrPath = Path.Combine(tmp, "openvr", "openvrpaths.vrpath");
                Directory.CreateDirectory(Path.GetDirectoryName(global::AirFrameXR.OpenComposite.VrPath));
                File.WriteAllText(global::AirFrameXR.OpenComposite.VrPath, "{\n\t\"config\" : [ \"C:\\\\x\" ],\n\t\"external_drivers\" : [ \"C:\\\\Games\\\\ALVR\" ],\n\t\"jsonid\" : \"vrpathreg\",\n\t\"runtime\" : [ \"C:\\\\Steam\\\\SteamVR\" ],\n\t\"version\" : 1\n}\n");
                string R() => string.Join(";", global::AirFrameXR.OpenComposite.Runtimes());
                lines.Add("start|active=" + global::AirFrameXR.OpenComposite.Active + "|installed=" + global::AirFrameXR.OpenComposite.Installed + "|runtime=" + R());
                lines.Add("enable_without_bundle|" + global::AirFrameXR.OpenComposite.Enable());
                var oc = global::AirFrameXR.OpenComposite.Root; Directory.CreateDirectory(Path.Combine(oc, "bin"));
                foreach (var dll in new[] { "vrclient.dll", "vrclient_x64.dll" }) File.Copy(Path.Combine(ocDir, "bundle", dll), Path.Combine(oc, "bin", dll), true);   // what the package ships
                lines.Add("bundle|installed=" + global::AirFrameXR.OpenComposite.Installed + "|dll32=" + new FileInfo(Path.Combine(oc, "bin", "vrclient.dll")).Length + "|dll64=" + new FileInfo(Path.Combine(oc, "bin", "vrclient_x64.dll")).Length);
                lines.Add("enable|" + (global::AirFrameXR.OpenComposite.Enable() ?? "ok") + "|active=" + global::AirFrameXR.OpenComposite.Active + "|runtime=" + R());
                var after = global::AirFrameXR.Json.Load(global::AirFrameXR.OpenComposite.VrPath);
                lines.Add("kept_keys|" + string.Join(",", after.Keys.OrderBy(k => k)) + "|backup=" + File.Exists(global::AirFrameXR.OpenComposite.VrPath + ".airframexr.bak"));
                lines.Add("enable_twice|" + (global::AirFrameXR.OpenComposite.Enable() ?? "ok") + "|runtime=" + R());
                lines.Add("disable|" + (global::AirFrameXR.OpenComposite.Disable() ?? "ok") + "|active=" + global::AirFrameXR.OpenComposite.Active + "|runtime=" + R());
                // SteamVR puts itself back in front when it starts ([SteamVR, ours]): OpenVR loads the first entry, so the switch reads off, and on puts us first again
                global::AirFrameXR.OpenComposite.Enable();
                var vr = global::AirFrameXR.Json.Load(global::AirFrameXR.OpenComposite.VrPath);
                vr["runtime"] = new object[] { "C:\\Steam\\SteamVR", global::AirFrameXR.OpenComposite.Root };
                global::AirFrameXR.Json.Save(global::AirFrameXR.OpenComposite.VrPath, vr);
                lines.Add("steamvr_front|active=" + global::AirFrameXR.OpenComposite.Active + "|runtime=" + R());
                lines.Add("enable_over_steamvr|" + (global::AirFrameXR.OpenComposite.Enable() ?? "ok") + "|active=" + global::AirFrameXR.OpenComposite.Active + "|runtime=" + R());
                lines.Add("disable_after|" + (global::AirFrameXR.OpenComposite.Disable() ?? "ok") + "|active=" + global::AirFrameXR.OpenComposite.Active + "|runtime=" + R());
                File.WriteAllLines(Path.Combine(ocDir, "opencomposite.txt"), lines);
                return 0;
            }
            var raceSecs = Arg("--json-race-selftest");   // harness/json_atomic_check.py: a writer saves a 20 KB JSON as fast as it can while a reader opens it the way the host does (share read/write/delete) and parses it
            if (raceSecs != null)
            {
                var lines = new List<string>(); int secs = int.Parse(raceSecs, CultureInfo.InvariantCulture);
                var dict = new Dictionary<string, object>(); for (int i = 0; i < 600; i++) dict["key" + i] = new Dictionary<string, object> { ["a"] = i, ["gamma"] = 1.5, ["text"] = new string('x', 12) };
                foreach (var strategy in new[] { 0, 1 })
                {
                    global::AirFrameXR.Json.SaveStrategy = strategy;
                    var path = Path.Combine(outDir, "race_" + strategy + ".json"); Directory.CreateDirectory(outDir); global::AirFrameXR.Json.Save(path, dict);
                    long writes = 0, reads = 0, missing = 0, bad = 0, other = 0; bool stop = false;
                    var writer = new System.Threading.Thread(() => { while (!stop) { try { global::AirFrameXR.Json.Save(path, dict); writes++; } catch { other++; } } });
                    var reader = new System.Threading.Thread(() => { while (!stop) { System.Threading.Thread.Sleep(1); try { string t; using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) using (var sr = new StreamReader(fs)) t = sr.ReadToEnd(); reads++; if (t.Length < 1000 || !t.TrimEnd().EndsWith("}")) bad++; } catch (FileNotFoundException) { missing++; } catch (DirectoryNotFoundException) { missing++; } catch { other++; } } });
                    writer.Start(); reader.Start(); System.Threading.Thread.Sleep(secs * 1000); stop = true; writer.Join(); reader.Join();
                    lines.Add($"{(strategy == 0 ? "File.Replace" : "MoveFileEx")}|writes={writes}|reads={reads}|file_missing={missing}|partial={bad}|other_errors={other}");
                }
                File.WriteAllLines(Path.Combine(outDir, "json_race.txt"), lines);
                return 0;
            }
            var replay = Arg("--replay");   // harness/streamer_events.py: feed host events to the streamer window and dump what it shows
            if (replay != null) return Replay(replay, outDir);
            var perfGame = Arg("--dump-performance");
            if (perfGame != null) return DumpPerformance(perfGame, outDir);
            var statsCases = Arg("--stats-lines");   // harness/performance_check.py: the Statistics page's split encoding and sharpness lines on made-up records
            if (statsCases != null)
            {
                var doc = global::AirFrameXR.Json.Load(statsCases);
                var profiles = (doc["profiles"] as object[] ?? new object[0]).OfType<string>().SelectMany(p => HmdProfiles.Parse(File.ReadAllText(p), Path.GetFileName(p))).ToList();
                var lines = new List<string>();
                foreach (var c in (doc["split"] as object[] ?? new object[0]).OfType<Dictionary<string, object>>())
                {
                    var r = StatsPage.SplitLine(global::AirFrameXR.Json.Obj(c, "nvenc"));
                    lines.Add("split " + global::AirFrameXR.Json.Text(c, "name") + " " + r.State + " " + (r.Text ?? "-"));
                }
                foreach (var c in (doc["sharp"] as object[] ?? new object[0]).OfType<Dictionary<string, object>>())
                    lines.Add("sharp " + global::AirFrameXR.Json.Text(c, "name") + " " + (StatsPage.SharpnessLine(global::AirFrameXR.Json.Obj(c, "session"), profiles) ?? "-"));
                File.WriteAllLines(Path.Combine(outDir, "stats_lines.txt"), lines);
                return 0;
            }
            var exportTo = Arg("--export-selftest");   // harness/export_logs.py: the export to a path with no dialog; lists the entries
            if (exportTo != null)
            {
                Log.Write("INFO", "export selftest");   // makes sure a general log exists
                var names = LogExport.Write(exportTo, Arg("--game"));
                File.WriteAllLines(Path.Combine(outDir, "export.txt"), names.Concat(new[] { "open_forms=" + Application.OpenForms.Count }));
                return 0;
            }
            if (Arg("--encoding-selftest") != null)   // harness/encoding_radios_check.py: the Encoding radio buttons are one group (both could be checked before 1.0.1)
            {
                var panel = new SettingsPanel(new AppSettings());
                var found = new List<RadioButton>();
                void Walk(Control c) { foreach (Control k in c.Controls) { if (k is RadioButton rb && (rb.Text.StartsWith("Foveated") || rb.Text.StartsWith("Full frame"))) found.Add(rb); Walk(k); } }
                Walk(panel);
                // 2.0.3: three Foveation radios (Foveated, Full frame with QP map, Full frame) and the codec's two, each set one group
                RadioButton fov = panel.ProfFov, full = panel.ProfFull, asr = panel.ProfAsRendered;
                var lines = new List<string> { "radios=" + found.Count };
                string st() => $"fov={fov.Checked} full={full.Checked} asr={asr.Checked}";
                fov.Checked = true; full.Checked = true; lines.Add("full_then: " + st());
                asr.Checked = true; lines.Add("asr_then: " + st());
                fov.Checked = true; lines.Add("fov_then: " + st());
                panel.CodecAv1.Checked = true; panel.CodecHevc.Checked = true; lines.Add($"codec_then: hevc={panel.CodecHevc.Checked} av1={panel.CodecAv1.Checked}");
                File.WriteAllLines(Path.Combine(outDir, "encoding.txt"), lines);
                return 0;
            }
            if (Arg("--mask-choice-selftest") != null)   // harness/mask_compile_check.py (1.4-foundation F4): the settings panel over the config\ next to this exe
            {
                var panel = new SettingsPanel(new AppSettings());
                panel.Load();
                var ic = CultureInfo.InvariantCulture;
                var six = new[] { panel.Fcx, panel.Fcy, panel.Fsx, panel.Fsy, panel.Frx, panel.Fry };
                var lines = new List<string> { "fov_text=" + panel.ProfFov.Text, "full_text=" + panel.ProfFull.Text, "fov_checked=" + panel.ProfFov.Checked,
                    "fields_enabled=" + string.Join(",", six.Select(n => n.Enabled)), "fields=" + string.Join(",", six.Select(n => ((double)n.Value).ToString("0.00", ic))) };
                File.WriteAllLines(Path.Combine(outDir, "mask_choice.txt"), lines);
                return 0;
            }
            var vgReport = Arg("--vr-guard-report");   // harness/vr_guard_check.py --shots: the report window of one case (--case), rendered into --screenshot
            if (vgReport != null)
            {
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(vgReport));
                var cases = root.TryGetValue("cases", out var co) ? co as object[] ?? new object[0] : new object[0];
                var want = Arg("--case");
                foreach (var o in cases)
                {
                    if (!(o is Dictionary<string, object> c) || Convert.ToString(c["name"]) != want) continue;
                    var run = c.TryGetValue("run", out var ro) ? ro as Dictionary<string, object> : null;
                    var cx = c.TryGetValue("ctx", out var xo) ? xo as Dictionary<string, object> : new Dictionary<string, object>();
                    string Cs(string k, string def) => cx != null && cx.TryGetValue(k, out var v) && v != null ? Convert.ToString(v, CultureInfo.InvariantCulture) : def;
                    var ctx = new VrGuardRules.Context { Synthesis = Cs("synthesis", "neural"), StreamDensity = Cs("density", "balanced"),
                        Kind = Cs("kind", "vision") == "quest" ? HeadsetKind.Quest : HeadsetKind.VisionPro, SmoothMotion = Cs("smooth", "false") == "true",
                        BitrateMbps = double.Parse(Cs("bitrate", "NaN"), CultureInfo.InvariantCulture), StreamSizeManual = Cs("kind", "vision") == "quest" || Cs("manual", "false") == "true", EncodeProfile = Cs("profile", "foveated"),
                        Hags = int.Parse(Cs("hags", "-1"), CultureInfo.InvariantCulture), RepeatPattern = Cs("repeat", "false").ToLowerInvariant() == "true",
                        HeadsetEye = Cs("headset_eye", "") is var he && he.Contains("x") ? he.Split('x').Select(int.Parse).ToArray() : null,
                        OfferedRates = Cs("rates", "") is var rs && rs.Length > 0 ? rs.Split(',').Select(x => double.Parse(x, CultureInfo.InvariantCulture)).ToArray() : null };
                    var found = VrGuardRules.Diagnose(run, ctx);
                    var f = new VrGuardForm("VR guard: Gears5.exe, 24.0 min, 30 Nov 21:28", found, (k, v) => "Saved: it takes effect at the next streamer start.");
                    Ui.ScreenshotWhenShown(f, 700);
                    Application.Run(f);
                    return 0;
                }
                return 1;
            }
            var vgCases = Arg("--vr-guard-selftest");   // harness/vr_guard_check.py: VrGuardRules.Diagnose on run records (docs/PLAN_VR_GUARD.md), case by case
            if (vgCases != null)
            {
                var lines = new List<string>();
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(vgCases));
                var cases = root.TryGetValue("cases", out var co) ? co as object[] ?? new object[0] : new object[0];
                foreach (var o in cases)
                {
                    if (!(o is Dictionary<string, object> c)) continue;
                    var run = c.TryGetValue("run", out var ro) ? ro as Dictionary<string, object> : null;
                    var cx = c.TryGetValue("ctx", out var xo) ? xo as Dictionary<string, object> : new Dictionary<string, object>();
                    string Cs(string k, string def) => cx != null && cx.TryGetValue(k, out var v) && v != null ? Convert.ToString(v, CultureInfo.InvariantCulture) : def;
                    var ctx = new VrGuardRules.Context { Synthesis = Cs("synthesis", "neural"), StreamDensity = Cs("density", "balanced"),
                        Kind = Cs("kind", "vision") == "quest" ? HeadsetKind.Quest : HeadsetKind.VisionPro, SmoothMotion = Cs("smooth", "false") == "True" || Cs("smooth", "false") == "true",
                        BitrateMbps = double.Parse(Cs("bitrate", "NaN"), CultureInfo.InvariantCulture), StreamSizeManual = Cs("kind", "vision") == "quest" || Cs("manual", "false") == "true", EncodeProfile = Cs("profile", "foveated"),
                        Hags = int.Parse(Cs("hags", "-1"), CultureInfo.InvariantCulture), RepeatPattern = Cs("repeat", "false").ToLowerInvariant() == "true",
                        HeadsetEye = Cs("headset_eye", "") is var he && he.Contains("x") ? he.Split('x').Select(int.Parse).ToArray() : null,
                        OfferedRates = Cs("rates", "") is var rs && rs.Length > 0 ? rs.Split(',').Select(x => double.Parse(x, CultureInfo.InvariantCulture)).ToArray() : null };
                    var found = VrGuardRules.Diagnose(run, ctx);
                    var ids = string.Join(",", found.Select(f => f.Id + (f.LogOnly ? "~" : f.Consequence ? "*" : "")));   // ~ = log only (no lever), * = a consequence
                    var keys = string.Join(",", found.Where(f => f.SettingKey != null).Select(f => f.SettingKey + "=" + Convert.ToString(f.SettingValue, CultureInfo.InvariantCulture)));
                    lines.Add($"{c["name"]}|ids={ids}|keys={keys}|alert={(VrGuardRules.AnyAlert(found) ? "yes" : "no")}|summary={VrGuardRules.Summary(found) ?? ""}");
                }
                File.WriteAllLines(Path.Combine(outDir, "vr_guard.txt"), lines);
                return 0;
            }
            var nsCases = Arg("--neural-scale-selftest");   // harness/neural_scale_check.py: StreamDensity.NeuralScale (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8) case by case
            if (nsCases != null)
            {
                var lines = new List<string>();
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(nsCases));
                var cases = root.TryGetValue("cases", out var co) ? co as object[] ?? new object[0] : new object[0];
                double[] Arr(Dictionary<string, object> d, string k) { return d.TryGetValue(k, out var v) && v is object[] a ? a.Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray() : null; }
                int[] IArr(Dictionary<string, object> d, string k) { var a = Arr(d, k); return a == null ? null : a.Select(x => (int)x).ToArray(); }
                foreach (var o in cases)
                {
                    if (!(o is Dictionary<string, object> c)) continue;
                    var s = PipelineModel.StreamDensity.NeuralScale(IArr(c, "eye"), Arr(c, "box"), IArr(c, "reference"));
                    lines.Add($"{c["name"]}|scale={s.ToString("0.000", CultureInfo.InvariantCulture)}");
                }
                File.WriteAllLines(Path.Combine(outDir, "neural_scale.txt"), lines);
                return 0;
            }
            var pmCases = Arg("--pipeline-model-selftest");   // harness/pipeline_model_check.py: the C# pipeline model against the Python oracle, case by case
            if (pmCases != null)
            {
                var lines = new List<string>();
                var root = global::AirFrameXR.Json.Parse(File.ReadAllText(pmCases));
                var cases = root.TryGetValue("cases", out var co) ? co as object[] ?? new object[0] : new object[0];
                double[] Arr(Dictionary<string, object> d, string k) { return d.TryGetValue(k, out var v) && v is object[] a ? a.Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray() : null; }
                int[] IArr(Dictionary<string, object> d, string k) { var a = Arr(d, k); return a == null ? null : a.Select(x => (int)x).ToArray(); }
                var ic = CultureInfo.InvariantCulture;
                foreach (var o in cases)
                {
                    if (!(o is Dictionary<string, object> c)) continue;
                    var i = new PipelineModel.Inputs
                    {
                        Declared = Arr(c, "declared"), Rect = Arr(c, "rect"), Eye = IArr(c, "eye"), ReferenceEye = IArr(c, "reference_eye"), ReferenceFov = Arr(c, "reference_fov"),
                        Fit = c.TryGetValue("fit", out var fv) && fv is bool fb && fb, Quality = Convert.ToDouble(c["quality"], ic),
                        Foveated = !(c.TryGetValue("foveated", out var fo) && fo is bool fob) || fob, Geometry = Arr(c, "geometry") ?? new[] { 0.45, 0.4, 0.4, 0.1, 4.0, 5.0 },
                        SplitMode = Convert.ToInt32(c["split_mode"], ic), Preset = Convert.ToInt32(c["preset"], ic), Tuning = Convert.ToString(c["tuning"]), Engines = Convert.ToInt32(c["engines"], ic),
                    };
                    var r = PipelineModel.Compute(i);
                    string X(int[] v) => v == null ? "-" : v[0] + "x" + v[1];
                    string B(double[] v) => v == null ? "-" : v[0].ToString("0.0", ic) + ".." + v[1].ToString("0.0", ic);
                    lines.Add($"{c["name"]}|fit_eye={X(r.FitEye)}|game={X(r.Game)}|encoded={X(r.Encoded)}|band_x={B(r.BandX)}|band_y={B(r.BandY)}|strips={r.Strips}|warnings={r.Warnings.Count}|info={r.Info.Count}|{string.Join(";", r.Warnings)}");
                }
                File.WriteAllLines(Path.Combine(outDir, "pipeline_model.txt"), lines);
                return 0;
            }
            if (Arg("--fov-profile-selftest") != null)   // harness/fov_profile_check.py: choosing a profile in the launcher's FOV card ticks the restriction and saves its tangents (into this folder's own config)
            {
                var lines = new List<string>();
                using (var f = new FovPanelTestForm(new[] { 1.7909, 1.0218, 1.2211, 1.0218 }, false, new[] { 3552, 3200 }, false, FovManagerForm.DemoStore()))
                {
                    f.Opacity = 0; f.ShowInTaskbar = false; f.StartPosition = FormStartPosition.Manual; f.Location = new Point(-4000, -4000);
                    f.Show(); Application.DoEvents();
                    var pn = f.Panel;
                    lines.Add("profiles=" + pn.ProfileCount + " tick_enabled=" + pn.TickEnabled + " restricted=" + pn.Restricted);   // the Quest profile is wider than this box: not offered
                    pn.SelectForTest("d1", true); Application.DoEvents();
                    var st = new AppSettings();
                    lines.Add(string.Format(CultureInfo.InvariantCulture, "override={0} outer={1:0.00} inner={2:0.00} upper={3:0.00} lower={4:0.00} profile={5}", st.FovOverride, st.FovOuter, st.FovInner, st.FovUpper, st.FovLower, global::AirFrameXR.Json.Str(st.Root, "video.fov_profile", "")));
                    pn.SelectForTest("d3", false); Application.DoEvents();
                    st = new AppSettings();
                    lines.Add(string.Format(CultureInfo.InvariantCulture, "after_other: outer={0:0.00} inner={1:0.00} upper={2:0.00} lower={3:0.00} profile={4}", st.FovOuter, st.FovInner, st.FovUpper, st.FovLower, global::AirFrameXR.Json.Str(st.Root, "video.fov_profile", "")));
                }
                File.WriteAllLines(Path.Combine(outDir, "fovprofile.txt"), lines);
                return 0;
            }
            if (Arg("--fov-other-headset-selftest") != null)   // harness/fov_profile_check.py: an override made for the Vision Pro is not applied to a headset with another field of view
            {
                var lines = new List<string>();
                var avp = new[] { 1.7909, 1.0218, 1.2211, 1.0218 }; var quest = new[] { 1.07, 1.07, 0.99, 1.43 };
                var st0 = new AppSettings();
                global::AirFrameXR.Json.Set(st0.Root, "video.fov_override", true);
                var vals = new[] { 0.94, 0.93, 0.90, 0.76 }; var keys = new[] { "video.fov_outer", "video.fov_inner", "video.fov_upper", "video.fov_lower" };
                for (int k = 0; k < 4; k++) global::AirFrameXR.Json.Set(st0.Root, keys[k], vals[k]);
                global::AirFrameXR.Json.Set(st0.Root, "video.fov_for", avp.Select(x => (object)x).ToList());
                global::AirFrameXR.Json.Set(st0.Root, "video.fov_for_headset", "Apple Vision Pro");
                global::AirFrameXR.Json.Set(st0.Root, "headset.name", "Apple Vision Pro");
                st0.Save();
                var ceiling = new[] { 1.05, 0.80, 0.76, 0.87 };   // the AirFrameXR client's ceiling (docs/FOV_CLIENT_CEILING.md): another shape, the same headset
                var fitsAvp = new AppSettings().FovFits(avp); var fitsUnknown = new AppSettings().FovFits(null); var fitsScaled = new AppSettings().FovFits(avp.Select(x => x * 0.8).ToArray()); var fitsCeiling = new AppSettings().FovFits(ceiling);
                var st1 = new AppSettings(); global::AirFrameXR.Json.Set(st1.Root, "headset.name", "Meta Quest 3"); st1.Save();   // a Quest paired: another headset
                // an override saved by 1.1.x (no name) on the first client box, seen with the client's ceiling: the known transition fits; a Quest's box does not
                var st2 = new AppSettings(); global::AirFrameXR.Json.Set(st2.Root, "video.fov_for", new[] { 0.956, 0.946, 0.915, 0.772 }.Select(x => (object)x).ToList()); global::AirFrameXR.Json.Remove(st2.Root, "video.fov_for_headset"); st2.Save();
                var fitsMigrated = new AppSettings().FovFits(ceiling); var fitsMigratedQuest = new AppSettings().FovFits(quest);
                global::AirFrameXR.Json.Set(st2.Root, "video.fov_for_headset", "Apple Vision Pro"); st2.Save();
                lines.Add("fits_avp=" + fitsAvp + " fits_quest=" + new AppSettings().FovFits(quest) + " fits_unknown=" + fitsUnknown + " fits_avp_scaled=" + fitsScaled + " fits_same_name_new_shape=" + fitsCeiling + " fits_unnamed_first_box_to_ceiling=" + fitsMigrated + " fits_unnamed_first_box_on_quest=" + fitsMigratedQuest);   // the visionOS app's FoV Scale 0.8 is a uniform factor and the client's ceiling another shape: the override stays on the same headset
                using (var f = new FovPanelTestForm(quest, false, null, false, FovManagerForm.DemoStore()))
                {
                    f.Opacity = 0; f.ShowInTaskbar = false; f.StartPosition = FormStartPosition.Manual; f.Location = new Point(-4000, -4000);
                    f.Show(); Application.DoEvents();
                    var pn = f.Panel;
                    lines.Add("profiles_on_quest=" + pn.ProfileCount + " tick_on_quest=" + pn.Restricted);
                    pn.SelectForTest("d1", true); Application.DoEvents();
                    var st = new AppSettings();
                    lines.Add(string.Format(CultureInfo.InvariantCulture, "after_tick: override={0} lower={1:0.00} fits_quest={2}", st.FovOverride, st.FovLower, st.FovFits(quest)));
                }
                File.WriteAllLines(Path.Combine(outDir, "fovother.txt"), lines);
                return 0;
            }
            var applyOut = Arg("--fov-apply-to");   // harness/scenarios/e2e_fov_from_settings.json: writes the settings file exactly as choosing a profile in the launcher's FOV card does (UserFovStore.Apply on an empty file)
            if (applyOut != null)
            {
                double[] Nums(string k) => (Arg(k) ?? "").Split(',').Select(x => double.Parse(x, CultureInfo.InvariantCulture)).ToArray();
                var tan = Nums("--tan"); var client = Nums("--client");
                var st = new AppSettings(); st.Root.Clear();
                UserFovStore.Apply(new UserFov { Id = "e2e-profile", Name = "e2e", Tan = tan }, st, client, "Mock headset");
                global::AirFrameXR.Json.Save(applyOut, st.Root);
                return 0;
            }
            if (Arg("--fov-store-selftest") != null)   // harness/fov_store_check.py: the validator's red / yellow / valid cases and the profile store (a temp file, not the user's)
            {
                var lines = new List<string>();
                var quest = new[] { 1.376, 0.839, 0.966, 1.428 };   // the Quest 3's declared box (54 / 40 / 44 / 55 degrees)
                string Show(double[] v, FovUnit u, double[] decl) { var c = FovValidator.Check(v, u, decl); return c.Level + (double.IsNaN(c.AreaShare) ? "" : string.Format(CultureInfo.InvariantCulture, " area={0:0.00}", c.AreaShare)); }
                var nan = double.NaN;
                lines.Add("parse=" + string.Join("|", new[] { "0.96", " 1,05 ", "abc", "", "1e9x" }.Select(t => double.IsNaN(FovValidator.Parse(t)) ? "nan" : FovValidator.Parse(t).ToString(CultureInfo.InvariantCulture))));
                lines.Add("nan_red=" + Show(new[] { nan, 0.8, 0.7, 0.6 }, FovUnit.Tangent, null));
                lines.Add("zero_red=" + Show(new[] { 0.9, 0.0, 0.7, 0.6 }, FovUnit.Tangent, null));
                lines.Add("negative_red=" + Show(new[] { 0.9, -0.1, 0.7, 0.6 }, FovUnit.Tangent, null));
                lines.Add("deg90_red=" + Show(new[] { 90.0, 40, 40, 40 }, FovUnit.Degrees, null));
                lines.Add("over_declared_yellow=" + Show(new[] { 1.5, 0.8, 0.9, 1.4 }, FovUnit.Tangent, quest));
                lines.Add("avp_calibration_valid=" + Show(new[] { 0.97, 0.71, 0.69, 0.63 }, FovUnit.Tangent, null));
                lines.Add("quest_trim_valid=" + Show(new[] { 51.0, 40, 43, 54 }, FovUnit.Degrees, quest));
                lines.Add("quest_declared_valid=" + Show(quest, FovUnit.Tangent, quest));
                lines.Add("degrees_as_tangents_yellow=" + Show(new[] { 54.0, 40, 44, 55 }, FovUnit.Tangent, null));
                lines.Add("side_ratio_yellow=" + Show(new[] { 1.6, 0.5, 0.7, 0.7 }, FovUnit.Tangent, null));
                lines.Add("vertical_ratio_yellow=" + Show(new[] { 0.9, 0.8, 1.4, 0.5 }, FovUnit.Tangent, null));
                lines.Add("tiny_yellow=" + Show(new[] { 0.2, 0.2, 0.2, 0.2 }, FovUnit.Tangent, null));
                lines.Add("small_share_yellow=" + Show(new[] { 0.7, 0.5, 0.5, 0.7 }, FovUnit.Tangent, quest));
                var avpBox = new[] { 1.221, 0.704, 0.959, 0.805 };   // a Vision Pro's declared box (a tester's, 2026-11-10)
                lines.Add("thin_edges_yellow=" + Show(new[] { 0.8, 0.7, 0.65, 0.8 }, FovUnit.Tangent, avpBox) + " " + (FovValidator.Check(new[] { 0.8, 0.7, 0.65, 0.8 }, FovUnit.Tangent, avpBox).Messages.Any(m => m.Contains("Outer 0.8 is only 66 %") && m.Contains("black")) ? "explained" : "silent"));
                lines.Add("shipped_in_box_valid=" + Show(new[] { 0.97, 0.71, 0.69, 0.63 }, FovUnit.Tangent, new[] { 1.221, 0.714, 0.959, 0.805 }));   // the shipped restriction in a box that holds it: no warning
                var fcheck = FovValidator.Check(new[] { 0.97, 0.71, 0.69, 0.63 }, FovUnit.Tangent, null);
                lines.Add(string.Format(CultureInfo.InvariantCulture, "avp_total={0:0.0}x{1:0.0}", fcheck.TotalH, fcheck.TotalV));
                var tmp = Path.Combine(outDir, "user_fov_profiles_test.json");
                try { File.Delete(tmp); } catch { }
                lines.Add("empty=" + UserFovStore.Load(tmp).Count);
                var a = UserFovStore.Add(new UserFov { Id = "a", Name = "Mine", Headset = "Apple Headset", Source = "manual", Tan = new[] { 0.97, 0.71, 0.69, 0.63 }, Created = "2026-01-01T00:00:00" }, tmp);
                var b = UserFovStore.Add(new UserFov { Id = "b", Name = "mine", Source = "calibrated", Tan = new[] { 0.9, 0.7, 0.6, 0.6 }, Quality = 0.5, Created = "2026-01-02T00:00:00", Window = new List<double[]> { new[] { 0.9, 0.0 }, new[] { 0.0, 0.6 } } }, tmp);
                var all = UserFovStore.Load(tmp);
                lines.Add("after_add=" + string.Join(",", all.Select(x => x.Id + ":" + x.Name)) + " window_b=" + all.First(x => x.Id == "b").Window.Count + " quality_b=" + all.First(x => x.Id == "b").Quality.ToString(CultureInfo.InvariantCulture));
                lines.Add("rename=" + UserFovStore.Rename("a", "Renamed", tmp) + " renamed=" + UserFovStore.Load(tmp).First(x => x.Id == "a").Name);
                lines.Add("remove=" + UserFovStore.Remove("a", tmp) + " remove_again=" + UserFovStore.Remove("a", tmp) + " left=" + UserFovStore.Load(tmp).Count);
                File.WriteAllText(tmp, "{ not json");
                lines.Add("corrupt=" + UserFovStore.Load(tmp).Count);
                try { File.Delete(tmp); } catch { }
                // the card: what the Add button allows, and what an add stores
                using (var card = new FovCard(tmp, quest))
                {
                    card.TypeForTest("Degrees", "95", "40", "43", "54"); var red = card.CanAdd;
                    card.TypeForTest("Degrees", "51", "40", "43", "54"); var valid = card.CanAdd; var validMsg = card.Message.Length;
                    card.TypeForTest("Tangents", "1.3", "0.5", "0.9", "1.0"); var yellow = card.CanAdd; var yellowMsg = card.Message.Length > 0;
                    card.TypeForTest("Tangents", "1.0", "", "", ""); var partial = card.CanAdd;
                    card.TypeForTest("Degrees", "51", "40", "43", "54"); card.AddForTest();
                    lines.Add("card=red:" + red + " valid:" + valid + "/" + validMsg + " yellow:" + yellow + "/" + yellowMsg + " partial:" + partial);
                    lines.Add("card_added=" + card.Count + ":" + card.Selected?.Name + ":" + card.Selected?.Tan[0].ToString(CultureInfo.InvariantCulture) + ":" + card.CanAdd);
                }
                try { File.Delete(tmp); } catch { }
                // seeding from shipped profiles: the proposal for this headset is copied in once, a deleted one does not come back, a choice is a copy in the settings
                {
                    var pd = Path.Combine(outDir, "seed_profiles"); Directory.CreateDirectory(pd);
                    File.WriteAllText(Path.Combine(pd, "a.profile.json"), "{\"id\":\"t-avp\",\"display_name\":\"Test AVP (x)\",\"match\":{\"name_contains\":[\"Apple\"]},\"fov\":{\"visible_deg\":{\"outer\":44.1,\"inner\":35.4,\"upper\":34.6,\"lower\":32.2},\"margin_deg\":0,\"client_fov_scale\":0.8}}");
                    File.WriteAllText(Path.Combine(pd, "q.profile.json"), "{\"id\":\"t-q\",\"display_name\":\"Test Quest\",\"match\":{\"name_contains\":[\"Quest 3\"]},\"fov\":{\"visible_deg\":{\"outer\":51,\"inner\":40,\"upper\":43,\"lower\":54},\"margin_deg\":0,\"source\":\"starting-point\"}}");
                    var sp = Path.Combine(outDir, "user_fov_seed_test.json"); try { File.Delete(sp); } catch { }
                    string T(UserFov u) => string.Join("/", u.Tan.Select(v => v.ToString("0.00", CultureInfo.InvariantCulture)));
                    var n1 = UserFovStore.SeedFromShipped("Apple Headset", sp, pd); var u1 = UserFovStore.Load(sp).FirstOrDefault();
                    lines.Add("seed=" + n1 + " name=" + u1?.Name + " tan=" + (u1 == null ? "" : T(u1)) + " scale=" + u1?.ClientScale.ToString(CultureInfo.InvariantCulture));
                    var n2 = UserFovStore.SeedFromShipped("Apple Headset", sp, pd);
                    UserFovStore.Remove("std-t-avp", sp);
                    var n3 = UserFovStore.SeedFromShipped("Apple Headset", sp, pd);
                    lines.Add("seed_again=" + n2 + " after_delete=" + n3);
                    var n4 = UserFovStore.SeedFromShipped("Meta Quest 3", sp, pd); var u4 = UserFovStore.Load(sp).FirstOrDefault();
                    lines.Add("seed_quest=" + n4 + " name=" + u4?.Name + " tan=" + (u4 == null ? "" : T(u4)));
                    var stA = new AppSettings(); var av = new UserFov { Id = "std-t-avp", Tan = new[] { 0.97, 0.71, 0.69, 0.63 } };
                    UserFovStore.Apply(av, stA, new[] { 0.9, 0.8, 0.7, 0.6 }, "Apple Headset");
                    lines.Add(string.Format(CultureInfo.InvariantCulture, "apply={0} {1:0.00}/{2:0.00}/{3:0.00}/{4:0.00} id={5} for={6}", stA.FovOverride, stA.FovOuter, stA.FovInner, stA.FovUpper, stA.FovLower, global::AirFrameXR.Json.Str(stA.Root, "video.fov_profile", ""), stA.FovForHeadset));
                    // 1.5.2: a shipped profile of a newer revision refreshes its copy (same id), once; a deleted copy stays deleted
                    var sp2 = Path.Combine(outDir, "user_fov_seed_rev.json"); try { File.Delete(sp2); } catch { }
                    var rev1 = File.ReadAllText(Path.Combine(pd, "a.profile.json"));
                    var r1 = UserFovStore.SeedFromShipped("Apple Headset", sp2, pd);
                    File.WriteAllText(Path.Combine(pd, "a.profile.json"), rev1.Replace("\"visible_deg\":{\"outer\":44.1", "\"revision\":2,\"visible_deg\":{\"outer\":40.0"));
                    var r2 = UserFovStore.SeedFromShipped("Apple Headset", sp2, pd); var ur = UserFovStore.Load(sp2).FirstOrDefault(x => x.Id == "std-t-avp");
                    var r3 = UserFovStore.SeedFromShipped("Apple Headset", sp2, pd);
                    UserFovStore.Remove("std-t-avp", sp2);
                    File.WriteAllText(Path.Combine(pd, "a.profile.json"), rev1.Replace("\"visible_deg\":{\"outer\":44.1", "\"revision\":3,\"visible_deg\":{\"outer\":40.0"));
                    var r4 = UserFovStore.SeedFromShipped("Apple Headset", sp2, pd);
                    lines.Add("revision=" + r1 + "/" + r2 + "/" + r3 + "/" + r4 + " outer=" + (ur == null ? "" : ur.Tan[0].ToString("0.00", CultureInfo.InvariantCulture)) + " rev=" + ur?.Revision);
                    try { File.Delete(sp); File.Delete(sp2); Directory.Delete(pd, true); } catch { }
                }
                // 1.5.2: the restriction is the Vision Pro's: set aside with a Quest paired, back with a Vision Pro (SessionCompiler.FovForHeadsetKind); the settings file is restored after
                {
                    var keepSettings = File.Exists(Paths.Settings) ? File.ReadAllText(Paths.Settings) : null;
                    try
                    {
                        var q0 = new AppSettings(); q0.HeadsetName = "Quest 3"; var avR = new UserFov { Id = "std-t-avp", Tan = new[] { 0.97, 0.71, 0.69, 0.63 } };
                        UserFovStore.Apply(avR, q0, null, "Apple Headset"); q0.Save();
                        var said = SessionCompiler.FovForHeadsetKind(); var q1 = new AppSettings();
                        var aside = global::AirFrameXR.Json.Get(q1.Root, "video.fov_set_aside") != null;
                        q1.HeadsetName = "Apple Headset"; q1.Save();
                        var said2 = SessionCompiler.FovForHeadsetKind(); var q2 = new AppSettings();
                        lines.Add(string.Format(CultureInfo.InvariantCulture, "set_aside={0} override={1} kept={2} | back={3} override={4} outer={5:0.00} kept={6}", said != null, q1.FovOverride, aside,
                            said2 != null, q2.FovOverride, q2.FovOuter, global::AirFrameXR.Json.Get(q2.Root, "video.fov_set_aside") != null));
                    }
                    finally { if (keepSettings != null) File.WriteAllText(Paths.Settings, keepSettings); else try { File.Delete(Paths.Settings); } catch { } }
                }
                File.WriteAllLines(Path.Combine(outDir, "fovstore.txt"), lines);
                return 0;
            }
            var fwExe = Arg("--firewall");   // harness/firewall_check.py: print the firewall analysis of this exe and stop
            if (fwExe != null)
            {
                var rep = Firewall.Analyze(fwExe);
                File.WriteAllText(Path.Combine(outDir, "firewall.txt"), "state=" + rep.State + "\r\nclutter=" + rep.Clutter + "\r\n" + string.Join("\r\n", rep.Rules.Select(r => $"{r.Name}|{r.Direction}|{r.Action}|{r.Protocol}|{r.Profile}|{r.Enabled}|{(r.InPlace ? "INPLACE" : "")}|{(r.Propose ? "PROPOSE" : "")}|{r.Status}")));
                return 0;
            }
            var matrix = (Arg("--matrix") ?? "1920x1080@100,1920x1080@125,1920x1080@150,2560x1440@100,2560x1440@125,2560x1440@150,3840x2160@100,3840x2160@150,3840x2160@200").Split(',');
            int fails = 0, warns = 0, n = 0;
            foreach (var m in matrix)
            {
                var at = m.Split('@'); var wh = at[0].Split('x');
                int sw = int.Parse(wh[0]), sh = int.Parse(wh[1]), pct = int.Parse(at[1]);
                int dpi = 96 * pct / 100;
                // work area: the screen without the taskbar (48 px at 100 %)
                var work = new Size(sw, sh - 48 * pct / 100);
                foreach (var c in Cases())
                {
                    if (only != null && c.Name != only) continue;
                    Ui.DpiOverride = dpi;
                    var issues = new List<string>(); string size = "";
                    try
                    {
                        using (var f = c.Make())
                        {
                            f.StartPosition = FormStartPosition.Manual; f.Location = new Point(0, 0); f.ShowInTaskbar = false; f.Opacity = 0; f.MaximumSize = new Size(20000, 20000);   // Windows would clamp a window to the real screen: the pretend screens are bigger   // on the primary monitor (its dpi), invisible
                            f.Show();                       // Load: the framework scales to the real dpi; Shown is posted and never runs (no message loop)
                            var pre = f.Width + "x" + f.Height + " dpi " + f.DeviceDpi;
                            c.Prepare?.Invoke(f);
                            double k = dpi / (double)f.DeviceDpi;   // the framework scaled the window to its monitor's dpi at Load (native per-monitor mode): that is the baseline
                            Emulate(f, k, k);
                            Ui.WorkAreaOverride = new Rectangle(0, 0, work.Width, work.Height);   // the windows' own fitting code, against the pretend screen
                            Ui.Refit(f);
                            f.PerformLayout();
                            var tabs = Descend(f).OfType<TabControl>().FirstOrDefault();
                            int pages = tabs != null ? tabs.TabPages.Count : 1;
                            for (int t = 0; t < pages; t++)
                            {
                                if (tabs != null) { tabs.SelectedIndex = t; f.PerformLayout(); }
                                var tag = tabs != null ? "-tab" + t : "";
                                Audit(f, work, tag, issues);
                                size = f.Width + "x" + f.Height + " [before: " + pre + "]";
                                if (dump) DumpControls(f, Path.Combine(outDir, $"{c.Name}{tag}_{sw}x{sh}@{pct}.controls.json"));
                                using (var bmp = new Bitmap(f.Width, f.Height)) { f.DrawToBitmap(bmp, new Rectangle(0, 0, f.Width, f.Height)); bmp.Save(Path.Combine(outDir, $"{c.Name}{tag}_{sw}x{sh}@{pct}.png"), ImageFormat.Png); }
                            }
                        }
                    }
                    catch (Exception e) { Ui.WorkAreaOverride = null; issues.Add("FAIL crashed: " + e.GetType().Name + ": " + e.Message); }
                    Ui.WorkAreaOverride = null;
                    n++;
                    fails += issues.Count(i => i.StartsWith("FAIL")); warns += issues.Count(i => i.StartsWith("WARN"));
                    global::AirFrameXR.Log.Ui(issues.Any(i => i.StartsWith("FAIL")) ? "ERROR" : issues.Count > 0 ? "WARN" : "INFO", $"case {c.Name} {sw}x{sh}@{pct}: work area {work.Width}x{work.Height}, window {size}, {issues.Count} finding(s)");
                    foreach (var i in issues) global::AirFrameXR.Log.Ui(i.StartsWith("FAIL") ? "ERROR" : "WARN", $"  {c.Name} {sw}x{sh}@{pct}: {i}");
                    Json.Add($"{{\"form\":{Q(c.Name)},\"screen\":\"{sw}x{sh}\",\"scale\":{pct},\"work\":\"{work.Width}x{work.Height}\",\"size\":{Q(size)},\"issues\":[{string.Join(",", issues.Select(Q))}]}}");
                    Application.DoEvents();
                }
            }
            File.WriteAllText(Path.Combine(outDir, "results.json"), "[\n" + string.Join(",\n", Json) + "\n]\n");
            Console.WriteLine($"uitest: {n} renders, {fails} failures, {warns} warnings");
            return 0;
        }

        static string Q(string s) => "\"" + s.Replace("\\", "\\\\").Replace("\"", "\\\"").Replace("\n", " ") + "\"";

        static IEnumerable<Control> Descend(Control c)
        {
            foreach (Control k in c.Controls) { yield return k; foreach (var d in Descend(k)) yield return d; }
        }

        // what the framework does at a higher dpi: sizes grow by k (target / the scale it applied), fonts by kFont (target / the dpi they are drawn at)
        static void Emulate(Form f, double kFont, double k)
        {
            if (Math.Abs(k - 1.0) < 0.01 && Math.Abs(kFont - 1.0) < 0.01) return;
            var explicitFonts = new List<KeyValuePair<Control, Font>>();
            foreach (var c in Descend(f)) if (c.Parent != null && !ReferenceEquals(c.Font, c.Parent.Font)) explicitFonts.Add(new KeyValuePair<Control, Font>(c, c.Font));
            var baseFont = f.Font;
            f.SuspendLayout();
            f.Font = new Font(baseFont.FontFamily, (float)(baseFont.Size * kFont), baseFont.Style);
            foreach (var kv in explicitFonts) kv.Key.Font = new Font(kv.Value.FontFamily, (float)(kv.Value.Size * kFont), kv.Value.Style);
            f.Scale(new SizeF((float)k, (float)k));
            f.ResumeLayout(true);
        }

        static string Desc(Control c) { var s = new StringBuilder(c.GetType().Name + (string.IsNullOrEmpty(c.Name) ? "" : ":" + c.Name)); var t = c.Text; if (!string.IsNullOrEmpty(t) && !(c is Form)) s.Append(" '" + (t.Length > 28 ? t.Substring(0, 28) + "..." : t).Replace("\n", " ") + "'"); return s.ToString(); }

        static void Audit(Form f, Size work, string tag, List<string> issues)
        {
            void add(string level, string msg) { var m = level + " " + msg + (tag.Length > 0 ? " (" + tag.TrimStart('-') + ")" : ""); if (!issues.Contains(m)) issues.Add(m); }
            // the scale is emulated by resizing a window built at the machine's own scale: a scrolling container keeps the extent it measured then (a sideways bar the real scale would not
            // show), so every one measures again before the audit
            foreach (var sc in Descend(f).OfType<ScrollableControl>().Where(x => x.AutoScroll).ToList()) { sc.AutoScroll = false; sc.AutoScroll = true; }
            f.PerformLayout();
            // 1. the window against the work area
            bool resizable = f.FormBorderStyle == FormBorderStyle.Sizable || f.FormBorderStyle == FormBorderStyle.SizableToolWindow;
            if (f.Width > work.Width || f.Height > work.Height)
                add(resizable && f.MinimumSize.Width <= work.Width && f.MinimumSize.Height <= work.Height ? "WARN" : "FAIL", $"window {f.Width}x{f.Height} does not fit the work area {work.Width}x{work.Height}" + (resizable ? $" (minimum {f.MinimumSize.Width}x{f.MinimumSize.Height})" : ""));
            foreach (var c in Descend(f).Where(x => x.Visible))
            {
                var p = c.Parent; if (p == null) continue;
                var scroll = p as ScrollableControl;
                bool scrolls = scroll != null && scroll.AutoScroll;
                // 2. clipped by the parent (a scrolling parent may overflow: that is what it is for, but a sideways scroll bar is a smell)
                if (!scrolls && c.Dock == DockStyle.None)
                {
                    var r = p.ClientRectangle;
                    if (c.Right > r.Right + 2 || c.Bottom > r.Bottom + 2 || c.Left < r.Left - 2 || c.Top < r.Top - 2)
                        add("FAIL", $"clipped: {Desc(c)} {c.Bounds} outside {p.GetType().Name} {r.Size}");
                }
                if (scrolls && scroll.HorizontalScroll.Visible && p == scroll)
                {
                    var wide = p.Controls.Cast<Control>().Where(k => k.Visible).OrderByDescending(k => k.Right).FirstOrDefault();   // who reaches furthest right
                    add("WARN", $"{Desc(p)} needs a horizontal scroll bar [min {scroll.AutoScrollMinSize}, display {scroll.DisplayRectangle.Size}, pref {p.PreferredSize}, vscroll {scroll.VerticalScroll.Visible}]" + (wide != null ? $" (client {scroll.ClientSize.Width}px, widest: {string.Join("; ", p.Controls.Cast<Control>().OrderByDescending(k => k.Right + k.Margin.Right).Take(3).Select(k => (k.Visible ? "" : "(hidden) ") + Desc(k) + " " + k.Width + "w right " + (k.Right + k.Margin.Right)))})" : ""));
                }
                // 3. text cut off
                var flags = TextFormatFlags.NoPadding | TextFormatFlags.WordBreak;
                if ((c is Button || c is CheckBox || c is RadioButton) && !c.AutoSize && !string.IsNullOrEmpty(c.Text))
                {
                    var w = TextRenderer.MeasureText(c.Text, c.Font, new Size(int.MaxValue, 0), TextFormatFlags.NoPadding).Width;
                    if (w + 8 > c.Width) add("FAIL", $"text cut off: {Desc(c)} needs {w + 8}px, has {c.Width}");
                }
                if (c is Label lb && !lb.AutoSize && !string.IsNullOrEmpty(lb.Text))
                {
                    var one = TextRenderer.MeasureText(lb.Text, lb.Font, new Size(int.MaxValue, 0), TextFormatFlags.NoPadding);
                    var need = one.Width <= lb.Width ? one : TextRenderer.MeasureText(lb.Text, lb.Font, new Size(lb.Width, 0), flags);
                    if (need.Height > lb.Height + 2) add("FAIL", $"text cut off: {Desc(lb)} needs {need.Height}px, has {lb.Height} (width {lb.Width}, text {one.Width}px, dock {lb.Dock}, font {lb.Font.SizeInPoints:0.0}pt)");
                }
                if (c is Label al && al.AutoSize && al.Right > f.ClientSize.Width + 2 && !scrolls) add("FAIL", $"label beyond the window: {Desc(al)}");
                if (c is ListView lv && lv.View == View.Details)
                {
                    int total = 0;
                    foreach (ColumnHeader h in lv.Columns)
                    {
                        total += h.Width;
                        var hw = TextRenderer.MeasureText(h.Text, lv.Font).Width + 2;
                        if (hw > h.Width) add("FAIL", $"list header cut off: {Desc(lv)} column '{h.Text}' needs {hw}px, has {h.Width}");
                    }
                    foreach (ListViewItem it in lv.Items)
                        for (int i = 0; i < it.SubItems.Count && i < lv.Columns.Count; i++)
                        {
                            var cw = TextRenderer.MeasureText(it.SubItems[i].Text, lv.Font).Width + 12;
                            if (cw > lv.Columns[i].Width + 4 && total + 8 < lv.ClientSize.Width) { add("WARN", $"list cell cut off: {Desc(lv)} column '{lv.Columns[i].Text}' '{it.SubItems[i].Text.Substring(0, Math.Min(24, it.SubItems[i].Text.Length))}' needs {cw}px, has {lv.Columns[i].Width}"); break; }
                        }
                    if (total > lv.ClientSize.Width + 4) add("WARN", $"{Desc(lv)} columns ({total}px) are wider than the list ({lv.ClientSize.Width}px): sideways scrolling");
                }
            }
            // 4. siblings that overlap (not docked, both visible)
            foreach (var p in new[] { (Control)f }.Concat(Descend(f)).Where(x => x.Controls.Count > 1 && !(x is FlowLayoutPanel) && !(x is TableLayoutPanel) && !(x is TabControl) && !(x is ListView)))
            {
                var kids = p.Controls.Cast<Control>().Where(k => k.Visible && k.Dock == DockStyle.None).ToList();
                for (int i = 0; i < kids.Count; i++)
                    for (int j = i + 1; j < kids.Count; j++)
                    {
                        var ov = Rectangle.Intersect(kids[i].Bounds, kids[j].Bounds);
                        if (ov.Width * ov.Height > 16) add("FAIL", $"overlap in {p.GetType().Name}: {Desc(kids[i])} and {Desc(kids[j])} ({ov.Width}x{ov.Height})");
                    }
            }
        }
    }
}
