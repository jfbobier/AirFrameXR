// configure.exe as an autoconfigure wizard (docs/CONFIGURE_WIZARD.md):
//   0 gate (NVIDIA GPU + NVENC API 12.2) - 1 headset - 2 handshake and what we learned - 3 tests with a checklist - 4 how the setup performs - 5 proposed configuration.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Net.NetworkInformation;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class WizardForm : DpiForm
    {
        readonly AppSettings settings = new AppSettings();
        Dictionary<string, object> session = Session.Load();
        readonly Dictionary<string, object> check;
        readonly bool demo;
        Discovery discovery;
        LinkLabel usbHint; bool seenOnNetwork;   // the Quest-over-USB link: shown only when discovery found nothing
        HostProcess handshakeHost;
        CancellationTokenSource testCts;
        readonly Panel content = new Panel { Dock = DockStyle.Fill, BackColor = Color.White, Padding = new Padding(14) };
        readonly Panel stepsPanel = new Panel { Dock = DockStyle.Left, Width = 230, BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9), Padding = new Padding(12) };
        readonly Button back = new Button { Text = L.Wizard_Back, AutoSize = true, MinimumSize = new Size(90, 30) };
        readonly Button next = new Button { Text = L.Wizard_Next, AutoSize = true, MinimumSize = new Size(110, 30), Font = Ui.Bold };
                readonly Label[] stepLabels = new Label[5];
        Control wizHeader;
        // four steps the user sees; the pages behind them: PC check + headset + handshake / choice of setup / tests / verdict + configuration
        static readonly string[] StepNames = { "1  " + L.Wizard_Headset, "2  " + L.Wizard_Setup, "3  " + L.Wizard_Test, "4  " + L.Wizard_Result, "5  " + L.Wizard_FieldOfView };
        static int Group(int page) => page <= 2 ? 0 : page == 3 ? 1 : page == 4 ? 2 : page <= 6 ? 3 : 4;
        int step;
        // state
        Handshake hs = new Handshake();
        TestContext ctx;
        List<TestStep> steps;
        Proposal proposal;
        HmdProfile profile;          // the profile that matches the handshake (null: generic proposal from the capabilities and the searches)
        HmdProfile importedProfile;  // a profile the user imported on the handshake page: it wins over the automatic match
        string variantId = "";       // the network variant chosen for it
        ComboBox variantBox;
        SettingsPanel settingsPanel;
        Tuple<bool, string> chromaChoice;   // the chroma-key answer (on, rrggbb), written once the profile or the proposal is, so that neither overwrites it
        bool autoconfig;
        // headset page
        ListView found = new ListView { View = View.Details, FullRowSelect = true, Height = 200, Width = 780, HideSelection = false, MultiSelect = false };
        readonly Dictionary<string, ListViewItem> rows = new Dictionary<string, ListViewItem>();
        readonly Label discStatus = Ui.Line("");
        string chosenHost = "", chosenIp = "", chosenName = "";
        // handshake page
        ComboBox rateBox; NumericUpDown scaleBox; CheckBox foveationBox; Label hsStatus; FlowLayoutPanel hsDetails, modePanel; Button hsRetry, hsSkip, hsGo;
        RadioButton modeProfile, modeManual; HmdProfile matchedProfile;
        // the settings as they are, nothing written: Check my setup (--diagnose) and the unattended --auto-mode existing (until 2.0.6 also a choice on the
        // setup page, "I have an existing ALVR configuration": removed with the ALVR import, owner 2026-12-18)
        bool keepSettings;
        ProgressBar hsBar; bool hsReal, hsDone;   // hsDone: the handshake of the paired headset is in hand (Back from the next page does not redo it)
        // tests page
        ListView testList; Label testStatus; Button testCancel;
        // unattended run for the harness (harness/wizard_e2e.py): --auto --headset-ip X --headset-host H --report file
        readonly string[] cmd = Environment.GetCommandLineArgs();
        bool auto => cmd.Contains("--auto");
        // --diagnose: the same handshake, tests and verdict on the settings as they are (no choice of setup, no configuration page); Close at the end
        bool diagnose => diagnoseMode ?? cmd.Contains("--diagnose");
        // 2.0: a dialog of AirFrameXR.exe (Settings, Run the setup wizard / Check my setup; the first start): its end hands back to the window, which starts the streamer
        readonly bool? diagnoseMode; readonly bool hosted;
        public static string DemoHeadsetForTest;   // the UI harness: show the pages with a Quest 3 instead of the Vision Pro demo data
        string Arg(string k) { if (k == "--demo-headset" && DemoHeadsetForTest != null) return DemoHeadsetForTest; for (int i = 1; i + 1 < cmd.Length; i++) if (cmd[i] == k) return cmd[i + 1]; return null; }

        public WizardForm(Dictionary<string, object> check, bool demo, bool? diagnose = null, bool hosted = false)
        {
            this.check = check;
            this.demo = demo;
            diagnoseMode = diagnose; this.hosted = hosted;
            Text = cmd.Contains("--diagnose") ? L.Wizard_TitleDiagnose : L.Wizard_TitleSetup;
            Icon = Ui.AppIcon();
            StartPosition = FormStartPosition.CenterScreen;
            AutoScaleDimensions = new SizeF(96F, 96F);   // the pixel sizes below are designed at 96 dpi; without this nothing scales and only the fonts grow
            AutoScaleMode = AutoScaleMode.Dpi;
            Font = Ui.Body;
            BackColor = Color.White;
            Width = 1080; Height = 900;   // design values at 96 dpi: scaled at load, then kept inside the work area
            MinimumSize = new Size(980, 760);
            Ui.FitToWorkArea(this);
            for (int i = 0; i < 5; i++)
            {
                stepLabels[i] = new Label { Text = StepNames[i], AutoSize = false, Height = 30, Dock = DockStyle.Top, Font = Ui.Body, ForeColor = Color.DimGray, TextAlign = ContentAlignment.MiddleLeft };
            }
            for (int i = 4; i >= 0; i--) stepsPanel.Controls.Add(stepLabels[i]);
            var bottom = new TableLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, ColumnCount = 4, Padding = new Padding(8), BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9) };
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            bottom.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            bottom.Controls.Add(new Label(), 1, 0);
            bottom.Controls.Add(back, 2, 0);
            bottom.Controls.Add(next, 3, 0);
            back.Click += (s, e) => GoBack();
            next.Click += (s, e) => GoNext();
            Controls.Add(content);
            Controls.Add(stepsPanel);
            Controls.Add(bottom);
            wizHeader = Ui.CompactHeader(cmd.Contains("--diagnose") ? L.Wizard_Diagnose : L.Wizard_Setup);   // the logo greets on the first page only
            Controls.Add(wizHeader);
            FormClosing += (s, e) => { discovery?.Dispose(); handshakeHost?.Stop(1000); testCts?.Cancel(); };
            Shown += (s, e) => Start();
            var shot = Ui.ScreenshotPath();
            if (shot != null) Ui.ScreenshotWhenShown(this, 3500);
        }

        /// uitest.exe: one page of the demo wizard, without the discovery and the tests.
        public void ForTest(int page) { if (demo) LoadDemo(); GoTo(page); }

        // ------------------------------------------------------------------------------------------------------------- navigation
        void Start()
        {
            var args = Environment.GetCommandLineArgs();
            int page = -1;
            for (int i = 1; i + 1 < args.Length; i++) if (args[i] == "--page") int.TryParse(args[i + 1], out page);
            if (demo) LoadDemo();
            var ok = check != null && check.TryGetValue("ok", out var o) && o is bool b && b;
            if (!ok && !demo) { GoTo(0); return; }
            if (auto && Arg("--headset-ip") != null)
            {
                chosenIp = Arg("--headset-ip"); chosenHost = Arg("--headset-host") ?? ""; chosenName = "Apple Vision Pro";
                step = 1; GoNext();
                return;
            }
            GoTo(page >= 1 ? page : 1);
        }

        bool fwReading;
        void GoTo(int s, bool firewallRead = false)
        {
            // the results page shows the firewall review (Verdict.Build: PowerShell, a few seconds unless a recent answer is kept): it is read off this window's thread
            // first, then the page is built. The demo (the UI harness) builds the page at once, as before.
            if (s == 5 && !firewallRead && !demo && !Firewall.IsCached(Paths.Host))
            {
                if (fwReading) return;
                fwReading = true; UseWaitCursor = true;
                var from = step;
                Task.Run(() => Firewall.AnalyzeCached(Paths.Host)).ContinueWith(_ =>
                {
                    try { BeginInvoke((Action)(() => { fwReading = false; UseWaitCursor = false; if (step == from) GoTo(5, true); })); } catch { }
                });
                return;
            }
            step = s;
            if (wizHeader != null) wizHeader.Visible = s <= 1;
            discovery?.Dispose(); discovery = null;
            content.Controls.Clear();
            int g = Group(s), shown = 0;
            for (int i = 0; i < 5; i++)
            {
                stepLabels[i].Visible = !(diagnose && (i == 1 || i == 4));   // diagnosing keeps the setup as it is: no Setup step, no field of view step
                if (!stepLabels[i].Visible) continue;
                shown++;
                stepLabels[i].Font = i == g ? Ui.Bold : Ui.Body;
                stepLabels[i].ForeColor = i == g ? Ui.Accent : (i < g ? Color.SeaGreen : Color.DimGray);
                stepLabels[i].Text = (i < g ? "\u2713  " : "") + (diagnose && i > 1 ? StepNames[i].Replace((i + 1).ToString(), i.ToString()) : StepNames[i]);
            }
            back.Enabled = s > 1; back.Visible = true; next.Visible = true; next.Text = L.Wizard_Next; next.Enabled = true;
            Control page;
            switch (s)
            {
                case 0: page = PageGate(); back.Visible = false; next.Text = L.Wizard_Exit; break;
                case 1: page = PageHeadset(); break;
                case 2: page = PageHandshake(); next.Visible = false; break;
                case 3:
                    page = PageMode(); next.Visible = false;
                    if (diagnose) BeginInvoke((Action)(() => { KeepSettings(); ContinueToTests(); }));
                    break;
                case 4: page = PageTests(); next.Enabled = false; break;
                case 5: page = PageResults(); break;
                case 6: page = PageConfig(); break;
                default: page = PageFov(); next.Text = hosted ? L.Wizard_SaveAndStartStreaming : L.Wizard_SaveAndStartAirFrameXR; break;
            }
            Ui.LateScale(page, this);   // built after the window loaded: scaled by hand
            page.Dock = DockStyle.Fill;
            content.Controls.Add(page);
            if (diagnose && s == 5) next.Text = L.Wizard_Close;
            if (auto) BeginInvoke((Action)AutoDrive);
        }

        void GoBack()
        {
            if (step == 4) { testCts?.Cancel(); }
            GoTo(Math.Max(1, step - 1));
        }

        void GoNext()
        {
            switch (step)
            {
                case 0: Close(); break;
                case 1:
                    if (string.IsNullOrEmpty(chosenIp)) { MessageBox.Show(this, L.Wizard_SelectHeadsetFirst, Text); return; }
                    Session.Pair(session, chosenHost, chosenName, chosenIp);
                    Session.Save(session);
                    settings.Change(st => { st.HeadsetHost = chosenHost; st.HeadsetName = chosenName; st.HeadsetIp = chosenIp; });
                    Log.Write("INFO", $"paired headset {chosenName} ({chosenHost}) at {chosenIp}");
                    // The handshake's host (next page) and the tests read config\session.json, which only a streamer start compiled from the golden master: with
                    // another headset trusted there (a Vision Pro, then a Quest: 2026-11-27) the handshake waited for the old one. Compile it now, as a streamer start would.
                    // A Quest starts from its own 2K default (the shipped Quest 3 profile: 2064 x 2208, 90 Hz, 150 Mbps), not from the golden master's Vision Pro size:
                    // the handshake and the first tests (the scene included) run before the proposal exists, and the scene takes its size from this session.
                    if (AppSettings.KindOf(chosenName) == HeadsetKind.Quest)
                    {
                        var qerr = SettingsValues.Write(settings, new Proposal { EyeW = 2064, EyeH = 2208, Fps = 90, BitrateMbps = 150, Foveated = true, Audio = true });
                        if (qerr != null) Log.Write("WARN", "wizard: Quest 2K default not preloaded: " + qerr);
                        else Log.Write("INFO", "wizard: Quest detected, 2064x2208 @ 90 Hz preloaded");
                        session = Session.Load();
                    }
                    var compiled = SessionCompiler.Compile(new AppSettings(), AppSettings.ReadClientFov());
                    if (compiled != null) Log.Write("INFO", "wizard: " + compiled);
                    hsDone = false;
                    GoTo(2);
                    break;
                case 4: GoTo(5); break;
                case 5: if (diagnose) Close(); else GoTo(6); break;
                case 6: if (SaveConfig()) GoTo(7); break;
                case 7:
                    if (!demo)
                    {
                        ApplyFovChoice();
                        if (hosted) DialogResult = DialogResult.OK;   // the window starts its streamer when the dialog closes
                        else try { System.Diagnostics.Process.Start(Paths.Runtime); } catch { }
                        Close();
                    }
                    break;
            }
        }

        static Label H(string text) { var l = Ui.Line(text, Ui.Big); l.ForeColor = Ui.Accent; return l; }

        // ------------------------------------------------------------------------------------------------------------- 0 gate
        Control PageGate()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_PcCannotRun));
            var gpu = check != null && check.TryGetValue("gpu", out var g) ? g as Dictionary<string, object> : null;
            var reason = check != null && check.TryGetValue("reason", out var r) ? r as string : L.Wizard_SystemCheckDidNotRun;
            p.Controls.Add(Ui.Line(reason));
            if (gpu != null) p.Controls.Add(Ui.Line(string.Format(L.Wizard_DetectedDriver, (gpu.TryGetValue("name", out var n) ? n : "?"), (gpu.TryGetValue("driver", out var d) ? d : "?"))));
            p.Controls.Add(Ui.Line(L.Wizard_NeedsNvenc));
            return p;
        }

        // ------------------------------------------------------------------------------------------------------------- 1 headset
        Control PageHeadset()
        {
            found = new ListView { View = View.Details, FullRowSelect = true, Height = 200, Width = 780, HideSelection = false, MultiSelect = false };
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_YourHeadset));
            p.Controls.Add(Ui.Line(L.Wizard_OpenHeadsetApp));
            found.Columns.Clear(); found.Items.Clear(); rows.Clear();
            Ui.Col(found, L.Wizard_ColName, 300);
            Ui.Col(found, L.Wizard_ColIpAddress, 140);
            Ui.Col(found, L.Wizard_ColStatus, 320);
            found.SelectedIndexChanged += (s, e) =>
            {
                if (found.SelectedItems.Count == 0) { chosenHost = chosenIp = chosenName = ""; return; }
                var t = (string[])found.SelectedItems[0].Tag;
                chosenHost = t[0]; chosenIp = t[1]; chosenName = t[2];
            };
            found.DoubleClick += (s, e) => GoNext();
            p.Controls.Add(found); Ui.FitWidth(found, 780);
            var manual = new FlowLayoutPanel { AutoSize = true };
            var ipBox = new TextBox { Width = 140 };
            var add = new Button { Text = L.Wizard_AddThisIp, AutoSize = true };
            add.Click += (s, e) => { if (System.Net.IPAddress.TryParse(ipBox.Text.Trim(), out _)) AddRow("", ipBox.Text.Trim(), "Headset", L.Wizard_AddedByIp, true); };
            manual.Controls.Add(Ui.Line(L.Wizard_FixedIpNotListed)); manual.Controls.Add(ipBox); manual.Controls.Add(add);
            p.Controls.Add(manual);
            p.Controls.Add(discStatus);
            // Windows Firewall: rules are per executable path; without an allow rule the headset is not found and the stream may not connect
            var fwLine = new FlowLayoutPanel { AutoSize = true };
            var fwLabel = Ui.Line(L.Wizard_CheckingFirewall);
            var fwFix = new Button { Text = L.Wizard_AllowThroughFirewall, AutoSize = true, Visible = false };
            fwLine.Controls.Add(fwLabel); fwLine.Controls.Add(fwFix);
            p.Controls.Add(fwLine);
            void fwCheck()
            {
                if (demo) { fwLabel.Text = L.Wizard_FirewallAllowedDemo; fwLabel.ForeColor = Color.SeaGreen; return; }
                Task.Run(() => Firewall.Check(Paths.Host)).ContinueWith(t => BeginInvoke((Action)(() =>
                {
                    var st = t.Result;
                    fwFix.Visible = st == FirewallState.Blocked || st == FirewallState.Missing;
                    fwLabel.Text = st == FirewallState.Allowed ? L.Wizard_FirewallAllowed
                        : st == FirewallState.Blocked ? L.Wizard_FirewallBlocks
                        : st == FirewallState.Missing ? L.Wizard_FirewallNoRule
                        : L.Wizard_FirewallUnknown;
                    fwLabel.ForeColor = st == FirewallState.Allowed ? Color.SeaGreen : st == FirewallState.Unknown ? Color.DimGray : Color.Firebrick;
                })));
            }
            fwFix.Click += (s, e) => { Firewall.Allow(Paths.Host); fwCheck(); StartDiscovery(); };
            fwCheck();
            usbHint = QuestUsb.Hint(() =>
            {
                if (!QuestUsb.Ask(this)) return;
                AddRow("", QuestUsb.Address, "Meta Quest (USB)", L.Wizard_AddressForUsb, false);
                foreach (ListViewItem it in found.Items) it.Selected = ((string[])it.Tag)[1] == QuestUsb.Address;
            });
            p.Controls.Add(usbHint);
            // the headsets we already know: paired in session.json, saved in airframexr.json (they must be in the list AND selected)
            var hsPaired = Session.Headset(session);
            if (hsPaired != null) AddRow(hsPaired.Item1, hsPaired.Item3, hsPaired.Item2, L.Wizard_PairedBefore, true);
            if (!string.IsNullOrEmpty(settings.HeadsetIp)) AddRow(settings.HeadsetHost, settings.HeadsetIp, string.IsNullOrEmpty(settings.HeadsetName) ? "Apple Vision Pro" : settings.HeadsetName, L.Wizard_SavedAddress, true);
            if (demo && found.Items.Count == 0) AddRow("1234.client.alvr", "192.168.1.50", "Apple Vision Pro", L.Wizard_PairedBeforeReachable, false);
            if (found.Items.Count > 0) found.Items[0].Selected = true;
            if (!demo) { StartDiscovery(); QuestUsb.Arm(usbHint, () => seenOnNetwork); }
            return p;
        }

        void AddRow(string host, string ip, string name, string status, bool known)
        {
            if (string.IsNullOrEmpty(ip)) return;
            // one row per headset: merge by hostname, else by address
            ListViewItem item = null;
            foreach (var kv in rows) { var t = (string[])kv.Value.Tag; if ((host.Length > 0 && t[0] == host) || t[1] == ip) { item = kv.Value; break; } }
            if (item == null)
            {
                item = new ListViewItem(new[] { host.Length > 0 ? $"{name} ({host})" : name, ip, status }) { Tag = new[] { host, ip, name, status } };
                found.Items.Add(item);
                Ui.FitColumns(found);
                rows[host + "|" + ip] = item;
            }
            else
            {
                var t = (string[])item.Tag;
                var h2 = host.Length > 0 ? host : t[0]; var ip2 = ip; var nm = string.IsNullOrEmpty(name) ? t[2] : name;
                item.Tag = new[] { h2, ip2, nm, status };
                item.SubItems[0].Text = h2.Length > 0 ? $"{nm} ({h2})" : nm;
                item.SubItems[1].Text = ip2;
                item.SubItems[2].Text = status;
            }
            if (found.SelectedItems.Count == 0) { item.Selected = true; }
            if (known) PingRow(item, ip);
        }

        void PingRow(ListViewItem item, string ip)
        {
            Task.Run(() =>
            {
                string res;
                try { using (var pg = new Ping()) res = pg.Send(ip, 1500).Status == IPStatus.Success ? L.Wizard_Reachable : L.Wizard_NoAnswerToPing; }
                catch { res = L.Wizard_NotChecked; }
                try { BeginInvoke((Action)(() => { if (!item.ListView?.IsDisposed ?? false) item.SubItems[2].Text = ((string[])item.Tag)[3] + " - " + res; })); } catch { }
            });
        }

        void StartDiscovery()
        {
            discovery?.Dispose();
            discovery = new Discovery();
            discovery.OnFound += f => BeginInvoke((Action)(() =>
            {
                if (step != 1) return;
                seenOnNetwork = true; usbHint.Visible = false;
                var name = HeadsetNames.FromHost(f.Hostname);
                AddRow(f.Hostname, f.Ip, name, f.Compatible ? string.Format(L.Wizard_DetectedOnNetwork, f.Protocol) : string.Format(L.Wizard_Incompatible, f.Protocol, f.ServerProtocol), false);
            }));
            discovery.OnError += m => BeginInvoke((Action)(() => { discStatus.Text = L.Wizard_DiscoveryFailed + m; discStatus.ForeColor = Color.Firebrick; }));
            var err = discovery.Start();
            discStatus.Text = err ?? L.Wizard_LookingForHeadsets;
            discStatus.ForeColor = err == null ? Color.DimGray : Color.Firebrick;
        }

        // ------------------------------------------------------------------------------------------------------------- 2 handshake
        Control PageHandshake()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_WhatWeLearned));
            hsStatus = Ui.Line(string.Format(L.Wizard_DetectedAtConnecting, chosenName, chosenIp));
            p.Controls.Add(hsStatus);
            hsBar = new ProgressBar { Style = ProgressBarStyle.Marquee, Width = 500, Height = 14 };
            p.Controls.Add(hsBar);
            var bar = new FlowLayoutPanel { AutoSize = true };
            hsRetry = new Button { Text = L.Wizard_TryAgain, AutoSize = true, Visible = false };
            hsRetry.Click += (s, e) => BeginHandshake();
            hsSkip = new Button { Text = L.Wizard_ContinueWithoutHeadset, AutoSize = true, Visible = false };
            hsSkip.Click += (s, e) => { hs = new Handshake { DisplayName = chosenName, Hostname = chosenHost, Ip = chosenIp }; hsReal = false; ShowHandshakeResult(false); };
            bar.Controls.Add(hsRetry); bar.Controls.Add(hsSkip);
            p.Controls.Add(bar);
            hsDetails = new FlowLayoutPanel { AutoSize = true, Visible = false, WrapContents = false, FlowDirection = FlowDirection.TopDown };
            p.Controls.Add(hsDetails);
            hsGo = new Button { Text = L.Wizard_YesMyHeadset, AutoSize = true, Font = Ui.Big, Padding = new Padding(10), Visible = false, Margin = new Padding(0, 12, 0, 0) };
            hsGo.Click += (s, e) =>
            {
                // Chroma-key passthrough is optional. ALVR has no way to ask a client whether it accepts the key colour the streamer sends (the client never reports its settings back),
                // so every headset is offered it, the Vision Pro too since the AirFrameXR client handles the key colour and the margins itself (the stock App Store app has a fixed key colour and range).
                if (!demo && !auto && !settings.ChromaAsked)
                    using (var dlg = new ChromaStepForm())
                    {
                        dlg.ShowDialog(this);   // closing the window with its cross keeps the recommended answer (yes, #00FF00, for the Vision Pro and the Quest alike): passthrough is on unless the user ticks No
                        chromaChoice = Tuple.Create(dlg.Transparent, dlg.Rgb);
                        settings.Change(st => st.ChromaAsked = true);
                        Log.Write("INFO", $"wizard: chroma-key passthrough {(dlg.Transparent ? "on, key #" + dlg.Rgb : "off")}");
                    }
                else if (!demo && !auto && chromaChoice == null) { var cs = Session.Load(); chromaChoice = Tuple.Create(Chroma.Enabled(cs), Chroma.Rgb(cs)); }   // asked in an earlier run: that answer stays
                GoTo(3);
            };
            p.Controls.Add(hsGo);
            if (demo) { hsReal = true; ShowHandshakeResult(true); } else if (hsDone) ShowHandshakeResult(hsReal); else BeginHandshake();
            return p;
        }

        void BeginHandshake()
        {
            hsRetry.Visible = false; hsSkip.Visible = false; hsBar.Visible = true;
            hsStatus.Text = string.Format(L.Wizard_DetectedAtConnecting, chosenName, chosenIp);
            hsStatus.ForeColor = Color.Black;
            handshakeHost?.Stop(1000);
            handshakeHost = new HostProcess();
            Dictionary<string, object> caps = null;
            var local = handshakeHost;
            local.OnEvent += (n, d) => BeginInvoke((Action)(() =>
            {
                if (local != handshakeHost) return;
                if (n == "client_capabilities") caps = d;
                else if (n == "setup_error") { hsStatus.Text = L.Wizard_CannotConnect + (d != null && d.TryGetValue("message", out var m) ? m : L.Wizard_SetupError); hsStatus.ForeColor = Color.Firebrick; }
            }));
            local.OnExit += code => BeginInvoke((Action)(() =>
            {
                if (local != handshakeHost || step != 2) return;
                hsBar.Visible = false;
                if (caps == null)
                {
                    if (hsStatus.ForeColor != Color.Firebrick) { hsStatus.Text = L.Wizard_HeadsetDidNotAnswer; hsStatus.ForeColor = Color.DarkOrange; }
                    hsRetry.Visible = true; hsSkip.Visible = true;
                    return;
                }
                hs = Handshake.From(caps);
                session = Session.Load();
                var h = Session.Headset(session);
                hs.Hostname = h != null ? h.Item1 : chosenHost; hs.Ip = chosenIp;
                hs.DisplayName = h != null && h.Item2 != null && h.Item2.Length > 0 ? h.Item2 : chosenName;
                Handshake.SaveLast(caps, hs.DisplayName);   // the settings' codec line (2.0.3)
                hsReal = true;
                ShowHandshakeResult(true);
                if (auto)
                {
                    // --auto-mode profile (default) | manual: the options of the next page; existing: the settings as they are (Check my setup's path)
                    GoTo(3);
                    if (Arg("--auto-mode") == "manual") modeManual.Checked = true;
                    else if (Arg("--auto-mode") == "existing") KeepSettings();
                    ContinueToTests();
                }
            }));
            discovery?.Dispose();
            var err = local.Start(Base() + "--live --seconds 3 --connect-timeout 90");
            if (err != null) { hsStatus.Text = err; hsStatus.ForeColor = Color.Firebrick; hsBar.Visible = false; hsRetry.Visible = true; }
        }

        static string Base() => $"--install-dir \"{Paths.Dir}\" ";

        void ShowHandshakeResult(bool real)
        {
            hsDone = true;
            hsGo.Text = real ? L.Wizard_YesMyHeadset : L.Wizard_ContinueWithDefaults;
            hsBar.Visible = false; hsRetry.Visible = false; hsSkip.Visible = false;
            hsStatus.Text = real ? string.Format(L.Wizard_ConnectedTo, hs.DisplayName) : L.Wizard_NoHeadsetData;
            hsStatus.ForeColor = real ? Color.SeaGreen : Color.DarkOrange;
            hsDetails.Controls.Clear();
            var g = new TableLayoutPanel { ColumnCount = 2, AutoSize = true };
            void row(string k, string v) { g.Controls.Add(Ui.Line(k, Ui.Bold)); g.Controls.Add(Ui.Line(v)); }
            row(L.Wizard_Headset, string.Format(L.Wizard_HeadsetVendor, hs.DisplayName, hs.Hostname, hs.Vendor));
            row(L.Wizard_PanelResolutionPerEye, $"{hs.PanelW} x {hs.PanelH}");
            row(L.Wizard_RefreshRates, string.Join(", ", hs.Rates.Select(x => x.ToString("0.#", CultureInfo.InvariantCulture))) + " Hz");
            row(L.Wizard_FoveatedEncoding, hs.Foveation ? L.Wizard_Supported : L.Wizard_NotAdvertised);
            row(L.Wizard_VideoCodec, $"HEVC{(hs.EncHigh ? L.Wizard_HighProfile : "")}{(hs.Enc10 ? L.Wizard_Comma10Bit : L.Wizard_Comma8Bit)}{(hs.EncAv1 ? L.Wizard_AlsoDecodesAv1 : "")}");
            row(L.Wizard_Colour, string.Format(L.Wizard_ColourValue, (hs.PreferFull ? L.Wizard_FullRange : L.Wizard_LimitedRange), hs.Gamma, (hs.PreferHdr ? L.Wizard_HdrPreferred : "")));
            row(L.Wizard_Microphone, hs.MicRate > 0 ? $"{hs.MicRate} Hz" : L.Wizard_NoneAdvertised);
            Ui.LateScale(g, this);
            hsDetails.Controls.Add(g);
            hsDetails.Visible = true;
            hsGo.Visible = true;
            hsGo.Enabled = true;
        }

        // ------------------------------------------------------------------------------------------------------------- 3 setup choice
        Control PageMode()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_ChooseSetup));
            var real = hsReal;
            matchedProfile = importedProfile ?? (real ? HmdProfiles.Match(hs, HmdProfiles.LoadAll()) : null);
            // the two ways to a configuration; the tests (next page) then check it on this PC
            keepSettings = false;   // Check my setup sets it again once the page is up
            p.Controls.Add(Ui.Line(L.Wizard_HowConfigure, Ui.Big));
            var modes = new FlowLayoutPanel { AutoSize = true, WrapContents = true, MaximumSize = new Size(820, 0) };
            modeProfile = new RadioButton { Appearance = Appearance.Button, Text = L.Wizard_CommunityProfile, AutoSize = true, Font = Ui.Body, Padding = new Padding(8) };
            modeManual = new RadioButton { Appearance = Appearance.Button, Text = L.Wizard_ManualConfiguration, AutoSize = true, Font = Ui.Body, Padding = new Padding(8) };
            // the recommended way is the one choice shown: the matching community profile, else the pre-filled values; the others sit under "Other ways to set up".
            // The buttons live in two containers, so they are made exclusive by hand.
            var rec = matchedProfile != null ? modeProfile : modeManual;
            rec.Text = L.Wizard_Recommended + (matchedProfile != null ? L.Wizard_RecCommunityProfile : L.Wizard_RecManual);
            var radios = new[] { modeProfile, modeManual };
            foreach (var r0 in radios)
            {
                var r = r0;
                r.CheckedChanged += (s, e) =>
                {
                    r.Font = r.Checked ? Ui.Bold : Ui.Body;
                    if (r.Checked) foreach (var o in radios) if (o != r && o.Checked) o.Checked = false;
                    if (radios.Any(o => o.Checked)) RenderMode(real);
                };
            }
            modes.Controls.Add(rec);
            p.Controls.Add(modes);
            var others = new FlowLayoutPanel { AutoSize = true, WrapContents = true, MaximumSize = new Size(820, 0) };
            foreach (var r in radios) if (r != rec) others.Controls.Add(r);
            p.Controls.Add(Ui.Expander(L.Wizard_OtherWays, others));
            modePanel = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true };
            p.Controls.Add(modePanel);
            hsGo = new Button { Text = L.Wizard_RunTheTests, AutoSize = true, Font = Ui.Big, Padding = new Padding(10), Margin = new Padding(0, 12, 0, 0) };
            hsGo.Click += (s, e) => ContinueToTests();
            p.Controls.Add(hsGo);
            rec.Checked = true;   // renders the option (the buttons' handlers need modePanel and hsGo)
            return p;
        }

        /// The lower part of the handshake page for the chosen option: the profile (matched or imported) with the network it is for, or the pre-filled values.
        void RenderMode(bool real)
        {
            RenderModeInner(real);
            foreach (Control c in modePanel.Controls) Ui.LateScale(c, this);   // rebuilt after the window loaded
        }

        void RenderModeInner(bool real)
        {
            modePanel.Controls.Clear();
            variantBox = null; rateBox = null; scaleBox = null; foveationBox = null;
            if (modeProfile.Checked)
            {
                profile = matchedProfile;
                if (profile != null)
                {
                    modePanel.Controls.Add(Ui.Line(string.Format(L.Wizard_ProfileReady, profile.DisplayName, (profile.Author.Length > 0 ? L.Wizard_CommaBy + profile.Author : ""), profile.Source), Ui.Bold));
                    foreach (var n in profile.Notes) modePanel.Controls.Add(Ui.Line(L.Wizard_Note + n));
                    foreach (var v in profile.Verified) modePanel.Controls.Add(Ui.Line(L.Wizard_Verified + v));
                    var net = new FlowLayoutPanel { AutoSize = true, WrapContents = false };
                    variantBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 520 };
                    foreach (var v in profile.Variants) variantBox.Items.Add($"{v.Label}: {v.Mbps:0} Mbps");
                    variantBox.SelectedIndex = Math.Max(0, profile.Variants.FindIndex(x => x.Id == profile.Variant(null).Id));
                    net.Controls.Add(Ui.Line(L.Wizard_YourNetwork, Ui.Bold)); net.Controls.Add(variantBox);
                    modePanel.Controls.Add(net);
                    modePanel.Controls.Add(Ui.Line(L.Wizard_BitrateDependsOnIt));
                }
                else modePanel.Controls.Add(Ui.Line(L.Wizard_NoProfileMatches));
                var import = new Button { Text = profile != null ? L.Wizard_ImportAnotherProfile : L.Wizard_ImportAProfile, AutoSize = true };
                import.Click += (s, e) => ImportProfile(real);
                modePanel.Controls.Add(import);
                hsGo.Enabled = profile != null;
            }
            else
            {
                profile = null;
                modePanel.Controls.Add(Ui.Line(L.Wizard_ValuesProposed));
                var g = new TableLayoutPanel { ColumnCount = 3, AutoSize = true };
                void row(string k, string v, Control edit, int wrap = 0) { g.Controls.Add(Ui.Line(k, Ui.Bold)); g.Controls.Add(edit); var l = Ui.Line(v); if (wrap > 0) l.MaximumSize = new Size(wrap, 0); g.Controls.Add(l); }
                rateBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
                foreach (var r in hs.Rates) rateBox.Items.Add(r.ToString("0.#", CultureInfo.InvariantCulture));
                // a headset does not always list every rate it can run (a Quest 3 may leave 120 out of what it reports): the usual ones stay selectable, with a warning
                foreach (var r in new double[] { 60, 72, 80, 90, 96, 100, 120, 144 })
                    if (!hs.Rates.Any(x => Math.Abs(x - r) < 0.6)) rateBox.Items.Add(r.ToString("0.#", CultureInfo.InvariantCulture));
                var defRate = DefaultRate().ToString("0.#", CultureInfo.InvariantCulture);
                rateBox.SelectedIndex = rateBox.Items.Contains(defRate) ? rateBox.Items.IndexOf(defRate) : Math.Max(0, hs.Rates.Count - 1);
                var listed = L.Wizard_TheHeadsetSupports + string.Join(", ", hs.Rates.Select(x => x.ToString("0.#", CultureInfo.InvariantCulture))) + " Hz";
                var rateInfo = Ui.Line(listed);
                rateBox.SelectedIndexChanged += (s, e) =>
                {
                    var chosen = double.Parse((string)rateBox.SelectedItem, CultureInfo.InvariantCulture);
                    var isListed = hs.Rates.Any(x => Math.Abs(x - chosen) < 0.6);
                    rateInfo.Text = isListed ? listed : listed + ". " + (string)rateBox.SelectedItem + L.Wizard_HzNotAmongThem;
                    rateInfo.ForeColor = isListed ? SystemColors.ControlText : Color.DarkOrange;
                };
                g.Controls.Add(Ui.Line(L.Wizard_RefreshRate, Ui.Bold)); g.Controls.Add(rateBox); g.Controls.Add(rateInfo);
                scaleBox = new NumericUpDown { Minimum = 40, Maximum = 100, Increment = 5, Value = 100, Width = 70 };
                row(L.Wizard_ResolutionScale, L.Wizard_ResolutionScaleHelp, scaleBox);
                // the default (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 5): Full frame with QP map on a GPU with 2 or more NVENC engines when the whole frame
                // is within NVENC's width (the tests then measure it, and the proposal falls back to Foveated if it does not encode in time); Foveated otherwise
                wholeFrameDefault = hs.Foveation && Proposal.WholeFrameProposed(hs);
                foveationBox = new CheckBox { Text = L.Wizard_UseIt, Checked = hs.Foveation && !wholeFrameDefault, Enabled = hs.Foveation, AutoSize = true };
                foveationBox.CheckedChanged += (s, e) => wholeFrameDefault = false;
                row(L.Wizard_FoveatedEncoding, hs.Foveation ? L.Wizard_FoveatedHelp : L.Wizard_NotAdvertisedByHeadset, foveationBox, 280);   // wraps: at 4K and 200 % the column has about 280 design px (the UI matrix)
                modePanel.Controls.Add(g);
                hsGo.Enabled = true;
            }
        }

        void ContinueToTests()
        {
            autoconfig = !keepSettings; ApplyOverrides(); GoTo(4);
        }

        /// The settings as they are: no profile, the files read again, nothing written by the tests or the verdict
        void KeepSettings()
        {
            keepSettings = true; profile = null; session = Session.Load();
        }

        /// "Import profile...": pick a profile file (shared by another user), show what ALVR says about this headset next to what the profile expects,
        /// warn about every mismatch (never refuse: a Quest 2 profile usually suits a Quest 3), and install it in config\\profiles.
        void ImportProfile(bool real)
        {
            string path;
            using (var dlg = new OpenFileDialog { Title = L.Wizard_ImportHeadsetProfile, Filter = L.Wizard_FilterProfileAll, CheckFileExists = true })
            {
                if (dlg.ShowDialog(this) != DialogResult.OK) return;
                path = dlg.FileName;
            }
            var p = HmdProfiles.Read(path, hs, out var warnings, out var error);
            if (p == null) { MessageBox.Show(this, error, L.Wizard_ImportProfileCaption, MessageBoxButtons.OK, MessageBoxIcon.Warning); return; }
            if (p.StreamLess)
            {
                // a calibration file (fov_profile.exe): only the field of view; the stream profile stays what it was
                var t = p.FovTangents();
                var q = string.Format(L.Wizard_CalibrationSummary, p.DisplayName, string.Join(" / ", t.Select(v => v.ToString("0.00", CultureInfo.InvariantCulture))), 100 * p.FovRenderQuality)
                    + (p.FovNote.Length > 0 ? p.FovNote + "\n" : "") + L.Wizard_YourHeadsetAsAlvrNl + HmdProfiles.Describe(hs)
                    + (warnings.Count > 0 ? L.Wizard_PossibleMismatchShort + string.Join("\n - ", warnings) : "") + L.Wizard_AddToFovProfiles;
                if (MessageBox.Show(this, q, L.Wizard_ImportCalibrationCaption, MessageBoxButtons.YesNo, warnings.Count > 0 ? MessageBoxIcon.Warning : MessageBoxIcon.Question) != DialogResult.Yes) return;
                try
                {
                    var added = UserFovStore.Add(FovCard.FromProfile(p));
                    Log.Write("INFO", $"calibration '{p.Id}' imported as '{added.Name}'");
                    MessageBox.Show(this, L.Wizard_AddedToFovProfiles, L.Wizard_ImportCalibrationCaption, MessageBoxButtons.OK, MessageBoxIcon.Information);
                }
                catch (Exception ex) { MessageBox.Show(this, L.Wizard_CannotImportCalibration + ex.Message, L.Wizard_ImportCalibrationCaption, MessageBoxButtons.OK, MessageBoxIcon.Warning); }
                return;
            }
            var fovLine = !p.HasFov ? "" : L.Wizard_MeasuredFovInProfile
                + (p.FovClientScale > 0 ? " " + p.FovClientScale.ToString("0.##", CultureInfo.InvariantCulture) + L.Wizard_ClientSliderRecommended : "") + "\n";
            var text = string.Format(L.Wizard_ProfileSummary, p.DisplayName, (p.Author.Length > 0 ? L.Wizard_SpaceBy + p.Author : ""), p.EyeW, p.EyeH, p.Fps, p.Codec.ToUpperInvariant(), p.BitDepth) +
                       string.Format(L.Wizard_ProfileSummary2, (p.Foveated ? L.Wizard_FoveatedLower : L.Wizard_FullFrameLower), p.SplitEncode, p.Variant(null).Mbps, p.SessionOverrides.Count, fovLine) +
                       string.Format(L.Wizard_YourHeadsetAsAlvr, HmdProfiles.Describe(hs));
            if (warnings.Count > 0)
            {
                text += L.Wizard_PossibleMismatch + string.Join("\n - ", warnings) + L.Wizard_ImportAnyway;
                if (MessageBox.Show(this, text, L.Wizard_ImportProfileCaption, MessageBoxButtons.YesNo, MessageBoxIcon.Warning) != DialogResult.Yes) return;
            }
            else
            {
                text += L.Wizard_HeadsetMatchesProfile;
                if (MessageBox.Show(this, text, L.Wizard_ImportProfileCaption, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            }
            try { var dst = HmdProfiles.Install(path, p); Log.Write("INFO", $"profile '{p.Id}' imported to {dst} ({warnings.Count} warning(s))"); }
            catch (Exception e) { MessageBox.Show(this, L.Wizard_CannotCopyProfile + e.Message, L.Wizard_ImportProfileCaption, MessageBoxButtons.OK, MessageBoxIcon.Warning); return; }
            importedProfile = p;
            GoTo(3);
        }

        /// The rate offered first (1.5.2, owner, 2026-11-27): a Quest starts at 90 Hz when it has it (x3 of a 30 fps game and x2 of 45 fit it exactly; the 5090 could not feed
        /// 120 Hz at the full frame in Gears or Star Wars), the other headsets at their highest rate as before (the Vision Pro: 100).
        double DefaultRate()
        {
            if (hs == null || hs.Rates.Count == 0) return 90;
            var kind = AppSettings.KindOf(string.IsNullOrEmpty(hs.DisplayName) ? chosenName : hs.DisplayName);
            return kind == HeadsetKind.Quest && hs.Rates.Any(x => Math.Abs(x - 90) < 0.6) ? 90 : hs.Rates.Max();
        }

        void ApplyOverrides()
        {
            if (profile != null)
            {
                // a profile fixes the stream; the rate is the one of the headset's closest to the profile's
                ctxFps = profile.Fps > 0 && hs.Rates.Count > 0 ? hs.Rates.OrderBy(x => Math.Abs(x - profile.Fps)).First() : (profile.Fps > 0 ? profile.Fps : 90);
                ctxScale = 1.0;
                ctxFoveation = profile.Foveated && hs.Foveation;
            }
            else if (keepSettings)
            {
                ctxFps = Json.Num(session, "session_settings.video.preferred_fps", DefaultRate());
                ctxScale = 1.0; ctxFoveation = !EncodeProfiles.WholeFrame(settings.EncodeProfile);
            }
            else
            {
                if (rateBox != null && rateBox.SelectedItem != null) ctxFps = double.Parse((string)rateBox.SelectedItem, CultureInfo.InvariantCulture);
                ctxScale = scaleBox != null ? (double)scaleBox.Value / 100.0 : 1.0;
                ctxFoveation = foveationBox == null || foveationBox.Checked;
            }
            variantId = profile != null && variantBox != null && variantBox.SelectedIndex >= 0 ? profile.Variants[variantBox.SelectedIndex].Id : "";
        }

        double ctxFps = 90, ctxScale = 1.0; bool ctxFoveation = true;
        bool wholeFrameDefault;
        bool WholeFrameByRule => !keepSettings && !ctxFoveation && hs.Foveation &&
            (profile == null ? wholeFrameDefault && foveationBox != null :
             profile.Source == @"profiles\apple-vision-pro.profile.json" && !profile.Foveated);

        // ------------------------------------------------------------------------------------------------------------- 3 tests
        Control PageTests()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_TestingYourSetup));
            p.Controls.Add(Ui.Line(L.Wizard_EachTestTicked));
            testList = new ListView { View = View.Details, FullRowSelect = true, Width = 790, Height = 300, HeaderStyle = ColumnHeaderStyle.None, ShowItemToolTips = true };
            Ui.Col(testList, L.Wizard_Test, 330); Ui.Col(testList, L.Wizard_Result, 440);
            p.Controls.Add(testList); Ui.FitWidth(testList, 790);
            testStatus = Ui.Line("");
            p.Controls.Add(testStatus);
            testCancel = new Button { Text = L.Wizard_CancelTests, AutoSize = true };
            testCancel.Click += (s, e) => { testCts?.Cancel(); testCancel.Enabled = false; };
            p.Controls.Add(testCancel);
            StartTests();
            return p;
        }

        static string Glyph(TestState s)
        {
            switch (s)
            {
                case TestState.Passed: return "☑";   // ballot box with check
                case TestState.Warning: return "⚠";
                case TestState.Failed: return "☒";   // ballot box with X
                case TestState.Skipped: return "➖";
                case TestState.Running: return "▶";
                default: return "☐";                 // empty ballot box
            }
        }

        void ApplyChromaChoice()
        {
            if (chromaChoice == null) return;
            var s = Session.Load();
            try { settings.Change(st => Chroma.Apply(s, st, chromaChoice.Item1, chromaChoice.Item2)); Session.Save(s); session = s; } catch (Exception e) { Log.Write("WARN", "chroma choice not saved: " + e.Message); }
        }

        void StartTests()
        {
            // the candidate configuration (the headset's panel, the chosen rate) goes to disk first: the encoder tests read it
            ctx = new TestContext { HS = hs, Check = check, Fps = ctxFps, HeadsetAvailable = hs.FromHeadset, Foveated = ctxFoveation };
            ctx.BitrateCeiling = () => Proposal.BitrateCeiling(hs, ctx.R, ctxFps, ctxFoveation);   // the generic path's network ramp stops at what the proposal can use
            ctx.AskHeard = () =>
            {
                bool? heard = null;
                if (auto) return null;   // the unattended harness run has nobody to ask
                try { Invoke((Action)(() => heard = MessageBox.Show(this, L.Wizard_SceneMusicQuestion, L.Wizard_TitleAudioTest, MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes)); } catch { }
                return heard;
            };
            ctx.AskCable = () => { try { Invoke((Action)(() => { using (var f = new CableForm()) f.ShowDialog(this); })); } catch { } };
            var existing = keepSettings;
            if (existing)
            {
                // the user's own configuration: nothing is written, the tests read it as it is
                ctx.Existing = true; ctx.ExistingEncodeProfile = settings.EncodeProfile;
                ctx.ConfigMbps = Json.Num(session, "session_settings.video.bitrate.mode.ConstantMbps", 0);
                if (ctx.ConfigMbps <= 0) ctx.ConfigMbps = 150;
            }
            else
            {
                Proposal cand;
                if (profile != null)
                {
                    cand = Proposal.FromProfile(hs, profile, variantId, ctxFps, ctxScale, ctxFoveation, ctx.R);
                    ctx.Profile = profile; ctx.ConfigMbps = cand.BitrateMbps;
                }
                else
                {
                    cand = Proposal.Build(hs, new Results(), ctxFps, ctxFoveation);
                    cand.EyeW = (int)(hs.PanelW * ctxScale) / 32 * 32; cand.EyeH = (int)(hs.PanelH * ctxScale); cand.Foveated = ctxFoveation;
                }
                var err = SettingsValues.Write(settings, cand);
                if (err != null) { testStatus.Text = err; testStatus.ForeColor = Color.Firebrick; }
                else HmdProfiles.ApplySessionOverrides(profile);   // the field of view is chosen at the Field of view step
                // the scene test's frame generation part measures the default synthesis; the result decides (SaveConfig). Edge on a GPU before the RTX 40 series
                // (2.0.7: the FP8 network does not run there): nothing to measure, edge is what this PC gets
                var testSynthesis = SystemCheck.NeuralSupported == false ? "edge" : "neural";
                try { settings.Change(st => st.FrameGenSynthesis = testSynthesis); } catch (Exception e) { Log.Write("WARN", "wizard: synthesis for the scene test not saved: " + e.Message); }
                ApplyChromaChoice();
                if (!demo && err == null)
                {
                    SessionCompiler.Compile(settings, AppSettings.ReadClientFov());
                    if (WholeFrameByRule) ctx.PrepareWarp = () => Invoke((Action)(() =>
                    {
                        cand.Foveated = true;
                        var failure = SettingsValues.Write(settings, cand);
                        if (failure != null) throw new InvalidOperationException(failure);
                        HmdProfiles.ApplySessionOverrides(profile);
                        if (SessionCompiler.Compile(settings, AppSettings.ReadClientFov()) == null)
                            throw new InvalidOperationException(L.Tests_EncoderNoResult);
                    }));
                }
            }
            steps = demo ? DemoSteps() : Tests.Build(ctx);
            foreach (var st in steps) testList.Items.Add(new ListViewItem(new[] { Glyph(st.State) + "  " + st.Name, "" }));
            Ui.FitColumns(testList);
            if (demo) { FinishTests(); return; }
            testCts = new CancellationTokenSource();
            ctx.Ct = testCts.Token;
            ctx.OnEncoderDone = () => Invoke((Action)(() =>
            {
                if (ctx.Existing) return;
                ctxFoveation = ctx.Foveated;
                if (profile != null) return;
                var interim = Proposal.Build(hs, ctx.R, ctxFps, ctxFoveation);
                if (interim.EyeW > (int)(hs.PanelW * ctxScale) / 32 * 32) interim.EyeW = (int)(hs.PanelW * ctxScale) / 32 * 32;
                if (SettingsValues.Write(settings, interim) == null)
                    SessionCompiler.Compile(settings, AppSettings.ReadClientFov());
            }));
            ctx.Status = s => BeginInvoke((Action)(() => { testStatus.Text = s; testStatus.ForeColor = Color.DimGray; }));
            Task.Run(async () =>
            {
                await Tests.RunAll(steps, ctx, st => BeginInvoke((Action)(() => UpdateRow(st))));
                BeginInvoke((Action)FinishTests);
            });
        }

        void UpdateRow(TestStep st)
        {
            var i = steps.IndexOf(st);
            if (i < 0 || i >= testList.Items.Count) return;
            var it = testList.Items[i];
            it.SubItems[0].Text = Glyph(st.State) + "  " + st.Name;
            it.SubItems[1].Text = st.Note;
            it.ToolTipText = st.Name + "\n" + st.Note;
            it.ForeColor = st.State == TestState.Failed ? Color.Firebrick : st.State == TestState.Warning ? Color.DarkOrange : st.State == TestState.Passed ? Color.SeaGreen : st.State == TestState.Skipped ? Color.Gray : Color.Black;
            if (st.State == TestState.Running) testList.EnsureVisible(i);
            Ui.FitColumns(testList);
        }

        void FinishTests()
        {
            if (step != 4) return;
            testCancel.Enabled = false;
            for (int i = 0; i < steps.Count; i++) UpdateRow(steps[i]);
            var failed = steps.Count(x => x.State == TestState.Failed);
            testStatus.Text = failed == 0 ? L.Wizard_Done : string.Format(L.Wizard_DoneFailed, failed);
            testStatus.ForeColor = failed == 0 ? Color.SeaGreen : Color.DarkOrange;
            proposal = profile != null ? Proposal.FromProfile(hs, profile, variantId, ctxFps, ctxScale, ctxFoveation, ctx.R) : Proposal.Build(hs, ctx.R, ctxFps, ctxFoveation);
            next.Enabled = true;
            if (auto) GoNext();
        }

        // ------------------------------------------------------------------------------------------------------------- 4 results
        Control PageResults()
        {
            var p = Verdict.Build(hs, ctx, profile, proposal, ctxFps, ctxScale, ctxFoveation);
            p.Controls.Add(H(L.Wizard_HowSetupPerforms));
            p.Controls.SetChildIndex(p.Controls[p.Controls.Count - 1], 0);
            CapWidth(p, 650);
            return p;
        }

        /// The page is about 690 design px wide at the matrix's 4K at 200 %: no line or suggestion box may be wider, or the page gets a sideways scroll bar (design px, before the page is added and scaled).
        static void CapWidth(Control root, int max)
        {
            foreach (Control c in root.Controls)
            {
                if (c is Label l && l.MaximumSize.Width > max) l.MaximumSize = new Size(max, l.MaximumSize.Height);
                else if (c is FlowLayoutPanel f && f.MinimumSize.Width > max + 30) f.MinimumSize = new Size(max + 30, f.MinimumSize.Height);
                CapWidth(c, max);
            }
        }

        // ------------------------------------------------------------------------------------------------------------- 5 configuration
        Control PageConfig()
        {
            var p = new TableLayoutPanel { ColumnCount = 1, RowCount = 3, Dock = DockStyle.Fill };
            p.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            p.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            p.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            p.Controls.Add(H(L.Wizard_YourConfiguration));
            p.Controls.Add(Ui.Line(autoconfig && proposal != null
                ? L.Wizard_ProposedFromHeadset
                : L.Wizard_YourCurrentSettings));
            session = Session.Load();
            settingsPanel = new SettingsPanel(settings) { Dock = DockStyle.Fill };
            settingsPanel.Load();
            if (autoconfig && proposal != null) settingsPanel.Prefill(proposal);
            p.Controls.Add(settingsPanel);
            // share what you ended up with: a profile file with everything ALVR declared about the headset, these settings and the verdict's numbers
            p.RowCount = 4;
            p.RowStyles.Clear();
            p.RowStyles.Add(new RowStyle(SizeType.AutoSize)); p.RowStyles.Add(new RowStyle(SizeType.AutoSize)); p.RowStyles.Add(new RowStyle(SizeType.Percent, 100)); p.RowStyles.Add(new RowStyle(SizeType.AutoSize));
            var exp = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 8, 0, 0), MaximumSize = new Size(640, 0) };   // wraps inside the page
            var authorBox = new TextBox { Width = 130, Text = "" };
            var netBox = new TextBox { Width = 230, Text = "" };
            var export = new Button { Text = L.Wizard_ExportProfileButton, AutoSize = true };
            export.Click += (s, e) => ExportProfile(authorBox.Text.Trim(), netBox.Text.Trim());
            exp.Controls.Add(export);
            exp.Controls.Add(Ui.Line(L.Wizard_YourName)); exp.Controls.Add(authorBox);
            exp.Controls.Add(Ui.Line(L.Wizard_YourNetworkExample)); exp.Controls.Add(netBox);
            p.Controls.Add(exp);
            return p;
        }

        /// Saves the settings, then writes a shareable profile (see docs/HMD_PROFILES.md) next to the user's choice of file name.
        void ExportProfile(string author, string networkLabel)
        {
            string err = null;
            if (settingsPanel == null || !settingsPanel.Save(out err)) { MessageBox.Show(this, err ?? L.Wizard_CannotSaveSettingsFirst, L.Wizard_ExportProfileCaption); return; }
            var data = HmdProfiles.BuildExport(hs, ctx?.R, settings, author, networkLabel);
            using (var dlg = new SaveFileDialog { Title = L.Wizard_ExportConfigurationTitle, Filter = L.Wizard_FilterProfile, FileName = ((string)data["id"]) + ".profile.json", OverwritePrompt = true })
            {
                if (dlg.ShowDialog(this) != DialogResult.OK) return;
                try { Json.Save(dlg.FileName, data); }
                catch (Exception e) { MessageBox.Show(this, L.Wizard_CannotWriteFile + e.Message, L.Wizard_ExportProfileCaption); return; }
                Log.Write("INFO", $"profile exported to {dlg.FileName}");
                MessageBox.Show(this, string.Format(L.Wizard_SavedShare, dlg.FileName), L.Wizard_ExportProfileCaption);
            }
        }

        // ------------------------------------------------------------------------------------------------------------- 7 field of view
        RadioButton fovNone, fovUse;
        FovCard fovCard;

        /// The field of view the games are told: no restriction, or one of the user's profiles (a calibration, the proposal for this headset, values typed by hand). Next waits for a valid choice.
        Control PageFov()
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            p.Controls.Add(H(L.Wizard_FieldOfView));
            // 1.5.2: the restriction and its profiles are the Vision Pro's; another headset runs on its own view (SessionCompiler.FovForHeadsetKind sets a Vision Pro restriction aside)
            var kind = demo ? HeadsetKind.VisionPro : new AppSettings().Kind;
            fovHeadsetOwn = kind == HeadsetKind.Quest || kind == HeadsetKind.Other;
            if (fovHeadsetOwn)
            {
                var own = Ui.Line((kind == HeadsetKind.Quest ? L.Wizard_QuestOwnFov : L.Wizard_HeadsetOwnFov)
                    + L.Wizard_FovRestrictionForAvp);
                own.MaximumSize = new Size(760, 0);
                p.Controls.Add(own);
                fovNone = new RadioButton { Checked = true, Visible = false };
                UpdateFovNext();
                return p;
            }
            var intro = Ui.Line(L.Wizard_FovIntro); Ui.FitWidth(intro, 760, asMaximum: true);
            p.Controls.Add(intro);
            fovNone = new RadioButton { Text = L.Wizard_StockVendorView, AutoSize = true, Margin = new Padding(3, 8, 3, 3), AccessibleName = L.Wizard_NoRestriction };
            fovUse = new RadioButton { Text = L.Wizard_FovRestrictionProfile, AutoSize = true, AccessibleName = L.Wizard_RestrictToProfile };
            p.Controls.Add(fovNone); p.Controls.Add(fovUse);
            fovCard = (demo ? new FovCard(UserFovStore.DemoStore(), new[] { 1.045, 0.800, 0.759, 0.871 }) : new FovCard()); fovCard.Margin = new Padding(22, 6, 0, 0);   // the screenshot state: made-up profiles
            p.Controls.Add(fovCard);
            var cur = new AppSettings();
            var pick = demo ? fovCard.Selected : FindCurrentProfile(cur);   // what is in use now; otherwise the vendor's own view is the default
            if (pick != null) { fovCard.Select(pick.Id); fovUse.Checked = true; } else fovNone.Checked = true;
            fovNone.CheckedChanged += (s, e) => UpdateFovNext();
            fovUse.CheckedChanged += (s, e) => UpdateFovNext();
            fovCard.Changed += () => { if (fovCard.Selected != null || fovCard.TypedValid) fovUse.Checked = true; UpdateFovNext(); };
            UpdateFovNext();
            return p;
        }

        UserFov FindCurrentProfile(AppSettings st)
        {
            if (!st.FovOverride) return null;
            var id = Json.Str(st.Root, "video.fov_profile", "");
            var all = UserFovStore.Load();
            var cur = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
            return all.FirstOrDefault(u => u.Id == id) ?? all.FirstOrDefault(u => Enumerable.Range(0, 4).All(k => Math.Abs(u.Tan[k] - cur[k]) < 0.006));
        }

        /// Next is greyed until the choice is valid: no restriction always is, a profile needs one selected (or four usable values typed).
        bool fovHeadsetOwn;   // the FoV page of a Quest or another headset: nothing to choose (its own view)
        void UpdateFovNext() { if (step == 7) next.Enabled = fovHeadsetOwn || fovNone.Checked || (fovUse != null && fovUse.Checked && fovCard != null && (fovCard.Selected != null || fovCard.TypedValid)); }

        /// Writes the choice where the streamer reads it (a copy of the profile, UserFovStore.Apply), or switches the restriction off.
        void ApplyFovChoice()
        {
            try
            {
                if (fovHeadsetOwn) { Log.Write("INFO", "wizard: the headset's own field of view (no restriction for this headset)"); return; }   // a Vision Pro restriction stays set aside, kept for it
                if (fovNone != null && fovNone.Checked) { settings.Change(st => Json.Remove(st.Root, "video.fov_override")); Log.Write("INFO", "wizard: no field of view restriction"); }
                else if (fovCard != null)
                {
                    var u = fovCard.Selected ?? fovCard.AddTypedNow();
                    if (u == null) return;
                    var box = AppSettings.ReadClientFov(); var made = string.IsNullOrEmpty(hs?.DisplayName) ? settings.HeadsetName : hs.DisplayName;
                    settings.Change(st => UserFovStore.Apply(u, st, box, made));
                    Log.Write("INFO", $"wizard: field of view '{u.Name}' ({string.Join(" / ", u.Tan.Select(v => v.ToString("0.00", CultureInfo.InvariantCulture)))}), needs a streamer start");
                }
            }
            catch (Exception e) { Log.Write("WARN", "wizard: field of view not saved: " + e.Message); }
        }

        bool SaveConfig()
        {
            if (settingsPanel == null) return false;
            if (!settingsPanel.Save(out var err)) { MessageBox.Show(this, err, Text); return false; }
            if (autoconfig) HmdProfiles.ApplySessionOverrides(profile);
            var r = ctx?.R;
            if (autoconfig && r != null && r.FgRan && r.FgSynthesis == "neural")
            {
                // neural stays the synthesis only where the scene test's frame generation part held the rate with it; otherwise edge (Advanced to change)
                var synthesis = r.FgHolds ? "neural" : "edge";
                Log.Write("INFO", $"wizard: frame generation synthesis {synthesis} (scene test x2: {r.FgStreamFps:0.0} of {ctxFps:0} fps streamed, neural {r.FgNeuralMs:0.0} ms a run)");
                try { settings.Change(st => st.FrameGenSynthesis = synthesis); } catch (Exception e) { Log.Write("WARN", "wizard: frame generation synthesis not saved: " + e.Message); }
            }
            ApplyChromaChoice();   // the profile's overrides carry passthrough off (the Vision Pro's): the user's answer comes last
            return true;
        }

        void AutoDrive()
        {
            if (step == 5) { var t = new System.Windows.Forms.Timer { Interval = 600 }; t.Tick += (s, e) => { t.Stop(); GoNext(); }; t.Start(); }
            else if (step == 6) { var t = new System.Windows.Forms.Timer { Interval = 600 }; t.Tick += (s, e) => { t.Stop(); GoNext(); }; t.Start(); }
            else if (step == 7)
            {
                var t = new System.Windows.Forms.Timer { Interval = 600 };
                t.Tick += (s, e) => { t.Stop(); ApplyFovChoice(); WriteReport(); Close(); };
                t.Start();
            }
            else if (step == 0) { WriteReport(); Close(); }
        }

        void WriteReport()
        {
            var path = Arg("--report");
            if (path == null) return;
            var r = ctx?.R ?? new Results();
            var d = new Dictionary<string, object>
            {
                ["handshake"] = new Dictionary<string, object> { ["display_name"] = hs.DisplayName, ["hostname"] = hs.Hostname, ["panel"] = new object[] { hs.PanelW, hs.PanelH }, ["rates"] = hs.Rates.Cast<object>().ToArray(), ["foveation"] = hs.Foveation, ["gamma"] = hs.Gamma, ["from_headset"] = hs.FromHeadset },
                ["results"] = new Dictionary<string, object>
                {
                    ["gpu"] = r.GpuName, ["neural_supported"] = SystemCheck.NeuralSupported, ["encode_p50"] = r.EncodeP50, ["encode_p95"] = r.EncodeP95, ["budget_ms"] = r.BudgetMs, ["encode_fits"] = r.EncodeFits, ["enc_size"] = new object[] { r.EncW, r.EncH },
                    ["quality"] = r.QualityLabel, ["clean_mbps"] = r.CleanMbps, ["loss_per_s"] = r.LossPerS, ["total_ms"] = r.TotalMs, ["network_ms"] = r.NetworkMs, ["decode_ms"] = r.DecodeMs, ["displayed_fps"] = r.DisplayedFps, ["audio"] = r.AudioNoteEn ?? r.AudioNote,
                    ["fg"] = !r.FgRan ? null : new Dictionary<string, object> { ["synthesis"] = r.FgSynthesis, ["holds"] = r.FgHolds, ["stream_fps"] = r.FgStreamFps, ["app_fps"] = r.FgAppFps,
                        ["displayed_fps"] = r.FgDisplayedFps, ["total_ms"] = r.FgTotalMs, ["neural_ms"] = r.FgNeuralMs, ["neural_failures"] = r.FgNeuralFailures, ["written"] = settings.FrameGenSynthesis },
                },
                ["tests"] = (steps ?? new List<TestStep>()).Select(x => (object)new Dictionary<string, object> { ["name"] = x.NameEn ?? x.Name, ["state"] = x.State.ToString(), ["note"] = x.NoteEn ?? x.Note }).ToArray(),
                ["proposal"] = proposal == null ? null : new Dictionary<string, object>
                {
                    ["eye"] = new object[] { proposal.EyeW, proposal.EyeH }, ["fps"] = proposal.Fps, ["bitrate_mbps"] = proposal.BitrateMbps, ["foveated"] = proposal.Foveated,
                    ["why_resolution"] = proposal.Why("resolution"), ["why_bitrate"] = proposal.Why("bitrate"), ["why_fps"] = proposal.Why("fps"),
                },
            };
            try { Json.Save(path, d); } catch (Exception e) { Log.Write("ERROR", "report: " + e.Message); }
        }

        // ------------------------------------------------------------------------------------------------------------- demo data (screenshots, no headset)
        void LoadDemo()
        {
            hs = new Handshake
            {
                FromHeadset = true, DisplayName = "Apple Vision Pro", Hostname = "1234.client.alvr", Ip = "192.168.1.50", PanelW = 3552, PanelH = 3200,
                Rates = new List<double> { 90, 96, 100 }, MicRate = 48000, Gamma = 1.0,
            };
            if (Arg("--demo-headset") == "quest3")
                hs = new Handshake { FromHeadset = true, DisplayName = "Oculus Quest3", Hostname = "quest3.client", Ip = "192.168.1.30", PanelW = 2064, PanelH = 2208, Rates = new List<double> { 72, 80, 90, 120 }, MicRate = 48000, EncAv1 = true, Gamma = 2.2 };
            chosenHost = hs.Hostname; chosenIp = hs.Ip; chosenName = hs.DisplayName; ctxFps = hs.Rates.Contains(90) ? 90 : hs.Rates.Max();
            ctx = new TestContext { HS = hs, Check = check, HeadsetAvailable = true };
            ctx.R = new Results
            {
                GpuName = "NVIDIA GeForce RTX 5090", GpuArch = "Blackwell", Driver = "617.42", VramMb = 32768, EncodeP50 = 3.1, EncodeP95 = 3.6, BudgetMs = 11.1, EncodeFits = true, Engines = 3, EncW = 4224, EncH = 1664,
                CleanMbps = 270, LossPerS = 0.02, TotalMs = 52, NetworkMs = 9.5, DecodeMs = 6.2, EncoderMs = 4.1, DecoderQueueMs = 8, VsyncQueueMs = 10, DisplayedFps = 89,
            };
            proposal = Proposal.Build(hs, ctx.R, 90);
            autoconfig = true; hsReal = true;
        }

        List<TestStep> DemoSteps()
        {
            var l = new List<TestStep>();
            var states = new[] { (TestState.Passed, L.Wizard_DemoGpu), (TestState.Passed, L.Wizard_DemoEncoded),
                (TestState.Passed, L.Wizard_DemoQuality), (TestState.Passed, L.Wizard_DemoNetwork),
                (TestState.Warning, L.Wizard_DemoScene),
                (TestState.Passed, L.Wizard_DemoSplit), (TestState.Running, "") };
            var names = new[] { L.Wizard_TestSystemCheck, L.Wizard_TestEncoderSpeed, L.Wizard_TestQualityBenchmark, L.Wizard_TestNetwork,
                L.Wizard_TestScene, L.Wizard_TestSplitEncoding, L.Wizard_TestAudioOutput };
            for (int i = 0; i < names.Length; i++) l.Add(new TestStep { Name = names[i], State = states[i].Item1, Note = states[i].Item2 });
            return l;
        }
    }

    /// The wizard's chroma-key step, for every headset (the Vision Pro too: the AirFrameXR client handles the key colour; the stock App Store app has a fixed key colour and range
    /// that the streamer cannot change): transparent background yes or no, with the recommended colour. The answer is applied through Chroma.Apply.
    public class ChromaStepForm : DpiForm
    {
        public bool Transparent => yes.Checked;
        public string Rgb => $"{pick.BackColor.R:x2}{pick.BackColor.G:x2}{pick.BackColor.B:x2}";
        readonly RadioButton yes = new RadioButton { Text = L.Wizard_ChromaYes, AutoSize = true, Checked = true };
        readonly RadioButton no = new RadioButton { Text = L.Wizard_ChromaNo, AutoSize = true };
        readonly Button pick = new Button { Width = 90, Height = 24, FlatStyle = FlatStyle.Flat };
        public ChromaStepForm()
        {
            Text = L.Wizard_TitlePassthrough;
            AutoScaleDimensions = new SizeF(96F, 96F);
            AutoScaleMode = AutoScaleMode.Dpi;
            Font = Ui.Body; Icon = Ui.AppIcon();
            FormBorderStyle = FormBorderStyle.FixedDialog; MaximizeBox = false; MinimizeBox = false; StartPosition = FormStartPosition.CenterParent;
            BackColor = Color.White;
            var col = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Padding = new Padding(14) };
            col.Controls.Add(new Label { Text = L.Wizard_TransparentBackground, AutoSize = true, Font = Ui.Big });
            col.Controls.Add(new Label { Text = L.Wizard_ChromaExplain1 +
                L.Wizard_ChromaExplain2,
                AutoSize = true, MaximumSize = new Size(560, 0), Margin = new Padding(3, 6, 3, 6) });
            yes.Margin = new Padding(3, 6, 3, 3); no.Margin = new Padding(3);
            col.Controls.Add(yes);
            var colour = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(22, 0, 0, 4) };
            colour.Controls.Add(new Label { Text = L.Wizard_KeyColour, AutoSize = true, Margin = new Padding(0, 6, 8, 0) });
            SetColour(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            pick.Click += (s, e) => { using (var cd = new ColorDialog { Color = pick.BackColor, FullOpen = true }) if (cd.ShowDialog(this) == DialogResult.OK) SetColour(cd.Color); };
            var reset = new Button { Text = L.Wizard_RecommendedGreen, AutoSize = true };
            reset.Click += (s, e) => SetColour(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            colour.Controls.Add(pick); colour.Controls.Add(reset);
            col.Controls.Add(colour);
            col.Controls.Add(no);
            yes.CheckedChanged += (s, e) => colour.Enabled = yes.Checked;
            var row = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 8, 0, 0) };
            var go = new Button { Text = L.Wizard_Continue, AutoSize = true, DialogResult = DialogResult.OK, Font = Ui.Bold, MinimumSize = new Size(100, 30) };
            row.Controls.Add(go);
            col.Controls.Add(row);
            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            col.Dock = DockStyle.None; col.Location = Point.Empty;
            scroller.Controls.Add(col);
            Controls.Add(scroller);
            Ui.AutoFitWindow(this, null, col);
            AcceptButton = go;
        }
        void SetColour(Color c) { pick.BackColor = c; pick.Text = $"#{c.R:X2}{c.G:X2}{c.B:X2}"; pick.ForeColor = c.GetBrightness() > 0.5 ? Color.Black : Color.White; }
    }
}
