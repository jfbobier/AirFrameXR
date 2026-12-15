// The setup wizard's data model: what the headset advertised (Handshake) and the rules of thumb for its family (HeadsetProfile), what a measurement is rated against
// (Targets, Rating, Reference), what the tests measured (Results) and the configuration proposed from all of it (Proposal).
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;

namespace AirFrameXR
{
    /// ALVR's VideoStreamingCapabilities as the headset sent them at the handshake (host event `client_capabilities`).
    public class Handshake
    {
        public string DisplayName = "", Hostname = "", Ip = "";
        public int PanelW = 3648, PanelH = 3200;
        public List<double> Rates = new List<double> { 90 };
        public int MicRate = 0;
        public bool Foveation = true, EncHigh = true, Enc10 = true, EncAv1 = false, Prefer10 = true, PreferFull = true, PreferHdr = false;
        public double Gamma = 1.0;
        public bool FromHeadset;   // false: the defaults of a Vision Pro (nothing was received)
        public HeadsetProfile Profile => HeadsetProfile.From(this);


        /// config\airframexr_headset.json: what the last headset that connected advertised (the host's client_capabilities event, saved by the streamer window and
        /// the wizard), for the settings' codec line (2.0.3). The headset's name is kept beside it.
        static string LastPath => System.IO.Path.Combine(Paths.Config, "airframexr_headset.json");
        public static void SaveLast(Dictionary<string, object> caps, string name)
        {
            try
            {
                if (caps == null) return;
                var d = new Dictionary<string, object>(caps) { ["airframexr_headset_name"] = name ?? "" };
                Json.Save(LastPath, d);
            }
            catch (Exception e) { Log.Write("WARN", "the headset's capabilities could not be saved: " + e.Message); }
        }
        /// the last headset's capabilities and its name; null when none was saved
        public static Handshake Last(out string name)
        {
            name = null;
            try
            {
                if (!System.IO.File.Exists(LastPath)) return null;
                var d = Json.Load(LastPath);
                name = Json.Str(d, "airframexr_headset_name", "");
                return From(d);
            }
            catch (Exception e) { Log.Write("WARN", "the headset's capabilities could not be read: " + e.Message); return null; }
        }

        public static Handshake From(Dictionary<string, object> caps)
        {
            var h = new Handshake { FromHeadset = true };
            if (caps == null) return h;
            if (caps.TryGetValue("default_view_resolution", out var r) && r is object[] a && a.Length >= 2) { h.PanelW = (int)Json.Number(a[0]); h.PanelH = (int)Json.Number(a[1]); }
            if (caps.TryGetValue("supported_refresh_rates", out var rr) && rr is object[] ra && ra.Length > 0)
                h.Rates = ra.Select(Json.Number).Where(x => x > 1).Select(x => Math.Round(x, 1)).Distinct().OrderBy(x => x).ToList();
            h.MicRate = caps.TryGetValue("microphone_sample_rate", out var m) ? (int)Json.Number(m) : 0;
            h.Foveation = Json.Bool(caps, "supports_foveated_encoding", true);
            h.EncHigh = Json.Bool(caps, "encoder_high_profile", true);
            h.Enc10 = Json.Bool(caps, "encoder_10_bits", true);
            h.EncAv1 = Json.Bool(caps, "encoder_av1", false);
            h.Prefer10 = Json.Bool(caps, "prefer_10bit", true);
            h.PreferFull = Json.Bool(caps, "prefer_full_range", true);
            h.PreferHdr = Json.Bool(caps, "prefer_hdr", false);
            h.Gamma = caps.TryGetValue("preferred_encoding_gamma", out var g) ? Json.Number(g) : 1.0;
            return h;
        }

        /// Headsets we have tuned: only the Vision Pro (the ALVR visionOS client names itself so).
        public bool IsVisionPro => DisplayName.IndexOf("Vision", StringComparison.OrdinalIgnoreCase) >= 0 || Hostname.EndsWith(".client.alvr");
        public string Vendor => IsVisionPro ? "Apple" : (DisplayName.IndexOf("Quest", StringComparison.OrdinalIgnoreCase) >= 0 ? "Meta" : L.WizModel_Unknown);
    }

    /// Per-headset rules of thumb (ALVR's docs and settings guide, forum guidance; see docs/CONFIGURE_WIZARD.md for the sources).
    public class HeadsetProfile
    {
        public string Family = "generic";            // avp | quest3 | quest2 | generic
        public string Label = L.WizModel_UnknownHeadset;
        public string CodecAdvice = L.WizModel_CodecHevc10Bit;
        public string WifiAdvice = L.WizModel_WifiGeneric;
        public bool Tuned;

        public static HeadsetProfile From(Handshake h)
        {
            var n = (h.DisplayName ?? "") + " " + (h.Hostname ?? "");
            if (h.IsVisionPro)
                return new HeadsetProfile
                {
                    Family = "avp", Label = "Apple Vision Pro", Tuned = true,
                    CodecAdvice = h.EncAv1 ? L.WizModel_CodecAvpAv1
                                           : L.WizModel_CodecAvpM2,
                    WifiAdvice = L.WizModel_WifiAvp,
                };
            if (System.Text.RegularExpressions.Regex.IsMatch(n, @"Quest\s*3", System.Text.RegularExpressions.RegexOptions.IgnoreCase))
                return new HeadsetProfile
                {
                    Family = "quest3", Label = "Meta Quest 3",
                    CodecAdvice = L.WizModel_CodecQuest3,
                    WifiAdvice = L.WizModel_WifiQuest3,
                };
            if (n.IndexOf("Quest", StringComparison.OrdinalIgnoreCase) >= 0)
                return new HeadsetProfile
                {
                    Family = "quest2", Label = "Meta Quest 2 / Pro",
                    CodecAdvice = L.WizModel_CodecQuest2,
                    WifiAdvice = L.WizModel_WifiQuest2,
                };
            return new HeadsetProfile { Label = string.IsNullOrEmpty(h.DisplayName) ? L.WizModel_UnknownHeadset : h.DisplayName };
        }
    }

    /// The targets that depend on the stream being sent: the bitrate it needs (bits per encoded pixel, WizardTargets) and its frame time. The fixed ones
    /// (encode, network, decode, latency) are WizardTargets, in Thresholds.cs.
    public class Targets
    {
        public double MinMbps, GoodMbps, FrameMs;

        public static Targets For(int encW, int encH, double fps)
        {
            var t = new Targets { FrameMs = 1000.0 / Math.Max(1, fps) };
            var pix = (double)Math.Max(1, encW) * Math.Max(1, encH) * Math.Max(1, fps);
            t.MinMbps = WizardTargets.MinBpp * pix / 1e6;
            t.GoodMbps = WizardTargets.GoodBpp * pix / 1e6;
            return t;
        }
    }

    public enum Rating { Unknown, Good, Ok, Poor }

    /// Rules of thumb that do not depend on the stream (the ones that do are in Targets). `bench\reference.json` next to configure.exe overrides any of them.
    public static class Reference
    {
        static readonly Dictionary<string, double> Defaults = new Dictionary<string, double>
        {
            ["encode_good"] = WizardTargets.EncodeGoodShare, ["encode_ok"] = WizardTargets.EncodeOkShare,         // encode p95 as a share of the frame time (with the 5-10 ms rule, Targets)
            ["loss_ok_per_s"] = WizardTargets.LossOkPerS,
            ["fps_good_share"] = WizardTargets.FpsGoodShare, ["fps_ok_share"] = WizardTargets.FpsOkShare,    // displayed fps / refresh rate
        };
        static Dictionary<string, double> table;

        public static double Get(string k)
        {
            if (table == null)
            {
                table = new Dictionary<string, double>(Defaults);
                try
                {
                    var f = System.IO.Path.Combine(Paths.Dir, "bench", "reference.json");
                    if (System.IO.File.Exists(f))
                        foreach (var kv in Json.Load(f)) table[kv.Key] = Convert.ToDouble(kv.Value, CultureInfo.InvariantCulture);
                }
                catch { }
            }
            return table.TryGetValue(k, out var v) ? v : 0;
        }

        public static Rating EncodeBudget(double p95, double frameMs)
        {
            if (p95 <= 0 || frameMs <= 0) return Rating.Unknown;
            var byTime = p95 < Get("encode_good") * frameMs ? Rating.Good : p95 < Get("encode_ok") * frameMs ? Rating.Ok : Rating.Poor;   // share of the frame time
            var byRule = p95 <= WizardTargets.EncodeGoodMs ? Rating.Good : p95 <= WizardTargets.EncodeOkMs ? Rating.Ok : Rating.Poor;                              // the 5-10 ms rule of thumb
            return (Rating)Math.Max((int)byTime, (int)byRule);
        }
        public static Rating Bitrate(double clean, Targets t) => clean <= 0 ? Rating.Unknown : clean >= t.GoodMbps ? Rating.Good : clean >= t.MinMbps ? Rating.Ok : Rating.Poor;
        public static Rating Loss(double perS) => perS < 0 ? Rating.Unknown : perS <= WizardTargets.LossGoodPerS ? Rating.Good : perS <= Get("loss_ok_per_s") ? Rating.Ok : Rating.Poor;
        public static Rating Latency(double ms) => ms <= 0 ? Rating.Unknown : ms <= WizardTargets.LatencyGoodMs ? Rating.Good : ms <= WizardTargets.LatencyOkMs ? Rating.Ok : Rating.Poor;
        public static Rating Decode(double ms) => ms <= 0 ? Rating.Unknown : ms <= WizardTargets.DecodeGoodMs ? Rating.Good : ms <= WizardTargets.DecodeOkMs ? Rating.Ok : Rating.Poor;
        public static Rating Network(double ms) => ms <= 0 ? Rating.Unknown : ms <= WizardTargets.NetworkGoodMs ? Rating.Good : ms <= WizardTargets.NetworkOkMs ? Rating.Ok : Rating.Poor;
        public static Rating FpsShare(double share) => share <= 0 ? Rating.Unknown : share >= Get("fps_good_share") ? Rating.Good : share >= Get("fps_ok_share") ? Rating.Ok : Rating.Poor;
    }

    /// What the tests measured (filled by the steps in TestRunner.cs; 0 = not measured).
    public class Results
    {
        public string GpuName = "", GpuArch = "", Driver = "";
        public int VramMb;
        public double EncodeP50, EncodeP95, BudgetMs; public bool EncodeFits; public int EncW, EncH, Engines;
        public string QualityLabel = ""; public double QualityEncodeP95, QualityPsnr; public int QualityEyeW, QualityEyeH;
        /// the benchmark's pick in the windows' words: the host's quality benchmark (tools/host/src/bench_quality.rs) calls the whole frame "no foveation", the Encoding
        /// choice is "Full frame" since 2.0 (the report keeps the host's label)
        public string QualityText => (QualityLabel ?? "").Replace("no foveation", "full frame");
        public double CleanMbps, LossPerS;
        public double TotalMs, EncoderMs, NetworkMs, DecodeMs, DecoderQueueMs, VsyncQueueMs, DisplayedFps;
        public string AudioNote = "";
        public string AudioNoteEn;   // AudioNote in English (2.0.2: the report and the log); null = AudioNote is English
        /// what Windows' process loopback heard of the scene's music during the scene test (peak 0..1; negative = not measured), and why it could not be measured
        public double AudioPeak = -1;
        public string AudioError;
        /// the person's answer to "did you hear the scene's music in the headset" (null = not asked)
        public bool? HeardMusic;
        public int SplitMode;    // the encoder test's split_encode_mode and the strips per frame it measured (>= 2 means split encoding engaged)
        public double Slices;
        // the scene test (the real pipeline with the headset's head pose)
        public double HeadSamplesPerS, HeadGapP95Ms, HeadYawRangeDeg, HeadMoveCm, SameTsPct, SceneAppFps, SliceLive;
        public bool SceneRan;
        // the scene test's last 30 seconds, frame generation x2 on (the streamer's own statistics): streamed and game fps, frames the headset showed,
        // the total latency, the synthesis that ran ("neural" or "edge") and the neural network's GPU time per run; FgHolds = the stream kept 95 % of the rate
        public bool FgRan, FgHolds;
        public string FgSynthesis = "";
        public double FgStreamFps, FgAppFps, FgDisplayedFps, FgTotalMs, FgNeuralMs;
        public int FgNeuralFailures;
    }

    /// The configuration proposed from the handshake and the tests, with a short reason for each value.
    public class Proposal
    {
        public int EyeW, EyeH;
        public double Fps, BitrateMbps;
        public bool Foveated = true, Audio = true;
        /// the encode profile proposed (EncodeProfiles); null = from Foveated (the warp, or the full frame with the QP map)
        public string EncodeProfile;
        public string Encoding => EncodeProfile ?? (Foveated ? "foveated" : "qp-map");
        /// the codec proposed: "hevc" or "av1" (docs/PLAN_CODEC_GENERIC_ENCODER.md 5: AV1 when the GPU encodes it and the headset decodes it)
        public string Codec = "hevc";
        readonly Dictionary<string, string> why = new Dictionary<string, string>();
        public string Why(string k) => why.TryGetValue(k, out var s) ? s : "";

        static int Align32(double w) => Math.Max(256, (int)(w / 32) * 32);

        /// The configuration of a community profile (profiles\\hmd_profiles.json) for one network variant: nothing is searched or scaled, the tests
        /// verify it. `scale` shrinks the resolution (the wizard's scale box), `fps` and `foveated` are the user's own choices on the previous page.
        /// The codec the wizard proposes (docs/PLAN_CODEC_GENERIC_ENCODER.md 5, owner 2026-12-15): AV1 when this GPU encodes it (airframexr_gpu.json, written at the
        /// streamer's start) and the headset decodes it (its handshake); otherwise HEVC, with the headset family's advice.
        public static string ChooseCodec(Handshake hs, out string why)
        {
            if (hs.EncAv1 && PipelineModel.ReadAv1Encode() == true) { why = L.WizModel_CodecAv1; return "av1"; }
            why = hs.Profile.CodecAdvice;
            return "hevc";
        }

        public static Proposal FromProfile(Handshake hs, HmdProfile prof, string variantId, double fps, double scale, bool foveated)
        {
            var v = prof.Variant(variantId);
            // what a profile leaves out is the headset's / ALVR's own default: the handshake's panel resolution, a rate the headset offers (90 if it can, else its highest)
            int bw = prof.EyeW > 0 ? prof.EyeW : hs.PanelW, bh = prof.EyeH > 0 ? prof.EyeH : hs.PanelH;
            double pfps = prof.Fps > 0 ? prof.Fps : (hs.Rates.Any(x => Math.Abs(x - 90) < 0.6) ? 90 : (hs.Rates.Count > 0 ? hs.Rates.Max() : 90));
            var p = new Proposal { EyeW = Align32(bw * scale), EyeH = Align32(bh * scale), Fps = fps > 0 ? fps : pfps, BitrateMbps = v.Mbps, Foveated = foveated, Audio = true };
            var src = string.Format(L.WizModel_ProfileQuoted, prof.DisplayName);
            p.why["fps"] = $"{p.Fps:0} Hz: " + (Math.Abs(p.Fps - pfps) < 0.5 ? string.Format(L.WizModel_TheProfile, src) : string.Format(L.WizModel_YourChoiceProfileUses, src, pfps));
            p.why["resolution"] = prof.EyeW > 0
                ? (scale >= 0.999 ? string.Format(L.WizModel_PerEyeTheProfile, p.EyeW, p.EyeH, src) : string.Format(L.WizModel_ScaledOfProfile, p.EyeW, p.EyeH, scale * 100, src, prof.EyeW, prof.EyeH))
                : string.Format(L.WizModel_PerEyeHeadsetDefault, p.EyeW, p.EyeH, src) + (scale >= 0.999 ? "" : string.Format(L.WizModel_ScaledTo, scale * 100));
            p.why["bitrate"] = string.Format(L.WizModel_BitrateProfileNetwork, p.BitrateMbps, src, v.Label);
            p.why["foveation"] = (foveated ? L.WizModel_FoveatedYourChoice : L.WizModel_FullFrameYourChoice) + string.Format(L.WizModel_TheProfileSpace, src) + (prof.Foveated ? L.WizModel_UsesFoveation : L.WizModel_UsesFullFrame);
            p.why["codec"] = $"{prof.Codec.ToUpperInvariant()}" + (prof.BitDepth > 0 ? $", {prof.BitDepth}-bit" : "") + (prof.Gamma > 0 ? $", gamma {prof.Gamma:0.0#}" : "") + $" (the {src}; what it leaves out stays at ALVR's default)";
            p.why["audio"] = L.WizModel_GameAudio;
            // the profile's codec when this PC and the headset can run it (a community profile records what it was tested with)
            p.Codec = prof.Codec == "av1" && hs.EncAv1 && PipelineModel.ReadAv1Encode() == true ? "av1" : "hevc";
            p.Profile = prof;
            return p;
        }

        public HmdProfile Profile;

        /// The most bitrate a proposal from these results can ask for: Build without a network result (twice the comfortable bitrate of the stream that is
        /// sent). The network test's ramp needs to go no higher (HostTests.RampSteps).
        public static double BitrateCeiling(Handshake hs, Results r, double chosenFps, bool? foveated = null)
        {
            var clean = r.CleanMbps; r.CleanMbps = 0;
            try { return Build(hs, r, chosenFps, foveated).BitrateMbps; } finally { r.CleanMbps = clean; }
        }

        /// `foveated`: the Encoding choice of the setup page (its Foveated box); null = Foveated whenever the headset supports it. Until 2.0 the choice was dropped
        /// here: a person who unticked the box got Foveated back in the proposal, with a bitrate sized for the foveated frame.
        /// The wizard's rule for the setup page's default (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 5): Full frame with QP map when the GPU has 2 or more NVENC engines
        /// (airframexr_gpu.json, split encode) and the headset's whole frame is within NVENC's width; the encoder test then says whether it encodes in time.
        public static bool WholeFrameProposed(Handshake hs) => PipelineModel.ReadEngines() >= 2 && hs.PanelW > 0 && hs.PanelW <= PipelineModel.MaxEyeWidth;

        /// `wholeFrameByRule`: the whole frame was the wizard's default, not the user's choice: when the encoder test (run on the whole frame) does not fit the
        /// period, the proposal falls back to Foveated (about a third of the pixels) and keeps the panel's size.
        public static Proposal Build(Handshake hs, Results r, double chosenFps, bool? foveated = null, bool wholeFrameByRule = false)
        {
            var fov = (foveated ?? hs.Foveation) && hs.Foveation;
            string fovWhy = null;
            var fellBack = false;
            if (!fov && wholeFrameByRule && hs.Foveation && r.EncodeP95 > 0 && r.BudgetMs > 0)
            {
                if (!r.EncodeFits) { fov = true; fellBack = true; fovWhy = string.Format(L.WizModel_WholeFrameTooSlow, r.EncodeP95, r.BudgetMs); }
                else fovWhy = string.Format(L.WizModel_WholeFrameFits, r.Engines, r.EncodeP95, r.BudgetMs);
            }
            var p = new Proposal();
            // refresh: the one the tests ran at, unless the encoder could not keep up with it: then the highest supported rate that it can
            var fps = chosenFps > 0 ? chosenFps : (hs.Rates.Count > 0 ? hs.Rates.Max() : 90);
            p.Fps = fps;
            p.why["fps"] = $"{fps:0} Hz: " + (hs.FromHeadset ? L.WizModel_RateYouChose + string.Join("/", hs.Rates.Select(x => x.ToString("0"))) : L.WizModel_Default);
            if (r.EncodeP95 > 0 && r.BudgetMs > 0 && !r.EncodeFits && !fellBack)   // a fall-back to Foveated keeps the rate: the test measured the whole frame
            {
                var lower = hs.Rates.Where(x => x < fps && r.EncodeP95 < Reference.Get("encode_ok") * 1000.0 / x).OrderByDescending(x => x).ToList();
                if (lower.Count > 0)
                {
                    p.Fps = lower[0];
                    p.why["fps"] = string.Format(L.WizModel_EncoderNeedsMore, p.Fps, r.EncodeP95, fps);
                }
            }
            // resolution: the panel's, scaled down only when the encoder cannot sustain it at this rate
            double sw = hs.PanelW, sh = hs.PanelH, share = 1;
            var budget = 1000.0 / p.Fps;
            if (r.QualityEyeW > 0 && r.QualityEyeH > 0)
            {
                // the quality benchmark measured real encodes of several resolutions on this GPU: its pick is the best picture that encodes in real time
                p.EyeW = r.QualityEyeW; p.EyeH = r.QualityEyeH;
                share = (double)p.EyeW / hs.PanelW;
                p.why["resolution"] = string.Format(L.WizModel_QualityBenchmarkPick, p.EyeW, p.EyeH, share * 100, r.QualityText, r.QualityEncodeP95, budget);
            }
            else if (r.EncodeP95 > 0 && r.EncodeP95 > Reference.Get("encode_ok") * budget && !fellBack)
            {
                share = GuardLimits.EncodeAxisScale(Reference.Get("encode_ok"), budget, r.EncodeP95);   // encode time follows the pixel count (the VR guard's rule too)
                share = Math.Max(0.4, Math.Min(1.0, share));
            }
            if (!(r.QualityEyeW > 0 && r.QualityEyeH > 0)) { p.EyeW = Align32(sw * share); p.EyeH = Align32(sh * share); }
            if (!(r.QualityEyeW > 0 && r.QualityEyeH > 0)) p.why["resolution"] = share >= 0.999
                ? string.Format(L.WizModel_PanelResolutionKeepsUp, hs.PanelW, hs.PanelH, r.EncodeP95, budget)
                : string.Format(L.WizModel_ScaledToOfPanel, share * 100, r.EncodeP95, budget);
            // bitrate: twice the rule-of-thumb target for the stream that is sent (the comfortable value with headroom), within what the link carried cleanly
            var fromBench = r.QualityEyeW > 0;   // the encoder test ran at another resolution than the proposal: estimate the encoded size
            var measured = r.EncW > 0 && !fromBench && !fellBack;   // a fall-back to Foveated: the test measured the whole frame, so estimate the foveated one
            var ew = measured ? r.EncW : (int)(p.EyeW * 2 * (fov ? 0.35 : 1.0));
            var eh = measured && r.EncH > 0 ? r.EncH : (int)(p.EyeH * (fov ? 0.52 : 1.0));
            var tg = Targets.For(ew, eh, p.Fps);
            var want = Math.Max(60, Math.Round(2 * tg.GoodMbps / 10) * 10);
            if (r.CleanMbps > 0)
            {
                p.BitrateMbps = Math.Min(want, Math.Max(30, r.CleanMbps));
                p.why["bitrate"] = r.CleanMbps >= want
                    ? string.Format(L.WizModel_BitrateTwiceRoom, p.BitrateMbps, tg.GoodMbps, ew, eh, p.Fps, r.CleanMbps)
                    : string.Format(L.WizModel_BitrateAllLinkCarried, p.BitrateMbps, tg.GoodMbps, ew, eh, p.Fps);
            }
            else { p.BitrateMbps = want; p.why["bitrate"] = string.Format(L.WizModel_BitrateTwiceNoTest, want, tg.GoodMbps, ew, eh, p.Fps); }
            p.Foveated = fov;
            p.Codec = ChooseCodec(hs, out var codecWhy);
            p.why["codec"] = codecWhy;
            p.why["foveation"] = fovWhy ?? (!hs.Foveation ? L.WizModel_FovNotAdvertised
                : fov ? L.WizModel_FovRecommended
                : L.WizModel_FullFrameYourChoiceEngines);
            p.Audio = true;
            p.why["audio"] = hs.MicRate > 0 ? string.Format(L.WizModel_GameAudioMic, hs.MicRate) : L.WizModel_GameAudio;
            return p;
        }
    }
}
