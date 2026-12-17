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
        /// the Encoding and foveation section (2.0.3): the codec and the three foveation choices (EncodingChoice, shared with the wizard's panel)
        readonly EncodingChoice enc = new EncodingChoice();
        readonly NumericUpDown fcx = Dec(0.1m, 1m), fcy = Dec(0.1m, 1m), fsx = Dec(-1m, 1m), fsy = Dec(-1m, 1m), frx = Dec(1m, 10m), fry = Dec(1m, 10m);
        readonly Button idle = new Button { Width = 90, Height = 24, FlatStyle = FlatStyle.Flat };
        readonly CheckBox chromaOn = new CheckBox { Text = L.Configure_ShowMyRoom, AutoSize = true };
        readonly CheckBox audio = new CheckBox { Text = L.Configure_StreamGameAudio, AutoSize = true };
        readonly CheckBox mute = new CheckBox { Text = L.Configure_MuteSpeakers, AutoSize = true };
        readonly ComboBox captureBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 330 };
        readonly CheckBox mic = new CheckBox { Text = L.Configure_HeadsetMicrophone, AutoSize = true };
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
        readonly Button applyBitrate = new Button { Text = L.Configure_UseRecommendedBitrate, AutoSize = true, Enabled = false };
        HostProcess bench;
        int recommended;
        bool encoderFailed, qualityFailed, networkFailed;   // the status line shows that test's failure ("No step passed" for the network test): its end keeps it

        static NumericUpDown Num(int min, int max, int inc) => new NumericUpDown { Minimum = min, Maximum = max, Increment = inc, Width = 80 };
        static NumericUpDown Dec(decimal min, decimal max) => new NumericUpDown { Minimum = min, Maximum = max, Increment = 0.05m, DecimalPlaces = 2, Width = 80 };

        readonly Label saveStatus = new Label { AutoSize = true, Margin = new Padding(10, 8, 3, 0), MaximumSize = new Size(560, 0) };
        DateTime seenSettings, seenSession;   // the files as this page last read or wrote them: a change by someone else reloads the page when it comes back

        public SettingsPage(Dictionary<string, object> check)
        {
            this.check = check;
            plan = new PowerPlanBox(planBox);
            Text = L.Configure_Title;
            var body = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Padding = new Padding(16, 10, 16, 16), Location = Point.Empty };
            // the setup wizard first: how most people set the stream (a pairing and the tests' proposal), or the same tests on the settings as they are
            var top = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 2, 0, 2) };
            var again = new Button { Text = L.Configure_RunSetupWizard, AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 3, 8, 3) };
            again.Click += (s, e) => { if (!BenchBusy()) Main?.RunWizard(false); };
            var diag = new Button { Text = L.Configure_CheckMySetup, AutoSize = true };
            diag.Click += (s, e) => { if (!BenchBusy()) Main?.RunWizard(true); };
            top.Controls.Add(again); top.Controls.Add(diag);
            body.Controls.Add(top);
            var topNote = Ui.Line(L.Configure_WizardNote);
            topNote.ForeColor = Color.DimGray;
            body.Controls.Add(topNote);
            body.Controls.Add(Ui.HRule(8, 0));
            var table = SettingsTable();
            body.Controls.Add(table);
            Track(table);
            var saveRow = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 10, 0, 0) };
            var save = new Button { Text = L.Configure_SaveSettings, AutoSize = true, Font = Ui.Bold };
            save.Click += (s, e) => SaveSettings(true);
            var import = new Button { Text = L.Configure_ImportAlvrSettings, AutoSize = true, Margin = new Padding(8, 3, 3, 3) };
            import.Click += (s, e) => { if (AlvrImport.Run(this)) { session = Session.Load(); LoadSettings(); saveStatus.Text = L.Configure_Imported; saveStatus.ForeColor = Color.SeaGreen; StreamerProc.NeedsRestart(L.Configure_ImportedAlvrSettings); } };
            saveRow.Controls.Add(save); saveRow.Controls.Add(import); saveRow.Controls.Add(saveStatus);
            body.Controls.Add(saveRow);
            body.Controls.Add(Ui.HRule(12, 2));
            body.Controls.Add(Ui.Expander(L.Configure_SingleTests, TestsPanel()));
            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            scroller.Controls.Add(body);
            Controls.Add(scroller);
            LoadSettings();
            FormClosing += (s, e) => { bench?.Stop(1000); };
        }

        /// What the files hold now (the setup wizard saved, the VR guard applied a bitrate, another program wrote them, the notice bar's Discard).
        public void Reload()
        {
            foreach (var n in tracked.OfType<NumericUpDown>()) { var _ = n.Value; }   // a number still being typed is taken first: the load below then always rewrites the box's text
            session = Session.Load(); settings.Root = Json.Load(Paths.Settings); LoadSettings(); saveStatus.Text = "";
        }

        // ---------------------------------------------------------------- unsaved changes (2.0.5, owner 2026-12-17)
        // The page's Save button is at the end of a long page: a value typed and left looked applied. Every value control of the table is compared with what the
        // page last read or wrote; while one differs, the window's notice bar (MainForm.SettingsUnsaved) offers Save and Discard on every page.
        readonly List<Control> tracked = new List<Control>();
        string baseline;
        /// the page's values differ from the files it last read or wrote
        public bool Dirty { get; private set; }

        void Track(Control root)
        {
            foreach (Control c in root.Controls)
            {
                if (c is NumericUpDown n) { n.TextChanged += (s, e) => Changed(); n.ValueChanged += (s, e) => Changed(); tracked.Add(c); }   // the text: a number being typed counts
                else if (c is ComboBox b) { b.SelectedIndexChanged += (s, e) => Changed(); tracked.Add(c); }
                else if (c is RadioButton r) { r.CheckedChanged += (s, e) => Changed(); tracked.Add(c); }
                else if (c is CheckBox k) { k.CheckedChanged += (s, e) => Changed(); tracked.Add(c); }
                else if (c is TextBox x) { x.TextChanged += (s, e) => Changed(); tracked.Add(c); }
                else Track(c);
            }
        }
        string Signature() => string.Join("\u001f", tracked.Select(c => c is NumericUpDown n ? n.Text : c is ComboBox b ? b.SelectedIndex.ToString(CultureInfo.InvariantCulture)
            : c is CheckBox k ? (k.Checked ? "1" : "0") : c is RadioButton r ? (r.Checked ? "1" : "0") : c.Text)) + "\u001f" + idle.BackColor.ToArgb().ToString(CultureInfo.InvariantCulture);
        /// the values as they are now are the files' (after a load or a save)
        void Clean() { baseline = Signature(); Changed(); }
        void Changed()
        {
            if (baseline == null) return;   // still building
            var dirty = Signature() != baseline;
            if (dirty == Dirty) return;
            Dirty = dirty;
            Main?.SettingsUnsaved(dirty);
        }
        /// the notice bar's Save: as the page's own button
        public void SaveFromNotice() => SaveSettings(true);
        /// uitest: a value control of the page
        internal NumericUpDown BitrateBox => bitrate;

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

            section(L.Configure_Headset);
            row(L.Configure_PairedHeadset, headsetName);
            row(L.Configure_IpAddress, headsetIp);
            var ipNote = Ui.Line(L.Configure_IpNote); ipNote.ForeColor = Color.DimGray; ipNote.MaximumSize = new Size(560, 0);
            row("", ipNote);
            section(L.Configure_Video);
            sizeAuto.Click += (s, e) => SizeAutomatic();
            row(L.Configure_ResolutionPerEye, flow(eyeW, Ui.Line("x"), eyeH));
            var otherHeadset = AppSettings.KindOf(settings.HeadsetName) is HeadsetKind kn && (kn == HeadsetKind.Quest || kn == HeadsetKind.Other);
            var eyeNote = Ui.Line(otherHeadset ? string.Format(L.Configure_AtMostWide, Nvenc.MaxEyeWidth) : string.Format(L.Configure_VisionProDefaultSize, Nvenc.MaxEyeWidth)); eyeNote.ForeColor = Color.DimGray; eyeNote.MaximumSize = new Size(560, 0);   // on a line of its own: beside the boxes the row was wider than the tab
            row("", eyeNote);
            sizeNote.ForeColor = Color.DimGray; sizeNote.MaximumSize = new Size(560, 0);
            row("", flow(sizeAuto, sizeNote));
            // each headset's own rates (1.5.2): the Vision Pro 90 / 96 / 100, the Quest 72 / 80 / 90 / 120 (it was offered the Vision Pro's: ALVR fell back to 90 on 100)
            var kindRates = AppSettings.KindOf(settings.HeadsetName);
            fps.Items.AddRange(kindRates == HeadsetKind.Quest ? new object[] { "72", "80", "90", "120" }
                             : kindRates == HeadsetKind.Other ? new object[] { "72", "80", "90", "96", "100", "120" }
                             : new object[] { "90", "96", "100" });
            row(L.Configure_RefreshRate, fps);
            row(L.Configure_Bitrate, flow(bitrate, Ui.Line(L.Configure_BitrateNote)));
            idle.Click += (s, e) =>
            {
                using (var cd = new ColorDialog { Color = idle.BackColor, FullOpen = true })
                    if (cd.ShowDialog(this) == DialogResult.OK) SetIdle(cd.Color);
            };
            var idleReset = new Button { Text = L.Configure_RecommendedGreen, AutoSize = true };
            idleReset.Click += (s, e) => SetIdle(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            chromaOn.CheckedChanged += (s, e) => { idle.Enabled = idleReset.Enabled = chromaOn.Checked; };
            row(L.Configure_ChromaKeyPassthrough, chromaOn);
            row(L.Configure_KeyColour, flow(idle, idleReset));
            var remind = Ui.Line(L.Configure_ChromaNote);
            remind.MaximumSize = new Size(560, 0);   // wraps inside its column
            remind.ForeColor = Color.DimGray;
            g.Controls.Add(new Label()); g.Controls.Add(remind);

            section(L.SetPanel_EncodingAndFoveation);
            row(L.SetPanel_Codec, enc.Codec);
            row(L.Configure_Encoding, enc.Foveation);
            row(L.Configure_FoveationCenterSize, flow(fcx, fcy));
            row(L.Configure_FoveationCenterShift, flow(fsx, fsy));
            row(L.Configure_FoveationEdgeRatio, flow(frx, fry, Ui.Line(MaskChoice.EdgeRatioNote)));
            foreach (var r in new[] { enc.Fov, enc.QpMap, enc.AsRendered }) r.CheckedChanged += (s, e) => MaskChoice.EdgeRatio(foveationComputed, enc.Fov, Six);

            section(L.Configure_Audio);
            g.Controls.Add(new Label()); g.Controls.Add(audio);
            g.Controls.Add(new Label()); g.Controls.Add(mute);
            captureBox.Items.AddRange(new object[] { L.Configure_ProcessLoopback, L.Configure_VirtualCable });
            row(L.Configure_GameAudioCapture, captureBox);
            g.Controls.Add(new Label()); g.Controls.Add(mic);
            mic.Click += (s, e) => { if (mic.Checked && AudioRoute.FindMicrophoneCable() == null) using (var f = new CableForm(true)) { f.ShowDialog(this); if (AudioRoute.FindMicrophoneCable() == null) mic.Checked = false; } };

            section(L.Configure_System);
            row(L.Configure_PowerPlan, planBox);
            var planNote = Ui.Line(L.Configure_PowerPlanNote);
            planNote.ForeColor = Color.DimGray;
            planNote.MaximumSize = new Size(560, 0);   // wraps inside its column
            g.Controls.Add(new Label()); g.Controls.Add(planNote);
            langBox.Items.AddRange(Lang.All.Select(l => (object)l.Name).ToArray());
            row(L.Lang_Row, langBox);
            var langNote = Ui.Line(L.Lang_Note);
            langNote.ForeColor = Color.DimGray;
            langNote.MaximumSize = new Size(560, 0);
            g.Controls.Add(new Label()); g.Controls.Add(langNote);

            section(L.Configure_NetworkAndControllers);
            proto.Items.AddRange(new object[] { "Udp", "Tcp" });
            row(L.Configure_StreamProtocol, flow(proto, Ui.Line(L.Configure_UdpNote)));
            row(L.Configure_PacketSize, packet);
            row(L.Configure_HapticsStrength, haptics);

            var note = Ui.Line(L.Configure_EverythingElse);
            note.ForeColor = Color.DimGray;
            g.Controls.Add(new Label()); g.Controls.Add(note);
            return g;
        }

        void SetIdle(Color c) { idle.BackColor = c; idle.Text = $"#{c.R:X2}{c.G:X2}{c.B:X2}"; idle.ForeColor = c.GetBrightness() > 0.5 ? Color.Black : Color.White; Changed(); }

        readonly Button sizeAuto = new Button { Text = L.Configure_Automatic, AutoSize = true, AccessibleName = L.Configure_StreamSizeFromBitrate };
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
            sizeNote.Text = settings.StreamSizeManual ? L.Configure_SizeTyped : L.Configure_SizeAutomatic;
            sizeAuto.Enabled = settings.StreamSizeManual;
        }

        readonly TextBox headsetIp = new TextBox { Width = 140, AccessibleName = L.Configure_HeadsetIpAddress };
        readonly Label headsetName = Ui.Line("", Ui.Bold);

        NumericUpDown[] Six => new[] { fcx, fcy, fsx, fsy, frx, fry };
        bool foveationComputed;   // 1.4-foundation F4 (MaskChoice)

        /// the values (SettingsValues: the golden master and the settings) into this tab's controls
        void LoadSettings()
        {
            baseline = null;   // (the controls change one by one below: no unsaved-changes verdict until Clean at the end)
            var hs = Session.Headset(session);
            headsetName.Text = hs == null ? L.Configure_None : $"{hs.Item2} ({hs.Item1})";
            headsetIp.Text = hs?.Item3 ?? "";
            ShowSizeNote();
            var v = SettingsValues.Load(settings, session);
            eyeW.Value = Clamp(eyeW, v.EyeW);
            eyeH.Value = Clamp(eyeH, v.EyeH);
            var f = v.Fps.ToString(CultureInfo.InvariantCulture);
            fps.SelectedItem = fps.Items.Contains(f) ? f : "90";
            bitrate.Value = Clamp(bitrate, v.Bitrate);
            enc.Put(v);
            var six = Six;
            for (int k = 0; k < 6; k++) six[k].Value = Clamp(six[k], v.Foveation[k]);
            // 1.4-foundation F4: with a mask profile in force, the mask's foveation or none; on the Vision Pro the numbers are the compiled ones, read-only
            foveationComputed = v.FoveationComputed;
            enc.Label(MaskChoice.Profile(settings), foveationComputed, six);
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
            Clean();
        }

        static decimal Clamp(NumericUpDown n, double v) => Math.Max(n.Minimum, Math.Min(n.Maximum, (decimal)v));

        /// this tab's controls as values
        SettingsValues Typed() { var v = TypedRest(); enc.Get(v); return v; }
        SettingsValues TypedRest() => new SettingsValues
        {
            EyeW = (double)eyeW.Value, EyeH = (double)eyeH.Value, Fps = int.Parse((string)fps.SelectedItem, CultureInfo.InvariantCulture), Bitrate = (double)bitrate.Value,
            Foveation = Six.Select(n => (double)n.Value).ToArray(), FoveationComputed = foveationComputed,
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
            enc.Lab.Saved();
            Clean();
            if (confirm)
            {
                saveStatus.Text = StreamerProc.Running ? L.Configure_SavedRestart : L.Configure_SavedStart;
                saveStatus.ForeColor = Color.SeaGreen;
                StreamerProc.NeedsRestart(L.Configure_TheSettings, LE.Configure_TheSettings);
            }
            return true;
        }

        // ---------------------------------------------------------------- 3. benchmark
        Control TestsPanel()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(16, 0, 0, 0) };
            p.Controls.Add(Ui.Line(L.Configure_EncoderTestTitle, Ui.Bold));
            var enc = new Button { Text = L.Configure_RunEncoderTest, AutoSize = true };
            enc.Click += (s, e) => RunEncoderTest();
            p.Controls.Add(enc);
            p.Controls.Add(Ui.Line(L.Configure_QualityBenchmarkTitle, Ui.Bold));
            var qb = new Button { Text = L.Configure_RunQualityBenchmark, AutoSize = true };
            qb.Click += (s, e) => RunQualityTest();
            p.Controls.Add(qb);
            var credit = Ui.Line(L.Configure_SceneCredit);
            credit.ForeColor = Color.DimGray;
            p.Controls.Add(credit);
            p.Controls.Add(Ui.Line(L.Configure_NetworkTestTitle, Ui.Bold));
            var f = new FlowLayoutPanel { AutoSize = true };
            f.Controls.Add(Ui.Line(L.Configure_BitratesMbps)); f.Controls.Add(steps);
            f.Controls.Add(Ui.Line(L.Configure_SecondsPerStep)); stepSecs.Value = 8; f.Controls.Add(stepSecs);
            p.Controls.Add(f);
            var net = new Button { Text = L.Configure_RunNetworkTest, AutoSize = true };
            net.Click += (s, e) => RunNetworkTest();
            p.Controls.Add(net);
            benchList.Width = 840;
            foreach (var c in new[] { (L.Configure_ColTest, 200), ("Mbps", 60), ("fps", 50), (L.Configure_ColLostPerS, 60), (L.Configure_ColTotalMs, 70), (L.Configure_ColEncodeMs, 75), (L.Configure_ColNetworkMs, 80), (L.Configure_ColDecodeMs, 75), (L.Configure_ColResult, 160) })
                Ui.Col(benchList, c.Item1, c.Item2);
            p.Controls.Add(benchList); Ui.FitWidth(benchList, 840);
            Ui.FitColumns(benchList);
            p.Controls.Add(benchStatus);
            applyBitrate.Click += (s, e) =>
            {
                bitrate.Value = Clamp(bitrate, recommended);
                SaveSettings(false);
                MessageBox.Show(this, string.Format(L.Configure_BitrateSet, recommended), Text);
            };
            p.Controls.Add(applyBitrate);
            var help = Ui.Line(L.Configure_LatencyHelp);
            help.ForeColor = Color.DimGray;
            p.Controls.Add(help);
            return p;
        }

        /// the last line of the test host's error output, for a test that ended without a result
        string Said() => bench?.LastError != null ? ": " + bench.LastError : "";

        bool BenchBusy() { if (bench != null && bench.Running) { MessageBox.Show(this, L.Configure_TestAlreadyRunning, Text); return true; } return false; }

        void RunEncoderTest()
        {
            if (BenchBusy()) return;
            var profiles = new Queue<string>(new[] { "foveated", "qp-map" });
            benchStatus.Text = L.Configure_EncoderTestRunning; encoderFailed = false;
            void next()
            {
                if (profiles.Count == 0)
                {
                    if (!encoderFailed) benchStatus.Text = L.Configure_EncoderTestDone;
                    return;
                }
                var prof = profiles.Dequeue();
                bench = new HostProcess();
                bench.OnEvent += (n, d) => BeginInvoke((Action)(() =>
                {
                    if (n == "setup_error") { benchStatus.Text = string.Format(L.Configure_EncoderTestFailed, HostTests.Message(d, "")); encoderFailed = true; profiles.Clear(); return; }
                    if (n != "bench" || d == null) return;
                    var fits = HostTests.Flag(d, "fits");
                    var item = new ListViewItem(new[] { string.Format(L.Configure_EncoderRow, prof, d["width"], d["height"]), "", Json.Fmt(d, "fps", "0"), "", "", $"{Json.Fmt(d, "p50_ms", "0.0")}/{Json.Fmt(d, "p95_ms", "0.0")}", "", "", fits ? L.Configure_Fits : L.Configure_TooSlow });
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
            if (!File.Exists(Path.Combine(Paths.Dir, "bench", "littlest_tokyo.vab"))) { MessageBox.Show(this, L.Configure_SceneMissing, Text); return; }
            SaveSettings(false);
            benchStatus.Text = L.Configure_QualityStarting; qualityFailed = false;
            int n = 0;
            bench = new HostProcess();
            bench.OnEvent += (ev, d) => BeginInvoke((Action)(() =>
            {
                switch (ev)
                {
                    case "bq_start": benchStatus.Text = string.Format(L.Configure_QualityOn, d?["gpu"], Json.Fmt(d, "bitrate_mbps", "0")); qualityFailed = false; break;
                    case "bq_result":
                        n++;
                        var ok = HostTests.Flag(d, "realtime");
                        var ps = Json.Obj(d, "psnr"); var em = Json.Obj(d, "encode_ms");
                        var err = d != null && d.TryGetValue("error", out var e2) ? e2 as string : "";
                        var item = new ListViewItem(new[] { $"{d?["label"]}", Json.Fmt(d, "produced_mbps", "0"), "", "", "", $"{Json.Fmt(em, "p50", "0.0")}/{Json.Fmt(em, "p95", "0.0")}", "", "",
                            string.IsNullOrEmpty(err) ? $"{Json.Fmt(ps, "weighted", "0.0")} dB {(ok ? L.Configure_RealTime : L.Configure_TooSlow)}" : L.Configure_NotSupported });
                        item.ForeColor = ok ? Color.SeaGreen : Color.Firebrick;
                        benchList.Items.Add(item);
                        benchList.EnsureVisible(benchList.Items.Count - 1);
                        benchStatus.Text = string.Format(L.Configure_QualityMeasured, n); qualityFailed = false;
                        break;
                    case "bq_summary":
                        string line(string k, string name)
                        {
                            var v = HostTests.Proposal(d, k);
                            return v == null ? string.Format(L.Configure_ProposalNone, name) : string.Format(L.Configure_Proposal, name, v["label"], Json.Fmt(Json.Obj(v, "psnr"), "weighted", "0.0"), Json.Fmt(Json.Obj(v, "encode_ms"), "p95", "0.0"));
                        }
                        string lineEn(string k, string name)   // the same in English, for the log
                        {
                            var v = HostTests.Proposal(d, k);
                            return v == null ? string.Format(LE.Configure_ProposalNone, name) : string.Format(LE.Configure_Proposal, name, v["label"], Json.Fmt(Json.Obj(v, "psnr"), "weighted", "0.0"), Json.Fmt(Json.Obj(v, "encode_ms"), "p95", "0.0"));
                        }
                        var stable = !HostTests.GpuClockChanged(d);
                        benchStatus.Text = string.Join("\n", line("lowest_latency", L.Configure_LowestLatency), line("recommended", L.Configure_Recommended), line("best_quality", L.Configure_BestQuality),
                            stable ? L.Configure_BenchmarkSaved : L.Configure_GpuClockChanged);
                        qualityFailed = false;
                        Log.Write("INFO", "quality benchmark: " + string.Join("\n", lineEn("lowest_latency", LE.Configure_LowestLatency), lineEn("recommended", LE.Configure_Recommended), lineEn("best_quality", LE.Configure_BestQuality),
                            stable ? LE.Configure_BenchmarkSaved : LE.Configure_GpuClockChanged).Replace("\n", " | "));
                        break;
                    case "bq_error": benchStatus.Text = string.Format(L.Configure_QualityFailed, HostTests.Message(d, "")); qualityFailed = true; break;
                    case "setup_error": benchStatus.Text = string.Format(L.Configure_QualityFailed, HostTests.Message(d, "")); qualityFailed = true; break;
                }
            }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (c != 0 && !qualityFailed) benchStatus.Text = string.Format(L.Configure_QualityEnded, c) + Said(); }));
            var r = bench.Start(HostTests.QualityArgs);
            if (r != null) benchStatus.Text = r;
        }

        void RunNetworkTest()
        {
            if (BenchBusy()) return;
            if (Session.Headset(Session.Load()) == null) { MessageBox.Show(this, L.Configure_PairFirst, Text); return; }
            var list = string.Join(",", steps.Text.Split(',').Select(x => x.Trim()).Where(x => int.TryParse(x, out _)));
            if (list.Length == 0) { MessageBox.Show(this, L.Configure_EnterBitrates, Text); return; }
            // the test streams to the headset on the streamer's own port: the streamer pauses for it and starts again when it ends
            bool paused = false;
            if (StreamerProc.Running)
            {
                if (StreamerProc.InProcess?.GameRunning == true && MessageBox.Show(this, L.Configure_GameRunningContinue, Text, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
                StreamerProc.Close(); paused = true;
            }
            SaveSettings(false);
            applyBitrate.Enabled = false;
            benchStatus.Text = L.Configure_WaitingForHeadset; networkFailed = false;
            bench = new HostProcess();
            bench.OnEvent += (n, d) => BeginInvoke((Action)(() =>
            {
                switch (n)
                {
                    case "client_connected": benchStatus.Text = L.Configure_HeadsetConnectedTesting; networkFailed = false; break;
                    case "setup_error": benchStatus.Text = string.Format(L.Configure_NetworkFailed, HostTests.Message(d, "")); networkFailed = true; break;
                    case "bench_step_start": benchStatus.Text = string.Format(L.Configure_TestingStep, d?["target_mbps"], Convert.ToInt32(d?["step"]) + 1); networkFailed = false; break;
                    case "bench_step":
                        benchList.Items.Add(new ListViewItem(new[] { string.Format(L.Configure_NetworkRow, Json.Fmt(d, "target_mbps", "0")), Json.Fmt(d, "actual_mbps", "0"), Json.Fmt(d, "client_fps", "0"),
                            Json.Fmt(d, "packets_lost_per_s", "0.0"), Json.Fmt(d, "total_latency_ms", "0.0"), Json.Fmt(d, "encode_ms", "0.0"), Json.Fmt(d, "network_ms", "0.0"), Json.Fmt(d, "decode_ms", "0.0"), "" }));
                        break;
                    case "bench_result":
                        var rec = d != null && d.TryGetValue("recommended_mbps", out var r) && r != null ? Convert.ToInt32(r) : 0;
                        var arr = HostTests.Steps(d);
                        for (int i = 0; i < arr.Length && i < benchList.Items.Count; i++)
                        {
                            var row = benchList.Items[benchList.Items.Count - arr.Length + i];
                            var ok = HostTests.Flag(arr[i], "ok");
                            row.SubItems[8].Text = ok ? L.Configure_Ok : string.Join(", ", HostTests.Why(arr[i]));
                            row.ForeColor = ok ? Color.SeaGreen : Color.Firebrick;
                        }
                        recommended = rec;
                        applyBitrate.Enabled = rec > 0;
                        benchStatus.Text = rec > 0 ? string.Format(L.Configure_RecommendedBitrate, rec) : L.Configure_NoStepPassed + (d?["note"] ?? "");
                        networkFailed = rec <= 0;
                        Log.Write("INFO", "network benchmark: " + (rec > 0 ? string.Format(LE.Configure_RecommendedBitrate, rec) : LE.Configure_NoStepPassed + (d?["note"] ?? "")));
                        break;
                }
            }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (paused) StreamerProc.Start(); }));
            bench.OnExit += c => BeginInvoke((Action)(() => { if (!applyBitrate.Enabled && !networkFailed) benchStatus.Text = string.Format(L.Configure_NetworkEnded, c) + Said(); }));
            var err = bench.Start(HostTests.NetworkArgs(list, (int)stepSecs.Value, enc.Profile));   // the encoding just saved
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
            return d.ContainsKey("session_settings") ? null : L.Configure_NotAnAlvrSession;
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
            catch (Exception e) { error = L.Configure_CannotImport + e.Message; return null; }
        }

        /// The whole dialog flow: ask for the ALVR folder, pick the file, confirm. True when config\session.json was replaced.
        public static bool Run(IWin32Window owner)
        {
            string pick;
            using (var dlg = new FolderBrowserDialog { Description = L.Configure_ChooseAlvrFolder, ShowNewFolderButton = false })
            {
                var g = Guess(); if (g.Length > 0) dlg.SelectedPath = g;
                if (dlg.ShowDialog(owner) != DialogResult.OK) return false;
                pick = dlg.SelectedPath;
            }
            var found = Find(pick);
            if (found.Count == 0)
            {
                MessageBox.Show(owner, L.Configure_NoSessionFound, L.Configure_ImportCaption, MessageBoxButtons.OK, MessageBoxIcon.Information);
                using (var f = new OpenFileDialog { Title = L.Configure_ChooseSessionJson, Filter = "session.json|session.json|JSON (*.json)|*.json", CheckFileExists = true })
                {
                    if (f.ShowDialog(owner) != DialogResult.OK) return false;
                    found.Add(f.FileName);
                }
            }
            var file = found[0];
            if (found.Count > 1)
            {
                var lines = string.Join("\n", found.Select((x, i) => (i + 1) + ". " + x + "  (" + File.GetLastWriteTime(x).ToString("yyyy-MM-dd HH:mm") + ")"));
                if (MessageBox.Show(owner, L.Configure_SeveralFound + lines + L.Configure_UseMostRecent + found.OrderByDescending(File.GetLastWriteTime).First(), L.Configure_ImportCaption, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return false;
                file = found.OrderByDescending(File.GetLastWriteTime).First();
            }
            if (MessageBox.Show(owner, L.Configure_ImportThese + file + L.Configure_KeptAsBackup, L.Configure_ImportCaption, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return false;
            var bak = Import(file, out var err);
            if (bak == null) { MessageBox.Show(owner, err, L.Configure_ImportCaption, MessageBoxButtons.OK, MessageBoxIcon.Warning); return false; }
            Log.Write("INFO", "imported ALVR session " + file + (bak.Length > 0 ? ", backup " + bak : ""));
            return true;
        }
    }
}
