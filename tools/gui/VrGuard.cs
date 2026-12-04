// VR guard, stage 1 (docs/PLAN_VR_GUARD.md): after every game, the run's record (the host's game_run event, the same record as config\games.json) is
// checked stage by stage along the frame pipeline: the game, frame generation, the encoder, the network, the headset, the tracking. The first stage past its
// threshold is the cause; a later stage past its own is reported as its consequence. Each finding says what happened with the session's own numbers and
// what to change: a streamer action (a setting it would write, applied by the window's button; null = advice only) and what is outside the streamer (the
// user's Wi-Fi, the headset, the NVIDIA App; the game only where the diagnosis makes it specific). Two levels: a warning (the footer) and an alert (the footer
// and a notification). VrGuardRules is pure (no window, no file: uitest --vr-guard-selftest checks it); VrGuardForm, below it, is the report window the streamer
// window opens from its footer, with the Apply buttons.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Windows.Forms;
using static AirFrameXR.GuardLimits;

namespace AirFrameXR
{
    public static class VrGuardRules
    {
        // The thresholds are GuardLimits (Thresholds.cs), used here by their bare names.
        /// the pseudo-keys of the session's actions, written by the streamer window as the Settings panel writes them: the constant bitrate in Mbps (the stream size
        /// follows it), the per-eye size the user types ("WxH")
        public const string BitrateKey = "session.bitrate_mbps", StreamEyeKey = "session.stream_eye";
        /// a lower typed resolution: this share of each side (about 0.72 of the pixels), down to multiples of 32, not below the Settings panel's 1024
        public const double ResolutionStep = 0.85;
        const string WifiAdvice = "A 5 or 6 GHz channel, 80 MHz wide or more; the router in or near the play space; nothing else downloading on it; the PC on a cable to the router.";
        const string GameNote = "Nothing in the streamer makes the game faster: lowering the game's own settings gives it more frames.";

        public class Finding
        {
            /// "smooth_motion", "game", "framegen", "encoder", "headset", "stutter", "latency", "tracking"
            public string Id;
            /// what happened, one sentence with the session's numbers (the footer's text too)
            public string Text;
            /// the report's detail lines under the sentence (the latency's parts); empty for most findings
            public List<string> Details = new List<string>();
            /// the streamer's action, one sentence; null when the streamer can do nothing about it
            public string Streamer;
            /// the setting the action writes (airframexr.json key and value); null = advice only
            public string SettingKey;
            public object SettingValue;
            /// what to do outside the streamer, and where (the report's second column, with `OutsideTitle` as its heading): the user's Wi-Fi, the headset, the
            /// NVIDIA App, the game (only where the diagnosis makes it specific); null otherwise
            public string Outside, OutsideTitle;
            /// a fact worth knowing that asks for no action (a wait for the display, the game's share of the latency, the game's own limit when the guard cannot
            /// tell what in the game): one line of the report; null otherwise
            public string Note;
            /// a later stage's symptom explained by an earlier finding of the same run
            public bool Consequence;
            /// an alert (red, and a notification) rather than a warning (see the levels above)
            public bool Alert;
        }

        /// What the guard needs from the settings besides the record: the synthesis, the stream sharpness and the headset kind (the advice depends on them).
        public class Context
        {
            public string Synthesis = "neural";
            public string StreamDensity = "balanced";
            public HeadsetKind Kind = HeadsetKind.VisionPro;
            public bool SmoothMotion;
            /// the session's constant bitrate in Mbps (NaN: unknown, or not a constant bitrate): a bitrate action proposes a number from it
            public double BitrateMbps = double.NaN;
            /// the user typed the stream's size (always so on a Quest): a lighter stream is that size made smaller, not a sharpness preset
            public bool StreamSizeManual;
        }

        static readonly CultureInfo Ic = CultureInfo.InvariantCulture;
        static string F(double v, string fmt = "0.0") => v.ToString(fmt, Ic);

        /// The findings of one run, in pipeline order (empty = nothing to report). `run` = the game_run event's data.
        public static List<Finding> Diagnose(Dictionary<string, object> run, Context ctx)
        {
            ctx = ctx ?? new Context();
            var found = new List<Finding>();
            string exe = Json.Text(run, "exe");
            if (ctx.SmoothMotion)
                found.Add(new Finding { Id = "smooth_motion", Text = $"NVIDIA frame generation (Smooth Motion) was active in {exe}: it breaks VR mods (stutter, one eye lagging).",
                    Streamer = null, OutsideTitle = "The NVIDIA App", Outside = $"Turn it off: Graphics > {exe} > Smooth Motion.", Alert = true });
            double secs = Json.Val(run, "seconds"), hz = Json.Val(run, "display_hz");
            if (double.IsNaN(secs) || secs < MinSeconds || double.IsNaN(hz) || hz <= 0) return found;
            double period = 1000.0 / hz;
            string level = Json.Text(run, "level");
            double div = level == "third" ? 3 : level == "half" ? 2 : level == "two_thirds" ? 1.5 : 1;   // two_thirds (x1.5): a record of 1.4 and earlier
            bool fg = div > 1;
            double game = Json.Val(run, "rendered_fps"), stream = Json.Val(run, "streamed_fps"), target = hz / div;
            var pipeline = Json.Obj(run, "pipeline"); var nvenc = Json.Obj(pipeline, "nvenc");
            bool cause = false;   // Smooth Motion is reported but does not explain a stage below: the first stage past its threshold is the cause
            bool streamAlert = !double.IsNaN(stream) && stream < AlertStreamShare * hz;
            // the rate the pipeline owes: a boundary skipped for want of a tracking sample is a frame tracking took away, not frame generation's or the encoder's
            // (the lab: 12.6 % skipped, the stream at 78.5 of 90 = 90 x 0.874; e2e_vrg_tracking)
            double skipped = Json.Val(run, "skipped"), owed = hz * (1 - (skipped > 0 ? skipped : 0));
            // only the streamer-side throughput stages take their level from the stream rate (a slow game is its own choice)
            void Add(Finding f) { f.Consequence = cause; if (f.Id == "framegen" || f.Id == "encoder" || f.Id == "headset") f.Alert = streamAlert; found.Add(f); cause = true; }

            // 1. the game (GPU or CPU; which of the two needs the GPU's load, a gap of the plan's section 5)
            if (!double.IsNaN(game) && game < GameBelowTarget * target)
            {
                var f = new Finding { Id = "game", Text = $"{exe} ran at {F(game)} fps on average, below the {F(target, "0")} fps it needs " +
                    (fg ? $"for frame generation {Ui.FgName(level)} at {F(hz, "0")} Hz." : $"to fill the headset's {F(hz, "0")} Hz.") };
                GameAction(f, fg, div, game, hz);
                // the game's own advice only once the guard can tell a GPU-bound game from a CPU-bound one (the GPU's load, docs/PLAN_VR_GUARD.md section 5): one line
                f.Note = GameNote;
                Add(f);
            }
            // 2. frame generation: the game holds its target, the stream does not
            if (fg && !double.IsNaN(stream) && !double.IsNaN(game) && game >= GameBelowTarget * target && stream < StreamBelowRate * owed)
            {
                var f = new Finding { Id = "framegen", Text = $"Frame generation could not keep up: {F(stream)} of {F(hz, "0")} fps streamed while {exe} delivered {F(game)} fps." };
                if (ctx.Synthesis != "edge") { f.Streamer = "Use the edge synthesis: it holds the rate on GPUs where the neural network does not."; f.SettingKey = "video.frame_gen_synthesis"; f.SettingValue = "edge"; }
                else if (div == 3) { f.Streamer = "Use frame generation x2 instead of x3."; f.SettingKey = "video.frame_gen_rate"; f.SettingValue = "half"; }
                else f.Streamer = LighterStream(ctx, f, run);
                Add(f);
            }
            // 3. the encoder: its p95 above the period while the stream does not hold the rate (a slow tail on a full stream is a latency matter, not a rate one:
            // the lab's RTX 3080 Ti held 98.6 % of 100 Hz with a 14 ms p95, e2e_vrg_clean_100_fg)
            double encP95 = Json.Val(nvenc, "encode_p95_ms"), encP50 = Json.Val(nvenc, "encode_p50_ms");
            if (!double.IsNaN(encP95) && encP95 > EncodeP95Periods * period && !double.IsNaN(stream) && stream < StreamBelowRate * owed)
            {
                var f = new Finding { Id = "encoder", Text = $"The encoder was too slow for the rate: encode p95 {F(encP95)} ms (median {F(encP50)}) for a {F(period)} ms frame." };
                f.Streamer = LighterStream(ctx, f, run);
                Add(f);
            }
            // 3b. split encoding is not in effect on a GPU that has the engines for it (owner 2026-12-04: outside NVIDIA's accepted boundaries): the record says how many
            // NVENC engines there are, how many strips the settings should give and how many slices a frame really had. One engine, or the user's own split-off
            // choice, is no finding. The conditions are the programming guide's section 8.15 (implicit mode: 2+ engines, a frame at least 2112 high for HEVC, a
            // low-latency preset up to P4; any mode: no weighted prediction, alpha layer, sub-frame readback or video-memory output)
            double engines = Json.Val(nvenc, "engines"), strips = Json.Val(nvenc, "expected_strips"), slicesSeen = Json.Val(nvenc, "slices_seen"), splitMode = Json.Val(nvenc, "split_mode");
            if (!double.IsNaN(engines) && engines >= 2 && splitMode != 15 && !double.IsNaN(slicesSeen) && slicesSeen > 0 && slicesSeen < 1.5 && (double.IsNaN(strips) || strips != 1 || Json.Val(nvenc, "conditions_met") == 0))
            {
                double condMet = Json.Val(nvenc, "conditions_met"), preset = Json.Val(nvenc, "preset");
                double encH = pipeline != null && pipeline.TryGetValue("encoded", out var encObj) && encObj is System.Collections.IList encList && encList.Count > 1 ? Convert.ToDouble(encList[1], CultureInfo.InvariantCulture) : double.NaN;
                var f = new Finding { Id = "split", Text = $"Split encoding was not in effect: the GPU has {F(engines, "0")} NVENC engines but a frame was one slice, so the encoder works on one engine ({F(encP50)} ms median)." };
                if (condMet == 0) f.Details.Add("A feature that NVIDIA's encoder does not allow with split encoding (weighted prediction, alpha layer, sub-frame readback or video-memory output) was in use.");
                if (splitMode <= 1 && !double.IsNaN(encH) && encH < 2112) f.Details.Add($"In automatic mode NVIDIA splits only frames at least 2112 pixels high for HEVC; this one was {F(encH, "0")}.");
                if (splitMode <= 1 && !double.IsNaN(preset) && preset > 4) f.Details.Add($"In automatic mode NVIDIA splits only with the presets P1 to P4; the encoder used P{F(preset, "0")}.");
                f.Streamer = "Report this with the session's log: the streamer asks for three strips, and the driver gave one.";
                found.Add(f);
            }
            var net = Json.Obj(run, "net");
            double outl = Json.Val(net, "latency_outliers"), samples = Json.Val(net, "latency_samples"), netMs = Json.Val(net, "network_ms");
            bool Ok(double v) => !double.IsNaN(v) && !Latency.Absurd(v, outl, samples);
            // 4. the headset's display: it repeated periods although the stream was full (frames late or uneven on their way: less to send and decode per frame)
            double rep = Json.Val(run, "headset_repeated_typ");
            if (!double.IsNaN(rep) && rep > HeadsetRepeatedTyp && !double.IsNaN(stream) && stream >= StreamBelowRate * hz)
            {
                var f = new Finding { Id = "headset", Text = $"The headset repeated {F(rep * 100)} % of its display periods although the stream was full ({F(stream)} fps): frames arrived too late or unevenly." };
                f.Streamer = LowerBitrate(ctx, f, 0.8);
                f.OutsideTitle = "Your Wi-Fi";
                f.Outside = WifiAdvice;
                Add(f);
            }
            // 5. stutter in the heavy parts: the typical window is fine, the worst tenth of the run's 10-second windows is not (judged over enough windows). The game
            // when its own slowest tenth fell below its target, else the stream (the network, the encoder or the decoder: a lower bitrate eases all three). A warning.
            double p90 = Json.Val(run, "headset_repeated_p90"), wins = Json.Val(run, "windows"), low = Json.Val(run, "rendered_fps_low");
            if (p90 > StutterP90 && !(rep > HeadsetRepeatedTyp) && wins >= StutterMinWindows)
            {
                // the game's own dips explain the repeats when they are about as large as the game's shortfall against its target (Mortal Shell 2, owner 2026-12-01:
                // slowest tenth 92.1 fps at a 100 fps target = 7.9 % of the periods repeated by the game alone, 13.6 % read, encode 4.6 ms, network 7 ms: the game)
                double shortfall = !double.IsNaN(low) && target > 0 ? Math.Max(0, 1 - low / target) : 0;
                bool gameLow = low < GameBelowTarget * target || p90 - shortfall < StutterP90;
                var f = new Finding { Id = "stutter", Text = $"The picture stuttered in the heavy parts: in the worst tenth of the session the headset repeated {F(p90 * 100)} % of its " +
                    $"display periods (typically {F(rep * 100)} %), " + (gameLow ? $"while {exe} fell to {F(low)} fps there, below the {F(target, "0")} fps it needs."
                    : double.IsNaN(low) ? "while the game's rate is not known." : $"while {exe} held {F(low)} fps even in its slowest parts: the stream fell behind.") };
                if (gameLow) { GameAction(f, fg, div, low, hz); f.Note = GameNote; }
                else { f.Streamer = LowerBitrate(ctx, f, 0.8); f.OutsideTitle = "Your Wi-Fi"; f.Outside = WifiAdvice; }
                Add(f);
            }
            // 6. latency, its own finding (never the consequence of a stage above, it does not explain them either): the total and its parts against their limits
            // (the encode part, ALVR's, holds the encoder and the frame's wait for its display slot; the network; the headset's decode; the rest is the game's own
            // time and the queues around it). The action follows the part that is over: the network, then the decode, then the encoder; a wait for the display
            // and the game's own time are notes.
            double lat = Json.Val(net, "latency_ms"), latP95 = Json.Val(net, "latency_p95_ms"), enc = Json.Val(net, "encode_ms"), dec = Json.Val(net, "decode_ms");
            bool latOk = Ok(lat) && Ok(latP95);
            double decLimit = ctx.Kind == HeadsetKind.VisionPro ? DecodeMs : DecodeMsQuest;
            double spike = latOk ? latP95 - lat : double.NaN;
            bool totalOver = latOk && lat > LatencyMs, encOver = Ok(enc) && enc > EncodeMs, netOver = Ok(netMs) && netMs > NetworkWarnMs,
                 spikes = latOk && spike > SpikeWarnMs, decOver = Ok(dec) && dec > decLimit;
            bool netAlert = (Ok(netMs) && netMs > NetworkAlertMs) || (latOk && spike > SpikeAlertMs);
            // the encode part is ALVR's: the encoder plus the frame's wait for its display slot. It is a finding of its own only when the encoder itself (NVENC's
            // median) is above the limit; the wait (the streamer's own pacing, no setting changes it) is a line of the report when something else is over, not a
            // warning (the lab: 23 ms with NVENC at 7.8, 15 ms with NVENC at 7.8; the owner's Dead Space 13.4 with NVENC at 2.7, reported for its 107 ms total)
            double wait = Ok(enc) && !double.IsNaN(encP50) ? Math.Max(0, enc - encP50) : double.NaN;
            bool encSlow = encOver && !(encP50 <= EncodeMs);
            if (totalOver || encSlow || netOver || spikes || decOver)
            {
                double parts = (Ok(enc) ? enc : 0) + (Ok(netMs) ? netMs : 0) + (Ok(dec) ? dec : 0), rest = latOk ? Math.Max(0, lat - parts) : double.NaN;
                string Part(string name, double v, bool over, double limit, string more = null) =>
                    !Ok(v) ? $"{name}: not measured" : $"{name}: {F(v)} ms" + (over ? $", above its {F(limit, "0")} ms" : "") + (more != null ? $" ({more})" : "");
                var over = new List<string>();
                if (encSlow) over.Add("encode"); if (netOver || spikes) over.Add("network"); if (decOver) over.Add("headset decode");
                var f = new Finding { Id = "latency" };
                f.Text = totalOver ? $"Latency: {F(lat, "0")} ms from a head motion to the picture (median, p95 {F(latP95, "0")}), above the {F(LatencyMs, "0")} ms where it is felt."
                    : $"Latency: the {string.Join(" and ", over)} part{(over.Count > 1 ? "s were" : " was")} above {(over.Count > 1 ? "their limits" : "its limit")}" +
                      (latOk ? $" (total {F(lat, "0")} ms, p95 {F(latP95, "0")})." : ".");
                f.Details.Add(Part("encode", enc, encOver, EncodeMs, encOver && !encSlow && !double.IsNaN(wait) ? $"the encoder itself {F(encP50)}, the rest waiting for the display" : null));
                f.Details.Add(!Ok(netMs) ? "network: not measured" : $"network: {F(netMs)} ms" +
                    (netMs > NetworkAlertMs ? $", above the {F(NetworkAlertMs, "0")} ms alert" : netOver ? $", above the {F(NetworkWarnMs, "0")} ms warning" : "") +
                    (spikes ? $" (spikes: p95 {F(spike, "0")} ms above the median{(spike > SpikeAlertMs ? $", above the {F(SpikeAlertMs, "0")} ms alert" : "")}; bursts, most often the Wi-Fi)" : ""));
                f.Details.Add(Part("headset decode", dec, decOver, decLimit));
                if (latOk) f.Details.Add($"the game and its queues: {F(rest, "0")} ms");
                var notes = new List<string>();
                if (netOver || spikes)
                {
                    // what the streamer can do apart from what is the user's own network. The streamer's lever is the bitrate (a frame's network time scales with its
                    // bits; the bitrate is set in Mbps, so a smaller stream or a lower refresh rate sends about as much)
                    f.Streamer = LowerBitrate(ctx, f, netOver ? Math.Min(0.8, NetworkTargetMs / netMs) : 0.8);
                    f.OutsideTitle = "Your Wi-Fi";
                    f.Outside = WifiAdvice;
                    f.Alert = netAlert;
                }
                else if (decOver) f.Streamer = LighterStream(ctx, f, run);
                else if (encSlow) f.Streamer = LighterStream(ctx, f, run);
                if (encOver && !encSlow && !double.IsNaN(wait)) notes.Add("The encode part's extra time is the frame waiting for its display slot (the streamer's pacing), not the encoder: no setting changes it.");
                if (totalOver && rest >= 0.5 * lat) notes.Add("Most of the latency is the game: a higher game frame rate (lighter game settings) shortens it.");
                if (notes.Count > 0) f.Note = string.Join(" ", notes);
                found.Add(f);
            }
            // 7. the tracking: its own chain (the headset's poses to the PC), never the consequence of a stage above. The record counts skipped boundaries only under
            // frame generation (a generated frame needs a pose): without it the count is 0 and drop-outs go unseen
            if (!double.IsNaN(skipped) && skipped > TrackingSkipped)
            {
                var f = new Finding { Id = "tracking", Text = $"The headset's tracking dropped out: {F(skipped * 100)} % of the frames had no fresh head pose. This is on the headset and network side, not the PC's." };
                f.OutsideTitle = "Your Wi-Fi and headset";
                f.Outside = "The headset close to the router on a 5 or 6 GHz channel; for its tracking a lit room and clean cameras.";
                f.Alert = skipped > AlertTrackingSkipped;
                found.Add(f);
            }
            return found;
        }

        /// a lighter stream, as one action the window can apply: on a Vision Pro whose stream size follows the bitrate, the next sharpness preset down, then a lower
        /// bitrate (the size follows it); with a size the user typed (always on a Quest), that size a step smaller. A smaller stream encodes and decodes faster; it does
        /// not send less (the bitrate is set in Mbps)
        static string LighterStream(Context ctx, Finding f, Dictionary<string, object> run)
        {
            if (ctx.Kind == HeadsetKind.VisionPro && !ctx.StreamSizeManual)
            {
                string next = ctx.StreamDensity == "sharp" ? "balanced" : ctx.StreamDensity == "balanced" ? "performance" : null;
                if (next == null) return LowerBitrate(ctx, f, 0.8) + " The stream's size follows the bitrate.";
                f.SettingKey = "video.stream_density"; f.SettingValue = next;
                return $"Use the {char.ToUpperInvariant(next[0]) + next.Substring(1)} stream sharpness: a smaller stream to encode and decode.";
            }
            var eye = (Json.Obj(run, "pipeline") is Dictionary<string, object> pl && pl.TryGetValue("stream_eye", out var e) ? e as object[] : null)?.Select(v => Convert.ToDouble(v, Ic)).ToArray();
            if (eye == null || eye.Length != 2) return "Lower the stream's resolution in Settings.";
            int w = (int)(eye[0] * ResolutionStep) / 32 * 32, h = (int)(eye[1] * ResolutionStep) / 32 * 32;
            if (w < 1024 || h < 1024) return "Lower the stream's resolution in Settings.";
            f.SettingKey = StreamEyeKey; f.SettingValue = $"{w}x{h}";
            return $"Lower the stream's resolution from {F(eye[0], "0")}x{F(eye[1], "0")} to {w}x{h} per eye: a smaller stream to encode and decode.";
        }

        /// the bitrate lowered by `factor` (down to a multiple of 10 Mbps, at least 10) when the session's constant bitrate is known; sets the finding's setting
        static string LowerBitrate(Context ctx, Finding f, double factor)
        {
            double cur = ctx.BitrateMbps;
            int to = double.IsNaN(cur) ? 0 : Math.Max(10, (int)(Math.Floor(cur * factor / 10) * 10));
            if (double.IsNaN(cur) || to >= cur) return "Lower the bitrate in Settings.";
            f.SettingKey = BitrateKey; f.SettingValue = to;
            return $"Lower the bitrate from {F(cur, "0")} to {to} Mbps.";
        }

        /// the game below its target: frame generation on (x2), or x3 from x2 when the game holds a third of the display rate
        static void GameAction(Finding f, bool fg, double div, double fps, double hz)
        {
            if (!fg) { f.Streamer = "Turn frame generation on (x2): the headset gets the full rate from half the game's frames."; f.SettingKey = "video.frame_gen"; f.SettingValue = true; }
            else if (div == 2 && fps >= GameBelowTarget * hz / 3) { f.Streamer = "Use frame generation x3: the game then needs only a third of the display rate."; f.SettingKey = "video.frame_gen_rate"; f.SettingValue = "third"; }
        }

        public static bool AnyAlert(List<Finding> found) => found != null && found.Any(f => f.Alert);

        public static string Lower(string t) => string.IsNullOrEmpty(t) ? t : char.ToLowerInvariant(t[0]) + t.Substring(1);

        /// one line for the footer: the cause, its action, and how many consequences
        public static string Summary(List<Finding> found)
        {
            if (found == null || found.Count == 0) return null;
            var first = found.Find(x => !x.Consequence) ?? found[0];
            int more = found.Count - 1;
            var action = first.Streamer ?? first.Outside ?? first.Note;
            return (AnyAlert(found) ? "VR guard alert: " : "VR guard warning: ") + first.Text + (action != null ? " " + action : "") + (more > 0 ? $" (+{more} more)" : "");
        }
    }

    /// The VR guard's report (docs/PLAN_VR_GUARD.md step 4): what happened in the session (the cause first, then its consequences) and what to change, in two
    /// columns when the diagnosis has both: the streamer (each action with an Apply button: `apply` writes it and says when it takes effect) and the game (advice
    /// only). Non-modal: opened from the streamer window's footer or its notification, after the game.
    public class VrGuardForm : DpiForm
    {
        public VrGuardForm(string title, List<VrGuardRules.Finding> found, Func<string, object, string> apply)
        {
            Text = "AirFrameXR \u2013 VR guard";
            Icon = Ui.AppIcon();
            Font = Ui.Body;
            FormBorderStyle = FormBorderStyle.FixedDialog;
            MaximizeBox = MinimizeBox = false;
            StartPosition = FormStartPosition.CenterParent;
            AutoSize = true;
            AutoSizeMode = AutoSizeMode.GrowAndShrink;
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Padding = new Padding(12) };
            p.Controls.Add(new Label { Text = title, AutoSize = true, Font = Ui.Big, Margin = new Padding(3, 3, 3, 9) });
            found = found ?? new List<VrGuardRules.Finding>();
            bool first = true;
            foreach (var f in found)
            {
                p.Controls.Add(Ui.Line(first ? f.Text : (f.Consequence ? "Also, as a consequence: " : "Also: ") + VrGuardRules.Lower(f.Text), first ? Ui.Bold : Ui.Body));
                foreach (var dl in f.Details)
                {
                    var l = Ui.Line("\u2022 " + dl);
                    l.Margin = new Padding(18, 0, 3, 0);
                    p.Controls.Add(l);
                }
                first = false;
            }
            // what to change: for each finding that is not a consequence (a consequence goes away with its cause): the streamer (with Apply) on the left, what is
            // outside it on the right, each cell with its own heading (the user's Wi-Fi, the headset, the NVIDIA App, the game)
            var acts = found.Where(f => !f.Consequence && (f.Streamer != null || f.Outside != null)).ToList();
            var notes = found.Where(f => !f.Consequence && f.Note != null).Select(f => f.Note).ToList();
            bool two = acts.Any(f => f.Streamer != null && f.Outside != null);
            var t = new TableLayoutPanel { AutoSize = true, ColumnCount = two ? 2 : 1, Margin = new Padding(3, 12, 3, 3) };
            Label Head(string x) => new Label { Text = x, AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 3, 12, 0) };
            Label Cell(string x, Color? c = null) => new Label { Text = x, AutoSize = true, MaximumSize = new Size(360, 0), Margin = new Padding(3, 3, 12, 3), ForeColor = c ?? SystemColors.ControlText };
            FlowLayoutPanel Stack() => new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 0, 0, 6) };
            int row = 0;
            foreach (var f in acts)
            {
                int col = 0;
                if (f.Streamer != null)
                {
                    var cell = Stack();
                    cell.Controls.Add(Head("The streamer"));
                    cell.Controls.Add(Cell(f.Streamer));
                    if (f.SettingKey != null)
                    {
                        var b = new Button { Text = "Apply", AutoSize = true, Enabled = apply != null };
                        var result = Cell("", Color.DimGray);
                        result.Visible = false;   // shown with what Apply did
                        b.Click += (s, e) =>
                        {
                            string msg;
                            try { msg = apply(f.SettingKey, f.SettingValue); } catch (Exception ex) { msg = "Not applied: " + ex.Message; }
                            result.Text = msg;
                            result.Visible = true;
                            b.Enabled = false;
                        };
                        cell.Controls.Add(b);
                        cell.Controls.Add(result);
                    }
                    t.Controls.Add(cell, col++, row);
                }
                if (f.Outside != null)
                {
                    var cell = Stack();
                    cell.Controls.Add(Head(f.OutsideTitle ?? "Outside the streamer"));
                    cell.Controls.Add(Cell(f.Outside));
                    t.Controls.Add(cell, col, row);
                }
                row++;
            }
            if (acts.Count > 0) p.Controls.Add(t);
            foreach (var n in notes) p.Controls.Add(Ui.Line(n));
            var close = new Button { Text = "Close", AutoSize = true, Margin = new Padding(3, 12, 3, 3) };
            close.Click += (s, e) => Close();
            CancelButton = close;
            p.Controls.Add(close);
            Controls.Add(p);   // DpiForm resumes the layout at load, once the window is scaled for its monitor
        }
    }
}
