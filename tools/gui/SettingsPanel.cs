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
        /// the Encoding and foveation section (2.0.3): the codec and the three foveation choices
        readonly EncodingChoice enc = new EncodingChoice();
        public RadioButton ProfFov => enc.Fov;
        /// Full frame with QP map (encode profile qp-map)
        public RadioButton ProfFull => enc.QpMap;
        /// Full frame as rendered (encode profile full-frame)
        public RadioButton ProfAsRendered => enc.AsRendered;
        public RadioButton CodecHevc => enc.Hevc;
        public RadioButton CodecAv1 => enc.Av1;
        public CheckBox HevcUnidirB => enc.UnidirB;
        public readonly CheckBox FrameGen = new CheckBox { Text = L.SetPanel_FrameGenAlsoInStreamer, AutoSize = true };
        public readonly NumericUpDown Fcx = Dec(0.1m, 1m), Fcy = Dec(0.1m, 1m), Fsx = Dec(-1m, 1m), Fsy = Dec(-1m, 1m), Frx = Dec(1m, 10m), Fry = Dec(1m, 10m);
        readonly Button idle = new Button { Width = 90, Height = 24, FlatStyle = FlatStyle.Flat };
        public readonly CheckBox ChromaOn = new CheckBox { Text = L.SetPanel_ShowMyRoom, AutoSize = true };
        public readonly CheckBox Audio = new CheckBox { Text = L.SetPanel_StreamGameAudio, AutoSize = true };
        public readonly CheckBox Mute = new CheckBox { Text = L.SetPanel_MuteSpeakers, AutoSize = true };
        public readonly ComboBox Proto = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 80 };
        public readonly NumericUpDown Packet = Num(SettingsValues.MinPacket, SettingsValues.MaxPacket, 100);
        public readonly NumericUpDown Haptics = Dec(0m, (decimal)SettingsValues.MaxHaptics);
        public readonly CheckBox Mic = new CheckBox { Text = L.SetPanel_HeadsetMicrophone, AutoSize = true };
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

            section(L.SetPanel_Video);
            var res = flow(EyeW, Ui.Line("x"), EyeH);
            row(L.SetPanel_ResolutionPerEye, res, EyeW);
            var eyeNote = Ui.Line(string.Format(L.SetPanel_AtMostPixelsPerEye, Nvenc.MaxEyeWidth, 2 * Nvenc.MaxEyeWidth));
            eyeNote.ForeColor = Color.DimGray; note(eyeNote);
            Fps.Items.AddRange(new object[] { "60", "72", "80", "90", "96", "100", "120" });
            row(L.SetPanel_RefreshRate, Fps);
            row(L.SetPanel_Bitrate, Bitrate);
            // split encoding is always on (owner, 2026-12-03): no box; the save writes it on (Get)
            row(L.SetPanel_FrameGeneration, FrameGen, FrameGen);
            idle.Click += (s, e) =>
            {
                using (var cd = new ColorDialog { Color = idle.BackColor, FullOpen = true })
                    if (cd.ShowDialog(this) == DialogResult.OK) SetIdle(cd.Color);
            };
            var idleReset = new Button { Text = L.SetPanel_RecommendedGreen, AutoSize = true };
            idleReset.Click += (s, e) => SetIdle(ColorTranslator.FromHtml("#" + Chroma.DefaultRgb));
            ChromaOn.CheckedChanged += (s, e) => { idle.Enabled = idleReset.Enabled = ChromaOn.Checked; };
            row(L.SetPanel_ChromaKeyPassthrough, ChromaOn, ChromaOn);
            row(L.SetPanel_KeyColour, flow(idle, idleReset), idle);
            var remind = Ui.Line(L.SetPanel_ChromaNote);
            remind.ForeColor = Color.DimGray;
            note(remind);

            section(L.SetPanel_EncodingAndFoveation);
            row(L.SetPanel_Codec, enc.Codec, enc.Hevc);
            row(L.SetPanel_Encoding, enc.Foveation, enc.Fov);
            row(L.SetPanel_FoveationCenterSize, flow(Fcx, Fcy), Fcx);
            row(L.SetPanel_FoveationCenterShift, flow(Fsx, Fsy), Fsx);
            row(L.SetPanel_FoveationEdgeRatio, flow(Frx, Fry, Ui.Line(MaskChoice.EdgeRatioNote)), Frx);
            foreach (var r in new[] { enc.Fov, enc.QpMap, enc.AsRendered }) r.CheckedChanged += (s, e) => MaskChoice.EdgeRatio(foveationComputed, enc.Fov, Six);

            section(L.SetPanel_Audio);
            note(Audio);
            CaptureBox.Items.AddRange(new object[] { L.SetPanel_ProcessLoopback, L.SetPanel_VirtualCable });
            row(L.SetPanel_GameAudioCapture, CaptureBox);
            note(Mic);
            Mic.Click += (s, e) => { if (Mic.Checked && AudioRoute.FindMicrophoneCable() == null && !string.Equals(Environment.GetEnvironmentVariable("AIRFRAMEXR_TEST_NO_DIALOG"), "1")) using (var f = new CableForm(true)) { f.ShowDialog(this); if (AudioRoute.FindMicrophoneCable() == null) Mic.Checked = false; } };
            note(Mute);

            section(L.SetPanel_NetworkAndControllers);
            Proto.Items.AddRange(new object[] { "Udp", "Tcp" });
            row(L.SetPanel_StreamProtocol, flow(Proto, Ui.Line(L.SetPanel_UdpNote)), Proto);
            row(L.SetPanel_PacketSize, Packet);
            row(L.SetPanel_HapticsStrength, Haptics);
            RecenterKey.Items.AddRange(new object[] { "End", "Home", "Pause", "F9", "Ctrl+Alt+R", "off" });
            row(L.SetPanel_RecenterKey, RecenterKey);
            var keyNote = Ui.Line(L.SetPanel_RecenterKeyNote);
            keyNote.ForeColor = Color.DimGray;
            note(keyNote);

            section(L.SetPanel_System);
            row(L.SetPanel_PowerPlan, PowerPlanBox);
            var planNote = Ui.Line(L.SetPanel_PowerPlanNote);
            planNote.ForeColor = Color.DimGray;
            note(planNote);

            var more = Ui.Line(L.SetPanel_EverythingElse);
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

        /// the values into the controls (each inside its box's limits)
        void Put(SettingsValues v)
        {
            EyeW.Value = Clamp(EyeW, v.EyeW);
            EyeH.Value = Clamp(EyeH, v.EyeH);
            var f = v.Fps.ToString(CultureInfo.InvariantCulture);
            if (!Fps.Items.Contains(f)) Fps.Items.Add(f);
            Fps.SelectedItem = f;
            Bitrate.Value = Clamp(Bitrate, v.Bitrate);
            enc.Put(v);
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
        SettingsValues Get() { var v = GetRest(); enc.Get(v); return v; }
        SettingsValues GetRest() => new SettingsValues
        {
            EyeW = (double)EyeW.Value, EyeH = (double)EyeH.Value, Fps = int.Parse((string)Fps.SelectedItem, CultureInfo.InvariantCulture), Bitrate = (double)Bitrate.Value,
            Split = true, FrameGen = FrameGen.Checked,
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
            enc.Label(u, foveationComputed, Six);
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
            MaskChoice.EdgeRatio(foveationComputed, enc.Fov, Six);   // the proposal may have changed the Encoding choice
            SetReason(EyeW, p.Why("resolution"));
            SetReason(Fps, p.Why("fps"));
            SetReason(Bitrate, p.Why("bitrate"));
            SetReason(ProfFov, p.Why("foveation"));
            SetReason(Audio, p.Why("audio"));
        }

        public bool Save(out string error)
        {
            error = Get().Save(settings, SettingsValues.Wizard);
            if (error == null) enc.Lab.Saved();
            return error == null;
        }
    }
}
