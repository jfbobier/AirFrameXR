// The settings AirFrameXR actually uses, as plain values: read from the golden master (config\session.base.json) and config\airframexr.json, written back to them.
// One read and one write for the two forms that show them: the Settings window's first tab (Configure.cs) and the wizard's "Your configuration" step
// (SettingsPanel.cs). Each form keeps its own controls and copies the values in and out; the wizard also writes a configuration nobody looks at (a Quest's first
// size, the candidate its tests run at, the interim proposal) straight from the values. Everything else (ALVR's advanced options) stays in the session file.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class SettingsValues
    {
        const string V = "session_settings.video.";
        const string Fe = V + "foveated_encoding.content.";
        static readonly string[] FoveationKeys = { "center_size_x", "center_size_y", "center_shift_x", "center_shift_y", "edge_ratio_x", "edge_ratio_y" };
        static readonly double[] FoveationDefaults = { 0.45, 0.4, 0.4, 0.1, 4, 5 };
        /// what the fields take (the forms' number boxes use the same limits; the per-eye size is at least 256 in the wizard and 1024 in the Settings window)
        public const int WizardMinEye = 256, WindowMinEye = 1024, MinBitrate = 10, MaxBitrate = 1000, MinPacket = 500, MaxPacket = 4000;
        public static readonly double[] FoveationMin = { 0.1, 0.1, -1, -1, 1, 1 }, FoveationMax = { 1, 1, 1, 1, 10, 10 };
        public const double MaxHaptics = 5;

        /// the stream's per-eye size (the golden master's: what the user chose), the refresh rate, the constant bitrate in Mbps
        public double EyeW, EyeH, Bitrate;
        public int Fps;
        /// the encode profile (video.encode_profile, EncodeProfiles): "foveated" (ALVR's foveation warp), "qp-map" (the full frame with the encoder's QP map) or
        /// "full-frame" (the frame as rendered: no QP map, no mask)
        public string Profile = "foveated";
        /// ALVR's foveation warp is on (the "foveated" profile)
        public bool Foveated => EncodeProfiles.Name(Profile) == "foveated";
        /// the codec (video.codec): "hevc" or "av1" (the host builds AV1 only when the GPU encodes it)
        public string Codec = "hevc";
        /// HEVC unidirectional B-frames (video.hevc_unidir_b)
        public bool HevcUnidirB;
        /// an encode profile the forms do not offer ("session": video.encode_profile set by hand), as the file has it: shown read-only, and kept
        /// by Save (the profile and the session's foveation flag are not written). null = one of the three above, or the user chose one of them since
        public string LabProfile;
        /// centre size x, y, centre shift x, y, edge ratio x, y
        public double[] Foveation = new double[6];
        /// the six numbers are computed at every streamer start (a mask profile in force on a Vision Pro, MaskChoice): shown as the last start compiled them, never saved
        public bool FoveationComputed;
        public bool ChromaOn;
        /// the key colour, "rrggbb"
        public string IdleRgb = Chroma.DefaultRgb;
        public bool Audio, Mic, Mute;
        /// "process" or "device" (AppSettings.AudioCapture)
        public string AudioCapture = "process";
        /// the power plan's GUID, "" = leave the plan alone; null = not chosen in this form (the setting stays as it is)
        public string PowerPlan;
        /// the window's language (Lang.cs); null = unchanged
        public string UiLanguage;
        /// "Udp" or "Tcp"
        public string Protocol = "Udp";
        public double PacketSize, Haptics;
        /// the wizard's step only (Rules.WizardKeys): split encoding, frame generation, the recenter key
        public bool Split, FrameGen;
        public string RecenterKey = "End";
        /// the Settings window only: the paired headset's address as typed; null = not shown, empty or unchanged = nothing to do
        public string HeadsetIp;

        /// Where the two forms' saves differ. Kept as each form did it before the two implementations became one (1.5.4): whether they should differ is the owner's call.
        public sealed class Rules
        {
            /// a size that differs from the expected one is the user's own: it is kept whatever the bitrate (video.stream_size_manual) and becomes the declared
            /// resolution of the render choice (PipelineModel.SaveTypedEye); false: the size is the density reference only (SaveEyeChoice)
            public bool TypedSizeIsManual;
            /// foveation numbers that differ from the session's are the user's own (video.foveation_manual): the passive recompute leaves them alone
            public bool ChangedFoveationIsManual;
            /// after the save the stream size and the foveation are computed again for the new bitrate and rate (PictureEdgesFoveation.ApplyToFiles)
            public bool RecomputeStream;
            /// split encoding, frame generation and the recenter key are part of the form
            public bool WizardKeys;
        }
        public static readonly Rules SettingsWindow = new Rules { TypedSizeIsManual = true, ChangedFoveationIsManual = true, RecomputeStream = true, WizardKeys = false };
        public static readonly Rules Wizard = new Rules { TypedSizeIsManual = false, ChangedFoveationIsManual = false, RecomputeStream = false, WizardKeys = true };

        /// The current values: the session given (the golden master) and the settings.
        public static SettingsValues Load(AppSettings settings, Dictionary<string, object> s)
        {
            var v = new SettingsValues
            {
                EyeW = Json.Num(s, V + "transcoding_view_resolution.Absolute.width", 3648),
                EyeH = Json.Num(s, V + "transcoding_view_resolution.Absolute.height.content", 3200),
                Fps = (int)Json.Num(s, V + "preferred_fps", 90),
                Bitrate = Json.Num(s, V + "bitrate.mode.ConstantMbps", 250),
                Profile = EncodeProfiles.Offered(settings.EncodeProfile) ? EncodeProfiles.Name(settings.EncodeProfile) : "foveated",
                LabProfile = EncodeProfiles.Offered(settings.EncodeProfile) ? null : settings.EncodeProfile,
                Codec = settings.Codec, HevcUnidirB = settings.HevcUnidirB,
                Split = settings.SplitEncode, FrameGen = settings.FrameGen,
                ChromaOn = Chroma.Enabled(s), IdleRgb = Chroma.Rgb(s),
                Audio = Json.Bool(s, "session_settings.audio.game_audio.enabled", true),
                Mic = Json.Bool(s, "session_settings.audio.microphone.enabled", false),
                Mute = settings.MuteSpeakers, AudioCapture = settings.AudioCapture,
                Protocol = Json.Str(s, "session_settings.connection.stream_protocol.variant", "Udp") == "Tcp" ? "Tcp" : "Udp",
                PacketSize = Json.Num(s, "session_settings.connection.packet_size", 1400),
                Haptics = Json.Num(s, "session_settings.headset.controllers.content.haptics.content.intensity_multiplier", 1),
                RecenterKey = settings.RecenterKey,
            };
            try { var c = ColorTranslator.FromHtml("#" + v.IdleRgb); v.IdleRgb = $"{c.R:x2}{c.G:x2}{c.B:x2}"; } catch { v.IdleRgb = Chroma.DefaultRgb; }
            for (int k = 0; k < 6; k++) v.Foveation[k] = Json.Num(s, Fe + FoveationKeys[k], FoveationDefaults[k]);
            // 1.4-foundation F4: with a mask profile in force on the Vision Pro the numbers are the compiled ones
            v.FoveationComputed = MaskChoice.Computed(settings, MaskChoice.Profile(settings));
            if (v.FoveationComputed) v.Foveation = MaskChoice.Compiled(v.Foveation);
            return v;
        }

        /// Puts a proposal into the values (nothing is written until Save).
        public void Take(Proposal p)
        {
            EyeW = p.EyeW; EyeH = p.EyeH; Fps = (int)p.Fps; Bitrate = p.BitrateMbps; Profile = p.Encoding; Codec = p.Codec; Audio = p.Audio;
            LabProfile = null;   // a proposal is a choice of one of the three
            Split = true;   // on by default: a GPU with one engine simply ignores it
        }

        /// A proposal written over the current configuration without a form (the wizard: a Quest's first size, the candidate its tests run at, the interim
        /// proposal): what loading the wizard's panel, prefilling it and saving it writes. The power plan is not part of it. Returns null when saved, else the reason.
        public static string Write(AppSettings settings, Proposal p)
        {
            var v = Load(settings, Session.Load());
            v.Take(p);
            v.Limit();
            return v.Save(settings, Wizard);
        }

        /// The values inside the limits of the wizard's fields: what its number boxes would hold (for a configuration written without the form).
        public void Limit()
        {
            EyeW = Math.Max(WizardMinEye, Math.Min(Nvenc.MaxEyeWidth, EyeW)); EyeH = Math.Max(WizardMinEye, Math.Min(Nvenc.MaxEyeHeight, EyeH));
            Bitrate = Math.Max(MinBitrate, Math.Min(MaxBitrate, Bitrate));
            for (int k = 0; k < 6; k++) Foveation[k] = Math.Max(FoveationMin[k], Math.Min(FoveationMax[k], Foveation[k]));
            PacketSize = Math.Max(MinPacket, Math.Min(MaxPacket, PacketSize)); Haptics = Math.Max(0, Math.Min(MaxHaptics, Haptics));
        }

        /// Writes the values into the golden master and the settings, by the form's rules. Returns null when saved, else what to tell the user (nothing was saved).
        /// Both files are read again first, so only what the form owns changes: the session keeps anything edited meanwhile (e.g. pairing), and airframexr.json the
        /// keys another window saved since this form opened (`form` is the form's copy from then: it takes what was saved).
        public string Save(AppSettings form, Rules rules)
        {
            var s = Session.Load();
            var settings = new AppSettings();
            int w = (int)EyeW / 32 * 32, h = (int)EyeH;   // ALVR aligns widths to 32
            var tooBig = Nvenc.CheckEye(w, h);
            if (tooBig != null) return tooBig;
            var hsNow = Session.Headset(s); var ipTyped = (HeadsetIp ?? "").Trim();
            if (hsNow != null && ipTyped.Length > 0 && ipTyped != hsNow.Item3)
            {
                if (!System.Net.IPAddress.TryParse(ipTyped, out _)) return string.Format(L.SetValues_NotAnIpAddress, ipTyped);
                Session.Pair(s, hsNow.Item1, hsNow.Item2, ipTyped);   // the same headset at another address
                settings.HeadsetIp = ipTyped;
                Log.Write("INFO", $"headset address typed: {ipTyped}");
            }
            // the size the user chose is the density reference of the stream fit (docs/FOV_PIPELINE_OPTIM.md); SessionCompiler derives the stream size from it at every start
            if (rules.TypedSizeIsManual) PipelineModel.SaveTypedEye(s, settings, w, h); else PipelineModel.SaveEyeChoice(s, settings, w, h);
            Json.Set(s, V + "preferred_fps", (double)Fps);
            Json.Set(s, V + "bitrate.mode.variant", "ConstantMbps");
            Json.Set(s, V + "bitrate.mode.ConstantMbps", (int)Bitrate);
            bool keepProfile = LabProfile != null;   // neither of the two was chosen: the profile set by hand stays, and so does the session's flag (the "session" profile reads it)
            if (!keepProfile) Json.Set(s, V + "foveated_encoding.enabled", Foveated);
            if (!FoveationComputed)   // the compiled numbers shown with a mask are never the user's, and the golden master never takes them
            {
                if (rules.ChangedFoveationIsManual && Enumerable.Range(0, 6).Any(k => Math.Abs(Json.Num(s, Fe + FoveationKeys[k], FoveationDefaults[k]) - Foveation[k]) > 0.0005))
                    settings.FoveationManual = true;   // until a picture-edges choice is made again
                for (int k = 0; k < 6; k++) Json.Set(s, Fe + FoveationKeys[k], Foveation[k]);
            }
            Json.Set(s, "session_settings.audio.game_audio.enabled", Audio);
            Json.Set(s, "session_settings.audio.microphone.enabled", Mic);
            Json.Set(s, "session_settings.connection.stream_protocol.variant", Protocol);
            Json.Set(s, "session_settings.connection.packet_size", (int)PacketSize);
            Json.Set(s, "session_settings.headset.controllers.content.haptics.content.intensity_multiplier", Haptics);
            Chroma.Apply(s, settings, ChromaOn, IdleRgb);
            try { Session.Save(s); }
            catch (Exception e) { return L.SetValues_CannotWriteSession + e.Message; }
            if (!keepProfile) settings.EncodeProfile = EncodeProfiles.Name(Profile);
            settings.Codec = Codec;
            settings.HevcUnidirB = HevcUnidirB;
            if (rules.WizardKeys)
            {
                settings.SplitEncode = Split || (!keepProfile && !Foveated);   // the full-frame profile forces 3 strips whatever this says
                settings.FrameGen = FrameGen;
                settings.RecenterKey = (RecenterKey ?? "").Trim().Length > 0 ? RecenterKey.Trim() : "End";
            }
            settings.MuteSpeakers = Mute;
            settings.AudioCapture = AudioCapture == "device" ? "device" : "process";
            if (PowerPlan != null) settings.PowerPlan = PowerPlan;
            if (UiLanguage != null) settings.UiLanguage = UiLanguage;
            settings.Save();
            form.Root = settings.Root;
            if (rules.RecomputeStream) PipelineModel.PictureEdgesFoveation.ApplyToFiles(settings, false);   // a new bitrate or rate resizes the stream (and its foveation) now, as it will at the next start; hand-set sizes stay
            Log.Write("INFO", string.Format(CultureInfo.InvariantCulture, "settings saved: {0}x{1}/eye @ {2} Hz, {3:0.##} Mbps, {4}, split {5}, frame generation {6}, idle #{7}, audio {8}, {9}, debug {10}",
                w, h, Fps, Bitrate, settings.EncodeProfile, settings.SplitEncode, settings.FrameGen, settings.IdleRgb, Audio, Protocol, settings.Debug));
            return null;
        }
    }

    /// 1.4-foundation F4 (docs/PLAN_1_4_FOUNDATION.md), for the two settings forms: with the FOV card's profile in force and a mask in it, the Encoding radios read
    /// "Foveated from the mask of <profile>" (the default) and "Full frame, no warp, with the mask of <profile>"; on the Vision Pro the six foveation numbers are computed at every start, so they are
    /// shown as the last start compiled them (config\session.json), read-only, and never saved.
    public static class MaskChoice
    {
        public static string Reason => L.SetValues_MaskReason;
        // the two Encoding choices (2.0: both put more of the bitrate where you look; "Full frame" is the whole frame with the encoder's QP map, encode profile qp-map).
        // The radio texts must start with "Foveated" and "Full frame" (uitest --encoding-selftest, harness/mask_compile_check.py).
        public static string FovText => L.SetValues_FovText;
        public static string FullText => L.SetValues_FullText;
        public static string Explain => L.SetValues_ExplainBoth
            + L.SetValues_ExplainFullFrame;
        public static string EdgeRatioNote => L.SetValues_EdgeRatioNote;

        /// the line under the two radios that says what each choice does
        public static Label ExplainLine() => new Label { Text = Explain, AutoSize = true, ForeColor = Color.DimGray, Margin = new Padding(3, 2, 3, 3), MaximumSize = new Size(520, 0) };
        public static string ComputedReason => L.SetValues_ComputedReason;

        /// the profile whose mask drives the encoding, or null
        public static UserFov Profile(AppSettings st)
        {
            try { var u = PipelineModel.MaskEncoding.ProfileInForce(st); return u != null && u.HasMask ? u : null; }
            catch (Exception e) { Log.Write("WARN", "settings: the FoV profiles could not be read: " + e.Message); return null; }
        }

        /// the six numbers are computed (read-only, not to be saved)
        public static bool Computed(AppSettings st, UserFov u) => u != null && st.Kind == HeadsetKind.VisionPro;

        /// the six numbers as the last streamer start compiled them; `six` for whatever the compiled session does not hold
        public static double[] Compiled(double[] six)
        {
            var r = (double[])six.Clone();
            try
            {
                if (!File.Exists(Paths.Session)) return r;
                var c = Json.Load(Paths.Session);
                string[] keys = { "center_size_x", "center_size_y", "center_shift_x", "center_shift_y", "edge_ratio_x", "edge_ratio_y" };
                for (int k = 0; k < 6; k++) r[k] = Json.Num(c, "session_settings.video.foveated_encoding.content." + keys[k], r[k]);
            }
            catch (Exception e) { Log.Write("WARN", "settings: the compiled session could not be read: " + e.Message); }
            return r;
        }

        /// labels the two radios for the profile and locks the six fields when their numbers are computed
        public static void Label(UserFov u, bool computed, RadioButton fov, RadioButton full, NumericUpDown[] six)
        {
            fov.Text = u != null ? string.Format(L.SetValues_FoveatedFromMask, u.Name) : FovText;
            full.Text = u != null ? string.Format(L.SetValues_FullFrameWithMask, u.Name) : FullText;
            foreach (var n in six) n.Enabled = !computed;
            EdgeRatio(computed, fov, six);
        }

        /// the edge ratio is the warp's alone (the QP map follows the centre's size and shift, nvh_build_qp_map): greyed unless Foveated is chosen
        public static void EdgeRatio(bool computed, RadioButton fov, NumericUpDown[] six)
        {
            six[4].Enabled = six[5].Enabled = !computed && fov.Checked;
        }
    }

    /// The Encoding choice of the two settings forms when video.encode_profile is not one of the three they offer (SettingsValues.LabProfile): no radio is
    /// checked and a line under them names the profile; a save keeps it unless the user chooses one of the three.
    public sealed class LabProfileLine
    {
        public readonly Label Label = new Label { AutoSize = true, ForeColor = Color.DimGray, Margin = new Padding(3, 2, 3, 3), MaximumSize = new Size(520, 0), Visible = false };
        readonly RadioButton[] radios;   // in EncodeProfiles' order: foveated, qp-map, full-frame
        static readonly string[] Names = { "foveated", "qp-map", "full-frame" };
        string lab;
        public LabProfileLine(params RadioButton[] radios)
        {
            this.radios = radios;
            foreach (var r in radios) r.CheckedChanged += (s, e) => Show();
        }

        /// the loaded choice into the radios and the line
        public void Put(SettingsValues v)
        {
            lab = v.LabProfile;
            for (int k = 0; k < radios.Length; k++) radios[k].Checked = lab == null && Names[k] == EncodeProfiles.Name(v.Profile);
            Show();
        }

        /// the profile the radios say; null = none of them is checked
        public string Chosen { get { for (int k = 0; k < radios.Length; k++) if (radios[k].Checked) return Names[k]; return null; } }

        /// the profile a save keeps: the one set by hand, while none of the three was chosen; null = the radios decide
        public string Kept => lab != null && Chosen == null ? lab : null;

        /// after a save: a profile the choice replaced is gone from the file, and from the line
        public void Saved() { if (Kept == null) { lab = null; Show(); } }

        void Show()
        {
            Label.Visible = lab != null;
            if (lab != null) Label.Text = Kept != null ? string.Format(L.SetValues_LabProfile, lab)
                                                       : string.Format(L.SetValues_LabProfileReplaced, lab);
        }
    }

    /// The "Windows power plan while streaming" box of the two settings forms. The list of plans comes from powercfg.exe, read on the caller's thread as in
    /// 1.5.4. (Reading it on a pool thread was tried in the refactor after 1.5.4: a process that ended while that powercfg was starting hung at exit and left
    /// the powercfg.exe behind; every uitest self-test that builds a settings form did, harness/mask_compile_check.py found it.)
    public sealed class PowerPlanBox
    {
        readonly ComboBox box;
        List<PowerPlan.Plan> plans;
        public PowerPlanBox(ComboBox box) { this.box = box; }

        /// shows `current` (the plan's GUID, "" = none) once the list is there
        public void Show(string current)
        {
            Fill(PowerPlan.List(), current);
        }

        void Fill(List<PowerPlan.Plan> list, string current)
        {
            plans = list;
            box.Items.Clear(); box.Items.Add(L.SetValues_LeaveUnchanged);
            foreach (var p in plans) box.Items.Add(p.Name);
            var cur = plans.FindIndex(p => string.Equals(p.Guid, current, StringComparison.OrdinalIgnoreCase));
            box.SelectedIndex = cur >= 0 ? cur + 1 : 0;
            box.Enabled = true;
        }

        /// the chosen plan's GUID, "" for "(leave unchanged)"; null while the list is not there (or nothing is selected): the setting is not touched
        public string Value => plans == null || box.SelectedIndex < 0 ? null : box.SelectedIndex > 0 && box.SelectedIndex <= plans.Count ? plans[box.SelectedIndex - 1].Guid : "";
    }
}

namespace AirFrameXR
{
    /// The Encoding and foveation section of the two settings forms (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 5): the codec (HEVC, or AV1 when this GPU encodes
    /// it) and the foveation (Foveated: ALVR's warp; Full frame with QP map; Full frame as rendered), with the lines that say what the choices are computed from:
    /// the mask profile in use, the GPU, the last headset that connected. One class for SettingsPanel and Configure.
    public sealed class EncodingChoice
    {
        public readonly RadioButton Fov = new RadioButton { Text = MaskChoice.FovText, AutoSize = true };
        public readonly RadioButton QpMap = new RadioButton { Text = MaskChoice.FullText, AutoSize = true };
        public readonly RadioButton AsRendered = new RadioButton { Text = L.SetValues_AsRenderedText, AutoSize = true };
        public readonly RadioButton Hevc = new RadioButton { Text = "HEVC", AutoSize = true };
        public readonly RadioButton Av1 = new RadioButton { Text = "AV1", AutoSize = true };
        /// HEVC unidirectional B-frames: greyed with AV1 and on a GPU that reports no such capability (airframexr_gpu.json caps.unidir_b)
        public readonly CheckBox UnidirB = new CheckBox { Text = L.SetValues_HevcUnidirB, AutoSize = true };
        public readonly LabProfileLine Lab;
        readonly Label maskLine = Note(), codecLine = Note();
        /// the two cells: the foveation's radios with their lines, the codec's
        public readonly FlowLayoutPanel Foveation = Column(), Codec = Column();

        static Label Note() => new Label { AutoSize = true, ForeColor = Color.DimGray, Margin = new Padding(3, 2, 3, 3), MaximumSize = new Size(520, 0), Visible = false };
        static FlowLayoutPanel Column() => new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.TopDown, WrapContents = false, Margin = new Padding(0) };

        public EncodingChoice()
        {
            Ui.Exclusive(Fov, QpMap, AsRendered);
            Ui.Exclusive(Hevc, Av1);
            Lab = new LabProfileLine(Fov, QpMap, AsRendered);
            Foveation.Controls.AddRange(new Control[] { Fov, QpMap, AsRendered, Lab.Label, maskLine, MaskChoice.ExplainLine() });
            var radios = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0) };
            radios.Controls.AddRange(new Control[] { Hevc, Av1 });
            Codec.Controls.AddRange(new Control[] { radios, UnidirB, codecLine });
            Hevc.CheckedChanged += (s, e) => UnidirEnabled();
        }

        /// the values into the radios
        public void Put(SettingsValues v)
        {
            Lab.Put(v);
            (v.Codec == "av1" ? Av1 : Hevc).Checked = true;
            UnidirB.Checked = v.HevcUnidirB;
            UnidirEnabled();
        }

        void UnidirEnabled() => UnidirB.Enabled = Hevc.Checked && PipelineModel.ReadUnidirBCap() != false;

        /// the radios into the values
        public void Get(SettingsValues v)
        {
            v.Profile = Lab.Chosen ?? "foveated";
            v.LabProfile = Lab.Kept;
            v.Codec = Av1.Checked ? "av1" : "hevc";
            v.HevcUnidirB = UnidirB.Checked;
        }

        /// the profile chosen, or the one set by hand that a save keeps
        public string Profile => Lab.Kept ?? Lab.Chosen ?? "foveated";

        /// The labels for the mask profile in force (the radios name it, the line says what it drives), the six numbers' state, and the codec's line: AV1 is
        /// offered when this GPU encodes it (airframexr_gpu.json); the last headset that connected says whether it decodes AV1.
        public void Label(UserFov u, bool computed, NumericUpDown[] six)
        {
            MaskChoice.Label(u, computed, Fov, QpMap, six);
            maskLine.Text = u != null ? string.Format(L.SetValues_MaskLine, u.Name) : L.SetValues_MaskLineNone;
            maskLine.Visible = true;
            var gpu = PipelineModel.ReadAv1Encode();
            Av1.Enabled = gpu == true || Av1.Checked;   // a saved AV1 stays choosable away from: the host falls back to HEVC on this GPU and says so
            string line = "";
            if (gpu == false) line = L.SetValues_Av1NoGpu;
            else if (gpu == null) line = L.SetValues_Av1Unknown;
            else
            {
                var hs = Handshake.Last(out var name);
                if (hs != null && !string.IsNullOrEmpty(name)) line = string.Format(hs.EncAv1 ? L.SetValues_HeadsetAv1 : L.SetValues_HeadsetHevcOnly, name);
            }
            codecLine.Text = line;
            codecLine.Visible = line.Length > 0;
        }
    }
}
