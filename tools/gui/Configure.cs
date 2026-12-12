// The Settings page of AirFrameXR.exe (until 2.0 configure.exe, a window with two tabs): the setup wizard and Check my setup at the top (dialogs of the window: the
// streamer pauses while their tests run), the settings AirFrameXR actually uses by hand (the values, their read and their write are SettingsValues.cs, shared with the
// wizard's settings step; everything else stays in config\session.base.json for hand editing), and, folded, three single tests (encoder, picture quality, network
// with the headset: the host's test modes of TestRunner.cs HostTests) that show where the time goes and recommend a bitrate. Also here: the import of an ALVR session.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class SettingsPage : Page
    {
        readonly AppSettings settings = new AppSettings();
        Dictionary<string, object> session = Session.Load();
        readonly Dictionary<string, object> check;
        // settings controls
        readonly NumericUpDown eyeW = Num(SettingsValues.WindowMinEye, Nvenc.MaxEyeWidth, 32), eyeH = Num(SettingsValues.WindowMinEye, Nvenc.MaxEyeHeight, 32), bitrate = Num(SettingsValues.MinBitrate, SettingsValues.MaxBitrate, 10);
        readonly ComboBox fps = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
        readonly RadioButton profFov = new RadioButton { Text = MaskChoice.FovText, AutoSize = true };
        readonly RadioButton profFull = new RadioButton { Text = MaskChoice.FullText, AutoSize = true };
        readonly NumericUpDown fcx = Dec(0.1m, 1m), fcy = Dec(0.1m, 1m), fsx = Dec(-1m, 1m), fsy = Dec(-1m, 1m), frx = Dec(1m, 10m), fry = Dec(1m, 10m);
        readonly Button idle = new Button { Width = 90, Height = 24, FlatStyle = FlatStyle.Flat };
        readonly CheckBox chromaOn = new CheckBox { Text = "Show my room where the screen is this colour", AutoSize = true };
        readonly CheckBox audio = new CheckBox { Text = "Stream game audio (Windows default output)", AutoSize = true };
        readonly CheckBox mute = new CheckBox { Text = "Mute the PC speakers while streaming", AutoSize = true };
        readonly ComboBox captureBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 330 };
        readonly CheckBox mic = new CheckBox { Text = "Headset microphone for games (VRChat voice; needs VB-CABLE)", AutoSize = true };
        readonly ComboBox planBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 260 };
        readonly ComboBox langBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 160 };   // the window's language (Lang.cs), each by its own name
        readonly PowerPlanBox plan;
        readonly ComboBox proto = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
        readonly NumericUpDown packet = Num(SettingsValues.MinPacket, SettingsValues.MaxPacket, 100);
        readonly NumericUpDown haptics = Dec(0m, (decimal)SettingsValues.MaxHaptics);
        // benchmark
        readonly ListView benchList = new ListView { View = View.Details, FullRowSelect = true, Height = 190, Width = 640 };
        readonly Label benchStatus = Ui.Line("");
        readonly TextBox steps = new TextBox { Text = "100,150,200,250,300,350,400,500", Width = 260 };
        readonly NumericUpDown stepSecs = Num(4, 30, 1);
        readonly Button applyBitrate = new Button { Text = "Use recommended bitrate", AutoSize = true, Enabled = false };
        HostProcess bench;
        int recommended;

        static NumericUpDown Num(int min, int max, int inc) => new NumericUpDown { Minimum = min, Maximum = max, Increment = inc, Width = 80 };
        static NumericUpDown Dec(decimal min, decimal max) => new NumericUpDown { Minimum = min, Maximum = max, Increment = 0.05m, DecimalPlaces = 2, Width = 80 };

        readonly Label saveStatus = new Label { AutoSize = true, Margin = new Padding(10, 8, 3, 0), MaximumSize = new Size(560, 0) };
        DateTime seenSettings, seenSession;   // the files as this page last read or wrote them: a change by someone else reloads the page when it comes back

        public SettingsPage(Dictionary<string, object> check)
        {
            this.check = check;
            plan = new PowerPlanBox(planBox);
            Text = "AirFrameXR \u2013 Settings";
            var body = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Padding = new Padding(16, 10, 16, 16), Location = Point.Empty };
            // the setup wizard first: how most people set the stream (a pairing and the tests' proposal), or the same tests on the settings as they are
            var top = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 2, 0, 2) };
            var again = new Button { Text = "Run the setup wizard", AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 3, 8, 3) };
            again.Click += (s, e) => { if (!BenchBusy()) Main?.RunWizard(false); };
            var diag = new Button { Text = "Check my setup", AutoSize = true };
            diag.Click += (s, e) => { if (!BenchBusy()) Main?.RunWizard(true); };
            top.Controls.Add(again); top.Controls.Add(diag);
            body.Controls.Add(top);
            var topNote = Ui.Line("The wizard pairs a headset and lets its tests propose the settings below; Check my setup runs the same tests on the settings as they are. Both need the headset app open; the streamer pauses while they run.");
            topNote.ForeColor = Color.DimGray;
            body.Controls.Add(topNote);
            body.Controls.Add(Ui.HRule(8, 0));
            body.Controls.Add(SettingsTable());
            var saveRow = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 10, 0, 0) };
            var save = new Button { Text = "Save settings", AutoSize = true, Font = Ui.Bold };
            save.Click += (s, e) => SaveSettings(true);
            var import = new Button { Text = "Import ALVR settings...", AutoSize = true, Margin = new Padding(8, 3, 3, 3) };
            import.Click += (s, e) => { if (AlvrImport.Run(this)) { session = Session.Load(); LoadSettings(); saveStatus.Text = "Imported: the settings show what was read from it."; saveStatus.ForeColor = Color.SeaGreen; StreamerProc.NeedsRestart("imported ALVR settings"); } };
            saveRow.Controls.Add(save); saveRow.Controls.Add(import); saveRow.Controls.Add(saveStatus);
            body.Controls.Add(saveRow);
            body.Controls.Add(Ui.HRule(12, 2));
            body.Controls.Add(Ui.Expander("Single tests: encoder, picture quality, network", TestsPanel()));
            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            scroller.Controls.Add(body);
            Controls.Add(scroller);
            LoadSettings();
            FormClosing += (s, e) => { bench?.Stop(1000); };
        }

        /// What the files hold now (the setup wizard saved, the VR guard applied a bitrate, another program wrote them).
        public void Reload() { session = Session.Load(); settings.Root = Json.Load(Paths.Settings); LoadSettings(); saveStatus.Text = ""; }

        protected override void PageShown(bool first)
        {
            if (first) return;
            if (Stamp(Paths.Settings) != seenSettings || Stamp(Paths.SessionBase) != seenSession) { Reload(); Log.Write("INFO", "settings: the files changed meanwhile, page reloaded"); }
        }
        static DateTime Stamp(string f) { try { return File.Exists(f) ? File.GetLastWriteTimeUtc(f) : DateTime.MinValue; } catch { return DateTime.MinValue; } }
        void Seen() { seenSettings = Stamp(Paths.Settings); seenSession = Stamp(Paths.SessionBase); }

        // ---------------------------------------------------------------- 2. settings
        Control SettingsTable()
        {
            var g = new TableLayoutPanel { ColumnCount = 2, AutoSize = true, Margin = new Padding(0) };
            void row(string label, Control c) { g.Controls.Add(Ui.Line(label)); g.Controls.Add(c); }
            void section(string title) { var l = Ui.Section(title); l.Margin = new Padding(3, 14, 3, 4); g.Controls.Add(l); g.SetColumnSpan(l, 2); }
            Control flow(params Control[] cs) { var f = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0) }; f.Controls.AddRange(cs); return f; }

            section("Headset");
            row("Paired headset", headsetName);
            row("IP address", headsetIp);
            var ipNote = Ui.Line("Type it when the headset is not found by itself (another network, a VPN, the Quest over USB: 127.0.0.1). The headset app must be open."); ipNote.ForeColor = Color.DimGray; ipNote.MaximumSize = new Size(560, 0);
            row("", ipNote);
            section("Video");
            sizeAuto.Click += (s, e) => SizeAutomatic();
            row("Resolution per eye", flow(eyeW, Ui.Line("x"), eyeH));
            var otherHeadset = AppSettings.KindOf(settings.HeadsetName) is HeadsetKind kn && (kn == HeadsetKind.Quest || kn == HeadsetKind.Other);
            var eyeNote = Ui.Line(otherHeadset ? $"At most {Nvenc.MaxEyeWidth} wide: the encoder's limit." : $"Vision Pro default 3648 x 3200, Apple's panel; at most {Nvenc.MaxEyeWidth} wide: the encoder's limit."); eyeNote.ForeColor = Color.DimGray; eyeNote.MaximumSize = new Size(560, 0);   // on a line of its own: beside the boxes the row was wider than the tab
            row("", eyeNote);
            sizeNote.ForeColor = Color.DimGray; sizeNote.MaximumSize = new Size(560, 0);
            row("", flow(sizeAuto, sizeNote));
            // each headset's own rates (1.5.2): the Vision Pro 90 / 96 / 100, the Quest 72 / 80 / 90 / 120 (it was offered the Vision Pro's: ALVR fell back to 90 on 100)
            var kindRates = AppSettings.KindOf(settings.HeadsetName);
            fps.Items.AddRange(kindRates == HeadsetKind.Quest ? new object[] { "72", "80", "90", "120" }
                             : kindRates == HeadsetKind.Other ? new object[] { "72", "80", "90", "96", "100", "120" }
                             : new object[] { "90", "96", "100" });
            row("Refresh rate (Hz)", fps);
            row("Bitrate (Mbps)", flow(bitrate, Ui.Line("constant; the network test below can find yours")));
            var prof = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, Margin = new Padding(0) };
            Ui.Exclusive(profFov, profFull);
            prof.Controls.Add(profFov);
            prof.Controls.Add(profFull);
            labProfile = new LabProfileLine(profFov, profFull);
            prof.Controls.Add(labProfile.Label);
            prof.Controls.Add(MaskChoice.ExplainLine());
            row("Encoding", prof);
            row("Foveation center size", flow(fcx, fcy));
            row("Foveation center shift", flow(fsx, fsy));
            row("Foveation edge ratio", flow(frx, fry, Ui.Line(MaskChoice.EdgeRatioNote)));
            profFull.CheckedChanged += (s, e) => MaskChoice.EdgeRatio(foveationComputed, profFull, Six);
            idle.Click += (s, e) =>
            {
                using (var cd = new ColorDialog { Color = idle.BackColor, FullOpen = true })
                    if (cd.ShowDialog(this) == DialogResult.OK) SetIdle(cd.Color);
            };
            var idleReset = new Button { Text = "Recommended (#00FF00)", AutoSize = true };
            idleReset.Click += (s, e) => SetIdle(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            chromaOn.CheckedChanged += (s, e) => { idle.Enabled = idleReset.Enabled = chromaOn.Checked; };
            row("Chroma-key passthrough", chromaOn);
            row("Key colour (also the idle screen)", flow(idle, idleReset));
            var remind = Ui.Line("Optional, off by default (the desktop mirror shows between games instead). #00FF00 is recommended. The headset app takes the colour from the streamer (the AirFrameXR clients and the Quest's ALVR app do), except the stock ALVR app on the Vision Pro (App Store), whose key is fixed: keep it off there unless you set the same colour in an ALVR app that has the picker.");
            remind.MaximumSize = new Size(560, 0);   // wraps inside its column
            remind.ForeColor = Color.DimGray;
            g.Controls.Add(new Label()); g.Controls.Add(remind);

            section("Audio");
            g.Controls.Add(new Label()); g.Controls.Add(audio);
            g.Controls.Add(new Label()); g.Controls.Add(mute);
            captureBox.Items.AddRange(new object[] { "Process loopback (no virtual cable needed)", "Virtual cable (VB-CABLE)" });
            row("Game audio capture", captureBox);
            g.Controls.Add(new Label()); g.Controls.Add(mic);
            mic.Click += (s, e) => { if (mic.Checked && AudioRoute.FindMicrophoneCable() == null) using (var f = new CableForm(true)) { f.ShowDialog(this); if (AudioRoute.FindMicrophoneCable() == null) mic.Checked = false; } };

            section("System");
            row("Windows power plan while streaming", planBox);
            var planNote = Ui.Line("The streamer switches to this plan when it starts and puts the previous one back when it closes.");
            planNote.ForeColor = Color.DimGray;
            planNote.MaximumSize = new Size(560, 0);   // wraps inside its column
            g.Controls.Add(new Label()); g.Controls.Add(planNote);
            langBox.Items.AddRange(Lang.All.Select(l => (object)l.Name).ToArray());
            row(L.Lang_Row, langBox);
            var langNote = Ui.Line(L.Lang_Note);
            langNote.ForeColor = Color.DimGray;
            langNote.MaximumSize = new Size(560, 0);
            g.Controls.Add(new Label()); g.Controls.Add(langNote);

            section("Network and controllers");
            proto.Items.AddRange(new object[] { "Udp", "Tcp" });
            row("Stream protocol", flow(proto, Ui.Line("UDP is what the headset normally uses")));
            row("Packet size (bytes)", packet);
            row("Haptics strength", haptics);

            var note = Ui.Line("Everything else (ALVR's advanced options) stays in config\\session.base.json.");
            note.ForeColor = Color.DimGray;
            g.Controls.Add(new Label()); g.Controls.Add(note);
            return g;
        }

        void SetIdle(Color c) { idle.BackColor = c; idle.Text = $"#{c.R:X2}{c.G:X2}{c.B:X2}"; idle.ForeColor = c.GetBrightness() > 0.5 ? Color.Black : Color.White; }

        readonly Button sizeAuto = new Button { Text = "Automatic", AutoSize = true, AccessibleName = "Stream size from the bitrate" };
        readonly Label sizeNote = new Label { AutoSize = true };

        /// the stream size follows the bitrate again (the foveation numbers and the render choice are recomputed for it)
        void SizeAutomatic()
        {
            settings.Change(st => st.StreamSizeManual = false);
            PipelineModel.PictureEdgesFoveation.ApplyToFiles(settings, true);
            session = Session.Load(); LoadSettings();
        }

        void ShowSizeNote()
        {
            sizeNote.Text = settings.StreamSizeManual ? "Typed: this size is kept whatever the bitrate; the foveation is computed for it. Automatic gives the size the bitrate pays for." : "Automatic: the size the bitrate pays for (a Vision Pro). Typing another size here keeps it.";
            sizeAuto.Enabled = settings.StreamSizeManual;
        }

        readonly TextBox headsetIp = new TextBox { Width = 140, AccessibleName = "Headset IP address" };
        readonly Label headsetName = Ui.Line("", Ui.Bold);

        NumericUpDown[] Six => new[] { fcx, fcy, fsx, fsy, frx, fry };
        bool foveationComputed;   // 1.4-foundation F4 (MaskChoice)
        LabProfileLine labProfile;   // an encode profile set by hand in airframexr.json (the lab's qp-map): shown, and kept by a save

        /// the values (SettingsValues: the golden master and the settings) into this tab's controls
        void LoadSettings()
        {
            var hs = Session.Headset(session);
            headsetName.Text = hs == null ? "none" : $"{hs.Item2} ({hs.Item1})";
            headsetIp.Text = hs?.Item3 ?? "";
            ShowSizeNote();
            var v = SettingsValues.Load(settings, session);
            eyeW.Value = Clamp(eyeW, v.EyeW);
            eyeH.Value = Clamp(eyeH, v.EyeH);
            var f = v.Fps.ToString(CultureInfo.InvariantCulture);
            fps.SelectedItem = fps.Items.Contains(f) ? f : "90";
            bitrate.Value = Clamp(bitrate, v.Bitrate);
            labProfile.Put(v);
            var six = Six;
            for (int k = 0; k < 6; k++) six[k].Value = Clamp(six[k], v.Foveation[k]);
            // 1.4-foundation F4: with a mask profile in force, the mask's foveation or none; on the Vision Pro the numbers are the compiled ones, read-only
            foveationComputed = v.FoveationComputed;
            MaskChoice.Label(MaskChoice.Profile(settings), foveationComputed, profFov, profFull, six);
            chromaOn.Checked = v.ChromaOn;
            try { SetIdle(ColorTranslator.FromHtml("#" + v.IdleRgb)); } catch { SetIdle(Color.FromArgb(0, 255, 0)); }
            idle.Enabled = chromaOn.Checked;
            audio.Checked = v.Audio;
            mute.Checked = v.Mute;
            captureBox.SelectedIndex = v.AudioCapture == "device" ? 1 : 0;
            mic.Checked = v.Mic;
            plan.Show(settings.PowerPlan);
            langBox.SelectedIndex = Array.FindIndex(Lang.All, l => l.Code == Lang.Current);
            proto.SelectedItem = v.Protocol;
            packet.Value = Clamp(packet, v.PacketSize);
            haptics.Value = Clamp(haptics, v.Haptics);
            Seen();
        }

        static decimal Clamp(NumericUpDown n, double v) => Math.Max(n.Minimum, Math.Min(n.Maximum, (decimal)v));

        /// this tab's controls as values
        SettingsValues Typed() => new SettingsValues
        {
            EyeW = (double)eyeW.Value, EyeH = (double)eyeH.Value, Fps = int.Parse((string)fps.SelectedItem, CultureInfo.InvariantCulture), Bitrate = (double)bitrate.Value,
            Foveated = profFov.Checked, LabProfile = labProfile.Kept, Foveation = Six.Select(n => (double)n.Value).ToArray(), FoveationComputed = foveationComputed,
            ChromaOn = chromaOn.Checked, IdleRgb = $"{idle.BackColor.R:x2}{idle.BackColor.G:x2}{idle.BackColor.B:x2}",
            Audio = audio.Checked, Mic = mic.Checked, Mute = mute.Checked, AudioCapture = captureBox.SelectedIndex == 1 ? "device" : "process",
            PowerPlan = plan.Value, Protocol = (string)proto.SelectedItem, PacketSize = (double)packet.Value, Haptics = (double)haptics.Value,
            HeadsetIp = headsetIp.Text,
            UiLanguage = langBox.SelectedIndex >= 0 && Lang.All[langBox.SelectedIndex].Code != Lang.Current ? Lang.All[langBox.SelectedIndex].Code : null,   // written only when changed: takes effect at the next start
        };

        bool SaveSettings(bool confirm)
        {
            var err = Typed().Save(settings, SettingsValues.SettingsWindow);
            session = Session.Load();   // what was written (and anything edited meanwhile, e.g. pairing)
            Seen();
            if (err != null) { MessageBox.Show(this, err, Text); return false; }
            labProfile.Saved();
            if (confirm)
            {
                saveStatus.Text = StreamerProc.Running ? "Saved. They take effect when the streamer restarts." : "Saved. They take effect when the streamer starts.";
                saveStatus.ForeColor = Color.SeaGreen;
                StreamerProc.NeedsRestart("the settings");
            }
            return true;
        }

        // ---------------------------------------------------------------- 3. benchmark
        Control TestsPanel()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(16, 0, 0, 0) };
            p.Controls.Add(Ui.Line("Encoder test (no headset needed): how long NVENC takes per frame with each encoding.", Ui.Bold));
            var enc = new Button { Text = "Run encoder test", AutoSize = true };
            enc.Click += (s, e) => RunEncoderTest();
            p.Controls.Add(enc);
            p.Controls.Add(Ui.Line("Quality benchmark (no headset, ~1.5 min): the benchmark scene through foveation + NVENC at ~30 settings, picture vs time.", Ui.Bold));
            var qb = new Button { Text = "Run quality benchmark", AutoSize = true };
            qb.Click += (s, e) => RunQualityTest();
            p.Controls.Add(qb);
            var credit = Ui.Line("Scene: \"Littlest Tokyo\" by Glen Fox (glenatron), CC-BY-4.0, shown in a room tiled with its own texture (see README.txt).");
            credit.ForeColor = Color.DimGray;
            p.Controls.Add(credit);
            p.Controls.Add(Ui.Line("Network test (headset paired and the headset app open): random frames at rising bitrates; the headset shows noise.", Ui.Bold));
            var f = new FlowLayoutPanel { AutoSize = true };
            f.Controls.Add(Ui.Line("Bitrates (Mbps):")); f.Controls.Add(steps);
            f.Controls.Add(Ui.Line("seconds per step:")); stepSecs.Value = 8; f.Controls.Add(stepSecs);
            p.Controls.Add(f);
            var net = new Button { Text = "Run network test", AutoSize = true };
            net.Click += (s, e) => RunNetworkTest();
            p.Controls.Add(net);
            benchList.Width = 840;
            foreach (var c in new[] { ("Test", 200), ("Mbps", 60), ("fps", 50), ("lost/s", 60), ("total ms", 70), ("encode ms", 75), ("network ms", 80), ("decode ms", 75), ("result", 160) })
                Ui.Col(benchList, c.Item1, c.Item2);
            p.Controls.Add(benchList); Ui.FitWidth(benchList, 840);
            Ui.FitColumns(benchList);
            p.Controls.Add(benchStatus);
            applyBitrate.Click += (s, e) =>
            {
                bitrate.Value = Clamp(bitrate, recommended);
                SaveSettings(false);
                MessageBox.Show(this, $"Bitrate set to {recommended} Mbps and saved.", Text);
            };
            p.Controls.Add(applyBitrate);
            var help = Ui.Line("Latency = what ALVR measures: total (tracking sent -> frame shown) = game + encode + network + decode + headset queues.");
            help.ForeColor = Color.DimGray;
            p.Controls.Add(help);
            return p;
        }

        /// the last line of the test host's error output, for a test that ended without a result
        string Said() => bench?.LastError != null ? ": " + bench.LastError : "";

        bool BenchBusy() { if (bench != null && bench.Running) { MessageBox.Show(this, "A test is already running.", Text); return true; } return false; }

        void RunEncoderTest()
        {
            if (BenchBusy()) return;
            var profiles = new Queue<string>(new[] { "foveated", "qp-map" });
            benchStatus.Text = "Encoder test running...";
            void next()
            {
                if (profiles.Count == 0)
                {
                    if (!benchStatus.Text.StartsWith("Encoder test failed")) benchStatus.Text = "Encoder test done. 'fits' = p95 under 90% of the frame time.";
                    return;
                }
                var prof = profiles.Dequeue();
                bench = new HostProcess();
                bench.OnEvent += (n, d) => BeginInvoke((Action)(() =>
                {
                    if (n == "setup_error") { benchStatus.Text = $"Encoder test failed: {HostTests.Message(d, "")}"; profiles.Clear(); return; }
                    if (n != "bench" || d == null) return;
                    var fits = HostTests.Flag(d, "fits");
                    var item = new ListViewItem(new[] { $"encoder {prof} {d["width"]}x{d["height"]}", "", Json.Fmt(d, "fps", "0"), "", "", $"{Json.Fmt(d, "p50_ms", "0.0")}/{Json.Fmt(d, "p95_ms", "0.0")}", "", "", fits ? "fits" : "too slow" });
                    item.ForeColor = fits ? Color.SeaGreen : Color.Firebrick;
                    benchList.Items.Add(item);
                }));
                bench.OnExit += c => BeginInvoke((Action)next);
                var err = bench.Start(HostTests.EncoderArgs(prof));
                if (err != null) benchStatus.Text = err;
            }
            next();
        }

        // benchmark phase 2 (alvr_host --benchmark-quality): rows per configuration, the three proposals at the end. The host saves the proposals
        // in config\benchmark_quality.json; this window only shows them. The setup wizard runs the same benchmark and puts the recommended one in its proposal.
        void RunQualityTest()
        {
            if (BenchBusy()) return;
            if (!File.Exists(Path.Combine(Paths.Dir, "bench", "littlest_tokyo.vab"))) { MessageBox.Show(this, "bench\\littlest_tokyo.vab is missing from this folder.", Text); return; }
            SaveSettings(false);
            benchStatus.Text = "Quality benchmark: starting...";
            int n = 0;
            bench = new HostProcess();
            bench.OnEvent += (ev, d) => BeginInvoke((Action)(() =>
            {
                switch (ev)
                {
                    case "bq_start": benchStatus.Text = $"Quality benchmark on {d?["gpu"]} at {Json.Fmt(d, "bitrate_mbps", "0")} Mbps..."; break;
                    case "bq_result":
                        n++;
                        var ok = HostTests.Flag(d, "realtime");
                        var ps = Json.Obj(d, "psnr"); var em = Json.Obj(d, "encode_ms");
                        var err = d != null && d.TryGetValue("error", out var e2) ? e2 as string : "";
                        var item = new ListViewItem(new[] { $"{d?["label"]}", Json.Fmt(d, "produced_mbps", "0"), "", "", "", $"{Json.Fmt(em, "p50", "0.0")}/{Json.Fmt(em, "p95", "0.0")}", "", "",
                            string.IsNullOrEmpty(err) ? $"{Json.Fmt(ps, "weighted", "0.0")} dB {(ok ? "real time" : "too slow")}" : "not supported" });
                        item.ForeColor = ok ? Color.SeaGreen : Color.Firebrick;
                        benchList.Items.Add(item);
                        benchList.EnsureVisible(benchList.Items.Count - 1);
                        benchStatus.Text = $"Quality benchmark: {n} configurations measured...";
                        break;
                    case "bq_summary":
                        string line(string k, string name)
                        {
                            var v = HostTests.Proposal(d, k);
                            return v == null ? $"{name}: none" : $"{name}: {v["label"]} ({Json.Fmt(Json.Obj(v, "psnr"), "weighted", "0.0")} dB, encode {Json.Fmt(Json.Obj(v, "encode_ms"), "p95", "0.0")} ms)";
                        }
                        var stable = !HostTests.GpuClockChanged(d);
                        benchStatus.Text = string.Join("\n", line("lowest_latency", "Lowest latency"), line("recommended", "Recommended"), line("best_quality", "Best quality"),
                            stable ? "Saved to config\\benchmark_quality.json. Nothing was changed: the setup wizard is what applies the recommended one." : "WARNING: the GPU clock changed during the test (laptop on battery? another GPU app?): run it again.");
                        Log.Write("INFO", "quality benchmark: " + benchStatus.Text.Replace("\n", " | "));
                        break;
                    case "bq_error": benchStatus.Text = $"Quality benchmark failed: {HostTests.Message(d, "")}"; break;
                    case "setup_error": benchStatus.Text = $"Quality benchmark failed: {HostTests.Message(d, "")}"; break;
                }
            }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (c != 0 && !benchStatus.Text.StartsWith("Quality benchmark failed")) benchStatus.Text = $"Quality benchmark ended (code {c}) - see logs" + Said(); }));
            var r = bench.Start(HostTests.QualityArgs);
            if (r != null) benchStatus.Text = r;
        }

        void RunNetworkTest()
        {
            if (BenchBusy()) return;
            if (Session.Headset(Session.Load()) == null) { MessageBox.Show(this, "Pair the headset first (Run the setup wizard).", Text); return; }
            var list = string.Join(",", steps.Text.Split(',').Select(x => x.Trim()).Where(x => int.TryParse(x, out _)));
            if (list.Length == 0) { MessageBox.Show(this, "Enter bitrates in Mbps, e.g. 100,200,300", Text); return; }
            // the test streams to the headset on the streamer's own port: the streamer pauses for it and starts again when it ends
            bool paused = false;
            if (StreamerProc.Running)
            {
                if (StreamerProc.InProcess?.GameRunning == true && MessageBox.Show(this, "A game is running. The network test needs the headset: the game loses it until the test ends. Continue?", Text, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                StreamerProc.Close(); paused = true;
            }
            SaveSettings(false);
            applyBitrate.Enabled = false;
            benchStatus.Text = "Waiting for the headset (open the headset app)...";
            bench = new HostProcess();
            bench.OnEvent += (n, d) => BeginInvoke((Action)(() =>
            {
                switch (n)
                {
                    case "client_connected": benchStatus.Text = "Headset connected; testing..."; break;
                    case "setup_error": benchStatus.Text = $"Network test failed: {HostTests.Message(d, "")}"; break;
                    case "bench_step_start": benchStatus.Text = $"Testing {d?["target_mbps"]} Mbps (step {Convert.ToInt32(d?["step"]) + 1})..."; break;
                    case "bench_step":
                        benchList.Items.Add(new ListViewItem(new[] { $"network {Json.Fmt(d, "target_mbps", "0")} Mbps", Json.Fmt(d, "actual_mbps", "0"), Json.Fmt(d, "client_fps", "0"),
                            Json.Fmt(d, "packets_lost_per_s", "0.0"), Json.Fmt(d, "total_latency_ms", "0.0"), Json.Fmt(d, "encode_ms", "0.0"), Json.Fmt(d, "network_ms", "0.0"), Json.Fmt(d, "decode_ms", "0.0"), "" }));
                        break;
                    case "bench_result":
                        var rec = d != null && d.TryGetValue("recommended_mbps", out var r) && r != null ? Convert.ToInt32(r) : 0;
                        var arr = HostTests.Steps(d);
                        for (int i = 0; i < arr.Length && i < benchList.Items.Count; i++)
                        {
                            var row = benchList.Items[benchList.Items.Count - arr.Length + i];
                            var ok = HostTests.Flag(arr[i], "ok");
                            row.SubItems[8].Text = ok ? "ok" : string.Join(", ", HostTests.Why(arr[i]));
                            row.ForeColor = ok ? Color.SeaGreen : Color.Firebrick;
                        }
                        recommended = rec;
                        applyBitrate.Enabled = rec > 0;
                        benchStatus.Text = rec > 0 ? $"Recommended bitrate: {rec} Mbps (highest clean step minus 10%)." : "No step passed: " + (d?["note"] ?? "");
                        Log.Write("INFO", "network benchmark: " + benchStatus.Text);
                        break;
                }
            }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (paused) StreamerProc.Start(); }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (!applyBitrate.Enabled && !benchStatus.Text.StartsWith("No step") && !benchStatus.Text.StartsWith("Network test failed")) benchStatus.Text = $"Network test ended (code {c}) - see logs" + Said(); }));
            var err = bench.Start(HostTests.NetworkArgs(list, (int)stepSecs.Value, labProfile.Kept ?? (profFull.Checked ? "qp-map" : "foveated")));   // the encoding just saved
            if (err != null) { benchStatus.Text = err; if (paused) StreamerProc.Start(); }
        }
    }

    /// Brings a working ALVR session.json into config\: the user points at their ALVR folder (or the file), we look for session.json around it, check it is an ALVR session,
    /// keep a backup of the current one and copy it over.
    public static class AlvrImport
    {
        public static string Guess()
        {
            foreach (var d in new[] { Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles) + "\\ALVR", Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86) + "\\ALVR",
                                      Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData) + "\\ALVR", Environment.GetFolderPath(Environment.SpecialFolder.UserProfile) + "\\Downloads" })
                if (Directory.Exists(d)) return d;
            return "";
        }

        /// session.json files found in `path` (a file or a folder): the folder itself, config\, its parent, then two levels down.
        public static List<string> Find(string path)
        {
            var r = new List<string>();
            if (File.Exists(path)) { r.Add(path); return r; }
            if (!Directory.Exists(path)) return r;
            foreach (var c in new[] { Path.Combine(path, "session.json"), Path.Combine(path, "config", "session.json"), Path.Combine(path, "..", "session.json") })
                if (File.Exists(c)) r.Add(Path.GetFullPath(c));
            if (r.Count == 0)
                try
                {
                    foreach (var d1 in Directory.GetDirectories(path))
                    {
                        var f1 = Path.Combine(d1, "session.json"); if (File.Exists(f1)) r.Add(f1);
                        foreach (var d2 in Directory.GetDirectories(d1)) { var f2 = Path.Combine(d2, "session.json"); if (File.Exists(f2)) r.Add(f2); }
                    }
                }
                catch { }   // an unreadable folder: what was found so far stands
            return r.Distinct(StringComparer.OrdinalIgnoreCase).Where(f => !f.StartsWith(Paths.Config, StringComparison.OrdinalIgnoreCase)).ToList();
        }

        public static string Check(string file)
        {
            var d = Json.Load(file);
            return d.ContainsKey("session_settings") ? null : "That file is not an ALVR session (no session_settings in it).";
        }

        /// Backs up config\session.json and replaces it. Returns the backup path, or null with `error`.
        public static string Import(string file, out string error)
        {
            error = Check(file);
            if (error != null) return null;
            try
            {
                Directory.CreateDirectory(Paths.Config);
                string bak = null;
                if (File.Exists(Paths.SessionBase)) { bak = Paths.SessionBase + ".bak-" + DateTime.Now.ToString("yyyyMMdd-HHmmss"); File.Copy(Paths.SessionBase, bak, true); }
                File.Copy(file, Paths.SessionBase, true);
                return bak ?? "";
            }
            catch (Exception e) { error = "Cannot import: " + e.Message; return null; }
        }

        /// The whole dialog flow: ask for the ALVR folder, pick the file, confirm. True when config\session.json was replaced.
        public static bool Run(IWin32Window owner)
        {
            string pick;
            using (var dlg = new FolderBrowserDialog { Description = "Choose your ALVR folder (where ALVR is installed, or any folder holding the session.json that works for you).", ShowNewFolderButton = false })
            {
                var g = Guess(); if (g.Length > 0) dlg.SelectedPath = g;
                if (dlg.ShowDialog(owner) != DialogResult.OK) return false;
                pick = dlg.SelectedPath;
            }
            var found = Find(pick);
            if (found.Count == 0)
            {
                MessageBox.Show(owner, "No session.json found in that folder or just below it.\nIf you know the file, choose it directly in the next window.", "Import ALVR settings", MessageBoxButtons.OK, MessageBoxIcon.Information);
                using (var f = new OpenFileDialog { Title = "Choose session.json", Filter = "session.json|session.json|JSON (*.json)|*.json", CheckFileExists = true })
                {
                    if (f.ShowDialog(owner) != DialogResult.OK) return false;
                    found.Add(f.FileName);
                }
            }
            var file = found[0];
            if (found.Count > 1)
            {
                var lines = string.Join("\n", found.Select((x, i) => (i + 1) + ". " + x + "  (" + File.GetLastWriteTime(x).ToString("yyyy-MM-dd HH:mm") + ")"));
                if (MessageBox.Show(owner, "Several session.json files were found:\n\n" + lines + "\n\nUse the most recent one?\n" + found.OrderByDescending(File.GetLastWriteTime).First(), "Import ALVR settings", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return false;
                file = found.OrderByDescending(File.GetLastWriteTime).First();
            }
            if (MessageBox.Show(owner, "Import these ALVR settings?\n\n" + file + "\n\nYour current config\\session.json is kept as a backup next to it.", "Import ALVR settings", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return false;
            var bak = Import(file, out var err);
            if (bak == null) { MessageBox.Show(owner, err, "Import ALVR settings", MessageBoxButtons.OK, MessageBoxIcon.Warning); return false; }
            Log.Write("INFO", "imported ALVR session " + file + (bak.Length > 0 ? ", backup " + bak : ""));
            return true;
        }
    }
}
