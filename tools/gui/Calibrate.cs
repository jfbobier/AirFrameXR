// The calibration (a dialog of AirFrameXR.exe since 2.0, calibrate.exe until then; AirFrameXR.exe --calibrate starts it alone): measures what the headset really shows and saves it as the field of view the games are told (docs/FOV_CALIBRATION.md).
// Opens on the fit page (docs/PLAN_CALIBRATION_UI.md): the probe's `fit` scene (tools/probe/xr_tool.h, its interaction tools/probe/fit_model.h) is started as a child once the headset is
// connected; its JSON lines (the box per eye, the line the pointer is on) are shown live, the mouse is handed to it through a black screen that holds the Windows cursor (CalibrateCapture),
// and the second eye's Space / Enter saves a profile (method quickfit).
// The 1.3 ray sweep (30 minutes) is gone from the UI; its result page remains for "Import a calibration file".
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
    public class CalibrateForm : DpiForm
    {
        const string Wearer = "my";
        const int Directions = 24;   // the demo result only: synthetic rows in the shape FovFit reads (the 1.3 sweep's files), until step B has its own result
        static string Probe => Path.Combine(Paths.Dir, "bench", "xr_probe.exe");
        string RunDir => demoDir ?? Path.Combine(Paths.Config, "calibration");
        readonly string demoDir;   // the UI harness: synthetic sweeps in a temp folder instead of config\\calibration

        readonly AppSettings settings = new AppSettings();
        readonly string headset, headsetSlug;
        readonly FlowLayoutPanel page = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true, Padding = new Padding(16, 12, 16, 12), BackColor = Color.White };
        FovFitResult result;

        public CalibrateForm(string demoFolder = null)
        {
            demoDir = demoFolder;
            System.Threading.Thread.CurrentThread.CurrentCulture = CultureInfo.InvariantCulture;   // numbers as in the docs and the other tools
            Text = L.Calib_Title;
            Icon = Ui.AppIcon();
            AutoScaleDimensions = new SizeF(96F, 96F);
            AutoScaleMode = AutoScaleMode.Dpi;
            Font = Ui.Body;
            StartPosition = FormStartPosition.CenterScreen;
            BackColor = Color.White;
            Width = 760; Height = 680;   // design values at 96 dpi
            MinimumSize = new Size(600, 480);
            Ui.FitToWorkArea(this);
            Controls.Add(page);
            headset = demoFolder != null ? "Apple Headset" : settings.HeadsetName;
            headsetSlug = FovFit.Slug(headset).Replace('_', '-');
            FormClosing += (s, e) => { closing = true; EndTool(); };
            ShowIntro();
            Ui.ScreenshotWhenShown(this, 1500);
        }

        /// The UI harness: a made-up window (an ellipse a little wider outward than toward the nose, both passes) and the result page for it.
        public void ApplyDemoResult()
        {
            Directory.CreateDirectory(RunDir);
            var rnd = new Random(7);
            var sb = new System.Text.StringBuilder("eye,fit,gaze,theta_deg,ecc_deg,tan_r,x_out,y,timeout,latency_ms,deg_s,display_time_ns\n");
            foreach (var gz in new[] { "following", "fixed" })
                for (int eye = 0; eye < 2; eye++)
                    for (int i = 0; i < Directions; i++)
                    {
                        double th = i * 15, a = th * Math.PI / 180;
                        double reach = Math.Sqrt(1 / (Math.Pow(Math.Cos(a) / (Math.Cos(a) >= 0 ? 0.95 : 0.72), 2) + Math.Pow(Math.Sin(a) / (Math.Sin(a) >= 0 ? 0.74 : 0.66), 2)));
                        double tan = reach * (gz == "following" ? 0.93 : 1.0) * (1 + 0.03 * (rnd.NextDouble() - 0.5));
                        double ecc = Math.Atan(tan) * 180 / Math.PI;
                        sb.AppendLine(string.Format(CultureInfo.InvariantCulture, "{0},demoheadset_1,{1},{2:0.0},{3:0.000},{4:0.00000},{5:0.00000},{6:0.00000},0,50,2.00,0", eye, gz, th, ecc, tan, tan * Math.Cos(a), tan * Math.Sin(a)));
                    }
            File.WriteAllText(Path.Combine(RunDir, $"fov_sweep_{Wearer}_{headsetSlug}_run1.csv"), sb.ToString());
            ShowResult(99);
        }

        // the UI harness: the page while the scene runs (the left eye, the outer edge held) and the page after a fit, from a made-up scene line
        const string DemoLine = "{\"tool\":\"fit\",\"event\":\"box\",\"frame\":900,\"eye\":0,\"box\":[[0.7600,0.5400,0.7300,0.6200],[0.6460,0.4590,0.6205,0.5270]],\"panel\":[[1.0500,0.8000,0.7600,0.8700],[1.0500,0.8000,0.7600,0.8700]],\"pct\":56.0,\"corners\":[[0.620,0.560,0.530,0.660],[0.620,0.560,0.530,0.660]],\"lit\":0,\"held\":0,\"line\":\"outer edge\",\"line_pct\":72.4}";
        public void ApplyDemoRunning() { ShowRunning(); Status(L.Calib_Step3Running); HandleLine(DemoLine.Replace("\"event\":\"box\"", "\"event\":\"start\"")); HandleLine(DemoLine); }
        public void ApplyDemoSaved()
        {
            HandleLine(DemoLine);
            var u = UserFovStore.FromTool("quickfit", liveBox, livePanel, headset, "25W", liveCorners);
            u.Name = "Fit 2026-12-09 21:14";
            ShowSaved(u);
        }

        // ---------------------------------------------------------------------------------------------------------- pages

        void Reset(string title) { page.Controls.Clear(); page.Controls.Add(Ui.Line(title, Ui.Big)); }
        // the text's width: the page's, or the window's before the page is laid out (the first page is built in the constructor)
        Label Text_(string text, bool dim = false) { var w = page.ClientSize.Width > 320 ? page.ClientSize.Width : ClientSize.Width - page.Padding.Horizontal; var l = Ui.Line(text); l.MaximumSize = new Size(Math.Max(300, w - 40), 0); if (dim) l.ForeColor = Color.DimGray; page.Controls.Add(l); return l; }
        Button Btn(string text, Action act) { var b = new Button { Text = text, AutoSize = true, Margin = new Padding(3, 10, 8, 3), AccessibleName = text }; b.Click += (s, e) => act(); return b; }
        FlowLayoutPanel Buttons(params Button[] bs) { var f = new FlowLayoutPanel { AutoSize = true, WrapContents = false }; f.Controls.AddRange(bs); page.Controls.Add(f); return f; }

        // the three gestures and the keys, as the intro and the running page say them (the headset shows no text)
        static string Gesture1 => L.Calib_Gesture1;
        static string Gesture2 => L.Calib_Gesture2;
        static string Gesture3 => L.Calib_Gesture3;
        static string Gesture4 => L.Calib_Gesture4;

        /// The page this window opens on: what the test is, the gestures, the light seal, Start.
        void ShowIntro()
        {
            Reset(L.Calib_FitPictureToEyes);
            Text_(L.Calib_IntroAbout);
            var how = Text_(L.Calib_InHeadsetWithMouse); how.Font = new Font(Ui.Body, FontStyle.Bold); how.Margin = new Padding(3, 10, 3, 3);
            Text_("1.  " + Gesture1);
            Text_("2.  " + Gesture2);
            Text_("3.  " + Gesture3);
            Text_("4.  " + Gesture4);
            Text_(L.Calib_IntroScreenBlack, true);
            var sealLabel = Text_(L.Calib_LightSealLabel); sealLabel.Margin = new Padding(3, 10, 3, 3);
            sealBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDown, Width = Ui.Px(this, 160), AccessibleName = L.Calib_LightSealName, Margin = new Padding(3, 0, 3, 6) };
            sealBox.Items.AddRange(new object[] { L.Calib_IDontKnow, "21W", "25W", "29W", "31W", L.Calib_Other });
            sealBox.Text = SealShown(seal.Length > 0 ? seal : LastSeal()) ?? L.Calib_IDontKnow;
            page.Controls.Add(sealBox);
            var problems = new List<string>();
            if (headset.Length == 0) problems.Add(L.Calib_NoHeadsetKnown);
            if (demoDir == null && !StreamerProc.Running && File.Exists(Paths.Runtime)) { StartStreamer(); return; }
            if (demoDir == null && !File.Exists(Probe)) problems.Add(L.Calib_ProbeMissing);
            foreach (var p in problems) { var l = Text_(p); l.ForeColor = Color.Firebrick; }
            Text_(string.Format(L.Calib_HeadsetIs, (headset.Length > 0 ? headset : L.Calib_NoneSeenYet)), true);
            var start = Btn(L.Calib_Start, Retry);
            Buttons(start, Btn(L.Calib_Close, Close));
            ActiveControl = start;   // not the light seal's box: Enter starts
            note = Text_("", true);
        }
        Label note;
        ComboBox sealBox;
        string seal = "";

        /// the light seal of this headset's last fit, to propose it again
        /// a saved light seal as the box shows it ("Other" is saved in English, shown in the window's language)
        static string SealShown(string s) => s == "Other" ? L.Calib_Other : s;

        string LastSeal()
        {
            try { return UserFovStore.Load().FirstOrDefault(u => u.Method == "quickfit" && u.Headset == headset && u.LightSeal.Length > 0)?.LightSeal; }
            catch { return null; }
        }

        void Retry()
        {
            if (sealBox != null) { var t = sealBox.Text.Trim(); seal = t == L.Calib_IDontKnow ? "" : t == L.Calib_Other ? "Other" : t; }   // the profile file keeps "Other" in English (2.0.2)
            StartTool();
        }

        // ---------------------------------------------------------------------------------------------------- the tool (the probe's fit scene)

        Process probe;
        bool toolApplied, hostPrepared; bool? priorOverride;
        // The streamer reads the restriction only when it starts (1.4-foundation E4): a restriction in force is set aside for the scene by a restart, and the
        // restriction back (or the new fit) needs another one at the end. closing: the window is closing, so the restart at the end is done before it goes.
        bool restartedForTool, closing; int restartGen;
        double[][] liveBox, livePanel, liveCorners; Label liveLabel, liveState, liveLine;
        int liveEye = -1;
        bool sceneStarted; bool? lastConnected; DateTime lastConnCheck = DateTime.MinValue;
        string eyeStatus = "", eyeDetail = "";
        CalibrateCapture capture;
        static string ProbeLog => Path.Combine(Paths.Config, "calibration", "probe_tool.log");

        /// While a tool runs the game must be told the whole panel (the fit measures P) and no headset view is sent: the settings the streamer forwards are set aside and put back at the end.
        void PrepareHost()
        {
            var st = new AppSettings();
            priorOverride = st.FovOverride;
            Json.Set(st.Root, "video.fov_override", false);
            st.Save(); hostPrepared = true;
            Log.Write("INFO", "calibrate: the restriction and the headset view are set aside while the tool runs");
        }

        void RestoreHost()
        {
            if (!hostPrepared) return;
            hostPrepared = false;
            try
            {
                var st = new AppSettings();
                if (!toolApplied && priorOverride == true) Json.Set(st.Root, "video.fov_override", true);
                st.Save();
            }
            catch (Exception e) { Log.Write("WARN", "calibrate: could not put the settings back: " + e.Message); }
            AfterTool();
        }

        /// After the scene: the restriction put back, or the new fit, reaches the game only through a streamer start.
        void AfterTool()
        {
            if (!(toolApplied || restartedForTool)) return;
            restartedForTool = false;
            if (!StreamerProc.Running) return;   // closed meanwhile: its next start reads the settings
            Log.Write("INFO", "calibrate: restarting the streamer to apply " + (toolApplied ? "the new fit" : "the restriction again"));
            RestartStreamer(closing, false, null);
        }

        // ---- the headset, as the streamer knows it. Inside AirFrameXR.exe the streamer page's own events (client_connected, views_config, client_disconnected);
        // when the calibration runs alone (--calibrate) the streamer is another process: its log and the views file.
        static bool HeadsetConnected() => StreamerProc.InProcess != null ? StreamerProc.InProcess.HeadsetConnected : HeadsetConnectedInLog();
        static bool ViewsDeclaredSince(DateTime since)
        {
            if (StreamerProc.InProcess != null) return StreamerProc.InProcess.ViewsDeclaredAt > since;
            var views = Path.Combine(Paths.Config, "airframexr_views.json");
            return File.Exists(views) && File.GetLastWriteTime(views) > since;
        }

        /// Closes the streamer (the launcher's graceful close) and starts it again, minimized. then: called once it is up and, with waitViews, once the headset
        /// sent its views on the new connection (the host rewrites config\airframexr_views.json and reports views_config for every real declaration; the stand-in it
        /// publishes at its start is the last connection's box, which is what the scene must not be told).
        void RestartStreamer(bool sync, bool waitViews, Action then)
        {
            var gen = ++restartGen;
            if (sync) { StreamerProc.Close(); StartStreamerProcess(); return; }
            var since = DateTime.Now;
            System.Threading.ThreadPool.QueueUserWorkItem(_ =>
            {
                StreamerProc.Close();
                try { BeginInvoke((Action)(() => { if (gen == restartGen) AfterStreamerClosed(since, waitViews, then); })); } catch { }
            });
        }

        void AfterStreamerClosed(DateTime since, bool waitViews, Action then)
        {
            if (!StartStreamerProcess())
            {
                if (then != null) { EndTool(); Reset(L.Calib_StreamerDidNotStart); Text_(L.Calib_SeeLogStartFromStreamer); Buttons(Btn(L.Calib_Retry, Retry), Btn(L.Calib_Close, Close)); }
                return;
            }
            if (then == null) return;
            int waited = 0;
            var t = new Timer { Interval = 1000 };
            t.Tick += (s, e) =>
            {
                if (!hostPrepared) { t.Stop(); t.Dispose(); return; }   // stopped meanwhile
                waited++;
                bool viewsNow = !waitViews || ViewsDeclaredSince(since);
                if (StreamerProc.Running && waited >= 4 && viewsNow) { t.Stop(); t.Dispose(); Status(L.Calib_Step3StartingScene); Log.Write("INFO", $"calibrate: the streamer is back and the headset declared its view ({waited} s)"); then(); }
                else if (waited <= 120) Status(string.Format(L.Calib_Step2WaitingRestarted, waited));
                else { t.Stop(); t.Dispose(); EndTool(); Reset(L.Calib_HeadsetDidNotConnect); Text_(L.Calib_HeadsetDidNotConnectBody); Buttons(Btn(L.Calib_Start, Retry), Btn(L.Calib_Close, Close)); }
            };
            t.Start();
        }

        static bool StartStreamerProcess()
        {
            return StreamerProc.Start();   // the window's host again (2.0), or AirFrameXR.exe when the calibration runs alone
        }

        void EndTool()
        {
            try { if (probe != null && !probe.HasExited) probe.Kill(); } catch { }
            probe = null; starting = false; sceneStarted = false;
            CloseCapture();
            guard.Stop();
            RestoreHost();
        }

        // While the tool runs nothing may move the Windows mouse or take the keys: the desktop mirror (a controller / hand beam is its mouse) is stopped and kept
        // stopped, the black capture screen holds the cursor and swallows the keys the scene uses (a focused button would take Space / Enter as a click: Stop),
        // and it takes the focus back if something else took it (the streamer's window, a notification). The scene reads the keys itself.
        readonly Timer guard = new Timer { Interval = 1000 };
        bool toolKeys => probe != null && !probe.HasExited;
        static void StopMirror() { foreach (var p in Process.GetProcessesByName("mirrordesktop")) { try { p.Kill(); } catch { } p.Dispose(); } }
        void TakeFocus()
        {
            Form f = capture != null && !capture.IsDisposed ? (Form)capture : this;
            try { if (f == this) WindowState = FormWindowState.Normal; f.TopMost = true; if (f == this) f.TopMost = false; f.Activate(); } catch { }
        }
        void StartGuard()
        {
            guardTicks = 0; StopMirror(); TakeFocus();
            guard.Tick -= GuardTick; guard.Tick += GuardTick; guard.Start();
        }
        int guardTicks;
        void GuardTick(object s, EventArgs e)
        {
            StopMirror();
            if (capture != null && Form.ActiveForm != capture) TakeFocus();
            else if (capture == null && guardTicks < 6 && toolKeys) TakeFocus();
            guardTicks++;
            WatchHeadset();
        }

        /// During the test: the headset dropping out leaves the wearer in front of nothing; say so (the scene keeps the lines) and go back when it returns.
        void WatchHeadset()
        {
            if (!sceneStarted || !toolKeys) return;
            if (StreamerProc.InProcess == null && (DateTime.Now - lastConnCheck).TotalSeconds < 3) return;   // the log read: every 3 s
            lastConnCheck = DateTime.Now;
            bool c = HeadsetConnected();
            if (c == lastConnected) return;
            lastConnected = c;
            if (!c) { Log.Write("INFO", "calibrate: the headset disconnected during the test"); Status(L.Calib_HeadsetNotConnectedWaiting, L.Calib_HeadsetComeBackHint); }
            else { Log.Write("INFO", "calibrate: the headset is back"); Status(eyeStatus, eyeDetail); }
        }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            if (toolKeys)
                switch (keyData & Keys.KeyCode)
                {
                    case Keys.Space: case Keys.Enter: case Keys.Tab: case Keys.Escape: case Keys.Left: case Keys.Right: case Keys.Up: case Keys.Down: return true;
                }
            return base.ProcessCmdKey(ref msg, keyData);
        }

        /// the page while the test runs: the step, the eye, the line the ring is on, the gestures as a reminder
        void ShowRunning()
        {
            Reset(L.Calib_FitPictureToEyes);
            Text_(L.Calib_RunningIntro);
            liveState = Text_(L.Calib_Step1Preparing);
            liveState.Font = Ui.Big;
            liveLine = Text_("", false);
            liveLabel = Text_("", true);
            Text_(Gesture1 + " " + Gesture2 + " " + Gesture3 + " " + Gesture4 + L.Calib_EscStop, true);
            Buttons(Btn(L.Calib_Stop, () => { EndTool(); ShowIntro(); }));
        }

        void StartTool()
        {
            if (demoDir != null) { if (note != null) note.Text = L.Calib_DemoNothingStarted; return; }
            if (probe != null && !probe.HasExited || starting) return;   // starting: the 6 s before the scene launches, when probe is still null (a second click started a second scene and saved two profiles, 2026-11-08)
            foreach (var stray in Process.GetProcessesByName("xr_probe")) { try { stray.Kill(); Log.Write("WARN", "calibrate: a stray xr_probe.exe was stopped"); } catch { } stray.Dispose(); }   // a scene left over from an earlier run would attach to the new host
            if (!File.Exists(Probe)) { if (note != null) { note.Text = L.Calib_ProbeMissing; note.ForeColor = Color.Firebrick; } return; }
            starting = true; finished = false; sceneStarted = false; lastConnected = null; liveEye = -1;
            PrepareHost();
            StartGuard();
            ShowRunning();
            // the streamer reads the restriction only when it starts: with one in force (or no streamer) it is (re)started without it, and the scene starts once the
            // headset declared its view on the new connection (no box is sent without a restriction: the app declares its whole view), so the scene is told the whole panel
            if (priorOverride == true || !StreamerProc.Running)
            {
                restartedForTool = priorOverride == true;
                Status(restartedForTool ? L.Calib_Step1RestartingNoFov : L.Calib_Step1StartingStreamer);
                RestartStreamer(false, true, () => { starting = false; if (hostPrepared) LaunchProbe(); });
            }
            else
            {
                // the streamer is already up: the scene is launched once the headset is connected (before, it renders into nothing and the wearer sees only the idle picture)
                int waited = 0;
                var t = new Timer { Interval = 1000 };
                t.Tick += (s, e) =>
                {
                    if (!hostPrepared) { t.Stop(); t.Dispose(); starting = false; return; }   // stopped meanwhile
                    waited++;
                    if (HeadsetConnected()) { t.Stop(); t.Dispose(); starting = false; Status(L.Calib_Step3StartingScene); LaunchProbe(); }
                    else if (waited > 120) { t.Stop(); t.Dispose(); starting = false; EndTool(); Reset(L.Calib_HeadsetNotConnectedTitle); Text_(L.Calib_HeadsetNotConnectedBody); Buttons(Btn(L.Calib_Start, Retry), Btn(L.Calib_Close, Close)); }
                    else Status(string.Format(L.Calib_Step2WaitingSeconds, waited));
                };
                Status(L.Calib_Step2Waiting);
                t.Start();
            }
        }

        void Status(string text, string detail = null)
        {
            if (liveState != null) liveState.Text = text;
            capture?.SetStatus(text, detail ?? "");
        }

        /// Whether the streamer's host last logged the headset as connected (the launcher's log: the last of connected / disconnected / host start / host stop wins).
        /// Only when the calibration runs alone: inside AirFrameXR.exe the streamer page's events say it (HeadsetConnected).
        static bool HeadsetConnectedInLog()
        {
            try
            {
                using (var fs = new FileStream(Path.Combine(Paths.Logs, "AirFrameXR.log"), FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                {
                    var n = (int)Math.Min(fs.Length, 1 << 20); fs.Seek(-n, SeekOrigin.End);   // 1 MB: a debug run writes a lot after the line
                    var buf = new byte[n]; int got = 0; while (got < n) { var r = fs.Read(buf, got, n - got); if (r <= 0) break; got += r; }
                    var text = System.Text.Encoding.UTF8.GetString(buf, 0, got);
                    int up = text.LastIndexOf("headset connected:", StringComparison.Ordinal);
                    int down = Math.Max(Math.Max(text.LastIndexOf("headset disconnected", StringComparison.Ordinal), text.LastIndexOf("host stop", StringComparison.Ordinal)), text.LastIndexOf("host start", StringComparison.Ordinal));
                    return up >= 0 && up > down;
                }
            }
            catch { return false; }
        }

        bool starting;

        void LaunchProbe()
        {
            if (probe != null && !probe.HasExited) return;
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(ProbeLog));
                var psi = new ProcessStartInfo(Probe, "\"" + ProbeLog + "\" 100000000 86400") { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardInput = true, CreateNoWindow = true, WorkingDirectory = Path.GetDirectoryName(Probe) };
                psi.EnvironmentVariables["XR_PROBE_TOOL"] = "fit";
                psi.EnvironmentVariables["XR_PROBE_STDIN_MOUSE"] = "1";   // the mouse comes from the capture screen, over stdin
                // a Vision Pro's lines start at 75 % of the shipped "AVP optimized trade-off" window with its mask, whatever profile is in use: a line that starts on the wearer's own
                // earlier fit sits right at the lens edge and cannot be seen (a tester sat in front of an empty picture). The same place is where a right click puts a line back.
                // Any other headset starts at 85 % of what it declares.
                var all = UserFovStore.Load();
                var author = all.FirstOrDefault(u => u.Id == "std-apple-vision-pro-tradeoff") ?? all.FirstOrDefault(u => u.Source == "author");
                psi.EnvironmentVariables["XR_PROBE_PARENT_PID"] = Process.GetCurrentProcess().Id.ToString(CultureInfo.InvariantCulture);   // the scene ends with this window, whatever happens to it
                if (author != null && (headset.IndexOf("Apple", StringComparison.OrdinalIgnoreCase) >= 0 || headset.IndexOf("Vision", StringComparison.OrdinalIgnoreCase) >= 0))
                {
                    const double Start = 0.75;   // of each edge's distance from the view axis; the mask's corner lines are fractions of the box's corners, so they shrink with it
                    psi.EnvironmentVariables["XR_PROBE_START_BOX"] = string.Join(",", author.Tan.Select(v => (v * Start).ToString("0.####", CultureInfo.InvariantCulture)));
                    if (author.HasMask) psi.EnvironmentVariables["XR_PROBE_START_CORNERS"] = string.Join(",", author.MaskLeft.Concat(author.MaskRight).Select(v => v.ToString("0.###", CultureInfo.InvariantCulture)));
                    Log.Write("INFO", $"calibrate: the lines start on '{author.Name}'" + " at 75 %" + (author.HasMask ? " with its mask" : ""));
                }
                probe = Process.Start(psi);
                probe.StandardInput.AutoFlush = true;
                probe.OutputDataReceived += (s, e) => { if (e.Data != null) try { BeginInvoke((Action)(() => HandleLine(e.Data))); } catch { } };
                probe.EnableRaisingEvents = true;
                probe.Exited += (s, e) => { try { BeginInvoke((Action)ProbeEnded); } catch { } };
                probe.BeginOutputReadLine();
                Log.Write("INFO", "calibrate: started the fit scene");
                ShowCapture();
                Status(L.Calib_Step3SceneStarting);
            }
            catch (Exception e) { EndTool(); Reset(L.Calib_SceneDidNotStart); Text_(e.Message); Buttons(Btn(L.Calib_Retry, Retry), Btn(L.Calib_Close, Close)); }
        }

        /// the black screen that holds the mouse while the scene runs (on the screen this window is on)
        void ShowCapture()
        {
            if (capture != null) return;
            capture = new CalibrateCapture(Screen.FromControl(this).Bounds, SendToScene, () =>
            {
                Log.Write("INFO", "calibrate: stopped with Esc on the capture screen");
                finished = true; EndTool(); ShowIntro();
                if (note != null) note.Text = L.Calib_LeftWithoutSaving;
            });
            capture.SetStatus(liveState?.Text ?? "", "");
            capture.Show(this);
            TakeFocus();
        }

        void CloseCapture()
        {
            var c = capture; capture = null;
            if (c != null) { try { c.CloseNow(); c.Dispose(); } catch { } }
        }

        void SendToScene(string line)
        {
            try { if (probe != null && !probe.HasExited) probe.StandardInput.WriteLine(line); } catch { }
        }

        bool finished;
        void ProbeEnded()
        {
            CloseCapture(); sceneStarted = false;
            if (finished) { probe = null; RestoreHost(); return; }   // saved (or left): the restriction back or the new fit, by a streamer restart
            if (liveLabel == null) return;
            probe = null; RestoreHost();
            ShowIntro();
            if (note != null) { note.Text = L.Calib_SceneEndedWithoutSaving; note.ForeColor = Color.DarkGoldenrod; }
        }

        static double[][] Boxes(object o)
        {
            var l = o as System.Collections.IList; if (l == null || l.Count < 2) return null;
            return new[] { 0, 1 }.Select(e => ((System.Collections.IList)l[e]).Cast<object>().Select(v => Convert.ToDouble(v, CultureInfo.InvariantCulture)).ToArray()).ToArray();
        }

        static string P(double v) => v.ToString("0", CultureInfo.InvariantCulture) + " %";

        void HandleLine(string line)
        {
            if (line.Length == 0 || line[0] != '{') return;
            Dictionary<string, object> d;
            try { d = Json.Parse(line); } catch { return; }
            var ev = Json.Str(d, "event", "");
            var box = Boxes(Json.Get(d, "box")); var panel = Boxes(Json.Get(d, "panel"));
            if (box != null) { liveBox = box; livePanel = panel; }
            var corners = Boxes(Json.Get(d, "corners")); if (corners != null) liveCorners = corners;
            int eye = (int)Json.Num(d, "eye", 0);
            if (ev == "esc") { finished = true; EndTool(); ShowIntro(); if (note != null) note.Text = L.Calib_LeftWithoutSaving; return; }
            if (ev == "enter" && liveBox != null) { finished = true; Finish(); return; }
            if (ev == "start") { sceneStarted = true; lastConnected = true; Log.Write("INFO", "calibrate: the scene runs"); }
            if (!sceneStarted) return;
            // the eye being fitted: the step in large type, here and on the capture screen
            if (eye != liveEye)
            {
                liveEye = eye;
                eyeStatus = eye == 0 ? L.Calib_LeftEyeCloseRight : L.Calib_RightEyeCloseLeft;
                eyeDetail = L.Calib_EyeDetail + (eye == 0 ? L.Calib_FullStop : L.Calib_EyeDetailSaves);
                if (lastConnected != false) Status(eyeStatus, eyeDetail);
            }
            // the line the ring is on, and every line of this eye, in percent
            var name = Json.Str(d, "line", ""); var held = (int)Json.Num(d, "held", -1); var pct = Json.Num(d, "line_pct", 0);
            var lineText = name.Length == 0 ? L.Calib_RingInMiddle : held >= 0 ? (name.EndsWith("corner") ? string.Format(L.Calib_HoldingCorner, name, P(pct)) : string.Format(L.Calib_HoldingEdge, name, P(pct))) : (name.EndsWith("corner") ? string.Format(L.Calib_PointingCorner, name, P(pct)) : string.Format(L.Calib_PointingEdge, name, P(pct)));
            if (liveLine != null) { liveLine.Text = lineText; liveLine.ForeColor = held >= 0 ? Color.ForestGreen : SystemColors.ControlText; }   // green while held, as in the headset
            if (lastConnected != false && capture != null) capture.SetStatus(eyeStatus, lineText + "\n\n" + eyeDetail);
            if (liveLabel != null && liveBox != null && livePanel != null)
            {
                var b = liveBox[eye]; var pn = livePanel[eye];
                string Edge(int k) => P(100 * b[k] / Math.Max(1e-6, pn[k]));
                var c = liveCorners != null ? liveCorners[eye] : null;
                liveLabel.Text = (eye == 0 ? L.Calib_LeftEyePrefix : L.Calib_RightEyePrefix) + string.Format(L.Calib_EdgesOfPanel, Edge(0), Edge(1), Edge(2), Edge(3))
                    + (c != null ? string.Format(L.Calib_CornerLinesOfCorners, string.Join(" / ", c.Take(4).Select(v => P(100 * v)))) : "");
            }
        }

        void Finish()
        {
            CloseCapture();
            try
            {
                var u = UserFovStore.Add(UserFovStore.FromTool("quickfit", liveBox, livePanel, headset, seal, liveCorners));
                var st = new AppSettings();
                UserFovStore.Apply(u, st, AppSettings.ReadClientFov(), headset);   // as what the game renders (G); as the headset view V too once the headset-view message exists (step C)
                st.Save(); toolApplied = true;
                Log.Write("INFO", $"calibrate: '{u.Name}' ({u.Method}) kept and applied");
                ShowSaved(u);
            }
            catch (Exception e) { Reset(L.Calib_CouldNotSave); Text_(e.Message); Buttons(Btn(L.Calib_Retry, Retry), Btn(L.Calib_Close, Close)); Log.Write("WARN", "calibrate: could not save the tool's result: " + e.Message); }
        }

        /// the page after a fit: the map, the edges in percent of what the headset can show, what the corner lines do
        void ShowSaved(UserFov u)
        {
            Reset(L.Calib_FitSaved);
            Text_(string.Format(L.Calib_KeptAs, u.Name));
            if (livePanel != null)
            {
                double Share(int k) => 100 * u.Tan[k] / Math.Max(1e-6, Math.Max(livePanel[0][k], livePanel[1][k]));
                Text_(string.Format(L.Calib_ShareOfPanel, P(Share(0)), P(Share(1)), P(Share(2)), P(Share(3))));
            }
            var map = new FovMap { Rectangle = u.TanLeft ?? u.Tan, Mask = u.MaskLeft, Declared = AppSettings.ReadClientFov(), Margin = new Padding(3, 6, 3, 2) }; page.Controls.Add(map);
            if (u.HasMask) Text_(string.Format(L.Calib_CornerLinesLeaveOut, 100 * FovMask.HiddenShare(u.TanLeft ?? u.Tan, u.MaskLeft), 100 * FovMask.HiddenShare(u.TanRight ?? u.Tan, u.MaskRight)), true);
            Text_(L.Calib_RestartsBySelf, true);
            Text_(string.Format(L.Calib_Tangents, u.Tan[0], u.Tan[1], u.Tan[2], u.Tan[3]) + (u.LightSeal.Length > 0 ? string.Format(L.Calib_LightSealIs, u.LightSeal) : L.Calib_FullStop), true);
            Buttons(Btn(L.Calib_Close, Close), Btn(L.Calib_CalibrateAgain, ShowIntro));
        }

        /// The fit needs the streamer (it is the OpenXR runtime's other half): start it, minimized so this window stays in front, and continue when it is up.
        void StartStreamer()
        {
            Reset(L.Calib_StartingStreamer);
            Text_(L.Calib_OpenHeadsetApp);
            if (StreamerProc.Start()) Log.Write("INFO", "calibrate: started the streamer");
            else { Reset(L.Calib_StreamerDidNotStart); Text_(L.Calib_SeeLogFile); Buttons(Btn(L.Calib_TryAgain, ShowIntro), Btn(L.Calib_Close, Close)); return; }
            int waited = 0;
            var t = new Timer { Interval = 1000 };
            t.Tick += (s, e) =>
            {
                if (StreamerProc.Running && ++waited >= 4) { t.Stop(); t.Dispose(); ShowIntro(); }   // up for a few seconds: its host has started
                else if (waited == 0 && ++startWait > 30) { t.Stop(); t.Dispose(); Reset(L.Calib_StreamerDidNotStart); Text_(L.Calib_NotWithin30s); Buttons(Btn(L.Calib_CheckAgain, ShowIntro), Btn(L.Calib_Close, Close)); }
            };
            startWait = 0; t.Start();
        }
        int startWait;

        List<string> EarlierRuns() => Directory.Exists(RunDir) ? Directory.GetFiles(RunDir, $"fov_sweep_{Wearer}_{headsetSlug}_run*.csv").OrderBy(f => f).ToList() : new List<string>();

        void ShowResult(double coverage)
        {
            var files = EarlierRuns();
            if (files.Count == 0) { ShowIntro(); return; }
            result = FovFit.Fit(files, coverage, headset, Wearer, out var problem);
            Reset(result == null ? L.Calib_NotUsable : L.Calib_YourFov);
            if (result == null)
            {
                Text_(problem);
                Buttons(Btn(L.Calib_Back, ShowIntro));
                return;
            }
            var t = result.Rectangle;
            { var map = FovMap.FromResult(result); map.Margin = new Padding(3, 6, 3, 2); page.Controls.Add(map); }
            Text_(L.Calib_BlueIsFov, true);
            Text_(string.Format(L.Calib_TangentsAndAngles, t.Outer, t.Inner, t.Upper, t.Lower, Math.Atan(t.Outer) * 180 / Math.PI, Math.Atan(t.Inner) * 180 / Math.PI, Math.Atan(t.Upper) * 180 / Math.PI, Math.Atan(t.Lower) * 180 / Math.PI));
            Text_(string.Format(L.Calib_CoversPercent, 100 * result.Coverage, result.Runs, 100 * result.SavedVsBox));
            foreach (var w in result.Warnings) { var l = Text_(L.Calib_Note + w); l.ForeColor = Color.DarkGoldenrod; }
            var cov = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 470, Margin = new Padding(3, 8, 3, 3), AccessibleName = L.Calib_CoverageName };
            cov.Items.AddRange(new object[] { L.Calib_Cov99, L.Calib_Cov100, L.Calib_Cov97 });
            cov.SelectedIndex = coverage >= 99.5 ? 1 : coverage >= 98.5 ? 0 : 2;
            cov.SelectedIndexChanged += (s, e) => ShowResult(new[] { 99.0, 100.0, 97.0 }[cov.SelectedIndex]);
            page.Controls.Add(cov);
            Text_(L.Calib_NeedsRestartHint, true);
            Buttons(Btn(L.Calib_UseThisFov, Apply), Btn(L.Calib_SaveCopy, SaveCopy), Btn(L.Calib_Retry, ShowIntro), Btn(L.Calib_Close, Close));
        }

        void Apply()
        {
            try
            {
                var tmp = Path.Combine(RunDir, result.FileName);
                File.WriteAllText(tmp, result.Json);
                var p = HmdProfiles.Parse(result.Json, result.FileName).First();
                HmdProfiles.Install(tmp, p);
                bool ok = HmdProfiles.ApplyFovDefault(p, headset);
                Log.Write("INFO", $"calibrate: '{p.Id}' installed, applied {ok}");
                KeepInStore();
                MessageBox.Show(this, ok ? L.Calib_SavedNeedsRestart : L.Calib_InstalledNotSaved, L.Calib_Caption, MessageBoxButtons.OK, ok ? MessageBoxIcon.Information : MessageBoxIcon.Warning);
            }
            catch (Exception e) { MessageBox.Show(this, L.Calib_CouldNotApply + e.Message, L.Calib_Caption, MessageBoxButtons.OK, MessageBoxIcon.Warning); }
        }

        /// Every calibration the user keeps goes into config\user_fov_profiles.json (once per result), so a bad one can be deleted later and none is lost to an upgrade.
        FovFitResult storedResult;
        void KeepInStore()
        {
            if (demoDir != null || storedResult == result) return;
            try { var u = UserFovStore.Add(UserFovStore.FromCalibration(result, headset)); storedResult = result; Log.Write("INFO", $"calibrate: kept as '{u.Name}' in user_fov_profiles.json"); }
            catch (Exception e) { Log.Write("WARN", "calibrate: could not keep the profile: " + e.Message); }
        }

        void SaveCopy()
        {
            KeepInStore();
            using (var dlg = new SaveFileDialog { Title = L.Calib_SaveProfileTitle, FileName = result.FileName, Filter = L.Calib_FilterProfile })
            {
                if (dlg.ShowDialog(this) != DialogResult.OK) return;
                try { File.WriteAllText(dlg.FileName, result.Json); } catch (Exception e) { MessageBox.Show(this, L.Calib_CannotSave + e.Message, L.Calib_Caption, MessageBoxButtons.OK, MessageBoxIcon.Warning); }
            }
        }
    }

    /// While the calibration's scene runs (docs/PLAN_CALIBRATION_UI.md 4.3): the screen the calibration window is on, black and topmost, with the status in
    /// large type for whoever looks at the PC. It hides the Windows cursor and holds it inside itself; every move is sent to the scene as a displacement
    /// (screen heights) and the cursor put back in the middle, the buttons too, so nothing behind it can be clicked and a touchpad works like a mouse
    /// (the user's pointer speed applies). Esc (or Alt+F4) stops the test. demo: the UI harness's rendering, which must not take the machine's mouse.
    public class CalibrateCapture : Form
    {
        readonly Action<string> send; readonly Action stop; readonly bool demo;
        string status = "", detail = "";
        bool hidden, allowClose;

        public CalibrateCapture(Rectangle screen, Action<string> send, Action stop, bool demo = false)
        {
            this.send = send; this.stop = stop; this.demo = demo;
            FormBorderStyle = FormBorderStyle.None; StartPosition = FormStartPosition.Manual; Bounds = screen;
            TopMost = !demo; ShowInTaskbar = false; BackColor = Color.Black; ForeColor = Color.Gainsboro; DoubleBuffered = true; KeyPreview = true;
            Text = L.Calib_CaptureTitle; AccessibleName = L.Calib_CaptureName;
            Icon = Ui.AppIcon();
        }

        public void SetStatus(string s, string d) { status = s ?? ""; detail = d ?? ""; Invalidate(); }

        Point Centre => new Point(Bounds.Left + Bounds.Width / 2, Bounds.Top + Bounds.Height / 2);
        protected override void OnActivated(EventArgs e) { base.OnActivated(e); Hold(); }
        protected override void OnDeactivate(EventArgs e) { base.OnDeactivate(e); Release(); }
        protected override void OnFormClosed(FormClosedEventArgs e) { Release(); base.OnFormClosed(e); }
        // only the calibration closes it (CloseNow): Alt+F4 or a close from outside stops the test instead, so the mouse is never freed while the scene runs
        protected override void OnFormClosing(FormClosingEventArgs e)
        {
            if (!allowClose && !demo) { e.Cancel = true; BeginInvoke(stop); return; }
            base.OnFormClosing(e);
        }
        public void CloseNow() { allowClose = true; Close(); }
        void Hold()
        {
            if (demo) return;
            Cursor.Clip = Bounds;
            if (!hidden) { Cursor.Hide(); hidden = true; }
            Cursor.Position = Centre;
        }
        void Release()
        {
            if (demo) return;
            Cursor.Clip = Rectangle.Empty;
            if (hidden) { Cursor.Show(); hidden = false; }
        }

        protected override void OnMouseMove(MouseEventArgs e)
        {
            base.OnMouseMove(e);
            if (demo) return;
            var p = Cursor.Position; var c = Centre;
            int dx = p.X - c.X, dy = p.Y - c.Y;
            if (dx == 0 && dy == 0) return;   // the move the recentring itself causes
            double h = Math.Max(1, Bounds.Height);
            send(string.Format(CultureInfo.InvariantCulture, "m {0:0.######} {1:0.######}", dx / h, dy / h));
            Cursor.Position = c;
        }
        protected override void OnMouseDown(MouseEventArgs e) { base.OnMouseDown(e); if (e.Button == MouseButtons.Left) send("l 1"); else if (e.Button == MouseButtons.Right) send("r"); }
        protected override void OnMouseUp(MouseEventArgs e) { base.OnMouseUp(e); if (e.Button == MouseButtons.Left) send("l 0"); }

        protected override bool ProcessCmdKey(ref Message msg, Keys keyData)
        {
            var k = keyData & Keys.KeyCode;
            if (k == Keys.Escape) { BeginInvoke(stop); return true; }   // the scene sees Esc too; this ends the test even if the scene does not answer
            if (k == Keys.Space || k == Keys.Enter || k == Keys.Tab || k == Keys.Left || k == Keys.Right || k == Keys.Up || k == Keys.Down) return true;   // the scene reads them
            return base.ProcessCmdKey(ref msg, keyData);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            var r = ClientRectangle; r.Inflate(-r.Width / 8, -r.Height / 6);
            using (var big = new Font(Ui.Body.FontFamily, 22f, FontStyle.Bold))
            using (var small = new Font(Ui.Body.FontFamily, 13f))
            {
                TextRenderer.DrawText(e.Graphics, status, big, new Rectangle(r.Left, r.Top, r.Width, r.Height / 2 - 10), Color.White, TextFormatFlags.HorizontalCenter | TextFormatFlags.Bottom | TextFormatFlags.WordBreak);
                TextRenderer.DrawText(e.Graphics, (detail.Length > 0 ? detail + "\n\n" : "") + L.Calib_CaptureFooter, small,
                    new Rectangle(r.Left, r.Top + r.Height / 2 + 10, r.Width, r.Height / 2), Color.Silver, TextFormatFlags.HorizontalCenter | TextFormatFlags.Top | TextFormatFlags.WordBreak);
            }
        }
    }
}
