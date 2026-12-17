// AirFrameXR.exe (2.0): the one window. A header with the four pages (Streamer, Statistics, Settings, Advanced), a notice bar for what needs the user (a change
// that applies at the next streamer start), the page, and a footer (the GPU and the OpenXR runtime, debug logging and the logs). The streamer is a page: its host
// starts with the window and stops with it. The setup wizard, the field-of-view profiles, the calibration, Find headset and the VR guard report are dialogs of this
// window. Until 2.0 these were six programs (the launcher, the tray, streamer.exe, configure.exe, performance.exe, calibrate.exe) and the root's AirFrameXR.exe a stub
// (owner, 2026-12-05: "1 .exe, AirFrameXR.exe becomes this one"; the tray removed as dead weight).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    /// A page of the main window: a control that scales with the window (AutoScaleMode.Inherit: the window's Dpi scaling reaches it once), told when it is first on
    /// screen (Shown, then PageShown every time it comes to the front) and when the window closes (FormClosing). Message boxes take the page's Text as their caption.
    public class Page : UserControl
    {
        public Page() { AutoScaleMode = AutoScaleMode.Inherit; BackColor = Color.White; Font = Ui.Body; Dock = DockStyle.Fill; Margin = Padding.Empty; Text = "AirFrameXR"; }
        public event EventHandler Shown;
        public event FormClosingEventHandler FormClosing;
        bool shownOnce;
        /// each time the page comes to the front; first = the first time (after Shown)
        protected virtual void PageShown(bool first) { }
        internal void RaiseShown(bool visible = true)
        {
            var first = !shownOnce;
            shownOnce = true;
            if (first) Shown?.Invoke(this, EventArgs.Empty);
            if (visible) PageShown(first);
        }
        internal void RaiseClosing(FormClosingEventArgs e) => FormClosing?.Invoke(this, e);
        /// the main window, null when the page is shown alone (uitest)
        public MainForm Main => FindForm() as MainForm;
    }

    /// One entry of the header's navigation: an icon from Windows' own icon font (sharp at every scale, no picture files) and the page's name; the page that is shown is
    /// blue with a line under it. A button for the keyboard and screen readers (a page tab).
    public class NavButton : Button
    {
        static readonly FontFamily IconFamily = FontFamily.Families.FirstOrDefault(f => f.Name == "Segoe Fluent Icons") ?? FontFamily.Families.FirstOrDefault(f => f.Name == "Segoe MDL2 Assets");
        readonly string glyph;
        bool selected, hover;
        public bool Selected { get => selected; set { selected = value; AccessibleDescription = value ? L.Main_Selected : ""; Invalidate(); } }
        public NavButton(string text, string glyph)
        {
            Text = text; this.glyph = glyph; AccessibleName = text; AccessibleRole = AccessibleRole.PageTab;
            FlatStyle = FlatStyle.Flat; FlatAppearance.BorderSize = 0; BackColor = Color.White; Cursor = Cursors.Hand; AutoSize = true; Margin = new Padding(4, 0, 4, 0); TabStop = true;
            SetStyle(ControlStyles.OptimizedDoubleBuffer | ControlStyles.AllPaintingInWmPaint | ControlStyles.UserPaint, true);
        }
        Font IconFont => IconFamily == null ? null : new Font(IconFamily, Font.SizeInPoints * 1.25f, GraphicsUnit.Point);
        public override Size GetPreferredSize(Size proposed)
        {
            var t = TextRenderer.MeasureText(Text, Font);
            int iw = 0;
            using (var f = IconFont) if (f != null) iw = TextRenderer.MeasureText(glyph, f).Width;
            return new Size(Ui.Px(this, 14) + iw + (iw > 0 ? Ui.Px(this, 4) : 0) + t.Width + Ui.Px(this, 14), t.Height + Ui.Px(this, 22));
        }
        protected override void OnMouseEnter(EventArgs e) { hover = true; Invalidate(); base.OnMouseEnter(e); }
        protected override void OnMouseLeave(EventArgs e) { hover = false; Invalidate(); base.OnMouseLeave(e); }
        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.Clear(hover && !selected ? Color.FromArgb(0xF3, 0xF5, 0xF9) : BackColor);
            var col = selected ? Ui.Accent : Color.FromArgb(0x33, 0x36, 0x3B);
            int x = Ui.Px(this, 14);
            var t = TextRenderer.MeasureText(Text, Font);
            int line = Ui.Px(this, 3);
            int midY = (Height - line) / 2;
            using (var f = IconFont)
                if (f != null)
                {
                    var gs = TextRenderer.MeasureText(glyph, f);
                    TextRenderer.DrawText(g, glyph, f, new Point(x, midY - gs.Height / 2 + 1), col, TextFormatFlags.NoPadding);
                    x += gs.Width + Ui.Px(this, 4);
                }
            TextRenderer.DrawText(g, Text, Font, new Point(x, midY - t.Height / 2), col);
            if (selected) using (var b = new SolidBrush(Ui.Accent)) g.FillRectangle(b, Ui.Px(this, 8), Height - line, Width - Ui.Px(this, 16), line);
            if (Focused && ShowFocusCues) ControlPaint.DrawFocusRectangle(g, new Rectangle(2, 2, Width - 4, Height - line - 4));
        }
    }

    public class MainForm : DpiForm, IStreamerControl
    {
        public enum Tab { Streamer, Statistics, Settings, Advanced }
        readonly Dictionary<string, object> check;
        readonly Dictionary<Tab, Page> pages = new Dictionary<Tab, Page>();
        readonly Dictionary<Tab, NavButton> nav = new Dictionary<Tab, NavButton>();
        readonly Panel content = new Panel { Dock = DockStyle.Fill, BackColor = Color.White };
        readonly FlowLayoutPanel notice = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true, WrapContents = true, BackColor = Color.FromArgb(0xFF, 0xF4, 0xCE), Padding = new Padding(16, 6, 16, 6), Visible = false, AccessibleName = L.Main_Notice };
        readonly Label noticeText = new Label { AutoSize = true, Margin = new Padding(0, 6, 12, 0), MaximumSize = new Size(760, 0) };
        readonly Button noticeRestart = new Button { Text = L.Main_RestartTheStreamer, AutoSize = true, Margin = new Padding(0, 0, 8, 0) };
        readonly Button noticeLater = new Button { Text = L.Main_Later, AutoSize = true, Margin = new Padding(0) };
        // 2.0.5 (owner, 2026-12-17): the Settings page's values changed and not saved. Its Save button sits at the end of a long page, so a value typed and left
        // looked applied; the bar is in sight on every page until the change is saved or discarded, then it offers the restart as for any saved change
        readonly Button noticeSave = new Button { Text = L.Configure_SaveSettings, AutoSize = true, Font = Ui.Bold, Margin = new Padding(0, 0, 8, 0), Visible = false };
        readonly Button noticeDiscard = new Button { Text = L.Main_Discard, AutoSize = true, Margin = new Padding(0), Visible = false };
        bool settingsUnsaved;
        readonly Timer noticeTimer = new Timer { Interval = 1000 };
        readonly List<string[]> pending = new List<string[]>();   // { as shown, in English (the log, the duplicate test) }
        readonly bool firstRun;
        Tab current = (Tab)(-1);
        public StreamerPage Streamer { get; }
        public SettingsPage Settings => (SettingsPage)pages[Tab.Settings];
        public AdvancedPage Advanced => (AdvancedPage)pages[Tab.Advanced];
        public StatsPage Statistics => (StatsPage)pages[Tab.Statistics];
        Tab start;

        public MainForm(Dictionary<string, object> check, Tab start = Tab.Streamer, bool firstRun = false, bool autoFind = false, string game = null)
        {
            this.check = check; this.start = start; this.firstRun = firstRun;
            Text = "AirFrameXR";
            Icon = Ui.AppIcon();
            StartPosition = FormStartPosition.CenterScreen;
            Font = Ui.Body;
            BackColor = Color.White;
            Width = 1040; Height = 800;   // design values at 96 dpi: scaled at load, then kept inside the work area (a page scrolls when the window is smaller than it)
            MinimumSize = new Size(760, 560);
            Ui.FitToWorkArea(this);

            Streamer = new StreamerPage(check, autoFind);
            pages[Tab.Streamer] = Streamer;
            pages[Tab.Statistics] = new StatsPage(game);
            pages[Tab.Settings] = new SettingsPage(check);
            pages[Tab.Advanced] = new AdvancedPage(Streamer.PictureExtras);
            foreach (var p in pages.Values) { p.Visible = false; content.Controls.Add(p); }

            // header: the logo and the version on the left, the pages on the right, Help at the end
            var header = new TableLayoutPanel { Dock = DockStyle.Top, AutoSize = true, ColumnCount = 4, BackColor = Color.White, Padding = new Padding(12, 6, 12, 0), Margin = new Padding(0) };
            header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize)); header.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
            header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize)); header.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            var brand = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0), Anchor = AnchorStyles.Left };
            var logo = Ui.Resource("logo_640.png");
            if (logo != null) brand.Controls.Add(new PictureBox { Image = logo, SizeMode = PictureBoxSizeMode.Zoom, Width = 172, Height = 60, Margin = new Padding(0), AccessibleName = "AirFrameXR" });
            else brand.Controls.Add(new Label { Text = "AirFrameXR", AutoSize = true, Font = Ui.SectionFont, Margin = new Padding(0, 14, 0, 0) });
            brand.Controls.Add(new Label { Text = Version.Text, AutoSize = true, ForeColor = Color.DimGray, Font = new Font("Segoe UI", 11f), Margin = new Padding(14, 20, 0, 0) });
            header.Controls.Add(brand, 0, 0);
            var navRow = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0), Anchor = AnchorStyles.Bottom | AnchorStyles.Right };
            void Nav(Tab t, string name, string glyph)
            {
                var b = new NavButton(name, glyph) { Font = new Font("Segoe UI", 12f) };   // 2.0.1: the page's sizes (owner 2026-12-05)
                b.Click += (s, e) => Select(t);
                nav[t] = b; navRow.Controls.Add(b);
            }
            // Segoe MDL2 Assets / Segoe Fluent Icons: Play, BarChart (AreaChart), Settings, Equalizer
            Nav(Tab.Streamer, L.Main_Streamer, "");
            Nav(Tab.Statistics, L.Main_Statistics, "");
            Nav(Tab.Settings, L.Main_Settings, "");
            Nav(Tab.Advanced, L.Main_Advanced, "");
            header.Controls.Add(navRow, 2, 0);
            var help = new LinkLabel { Text = L.Main_Help, AutoSize = true, Margin = new Padding(16, 0, 0, 14), Anchor = AnchorStyles.Right | AnchorStyles.Bottom, LinkColor = Color.DimGray, ActiveLinkColor = Ui.Accent };
            help.LinkClicked += (s, e) => { var f = Path.Combine(Paths.Docs, "README.txt"); if (File.Exists(f)) Process.Start(f); else MessageBox.Show(this, L.Main_ReadmeMissing, "AirFrameXR"); };
            header.Controls.Add(help, 3, 0);
            var headerRule = new Panel { Dock = DockStyle.Top, Height = 1, BackColor = Ui.Rule };

            // the notice bar: a saved change that takes effect at the next streamer start (one line, the restart button; greyed while a game has the headset)
            notice.Controls.Add(noticeText); notice.Controls.Add(noticeRestart); notice.Controls.Add(noticeLater); notice.Controls.Add(noticeSave); notice.Controls.Add(noticeDiscard);
            noticeRestart.Click += (s, e) => RestartNow();
            noticeLater.Click += (s, e) => { pending.Clear(); ShowNotice(); };
            noticeSave.Click += (s, e) => NoticeSave();
            noticeDiscard.Click += (s, e) => NoticeDiscard();
            noticeTimer.Tick += (s, e) => ShowNotice();

            // footer: the GPU and the OpenXR runtime on the left, debug logging and the logs on the right (the streamer page's controls: they act on its host)
            var footer = new TableLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, ColumnCount = 2, BackColor = Ui.FooterGrey, Padding = new Padding(14, 6, 14, 6), Margin = new Padding(0) };
            footer.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100)); footer.ColumnStyles.Add(new ColumnStyle(SizeType.AutoSize));
            var left = Streamer.RuntimeLine; left.Anchor = AnchorStyles.Left; left.Margin = new Padding(0, 4, 12, 0); left.MaximumSize = new Size(560, 0);
            footer.Controls.Add(left, 0, 0);
            var right = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0), Anchor = AnchorStyles.Right };
            foreach (var c in Streamer.FooterControls) right.Controls.Add(c);
            footer.Controls.Add(right, 1, 0);
            var footerRule = new Panel { Dock = DockStyle.Bottom, Height = 1, BackColor = Ui.Rule };

            // docking: the last added is docked first (the header at the very top, then its line, then the notice)
            Controls.Add(content);
            Controls.Add(footerRule);
            Controls.Add(footer);
            Controls.Add(notice);
            Controls.Add(headerRule);
            Controls.Add(header);

            StreamerProc.InProcess = this;
            FormClosing += (s, e) => { noticeTimer.Stop(); foreach (var p in pages.Values) p.RaiseClosing(e); StreamerProc.InProcess = null; };
            Front(start);   // in the constructor: the UI matrix renders the window without a message loop (Shown never runs there, nor the host)
            Ui.ScreenshotWhenShown(this, 12000);
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            void Up()
            {
                if (start != Tab.Streamer) Streamer.RaiseShown(false);   // the host starts with the window, whatever page it opens on
                pages[start].RaiseShown();
            }
            // nothing paired yet: the setup wizard first (it needs the headset's port), the streamer after it
            if (firstRun) BeginInvoke((Action)(() => { RunWizard(false); Up(); }));
            else Up();
        }

        protected override void Dispose(bool disposing)
        {
            if (StreamerProc.InProcess == this) StreamerProc.InProcess = null;
            base.Dispose(disposing);
        }

        void Front(Tab t)
        {
            current = t;
            foreach (var kv in pages) kv.Value.Visible = kv.Key == t;
            foreach (var kv in nav) kv.Value.Selected = kv.Key == t;
        }

        /// Brings a page to the front.
        public void Select(Tab t)
        {
            if (t == current) return;
            Front(t);
            pages[t].RaiseShown();
            Log.Write("INFO", "page: " + t);
        }
        public Tab Current => current;

        // ---------------------------------------------------------------- the streamer, for the pages and the dialogs (StreamerProc)
        // a dialog may ask from a worker thread (the calibration closes the streamer off its own thread): the host and the page are this window's thread's
        public bool HostRunning => Streamer.HostRunning;
        public bool GameRunning => Streamer.GameRunning;
        public bool HeadsetConnected => Streamer.HeadsetConnected;
        public DateTime ViewsDeclaredAt => Streamer.ViewsDeclaredAt;
        public void StopHost() { if (InvokeRequired) { Invoke((Action)StopHost); return; } Streamer.StopHost(); ShowNotice(); }
        public void StartHost() { if (InvokeRequired) { Invoke((Action)StartHost); return; } pending.Clear(); ShowNotice(); Streamer.StartHost(); }

        public void NeedsRestart(string what, string whatEn = null)
        {
            if (InvokeRequired) { BeginInvoke((Action)(() => NeedsRestart(what, whatEn))); return; }
            if (!Streamer.HostRunning) return;   // nothing runs: the next start reads it
            var en = whatEn ?? what;
            pending.RemoveAll(x => x[1] == en); pending.Add(new[] { what, en });
            ShowNotice();
        }

        /// The Settings page says whether its values differ from the files (SettingsPage.Dirty): the bar asks for the save first, whatever page is in front.
        public void SettingsUnsaved(bool unsaved)
        {
            if (InvokeRequired) { BeginInvoke((Action)(() => SettingsUnsaved(unsaved))); return; }
            if (unsaved == settingsUnsaved) return;
            settingsUnsaved = unsaved;
            ShowNotice();
        }
        /// the notice bar's Save and Discard (its buttons; uitest's --settings-unsaved-selftest calls them too)
        internal void NoticeSave() => Settings.SaveFromNotice();
        internal void NoticeDiscard() { Settings.Reload(); Log.Write("INFO", "settings: the unsaved changes were discarded"); }
        /// uitest: the bar asks for the save of the Settings page, and what it says
        internal bool NoticeAsksSave => settingsUnsaved;
        internal string NoticeText => noticeText.Text;

        void ShowNotice()
        {
            bool restart = !settingsUnsaved && pending.Count > 0 && Streamer.HostRunning;
            bool show = settingsUnsaved || restart;
            if (settingsUnsaved) noticeText.Text = L.Main_Unsaved;
            else if (restart)
            {
                var what = pending[pending.Count - 1][0] + (pending.Count > 1 ? string.Format(L.Main_AndMore, pending.Count - 1) : "");
                noticeText.Text = Streamer.GameRunning ? string.Format(L.Main_SavedAfterGame, what)
                                                       : string.Format(L.Main_SavedRestart, what);
                noticeRestart.Enabled = !Streamer.GameRunning;
            }
            noticeSave.Visible = noticeDiscard.Visible = settingsUnsaved;
            noticeRestart.Visible = noticeLater.Visible = !settingsUnsaved;
            if (notice.Visible != show) notice.Visible = show;
            if (show && !noticeTimer.Enabled) noticeTimer.Start(); else if (!show) noticeTimer.Stop();
        }

        void RestartNow()
        {
            if (Streamer.GameRunning) return;
            Log.Write("INFO", "restart for: " + string.Join("; ", pending.Select(x => x[1])));
            pending.Clear(); ShowNotice();
            UseWaitCursor = true;
            try { Streamer.RestartHost(); }
            finally { UseWaitCursor = false; }
        }

        /// The setup wizard (diagnose = Check my setup) as a dialog: it runs its own streamer tests, so the host stops for it and starts again after; the pages read
        /// what it saved.
        public void RunWizard(bool diagnose)
        {
            if (Streamer.GameRunning && MessageBox.Show(this, L.Main_GameRunningSetupTests, "AirFrameXR", MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
            var was = Streamer.HostRunning;
            if (was) Streamer.StopHost();
            try
            {
                using (var w = new WizardForm(check, false, diagnose, true)) w.ShowDialog(this);
            }
            catch (Exception e) { Log.Write("ERROR", "wizard: " + e); MessageBox.Show(this, L.Main_WizardFailed + e.Message, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Error); }
            Settings.Reload(); Advanced.Reload();
            pending.Clear(); ShowNotice();
            Streamer.StartHost();
        }

        /// The footer's runtime line again (the Advanced page switched the OpenXR runtime).
        public void RefreshRuntime() => Streamer.RefreshRuntimeLine();

        /// uitest.exe: the page as the matrix renders it.
        public Page PageOf(Tab t) => pages[t];
    }

    static class Program
    {
        const string RunKey = @"Software\Microsoft\Windows\CurrentVersion\Run", TrayRunName = "AirFrameXR tray";

        [STAThread]
        static int Main()
        {
            Log.Component = "gui";
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            var args = Environment.GetCommandLineArgs();
            string Arg(string k) { var i = Array.IndexOf(args, k); return i >= 0 && i + 1 < args.Length ? args[i + 1] : null; }
            Lang.Start(args);   // the window's language (2.0.2): before any window or message
            Log.Write("INFO", $"AirFrameXR.exe {Version.Text} start ({Paths.Dir}){(args.Length > 1 ? " " + string.Join(" ", args.Skip(1)) : "")}");
            // the tools a person or the lab may start alone: the field-of-view profiles, the calibration, the setup wizard unattended (harness/wizard_e2e.py) or directly
            if (args.Contains("--fov")) { Application.Run(new FovManagerForm()); return 0; }
            if (args.Contains("--calibrate")) { Application.Run(new CalibrateForm()); return 0; }
            if (args.Contains("--auto") || args.Contains("--wizard") || args.Contains("--diagnose"))
            {
                var wc = File.Exists(Paths.Host) ? SystemCheck.Run() : null;
                Application.Run(new WizardForm(wc, args.Contains("--demo")));
                return 0;
            }
            bool first;
            using (var one = new System.Threading.Mutex(true, "AirFrameXR_Runtime_Window", out first))
            using (var showEvent = new System.Threading.EventWaitHandle(false, System.Threading.EventResetMode.AutoReset, "AirFrameXR_Show"))
            {
                if (!first) { showEvent.Set(); Log.Write("INFO", "already running: asked the window to show itself"); return 0; }
                RemoveTray();
                Lang.AskOnce(Ui.ScreenshotPath() != null || args.Contains("--test"));   // the first start on a Windows in one of our languages: asked once
                if (!File.Exists(Paths.Host))
                {
                    MessageBox.Show(L.Main_HostNotFound, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Error);
                    return 1;
                }
                var check = SystemCheck.Run();
                if (check == null || !(check.TryGetValue("ok", out var ok) && ok is bool b && b))
                {
                    var why = check != null && check.TryGetValue("reason", out var r) ? r as string : LE.Main_SystemCheckFailed;
                    var whyShown = check != null && check.ContainsKey("reason") ? why : L.Main_SystemCheckFailed;   // the log keeps the English
                    Log.Write("ERROR", "refusing to start: " + why);
                    MessageBox.Show(L.Main_CannotRunOnPc + whyShown + L.Main_NeedsNvidia, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Error);
                    return 1;
                }
                var testing = Ui.ScreenshotPath() != null || args.Contains("--test");   // --test: no prompts (harness)
                if (!OpenXr.IsOurs() && !testing)
                {
                    var cur = OpenXr.ActiveRuntime();
                    var q = MessageBox.Show(string.Format(L.Main_NotTheRuntime, (cur.Length > 0 ? cur : L.Main_None)) +
                                            L.Main_RegisterNow,
                                            "AirFrameXR", MessageBoxButtons.YesNo, MessageBoxIcon.Question);
                    if (q == DialogResult.Yes && !OpenXr.Register(null))
                        MessageBox.Show(L.Main_RegistrationFailed, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Warning);
                }
                if (!testing) Ui.TellUnreadable(null);   // a session file that could not be read comes before "no headset is paired", which it causes
                var paired = Session.Headset(Session.Load()) != null;
                var tab = MainForm.Tab.Streamer;
                switch (Arg("--page")) { case "statistics": tab = MainForm.Tab.Statistics; break; case "settings": tab = MainForm.Tab.Settings; break; case "advanced": tab = MainForm.Tab.Advanced; break; }
                var f = new MainForm(check, tab, !paired && !testing, args.Contains("--find-auto"), Arg("--game"));
                var waiter = new System.Threading.Thread(() =>
                {
                    // a second start brings this window to the front; the handle is disposed when the window has closed: the wait then ends quietly
                    while (true)
                    {
                        try { if (!showEvent.WaitOne()) return; } catch { return; }
                        try { f.BeginInvoke((Action)(() => { if (f.WindowState == FormWindowState.Minimized) f.WindowState = FormWindowState.Normal; f.Activate(); f.BringToFront(); })); } catch { return; }
                    }
                }) { IsBackground = true };
                waiter.Start();
                try { Application.Run(f); }
                catch (Exception e) { Log.Write("ERROR", "AirFrameXR.exe failed: " + e); throw; }
                return 0;
            }
        }

        /// The tray was removed in 2.0 (owner, 2026-12-05): its per-user sign-in entry would start a program that is no longer there.
        static void RemoveTray()
        {
            try
            {
                using (var k = Microsoft.Win32.Registry.CurrentUser.OpenSubKey(RunKey, true))
                    if (k?.GetValue(TrayRunName) != null) { k.DeleteValue(TrayRunName, false); Log.Write("INFO", "removed the tray's Windows sign-in entry (the tray is gone since 2.0)"); }
            }
            catch (Exception e) { Log.Write("WARN", "the tray's sign-in entry could not be removed: " + e.Message); }
        }
    }
}
