// VR guard, stage 1 (docs/PLAN_VR_GUARD.md): after every game, the run's record (the host's game_run event, the same record as config\games.json) is
// checked stage by stage along the frame pipeline: the game, frame generation, the encoder, the network, the headset, the tracking. The first stage past its
// threshold is the cause; a later stage past its own is reported as its consequence. Each finding says what happened with the session's own numbers and
// what to change: a streamer action (a setting it would write, applied by the window's button; null = advice only) and, only where the diagnosis makes it
// specific, a game advice. Pure: no window, no file; the streamer window shows the result, uitest --vr-guard-selftest checks it.
using System;
using System.Collections.Generic;
using System.Globalization;

namespace AirFrameXR
{
    public static class VrGuardRules
    {
        // Provisional thresholds (docs/PLAN_VR_GUARD.md section 3), relative to the display period where it applies; to calibrate on the owner's sessions,
        // the testers' and the lab (the plan's M2). Their references are in the comments.
        /// a run shorter than this is not judged (warm-up, a menu, a crash)
        public const double MinSeconds = 60;
        /// the game below this share of its target: the display rate, or its half / third with frame generation
        public const double GameBelowTarget = 0.90;
        /// frame generation: the stream below this share of the display rate while the game holds its target (lab: RTX 5090 0.99-1.00; RTX 3080 Ti with
        /// neural 0.66-0.90, with edge 1.00)
        public const double StreamBelowRate = 0.95;
        /// the encoder: encode p95 above this many display periods (the Enshrouded tester: about 11 ms at a 10 ms period; 3080 Ti with neural: 20-35 ms)
        public const double EncodeP95Periods = 1.0;
        /// the network: its median time above this many display periods (owner's starting point: 10 ms)
        public const double NetworkMedianPeriods = 1.0;
        /// the headset's decoder: its median time above this share of the period
        public const double DecodeMedianPeriods = 0.8;
        /// the headset repeating more than this share of its display periods in a typical window while the stream is full
        public const double HeadsetRepeatedTyp = 0.10;
        /// boundaries skipped for want of a tracking sample (owner's sessions 0.5-0.9 %, kt 21-47 %)
        public const double TrackingSkipped = 0.05;

        public class Finding
        {
            /// "game", "framegen", "encoder", "network", "headset", "tracking", "smooth_motion"
            public string Id;
            /// what happened, one sentence with the session's numbers
            public string Text;
            /// the streamer's action, one sentence; null when the streamer can do nothing about it
            public string Streamer;
            /// the setting the action writes (airframexr.json key and value); null = advice only
            public string SettingKey;
            public object SettingValue;
            /// game advice, only where the diagnosis makes it specific; null otherwise
            public string Game;
            /// a later stage's symptom explained by an earlier finding of the same run
            public bool Consequence;
        }

        /// What the guard needs from the settings besides the record: the synthesis, the stream sharpness and the headset kind (the advice depends on them).
        public class Context
        {
            public string Synthesis = "neural";
            public string StreamDensity = "balanced";
            public HeadsetKind Kind = HeadsetKind.VisionPro;
            public bool SmoothMotion;
        }

        static readonly CultureInfo Ic = CultureInfo.InvariantCulture;
        static string F(double v, string fmt = "0.0") => v.ToString(fmt, Ic);
        static double Num(Dictionary<string, object> d, string k)
        {
            if (d == null || !d.TryGetValue(k, out var v) || v == null) return double.NaN;
            try { return Convert.ToDouble(v, Ic); } catch { return double.NaN; }
        }
        static Dictionary<string, object> Obj(Dictionary<string, object> d, string k) => d != null && d.TryGetValue(k, out var v) ? v as Dictionary<string, object> : null;
        static string Str(Dictionary<string, object> d, string k) => d != null && d.TryGetValue(k, out var v) && v != null ? Convert.ToString(v, Ic) : "";

        /// The findings of one run, in pipeline order (empty = nothing to report). `run` = the game_run event's data.
        public static List<Finding> Diagnose(Dictionary<string, object> run, Context ctx)
        {
            ctx = ctx ?? new Context();
            var found = new List<Finding>();
            string exe = Str(run, "exe");
            if (ctx.SmoothMotion)
                found.Add(new Finding { Id = "smooth_motion", Text = $"NVIDIA frame generation (Smooth Motion) was active in {exe}: it breaks VR mods (stutter, one eye lagging).",
                    Streamer = null, Game = $"Turn it off: NVIDIA App > Graphics > {exe} > Smooth Motion." });
            double secs = Num(run, "seconds"), hz = Num(run, "display_hz");
            if (double.IsNaN(secs) || secs < MinSeconds || double.IsNaN(hz) || hz <= 0) return found;
            double period = 1000.0 / hz;
            string level = Str(run, "level");
            int div = level == "third" ? 3 : level == "half" ? 2 : 1;
            bool fg = div > 1;
            double game = Num(run, "rendered_fps"), stream = Num(run, "streamed_fps"), target = hz / div;
            var pipeline = Obj(run, "pipeline"); var nvenc = Obj(pipeline, "nvenc"); var net = Obj(run, "net");
            bool cause = false;   // Smooth Motion is reported but does not explain a stage below: the first stage past its threshold is the cause
            void Add(Finding f) { f.Consequence = cause; found.Add(f); cause = true; }

            // 1. the game (GPU or CPU; which of the two needs the GPU's load, a gap of the plan's section 5)
            if (!double.IsNaN(game) && game < GameBelowTarget * target)
            {
                var f = new Finding { Id = "game", Text = $"{exe} ran at {F(game)} fps on average, below the {F(target, "0")} fps it needs " +
                    (fg ? $"for frame generation {(div == 3 ? "x3" : "x2")} at {F(hz, "0")} Hz." : $"to fill the headset's {F(hz, "0")} Hz.") };
                if (!fg) { f.Streamer = "Turn frame generation on (x2): the headset gets the full rate from half the game's frames."; f.SettingKey = "video.frame_gen"; f.SettingValue = true; }
                else if (div == 2 && game >= GameBelowTarget * hz / 3) { f.Streamer = "Use frame generation x3: the game then needs only a third of the display rate."; f.SettingKey = "video.frame_gen_rate"; f.SettingValue = "third"; }
                f.Game = "The game itself is the limit: lower its graphics settings (resolution, quality preset, an upscaler) or, if the GPU is not busy, its CPU-heavy settings (view distance, crowds, physics).";
                Add(f);
            }
            // 2. frame generation: the game holds its target, the stream does not
            if (fg && !double.IsNaN(stream) && !double.IsNaN(game) && game >= GameBelowTarget * target && stream < StreamBelowRate * hz)
            {
                var f = new Finding { Id = "framegen", Text = $"Frame generation could not keep up: {F(stream)} of {F(hz, "0")} fps streamed while {exe} delivered {F(game)} fps." };
                if (ctx.Synthesis != "edge") { f.Streamer = "Use the edge synthesis: it holds the rate on GPUs where the neural network does not."; f.SettingKey = "video.frame_gen_synthesis"; f.SettingValue = "edge"; }
                else if (div == 3) { f.Streamer = "Use frame generation x2 instead of x3."; f.SettingKey = "video.frame_gen_rate"; f.SettingValue = "half"; }
                else f.Streamer = LighterStream(ctx, f);
                Add(f);
            }
            // 3. the encoder
            double encP95 = Num(nvenc, "encode_p95_ms"), encP50 = Num(nvenc, "encode_p50_ms");
            if (!double.IsNaN(encP95) && encP95 > EncodeP95Periods * period)
            {
                var f = new Finding { Id = "encoder", Text = $"The encoder was too slow for the rate: encode p95 {F(encP95)} ms (median {F(encP50)}) for a {F(period)} ms frame." };
                f.Streamer = LighterStream(ctx, f);
                Add(f);
            }
            // 4. the network
            double netMs = Num(net, "network_ms"), outl = Num(net, "latency_outliers"), samples = Num(net, "latency_samples"), lost = Num(net, "packets_lost");
            if (!double.IsNaN(netMs) && !Latency.Absurd(netMs, outl, samples) && netMs > NetworkMedianPeriods * period)
            {
                var f = new Finding { Id = "network", Text = $"The network was too slow for the bitrate: {F(netMs)} ms per frame on the network (median) for a {F(period)} ms frame" +
                    (lost > 0 ? $", {F(lost, "0")} packets lost." : ".") };
                f.Streamer = "Lower the bitrate in Settings; a 5 or 6 GHz Wi-Fi channel and a router closer to the play space help too.";
                Add(f);
            }
            // 5. the headset: its decoder, or its display repeating while the stream was full
            double dec = Num(net, "decode_ms"), rep = Num(run, "headset_repeated_typ");
            if (!double.IsNaN(dec) && !Latency.Absurd(dec, outl, samples) && dec > DecodeMedianPeriods * period)
            {
                var f = new Finding { Id = "headset", Text = $"The headset's decoder was near its limit: {F(dec)} ms per frame (median) for a {F(period)} ms frame." };
                f.Streamer = "Lower the bitrate in Settings, or " + Lower(LighterStream(ctx, f));
                Add(f);
            }
            else if (!double.IsNaN(rep) && rep > HeadsetRepeatedTyp && !double.IsNaN(stream) && stream >= StreamBelowRate * hz)
            {
                var f = new Finding { Id = "headset", Text = $"The headset repeated {F(rep * 100)} % of its display periods although the stream was full ({F(stream)} fps): frames arrived too late or unevenly." };
                f.Streamer = "Lower the bitrate in Settings, or " + Lower(LighterStream(ctx, f));
                Add(f);
            }
            // 6. the tracking
            double skipped = Num(run, "skipped");
            if (!double.IsNaN(skipped) && skipped > TrackingSkipped)
            {
                var f = new Finding { Id = "tracking", Text = $"The headset's tracking dropped out: {F(skipped * 100)} % of the frames had no fresh head pose. This is on the headset and network side, not the PC's." };
                f.Streamer = "Check the Wi-Fi link (the headset close to the router, a 5 or 6 GHz channel) and the headset's tracking (a lit room, the cameras clean).";
                Add(f);
            }
            return found;
        }

        /// the lighter stream sharpness for the headset kind (a Vision Pro preset one step down, or a smaller resolution); sets the finding's setting when it has one
        static string LighterStream(Context ctx, Finding f)
        {
            if (ctx.Kind == HeadsetKind.VisionPro)
            {
                string next = ctx.StreamDensity == "sharp" ? "balanced" : ctx.StreamDensity == "balanced" ? "performance" : null;
                if (next != null)
                {
                    if (f != null) { f.SettingKey = "video.stream_density"; f.SettingValue = next; }
                    return $"Use the {char.ToUpperInvariant(next[0]) + next.Substring(1)} stream sharpness: a smaller stream to encode, send and decode.";
                }
            }
            return "Lower the stream's resolution in Settings.";
        }

        static string Lower(string t) => string.IsNullOrEmpty(t) ? t : char.ToLowerInvariant(t[0]) + t.Substring(1);

        /// one line for the footer: the cause, its action, and how many consequences
        public static string Summary(List<Finding> found)
        {
            if (found == null || found.Count == 0) return null;
            var first = found.Find(x => !x.Consequence) ?? found[0];
            int more = found.Count - 1;
            var action = first.Streamer ?? first.Game;
            return "VR guard: " + first.Text + (action != null ? " " + action : "") + (more > 0 ? $" (+{more} more)" : "");
        }
    }
}
