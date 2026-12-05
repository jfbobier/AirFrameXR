// The Advanced page of AirFrameXR.exe (until 2.0 configure.exe --switches, a window of its own). The few switches beyond the Settings page a user may need (the field
// of view the games are told, the game fps lock, the generated-frame synthesis, the compatibility mode), each with the moment its change takes effect (live in the
// running streamer or at the next streamer start: the window's notice bar then offers the restart) and its value read back from the file; the streamer page's rarer
// picture settings; and the runtimes the games use (the OpenXR runtime, OpenXR layers, OpenComposite for OpenVR games: the launcher's switches until 2.0).
// Everything applies when changed; a switch at its default is removed from config\airframexr.json.
// Left the window in 2.0 (owner, 2026-12-05, "user switches only"): the latency and pacing switches (phase lock, running start, intake gate, the frame-start gate) and
// the QP map, whose defaults were measured and suit every game tested (with Full frame the map off was the retired no-foveation mode), and the keep-panel-size switch,
// which acted only under the "bitrate" stream sharpness no window offers. Their keys still work for the lab (docs/EXPERIMENTAL_SWITCHES.md); a file or registry that
// still holds another value (an older version, a hand edit) is named here with a button that puts the defaults back.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;
using Microsoft.Win32;

namespace AirFrameXR
{
    public class AdvancedPage : Page
    {
        enum Kind { Bool, Number, Choice }
        class Knob
        {
            public string Key, Title, Desc, Tip, When, Section;
            public Kind Kind;
            public double Def, Min, Max, Step; public int Decimals;
            public bool DefBool;
            public string[] Choices; public string DefChoice;
            public Control Ctl;
        }

        // the width the explanations wrap at (design px): the window may be narrower than 900 at a high scale (the matrix's 4K at 200 % has 869), and a line wider than the page makes a sideways scroll bar
        const int WrapWidth = 800;
        const string Live = "live", Restart = "needs streamer restart";
        readonly List<Knob> knobs = new List<Knob>();
        readonly Label status = Ui.Line("");
        readonly ToolTip tips = new ToolTip { AutoPopDelay = 20000, InitialDelay = 300 };
        bool loading;
        const string V = "video.";

        // the switches that left the window in 2.0, with the default the engine runs at (bool or number): shown only when the file holds another value
        static readonly (string Key, object Def)[] Retired = { ("phase_lock", true), ("running_start_ms", 2.0), ("intake_gate", true), ("qp_map", true), ("stream_keep_panel_size", false) };
        // the frame-start gate (VDXR patch 5): on unless this HKLM value is 1; VDXR reads it at the game's xrCreateSession
        const string GateKey = @"SOFTWARE\VirtualDesktop-OpenXR", GateValue = "ovrshim_vdxr_running_start";
        readonly FlowLayoutPanel handSet = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0, 10, 0, 0), Visible = false, AccessibleName = "Set outside this window" };
        readonly Label handSetText = Ui.Line("");

        static Knob B(string sec, string key, string title, bool def, string when, string desc) => new Knob { Section = sec, Key = key, Title = title, Kind = Kind.Bool, DefBool = def, When = when, Desc = desc };
        static Knob N(string sec, string key, string title, double def, double min, double max, double step, int dec, string when, string desc) => new Knob { Section = sec, Key = key, Title = title, Kind = Kind.Number, Def = def, Min = min, Max = max, Step = step, Decimals = dec, When = when, Desc = desc };
        static Knob C(string sec, string key, string title, string def, string[] choices, string when, string desc) => new Knob { Section = sec, Key = key, Title = title, Kind = Kind.Choice, DefChoice = def, Choices = choices, When = when, Desc = desc };

        readonly FlowLayoutPanel systemRows = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0), AccessibleName = "OpenXR and OpenVR" };

        /// pictureExtras: the streamer page's brightness, contrast and saturation rows (they act on its host); null when the page is shown alone (uitest)
        public AdvancedPage(Control pictureExtras = null)
        {
            Text = "AirFrameXR \u2013 Advanced settings";

            const string GF = "Frame rate and frame generation", CP = "Game compatibility";
            knobs.AddRange(new[]
            {
                N(GF, "frame_gen_cap_fps", "Game fps lock (fps)", 0, 0, 240, 5, 0, Live, "0 = no lock. Holds the game to at most this many frames per second, with or without frame generation. For a game whose rate swings (cutscenes locked at 30, a game that renders in bursts) or a GPU-bound game that builds a queue of frames: a lock a little under what it reaches evens it out and lowers the latency. Pick a rate that divides the headset's refresh rate (45 or 30 at 90 Hz, 50 or 25 at 100 Hz); one that does not gives uneven repeats. Hover for the numbers."),
                C(GF, "frame_gen_synthesis", "Generated-frame synthesis", "neural", new[] { "neural", "edge" }, Restart, "How frame generation draws the in-between frames. neural (default): a neural network (RIFE 4.4) finds where each part of the picture moved between the two game frames: fewer double images and torn outlines on moving objects; about 1.8 ms of GPU per game frame pair on an RTX 5090 at the Vision Pro's stream size; an RTX 30 series or newer (older GPUs get edge by themselves). edge: drawn from the GPU's optical flow, lighter; where the motion is uncertain it shows the real frame (a little local judder) instead of a double image. The setup wizard writes edge when neural cannot hold the refresh rate on this PC. Hover for the numbers."),
                B(CP, "drop_duplicate_frames", "Maximum OpenXR compatibility mode (games that submit each picture more than once)", false, Restart, "For a game or VR mod that submits the same picture two or more times per frame (some mods submit from the game's flat Present as well), so that it runs at half its frame rate. On: once AirFrameXR sees that pattern, the waits after a real picture return at once, so the game is paced once per picture; every submit is still composed and sent. A game without the pattern is not affected. The VR guard proposes it after a game in which it saw the pattern. If a mod still runs at half its rate, check that NVIDIA Smooth Motion is off for the game."),
            });

            knobs.Find(k => k.Key == "frame_gen_cap_fps").Tip =
                "Game fps lock\r\n" +
                "\r\n" +
                "In every mode (frame generation off, x2, x3) the shim never releases the game sooner than 1/lock after its last release.\r\n" +
                "Choose a rate that divides the refresh rate: at 100 Hz, 45 gives uneven 2-2-2-2-3 repeats; at 90 Hz an even 2.\r\n" +
                "\r\n" +
                "Measured (RTX 5090, Vision Pro at 100 Hz, 2026-10-15/16, the frame generation of the time), free-running against a lock at 70 fps:\r\n" +
                "   Dead Space:  80 fps, lag 62 ms  ->  67 fps, lag 31-41 ms\r\n" +
                "   Cyberpunk:   89 fps, lag 61 ms  ->  67 fps, lag 33 ms\r\n" +
                "   Avatar:      98 fps, lag 22-61 ms  ->  67 fps, lag 30 ms\r\n" +
                "   Games at about 40 fps: a lock at 70 changed nothing; they needed one near 37.\r\n" +
                "Since then the runtime holds the game at its frame start, so its queue is shorter to begin with: the gain may be smaller today.\r\n" +
                "\r\n" +
                "Pick the number from the 'frame generation perf' line in logs\\AirFrameXR.log (the game's fps).";
            knobs.Find(k => k.Key == "frame_gen_synthesis").Tip =
                "Generated-frame synthesis: what confirms what\r\n" +
                "\r\n" +
                "neural (2026-11-22, RTX 5090): the lab judge (the benchmark scene rendered at two times and at the moment in between, the generated frame compared with the real one), 60 cases: neural against edge +0.91 dB on the motion boundaries, +2.3 to +3.9 dB when walking, +1.04 dB at the Vision Pro's stream size (1920 x 2368 per eye); at x3's 1/3 and 2/3 +0.89 and +0.71 dB. Fewer double images, slightly softer. In games (Hellraiser, Gears of War E-Day): 'clearly better', 'sharper'.\r\n" +
                "Cost: about 1.8 ms of GPU per network run at 1920 x 2368 per eye (one per game frame at x2, two at x3). Since 2.0 the optical flow does not run under neural: the camera turn is measured from the network's own fields.\r\n" +
                "\r\n" +
                "edge (the default from 0.6.1 to 1.4.1): against the older crossfade, whole-frame PSNR +2.0 dB (52 of 63 cases), sharper at the motion boundaries in 63 of 63, and visibly better side by side on the headset.\r\n" +
                "\r\n" +
                "Limits: one scene, one GPU; PSNR is not what the eye sees, and the judge cannot see judder over time.";
            var body = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Padding = new Padding(12, 4, 12, 12), Dock = DockStyle.None, Location = Point.Empty };
            var intro = Ui.Line("The few switches beyond the Settings page. The defaults suit most games. Each one says when a change takes effect: live = the running streamer takes it within seconds; needs streamer restart = the bar at the top of the window offers the restart. " +
                "A switch at its default is removed from config\\airframexr.json. To judge a change: the VR guard's report after each game, and in logs\\AirFrameXR.log the 'frame generation perf' line every 10 s.");
            intro.MaximumSize = new Size(WrapWidth, 0); intro.ForeColor = Color.DimGray;
            body.Controls.Add(intro);

            // the field of view (1.3.5): what the game renders. Set once and forgotten, so it lives here and not on the launcher; calibrating is in its Manage profiles window
            Section(body, "Field of view (what the game renders)");
            var fovHost = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0), AccessibleName = "Field of view" };
            // 1.5.2: the restriction, its profiles and the calibration are the Vision Pro's; a Quest (Meta calibrates its view) or another headset sees one line
            var kindNow = new AppSettings().Kind;
            if (kindNow == HeadsetKind.Quest || kindNow == HeadsetKind.Other)
            {
                var own = Ui.Line((kindNow == HeadsetKind.Quest ? "The Quest uses its own field of view: Meta calibrates it, and the games render everything it declares." : "This headset uses its own field of view: the games render everything it declares.")
                    + " The restriction, its profiles and the calibration are for the Apple Vision Pro (a restriction made for one is kept for it).");
                own.MaximumSize = new Size(WrapWidth, 0); own.ForeColor = Color.DimGray;
                fovHost.Controls.Add(own);
            }
            else fovHost.Controls.Add(new FovRestrictionPanel());
            body.Controls.Add(fovHost);

            // grouped by what the user wants: the picture (field of view above), smoothness (fps lock, frame generation), a game that misbehaves
            Section(body, GF);
            Hint(body, "For a game that runs at a fixed or uneven rate, or to choose how the in-between frames are drawn.");
            foreach (var k in knobs.Where(x => x.Section == GF)) AddKnob(body, k);
            Section(body, CP);
            Hint(body, "Only if a game or VR mod runs at half its frame rate.");
            foreach (var k in knobs.Where(x => x.Section == CP)) AddKnob(body, k);
            var orphan = knobs.FirstOrDefault(x => x.Ctl == null); if (orphan != null) throw new InvalidOperationException("Advanced: the switch \"" + orphan.Key + "\" is in a section the window does not build");

            // the streamer page's rarer picture settings (live): its controls, shown here
            if (pictureExtras != null)
            {
                Section(body, "Picture (live)");
                Hint(body, "Applied to the stream at once. Gamma and sharpening are on the Streamer page; Reset picture there puts these back too.");
                pictureExtras.Margin = new Padding(16, 2, 3, 2);
                body.Controls.Add(pictureExtras);
            }

            // the runtimes the games use: the OpenXR runtime (the switch goes back to the one that was active before), layers that may take the controllers, OpenComposite
            Section(body, "OpenXR and OpenVR");
            Hint(body, "Which runtime your VR games use. OpenXR games need AirFrameXR as the Windows OpenXR runtime; OpenVR games (SteamVR games) run on it through OpenComposite.");
            body.Controls.Add(systemRows);
            RefreshSystem();

            // the switches that left the window, when something still sets them (shown by ShowHandSet)
            handSetText.MaximumSize = new Size(WrapWidth, 0); handSetText.ForeColor = Color.DarkGoldenrod;
            var handSetReset = new Button { Text = "Put them back to the defaults", AutoSize = true, Margin = new Padding(3, 4, 3, 0) };
            handSetReset.Click += (s, e) => ResetHandSet();
            handSet.Controls.Add(handSetText);
            handSet.Controls.Add(handSetReset);
            body.Controls.Add(handSet);

            var bottom = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 14, 0, 0) };
            var reset = new Button { Text = "Back to defaults", AutoSize = true };
            reset.Click += (s, e) => ResetAll();
            bottom.Controls.Add(reset);
            bottom.Controls.Add(status);
            body.Controls.Add(bottom);
            var note = Ui.Line("Everything else of ALVR stays in config\\session.base.json. The latency and pacing switches and the QP map left this window in 2.0: their defaults were measured and suit every game tested (the project's docs/EXPERIMENTAL_SWITCHES.md lists them for lab comparisons).");
            note.MaximumSize = new Size(WrapWidth, 0); note.ForeColor = Color.DimGray;
            body.Controls.Add(note);

            var scroller = new Panel { Dock = DockStyle.Fill, AutoScroll = true, BackColor = Color.White };
            scroller.Controls.Add(body);
            Controls.Add(scroller);
            LoadValues();
        }

        /// What the files hold now (the setup wizard saved; the VR guard's Apply turned the compatibility mode on): every value here applies when changed, so nothing
        /// unsaved is lost by reading them again.
        public void Reload() { LoadValues(); RefreshSystem(); }
        protected override void PageShown(bool first) { if (!first) Reload(); }

        // ---------------------------------------------------------------- the OpenXR runtime, OpenXR layers, OpenComposite (the launcher's switches until 2.0)
        static readonly ToolTip rowTip = new ToolTip { AutoPopDelay = 20000, InitialDelay = 300 };

        void RefreshSystem()
        {
            systemRows.SuspendLayout();
            foreach (Control c in systemRows.Controls.Cast<Control>().ToList()) c.Dispose();
            systemRows.Controls.Clear();
            var rows = new List<Control>();
            if (OpenXr.IsOurs())
            {
                var prev = OpenXr.Previous();
                rows.Add(ToggleRow(true, "OpenXR runtime: AirFrameXR", prev.Length > 0, on => { if (!on) SwitchBack(); },
                    prev.Length > 0 ? "Off: your VR games use " + OpenXr.Name(prev) + " again." : "AirFrameXR is the only OpenXR runtime that was set up: there is none to go back to."));
            }
            else
                rows.Add(ToggleRow(false, "OpenXR runtime: " + OpenXr.Name(OpenXr.ActiveRuntime()) + " (your OpenXR games do not use AirFrameXR)", File.Exists(Paths.Manifest), on => { if (on) UseAirFrameXR(); },
                    "On: your VR games use AirFrameXR (administrator permission)."));
            var risky = XrLayers.ActiveImplicit().Where(l => l.MayCaptureInput).ToList();
            if (risky.Count > 0)
            {
                var row = new FlowLayoutPanel { AutoSize = true, WrapContents = true, Margin = new Padding(16, 4, 0, 2) };
                row.Controls.Add(new Label { Text = "\u26A0 " + (risky.Count == 1 ? "An OpenXR layer may take your controllers before the game sees them." : risky.Count + " OpenXR layers may take your controllers before the game sees them."), AutoSize = true, ForeColor = Color.Firebrick, Margin = new Padding(0, 6, 10, 0), MaximumSize = new Size(560, 0) });
                var review = new Button { Text = "Review...", AutoSize = true };
                review.Click += (s, e) => { using (var f = new LayersForm()) f.ShowDialog(FindForm()); RefreshSystem(); };
                row.Controls.Add(review);
                rows.Add(row);
            }
            // OpenVR games: SteamVR (the default) or OpenComposite (shipped in opencomposite\, GPLv3), which translates them to OpenXR so they run on AirFrameXR without
            // SteamVR. Not shown where the folder has no OpenComposite (a developer folder).
            if (OpenComposite.Installed || OpenComposite.Active)
            {
                bool oc = OpenComposite.Active;
                rows.Add(ToggleRow(oc, oc ? "OpenVR games: OpenComposite (translated to OpenXR, on AirFrameXR)" : "OpenVR games: SteamVR", true, OcSwitch,
                    "On: OpenVR games load OpenComposite, which translates them to OpenXR so they run on AirFrameXR without SteamVR. Off: they use SteamVR again. Takes effect at the next game start."));
            }
            foreach (var r in rows) { if (IsHandleCreated) Ui.LateScale(r, this); systemRows.Controls.Add(r); }
            systemRows.ResumeLayout();
        }

        /// A switch, its state in words; the rows are built again after a change, so a refused change flips back.
        Control ToggleRow(bool on, string text, bool enabled, Action<bool> change, string tip)
        {
            var row = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(16, 4, 0, 2) };
            var sw = new ToggleSwitch { AccessibleName = text, Margin = new Padding(0, 3, 10, 0), Size = new Size(40, 22), Enabled = enabled };
            sw.SetCheckedInstant(on);
            row.Controls.Add(sw);
            row.Controls.Add(new Label { Text = text, AutoSize = true, Margin = new Padding(0, 5, 10, 0), MaximumSize = new Size(620, 0) });
            sw.CheckedChanged += (s, e) => BeginInvoke((Action)(() => change(sw.Checked)));   // after the click: the change rebuilds the rows, this switch included
            rowTip.SetToolTip(sw, tip);
            return row;
        }

        void OcSwitch(bool on)
        {
            var err = on ? OpenComposite.Enable() : OpenComposite.Disable();
            if (err != null) MessageBox.Show(FindForm(), err, "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            else Log.Write("INFO", "OpenVR games: " + (on ? "OpenComposite" : "SteamVR"));
            RefreshSystem();
        }

        void UseAirFrameXR()
        {
            if (!OpenXr.Register(FindForm())) MessageBox.Show(FindForm(), "The switch did not take effect (administrator permission declined?).", "AirFrameXR", MessageBoxButtons.OK, MessageBoxIcon.Warning);
            RefreshSystem(); Main?.RefreshRuntime();
        }

        void SwitchBack()
        {
            var back = XrLayers.DisabledByUs();
            OpenXr.Unregister();
            if (back.Count > 0 && MessageBox.Show(FindForm(), "Also switch back on the OpenXR layers AirFrameXR turned off (" + string.Join(", ", back.Select(l => l.Name)) + ")?", "AirFrameXR", MessageBoxButtons.YesNo, MessageBoxIcon.Question) == DialogResult.Yes)
                XrLayers.Set(back, true);
            RefreshSystem(); Main?.RefreshRuntime();
        }

        static void Hint(FlowLayoutPanel body, string text)
        {
            var l = Ui.Line(text); l.ForeColor = Color.DimGray; l.MaximumSize = new Size(WrapWidth, 0); l.Margin = new Padding(3, 0, 3, 2);
            body.Controls.Add(l);
        }

        static void Section(FlowLayoutPanel body, string title)
        {
            var l = Ui.Section(title); l.Margin = new Padding(3, 16, 3, 2);
            body.Controls.Add(l);
        }

        /// one switch: the control and its effect moment on a line, the explanation under it
        void Row(FlowLayoutPanel body, Control ctl, string when, string desc, string tip = null)
        {
            var top = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0, 6, 0, 0) };
            ctl.Margin = new Padding(3, 4, 12, 0);
            top.Controls.Add(ctl);
            top.Controls.Add(new Label { Text = when, AutoSize = true, ForeColor = when == Live ? Color.SeaGreen : Color.DarkGoldenrod, Font = Ui.Bold, Margin = new Padding(8, 5, 3, 0) });
            body.Controls.Add(top);
            var d = Ui.Line(desc); d.ForeColor = Color.DimGray; d.Font = new Font(Ui.Body.FontFamily, 8.5f); d.MaximumSize = new Size(WrapWidth, 0); d.Margin = new Padding(22, 0, 3, 2);
            body.Controls.Add(d);
            tips.SetToolTip(ctl, tip ?? desc);
        }

        void AddKnob(FlowLayoutPanel body, Knob k)
        {
            Control shown;
            switch (k.Kind)
            {
                case Kind.Bool:
                    var cb = new CheckBox { Text = k.Title, AutoSize = true, AccessibleName = k.Title };
                    cb.CheckedChanged += (s, e) => Changed(k);
                    k.Ctl = shown = cb; break;
                case Kind.Number:
                    var nu = new NumericUpDown { Minimum = (decimal)k.Min, Maximum = (decimal)k.Max, Increment = (decimal)k.Step, DecimalPlaces = k.Decimals, Width = 80, AccessibleName = k.Title };
                    nu.ValueChanged += (s, e) => Changed(k);
                    k.Ctl = nu; shown = Pair(k.Title, nu); break;
                default:
                    var co = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 100, AccessibleName = k.Title };
                    co.Items.AddRange(k.Choices);
                    co.SelectedIndexChanged += (s, e) => Changed(k);
                    k.Ctl = co; shown = Pair(k.Title, co); break;
            }
            Row(body, shown, k.When, k.Desc + "  Default: " + DefaultText(k) + ".", k.Tip);
        }

        static FlowLayoutPanel Pair(string text, Control c)
        {
            var f = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0) };
            f.Controls.Add(new Label { Text = text, AutoSize = true, Margin = new Padding(0, 5, 6, 0) });
            f.Controls.Add(c);
            return f;
        }

        static string DefaultText(Knob k) => k.Kind == Kind.Bool ? (k.DefBool ? "on" : "off") : k.Kind == Kind.Number ? k.Def.ToString("0.##", CultureInfo.InvariantCulture) + (k.Key == "frame_gen_cap_fps" ? " (none)" : "") : k.DefChoice;

        /// the values on disk (what is read back, not the last click)
        void LoadValues()
        {
            loading = true;
            var st = new AppSettings();
            foreach (var k in knobs)
            {
                var p = V + k.Key;
                switch (k.Kind)
                {
                    case Kind.Bool: ((CheckBox)k.Ctl).Checked = Json.Bool(st.Root, p, k.DefBool); break;
                    case Kind.Number: ((NumericUpDown)k.Ctl).Value = Math.Max((decimal)k.Min, Math.Min((decimal)k.Max, (decimal)Json.Num(st.Root, p, k.Def))); break;
                    default: var v = Json.Str(st.Root, p, k.DefChoice); var co = (ComboBox)k.Ctl; co.SelectedItem = co.Items.Contains(v) ? v : k.DefChoice; break;
                }
            }
            ShowHandSet(st);
            loading = false;
        }

        void Changed(Knob k)
        {
            if (loading) return;
            var st = new AppSettings();   // fresh: the streamer saves the same file too
            var p = V + k.Key;
            object val; bool isDef; string text;
            switch (k.Kind)
            {
                case Kind.Bool: var b = ((CheckBox)k.Ctl).Checked; val = b; isDef = b == k.DefBool; text = b ? "on" : "off"; break;
                case Kind.Number: var n = (double)((NumericUpDown)k.Ctl).Value; val = n; isDef = Math.Abs(n - k.Def) < 1e-9; text = n.ToString("0.##", CultureInfo.InvariantCulture); break;
                default: var c = (string)((ComboBox)k.Ctl).SelectedItem; val = c; isDef = c == k.DefChoice; text = c; break;
            }
            if (isDef) Json.Remove(st.Root, p); else Json.Set(st.Root, p, val);
            Save(st, $"{k.Key} = {text}{(isDef ? " (default)" : "")}", k.When);
        }

        void Save(AppSettings st, string what, string when)
        {
            try { st.Save(); }
            catch (Exception e) { status.Text = "Cannot write config\\airframexr.json: " + e.Message; status.ForeColor = Color.Firebrick; return; }
            Log.Write("INFO", "advanced: " + what + " (" + when + ")");
            var running = StreamerProc.Running;
            status.Text = "Saved: " + what + ". " + (when == Live ? (running ? "The running streamer takes it within a couple of seconds." : "It takes effect when the streamer starts.")
                                                                  : running ? "It takes effect when the streamer restarts (the bar at the top)." : "It takes effect when the streamer starts.");
            status.ForeColor = Color.SeaGreen;
            if (when == Restart) StreamerProc.NeedsRestart(what);   // the window's notice bar offers the restart (2.0: the window no longer closes the streamer by itself)
        }

        void ResetAll()
        {
            var st = new AppSettings();
            foreach (var k in knobs) Json.Remove(st.Root, V + k.Key);
            foreach (var r in Retired) Json.Remove(st.Root, V + r.Key);   // "back to defaults" covers what this window no longer shows (the frame-start gate needs its own button: an administrator prompt)
            Save(st, "all the switches back to their defaults", Restart);
            LoadValues();
        }

        // ---------------------------------------------------------------- what left the window and is still set: airframexr.json keys, the frame-start gate's HKLM value

        /// the retired keys the file holds at another value than the engine's default, as "key = value"
        static List<string> RetiredSet(AppSettings st)
        {
            var list = new List<string>();
            foreach (var r in Retired)
            {
                var v = Json.Get(st.Root, V + r.Key);
                if (v == null) continue;
                if (r.Def is bool db) { if (v is bool b && b != db) list.Add($"{r.Key} = {(b ? "true" : "false")}"); }
                else { var n = Json.Num(st.Root, V + r.Key, (double)r.Def); if (Math.Abs(n - (double)r.Def) > 1e-9) list.Add($"{r.Key} = {n.ToString("0.##", CultureInfo.InvariantCulture)}"); }
            }
            return list;
        }

        void ShowHandSet(AppSettings st)
        {
            var list = RetiredSet(st);
            if (GateValueNow() == 1) list.Add("the frame-start gate off (registry value " + GateValue + " = 1)");
            handSet.Visible = list.Count > 0;
            handSetText.Text = list.Count == 0 ? "" : "Set outside this window (by an older version or by hand): " + string.Join(", ", list) + ". 2.0 runs these at their measured defaults; put them back unless you are comparing on purpose.";
        }

        void ResetHandSet()
        {
            var st = new AppSettings();
            if (RetiredSet(st).Count > 0)
            {
                foreach (var r in Retired) Json.Remove(st.Root, V + r.Key);
                Save(st, "the switches set outside this window back to their defaults", Restart);
            }
            if (GateValueNow() == 1) GateOn();
            ShowHandSet(new AppSettings());
        }

        static int GateValueNow()
        {
            try { using (var k = RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64).OpenSubKey(GateKey)) return k?.GetValue(GateValue) is int v ? v : 0; }
            catch { return 0; }
        }

        /// the frame-start gate back on: one administrator prompt to delete the HKLM value
        void GateOn()
        {
            try
            {
                var psi = new ProcessStartInfo("cmd.exe", $"/c reg delete HKLM\\{GateKey} /v {GateValue} /f") { UseShellExecute = true, Verb = "runas", WindowStyle = ProcessWindowStyle.Hidden };
                using (var p = Process.Start(psi)) p.WaitForExit(60000);
            }
            catch (System.ComponentModel.Win32Exception) { }   // UAC declined: the read-back below says so
            var done = GateValueNow() != 1;
            status.Text = done ? "Frame-start gate on: it takes effect at the next game start." : "The registry was not changed (the administrator prompt was declined).";
            status.ForeColor = done ? Color.SeaGreen : Color.Firebrick;
            Log.Write(done ? "INFO" : "WARN", "advanced: frame-start gate on" + (done ? "" : " (not changed)"));
        }
    }
}
