// The settings the programs share: AppSettings (config\airframexr.json, AirFrameXR's own), Session (the golden master of the ALVR settings, config\session.base.json),
// the headset family read from its name, the chroma key, the encoder's size limits and the Windows power plan.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;

namespace AirFrameXR
{
    public enum HeadsetKind { None, VisionPro, Quest, Other }

    /// What a headset is called before it has told us: from the name its app announces on the network (docs: the visionOS client announces "NNNN.client.alvr",
    /// the ALVR client core, so a Quest and other Android clients, "<words>.client"). Once connected the real name comes from the handshake.
    public static class HeadsetNames
    {
        public static string FromHost(string host) => host.EndsWith(".client.alvr") ? "Apple Vision Pro" : host.EndsWith(".client") ? "Headset (Quest or other ALVR client)" : host;
    }

    /// The encode profiles (video.encode_profile; tools/host/src/nvidia_profile.rs). The Settings forms offer three (2.0.3, docs/PLAN_CODEC_GENERIC_ENCODER.md 5):
    /// "foveated" (optional peripheral warp) and "qp-map" (the whole frame in 3 strips, foveated by the encoder's QP map alone), both with the mask of the
    /// profile in use, and "full-frame" (the whole frame as rendered: no warp, no QP map, no mask). "full-split" (the old name of that last one) was retired on
    /// 2026-12-04 and is read as "qp-map", here and by the host, so no saved file changes meaning. Set by hand in airframexr.json: "session".
    public static class EncodeProfiles
    {
        /// the name as the host reads it: full_split, qp_map and full_frame too, the retired full-split as qp-map
        public static string Name(string p) { var n = (p ?? "").Replace('_', '-'); return n == "full-split" ? "qp-map" : n; }
        /// one of the three the Settings forms offer; anything else ("session") is shown as it is and kept by a save
        public static bool Offered(string p) => Name(p) == "foveated" || Name(p) == "qp-map" || Name(p) == "full-frame";
        /// geometry: the whole frame goes to the encoder (no foveation warp, 3 strips): qp-map and full-frame
        public static bool WholeFrame(string p) => Name(p) == "qp-map" || Name(p) == "full-frame";
        /// the frame as rendered: no QP map and no mask (full-frame)
        public static bool AsRendered(string p) => Name(p) == "full-frame";
    }

    /// config\airframexr.json: AirFrameXR's own settings (the ALVR ones stay in session.base.json).
    public class AppSettings
    {
        /// settings that were removed in 1.0.1 (they measured no benefit): dropped from the file at the next save
        static readonly string[] Retired = { "send_pacing", "intake_depth", "pick_policy", "client_queue_drain", "follow_client_rate", "boundary_offset_ms", "frame_gen_flow_scale",
            "frame_gen_hold_age", "frame_gen_perf", "frame_gen_lag_ms", "gpu_sched_class" };
        public Dictionary<string, object> Root = Load();
        static Dictionary<string, object> Load() { var r = Json.Load(Paths.Settings); foreach (var k in Retired) Json.Remove(r, "video." + k); return r; }
        public string HeadsetHost { get => Json.Str(Root, "headset.hostname", ""); set => Json.Set(Root, "headset.hostname", value); }
        public string HeadsetName { get => Json.Str(Root, "headset.name", ""); set => Json.Set(Root, "headset.name", value); }
        /// Which headset family the last seen name belongs to (docs/ARCHITECTURE.md "Field of view in 1.4"): Quest = Quest 3 / Pro / 2, our client or the stock one; "" = none seen yet.
        public static HeadsetKind KindOf(string name)
        {
            if (string.IsNullOrEmpty(name)) return HeadsetKind.None;
            if (name.IndexOf("Quest", StringComparison.OrdinalIgnoreCase) >= 0 || name.IndexOf("Oculus", StringComparison.OrdinalIgnoreCase) >= 0 || name.IndexOf("Meta", StringComparison.OrdinalIgnoreCase) >= 0) return HeadsetKind.Quest;
            if (name.IndexOf("Apple", StringComparison.OrdinalIgnoreCase) >= 0 || name.IndexOf("Vision", StringComparison.OrdinalIgnoreCase) >= 0) return HeadsetKind.VisionPro;
            return HeadsetKind.Other;
        }
        public HeadsetKind Kind => KindOf(HeadsetName);
        public string HeadsetIp { get => Json.Str(Root, "headset.ip", ""); set => Json.Set(Root, "headset.ip", value); }
        /// the codec (video.codec, 2.0.3): "hevc" (the default) or "av1"; the host builds AV1 only when this GPU encodes it (airframexr_gpu.json av1_encode)
        /// HEVC unidirectional B-frames (video.hevc_unidir_b, owner 2026-12-15): a little sharper (about +0.4 dB on the RTX 5090), a slightly longer encode; HEVC only
        public bool HevcUnidirB { get => Json.Bool(Root, "video.hevc_unidir_b", false); set => Json.Set(Root, "video.hevc_unidir_b", value); }
        public string Codec { get => Json.Str(Root, "video.codec", "hevc") == "av1" ? "av1" : "hevc"; set => Json.Set(Root, "video.codec", value == "av1" ? "av1" : "hevc"); }
        public string EncodeProfile { get => Json.Str(Root, "video.encode_profile", "qp-map"); set => Json.Set(Root, "video.encode_profile", value); }
        /// the synthesis the streamer draws generated frames with: "neural" (the default) or "edge"; edge on a GPU before the RTX 40 series whatever the file says (2.0.7:
        /// the FP8 network does not run there and the streamer falls back to edge by itself; SystemCheck.NeuralSupported)
        public string FrameGenSynthesis { get => SystemCheck.NeuralSupported == false ? "edge" : Json.Str(Root, "video.frame_gen_synthesis", "neural"); set => Json.Set(Root, "video.frame_gen_synthesis", value); }
        /// the Statistics page deletes the records of games whose exe no longer exists (on by default)
        public bool AutoDeleteGameLogs { get => Json.Bool(Root, "logs.auto_delete_uninstalled", true); set => Json.Set(Root, "logs.auto_delete_uninstalled", value); }
        /// the wizard asked the chroma-key question once (every headset, the Vision Pro included since the AirFrameXR client): the answer is in session.json, this only stops the repeat
        public bool ChromaAsked { get => Json.Bool(Root, "chroma.asked", false); set => Json.Set(Root, "chroma.asked", value); }
        /// the key that recentres while playing (the streamer polls it): End by default; "off" disables
        public string RecenterKey { get => Json.Str(Root, "controls.recenter_key", "End"); set => Json.Set(Root, "controls.recenter_key", value); }
        /// the Windows desktop on a virtual screen between games, the right hand (pinch = click) as the mouse; on by default while chroma-key passthrough is off (the idle frame is the room otherwise), until the user chooses
        public bool MirrorDesktop { get => Json.Get(Root, "display.mirror_desktop") != null ? Json.Bool(Root, "display.mirror_desktop", false) : !Chroma.Enabled(Session.Load()); set => Json.Set(Root, "display.mirror_desktop", value); }
        /// NVENC split-frame encoding ("3" = one strip per engine, up to 3; "off"): on by default, the reason the project exists on a multi-engine GPU
        public bool SplitEncode { get => Json.Str(Root, "video.split_encode", "3") != "off"; set => Json.Set(Root, "video.split_encode", value ? "3" : "off"); }
        public string IdleRgb { get => Json.Str(Root, "video.idle_rgb", Chroma.DefaultRgb); set => Json.Set(Root, "video.idle_rgb", value); }
        /// frame generation (docs/FRAME_GENERATION.md): the game renders every other frame, the streamer interpolates the one in between (off by default)
        public bool FrameGen { get => Json.Bool(Root, "video.frame_gen", false); set => Json.Set(Root, "video.frame_gen", value); }
        // frame generation rate: "half" (x2, default) | "third" (x3): the game's rate as a fraction of the display rate, the streamer generates the
        // frames in between (docs/FRAME_GENERATION.md); an older "two_thirds" / "uncapped" runs at half
        public string FrameGenRate { get => Json.Str(Root, "video.frame_gen_rate", "half"); set => Json.Set(Root, "video.frame_gen_rate", value); }
        /// the streamer's override of the field of view the game is told (Advanced settings, Field of view): on/off and the tangents per edge (outer = away from the nose,
        /// inner, upper, lower; 0 = not set); the headset's own when off
        public bool FovOverride => Json.Bool(Root, "video.fov_override", false);
        public double FovOuter => Json.Num(Root, "video.fov_outer", 0);
        public double FovInner => Json.Num(Root, "video.fov_inner", 0);
        public double FovUpper => Json.Num(Root, "video.fov_upper", 0);
        public double FovLower => Json.Num(Root, "video.fov_lower", 0);
        /// why ReadClientFov returns null (docs/FOV_CONTRACT_PLAN.md section 9: the saved box was sometimes not read, and nothing said why); null when it reads
        public static string ClientFovProblem()
        {
            var p = Path.Combine(Paths.Config, "airframexr_views.json");
            try
            {
                if (!File.Exists(p)) return "config\\airframexr_views.json is missing";
                var d = Json.Load(p);
                var a = Json.Get(d, "fov_tan") as System.Collections.IList;
                if (a == null || a.Count < 8) return "config\\airframexr_views.json has no 8 fov_tan values (" + File.ReadAllText(p).Trim() + ")";
                var vals = new double[8];
                for (int i = 0; i < 8; i++) vals[i] = Convert.ToDouble(a[i], CultureInfo.InvariantCulture);
                if (vals.Any(x => double.IsNaN(x) || !(x > 0))) return "config\\airframexr_views.json has a value not above 0: " + string.Join(" / ", vals.Select(x => x.ToString("0.000", CultureInfo.InvariantCulture)));
                return null;
            }
            catch (Exception e) { return "config\\airframexr_views.json unreadable: " + e.Message; }
        }

        /// The headset's tangents as the host saved them at its last connection (config\airframexr_views.json: left eye l r u d, right eye l r u d), per edge averaged over the eyes
        /// (outer, inner, upper, lower); null when the file is missing or unusable (ClientFovProblem says why).
        public static double[] ReadClientFov()
        {
            try
            {
                var f = Json.Doubles(Json.Load(Path.Combine(Paths.Config, "airframexr_views.json")), "fov_tan", 8);
                if (f == null || f.Any(x => double.IsNaN(x) || !(x > 0))) return null;
                return new[] { (f[0] + f[5]) / 2, (f[1] + f[4]) / 2, (f[2] + f[6]) / 2, (f[3] + f[7]) / 2 };
            }
            catch { return null; }
        }

        /// The box the headset declares by itself (outer, inner, upper, lower, the eyes averaged), for sizing a stream with no box sent to its app; null when none is known.
        /// 2.0.5 (audit 2026-12-17, Q1): a 1.4 app declares the box the streamer sends it (a restriction), and that box was all config\airframexr_views.json kept,
        /// so the first start after the restriction was switched off sized the stream for the restriction's box (1920 x 2368 instead of 3648 x 3200 per eye on
        /// Balanced). The 2.0.5 host keeps the headset's own views apart (own_fov_tan) and says which box its last views were declared for (sent_box). A file
        /// from an older host has only the last views: they count unless they are the box this window sent (video.client_box) or the restriction's tangents.
        public static double[] ReadOwnFov(AppSettings st)
        {
            try
            {
                var d = Json.Load(Path.Combine(Paths.Config, "airframexr_views.json"));
                double[] Avg(double[] f) => f == null || f.Any(x => double.IsNaN(x) || !(x > 0)) ? null : new[] { (f[0] + f[5]) / 2, (f[1] + f[4]) / 2, (f[2] + f[6]) / 2, (f[3] + f[7]) / 2 };
                var own = Avg(Json.Doubles(d, "own_fov_tan", 8));
                if (own != null) return own;
                if (Json.Get(d, "sent_box") != null) return null;   // the last views were the box sent, and no own views were seen yet
                var last = Avg(Json.Doubles(d, "fov_tan", 8));
                if (last == null || st == null) return last;
                bool Near(double[] a) => a != null && a.Length >= 4 && Enumerable.Range(0, 4).All(k => Math.Abs(a[k] - last[k]) <= 0.011);
                var sent = Json.Doubles(st.Root, "video.client_box", 4);
                var caps = PipelineModel.StreamDensity.AvpBoxAtFov1;
                var restriction = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
                var rcap = restriction.All(x => x > 0.05) ? Enumerable.Range(0, 4).Select(k => Math.Round(Math.Min(restriction[k], caps[k]), 4)).ToArray() : null;
                return Near(sent) || Near(rcap) ? null : last;
            }
            catch { return null; }
        }

        /// the headset's own tangents (outer, inner, upper, lower) the override was made for; null = saved before this was recorded (applies to any headset)
        public double[] FovFor => Json.Doubles(Root, "video.fov_for", 4);
        /// the headset (settings name at the time) the override was saved for; "" = saved before this was recorded
        public string FovForHeadset => Json.Str(Root, "video.fov_for_headset", "");
        /// The saved override fits the connected headset. The same headset keeps its absolute tangents whatever box its app declares (a client update can
        /// change the box's shape: the AirFrameXR client's ceiling of docs/FOV_CLIENT_CEILING.md), so when both names are known they decide; otherwise the
        /// shape rule: every edge in the same ratio within 5 % (the headset app's own FoV scale, a uniform factor, keeps it; a Quest's box does not).
        public bool FovFits(double[] current)
        {
            var f = FovFor; if (f == null || current == null) return true;
            var made = FovForHeadset; var now = HeadsetName;
            if (made.Length > 0 && now.Length > 0) return made == now;
            var r = Enumerable.Range(0, 4).Select(i => current[i] / f[i]).ToList();
            if (r.Max() <= 1.05 * r.Min()) return true;
            // an override saved by 1.1.x (no name recorded) on the AirFrameXR client's first box, seen now with that client's ceiling (another shape, the same headset;
            // docs/FOV_CLIENT_CEILING.md): the one known transition, so it fits; everything else that changed shape is treated as another headset
            return Near(f, FirstClientBox) && Near(current, ClientCeiling);
        }
        static readonly double[] FirstClientBox = { 0.956, 0.946, 0.915, 0.772 }, ClientCeiling = { 1.045, 0.800, 0.759, 0.871 };
        static bool Near(double[] a, double[] b) => Enumerable.Range(0, 4).All(i => Math.Abs(a[i] - b[i]) <= 0.03 * b[i]);
        /// 0..1: where the game's render size sits between the floor (the stream's pixel density over the restricted view) and the stream's eye size; 0 = the floor
        public double FovRenderQuality => Math.Max(0, Math.Min(1, Json.Num(Root, "video.fov_render_quality", 0)));
        public double FrameGenCapFps { get => Json.Num(Root, "video.frame_gen_cap_fps", 0); set => Json.Set(Root, "video.frame_gen_cap_fps", value); }
        /// the user edited the foveation numbers by hand (Settings): the passive recompute from the picture edges (PictureEdgesFoveation) leaves them alone; choosing a picture
        /// edges profile, or finishing a fit, computes them again and clears this
        public bool FoveationManual { get => Json.Bool(Root, "video.foveation_manual", false); set { if (value) Json.Set(Root, "video.foveation_manual", true); else Json.Remove(Root, "video.foveation_manual"); } }
        /// the user typed a stream size in Settings: it is kept (the size no longer follows the bitrate), but the foveation is still computed for it; typing the size the bitrate would give clears it
        public bool StreamSizeManual { get => Json.Bool(Root, "video.stream_size_manual", false); set { if (value) Json.Set(Root, "video.stream_size_manual", true); else Json.Remove(Root, "video.stream_size_manual"); } }
        /// the resolution the user declared in Settings (per eye): what the game would render without the restriction, and the 100 % of the render choice; null = the headset profile's own (3648 x 3200 for a Vision Pro)
        /// a per-eye size saved as [width, height]: null when absent or not two numbers above 0
        int[] EyeSize(string path) { var v = Json.Ints(Root, path, 2); return v != null && v[0] > 0 && v[1] > 0 ? v : null; }
        public int[] RenderReferenceEye
        {
            get => EyeSize("video.render_reference_eye");
            set { if (value == null) Json.Remove(Root, "video.render_reference_eye"); else Json.Set(Root, "video.render_reference_eye", value.Select(x => (object)(double)x).ToList()); }
        }
        /// "Spend the savings on quality": the game's render size as a percentage of the pixels the restricted box would have at the declared resolution (100 = pixel for pixel); 0 = off (the minimum: the stream's own density)
        public double RenderSpendPct { get => Json.Num(Root, "video.render_spend_pct", 0); set { if (value > 0) Json.Set(Root, "video.render_spend_pct", Math.Round(value, 1)); else Json.Remove(Root, "video.render_spend_pct"); } }
        /// "allow above 100 %": supersampling, up to the stream's own size; off = at most pixel for pixel
        public bool RenderAboveStream { get => Json.Bool(Root, "video.render_allow_above", false); set { if (value) Json.Set(Root, "video.render_allow_above", true); else Json.Remove(Root, "video.render_allow_above"); } }
        /// "Keep the stream as big as the whole panel's": the stream is sized for the whole panel the headset asks for at FoV 1 (what the bitrate pays for there), whatever box the headset declares,
        /// so a smaller declared view (the client's FoV Scale) spends the same pixels on less angle: denser, as the stock client does; off (default) = the size follows the declared box
        public bool StreamKeepPanelSize { get => Json.Bool(Root, "video.stream_keep_panel_size", false); set { if (value) Json.Set(Root, "video.stream_keep_panel_size", true); else Json.Remove(Root, "video.stream_keep_panel_size"); } }
        /// the stream fit (docs/FOV_PIPELINE_OPTIM.md): size the stream from the saved density over whatever box the headset declares (a client that declares the
        /// calibrated window then gets a smaller frame at the same pixels per degree); the reference is the eye size the user chose and the box the headset declared then
        public bool StreamFitWindow { get => Json.Bool(Root, "video.stream_fit_window", false); set { if (value) Json.Set(Root, "video.stream_fit_window", true); else Json.Remove(Root, "video.stream_fit_window"); } }
        public int[] StreamReferenceEye
        {
            get => EyeSize("video.stream_reference_eye");
            set { if (value == null) Json.Remove(Root, "video.stream_reference_eye"); else Json.Set(Root, "video.stream_reference_eye", value.Select(x => (object)(double)x).ToList()); }
        }
        public double[] StreamReferenceFov
        {
            get { var v = Json.Doubles(Root, "video.stream_reference_fov", 4); return v != null && v.All(x => x > 0) ? v : null; }
            set { if (value == null) Json.Remove(Root, "video.stream_reference_fov"); else Json.Set(Root, "video.stream_reference_fov", value.Select(x => (object)Math.Round(x, 4)).ToList()); }
        }
        // docs/FRAME_GENERATION.md "Game profiles": the launcher sets the rate from the game's recorded runs on the connected headset (on by default)
        public bool FrameGenRecommended { get => Json.Bool(Root, "video.frame_gen_recommended", false); set => Json.Set(Root, "video.frame_gen_recommended", value); }
        /// the GPU keepalive duty in % (a small load that keeps a laptop GPU out of its idle power state; the host reads it at start); 0 = off
        public int GpuKeepalive { get => (int)Json.Num(Root, "video.gpu_keepalive", 0); set => Json.Set(Root, "video.gpu_keepalive", (double)value); }
        /// the Windows power plan the streamer switches to while it runs (a GUID; "" = leave it alone); the plan that was active comes back when the streamer closes
        public string PowerPlan { get => Json.Str(Root, "system.power_plan", ""); set => Json.Set(Root, "system.power_plan", value); }
        /// the window's language (Lang.cs): "en", "zh-Hans", "fr", "es", "it", "ru", "pt"; "" = not chosen yet (the first start may ask)
        public string UiLanguage { get => Json.Str(Root, "system.ui_language", ""); set => Json.Set(Root, "system.ui_language", value); }
        /// the PC's own output is muted while the streamer routes the game audio to the virtual cable (on by default)
        public bool MuteSpeakers { get => Json.Bool(Root, "audio.mute_pc", true); set => Json.Set(Root, "audio.mute_pc", value); }
        /// how the game audio is captured: "process" = Windows' process loopback (no virtual cable, the default output stays as it is), "device" = the VB-CABLE path
        /// (the streamer makes the cable the default output, ALVR captures it)
        public string AudioCapture { get => Json.Str(Root, "audio.capture", "process") == "device" ? "device" : "process"; set => Json.Set(Root, "audio.capture", value == "device" ? "device" : "process"); }
        public bool HmdDebug { get => Json.Bool(Root, "logs.hmd_debug", false); set => Json.Set(Root, "logs.hmd_debug", value); }
        public bool Debug { get => Json.Bool(Root, "debug", false); set => Json.Set(Root, "debug", value); }
        /// display (live in AirFrameXR.exe): gamma 1.2 prefilled (users' AVP experience with ALVR), the rest neutral
        public const double DefaultGamma = 1.2;
        public double Gamma { get => Json.Num(Root, "display.gamma", DefaultGamma); set => Json.Set(Root, "display.gamma", value); }
        public double Brightness { get => Json.Num(Root, "display.brightness", 0); set => Json.Set(Root, "display.brightness", value); }
        public double Contrast { get => Json.Num(Root, "display.contrast", 0); set => Json.Set(Root, "display.contrast", value); }
        public double Saturation { get => Json.Num(Root, "display.saturation", 0); set => Json.Set(Root, "display.saturation", value); }
        public double Sharpening { get => Json.Num(Root, "display.sharpening", 0); set => Json.Set(Root, "display.sharpening", value); }
        public bool HasDisplay => Json.Get(Root, "display.gamma") != null;
        /// headset height above the floor handed to games (m), re-anchored live; 1.3 = a seated adult. 0 = the headset's floor estimate
        public const double DefaultHeight = 1.3;
        public double Height { get => Json.Num(Root, "headset.height_m", DefaultHeight); set => Json.Set(Root, "headset.height_m", value); }
        /// "auto" = the headset's own floor estimate (height 0 to the engine), "manual" = Height. Someone who already set a height stays on manual; a new user starts on auto.
        public string HeightMode
        {
            get { var m = Json.Str(Root, "display.height_mode", ""); return m == "auto" || m == "manual" ? m : (Json.Get(Root, "headset.height_m") == null || Json.Num(Root, "headset.height_m", 0) <= 0 ? "auto" : "manual"); }
            set => Json.Set(Root, "display.height_mode", value);
        }
        /// Writes this whole tree (atomic). Right for a tree loaded just before; a window that kept its copy since it opened saves through Change, or another
        /// window's keys go back to what they were then.
        public void Save() => Json.Save(Paths.Settings, Root);

        /// One change to the file as it is now: loaded, changed by `mutate`, saved (atomic). Only the keys `mutate` writes change, whatever the other windows
        /// saved since the caller read the file (the streamer, the Settings window, Advanced and the FOV card are open together). Returns what was saved.
        public static AppSettings Update(Action<AppSettings> mutate)
        {
            var st = new AppSettings();
            mutate(st);
            st.Save();
            return st;
        }

        /// The same for a window that keeps a copy for what it shows: the change goes into this copy and, alone, into the file (Update). `mutate` runs twice, on
        /// two trees: it only sets keys.
        public void Change(Action<AppSettings> mutate)
        {
            mutate(this);
            Update(mutate);
        }
    }

    public static class Session
    {
        /// The golden master (config\session.base.json): what the windows show and edit. Created once from the session an older install had (its stream size put back to the
        /// resolution the user chose: before the golden master the stream fit overwrote it), else from session.default.json.
        public static Dictionary<string, object> Load()
        {
            if (!File.Exists(Paths.SessionBase))
            {
                if (File.Exists(Paths.Session))
                {
                    var old = Json.Load(Paths.Session);
                    var chosen = new AppSettings().StreamReferenceEye;
                    if (chosen != null) SetStreamEye(old, chosen[0], chosen[1]);
                    Json.Save(Paths.SessionBase, old);
                }
                else if (File.Exists(Paths.SessionDefault)) File.Copy(Paths.SessionDefault, Paths.SessionBase);
            }
            return Json.Load(Paths.SessionBase);
        }

        /// The stream's per-eye size everywhere the Settings panel writes it (both resolution keys, Absolute). Not ALVR's negotiated cache (openvr_config): since
        /// 2.0.3 the host builds the stream from these settings and nothing of ours reads the cache.
        public static void SetStreamEye(Dictionary<string, object> session, int w, int h)
        {
            foreach (var k in new[] { "session_settings.video.transcoding_view_resolution", "session_settings.video.emulated_headset_view_resolution" })
            {
                Json.Set(session, k + ".variant", "Absolute");
                Json.Set(session, k + ".Absolute.width", w);
                Json.Set(session, k + ".Absolute.height.set", true);
                Json.Set(session, k + ".Absolute.height.content", h);
            }
        }

        /// Writes the golden master (atomic). The streamer's session.json is not written by the windows: SessionCompiler makes it at the next start.
        public static void Save(Dictionary<string, object> s) => Json.Save(Paths.SessionBase, s);

        /// (hostname, display name, ip) of the trusted headset, or null.
        public static Tuple<string, string, string> Headset(Dictionary<string, object> s)
        {
            if (!(Json.Get(s, "client_connections") is Dictionary<string, object> cc)) return null;
            foreach (var kv in cc)
            {
                if (!(kv.Value is Dictionary<string, object> c) || !(c.TryGetValue("trusted", out var t) && t is bool tb && tb)) continue;
                var ip = c.TryGetValue("current_ip", out var cur) && cur is string cs && cs.Length > 0 ? cs
                       : (c.TryGetValue("manual_ips", out var m) && m is object[] a && a.Length > 0 ? a[0] as string : "");
                return Tuple.Create(kv.Key, c.TryGetValue("display_name", out var n) ? n as string ?? kv.Key : kv.Key, ip ?? "");
            }
            return null;
        }

        /// Pairs exactly one headset: trusted, dialled at `ip` (ALVR still re-finds it by name if its address changes).
        public static void Pair(Dictionary<string, object> s, string hostname, string name, string ip)
        {
            s["client_connections"] = new Dictionary<string, object>
            {
                [hostname] = new Dictionary<string, object>
                {
                    ["display_name"] = name, ["current_ip"] = ip, ["manual_ips"] = new object[] { ip }, ["trusted"] = true,
                    ["connection_state"] = "Disconnected",
                },
            };
        }
    }

    /// Chroma-key passthrough: the headset turns the idle colour into the room. It is optional and off by default; the key colour lives in session.json (what the ALVR
    /// client keys), the same colour is what the streamer shows between games. Off: the streamer's idle frame is black, and the desktop mirror is on unless chosen otherwise.
    public static class Chroma
    {
        public const string DefaultRgb = "00ff00";
        const string P = "session_settings.video.passthrough.";
        public static bool Enabled(Dictionary<string, object> s) => Json.Bool(s, P + "enabled", false);
        /// the key colour as "rrggbb"
        public static string Rgb(Dictionary<string, object> s) => $"{(int)Json.Num(s, P + "content.RgbChromaKey.red", 0):x2}{(int)Json.Num(s, P + "content.RgbChromaKey.green", 255):x2}{(int)Json.Num(s, P + "content.RgbChromaKey.blue", 0):x2}";
        /// Sets passthrough on or off in `s` (not saved) and the idle colour in `st` (not saved): the key colour when on, black when off. `rgb` = "rrggbb".
        public static void Apply(Dictionary<string, object> s, AppSettings st, bool on, string rgb)
        {
            rgb = (rgb ?? DefaultRgb).TrimStart('#').ToLowerInvariant();
            if (rgb.Length != 6) rgb = DefaultRgb;
            Json.Set(s, P + "enabled", on);
            Json.Set(s, P + "content.variant", "RgbChromaKey");
            Json.Set(s, P + "content.RgbChromaKey.red", Convert.ToInt32(rgb.Substring(0, 2), 16));
            Json.Set(s, P + "content.RgbChromaKey.green", Convert.ToInt32(rgb.Substring(2, 2), 16));
            Json.Set(s, P + "content.RgbChromaKey.blue", Convert.ToInt32(rgb.Substring(4, 2), 16));
            st.IdleRgb = on ? rgb : "000000";
        }
    }

    /// What the hardware encoder can take: HEVC frames of at most 8192 pixels across, the two eyes side by side (4096 per eye), and 8192 high. A larger size makes
    /// the streamer exit at start (2026-10-24: an eye of 4288 pixels), so the settings refuse it with the reason.
    public static class Nvenc
    {
        public const int MaxEyeWidth = 4096, MaxEyeHeight = 8192;
        /// null when the per-eye size fits the encoder, else what to tell the user
        public static string CheckEye(int eyeW, int eyeH)
        {
            if (eyeW <= MaxEyeWidth && eyeH <= MaxEyeHeight) return null;
            return string.Format(L.Settings_EyeTooBig, eyeW, eyeH, 2 * MaxEyeWidth, MaxEyeWidth, MaxEyeHeight);
        }
    }

    /// Windows power plans through powercfg (what startairframexr.bat did): the configured plan is set while the streamer runs and the previous one is put back at the end.
    /// The plan to restore is written to logs\power_plan.txt first, so a streamer that crashed is undone at the next start.
    public static class PowerPlan
    {
        public sealed class Plan { public string Guid, Name; public bool Active; }
        static string StateFile => Path.Combine(Paths.Logs, "power_plan.txt");
        static readonly System.Text.RegularExpressions.Regex Line = new System.Text.RegularExpressions.Regex(@"([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\s+\((.*?)\)\s*(\*)?");
        static string previous;

        static string Powercfg(string args)
        {
            try
            {
                var o = ChildOutput.Run(new ProcessStartInfo("powercfg.exe", args) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, StandardOutputEncoding = Encoding.Default }, 5000, out var code);
                return code == 0 ? o : null;
            }
            catch { return null; }
        }

        public static List<Plan> List()
        {
            var res = new List<Plan>();
            foreach (var l in (Powercfg("/list") ?? "").Split('\n'))
            {
                var m = Line.Match(l);
                if (m.Success) res.Add(new Plan { Guid = m.Groups[1].Value.ToLowerInvariant(), Name = m.Groups[2].Value, Active = m.Groups[3].Success });
            }
            return res;
        }

        /// Sets `wanted` (a GUID or a plan name) and remembers the plan that was active; returns the log line.
        public static string Apply(string wanted)
        {
            if (string.IsNullOrWhiteSpace(wanted)) return null;
            Restore();   // a leftover from a streamer that did not close cleanly
            var plans = List();
            var want = plans.FirstOrDefault(x => string.Equals(x.Guid, wanted.Trim(), StringComparison.OrdinalIgnoreCase) || string.Equals(x.Name, wanted.Trim(), StringComparison.OrdinalIgnoreCase));
            if (want == null) return "power plan \"" + wanted + "\" not found; left as it is";
            var cur = plans.FirstOrDefault(x => x.Active);
            if (cur != null && cur.Guid == want.Guid) return $"power plan {want.Name} is already active";
            if (Powercfg("/setactive " + want.Guid) == null) return $"could not set the power plan {want.Name}";
            previous = cur?.Guid;
            if (previous != null) { try { Directory.CreateDirectory(Paths.Logs); File.WriteAllText(StateFile, previous); } catch { } }
            return $"power plan {want.Name} set (was {cur?.Name ?? "unknown"}, restored when the streamer closes)";
        }

        /// Puts the remembered plan back (this run's, or the one a crashed run left in the file); returns the log line, null when there was nothing to restore.
        public static string Restore()
        {
            var g = previous;
            previous = null;
            try { if (g == null && File.Exists(StateFile)) g = File.ReadAllText(StateFile).Trim(); } catch { }
            try { File.Delete(StateFile); } catch { }
            if (string.IsNullOrEmpty(g)) return null;
            return Powercfg("/setactive " + g) != null ? "power plan restored" : "could not restore the power plan " + g;
        }
    }
}
