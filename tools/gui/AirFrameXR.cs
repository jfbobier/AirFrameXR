// The Streamer page of AirFrameXR.exe (MainForm): starts the streamer host as soon as the window opens (no start button), shows the headset / game state and
// the key numbers every 10 s, and offers the live settings (frame generation, the desktop mirror, the picture, the position). Its debug logging and log buttons
// sit in the window's footer, its rarer picture settings on the Advanced page (PictureExtras). Until 2.0 this was streamer.exe, a window of its own.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class StreamerPage : Page
    {
        readonly AppSettings settings = new AppSettings();
        readonly HostProcess host = new HostProcess();
        readonly AudioRoute audio = new AudioRoute();
        // the page's type (2.0.1, owner 2026-12-05: the page's height used, the prototype's sizes): the status line 13 pt, the features 13 pt bold, the sections
        // 14 pt, the lines 11 pt, what the controls inherit 10.5 pt
        static readonly Font HeadFont = new Font("Segoe UI", 13f), HeadBold = new Font("Segoe UI", 13f, FontStyle.Bold), SecFont = new Font("Segoe UI", 14f, FontStyle.Bold),
                             LineFont = new Font("Segoe UI", 11f), SmallFont = new Font("Segoe UI", 10f), SmallItalic = new Font("Segoe UI", 10f, FontStyle.Italic);
        // the headset line: "Headset:", its name in bold, a light (green connected, amber detected, red otherwise) and the state in the light's colour
        readonly Label headset = Ui.Line("-", HeadFont);
        readonly Label hsCaption = Ui.Line(L.Streamer_HeadsetCaption, HeadFont), hsName = Ui.Line("", HeadBold);
        readonly StatusDot hsDot = new StatusDot { ForeColor = Color.Firebrick };
        readonly Button find = new Button { Text = L.Streamer_FindHeadset, AutoSize = true, Margin = new Padding(12, 0, 0, 0) };
        // Windows Firewall: the rule belongs to this exact folder; a missing or blocking rule means no discovery and no connection
        readonly Label fwWarn = Ui.Line("", Ui.Bold);
        readonly Button fwFix = new Button { Text = L.Streamer_AllowFirewall, AutoSize = true };
        readonly Dictionary<string, object> check;
        readonly bool autoFind;
        bool finding, gameRunning;
        readonly Label gameCaption = Ui.Line(L.Streamer_GameCaption, HeadFont), game = Ui.Line(L.Streamer_None, HeadBold);
        readonly Label runtime = Ui.Line("");
        // the Streaming box: tiles (live numbers during a game, the last session's after it) and one line of text under them
        readonly Tile tGame = Ui.MakeTile(L.Streamer_TileGame), tStreamed = Ui.MakeTile(L.Streamer_TileStreamed), tShown = Ui.MakeTile(L.Streamer_TileHeadsetShows), tBitrate = Ui.MakeTile(L.Streamer_TileBitrate), tLatency = Ui.MakeTile(L.Streamer_TileLatency), tLoss = Ui.MakeTile(L.Streamer_TileLoss);
        readonly Label stats = Ui.Line(L.Streamer_WaitingFirstStats, LineFont);
        readonly Label statsSub = Ui.Line("", LineFont);   // streamed fps, bitrate and packet loss: read less often than fps and latency
        // the tiles that are not shown still hold their numbers; the line is made from them
        void SubLine()
        {
            var loss = tLoss.Value; bool bad = tLoss.ValueColor == Color.Firebrick;
            statsSub.Text = tStreamed.Value == "-" ? "" : string.Format(L.Streamer_StreamedLine, tStreamed.Value, tBitrate.Value, loss);
            statsSub.ForeColor = bad ? Color.Firebrick : Color.DimGray;
        }
        // the Streaming box shows live numbers while a game runs and, once it has ended, the run's record and what will be proposed next time
        readonly Label statsBox = new Label { Text = L.Streamer_UpdatedEvery10s, AutoSize = true, ForeColor = Color.DimGray, Font = SmallItalic, Margin = new Padding(12, 4, 3, 2), Anchor = AnchorStyles.Right };
        // display controls: (label, min, max, default, settings getter/setter), values x100 on the track bars
        class Knob { public string Name; public TrackBar Bar; public NumericUpDown Value; public Label ValueText; public double Def; public Func<double> Get; public Action<AppSettings, double> Set; }
        readonly List<Knob> knobs = new List<Knob>();
        readonly CheckBox debug = new CheckBox { Text = "PC", AutoSize = true, Font = Ui.Body };
        readonly CheckBox hmdDebug = new CheckBox { Text = "HMD", AutoSize = true, Font = Ui.Body };
        readonly ToggleSwitch frameGen = new ToggleSwitch { Margin = new Padding(3, 6, 10, 3), AccessibleName = L.Streamer_FrameGeneration };
        readonly ToggleSwitch mirror = new ToggleSwitch { Margin = new Padding(3, 6, 10, 3), AccessibleName = L.Streamer_MirrorAccessible };
        // the game's rate as a fraction of the display rate: 1/2 (default) or 1/3 (settings video.frame_gen_rate half | third; fixed regimes only since 1.5.0)
        static readonly string[] FgRates = { "half", "third" };   // the segments, left to right: x2, x3
        static readonly string[] FgRateText = {
            L.Streamer_FgX2Tip,
            L.Streamer_FgX3Tip };
        readonly Segmented fgRate = new Segmented("x2", "x3") { AccessibleName = L.Streamer_FgMultiplier };
        class TipText { public Action<string> On; public string Text { set { On?.Invoke(value); } } }   // explanations go to tooltips, not to the window
        readonly TipText fgRateText = new TipText();
        readonly Segmented heightMode = new Segmented(L.Streamer_Auto, L.Streamer_Manual) { AccessibleName = L.Streamer_EyeHeightMode };
        readonly NumericUpDown heightBox = new NumericUpDown { DecimalPlaces = 2, Increment = 0.05m, Minimum = 0.5m, Maximum = 2.2m, Width = 64, AccessibleName = L.Streamer_EyeHeightMetres };
        readonly Label heightReport = new Label { AutoSize = true, ForeColor = Color.DimGray, Font = LineFont, Margin = new Padding(8, 7, 0, 0), Visible = false };
        readonly Label exportStatus = new Label { AutoSize = true, Margin = new Padding(3, 4, 3, 0), MaximumSize = new Size(560, 0) };
        readonly LinkLabel exportLink = new LinkLabel { Text = L.Streamer_OpenFolder, AutoSize = true, Margin = new Padding(3, 4, 3, 0) };
        readonly ToggleButton fgRecommend = new ToggleButton { Text = L.Streamer_Auto, Margin = new Padding(0, 0, 8, 0), AccessibleName = L.Streamer_AutoAccessible };
                readonly Button recenter = new Button { Text = L.Streamer_Recenter, AutoSize = true, Margin = new Padding(8, 3, 3, 3) };
        bool fgRateFromHost;   // the slider follows the host's rate: no command back
        // Game profiles (config\games\<exe>.json, written by the streamer at every game end: per game, headset and level the last run's numbers). The
        // launcher proposes a level from them when "Recommended" is ticked: the slider is set and greyed; unticked, the slider is yours again.
        // No run recorded for the game on this headset: nothing proposed, the slider stays live. The streamer itself decides nothing.
        string currentExe = "", headsetName = "";
        bool recommendationApplied;
        readonly Label footer = Ui.Line("", SmallFont);   // the streamer's status and problems (the VR guard has its own panel at the bottom since 2.0.1)
        // the VR guard's panel (2.0.1, owner 2026-12-05: the status line keeps the streamer's messages, the guard the bottom of the page): the last game's verdict, its
        // summary and the report with the Apply buttons
        readonly Label guardState = new Label { AutoSize = true, Font = new Font("Segoe UI", 11f, FontStyle.Bold), ForeColor = Color.DimGray, Margin = new Padding(3, 0, 3, 2),
                                                Text = L.Streamer_GuardChecksEveryGame };
        readonly Label guardText = new Label { AutoSize = true, Font = new Font("Segoe UI", 10.5f), ForeColor = Color.DimGray, MaximumSize = new Size(780, 0), Margin = new Padding(3, 0, 3, 4),
                                               Text = L.Streamer_GuardIntro };
        readonly StatusDot guardDot = new StatusDot { ForeColor = Color.Silver, Margin = new Padding(3, 5, 0, 0) };
        readonly Button guardOpen = new Button { Text = L.Streamer_OpenReport, AutoSize = true, Visible = false, Margin = new Padding(12, 6, 3, 3), Anchor = AnchorStyles.Right | AnchorStyles.Top };
        string pairedName = "", pairedIp = "";
        bool closing;
        int restarts;
        string setupError;   // the streamer's `setup_error` message: a problem to fix, restarting it would not help

        /// The page's parts that live elsewhere in the window: the GPU and runtime line (the footer's left), debug logging and the log buttons (the footer's right) and
        /// the brightness, contrast and saturation rows (the Advanced page). They act on this page's host wherever they are shown.
        public Label RuntimeLine => runtime;
        public Control[] FooterControls { get; private set; }
        public Control PictureExtras { get; private set; }
        public bool HostRunning => host.Running;
        public bool GameRunning => gameRunning;
        int expectedExits;   // stops asked for (StopHost): their exits are not crashes

        /// Stops the host (a restart, the setup wizard, a test that needs the headset's port); the window stays.
        public void StopHost()
        {
            if (!host.Running) return;
            expectedExits++;
            headsetConnected = false; MirrorSync();
            host.Stop();
            SetLink(Link.Red, L.Streamer_StreamerStopped);
            footer.Text = L.Streamer_StreamerStoppedDot; footer.ForeColor = Color.DimGray;
            Log.Write("INFO", "streamer stopped (asked)");
        }

        /// Stops and starts the host: the session is compiled again from the settings (a change saved on another page).
        public void RestartHost() { StopHost(); restarts = 0; StartHost(); }

        public void RefreshRuntimeLine()
        {
            var gpu = check != null && check.TryGetValue("gpu", out var g) ? g as Dictionary<string, object> : null;
            runtime.Text = (gpu == null ? "" : string.Format(L.Streamer_GpuDriver, Json.Text(gpu, "name"), Json.Text(gpu, "driver"))) + string.Format(L.Streamer_OpenXrRuntime, (OpenXr.IsOurs() ? "AirFrameXR" : L.Streamer_NotAirFrameXR));
            runtime.ForeColor = OpenXr.IsOurs() ? Color.DimGray : Color.Firebrick;
        }

        public StreamerPage(Dictionary<string, object> check, bool autoFind = false)
        {
            this.check = check;
            this.autoFind = autoFind;

            // the page is as big as its content; the window scrolls it when it is smaller (MainForm)
            // docked at the top of its scroller: as wide as the window (the lines and the columns stretch, the rows wrap), as tall as its content (the page scrolls)
            var body = new TableLayoutPanel { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 1, Padding = new Padding(20, 10, 20, 12), Font = new Font("Segoe UI", 10.5f) };
            RefreshRuntimeLine();
            runtime.ForeColor = Color.DimGray;
            // the status line: the headset and its state, Find headset, the game
            var hrow = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 2, 0, 0), Anchor = AnchorStyles.Left | AnchorStyles.Right };   // wraps at the page's width
            foreach (var l in new Control[] { hsCaption, gameCaption }) l.Margin = new Padding(3, 6, 2, 3);
            foreach (var l in new Control[] { hsName, game }) l.Margin = new Padding(0, 6, 3, 3);
            hsDot.Margin = new Padding(12, 12, 0, 0);
            headset.Margin = new Padding(2, 6, 3, 3);
            find.Margin = new Padding(10, 4, 0, 0);
            hrow.Controls.Add(hsCaption); hrow.Controls.Add(hsName); hrow.Controls.Add(hsDot); hrow.Controls.Add(headset);
            hrow.Controls.Add(find);
            hrow.Controls.Add(Ui.VRule());
            hrow.Controls.Add(gameCaption); hrow.Controls.Add(game);
            find.Click += (s, e) => FindHeadset(false);
            body.Controls.Add(hrow);
            tips.SetToolTip(find, L.Streamer_FindTip);
            var fwRow = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0) };   // a blocking problem: at the top
            fwRow.Controls.Add(fwWarn); fwRow.Controls.Add(fwFix);
            body.Controls.Add(fwRow);
            fwWarn.ForeColor = Color.Firebrick;
            fwWarn.Visible = fwFix.Visible = false;
            fwFix.Click += (s, e) => { Firewall.Allow(Paths.Host); CheckFirewall(); };
            body.Controls.Add(Ui.HRule(6, 6));

            // the numbers: the game, the headset, the latency, side by side with thin lines between them; under them streamed fps, bitrate and loss in one line,
            // the run's state, and the notices (the VR guard, the streamer's status, a log export)
            stats.ForeColor = Color.DimGray;
            tShown.Title = L.Streamer_TileHeadset;
            // spread over the page's width (three equal columns, the lines between them as wide as they are)
            var tiles = new TableLayoutPanel { AutoSize = true, ColumnCount = 5, Margin = new Padding(0, 0, 0, 4), Anchor = AnchorStyles.Left | AnchorStyles.Right };
            foreach (var w in new[] { 33.3f, 0, 33.3f, 0, 33.4f }) tiles.ColumnStyles.Add(w > 0 ? new ColumnStyle(SizeType.Percent, w) : new ColumnStyle(SizeType.AutoSize));
            tiles.Controls.Add(tGame.Large(), 0, 0); tiles.Controls.Add(Ui.VRule(22), 1, 0); tiles.Controls.Add(tShown.Large(), 2, 0); tiles.Controls.Add(Ui.VRule(22), 3, 0); tiles.Controls.Add(tLatency.Large(), 4, 0);
            foreach (Control c in tiles.Controls) if (c.Width == 1) c.Dock = DockStyle.Fill;
            body.Controls.Add(tiles);
            body.Controls.Add(Ui.HRule(6, 2));
            // streamed fps, bitrate and loss on the left, what the numbers are (live, or the last session) on the right
            statsSub.MinimumSize = new Size(0, 24);   // its line is reserved
            var subRow = new TableLayoutPanel { AutoSize = true, ColumnCount = 2, Margin = new Padding(0), Anchor = AnchorStyles.Left | AnchorStyles.Right };
            subRow.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); subRow.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            subRow.Controls.Add(statsSub, 0, 0); subRow.Controls.Add(statsBox, 1, 0);
            body.Controls.Add(subRow);
            stats.Visible = false; stats.TextChanged += (o, e) => stats.Visible = stats.Text.Length > 0;   // the last session's extra line: no room taken while empty
            body.Controls.Add(stats);
            var exportRow = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0) };
            exportRow.Controls.Add(exportStatus); exportRow.Controls.Add(exportLink);
            footer.ForeColor = Color.DimGray;
            footer.MaximumSize = new Size(820, 0);
            // one slot, one reserved line, for the notices: the footer line (status, problems, the VR guard) and the export result take turns
            var notices = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0), MinimumSize = new Size(0, 24) };
            exportStatus.VisibleChanged += (o, e) => footer.Visible = !exportStatus.Visible;
            footer.TextChanged += (o, e) => { if (footer.Text.Length > 0 && exportStatus.Visible) { exportStatus.Visible = false; exportLink.Visible = false; } };
            notices.Controls.Add(exportRow); notices.Controls.Add(footer);
            body.Controls.Add(notices);
            body.Controls.Add(Ui.HRule(6, 6));

            if (!settings.HasDisplay) settings.Change(st => st.Gamma = AppSettings.DefaultGamma); // the streamer reads it at start
            FlowLayoutPanel Col() => new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0) };
            FlowLayoutPanel Row() => new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0) };

            // Frame generation and the desktop mirror: a switch each on one line, frame generation's choices beside it (x2, x3, and Auto a little apart: it is not a rate).
            // The explanations are tooltips.
            fgRateText.On = t => { foreach (var c in new Control[] { frameGen, fgRecommend }.Concat(fgRate.Controls.Cast<Control>())) tips.SetToolTip(c, t); };
            var feat = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(0, 2, 0, 2), Anchor = AnchorStyles.Left | AnchorStyles.Right };
            var fgChoices = Row();
            var segSize = new Size(68, 32);
            fgRate.MinButton = segSize; fgRecommend.AutoSize = false; fgRecommend.Size = segSize; fgRecommend.Padding = new Padding(0);
            fgChoices.Controls.Add(fgRate); fgChoices.Controls.Add(fgRecommend);
            fgRecommend.Margin = new Padding(18, 0, 0, 0);
            Label FeatLabel(string t) => new Label { Text = t, AutoSize = true, Font = HeadBold, Anchor = AnchorStyles.Left, Margin = new Padding(3, 0, 12, 0) };
            frameGen.Margin = new Padding(3, 3, 6, 3); mirror.Margin = new Padding(3, 3, 6, 3);
            frameGen.Size = mirror.Size = new Size(60, 32);
            Label OnOff() => new Label { AutoSize = true, Font = LineFont, Margin = new Padding(0, 9, 16, 0), Anchor = AnchorStyles.Left };   // ON / OFF beside a switch
            var fgOn = OnOff(); var mirOn = OnOff(); frameGen.StateLabel = fgOn; mirror.StateLabel = mirOn;
            foreach (var c in new Control[] { frameGen, mirror, fgChoices }) c.Anchor = AnchorStyles.Left;
            var fgLine = Row(); var fgL = FeatLabel(L.Streamer_FrameGeneration); fgLine.Controls.Add(fgL); fgLine.Controls.Add(frameGen); fgLine.Controls.Add(fgOn); fgLine.Controls.Add(fgChoices);
            var mirLine = Row(); var mirL = FeatLabel(L.Streamer_DesktopMirror); mirLine.Controls.Add(mirL); mirLine.Controls.Add(mirror); mirLine.Controls.Add(mirOn);
            foreach (var l in new Control[] { fgL, mirL }) l.Margin = new Padding(3, 6, 12, 0);
            feat.Controls.Add(fgLine);
            feat.Controls.Add(Ui.VRule(18));
            feat.Controls.Add(mirLine);
            body.Controls.Add(feat);
            body.Controls.Add(Ui.HRule(6, 4));

            // Picture and Position side by side, each under its title; the rarer picture settings are on the Advanced page (PictureExtras)
            Label Sec(string title) { var l = Ui.Section(title); l.Font = SecFont; return l; }
            var posCol = Col();
            posCol.Controls.Add(Sec(L.Streamer_Position));
            var heightRow = Row();
            heightRow.Controls.Add(new Label { Text = L.Streamer_EyeHeight, AutoSize = true, Font = LineFont, Margin = new Padding(3, 7, 10, 0) });
            heightRow.Controls.Add(heightMode);
            heightBox.Margin = new Padding(10, 2, 2, 0);
            heightRow.Controls.Add(heightBox);
            heightRow.Controls.Add(new Label { Text = "m", AutoSize = true, Margin = new Padding(0, 7, 6, 0) });
            posCol.Controls.Add(heightRow);
            heightReport.Margin = new Padding(3, 2, 0, 2);
            posCol.Controls.Add(heightReport);
            recenter.Margin = new Padding(3, 12, 3, 3);
            // the page's one frequent action: outlined in the accent colour (the prototype)
            recenter.FlatStyle = FlatStyle.Flat; recenter.FlatAppearance.BorderColor = Ui.Accent; recenter.FlatAppearance.BorderSize = 2; recenter.BackColor = Color.White;
            recenter.Padding = new Padding(24, 3, 24, 3); recenter.Font = LineFont;
            posCol.Controls.Add(recenter);

            var pic = new TableLayoutPanel { AutoSize = true, ColumnCount = 3, Font = Ui.Body, Margin = new Padding(0) };
            var adv = new TableLayoutPanel { AutoSize = true, ColumnCount = 3, Font = Ui.Body, Margin = new Padding(0) };
            AddKnob(pic, L.Streamer_Gamma, 50, 200, AppSettings.DefaultGamma, () => settings.Gamma, (st, v) => st.Gamma = v, L.Streamer_GammaTip);
            AddKnob(pic, L.Streamer_Sharpening, 0, 100, 0, () => settings.Sharpening, (st, v) => st.Sharpening = v);
            AddKnob(adv, L.Streamer_Brightness, -30, 30, 0, () => settings.Brightness, (st, v) => st.Brightness = v, large: false);
            AddKnob(adv, L.Streamer_Contrast, -30, 30, 0, () => settings.Contrast, (st, v) => st.Contrast = v, large: false);
            AddKnob(adv, L.Streamer_Saturation, -50, 50, 0, () => settings.Saturation, (st, v) => st.Saturation = v, L.Streamer_SaturationTip, large: false);
            var reset = new Button { Text = L.Streamer_ResetPicture, AutoSize = true, Margin = new Padding(3, 12, 3, 3), Padding = new Padding(12, 3, 12, 3), Font = LineFont };
            reset.Click += (s, e) => { foreach (var k in knobs) k.Bar.Value = (int)Math.Round(k.Def * 100); };
            tips.SetToolTip(reset, L.Streamer_ResetPictureTip);
            var picCol = Col();
            picCol.Controls.Add(Sec(L.Streamer_Picture));
            picCol.Controls.Add(pic);
            picCol.Controls.Add(reset);
            var pair = new TableLayoutPanel { AutoSize = true, ColumnCount = 3, Margin = new Padding(0), Anchor = AnchorStyles.Left | AnchorStyles.Right };
            pair.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 50)); pair.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize)); pair.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 50));
            pair.Controls.Add(picCol, 0, 0);
            var mid = Ui.VRule(26); mid.Dock = DockStyle.Fill; pair.Controls.Add(mid, 1, 0);
            pair.Controls.Add(posCol, 2, 0);
            body.Controls.Add(pair);
            PictureExtras = adv;

            // the VR guard at the bottom of the page (2.0.1): the last game's verdict, what to change, the report with the Apply buttons
            body.Controls.Add(Ui.HRule(10, 4));
            var guardBox = new TableLayoutPanel { AutoSize = true, ColumnCount = 2, Margin = new Padding(0), Anchor = AnchorStyles.Left | AnchorStyles.Right };
            guardBox.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); guardBox.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            var guardCol = Col();
            var guardLine = Row(); guardLine.Controls.Add(guardDot); guardLine.Controls.Add(guardState);
            guardCol.Controls.Add(Sec(L.Streamer_VrGuard)); guardCol.Controls.Add(guardLine); guardCol.Controls.Add(guardText);
            guardBox.Controls.Add(guardCol, 0, 0); guardBox.Controls.Add(guardOpen, 1, 0);
            body.Controls.Add(guardBox);
            guardOpen.Font = LineFont; guardOpen.Padding = new Padding(12, 3, 12, 3);
            guardOpen.Click += (s, e) => GuardOpen();
            tips.SetToolTip(mirror, L.Streamer_MirrorTip);
            tips.SetToolTip(fgRecommend, L.Streamer_AutoTip);
            tips.SetToolTip(recenter, L.Streamer_RecenterTip);
            tips.SetToolTip(heightMode, L.Streamer_HeightModeTip);
            tips.SetToolTip(heightBox, L.Streamer_HeightBoxTip);

            // the window's footer (MainForm): debug logging and the logs, next to the GPU and runtime line
            var exportBtn = new Button { Text = L.Streamer_ExportLogs, AutoSize = true, Margin = new Padding(6, 0, 0, 0) };
            var openLogs = new Button { Text = L.Streamer_OpenLogsFolder, AutoSize = true, Margin = new Padding(6, 0, 0, 0) };
            exportStatus.Visible = exportLink.Visible = false;
            exportLink.LinkClicked += (s, e) => LogExport.Reveal(exportLink.Tag as string);
            exportBtn.Click += (s, e) => LogExport.Run(this, currentExe.Length > 0 ? Games.Stem(currentExe) : null, exportStatus, exportLink);
            openLogs.Click += (s, e) => { Directory.CreateDirectory(Paths.Logs); Process.Start("explorer.exe", Paths.Logs); };
            var debugLabel = Ui.Line(L.Streamer_DebugLogging);
            debugLabel.Margin = new Padding(0, 5, 6, 0);
            debug.Margin = hmdDebug.Margin = new Padding(3, 4, 6, 0);
            tips.SetToolTip(debug, L.Streamer_DebugTip);
            tips.SetToolTip(hmdDebug, L.Streamer_HmdDebugTip);
            FooterControls = new Control[] { debugLabel, debug, hmdDebug, exportBtn, openLogs };

            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            scroller.Controls.Add(body);
            Controls.Add(scroller);
            body.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));


            debug.Checked = settings.Debug;
            debug.CheckedChanged += (s, e) =>
            {
                host.Send("debug " + (debug.Checked ? "on" : "off"));
                bool dbg = debug.Checked;
                settings.Change(st => st.Debug = dbg);
            };
            // A launch override seeds the checkbox without changing the saved preference.
            var hmdFlag = Environment.GetEnvironmentVariable(HostProcess.HeadsetTelemetryVariable);
            hmdDebug.Checked = hmdFlag == "1" || (hmdFlag != "0" && settings.HmdDebug);
            hmdDebug.CheckedChanged += (s, e) =>
            {
                bool enabled = hmdDebug.Checked;
                host.Send("hmd_debug " + (enabled ? "on" : "off"));
                settings.Change(st => st.HmdDebug = enabled);
            };
            heightBox.Value = (decimal)Math.Max(0.5, Math.Min(2.2, settings.Height > 0 ? settings.Height : AppSettings.DefaultHeight));
            UpdateHeightUi();
            heightMode.ValueChanged += (s, e) =>
            {
                if (heightUiFromCode) return;
                var hm = heightMode.Value == 0 ? "auto" : "manual";
                settings.Change(st => st.HeightMode = hm);
                Log.Write("INFO", "eye height " + settings.HeightMode);
                UpdateHeightUi(); SendDisplay();
            };
            heightBox.ValueChanged += (s, e) => { var hv = (double)heightBox.Value; settings.Change(st => st.Height = hv); if (!HeightAuto) SendDisplay(); };
            mirrorTimer.Tick += (s, e) => MirrorStart();
            frameGen.Checked = settings.FrameGen;
            mirror.Checked = settings.MirrorDesktop;
            mirror.CheckedChanged += (s, e) =>
            {
                bool mir = mirror.Checked;
                MirrorSync();
                settings.Change(st => st.MirrorDesktop = mir);
                Log.Write("INFO", "desktop mirror " + (mirror.Checked ? "on" : "off"));
            };
            Action fgEnable = () => { fgRate.Enabled = frameGen.Checked && !(fgRecommend.Checked && recommendationApplied); fgRecommend.Enabled = frameGen.Checked; };
            fgEnableAll = fgEnable;
            frameGen.CheckedChanged += (s, e) =>
            {
                host.Send("frame_gen " + (frameGen.Checked ? "on" : "off"));   // the running streamer switches at the next boundary; the setting is read at start too
                bool fg = frameGen.Checked;
                settings.Change(st => st.FrameGen = fg);
                fgEnable();
                Log.Write("INFO", "frame generation " + (frameGen.Checked ? "on" : "off"));
            };
            var savedRate = Array.IndexOf(FgRates, settings.FrameGenRate);
            fgRate.Value = savedRate >= 0 ? savedRate : 0;   // an older x1.5 / uncapped setting shows x2, as the streamer runs it
            fgRateText.Text = FgRateText[fgRate.Value];
            fgRecommend.Checked = settings.FrameGenRecommended;
            fgEnable();
            fgRate.ValueChanged += (s, e) =>
            {
                var rate = FgRates[fgRate.Value];
                fgRateText.Text = FgRateText[fgRate.Value];
                if (fgRateFromHost || rate == settings.FrameGenRate) return;
                host.Send("frame_gen_rate " + rate);
                settings.Change(st => st.FrameGenRate = rate);
                Log.Write("INFO", "frame generation rate " + rate);
            };
            ConfigWatchStart();
            fgRecommend.CheckedChanged += (s, e) =>
            {
                bool rec = fgRecommend.Checked;
                settings.Change(st => st.FrameGenRecommended = rec);
                Log.Write("INFO", "recommended rate " + (fgRecommend.Checked ? "on" : "off"));
                ApplyRecommendation(fgRecommend.Checked);
            };
            recenter.Click += (s, e) => { host.Send("recenter"); Log.Write("INFO", "recenter"); };


            host.OnSend += l => Sent.Add(l);
            host.OnEvent += (name, data) => BeginInvoke((Action)(() => HostEvent(name, data)));
            host.OnExit += code => BeginInvoke((Action)(() => HostExited(code)));
            Shown += (s, e) =>
            {
                StartHost();
                CheckFirewall();
                if (autoFind) { var t = new Timer { Interval = 3000 }; t.Tick += (a, b) => { t.Stop(); FindHeadset(true); }; t.Start(); }
            };
            FormClosing += (s, e) => { closing = true; MirrorSync(); footer.Text = L.Streamer_Stopping; Refresh(); host.Stop(); audio.Stop(); { var m = PowerPlan.Restore(); if (m != null) Log.Write("INFO", m); } Log.Write("INFO", "AirFrameXR.exe closed"); };
        }

        // The Advanced settings window is a separate process: it writes config\airframexr.json, and this timer hands the switches that act live to the running streamer
        // (the rate and the game fps lock) and reloads the file, so that this window's own saves never put old values back over its edits.
        readonly Timer configWatch = new Timer { Interval = 1500 };

        // The headset line: red = not found, orange-yellow = available (ALVR is connecting to it, or the streamer saw its app on the network in the last 30 s: the mDNS
        // sighting repeats every ~11 s, but ALVR often dials a paired headset's address before any sighting, so its own connection_state in session.json counts too),
        // green = connected (the engine's client_connected: the stream is up, after the headset's stream-ready).
        enum Link { Red, Orange, Green }
        Link link = Link.Red;
        bool linkConnecting;   // the headset line shows the connecting state (a state, not a test of its text: 2.0.2 translations)
        DateTime lastSeen = DateTime.MinValue;
        readonly Timer linkTimer = new Timer { Interval = 1000 };
        // asked every second while the headset is not connected: session.json (the file ALVR rewrites) is parsed again only when it changed
        static readonly FileWatchCache<bool> alvrConnecting = new FileWatchCache<bool>(Paths.Session, () =>
        {
            try { if (Json.Get(Json.Load(Paths.Session), "client_connections") is Dictionary<string, object> cc) foreach (var v in cc.Values) if (v is Dictionary<string, object> c && c.TryGetValue("connection_state", out var st) && st as string == "Connecting") return true; } catch { }
            return false;
        });
        static bool AlvrConnecting() => alvrConnecting.Get();
        /// the headset line: its name (the paired one unless given), the light and the state in its colour
        void SetLink(Link l, string state, string name = null)
        {
            link = l; linkConnecting = false;
            hsName.Text = name ?? (pairedName.Length > 0 ? pairedName : L.Streamer_NonePaired);
            headset.Text = state;
            headset.ForeColor = hsDot.ForeColor = l == Link.Green ? Color.SeaGreen : l == Link.Orange ? Color.DarkGoldenrod : Color.Firebrick;
        }
        void LinkTick()
        {
            if (link == Link.Green || closing || finding) return;
            var at = pairedIp.Length > 0 ? $" ({pairedIp})" : "";
            if (AlvrConnecting()) { if (link != Link.Orange || !linkConnecting) { SetLink(Link.Orange, string.Format(L.Streamer_Connecting, at)); linkConnecting = true; } }
            else if (link == Link.Orange && (DateTime.UtcNow - lastSeen).TotalSeconds > 30) SetLink(Link.Red, string.Format(L.Streamer_NotFoundSearching, at));
        }
        DateTime configSeen; string watchRate; double watchCap;
        /// the field-of-view override as the host command takes it: "off", or "on outer inner upper lower render_quality" (tangents, then 0..1)
        // 1.4-foundation E4: the field of view is no longer forwarded live (it is compiled per streamer start: the box, the stream size, the foveation, the mask)

        void ConfigWatchStart()
        {
            watchRate = settings.FrameGenRate; watchCap = settings.FrameGenCapFps; watchSharpen = Json.Bool(settings.Root, "video.client_sharpen", true);
            try { configSeen = File.GetLastWriteTimeUtc(Paths.Settings); } catch { }
            configWatch.Tick += (s, e) =>
            {
                DateTime w; try { w = File.GetLastWriteTimeUtc(Paths.Settings); } catch { return; }
                if (w == configSeen) return;
                configSeen = w;
                settings.Root = Json.Load(Paths.Settings);
                Ui.TellUnreadable(this);   // broken by a hand edit while the streamer runs: said once; the defaults apply until it is repaired (the file is kept aside before any save)
                ForwardConfigChanges();
            };
            configWatch.Start();
        }

        /// What the Advanced window changed in config\airframexr.json that the running host takes live: the frame generation rate and cap, and the field of view the game is
        /// told (a game that starts later takes it). Only a value that differs from the last one sent is sent: nothing is repeated while the user does not touch a field.
        public void ForwardConfigChanges()
        {
            if (settings.FrameGenRate != watchRate)
            {
                watchRate = settings.FrameGenRate;
                host.Send("frame_gen_rate " + watchRate);
                fgRateFromHost = true;
                var pos = Array.IndexOf(FgRates, watchRate);
                if (pos >= 0 && fgRate.Value != pos) fgRate.Value = pos;
                fgRateFromHost = false;
                Log.Write("INFO", "frame generation rate " + watchRate + " (Advanced settings)");
            }
            if (settings.FrameGenCapFps != watchCap) { watchCap = settings.FrameGenCapFps; host.Send("frame_gen_cap " + watchCap.ToString("0.#", CultureInfo.InvariantCulture)); Log.Write("INFO", "frame generation cap " + watchCap + " fps (Advanced settings)"); }
            // 1.4: the headset app's sharpening, live (the FOV card)
            var sharpen = Json.Bool(settings.Root, "video.client_sharpen", true);
            if (watchSharpen == null) watchSharpen = sharpen;
            else if (sharpen != watchSharpen) { watchSharpen = sharpen; host.Send("client_sharpen " + (sharpen ? "on" : "off")); Log.Write("INFO", "headset sharpening " + (sharpen ? "on" : "off") + " (the FOV card, live)"); }
        }

        readonly ToolTip tips = new ToolTip { AutoPopDelay = 20000, InitialDelay = 400 };

        // The desktop mirror is an OpenXR app of its own (bin\mirrordesktop.exe): it runs while the toggle is on, a headset is connected and no game runs. A game
        // starting takes the headset (the app leaves by itself when the shim signals it; this only makes sure it is gone), and the mirror returns when it ends.
        static bool IsMirrorApp(string exe) => Games.IsHidden(exe);
        // A game that ends is not always over: some start an OpenXR session for a moment (a console or launcher stage), end it, and open the real one seconds later. The mirror waits
        // this long after a game ends before it comes back, so it is not on the headset when the game returns (the mirror also waits by itself while another app has the runtime loaded).
        const int MirrorReturnDelayS = 5;
        DateTime mirrorNotBefore = DateTime.MinValue;
        Process mirrorProc; bool headsetConnected; int mirrorFails; DateTime mirrorStarted;
        internal bool HeadsetConnected => headsetConnected;
        internal DateTime ViewsDeclaredAt { get; private set; } = DateTime.MinValue;   // the calibration waits for the headset's views on a new connection
        readonly Timer mirrorTimer = new Timer { Interval = 1500 };
        void MirrorSync()
        {
            mirrorTimer.Stop();
            bool want = mirror.Checked && headsetConnected && !gameRunning && !closing && !finding && mirrorFails < 3;
            bool alive = mirrorProc != null && !mirrorProc.HasExited;
            if (!want && alive) { try { mirrorProc.Kill(); } catch { } mirrorProc = null; Log.Write("INFO", "desktop mirror stopped"); }
            else if (want && !alive) { mirrorTimer.Interval = (int)Math.Max(1500, (mirrorNotBefore - DateTime.Now).TotalMilliseconds); mirrorTimer.Start(); }   // a moment after a game ends or the headset connects: the previous session has to be gone
        }
        void MirrorStart()
        {
            mirrorTimer.Stop();
            if (!(mirror.Checked && headsetConnected && !gameRunning && !closing && !finding) || (mirrorProc != null && !mirrorProc.HasExited)) return;
            if (!File.Exists(Paths.MirrorDesktop)) { footer.Text = L.Streamer_MirrorMissing; footer.ForeColor = Color.Firebrick; return; }
            try
            {
                var p = Process.Start(new ProcessStartInfo(Paths.MirrorDesktop) { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = Paths.Bin });
                p.EnableRaisingEvents = true;
                mirrorProc = p; mirrorStarted = DateTime.Now;
                p.Exited += (s, e) => BeginInvoke((Action)(() =>
                {
                    if (mirrorProc != p) return;
                    mirrorProc = null;
                    int code = 0; try { code = p.ExitCode; } catch { }
                    bool quick = (DateTime.Now - mirrorStarted).TotalSeconds < 8;
                    Log.Write(code == 0 || !quick ? "INFO" : "WARN", $"desktop mirror ended (code {code})");
                    if (code == 2) { mirrorFails = 3; footer.Text = L.Streamer_MirrorCannotCapture; footer.ForeColor = Color.Firebrick; }
                    else if (quick && code != 0) mirrorFails++;
                    else mirrorFails = 0;
                    MirrorSync();
                }));
                Log.Write("INFO", "desktop mirror started");
            }
            catch (Exception e) { Log.Write("ERROR", "desktop mirror: " + e.Message); mirrorFails = 3; }
        }

        void NeedFind(bool on) { find.Visible = on; }

        void CheckFirewall()
        {
            if (Ui.ScreenshotPath() != null || NoHost) return;
            System.Threading.Tasks.Task.Run(() => Firewall.Check(Paths.Host)).ContinueWith(t =>
            {
                try
                {
                    BeginInvoke((Action)(() =>
                    {
                        var st = t.Result;
                        var bad = st == FirewallState.Blocked || st == FirewallState.Missing;
                        fwWarn.Visible = fwFix.Visible = bad;
                        fwWarn.Text = st == FirewallState.Blocked ? L.Streamer_FirewallBlocks
                                    : L.Streamer_FirewallNoRule;
                        Log.Write(bad ? "WARN" : "INFO", "firewall: " + st);
                    }));
                }
                catch { }
            });
        }

        /// a slider row: `large` (the Streamer page since 2.0.1) with a number box beside the slider and the page's type; otherwise (the Advanced page's brightness,
        /// contrast and saturation, owner 2026-12-05: the other pages as they were) the value as text, as in 2.0.0
        void AddKnob(TableLayoutPanel t, string name, int min, int max, double def, Func<double> get, Action<AppSettings, double> set, string tip = null, bool large = true)
        {
            var k = new Knob { Name = name, Def = def, Get = get, Set = set,
                               Bar = new TrackBar { Minimum = min, Maximum = max, TickStyle = TickStyle.None, SmallChange = 5, LargeChange = 10, Width = large ? 200 : 170, AutoSize = false, Height = 26, AccessibleName = name } };
            k.Bar.Value = (int)Math.Max(min, Math.Min(max, Math.Round(get() * 100)));
            string V(int v) => (v / 100.0).ToString("0.00", CultureInfo.InvariantCulture);
            bool sync = false;
            Control value;
            if (large)
            {
                // the value in a number box beside the slider (the prototype): either one moves the other; the setting is written once, from the slider
                k.Value = new NumericUpDown { DecimalPlaces = 2, Increment = 0.01m, Minimum = min / 100m, Maximum = max / 100m, Width = 72, Margin = new Padding(10, 2, 3, 3), AccessibleName = name + L.Streamer_ValueSuffix };
                sync = true; k.Value.Value = k.Bar.Value / 100m; sync = false;
                k.Value.ValueChanged += (s, e) => { if (sync) return; sync = true; k.Bar.Value = (int)Math.Round(k.Value.Value * 100); sync = false; };
                value = k.Value;
            }
            else value = k.ValueText = Ui.Line(V(k.Bar.Value));
            k.Bar.ValueChanged += (s, e) =>
            {
                var v = k.Bar.Value / 100.0;
                if (k.ValueText != null) k.ValueText.Text = V(k.Bar.Value);
                else if (!sync) { sync = true; k.Value.Value = k.Bar.Value / 100m; sync = false; }
                settings.Change(st => k.Set(st, v));
                SendDisplay();
            };
            var label = large ? Ui.Line(name + ":", LineFont) : Ui.Line(name + ":");
            t.Controls.Add(label);
            t.Controls.Add(k.Bar);
            t.Controls.Add(value);
            if (tip != null) { tips.SetToolTip(label, tip); tips.SetToolTip(k.Bar, tip); }
            knobs.Add(k);
        }

        // The eye-height override exists for the Vision Pro, whose floor estimate is unreliable. A Quest (or any other headset) reports its
        // floor height correctly, and the override only displaced the user (Valor Mortis, 2026-10-17): for those the knob is greyed out and
        // the host is handed 0 = the headset's own floor; the saved value stays for the next Vision Pro session.
        bool heightFromHeadset, heightUiFromCode;
        double reportedHeight;
        Action fgEnableAll;

        // The proposal from config\games\<exe>.json for the running game on the connected headset (null = no run recorded). Levels in order; a level
        // counts when its last run lasted 30 s or more; "clean" = in the typical 10-second window the headset repeated under 5 % of its periods
        // AND the game was late for under 5 % of the host's boundaries (`host_repeats_typ`: a game under the level's cap leaves boundaries with
        // nothing new; until 2.1.0 the host re-sent its last frame there and the headset, shown a frame every period, did not count the frozen
        // content: Valor Mortis at 1/2 on the Vision Pro read 0.4 % headset / 14 % host, 2026-10-17; since 2.1.0 the host sends nothing and the
        // headset counts those periods too). The fastest clean level is proposed; if that run rendered at least 95 % of the level's fps cap (the
        // game was held back) and the next level has no run yet, the next level is proposed once. No clean level: the one with the fewest
        // repeats, the larger of the two counts (added, a 2.1.0 run would count the game's late periods twice).
        static readonly string[] Levels = { "third", "half" };
        static readonly double[] LevelCap = { 1.0 / 3, 0.5 };
        (string level, string why)? Recommend(string exe, string hs)
        {
            try
            {
                var gd = Games.Load(exe);
                if (!(gd.TryGetValue("levels", out var lv) && lv is Dictionary<string, object> byHeadset && byHeadset.TryGetValue(hs, out var h) && h is Dictionary<string, object> runs)) return null;
                int best = -1; bool bestClean = false; double bestScore = 9.0; Dictionary<string, object> bestRun = null;
                for (int i = 0; i < Levels.Length; i++)
                {
                    if (!(runs.TryGetValue(Levels[i], out var ro) && ro is Dictionary<string, object> run) || Json.Val(run, "seconds") < 30) continue;
                    double headsetRep = Json.Val(run, "headset_repeated_typ"), hostRep = Json.Val(run, "host_repeats_typ");
                    if (double.IsNaN(hostRep)) hostRep = 0;
                    bool clean = headsetRep < 0.05 && hostRep < 0.05;
                    // a clean level beats any dirty one and a faster clean level beats a slower one; among dirty ones the fewest repeats
                    double score = Math.Max(headsetRep, hostRep);
                    if (clean || (!bestClean && (best < 0 || score < bestScore))) { best = i; bestClean = clean; bestScore = score; bestRun = run; }
                }
                if (best < 0) return null;
                string[] names = { "x3", "x2" };   // in the order of Levels
                var fps = Json.Val(bestRun, "rendered_fps"); var hz = Json.Val(bestRun, "display_hz");
                var low = Json.Val(bestRun, "rendered_fps_low");
                var text = string.Format(L.Streamer_RecLastRun, names[best], fps, (low > 0 ? string.Format(L.Streamer_RecSlowestTenth, low) : ""), Json.Val(bestRun, "headset_repeated_typ") * 100, Json.Val(bestRun, "headset_repeated_p90") * 100, Json.Val(bestRun, "host_repeats_typ") * 100);
                if (bestClean && best < Levels.Length - 1 && hz > 0 && fps >= 0.95 * hz * LevelCap[best] && !runs.ContainsKey(Levels[best + 1]))
                    return (Levels[best + 1], string.Format(L.Streamer_RecToTry, names[best + 1], names[best], fps));
                return (Levels[best], text);
            }
            catch { return null; }
        }

        void ApplyRecommendation(bool apply)
        {
            recommendationApplied = false;
            if (currentExe.Length == 0 || headsetName.Length == 0) { fgEnableAll?.Invoke(); return; }
            var rec = Recommend(currentExe, headsetName);
            if (rec == null)
            {
                fgRateText.Text = string.Format(L.Streamer_NoRunYet, currentExe, headsetName);
            }
            else if (apply)
            {
                var pos = Array.IndexOf(FgRates, rec.Value.level);
                if (pos >= 0 && fgRate.Value != pos) fgRate.Value = pos;   // sends frame_gen_rate and saves, like a hand move
                recommendationApplied = true;
                fgRateText.Text = string.Format(L.Streamer_AutoFor, currentExe, rec.Value.why);
            }
            else
            {
                fgRateText.Text = string.Format(L.Streamer_RecordedFor, currentExe, rec.Value.why);
            }
            fgEnableAll?.Invoke();
        }

        void HeightSource(string headsetName)
        {
            if (string.IsNullOrEmpty(headsetName)) return;
            this.headsetName = headsetName;
            var fromHeadset = AppSettings.KindOf(headsetName) != HeadsetKind.VisionPro;   // Auto eye height is the Vision Pro's; the others report their floor
            if (fromHeadset == heightFromHeadset) return;
            heightFromHeadset = fromHeadset;
            UpdateHeightUi();
            SendDisplay();
        }

        // Auto (or any non-Apple headset, whose floor is right) sends 0 = the headset's own floor estimate; Manual sends the typed value
        bool HeightAuto => heightFromHeadset || settings.HeightMode == "auto";
        void UpdateHeightUi()
        {
            heightUiFromCode = true;
            heightMode.Enabled = !heightFromHeadset;
            heightMode.Value = HeightAuto ? 0 : 1;
            heightBox.Enabled = !HeightAuto;
            heightReport.Visible = HeightAuto && reportedHeight > 0;
            heightReport.Text = reportedHeight > 0 ? L.Streamer_HeadsetReports + reportedHeight.ToString("0.00", CultureInfo.InvariantCulture) + " m" : "";
            heightUiFromCode = false;
        }

        void SendDisplay()
        {
            string f(double v) => v.ToString("0.00", CultureInfo.InvariantCulture);
            host.Send("gamma " + f(settings.Gamma));
            host.Send("height " + f(HeightAuto ? 0 : settings.Height));
            host.Send($"color {f(settings.Brightness)} {f(settings.Contrast)} {f(settings.Saturation)} {f(settings.Sharpening)}");
        }

        /// The virtual cable as the default output, the PC's output muted, the cable held at 100 %: what startairframexr.bat did, restored when the streamer closes.
        /// Before the host starts: ALVR's own mute_when_streaming mutes the captured device (the cable now), so the streamer switches it off in session.json.
        void StartAudioRoute()
        {
            var s = Json.Load(Paths.Session);   // the session compiled for this start (StartHost compiled it just before)
            var enabled = Json.Bool(s, "session_settings.audio.game_audio.enabled", true);
            var part = Json.Bool(s, "session_settings.audio.game_audio.content.device.set", false) ? Convert.ToString(Json.Get(s, "session_settings.audio.game_audio.content.device.content.NameSubstring")) : "";
            var cfg = new AppSettings();
            var micOn = Json.Bool(s, "session_settings.audio.microphone.enabled", false);
            // the headset microphone and the cable route cannot coexist (ALVR refuses a microphone that points at the captured cable): the microphone wants process loopback
            var process = cfg.AudioCapture == "process" || micOn;
            if (micOn && cfg.AudioCapture != "process") Log.Write("INFO", "audio: the microphone is on, game audio is captured with process loopback (the cable is the microphone's)");
            if (micOn)
            {
                audio.StartMicrophone(true);
                if (AudioRoute.FindMicrophoneCable() == null && !Environment.GetCommandLineArgs().Contains("--test") && Ui.ScreenshotPath() == null) using (var f = new CableForm(true)) f.ShowDialog(this);
            }
            if (process)
            {
                // Windows' process loopback: ALVR captures the PC's audio itself (the host inherits this variable), nothing else to route
                Environment.SetEnvironmentVariable("AIRFRAMEXR_AUDIO_CAPTURE", "process");
                audio.StartMuteOnly(enabled, cfg.MuteSpeakers);
            }
            else
            {
                Environment.SetEnvironmentVariable("AIRFRAMEXR_AUDIO_CAPTURE", null);
                if (audio.Start(part, enabled, cfg.MuteSpeakers) && Json.Bool(s, "session_settings.audio.game_audio.content.mute_when_streaming", true))
                {
                    Json.Set(s, "session_settings.audio.game_audio.content.mute_when_streaming", false);
                    try { Json.Save(Paths.Session, s); Log.Write("INFO", "audio: ALVR's mute_when_streaming switched off (the streamer mutes the PC output itself)"); } catch (Exception e) { Log.Write("WARN", "audio: cannot write session.json: " + e.Message); }
                }
                if (audio.CableMissing && !Environment.GetCommandLineArgs().Contains("--test") && Ui.ScreenshotPath() == null) using (var f = new CableForm()) f.ShowDialog(this);
            }
            var plan = new AppSettings().PowerPlan;
            if (plan.Length > 0) System.Threading.Tasks.Task.Run(() => { var m = PowerPlan.Apply(plan); if (m != null) Log.Write("INFO", m); });
        }

        /// the test driver's --show: the window and its demo state without a streamer (nothing to start in the test folder)
        public static bool NoHost;
        public void StartHost()
        {
            if (host.Running || NoHost) return;
            headsetConnected = false; MirrorSync();
            var hs = Session.Headset(Session.Load());
            pairedName = hs?.Item2 ?? "";
            pairedIp = hs?.Item3 ?? "";
            if (hs == null) SetLink(Link.Red, L.Streamer_ClickFindHeadset, L.Streamer_NonePaired); else SetLink(Link.Red, string.Format(L.Streamer_NotFoundSearchingIp, pairedIp));
            if (!linkTimer.Enabled) { linkTimer.Tick += (s, e) => LinkTick(); linkTimer.Start(); }
            NeedFind(true);
            var args = $"--install-dir \"{Paths.Dir}\" --shim --daemon --gui" + (debug.Checked ? " --debug" : "");
            // session.json is transient: compiled from the golden master (session.base.json) and the settings at every start (the stream fit, the foveation, the render choice)
            var compiled = SessionCompiler.Compile(new AppSettings(), AppSettings.ReadClientFov());
            if (compiled != null) Log.Write("INFO", compiled);
            compiledView = PipelineModel.PictureEdgesFoveation.Last?.View; boxWarned = false;   // the box this start sized the stream for (Vision Pro), compared with what the headset declares
            StartAudioRoute();
            var err = host.Start(args, hmdDebug.Checked);
            if (err != null)
            {
                MessageBox.Show(this, err, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Error);
                Log.Write("ERROR", host.StartErrorEn ?? err);
                return;
            }
            footer.Text = L.Streamer_RunningOpenApp;
            Log.Write("INFO", "streamer started: alvr_host " + args);
        }

        double[] compiledView, pendingBox; bool boxWarned; bool? watchSharpen;
        System.Windows.Forms.Timer boxTimerField;
        System.Windows.Forms.Timer boxTimer { get { if (boxTimerField == null) { boxTimerField = new System.Windows.Forms.Timer { Interval = 2000 }; boxTimerField.Tick += (s, e) => { boxTimerField.Stop(); CheckCompiledBox(pendingBox); }; } return boxTimerField; } }
        /// docs/FOV_CONTRACT_PLAN.md phase 0: the stream was sized at this start for the box the headset declared at its last connection (config\airframexr_views.json). When the
        /// headset now declares another one (its FoV sliders moved, or no box was saved yet), the size and the foveation are for the wrong box until the next start: say so once.
        void CheckCompiledBox(double[] declared)
        {
            if (compiledView == null || declared == null) return;
            string T(double[] v) => string.Join(" / ", v.Select(x => x.ToString("0.00", CultureInfo.InvariantCulture)));
            if (Enumerable.Range(0, 4).All(k => Math.Abs(declared[k] - compiledView[k]) <= 0.01))
            {
                // a later declaration matches (a reconnect starts with the headset's transient first one: 2026-11-19, 00:12:59 then 00:13:03): take the warning back
                if (boxWarned) { boxWarned = false; Log.Write("INFO", $"field of view: the headset now declares {T(declared)}, the box the stream was sized for"); footer.Text = L.Streamer_FovMatches; footer.ForeColor = Color.SeaGreen; }
                return;
            }
            if (boxWarned) return;
            boxWarned = true;
            bool sent = PipelineModel.PictureEdgesFoveation.Last?.BoxSource?.StartsWith("the restriction, sent") == true;   // 1.4: the box was sent to the headset app
            Log.Write("WARN", $"field of view: the headset declares {T(declared)}, the stream was sized for {T(compiledView)}; " + (sent
                ? "the headset app did not take the box the streamer sent (a 1.3 app declares its own FoV sliders' box: update the app to 1.4, or set its sliders as the FOV card says)"
                : "the box is saved now: restart the streamer to size the stream for it"));
            footer.Text = sent ? L.Streamer_FovNotTaken
                               : L.Streamer_FovDiffers;
            footer.ForeColor = Color.DarkGoldenrod;
        }

        /// The stream fit (docs/FOV_PIPELINE_OPTIM.md, Advanced window): writes nothing. The golden master keeps the resolution the user chose; the fit size is compiled into
        /// session.json at the streamer start (SessionCompiler). Here only the footer says that a running streamer is on another size than the next start will give.
        void ApplyStreamFit(double[] declared, bool fromHeadset)
        {
            try
            {
                if (!fromHeadset) return;
                var st = new AppSettings();
                if (!st.StreamFitWindow || declared == null || st.StreamReferenceEye == null || st.StreamReferenceFov == null) return;
                var fe = PipelineModel.FitEye(st.StreamReferenceEye, st.StreamReferenceFov, declared);
                int w = Math.Min(fe[0], PipelineModel.MaxEyeWidth), h = Math.Min(fe[1], PipelineModel.MaxEyeHeight);
                var cur = PipelineModel.StreamEye(Json.Load(Paths.Session));
                if (cur != null && cur[0] == w && cur[1] == h) return;
                Log.Write("INFO", $"stream fit: {w} x {h} per eye over the headset's window (the running streamer has {(cur == null ? "?" : cur[0] + " x " + cur[1])}), compiled at the next streamer start");
                footer.Text = string.Format(L.Streamer_StreamFit, w, h); footer.ForeColor = Color.DarkGoldenrod;
            }
            catch (Exception ex) { Log.Write("WARN", "stream fit: " + ex.Message); }
        }

        /// The streamer owns UDP 9943 (headset discovery), so it stops while the dialog searches; a chosen headset is paired (saved address) and
        /// the streamer starts again either way.
        void FindHeadset(bool autoPick)
        {
            if (finding) return;
            if (gameRunning && !autoPick && MessageBox.Show(this, L.Streamer_GameRunningSearch,
                    "AirFrameXR", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            finding = true;
            find.Enabled = false;
            closing = true;
            SetLink(Link.Red, L.Streamer_SearchingNetwork);
            host.Stop();
            Log.Write("INFO", "find headset: streamer stopped, searching");
            try
            {
                using (var dlg = new FindHeadsetForm(Session.Headset(Session.Load()), autoPick))
                    if (dlg.ShowDialog(this) == DialogResult.OK)
                    {
                        var session = Session.Load();
                        Session.Pair(session, dlg.ChosenHost, dlg.ChosenName, dlg.ChosenIp);
                        Session.Save(session);
                        string ch = dlg.ChosenHost, cn = dlg.ChosenName, ci = dlg.ChosenIp;
                        settings.Change(st => { st.HeadsetHost = ch; st.HeadsetName = cn; st.HeadsetIp = ci; });
                        Log.Write("INFO", $"find headset: paired {dlg.ChosenName} ({dlg.ChosenHost}) at {dlg.ChosenIp}");
                    }
                    else Log.Write("INFO", "find headset: cancelled");
            }
            catch (Exception e) { Log.Write("ERROR", "find headset failed: " + e.Message); }
            closing = false;
            finding = false;
            find.Enabled = true;
            restarts = 0;
            StartHost();
        }

        void HostExited(int code)
        {
            if (expectedExits > 0) { expectedExits--; return; }
            if (closing) return;
            Log.Write("ERROR", $"alvr_host.exe exited unexpectedly (code {code})");
            SetLink(Link.Red, L.Streamer_StoppedSeeLogs);
            if (code == 7)   // setup problem (e.g. config\session.json missing or broken): say what to do, do not restart
            {
                SetLink(Link.Red, L.Streamer_SetupProblem);
                footer.Text = setupError ?? host.LastError ?? L.Streamer_SetupProblemCheckLogs;
                footer.ForeColor = Color.Firebrick;
                return;
            }
            if (restarts++ < 3)
            {
                footer.Text = string.Format(L.Streamer_ExitedRestarting, code, restarts);
                var t = new Timer { Interval = 2000 };
                t.Tick += (s, e) => { t.Stop(); t.Dispose(); StartHost(); };
                t.Start();
            }
            else footer.Text = string.Format(L.Streamer_ExitedSeveral, code, (host.LastError != null ? string.Format(L.Streamer_Saying, host.LastError) : ""));
        }

        static string F(double v, string fmt) => double.IsNaN(v) ? "  -" : v.ToString(fmt, CultureInfo.InvariantCulture);

        internal void HostEvent(string name, Dictionary<string, object> d)
        {
            switch (name)
            {
                case "setup_error":
                    setupError = Json.Text(d, "message");
                    break;
                case "client_connected":
                    HeightSource(Json.Text(d, "name"));
                    var n = Json.Text(d, "name");
                    var ip = Json.Text(d, "ip");
                    SetLink(Link.Green, string.Format(L.Streamer_Connected, (ip.Length > 0 ? ip : pairedIp)), n.Length > 0 ? n : null);
                    NeedFind(false);
                    headsetConnected = true; MirrorSync();
                    if (ip.Length > 0 && ip != settings.HeadsetIp) settings.Change(st => st.HeadsetIp = ip);
                    break;
                case "views_config":   // the box the headset declares (8 tangents): with the stream fit on, the session's stream size follows the saved density
                    ViewsDeclaredAt = DateTime.Now;
                    if (d != null && d.TryGetValue("fov_tan", out var ft) && ft is object[] fa && fa.Length >= 8)
                    {
                        try
                        {
                            var f = fa.Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray();
                            var avg = new[] { (f[0] + f[5]) / 2, (f[1] + f[4]) / 2, (f[2] + f[6]) / 2, (f[3] + f[7]) / 2 };
                            ApplyStreamFit(avg, true);
                            pendingBox = avg; boxTimer.Stop(); boxTimer.Start();   // compared once the declarations settle (the first one of a connection is a transient)
                        }
                        catch (Exception ex) { Log.Write("WARN", "stream fit: " + ex.Message); }
                    }
                    break;
                case "client_disconnected":
                    headsetConnected = false; MirrorSync();
                    NeedFind(true);
                    lastSeen = DateTime.MinValue;
                    SetLink(Link.Red, string.Format(L.Streamer_DisconnectedSearching, pairedIp));
                    break;
                case "headset_seen":
                    // the streamer's discovery (mDNS) saw a headset: show it while nothing is connected; a paired headset whose
                    // address changed is dialled by the streamer itself, keep our note of its address in step
                    if (link != Link.Green)
                    {
                        lastSeen = DateTime.UtcNow;
                        var seenName = Json.Text(d, "hostname"); var seenIp = Json.Text(d, "ip");
                        var paired = pairedName.Length > 0 && (seenName == settings.HeadsetHost || seenIp == pairedIp);
                        if (paired) SetLink(Link.Orange, string.Format(L.Streamer_DetectedWaiting, seenIp)); else SetLink(Link.Orange, string.Format(L.Streamer_DetectedNotPaired, seenIp), seenName);
                        if (paired && seenIp.Length > 0 && seenIp != settings.HeadsetIp) { settings.Change(st => st.HeadsetIp = seenIp); pairedIp = seenIp; }
                    }
                    break;
                case "game_started":
                    if (IsMirrorApp(Json.Text(d, "exe")))
                    {
                        // the desktop mirror is an OpenXR app like a game (the engine records it as one), but it is not played: no generation (it would only add latency to a
                        // static screen), and it must not count as a game for the mirror's own start/stop logic
                        if (frameGen.Checked) host.Send("frame_gen off");
                        break;
                    }
                    game.Text = Json.Text(d, "exe");
                    gameRunning = true; MirrorSync();
                    currentExe = Json.Text(d, "exe");
                    statsBox.Text = L.Streamer_LiveUpdated;
                    ApplyRecommendation(fgRecommend.Checked);
                    break;
                case "game_ended":
                    if (IsMirrorApp(Json.Text(d, "exe")))
                    {
                        if (settings.FrameGen) host.Send("frame_gen on");   // the user's choice comes back for the next game
                        break;
                    }
                    gameRunning = false; mirrorNotBefore = DateTime.Now.AddSeconds(MirrorReturnDelayS); MirrorSync();
                    game.Text = string.Format(L.Streamer_NoneLast, Json.Text(d, "exe"), F(Json.Val(d, "seconds") / 60, "0.0"));
                    VrGuard(Json.Text(d, "exe"), d);
                    break;
                case "game_run":
                    if (IsMirrorApp(Json.Text(d, "exe"))) break;   // the mirror's record is kept by the engine like any game's; the Streaming box keeps the last game's numbers
                    // the streamer recorded the run: the Streaming box turns into the run's record and what will be proposed next time
                    // (no pop-up; the live numbers come back with the next game)
                    {
                        var mins = Json.Val(d, "seconds") / 60;
                        statsBox.Text = string.Format(L.Streamer_LastSession, Json.Text(d, "exe"), F(mins, "0.0"), Json.Text(d, "headset"));
                        string[] names = { "x2", "x3" };   // in the order of FgRates
                        var lvl = Json.Text(d, "level"); var li = Array.IndexOf(FgRates, lvl);
                        var rec = Recommend(Json.Text(d, "exe"), Json.Text(d, "headset"));
                        var ri = rec == null ? -1 : Array.IndexOf(FgRates, rec.Value.level);
                        var net = d != null && d.TryGetValue("net", out var no) ? no as Dictionary<string, object> : null;
                        var rep = HeadsetShown.Repeated(d) * 100; var resub = HeadsetShown.Resubmits(d) * 100;
                        tGame.Set(F(Json.Val(d, "rendered_fps"), "0.0") + " fps", string.Format(L.Streamer_SlowestTenth, F(Json.Val(d, "rendered_fps_low"), "0.0")));
                        tStreamed.Set(F(Json.Val(d, "streamed_fps"), "0.0") + " fps", string.Format(L.Streamer_MinAt, F(Json.Val(d, "seconds") / 60, "0.0"), (li >= 0 ? names[li] : lvl)));
                        tShown.Set(F(HeadsetShown.Fps(d), "0.0") + " fps", string.Format(L.Streamer_RepeatedPeriods, F(rep, "0.0"), (resub > 0 ? string.Format(L.Streamer_Resubmits, F(resub, "0.0")) : ""), F(Json.Val(net, "displayed_fps"), "0")), rep >= 5 ? Color.Firebrick : (Color?)null, resub > 0 ? HeadsetShown.ResubmitWhy : null);
                        tBitrate.Set(F(Json.Val(net, "bitrate_mbps"), "0") + " Mbps", L.Streamer_Average);
                        var latBad = Latency.Absurd(Json.Val(net, "latency_ms"), Json.Val(net, "latency_outliers"), Json.Val(net, "latency_samples")) || Latency.Absurd(Json.Val(net, "latency_p95_ms"));
                        tLatency.Set(latBad ? L.Streamer_NA : F(Json.Val(net, "latency_ms"), "0") + " ms", latBad ? L.Streamer_NotMeasured : string.Format(L.Streamer_P95Streamer, F(Json.Val(net, "latency_p95_ms"), "0"), F(Json.Val(net, "encode_ms") + Json.Val(net, "network_ms") + Json.Val(net, "decode_ms"), "0")), null, latBad ? Latency.Why : Latency.Meaning + L.Streamer_ThisRun + Latency.Split(Json.Val(net, "latency_ms"), Json.Val(net, "encode_ms"), Json.Val(net, "network_ms"), Json.Val(net, "decode_ms")));
                        tLoss.Set(F(Json.Val(net, "packets_lost"), "0"), L.Streamer_PacketsLost, Json.Val(net, "packets_lost") > 0 ? Color.Firebrick : (Color?)null);
                        SubLine();
                        VrGuardRun(d);
                        stats.Text = string.Format(L.Streamer_HostRepeats, F(Json.Val(d, "host_repeats_typ") * 100, "0.0"), F(Json.Val(d, "skipped") * 100, "0.0")) + (rec == null ? "" : string.Format(L.Streamer_NextTime, (ri >= 0 ? names[ri] : rec.Value.level)));
                    }
                    break;
                case "status":
                    var c = d != null && d.TryGetValue("client", out var cc) ? cc as Dictionary<string, object> : null;
                    if (d != null && d.TryGetValue("headset", out var ho) && ho is Dictionary<string, object> hd) HeightSource(Json.Text(hd, "name"));
                    if (d != null && d.ContainsKey("fg_rate") && Json.Text(d, "fg_on") == "True")
                    {
                        // the rate in force (the slider follows the streamer, e.g. a rate set in the config file)
                        var hostRate = Json.Text(d, "fg_rate");
                        var pos = Array.IndexOf(FgRates, hostRate);
                        fgRateFromHost = true;
                        if (pos >= 0 && fgRate.Value != pos) fgRate.Value = pos;
                        fgRateFromHost = false;
                    }
                    if (gameRunning)   // only a real game's windows are shown; a mirror or idle window never replaces the last session's numbers
                    {
                        tGame.Set(F(Json.Val(d, "app_fps"), "0.0") + " fps", "");
                        tStreamed.Set(F(Json.Val(d, "stream_fps"), "0.0") + " fps", L.Streamer_NotStreamed + Json.Text(d, "frames_not_streamed"));
                        tShown.Set(F(double.IsNaN(Json.Val(c, "displayed_fps")) ? Json.Val(c, "client_fps") : Json.Val(c, "displayed_fps"), "0.0") + " fps", "");
                        tBitrate.Set(F(Json.Val(d, "mbps"), "0") + " Mbps", "");
                        var liveBad = Latency.Absurd(Json.Val(c, "total_latency_ms"), Json.Val(c, "latency_outliers"), Json.Val(c, "samples"));
                        tLatency.Set(liveBad ? L.Streamer_NA : F(Json.Val(c, "total_latency_ms"), "0") + " ms", liveBad ? L.Streamer_NotMeasured : string.Format(L.Streamer_EncodeNetworkDecode, F(Json.Val(c, "encode_ms"), "0"), F(Json.Val(c, "network_ms"), "0"), F(Json.Val(c, "decode_ms"), "0")), null, liveBad ? Latency.Why : Latency.Meaning);
                        tLoss.Set(Json.Text(d, "packets_lost"), L.Streamer_PacketsLost, Json.Val(d, "packets_lost") > 0 ? Color.Firebrick : (Color?)null);
                        SubLine();
                        stats.Text = "";
                    }
                    break;
                case "audio_note":   // what AudioRoute reports (replayed by the streamer_events harness): in the log (AudioRoute writes it), no longer in the window (2026-11-10)
                    break;
                case "height_calibrated":
                    reportedHeight = Json.Val(d, "headset_y"); UpdateHeightUi();
                    break;
                case "encode_error":
                    footer.Text = L.Streamer_EncodeError + Json.Text(d, "message");
                    break;
                case "client_capabilities":   // what the headset decodes: the settings' codec line (2.0.3)
                    Handshake.SaveLast(d, settings.HeadsetName);
                    break;
                case "stream_refused":   // 2.0.3: the stream is built once per streamer start; a headset that negotiates another gets none, and why (the host's words)
                    var why = d != null && d.TryGetValue("why", out var w) && w is object[] wa ? string.Join("; ", wa.Select(x => Convert.ToString(x, CultureInfo.InvariantCulture))) : "";
                    footer.Text = string.Format(L.Streamer_StreamRefused, why);
                    footer.ForeColor = Color.Firebrick;
                    break;
            }
        }

        /// uitest.exe: the fullest the window gets (long lines, the firewall warning, every tile filled), to audit the layout at any size and scale.
        /// Commands sent to the engine, in order (the test harness reads them; the live window ignores them).
        public readonly List<string> Sent = new List<string>();

        /// Operates a control the way a person would (harness/streamer_events.py): name = frame_gen | rate | auto | recenter | height_mode | height | gamma | sharpening | brightness | contrast | saturation | debug | hmd_debug | mirror.
        public void UiAction(string name, string value)
        {
            bool on = value == "on";
            void bar(string n) { var k = knobs.First(x => x.Bar.AccessibleName == n); k.Bar.Value = (int)Math.Round(double.Parse(value, CultureInfo.InvariantCulture) * 100); }
            switch (name)
            {
                case "frame_gen": frameGen.Checked = on; break;
                case "rate": fgRate.Value = int.Parse(value); break;
                case "auto": fgRecommend.Checked = on; break;
                case "recenter": recenter.PerformClick(); break;
                case "height_mode": heightMode.Value = value == "auto" ? 0 : 1; break;
                case "height": heightBox.Value = decimal.Parse(value, CultureInfo.InvariantCulture); break;
                case "gamma": bar(L.Streamer_Gamma); break;
                case "sharpening": bar(L.Streamer_Sharpening); break;
                case "brightness": bar(L.Streamer_Brightness); break;
                case "contrast": bar(L.Streamer_Contrast); break;
                case "saturation": bar(L.Streamer_Saturation); break;
                case "debug": debug.Checked = on; break;
                case "hmd_debug": hmdDebug.Checked = on; break;
                case "mirror": mirror.Checked = on; break;
                case "settings_fov":   // the replay harness: the Advanced window wrote the override ("off" or "on outer inner upper lower"), the watcher compares and forwards
                    {
                        var p = value.Split(' ');
                        string[] keys = { "video.fov_outer", "video.fov_inner", "video.fov_upper", "video.fov_lower", "video.fov_render_quality" };
                        global::AirFrameXR.Json.Set(settings.Root, "video.fov_override", p[0] == "on");
                        for (int i = 0; i < 5 && p[0] == "on" && i + 1 < p.Length; i++) global::AirFrameXR.Json.Set(settings.Root, keys[i], double.Parse(p[i + 1], CultureInfo.InvariantCulture));
                        ForwardConfigChanges();
                        break;
                    }
                case "settings_baseline": watchRate = settings.FrameGenRate; watchCap = settings.FrameGenCapFps; break;   // the replay harness: what the streamer sent at its start
                case "settings_touch": ForwardConfigChanges(); break;   // the replay harness: the file changed but not a forwarded value
                case "advanced":
                    {
                        Button b = null; var todo = new Stack<Control>(); todo.Push(this);
                        while (todo.Count > 0 && b == null) { var c = todo.Pop(); if (c is Button bb && bb.AccessibleName == "Advanced") b = bb; foreach (Control k in c.Controls) todo.Push(k); }
                        b?.PerformClick();
                        break;
                    }
            }
        }
        public decimal HeightMin => heightBox.Minimum;
        public decimal HeightMax => heightBox.Maximum;

        // VR guard (the engine's one check per game, shim VrGuardCheck -> game_ended "vr_guard"): a setting outside AirFrameXR that breaks VR was active in
        // the game's process. Shown in the footer, red and bold, until the next message: the user is in the headset when the game runs. The run's record
        // (game_run, next, when the run was long enough to be recorded) replaces it with the whole diagnosis (VrGuardRun).
        void VrGuard(string exe, Dictionary<string, object> d)
        {
            var list = d != null && d.TryGetValue("vr_guard", out var v) ? v as System.Collections.IEnumerable : null;
            var seen = new List<string>();
            if (list != null) foreach (var o in list) seen.Add(Convert.ToString(o));
            lastSmoothMotion = seen.Contains("smooth_motion");   // the run's record is judged with it (VrGuardRun)
            lastRepeatPattern = seen.Contains("repeat_pattern") && !Json.Bool(settings.Root, "video.drop_duplicate_frames", false);   // category 9: the pattern, with the compatibility mode off
            if (!lastSmoothMotion && !lastRepeatPattern) { GuardFooter(null, exe); return; }   // a clean game clears the last one's warning
            var found = VrGuardRules.Diagnose(new Dictionary<string, object> { ["exe"] = exe }, new VrGuardRules.Context { SmoothMotion = lastSmoothMotion, RepeatPattern = lastRepeatPattern });
            GuardKeep(found, exe, double.NaN);
            GuardFooter(found, exe);
            if (lastSmoothMotion) Log.Write("WARN", "VR guard: NVIDIA Smooth Motion was active in " + exe);
            if (lastRepeatPattern) Log.Write("WARN", "VR guard: " + exe + " submitted each picture more than once while the compatibility mode was off");
        }
        /// The page's VR guard panel (2.0.1; until 2.0.0 a bold line in the status line): the last game's verdict, alert red, warning dark orange, nothing to change
        /// green; the cause and its action under it (VrGuardRules.Summary) and the report with the Apply buttons behind the button.
        void GuardFooter(List<VrGuardRules.Finding> found, string exe = null, double seconds = double.NaN)
        {
            var line = VrGuardRules.Summary(found);
            var what = (exe == null || exe.Length == 0 ? L.Streamer_TheLastGame : exe) + (double.IsNaN(seconds) ? "" : $", {F(seconds / 60, "0.0")} min");
            if (line == null)
            {
                guardState.Text = string.Format(L.Streamer_LastGameNothing, what); guardState.ForeColor = guardDot.ForeColor = Color.SeaGreen;
                guardText.Visible = false; guardOpen.Visible = false;
                return;
            }
            guardState.Text = found.Count == 1 ? string.Format(L.Streamer_LastGameOneFinding, what, found.Count) : string.Format(L.Streamer_LastGameFindings, what, found.Count);
            guardState.ForeColor = guardDot.ForeColor = VrGuardRules.AnyAlert(found) ? Color.Firebrick : Color.FromArgb(0xA8, 0x55, 0x00);
            foreach (var pre in new[] { "VR guard alert: ", "VR guard warning: " }) if (line.StartsWith(pre)) line = line.Substring(pre.Length);
            guardText.Text = line; guardText.ForeColor = Color.Black; guardText.Visible = true; guardOpen.Visible = true;
        }
        bool lastSmoothMotion, lastRepeatPattern;

        // VR guard, stage 1 (docs/PLAN_VR_GUARD.md, tools/gui/VrGuard.cs): the run's record judged stage by stage; the cause and its action in the footer, every
        // finding in the log. A clean run clears the footer; a click on the footer opens the report with the apply buttons (GuardOpen, VrGuardForm).
        void VrGuardRun(Dictionary<string, object> d)
        {
            var ctx = new VrGuardRules.Context { Synthesis = settings.FrameGenSynthesis, StreamDensity = PipelineModel.StreamDensity.Mode(settings), Kind = settings.Kind, SmoothMotion = lastSmoothMotion,
                StreamSizeManual = settings.Kind != HeadsetKind.VisionPro || settings.StreamSizeManual, EncodeProfile = settings.EncodeProfile, RepeatPattern = lastRepeatPattern,
                // the headset's own size and its offered rates: the Vision Pro's default resolution (its rate is never proposed); a Quest's rates (its size is not known here)
                HeadsetEye = settings.Kind == HeadsetKind.VisionPro ? new[] { 3648, 3200 } : null, OfferedRates = settings.Kind == HeadsetKind.VisionPro ? null : new[] { 72.0, 80, 90, 120 },
                Hags = VrGuardRules.ReadHags() };
            try   // the constant bitrate a bitrate action starts from (the golden master, as the Settings panel shows it)
            {
                var s = Session.Load();
                if (Json.Str(s, "session_settings.video.bitrate.mode.variant", "ConstantMbps") == "ConstantMbps") ctx.BitrateMbps = Json.Num(s, "session_settings.video.bitrate.mode.ConstantMbps", double.NaN);
            }
            catch (Exception e) { Log.Write("WARN", "VR guard: the bitrate setting: " + e.Message); }
            List<VrGuardRules.Finding> found, english;
            try { found = VrGuardRules.Diagnose(d, ctx); english = Lang.Current == "en" ? found : Lang.InEnglish(() => VrGuardRules.Diagnose(d, ctx)); }   // 2.0.2: the log keeps the English (the diagnosis is a pure function: built again with English texts)
            catch (Exception e) { Log.Write("WARN", "VR guard: " + e.Message); return; }
            foreach (var f in english)
                Log.Write("WARN", $"VR guard ({f.Id}{(f.Consequence ? ", a consequence" : "")}): {f.Text}" + (f.Streamer != null ? " Streamer: " + f.Streamer : "") + (f.Outside != null ? $" {f.OutsideTitle}: " + f.Outside : "") + (f.Note != null ? " Note: " + f.Note : ""));
            found = VrGuardRules.Shown(found);   // a finding without a lever stays in the log
            GuardKeep(found, Json.Text(d, "exe"), Json.Val(d, "seconds"));
            GuardFooter(found, Json.Text(d, "exe"), Json.Val(d, "seconds"));
            // an alert while the user does not look at this window (in the headset, the window minimized or behind the game): one notification per run; a
            // warning stays in the footer
            if (found.Count > 0 && VrGuardRules.AnyAlert(found) && (FindForm()?.WindowState == FormWindowState.Minimized || Form.ActiveForm == null))
                GuardNotify((found.Find(f => f.Alert) ?? found[0]).Text);
        }

        // VR guard, step 4 (docs/PLAN_VR_GUARD.md): the last run's findings behind the footer's click, the report window, Apply, the notification
        List<VrGuardRules.Finding> guardFound;
        string guardTitle;
        VrGuardForm guardForm;
        NotifyIcon guardIcon;
        bool guardHooked;

        void GuardKeep(List<VrGuardRules.Finding> found, string exe, double seconds)
        {
            guardFound = found != null && found.Count > 0 ? found : null;
            guardTitle = string.Format(L.Streamer_VrGuardExe, exe) + (double.IsNaN(seconds) ? "" : $", {F(seconds / 60, "0.0")} min") + $", {DateTime.Now.ToString("d MMM HH:mm", CultureInfo.InvariantCulture)}";
            if (guardHooked) return;
            guardHooked = true;
            Disposed += (s, e) => { guardIcon?.Dispose(); guardIcon = null; };
        }

        void GuardOpen()
        {
            if (guardFound == null) return;
            if (guardForm != null && !guardForm.IsDisposed) { guardForm.Close(); }
            guardForm = new VrGuardForm(guardTitle, guardFound, GuardApply);
            guardForm.Show(this);
        }

        /// Apply from the report: what the window can change live goes through its own controls (they send the host command and save, as a hand change does);
        /// the rest is saved for the next start (the synthesis and the stream sharpness are read when the streamer starts).
        string GuardApply(string key, object value)
        {
            Log.Write("INFO", $"VR guard: apply {key} = {Convert.ToString(value, CultureInfo.InvariantCulture)}");
            // a change for the next streamer start: the window's notice bar offers the restart (2.0)
            string Later(string said, string what, string whatEn) { StreamerProc.NeedsRestart(what, whatEn); return said; }
            if (key == "video.frame_gen" && value is bool on) { frameGen.Checked = on; return on ? L.Streamer_AppliedFgOn : L.Streamer_AppliedFgOff; }
            if (key == "video.frame_gen_rate" && value is string r && Array.IndexOf(FgRates, r) >= 0 && fgRate.Enabled) { fgRate.Value = Array.IndexOf(FgRates, r); return string.Format(L.Streamer_AppliedFgRate, Ui.FgName(r)); }
            if (key == VrGuardRules.BitrateKey && value is int mbps)
            {
                // as the Settings panel saves it: the golden master's constant bitrate, then the stream size that follows the bitrate (a Vision Pro, Automatic size)
                var s = Session.Load();
                Json.Set(s, "session_settings.video.bitrate.mode.variant", "ConstantMbps");
                Json.Set(s, "session_settings.video.bitrate.mode.ConstantMbps", mbps);
                Session.Save(s);
                PipelineModel.PictureEdgesFoveation.ApplyToFiles(settings, false);
                return Later(string.Format(L.Streamer_SavedMbps, mbps), string.Format(L.Streamer_MbpsVrGuard, mbps), string.Format(LE.Streamer_MbpsVrGuard, mbps));
            }
            if (key == VrGuardRules.FpsKey && value is int fps)
            {
                var s = Session.Load();   // the golden master's refresh rate, as the Settings panel saves it
                Json.Set(s, "session_settings.video.preferred_fps", fps);
                Session.Save(s);
                return Later(string.Format(L.Streamer_SavedHz, fps), string.Format(L.Streamer_HzVrGuard, fps), string.Format(LE.Streamer_HzVrGuard, fps));
            }
            if (key == VrGuardRules.StreamEyeKey && value is string wh && wh.Split('x') is string[] p && p.Length == 2 && int.TryParse(p[0], out int w) && int.TryParse(p[1], out int h))
            {
                var s = Session.Load();   // as the Settings panel saves a typed size
                settings.Root = AppSettings.Update(st => PipelineModel.SaveTypedEye(s, st, w, h)).Root;   // the keys of a typed size into the file as it is now (not a Change: the size is typed into `s` once)
                Session.Save(s);
                PipelineModel.PictureEdgesFoveation.ApplyToFiles(settings, false);
                return Later(string.Format(L.Streamer_SavedEye, w, h), string.Format(L.Streamer_EyeVrGuard, w, h), string.Format(LE.Streamer_EyeVrGuard, w, h));
            }
            settings.Change(st => Json.Set(st.Root, key, value));
            return Later(L.Streamer_SavedNextStart, key + L.Streamer_VrGuardSuffix, key + LE.Streamer_VrGuardSuffix);
        }

        void GuardNotify(string text)
        {
            try
            {
                if (guardIcon == null)
                {
                    guardIcon = new NotifyIcon { Icon = Ui.AppIcon() ?? SystemIcons.Warning, Text = L.Streamer_NotifyTitle };
                    guardIcon.BalloonTipClicked += (s, e) => { var w = FindForm(); if (w != null) { if (w.WindowState == FormWindowState.Minimized) w.WindowState = FormWindowState.Normal; w.Activate(); (w as MainForm)?.Select(MainForm.Tab.Streamer); } GuardOpen(); };
                    guardIcon.BalloonTipClosed += (s, e) => { if (guardIcon != null) guardIcon.Visible = false; };
                }
                guardIcon.Visible = true;
                guardIcon.ShowBalloonTip(15000, L.Streamer_NotifyTitle, text.Length > 240 ? text.Substring(0, 237) + "..." : text, ToolTipIcon.Warning);
                Log.Write("INFO", "VR guard: notification shown");
            }
            catch (Exception e) { Log.Write("WARN", "VR guard notification: " + e.Message); }
        }

        public void DemoDebugOn() { debug.Checked = true; settings.Change(st => st.Debug = false); exportStatus.Text = "Saved to C:\\Users\\someone\\Documents\\AirFrameXR-logs-20261020-1200.zip"; exportStatus.ForeColor = Color.SeaGreen; exportStatus.Visible = exportLink.Visible = true; }

        /// the VR guard panel with a verdict (uitest streamer-guard): a warning with its action, a second finding behind "+1 more" and in the report
        public void DemoGuard()
        {
            var found = new List<VrGuardRules.Finding> {
                new VrGuardRules.Finding { Id = "latency", Text = "Latency: the headset's decode was above its limit (total 62 ms, p95 71).",
                                           Streamer = "Lower the bitrate from 300 to 240 Mbps.", SettingKey = VrGuardRules.BitrateKey, SettingValue = 240 },
                new VrGuardRules.Finding { Id = "headset", Text = "The headset repeated 6.1 % of its display periods although the stream was full (89.7 fps): frames arrived too late or unevenly.",
                                           OutsideTitle = "Your Wi-Fi", Outside = "The headset close to the router on a 5 or 6 GHz channel." } };
            GuardKeep(found, "Cyberpunk2077.exe", 25 * 60);
            GuardFooter(found, "Cyberpunk2077.exe", 25 * 60);
        }

        public void ApplyDemoState(bool worstCase = true)
        {
            HostEvent("client_connected", new Dictionary<string, object> { { "name", "Apple Vision Pro" }, { "ip", "192.168.1.50" } });
            HostEvent("height_calibrated", new Dictionary<string, object> { { "headset_y", 1.62 } });
            if (worstCase) SetLink(Link.Green, "Connected (192.168.100.123)", "Apple Vision Pro of a person with a long name"); else SetLink(Link.Green, "Connected (192.168.1.50)", "Apple Vision Pro");
            runtime.Text = "GPU: NVIDIA GeForce RTX 5090 (driver 617.42)   \u00B7   OpenXR runtime: AirFrameXR"; runtime.ForeColor = Color.DimGray;
            if (!worstCase)
            {
                NeedFind(false);
                game.Text = "Cyberpunk2077.exe";
                tGame.Set("44.8 fps", "Slowest tenth 38.2"); tStreamed.Set("89.7 fps", "25.0 min at x2"); tShown.Set("89.1 fps", "Repeated periods 1.0 %");
                tBitrate.Set("120 Mbps", L.Streamer_Average); tLatency.Set("57 ms", "Encode 6 / Network 9 / Decode 14 ms"); tLoss.Set("0", L.Streamer_PacketsLost); SubLine();
                statsBox.Text = L.Streamer_LiveUpdated;
                stats.Text = ""; frameGen.SetCheckedInstant(true);
                GuardFooter(null, "HalfLifeAlyx.exe", 42 * 60);   // the previous game's verdict: clean
                return;
            }
            NeedFind(true);
            fwWarn.Text = L.Streamer_FirewallBlocks; fwWarn.Visible = fwFix.Visible = true;
            game.Text = "Cyberpunk2077.exe (Cyberpunk 2077) after 123 min";
            tGame.Set("144.4 fps", "Slowest tenth 120.0"); tStreamed.Set("144.4 fps", "123.4 min at x2"); tShown.Set("144.4 fps", "Repeated periods 12.3 %", Color.Firebrick);
            tBitrate.Set("1000 Mbps", L.Streamer_Average); tLatency.Set("123 ms", "Encode 12 / Network 12 / Decode 12 ms"); tLoss.Set("1234", L.Streamer_PacketsLost, Color.Firebrick); SubLine();
            statsBox.Text = "Last session: Cyberpunk2077.exe, 123.4 min, Apple Vision Pro of a person with a long name";
            stats.Text = "Host repeats 12.3 %, skipped 12.3 %.  Next time: x2.";
            fgRateText.Text = FgRateText[0];
            footer.Text = "config\\session.json is missing: this folder is incomplete. Unzip the release again (keep your config\\ folder).";
            footer.ForeColor = Color.Firebrick;
        }
    }

    /// The session (ALVR settings, paired headset). Created from session.default.json on first use.
    /// A button that stays pressed: Checked / CheckedChanged like a check box, the look of one Segmented segment.
    public class ToggleButton : Button
    {
        bool on;
        public event EventHandler CheckedChanged;
        public ToggleButton() { AutoSize = true; FlatStyle = FlatStyle.Flat; Padding = new Padding(6, 2, 6, 2); UseVisualStyleBackColor = false; BackColor = Color.White; }
        public bool Checked
        {
            get { return on; }
            set { if (on == value) return; on = value; BackColor = on ? Color.FromArgb(0xCF, 0xDD, 0xF7) : Color.White; CheckedChanged?.Invoke(this, EventArgs.Empty); }
        }
        protected override void OnClick(EventArgs e) { base.OnClick(e); Checked = !Checked; }
    }

    /// A segmented choice: a row of toggle buttons, one selected (Value = its index). Enabled greys the whole row.
    public class Segmented : FlowLayoutPanel
    {
        readonly List<RadioButton> items = new List<RadioButton>();
        public event EventHandler ValueChanged;
        public Segmented(params string[] texts)
        {
            AutoSize = true; WrapContents = false; Margin = new Padding(0);
            for (int i = 0; i < texts.Length; i++)
            {
                var r = new RadioButton { Text = texts[i], Appearance = Appearance.Button, FlatStyle = FlatStyle.Flat, AutoSize = true, Margin = new Padding(0, 0, 2, 0), Padding = new Padding(6, 2, 6, 2), TextAlign = ContentAlignment.MiddleCenter, AccessibleName = texts[i], Tag = i };
                r.FlatAppearance.CheckedBackColor = Color.FromArgb(0xCF, 0xDD, 0xF7);
                r.CheckedChanged += (s, e) => { if (((RadioButton)s).Checked) ValueChanged?.Invoke(this, EventArgs.Empty); };
                items.Add(r); Controls.Add(r);
            }
        }
        /// Every segment exactly this big (a 96-dpi design size, scaled with the window): the segments, and a button beside them, then have one size.
        public Size MinButton { set { foreach (var r in items) { r.AutoSize = false; r.Size = value; } } }
        public int Value
        {
            get { for (int i = 0; i < items.Count; i++) if (items[i].Checked) return i; return -1; }
            set { if (value >= 0 && value < items.Count) items[value].Checked = true; }
        }
    }
}
