// The window helpers of every program: fonts and colours, the header, the layout rules (sizes from content, 96-dpi design values), screenshots for the UI harness (Ui),
// the base form (DpiForm), the mouse wheel filter, the tile and the switch.
using System;
using System.Drawing;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public static class Ui
    {
        /// Radio buttons that sit in different containers (one of them next to a badge in its own flow panel) are not one group for Windows Forms: both could be
        /// checked, and the save then took the second one (a foveated choice came back as full frame after a restart). Checking one unchecks the others.
        public static void Exclusive(params RadioButton[] group)
        {
            foreach (var r in group)
            {
                var me = r;
                me.CheckedChanged += (s, e) => { if (me.Checked) foreach (var o in group) if (o != me) o.Checked = false; };
            }
        }
        /// Test harness only (uitest.exe): no message box of the windows' own accord (TellUnreadable).
        public static bool Quiet;

        /// A settings file that could not be read (a typing mistake after a hand edit) is said once, by the first window that opens after it happened, and by the
        /// streamer when its reload meets one: the programs continue from the defaults, and the file is kept aside before it is written again (Json.Load, Json.Save).
        public static void TellUnreadable(IWin32Window owner)
        {
            var bad = Json.TakeUnreadable();
            if (bad.Count == 0 || Quiet || ScreenshotPath() != null) return;
            MessageBox.Show(owner, UnreadableText(bad), "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Warning);
        }

        /// what TellUnreadable says for these (path, why) pairs
        public static string UnreadableText(System.Collections.Generic.List<System.Collections.Generic.KeyValuePair<string, string>> bad)
        {
            string name(string path) => "config\\" + System.IO.Path.GetFileName(path);
            var kept = "Nothing is lost: the file stays as it is until a setting is saved, and it is then kept next to the new one with .bad-<date>-<time> added to its name. " +
                       "To get your settings back, close AirFrameXR, repair the file (or that copy, renamed back) and start again.";
            if (bad.Count == 1)
                return $"{name(bad[0].Key)} could not be read, so AirFrameXR continues from the defaults for what it held.\n\n{bad[0].Value}\n\n{kept}";
            return "These settings files could not be read, so AirFrameXR continues from the defaults for what they held:\n\n" +
                   string.Join("\n", bad.Select(b => name(b.Key) + ": " + b.Value)) + "\n\n" + kept.Replace("the file stays", "each file stays");
        }

        /// Test harness only (uitest.exe): pretend the display is this many dpi. 0 = the real one.
        public static int DpiOverride;
        /// Test harness only: the pretend work area (device pixels) the window-fitting code uses instead of the real screen's.
        public static Rectangle? WorkAreaOverride;
        public static Rectangle WorkArea(Control c) => WorkAreaOverride ?? Screen.FromControl(c).WorkingArea;
        static readonly System.Runtime.CompilerServices.ConditionalWeakTable<Form, Action> refits = new System.Runtime.CompilerServices.ConditionalWeakTable<Form, Action>();
        /// Test harness: runs a window's own fitting code again (after the pretend scale and work area changed).
        public static void Refit(Form f) { if (refits.TryGetValue(f, out var a)) a(); }

        /// A window with a fixed design size (a wizard, a list window): never bigger than the work area, its minimum size too. Sizes set in code are
        /// design values at 96 dpi (the framework scales them at load).
        public static void FitToWorkArea(Form f)
        {
            bool placed = false;
            Action fit = () =>
            {
                var wa = WorkArea(f);
                f.MinimumSize = new Size(Math.Min(f.MinimumSize.Width, wa.Width), Math.Min(f.MinimumSize.Height, wa.Height));
                f.Size = new Size(Math.Min(f.Width, wa.Width), Math.Min(f.Height, wa.Height));
                // the size was set after CenterScreen placed the window: centre it again (once), and keep it inside the work area
                int x = f.Left, y = f.Top;
                if (!placed) { placed = true; if (f.StartPosition == FormStartPosition.CenterScreen) { x = wa.Left + (wa.Width - f.Width) / 2; y = wa.Top + (wa.Height - f.Height) / 2; } }
                f.Location = new Point(Math.Max(wa.Left, Math.Min(x, wa.Right - f.Width)), Math.Max(wa.Top, Math.Min(y, wa.Bottom - f.Height)));
            };
            f.Load += (s, e) => fit();
            refits.Remove(f); refits.Add(f, fit);
        }

        /// A window exactly as big as its content: the header (docked at the top) plus the body, which sits in a scrolling host. When that is more
        /// than the work area allows (1080p at 150 %, a long message) the window stops at the work area and the body scrolls instead of being cut.
        ///
        /// refitOnChange false (the streamer): the window is sized at load and by Ui.Refit only, so a notice appearing or a number getting longer never moves or resizes it.
        /// `measure` (optional) gets the sizing action and runs it with the window's fullest content showing, so the fixed size has room for everything that can appear.
        public static void AutoFitWindow(Form f, Control header, Control body, bool refitOnChange = true, Action<Action> measure = null)
        {
            if (body is Panel bp) bp.AutoSizeMode = AutoSizeMode.GrowAndShrink;   // the default GrowOnly keeps the size the framework scaled it to: empty space below the content
            bool placed = false;
            Action size = () =>
            {
                var wa = WorkArea(f);
                var chrome = new Size(f.Width - f.ClientSize.Width, f.Height - f.ClientSize.Height);
                var bs = body.PreferredSize;
                body.PerformLayout();
                int cw = Math.Max(Math.Max(bs.Width, body.Width) + 4, header != null ? header.PreferredSize.Width : 0), ch = (header != null ? header.Height : 0) + body.Height + 2;   // the body is AutoSize: its real height after a layout is the content
                int maxW = wa.Width - chrome.Width, maxH = wa.Height - chrome.Height;
                if (ch > maxH) { ch = maxH; cw += SystemInformation.VerticalScrollBarWidth; }
                if (cw > maxW) { cw = maxW; ch = Math.Min(maxH, ch + SystemInformation.HorizontalScrollBarHeight); }
                f.ClientSize = new Size(cw, ch);
                // CenterScreen centred the window at its design size, before this fit made it bigger: centre it once now, later fits only keep it on screen
                int x = f.Left, y = f.Top;
                if (!placed)
                {
                    placed = true;
                    var around = f.StartPosition == FormStartPosition.CenterParent && f.Owner != null ? f.Owner.Bounds : (f.StartPosition == FormStartPosition.CenterScreen ? wa : Rectangle.Empty);
                    if (around != Rectangle.Empty) { x = around.Left + (around.Width - f.Width) / 2; y = around.Top + (around.Height - f.Height) / 2; }
                }
                f.Location = new Point(Math.Max(wa.Left, Math.Min(x, wa.Right - f.Width)), Math.Max(wa.Top, Math.Min(y, wa.Bottom - f.Height)));
            };
            Action fit = measure == null ? size : () => measure(size);
            f.Load += (s, e) => fit();
            if (refitOnChange) body.SizeChanged += (s, e) => { if (f.IsHandleCreated) fit(); };
            refits.Remove(f); refits.Add(f, fit);
        }
        /// A size designed at 96 dpi, in pixels at the control's monitor dpi (for what the framework does not scale itself: list columns). The test
        /// harness overrides the dpi.
        public static int Px(Control c, int designPx) => (int)Math.Round(designPx * (DpiOverride > 0 ? DpiOverride : c.DeviceDpi) / 96.0);
        /// The reverse: pixels measured on screen (a width taken from a parent) as design units, for controls that LateScale will scale up.
        public static int Design(Control c, int px) => (int)Math.Round(px * 96.0 / c.DeviceDpi);
        /// A details-view column whose width is a 96-dpi design value (a starting width: FitColumns sizes the columns from their content).
        public static void Col(ListView lv, string header, int designPx) => lv.Columns.Add(header, Px(lv, designPx));

        /// Controls built after the window loaded (a wizard page, a rebuilt pane) are not scaled by the framework: give them the monitor's scale.
        public static T LateScale<T>(T sub, Control owner) where T : Control
        {
            var k = owner.DeviceDpi / 96f;
            if (Math.Abs(k - 1f) > 0.01f) sub.Scale(new SizeF(k, k));
            return sub;
        }

        /// Column widths from what they hold (header and cells), then the widest shrunk so the list never needs sideways scrolling. Fonts and dpi
        /// change what fits, which fixed pixel widths cannot follow. Re-run when the items change; hooked to the list's resize once.
        /// A list that is `designMax` px wide at most, narrower when the page it sits in is (a scrolling page must not need a sideways bar for one list): follows the parent's width.
        public static void FitWidth(Control c, int designMax, bool asMinimum = false, bool asMaximum = false)
        {
            Control Room() { for (var q = c.Parent; q != null; q = q.Parent) if (q is ScrollableControl sc && sc.AutoScroll) return q; return c.Parent; }   // the page that scrolls, not a box that sizes itself to the list
            Control hooked = null;
            void fit()
            {
                var a = Room(); if (a == null || a.ClientSize.Width <= 0) return;
                if (!ReferenceEquals(a, hooked)) { hooked = a; a.SizeChanged += (s, e) => fit(); }
                int room = a.ClientSize.Width - SystemInformation.VerticalScrollBarWidth - c.Margin.Horizontal - (ReferenceEquals(a, c.Parent) ? a.Padding.Horizontal : Px(c, 48)) - 4;
                int w = Math.Max(Px(c, 240), Math.Min(Px(c, designMax), room));
                if (asMinimum) c.MinimumSize = new Size(w, c.MinimumSize.Height); else if (asMaximum) c.MaximumSize = new Size(w, 0); else c.Width = w;   // a box that sizes itself to its text keeps this as its least width
            }
            c.ParentChanged += (s, e) => fit();
            c.HandleCreated += (s, e) => fit();
            c.VisibleChanged += (s, e) => fit();   // a list in a box that opens later (the page it is in is only known then)
            c.ParentChanged += (s, e) => { if (c.Parent != null) c.Parent.ParentChanged += (s2, e2) => fit(); };
            fit();
        }

        public static void FitColumns(ListView lv)
        {
            if (lv.View != View.Details || lv.Columns.Count == 0) return;
            if (!lv.Tag?.Equals("fit-hooked") ?? true) { lv.Tag = "fit-hooked"; lv.SizeChanged += (s, e) => FitColumns(lv); lv.FontChanged += (s, e) => FitColumns(lv); lv.ParentChanged += (s, e) => FitColumns(lv); }   // the font it inherits is only known once it has a parent
            int pad = Px(lv, 16);                                  // the list's own padding around a header or a cell
            int n = lv.Columns.Count;
            var want = new int[n]; var floor = new int[n];
            for (int i = 0; i < n; i++)
            {
                floor[i] = want[i] = TextRenderer.MeasureText(lv.Columns[i].Text, lv.Font).Width + pad;
                foreach (ListViewItem it in lv.Items)
                    if (i < it.SubItems.Count) want[i] = Math.Max(want[i], TextRenderer.MeasureText(it.SubItems[i].Text, lv.Font).Width + pad + (i == 0 ? Px(lv, 6) : 0));
            }
            int avail = lv.ClientSize.Width - 2;
            if (avail > 0)
                while (want.Sum() > avail)
                {
                    int widest = 0;
                    for (int i = 1; i < n; i++) if (want[i] - floor[i] > want[widest] - floor[widest]) widest = i;
                    int cut = Math.Min(want.Sum() - avail, want[widest] - floor[widest]);
                    if (cut <= 0) break;                           // only headers left: sideways scrolling is all that remains
                    want[widest] -= cut;
                }
            lv.BeginUpdate();
            for (int i = 0; i < n; i++) if (lv.Columns[i].Width != want[i]) lv.Columns[i].Width = want[i];
            lv.EndUpdate();
        }
        // the system message font (Segoe UI on Windows 10/11, whatever the user chose), a little larger than a dialog's: one family across the OS
        static readonly FontFamily Family = SystemFonts.MessageBoxFont.FontFamily;
        public static readonly Font Body = new Font(Family, 9.5f);
        public static readonly Font Bold = new Font(Family, 9.5f, FontStyle.Bold);
        public static readonly Font Big = new Font(Family, 11f, FontStyle.Bold);
        public static readonly Color Accent = Color.FromArgb(0x1E, 0x6B, 0xF0);
        /// 2.0's window: the thin lines between its parts, the section titles, the footer's grey
        public static readonly Color Rule = Color.FromArgb(0xDB, 0xDE, 0xE3), SectionBlue = Color.FromArgb(0x00, 0x52, 0xAD), FooterGrey = Color.FromArgb(0xF6, 0xF7, 0xF9);
        public static readonly Font SectionFont = new Font(Family, 12f, FontStyle.Bold);

        /// A thin horizontal line across its column (a table or a top-down flow: anchored left and right, it takes the column's width).
        public static Control HRule(int above = 8, int below = 8) => new Panel { Height = 1, BackColor = Rule, Anchor = AnchorStyles.Left | AnchorStyles.Right, Margin = new Padding(0, above, 0, below), TabStop = false };
        /// A thin vertical line between two parts of a row (anchored top and bottom: as tall as the row).
        public static Control VRule(int side = 14) => new Panel { Width = 1, BackColor = Rule, Anchor = AnchorStyles.Top | AnchorStyles.Bottom, Margin = new Padding(side, 4, side, 4), MinimumSize = new Size(1, 20), TabStop = false };
        /// A section title of the window's pages: blue, bold, a little larger than the text.
        public static Label Section(string title) => new Label { Text = title, AutoSize = true, Font = SectionFont, ForeColor = SectionBlue, Margin = new Padding(3, 4, 3, 6) };

        public static Image Resource(string name)
        {
            using (var s = typeof(Ui).Assembly.GetManifestResourceStream(name)) return s == null ? null : Image.FromStream(s);
        }

        public static Icon AppIcon() { try { return Icon.ExtractAssociatedIcon(Application.ExecutablePath); } catch { return null; } }

        /// A short header (small logo and the window's name with the version) for windows that must fit a laptop screen.
        public static Control CompactHeader(string subtitle)
        {
            var p = new FlowLayoutPanel { Dock = DockStyle.Top, AutoSize = true, BackColor = Color.White, Padding = new Padding(12, 6, 12, 2), WrapContents = false };
            var logo = Resource("logo_640.png");
            if (logo != null) p.Controls.Add(new PictureBox { Image = logo, SizeMode = PictureBoxSizeMode.Zoom, Width = 180, Height = 76, Margin = new Padding(0) });
            var col = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, AutoSize = true, WrapContents = false, Margin = new Padding(16, 26, 0, 0) };   // centred against the logo
            col.Controls.Add(new Label { Text = subtitle.Length > 0 ? $"{subtitle}   \u00B7   version {Version.Text}" : Version.Text, AutoSize = true, Font = Body, ForeColor = Color.DimGray });
            p.Controls.Add(col);
            return p;
        }

        /// Testing aid: `--screenshot <png>` renders the window into a file once it is shown, then closes it.
        public static string ScreenshotPath()
        {
            var a = Environment.GetCommandLineArgs();
            for (int i = 1; i + 1 < a.Length; i++) if (a[i] == "--screenshot") return a[i + 1];
            return null;
        }

        public static void ScreenshotWhenShown(Form f, int delayMs, Action before = null, string suffix = "")
        {
            var path = ScreenshotPath();
            if (path == null) return;
            path += suffix;
            var t = new System.Windows.Forms.Timer { Interval = delayMs };
            t.Tick += (s, e) =>
            {
                t.Stop();
                before?.Invoke();
                using (var bmp = new Bitmap(f.Width, f.Height))
                {
                    f.DrawToBitmap(bmp, new Rectangle(0, 0, f.Width, f.Height));
                    bmp.Save(path, System.Drawing.Imaging.ImageFormat.Png);
                }
                f.Close();
            };
            f.Shown += (s, e) => t.Start();
        }

        /// A collapsed section: a flat "> title" button that shows or hides its content. For what most people never need (progressive disclosure).
        public static Control Expander(string title, Control content, bool open = false, Action onToggle = null)
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 4, 0, 0) };
            var b = new Button { FlatStyle = FlatStyle.Flat, AutoSize = true, TextAlign = ContentAlignment.MiddleLeft, Font = Bold, Cursor = Cursors.Hand, Margin = new Padding(0), BackColor = Color.Transparent, TabStop = true, AccessibleName = title };
            b.FlatAppearance.BorderSize = 0; b.FlatAppearance.MouseOverBackColor = Color.FromArgb(0xE6, 0xEA, 0xF2);
            Action paint = () => { b.Text = (content.Visible ? "\u25BE  " : "\u25B8  ") + title; };
            content.Visible = open; paint();
            b.Click += (s, e) => { content.Visible = !content.Visible; paint(); onToggle?.Invoke(); };
            p.Controls.Add(b); p.Controls.Add(content);
            return p;
        }

        /// A statistics tile: small title, a big value, a one-line note. Sizes from its text (no fixed width), so it follows the display scale.
        /// The name of a frame generation rate everywhere in the UI: the multiplier of the game's frames (the settings keep third | half, the share the game renders;
        /// a game record of an older version may still say two_thirds: x1.5).
        public static string FgName(string level) => level == "third" ? "x3" : level == "half" ? "x2" : level == "two_thirds" ? "x1.5" : level;
        public static Tile MakeTile(string title, string value = "-", string note = "", Color? color = null) { var t = new Tile(title, value, note); if (color != null) t.Set(value, note, color); return t; }

        /// A small coloured tag next to a label (instead of a suffix in its text).
        public static Label Badge(string text) => new Label { Text = text, AutoSize = true, ForeColor = Color.DarkOrange, Font = new Font(Body.FontFamily, 8.5f, FontStyle.Bold), Margin = new Padding(0, 6, 3, 0) };

        public static Label Line(string text, Font f = null) =>
            new Label { Text = text, AutoSize = true, Font = f ?? Body, Margin = new Padding(3, 3, 3, 3), MaximumSize = new Size(760, 0) }; // long lines wrap (narrower than the page: it may also have a scroll bar)
    }

    public class DpiForm : Form
    {
        public DpiForm()
        {
            QuietWheel.Install();
            AutoScaleDimensions = new SizeF(96F, 96F);
            AutoScaleMode = AutoScaleMode.Dpi;
            SuspendLayout();
        }
        protected override void OnLoad(EventArgs e)
        {
            ResumeLayout(false);
            PerformLayout();
            base.OnLoad(e);
        }
        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            try { BeginInvoke((Action)(() => { if (!IsDisposed) Ui.TellUnreadable(this); })); } catch { }   // once the window is drawn
        }
    }

    /// Every window of the GUI: the designer pattern WinForms' own scaling needs. Built suspended with AutoScaleMode.Dpi (design values at 96 dpi), laid out once
    /// at load, where the framework scales the form, its docked panels and every control that is already in it to the monitor's dpi. Controls created later
    /// (a wizard page) are not scaled by it: Ui.LateScale. With bin\*.config (PerMonitorV2) it follows the window from monitor to monitor.
    /// A mouse wheel over a number box or a slider that does not have the focus scrolls the page instead of changing the value (a value was changed by a scroll that merely passed over it: the game fps
    /// lock of a user's session, 2026-11-07). Installed once per process, by the first window.
    public class QuietWheel : IMessageFilter
    {
        const int WM_MOUSEWHEEL = 0x020A;
        static bool installed;
        [System.Runtime.InteropServices.DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr hWnd, int msg, IntPtr wParam, IntPtr lParam);
        public static void Install() { if (installed) return; installed = true; Application.AddMessageFilter(new QuietWheel()); }
        public bool PreFilterMessage(ref Message m)
        {
            if (m.Msg != WM_MOUSEWHEEL) return false;
            var c = Control.FromHandle(m.HWnd) ?? Control.FromChildHandle(m.HWnd);
            while (c != null && !(c is NumericUpDown) && !(c is TrackBar)) c = c.Parent;
            if (c == null || c.ContainsFocus) return false;   // not a value control, or the user has it in hand
            var p = c.Parent;
            while (p != null && !(p is ScrollableControl sc && sc.AutoScroll)) p = p.Parent;
            if (p != null && p.IsHandleCreated) SendMessage(p.Handle, WM_MOUSEWHEEL, m.WParam, m.LParam);
            return true;
        }
    }

    /// A small round state light in its ForeColor (the Streamer page's headset line: green connected, amber detected, red otherwise).
    public class StatusDot : Control
    {
        public StatusDot()
        {
            SetStyle(ControlStyles.AllPaintingInWmPaint | ControlStyles.OptimizedDoubleBuffer | ControlStyles.UserPaint | ControlStyles.SupportsTransparentBackColor, true);
            BackColor = Color.Transparent; Size = new Size(14, 14); TabStop = false; AccessibleRole = AccessibleRole.Indicator;
        }
        protected override void OnForeColorChanged(EventArgs e) { base.OnForeColorChanged(e); Invalidate(); }
        protected override void OnPaint(PaintEventArgs e)
        {
            e.Graphics.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
            float d = Math.Min(Width, Height) - 2;
            using (var b = new SolidBrush(ForeColor)) e.Graphics.FillEllipse(b, (Width - d) / 2f, (Height - d) / 2f, d, d);
        }
    }

    public class Tile : TableLayoutPanel
    {
        readonly Label value, note, title;
        /// the tile's name (2.0's streamer page calls "Headset shows" just "Headset")
        public string Title { set => title.Text = value; }
        public Tile(string title, string v, string n)
        {
            // design values at 96 dpi: scaled with the window, or by Ui.LateScale when the tile is created after it loaded
            AutoSize = true; ColumnCount = 1; BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9); Padding = new Padding(10, 6, 10, 6); Margin = new Padding(0, 0, 8, 8); MinimumSize = new Size(110, 0);
            this.title = new Label { Text = title, AutoSize = true, ForeColor = Color.DimGray, Font = Ui.Body, Margin = new Padding(0) };
            Controls.Add(this.title);
            value = new Label { Text = v, AutoSize = true, Font = new Font("Segoe UI", 15f, FontStyle.Bold), Margin = new Padding(0) };
            note = new Label { Text = n, AutoSize = true, ForeColor = Color.DimGray, Font = new Font("Segoe UI", 8.5f), Margin = new Padding(0) };
            Controls.Add(value); Controls.Add(note);
        }
        static readonly ToolTip tip = new ToolTip { AutoPopDelay = 20000, InitialDelay = 300 };
        /// 2.0's streamer page: no box, the number larger (the three numbers are what the page is read for), the title and the note as before.
        public Tile Flat()
        {
            BackColor = Color.White; Padding = new Padding(4, 0, 4, 0); Margin = new Padding(0); MinimumSize = new Size(150, 0);
            value.Font = new Font("Segoe UI", 20f, FontStyle.Bold); note.Font = new Font("Segoe UI", 9f);
            return this;
        }
        /// The Streamer page since 2.0.1 (owner 2026-12-05: the page's height used, the prototype's sizes): Flat, the title and the note larger, the number at 26 pt.
        public Tile Large()
        {
            Flat();
            title.Font = new Font("Segoe UI", 11f); value.Font = new Font("Segoe UI", 26f, FontStyle.Bold); note.Font = new Font("Segoe UI", 10.5f);
            value.Margin = new Padding(0, 0, 0, 2);
            return this;
        }
        public string Value => value.Text;
        public string Note => note.Text;
        public Color ValueColor => value.ForeColor;
        public void Set(string v, string n, Color? color = null, string tooltip = null)
        {
            value.Text = v; note.Text = n; value.ForeColor = color ?? Color.Black;
            foreach (Control c in new Control[] { this, value, note }) tip.SetToolTip(c, tooltip);
        }
    }

    /// An iOS-style toggle: a pill whose knob slides, green when on. Click or Space flips it. For the one setting that should be readable
    /// from across the room (frame generation in the streamer window); the rest of the GUI keeps plain checkboxes.
    public class ToggleSwitch : Control
    {
        bool on;
        float pos;
        readonly System.Windows.Forms.Timer anim = new System.Windows.Forms.Timer { Interval = 15 };
        public event EventHandler CheckedChanged;
        public bool Checked
        {
            get => on;
            set { if (on == value) return; on = value; if (IsHandleCreated && Visible) anim.Start(); else { pos = on ? 1f : 0f; Invalidate(); } ShowState(); CheckedChanged?.Invoke(this, EventArgs.Empty); }
        }
        public ToggleSwitch()
        {
            Size = new Size(54, 30);
            DoubleBuffered = true;
            Cursor = Cursors.Hand;
            TabStop = true;
            anim.Tick += (s, e) =>
            {
                pos = Math.Max(0f, Math.Min(1f, pos + (on ? 0.18f : -0.18f)));
                if (pos <= 0f || pos >= 1f) anim.Stop();
                Invalidate();
            };
        }
        /// Sets the state without the slide (a screenshot, the initial state).
        public void SetCheckedInstant(bool v) { on = v; pos = v ? 1f : 0f; Invalidate(); ShowState(); }
        /// a label beside the switch that says ON or OFF (the Streamer page): kept in step whichever way the state changes
        public Label StateLabel { get => stateLabel; set { stateLabel = value; ShowState(); } }
        Label stateLabel;
        void ShowState() { if (stateLabel != null) stateLabel.Text = on ? "ON" : "OFF"; }
        protected override void OnClick(EventArgs e) { Checked = !Checked; base.OnClick(e); }
        protected override void OnKeyDown(KeyEventArgs e) { if (e.KeyCode == Keys.Space) Checked = !Checked; base.OnKeyDown(e); }
        protected override void OnPaint(PaintEventArgs e)
        {
            var g = e.Graphics;
            g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
            g.Clear(BackColor);
            int h = Height - 2, w = Width - 2;
            var off = Color.FromArgb(0xE9, 0xE9, 0xEB);
            var onC = Color.FromArgb(0x34, 0xC7, 0x59);
            var c = Color.FromArgb((int)(off.R + (onC.R - off.R) * pos), (int)(off.G + (onC.G - off.G) * pos), (int)(off.B + (onC.B - off.B) * pos));
            using (var path = new System.Drawing.Drawing2D.GraphicsPath())
            {
                int r = h;
                path.AddArc(1, 1, r, r, 90, 180);
                path.AddArc(1 + w - r, 1, r, r, 270, 180);
                path.CloseFigure();
                using (var b = new SolidBrush(c)) g.FillPath(b, path);
                if (Focused) using (var p = new Pen(Ui.Accent, 1.5f)) g.DrawPath(p, path);
            }
            int d = h - 4;
            int x = 3 + (int)Math.Round(pos * (w - d - 4));
            using (var sh = new SolidBrush(Color.FromArgb(40, 0, 0, 0))) g.FillEllipse(sh, x, 4, d, d);
            g.FillEllipse(Brushes.White, x, 3, d, d);
        }
        protected override void OnGotFocus(EventArgs e) { Invalidate(); base.OnGotFocus(e); }
        protected override void OnLostFocus(EventArgs e) { Invalidate(); base.OnLostFocus(e); }
    }
}
