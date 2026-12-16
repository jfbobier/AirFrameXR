// The compile of the session ALVR reads (config\session.json) from the golden master (config\session.base.json), the settings (config\airframexr.json) and the box the
// headset declared: at every streamer start and at the wizard's pairing. docs/ARCHITECTURE.md "Settings: golden master and compiled session". The maths is PipelineModel's.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;

namespace AirFrameXR
{
    /// session.json is not a setting file: it is compiled at every streamer start from the golden master (config\session.base.json, the only session file the windows edit), the
    /// settings (config\airframexr.json) and the headset's declared box. The user's resolution, the restriction, the fit, the bitrate and the foveation are parameters; the stream
    /// size and the foveation geometry are results. A hand-edit of session.json is lost at the next start on purpose. ALVR's own pairing is the one thing taken back from the
    /// running session (a headset ALVR trusted while the streamer ran). The engine reads its derived values from airframexr.json, so they are
    /// written there: the render quality (video.fov_render_quality), the box the headset app declares (video.client_box), the encode mask, and since 1.5.4 the neural
    /// network's input scale (video.frame_gen_neural_scale, StreamDensity.NeuralScale).
    public static class SessionCompiler
    {
        static Dictionary<string, object> Clone(Dictionary<string, object> d) => Json.Parse(Json.Serialize(d));

        /// The compiled session for these settings, nothing written (what the FOV panel shows, what Compile saves). `scratch` receives the derived settings.
        public static Dictionary<string, object> Build(Dictionary<string, object> golden, double[] declared, out string log, out AppSettings scratch)
        {
            var s = Clone(golden);
            scratch = new AppSettings();   // a private copy: the derived values below never reach the file but the one named in Compile
            var chosen = PipelineModel.SessionEye(s) ?? scratch.StreamReferenceEye;
            log = null;
            if (chosen == null) return s;
            var eye = chosen;
            bool preset = scratch.Kind == HeadsetKind.VisionPro && PipelineModel.StreamDensity.Mode(scratch) != "bitrate";   // 1.4: the presets replace the fit
            if (!preset && scratch.StreamFitWindow && declared != null && scratch.StreamReferenceEye != null && scratch.StreamReferenceFov != null)
            {
                var fe = PipelineModel.FitEye(scratch.StreamReferenceEye, scratch.StreamReferenceFov, declared);
                eye = new[] { Math.Min(fe[0], PipelineModel.MaxEyeWidth), Math.Min(fe[1], PipelineModel.MaxEyeHeight) };
            }
            PipelineModel.WriteStreamEye(s, eye[0], eye[1]);
            var fov = PipelineModel.PictureEdgesFoveation.Apply(scratch, s, false);
            var now = PipelineModel.StreamEye(s) ?? eye;
            // the mask over the box the stream was sized for: the Vision Pro's compiled view, another headset's declared box
            var maskView = scratch.Kind == HeadsetKind.VisionPro ? (PipelineModel.PictureEdgesFoveation.Last?.View ?? declared) : declared;
            var enc = PipelineModel.MaskEncoding.Apply(scratch, s, maskView);
            // the neural network's input scale (StreamDensity.NeuralScale): over the box the stream was sized for, against the profile's recommended eye (not the user's golden
            // resolution, so a raised one does not raise the network); a headset without a box (a Quest: its resolution is set directly) keeps the cap
            double ns = PipelineModel.StreamDensity.NeuralCap;
            string nsFrom = "a fraction of the resolution, no box";
            if (scratch.Kind == HeadsetKind.VisionPro)
            {
                var nbox = PipelineModel.PictureEdgesFoveation.Last?.View ?? declared;
                var rmN = PipelineModel.RateMapFoveation.Load(PipelineModel.PictureEdgesFoveation.ProfilePath);
                if (nbox != null && rmN?.RecommendedEye != null)
                {
                    ns = PipelineModel.StreamDensity.NeuralScale(now, nbox, rmN.RecommendedEye);
                    nsFrom = "the reference density over the box";
                }
            }
            Json.Set(scratch.Root, PipelineModel.StreamDensity.NeuralScaleKey, ns);
            var nsText = $"neural network scale {ns.ToString("0.000", CultureInfo.InvariantCulture)} ({Math.Round(now[0] * ns)} x {Math.Round(now[1] * ns)} per eye, {nsFrom})";
            log = $"session compiled: {now[0]} x {now[1]} per eye from the golden {chosen[0]} x {chosen[1]}" + (fov != null ? "; " + fov : "") + "; " + enc + "; " + nsText;
            return s;
        }

        /// What the next start would compile; never writes.
        public static Dictionary<string, object> Preview(AppSettings st, double[] declared)
        {
            try { return Build(Session.Load(), declared, out _, out _); }
            catch (Exception e) { Log.Write("WARN", "session preview: " + e.Message); return Session.Load(); }
        }

        /// Before the host starts: takes ALVR's pairing back, compiles, writes config\session.json (atomic). Returns the log line; never throws (a failure is a warning and the
        /// previous session.json stays). 2.0.4 (audit R13): "stays" also when the failure comes after session.json was written (the derived settings in airframexr.json
        /// could not be saved): the previous file is put back, so the host never starts on a new session with the old render quality, box, mask and neural scale.
        public static string Compile(AppSettings st, double[] declared)
        {
            byte[] previous = null; bool written = false;
            try
            {
                try { if (File.Exists(Paths.Session)) previous = File.ReadAllBytes(Paths.Session); } catch { }
                var aside = FovForHeadsetKind();
                if (aside != null) Log.Write("INFO", aside);
                var golden = Session.Load();
                AbsorbPairing(golden);
                var s = Build(golden, declared, out var log, out var scratch);
                Json.Save(Paths.Session, s);
                written = true;
                var real = new AppSettings();
                var q = Json.Get(scratch.Root, "video.fov_render_quality");
                bool changed = false;
                if (q != null && Math.Abs(Json.Num(real.Root, "video.fov_render_quality", -1) - Json.Num(scratch.Root, "video.fov_render_quality", -1)) > 1e-9)
                { Json.Set(real.Root, "video.fov_render_quality", q); changed = true; }
                // 1.4: the box the headset app declares (the host sends it), a derived value like the render quality
                var cb = Json.Get(scratch.Root, "video.client_box"); var cbReal = Json.Get(real.Root, "video.client_box");
                string S(object o) => o == null ? "" : Json.Serialize(o);
                if (S(cb) != S(cbReal)) { if (cb != null) Json.Set(real.Root, "video.client_box", cb); else Json.Remove(real.Root, "video.client_box"); changed = true; }
                // 1.4-foundation: the mask the encoder takes (F3), derived like the box
                var em = Json.Get(scratch.Root, PipelineModel.MaskEncoding.Key); var emReal = Json.Get(real.Root, PipelineModel.MaskEncoding.Key);
                if (S(em) != S(emReal)) { if (em != null) Json.Set(real.Root, PipelineModel.MaskEncoding.Key, em); else Json.Remove(real.Root, PipelineModel.MaskEncoding.Key); changed = true; }
                // 1.5.4: the neural network's input scale (StreamDensity.NeuralScale), derived like the render quality
                var nsk = PipelineModel.StreamDensity.NeuralScaleKey;
                var ns = Json.Get(scratch.Root, nsk);
                if (ns != null && Math.Abs(Json.Num(real.Root, nsk, -1) - Json.Num(scratch.Root, nsk, -1)) > 1e-9) { Json.Set(real.Root, nsk, ns); changed = true; }
                if (changed) real.Save();
                return log ?? "session compiled (no stream size known yet)";
            }
            catch (Exception e)
            {
                bool restored = false;
                if (written && previous != null) { try { File.WriteAllBytes(Paths.Session, previous); restored = true; } catch { } }
                Log.Write("WARN", "session compile failed: " + e.Message + (written ? (restored ? " (the previous session.json was put back: the stream starts on the last compiled pair)"
                    : " (session.json is the new one, the derived settings are the old ones)") : " (the previous session.json stays)"));
                return null;
            }
        }

        /// 1.5.2 (owner, 2026-11-27): the field-of-view restriction, and with it the mask of its profile, is the Vision Pro's. A Quest or another headset runs on its own view (Meta
        /// calibrates it): with one paired, a restriction in the settings is set aside under video.fov_set_aside, kept for the Vision Pro, which gets it back when it is paired again.
        /// Here, at every compile (each streamer start and the wizard's pairing), so a settings file carried over from a Vision Pro cannot reach another headset (field, 2026-11-27:
        /// the Vision Pro's restriction was told to the Quest's games and its mask hid 71 % of the Quest's stream). Returns the log line, null when nothing changed.
        static readonly string[] FovKeys = { "fov_override", "fov_outer", "fov_inner", "fov_upper", "fov_lower", "fov_profile", "fov_for", "fov_for_headset" };
        public static string FovForHeadsetKind()
        {
            var st = new AppSettings();
            var kind = st.Kind;
            if (kind == HeadsetKind.None) return null;
            var stash = Json.Get(st.Root, "video.fov_set_aside") as Dictionary<string, object>;
            if (kind != HeadsetKind.VisionPro && st.FovOverride)
            {
                var keep = new Dictionary<string, object>();
                foreach (var k in FovKeys) { var v = Json.Get(st.Root, "video." + k); if (v != null) keep[k] = v; Json.Remove(st.Root, "video." + k); }
                Json.Set(st.Root, "video.fov_set_aside", keep);
                st.Save();
                return $"field of view: the restriction is the Vision Pro's; {st.HeadsetName} runs on its own view (the restriction is kept for the Vision Pro)";
            }
            if (kind == HeadsetKind.VisionPro && stash != null)
            {
                if (!st.FovOverride) foreach (var kv in stash) Json.Set(st.Root, "video." + kv.Key, kv.Value);   // a restriction chosen since wins
                Json.Remove(st.Root, "video.fov_set_aside");
                st.Save();
                return st.FovOverride ? "field of view: the Vision Pro's restriction is back" : null;
            }
            return null;
        }

        /// A headset ALVR trusted while the streamer ran is in the live file only: taken into the golden master (as Disconnected) when the live file is newer than the master
        /// (a pairing made in a window after that wins).
        static void AbsorbPairing(Dictionary<string, object> golden)
        {
            if (!File.Exists(Paths.Session) || File.GetLastWriteTimeUtc(Paths.Session) <= File.GetLastWriteTimeUtc(Paths.SessionBase)) return;
            var live = Json.Get(Json.Load(Paths.Session), "client_connections") as Dictionary<string, object>;
            if (live == null || live.Count == 0) return;
            var cc = Json.Parse(Json.Serialize(new Dictionary<string, object> { ["c"] = live }))["c"] as Dictionary<string, object>;
            foreach (var v in cc.Values) if (v is Dictionary<string, object> c && c.ContainsKey("connection_state")) c["connection_state"] = "Disconnected";
            if (Json.Serialize(cc) == Json.Serialize(Json.Get(golden, "client_connections"))) return;
            golden["client_connections"] = cc;
            Session.Save(golden);
            Log.Write("INFO", "session: the pairing ALVR made while the streamer ran was taken into session.base.json");
        }
    }
}
