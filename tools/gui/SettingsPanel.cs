// The settings AirFrameXR actually uses, as one panel: the wizard's "Your configuration" step shows it prefilled with the proposal, and the user may change anything.
// The controls only: the values, their read and their write are SettingsValues (shared with the Settings window, Configure.cs).
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class SettingsPanel : UserControl
    {
        readonly AppSettings settings;
        readonly ToolTip tips = new ToolTip { AutoPopDelay = 20000, InitialDelay = 300 };
        readonly Dictionary<Control, Label> reasons = new Dictionary<Control, Label>();

        public readonly NumericUpDown EyeW = Num(SettingsValues.WizardMinEye, Nvenc.MaxEyeWidth, 32), EyeH = Num(SettingsValues.WizardMinEye, Nvenc.MaxEyeHeight, 32), Bitrate = Num(SettingsValues.MinBitrate, SettingsValues.MaxBitrate, 10);
        public readonly ComboBox Fps = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
        public readonly RadioButton ProfFov = new RadioButton { Text = "Foveated (ALVR foveated encoding; recommended)", AutoSize = true };
        public readonly RadioButton ProfFull = new RadioButton { Text = "Full frame, no warp (the encoder favours the centre; needs a fast GPU)", AutoSize = true };
        public readonly CheckBox Split = new CheckBox { Text = "Split encoding: one strip per NVENC engine (needs 2 or more)", AutoSize = true };
        public readonly CheckBox FrameGen = new CheckBox { Text = "Frame generation (also in the streamer window)", AutoSize = true };
        public readonly NumericUpDown Fcx = Dec(0.1m, 1m), Fcy = Dec(0.1m, 1m), Fsx = Dec(-1m, 1m), Fsy = Dec(-1m, 1m), Frx = Dec(1m, 10m), Fry = Dec(1m, 10m);
        readonly Button idle = new Button { Width = 90, Height = 24, FlatStyle = FlatStyle.Flat };
        public readonly CheckBox ChromaOn = new CheckBox { Text = "Show my room where the screen is this colour", AutoSize = true };
        public readonly CheckBox Audio = new CheckBox { Text = "Stream game audio (Windows default output)", AutoSize = true };
        public readonly CheckBox Mute = new CheckBox { Text = "Mute the PC speakers while streaming", AutoSize = true };
        public readonly ComboBox Proto = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
        public readonly NumericUpDown Packet = Num(SettingsValues.MinPacket, SettingsValues.MaxPacket, 100);
        public readonly NumericUpDown Haptics = Dec(0m, (decimal)SettingsValues.MaxHaptics);
        public readonly CheckBox Mic = new CheckBox { Text = "Headset microphone for games (VRChat voice; needs VB-CABLE)", AutoSize = true };
        public readonly ComboBox CaptureBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 330 };
        public readonly ComboBox PowerPlanBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 260 };
        readonly PowerPlanBox plan;
        public readonly ComboBox RecenterKey = new ComboBox { DropDownStyle = ComboBoxStyle.DropDown, Width = 130 };

        static NumericUpDown Num(int min, int max, int inc) => new NumericUpDown { Minimum = min, Maximum = max, Increment = inc, Width = 80 };
        static NumericUpDown Dec(decimal min, decimal max) => new NumericUpDown { Minimum = min, Maximum = max, Increment = 0.05m, DecimalPlaces = 2, Width = 80 };

        public SettingsPanel(AppSettings settings)
        {
            this.settings = settings;
            plan = new PowerPlanBox(PowerPlanBox);
            AutoScroll = true;
            BackColor = Color.White;
            Font = Ui.Body;
            var g = new TableLayoutPanel { ColumnCount = 2, AutoSize = true, Dock = DockStyle.None, Location = Point.Empty };   // its natural width: the panel scrolls rather than clipping
            void row(string label, Control c, Control reasonFor = null)
            {
                g.Controls.Add(Ui.Line(label));
                var cell = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0) };
                cell.Controls.Add(c);
                var r = new Label { AutoSize = true, ForeColor = Color.DimGray, Font = new Font("Segoe UI", 8.5f), MaximumSize = new Size(520, 0), Margin = new Padding(3, 0, 3, 3), Visible = false };
                cell.Controls.Add(r);
                g.Controls.Add(cell);
                reasons[reasonFor ?? c] = r;
            }
            void section(string title) { var l = Ui.Line(title, Ui.Big); l.ForeColor = Ui.Accent; l.Margin = new Padding(3, 12, 3, 3); g.Controls.Add(l); g.SetColumnSpan(l, 2); }
            Control flow(params Control[] cs) { var f = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0) }; f.Controls.AddRange(cs); return f; }
            void note(Control c) { if (c is Label nl) nl.MaximumSize = new Size(560, 0); g.Controls.Add(new Label()); g.Controls.Add(c); }   // wraps inside the column, not at the page's width

            section("Video");
            var res = flow(EyeW, Ui.Line("x"), EyeH);
            row("Resolution per eye", res, EyeW);
            var eyeNote = Ui.Line($"At most {Nvenc.MaxEyeWidth} pixels per eye across: the hardware encoder takes {2 * Nvenc.MaxEyeWidth} for both eyes side by side.");
            eyeNote.ForeColor = Color.DimGray; note(eyeNote);
            Fps.Items.AddRange(new object[] { "60", "72", "80", "90", "96", "100", "120" });
            row("Refresh rate (Hz)", Fps);
            row("Bitrate (Mbps)", Bitrate);
            var prof = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, Margin = new Padding(0) };
            Ui.Exclusive(ProfFov, ProfFull);
            prof.Controls.Add(ProfFov);
            prof.Controls.Add(ProfFull);
            labProfile = new LabProfileLine(ProfFov, ProfFull);
            prof.Controls.Add(labProfile.Label);
            row("Encoding", prof, ProfFov);
            row("Split encoding", Split, Split);
            row("Frame generation", FrameGen, FrameGen);
            row("Foveation center size", flow(Fcx, Fcy), Fcx);
            row("Foveation center shift", flow(Fsx, Fsy), Fsx);
            row("Foveation edge ratio", flow(Frx, Fry, Ui.Line("(higher = fewer pixels at the edges)")), Frx);
            idle.Click += (s, e) =>
            {
                using (var cd = new ColorDialog { Color = idle.BackColor, FullOpen = true })
                    if (cd.ShowDialog(this) == DialogResult.OK) SetIdle(cd.Color);
            };
            var idleReset = new Button { Text = "Recommended (#00FF00)", AutoSize = true };
            idleReset.Click += (s, e) => SetIdle(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            ChromaOn.CheckedChanged += (s, e) => { idle.Enabled = idleReset.Enabled = ChromaOn.Checked; };
            row("Chroma-key passthrough", ChromaOn, ChromaOn);
            row("Key colour (also the idle screen)", flow(idle, idleReset), idle);
            var remind = Ui.Line("Optional, off by default (the desktop mirror shows between games instead). #00FF00 is recommended. The headset app takes the colour from the streamer (the AirFrameXR clients and the Quest's ALVR app do), except the stock ALVR app on the Vision Pro (App Store), whose key is fixed: keep it off there unless you set the same colour in an ALVR app that has the picker.");
            remind.ForeColor = Color.DimGray;
            note(remind);

            section("Audio");
            note(Audio);
            CaptureBox.Items.AddRange(new object[] { "Process loopback (no virtual cable needed)", "Virtual cable (VB-CABLE)" });
            row("Game audio capture", CaptureBox);
            note(Mic);
            Mic.Click += (s, e) => { if (Mic.Checked && AudioRoute.FindMicrophoneCable() == null && !string.Equals(Environment.GetEnvironmentVariable("AIRFRAMEXR_TEST_NO_DIALOG"), "1")) using (var f = new CableForm(true)) { f.ShowDialog(this); if (AudioRoute.FindMicrophoneCable() == null) Mic.Checked = false; } };
            note(Mute);

            section("Network and controllers");
            Proto.Items.AddRange(new object[] { "Udp", "Tcp" });
            row("Stream protocol", flow(Proto, Ui.Line("UDP is what the headset normally uses")), Proto);
            row("Packet size (bytes)", Packet);
            row("Haptics strength", Haptics);
            RecenterKey.Items.AddRange(new object[] { "End", "Home", "Pause", "F9", "Ctrl+Alt+R", "off" });
            row("Recenter key (while playing)", RecenterKey);
            var keyNote = Ui.Line("Turns the tracking space so you face forward at your current spot, in any game. End is used by no mod we know of (UEVR uses Insert, Luke Pause, Mutar F11). Type another key (F1-F24, a letter, Ctrl+Alt+R) or off.");
            keyNote.ForeColor = Color.DimGray;
            note(keyNote);

            section("System");
            row("Windows power plan while streaming", PowerPlanBox);
            var planNote = Ui.Line("The streamer switches to this plan when it starts and puts the previous one back when it closes.");
            planNote.ForeColor = Color.DimGray;
            note(planNote);

            var more = Ui.Line("Everything else (ALVR's advanced options) stays in config\\session.base.json.");
            more.ForeColor = Color.DimGray;
            note(more);
            Controls.Add(g);
            // the notes wrap to the room the panel has beside the label column (never wider than they were made), so the panel does not need a sideways scroll bar
            void descend(Control c) { foreach (Control k in c.Controls) { if (k is Label l && l.MaximumSize.Width > 0 && !wrapMax.ContainsKey(l)) wrapMax[l] = l.MaximumSize.Width; descend(k); } }
            descend(g);
            Resize += (s, e) => Rewrap(g);
            g.Layout += (s, e) => Rewrap(g);
        }

        readonly Dictionary<Label, int> wrapMax = new Dictionary<Label, int>();
        bool rewrapping;
        void Rewrap(TableLayoutPanel g)
        {
            if (rewrapping || g.ColumnCount < 2 || ClientSize.Width <= 0) return;
            var cols = g.GetColumnWidths(); if (cols.Length < 2) return;
            int avail = Math.Max(Ui.Px(this, 240), ClientSize.Width - Math.Max(SystemInformation.VerticalScrollBarWidth, Ui.Px(this, 17)) - cols[0] - Ui.Px(this, 24));
            rewrapping = true;
            try { foreach (var kv in wrapMax) { int w = Math.Min(kv.Value, avail); if (kv.Key.MaximumSize.Width != w) kv.Key.MaximumSize = new Size(w, 0); } }
            finally { rewrapping = false; }
        }

        void SetIdle(Color c) { idle.BackColor = c; idle.Text = $"#{c.R:X2}{c.G:X2}{c.B:X2}"; idle.ForeColor = c.GetBrightness() > 0.5 ? Color.Black : Color.White; }

        static decimal Clamp(NumericUpDown n, double v) => Math.Max(n.Minimum, Math.Min(n.Maximum, (decimal)v));

        /// A short "why" next to a setting (the proposal's reasons), or "" to clear it.
        public void SetReason(Control c, string text)
        {
            if (reasons.TryGetValue(c, out var l)) { l.Text = text ?? ""; l.Visible = !string.IsNullOrEmpty(text); tips.SetToolTip(c, text ?? ""); }
        }

        public void ClearReasons() { foreach (var l in reasons.Values) { l.Text = ""; l.Visible = false; } }

        NumericUpDown[] Six => new[] { Fcx, Fcy, Fsx, Fsy, Frx, Fry };
        bool foveationComputed;
        readonly LabProfileLine labProfile;

        /// the values into the controls (each inside its box's limits)
        void Put(SettingsValues v)
        {
            EyeW.Value = Clamp(EyeW, v.EyeW);
            EyeH.Value = Clamp(EyeH, v.EyeH);
            var f = v.Fps.ToString(CultureInfo.InvariantCulture);
            if (!Fps.Items.Contains(f)) Fps.Items.Add(f);
            Fps.SelectedItem = f;
            Bitrate.Value = Clamp(Bitrate, v.Bitrate);
            labProfile.Put(v);
            Split.Checked = v.Split;
            FrameGen.Checked = v.FrameGen;
            var six = Six;
            for (int k = 0; k < 6; k++) six[k].Value = Clamp(six[k], v.Foveation[k]);
            ChromaOn.Checked = v.ChromaOn;
            try { SetIdle(ColorTranslator.FromHtml("#" + v.IdleRgb)); } catch { SetIdle(Color.FromArgb(0, 255, 0)); }
            idle.Enabled = ChromaOn.Checked;
            Audio.Checked = v.Audio;
            Mute.Checked = v.Mute;
            Proto.SelectedItem = v.Protocol;
            Packet.Value = Clamp(Packet, v.PacketSize);
            Haptics.Value = Clamp(Haptics, v.Haptics);
            RecenterKey.Text = v.RecenterKey;
            CaptureBox.SelectedIndex = v.AudioCapture == "device" ? 1 : 0;
            Mic.Checked = v.Mic;
        }

        /// the controls as values
        SettingsValues Get() => new SettingsValues
        {
            EyeW = (double)EyeW.Value, EyeH = (double)EyeH.Value, Fps = int.Parse((string)Fps.SelectedItem, CultureInfo.InvariantCulture), Bitrate = (double)Bitrate.Value,
            Foveated = ProfFov.Checked, LabProfile = labProfile.Kept, Split = Split.Checked, FrameGen = FrameGen.Checked,
            Foveation = Six.Select(n => (double)n.Value).ToArray(), FoveationComputed = foveationComputed,
            ChromaOn = ChromaOn.Checked, IdleRgb = $"{idle.BackColor.R:x2}{idle.BackColor.G:x2}{idle.BackColor.B:x2}",
            Audio = Audio.Checked, Mic = Mic.Checked, Mute = Mute.Checked, AudioCapture = CaptureBox.SelectedIndex == 1 ? "device" : "process",
            PowerPlan = plan.Value, Protocol = (string)Proto.SelectedItem, PacketSize = (double)Packet.Value, Haptics = (double)Haptics.Value, RecenterKey = RecenterKey.Text,
        };

        /// Reads the current values from the golden master / airframexr.json (what is on disk wins).
        public new void Load()
        {
            var v = SettingsValues.Load(settings, Session.Load());
            Put(v);
            // 1.4-foundation (docs/PLAN_1_4_FOUNDATION.md F4): with a mask profile in force the two choices are the mask's foveation (the default) or none, and on
            // the Vision Pro the six numbers are the compiled ones (MaskChoice)
            var u = MaskChoice.Profile(settings);
            foveationComputed = v.FoveationComputed;
            MaskChoice.Label(u, foveationComputed, ProfFov, ProfFull, "Foveated (ALVR foveated encoding; recommended)", "Full frame, no warp (the encoder favours the centre; needs a fast GPU)", Six);
            SetReason(ProfFov, u != null ? MaskChoice.Reason : "");
            SetReason(Fcx, foveationComputed ? MaskChoice.ComputedReason : "");
            plan.Show(settings.PowerPlan);
        }

        /// Puts a proposal into the controls (nothing is written to disk until Save).
        public void Prefill(Proposal p)
        {
            ClearReasons();
            var v = Get();
            v.Take(p);
            Put(v);
            SetReason(EyeW, p.Why("resolution"));
            SetReason(Fps, p.Why("fps"));
            SetReason(Bitrate, p.Why("bitrate"));
            SetReason(ProfFov, p.Why("foveation"));
            SetReason(Split, "on by default: it cut the encode of the foveated frame from 6.9 to 2.5 ms on an RTX 5090 (a GPU with one engine simply ignores it)");
            SetReason(Audio, p.Why("audio"));
        }

        public bool Save(out string error)
        {
            error = Get().Save(settings, SettingsValues.Wizard);
            if (error == null) labProfile.Saved();
            return error == null;
        }
    }
}
