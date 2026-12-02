// Suggestions for the Diagnose window and the wizard's results page, from docs/PERFORMANCE_KNOBS.md: each knob there names what should drive it; this reads
// those measurements (the wizard's tests of this run, and, when there are any, the logs: the newest debug session and the per-game records) and proposes
// the knob with the number next to it. The streamer measures and records, this only proposes: the user applies.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public enum Sev { Info, Hint, Warn }

    public class Suggestion
    {
        public Sev Sev;
        public string Title = "", Measured = "", Do = "", Source = "", Knob = "";
        public Action Apply; public string ApplyText;
    }

    /// What the logs say. Everything optional: no debug session, no games played, an empty report.
    public class LogFacts
    {
        public string Run = ""; public DateTime When;
        public int Windows;                                  // encoder_stats windows with the game streaming
        public double EncodeP95, TrackGapP95, TrackOver15Share;
        public double VideoMhz, GpuPct; public string Pstate = ""; public int GpuSamples;
        public class Game { public string Name = "", Exe = "", Headset = "", Level = ""; public DateTime When; public double Fps, Hz, RepTyp, RepP90, HostRep, LatencyMs; }
        public List<Game> Games = new List<Game>();

        static double Median(List<double> v) { if (v.Count == 0) return double.NaN; v.Sort(); return v[v.Count / 2]; }

        /// The newest debug session with a game streaming in it (at most the five newest are looked at), and the latest session of each recorded game.
        public static LogFacts Read(string logsDir, string gamesDir)
        {
            var f = new LogFacts();
            try
            {
                var debug = Path.Combine(logsDir, "debug");
                if (Directory.Exists(debug))
                    foreach (var dir in new DirectoryInfo(debug).GetDirectories().OrderByDescending(d => d.Name).Take(5))
                        if (f.ReadRun(dir.FullName)) { f.Run = dir.Name; f.When = dir.LastWriteTime; break; }
            }
            catch (Exception e) { Log.Write("WARN", "advice: debug logs: " + e.Message); }
            try
            {
                if (Directory.Exists(gamesDir))
                    foreach (var file in Directory.GetFiles(gamesDir, "*.json").Where(x => !global::AirFrameXR.Games.IsHiddenFile(x)))
                    {
                        var g = Json.Load(file);
                        if (!(g.TryGetValue("sessions", out var so) && so is object[] ss && ss.Length > 0 && ss[ss.Length - 1] is Dictionary<string, object> s)) continue;
                        var net = Json.Obj(s, "net");
                        var name = g.TryGetValue("name", out var n) && n is string ns && ns.Length > 0 ? ns : (g.TryGetValue("exe", out var e) ? Convert.ToString(e) : Path.GetFileNameWithoutExtension(file));
                        f.Games.Add(new Game
                        {
                            Name = name, Exe = g.TryGetValue("exe", out var ex) ? Convert.ToString(ex) : "", Headset = s.TryGetValue("headset", out var h) ? Convert.ToString(h) : "", Level = s.TryGetValue("level", out var l) ? Convert.ToString(l) : "",
                            When = DateTimeOffset.FromUnixTimeSeconds((long)Json.Val(s, "start", 0)).LocalDateTime, Fps = Json.Val(s, "rendered_fps"), Hz = Json.Val(s, "display_hz"), RepTyp = Json.Val(s, "headset_repeated_typ") * 100, RepP90 = Json.Val(s, "headset_repeated_p90") * 100,
                            HostRep = Json.Val(s, "host_repeats_typ") * 100, LatencyMs = Json.Val(net, "latency_ms"),
                        });
                    }
                f.Games = f.Games.OrderByDescending(x => x.When).Take(4).ToList();
            }
            catch (Exception e) { Log.Write("WARN", "advice: game records: " + e.Message); }
            return f;
        }

        bool ReadRun(string dir)
        {
            var ev = Path.Combine(dir, "host_events.jsonl");
            if (!File.Exists(ev)) return false;
            var enc = new List<double>(); var gap = new List<double>();
            double over = 0, n = 0;
            foreach (var line in File.ReadLines(ev).Reverse().Take(4000))   // the end of a long session is what the setup looks like now
            {
                if (line.IndexOf("\"encoder_stats\"", StringComparison.Ordinal) < 0) continue;
                Dictionary<string, object> j; try { j = Json.Parse(line); } catch { continue; }
                var d = Json.Obj(j, "data"); if (d == null) continue;
                var name = j.TryGetValue("event", out var en) ? Convert.ToString(en) : "";
                if (name == "encoder_stats")
                {
                    if (!(Json.Val(d, "fps", 0) >= AdviceLimits.StreamingWindowFps)) continue;   // a window of the game streaming (at the display rate, 60 Hz or more; menus and idle are 30 fps green frames)
                    var gp = Json.Obj(Json.Obj(d, "tracking_gap_ms") != null ? d : null, "tracking_gap_ms");
                    var p = Json.Val(d, "encode_ms_p95"); if (!double.IsNaN(p) && p > 0) enc.Add(p);
                    if (gp != null) { var g95 = Json.Val(gp, "p95"); if (!double.IsNaN(g95)) gap.Add(g95); over += Json.Val(gp, "over_15ms", 0); n += Json.Val(gp, "n", 0); }
                    Windows++;
                }
            }
            if (Windows < AdviceLimits.MinWindows) { Windows = 0; return false; }
            EncodeP95 = Median(enc); TrackGapP95 = Median(gap); TrackOver15Share = n > 0 ? over / n : double.NaN;
            var gpu = Path.Combine(dir, "gpu.csv");
            if (File.Exists(gpu))
            {
                var vid = new List<double>(); var util = new List<double>(); var ps = new Dictionary<string, int>();
                foreach (var l in File.ReadLines(gpu).Skip(1))
                {
                    var c = l.Split(',');
                    if (c.Length < 11) continue;
                    if (double.TryParse(c[1], NumberStyles.Float, CultureInfo.InvariantCulture, out var u)) util.Add(u);
                    if (double.TryParse(c[7], NumberStyles.Float, CultureInfo.InvariantCulture, out var v)) vid.Add(v);
                    ps[c[10]] = ps.TryGetValue(c[10], out var k) ? k + 1 : 1;
                }
                GpuSamples = util.Count; GpuPct = Median(util); VideoMhz = Median(vid);
                Pstate = ps.Count > 0 ? ps.OrderByDescending(x => x.Value).First().Key : "";
            }
            return true;
        }
    }

    public static class Advice
    {
        static string F(double v, string fmt = "0.#") => v.ToString(fmt, CultureInfo.InvariantCulture);

        /// r: the wizard's measurements of this run (null: none); facts: the logs; fps: the refresh rate in use. debugOn: the launcher's debug tick.
        public static List<Suggestion> From(Results r, Handshake hs, double fps, bool debugOn, LogFacts facts, Action turnDebugOff = null)
        {
            var s = new List<Suggestion>();
            facts = facts ?? new LogFacts();
            double period = fps > 0 ? 1000.0 / fps : 11.1;
            string logSrc = facts.Windows > 0 ? $"from your logs (debug session {facts.Run}, {facts.Windows} windows of streaming)" : "";

            // encoder headroom: the generator needs 1-3 ms per output on top of the encode (docs: GPU and encoder family)
            double enc = r != null && r.EncodeP95 > 0 ? r.EncodeP95 : double.NaN; string encSrc = "from the wizard's encoder test";
            if (!double.IsNaN(facts.EncodeP95) && (double.IsNaN(enc) || r == null)) { enc = facts.EncodeP95; encSrc = logSrc; }
            if (!double.IsNaN(enc) && enc >= AdviceLimits.EncodeHintShare * period)
                s.Add(new Suggestion { Sev = enc >= AdviceLimits.EncodeWarnShare * period ? Sev.Warn : Sev.Hint, Knob = "NVENC preset / resolution", Source = encSrc,
                    Title = "The encoder leaves little room for frame generation",
                    Measured = $"encode p95 {F(enc)} ms of a {F(period)} ms period ({F(100 * enc / period, "0")} %); the generator adds about 1-3 ms per output",
                    Do = "keep the P2/P3 low-latency preset and foveated encoding; if you use frame generation, a lower resolution per eye buys the room" });

            // tracking spacing = Wi-Fi quality in one number
            double gapP95 = double.NaN; string gapSrc = "";
            if (r != null && r.SceneRan && r.HeadGapP95Ms > 0) { gapP95 = r.HeadGapP95Ms; gapSrc = "from the wizard's scene test"; }
            else if (!double.IsNaN(facts.TrackGapP95)) { gapP95 = facts.TrackGapP95; gapSrc = logSrc; }
            bool lowRate = r != null && r.SceneRan && fps > 0 && r.HeadSamplesPerS > 0 && r.HeadSamplesPerS < AdviceLimits.HeadSampleShare * fps;
            bool burstLogs = !double.IsNaN(facts.TrackOver15Share) && facts.TrackOver15Share > AdviceLimits.TrackBurstShare;
            if ((!double.IsNaN(gapP95) && gapP95 > AdviceLimits.TrackGapP95Ms) || lowRate || burstLogs)
                s.Add(new Suggestion { Sev = Sev.Warn, Knob = "the wireless link", Source = gapSrc.Length > 0 ? gapSrc : logSrc,
                    Title = "The headset's tracking arrives in bursts",
                    Measured = (double.IsNaN(gapP95) ? "" : $"tracking gaps p95 {F(gapP95)} ms (a regular stream is under 12) ") + (burstLogs ? $"{F(100 * facts.TrackOver15Share, "0.0")} % of gaps over 15 ms " : "") + (lowRate ? $"{F(r.HeadSamplesPerS, "0")} samples/s against {F(fps, "0")} Hz" : ""),
                    Do = "this is the Wi-Fi: a 5 GHz or 6 GHz channel without neighbours (a neighbour's network cost one night its smoothness; channel 149 cured it), the PC on Ethernet, the router in the room" });
            if (r != null && r.SceneRan && r.SameTsPct >= AdviceLimits.SameSamplePct)
                s.Add(new Suggestion { Sev = Sev.Hint, Knob = "the headset's tracking stamps", Source = "from the wizard's scene test",
                    Title = "Some frames carry the same head sample as the one before",
                    Measured = $"{F(r.SameTsPct, "0.0")} % of frames share the previous frame's tracking timestamp",
                    Do = "the headset skips them (shown fps a little under the host's). Seen on the Vision Pro in heavy games: the game reads its pose in bursts; nothing to set here" });

            // GPU power state: a laptop GPU that idles while it streams makes the encode slow
            if (facts.GpuSamples >= AdviceLimits.GpuMinSamples && !double.IsNaN(facts.VideoMhz) && facts.VideoMhz > 0 && facts.VideoMhz < AdviceLimits.GpuVideoClockMhz && facts.GpuPct < AdviceLimits.GpuBusyPct)
                s.Add(new Suggestion { Sev = Sev.Warn, Knob = "--gpu-keepalive", Source = logSrc,
                    Title = "The GPU sits in a low power state while streaming",
                    Measured = $"power state {facts.Pstate}, video clock {F(facts.VideoMhz, "0")} MHz, GPU {F(facts.GpuPct, "0")} % busy (a laptop at P8 took 30 ms to encode what P0 does in 9)",
                    Do = "a small load (90 % duty) that keeps the GPU out of idle: the button sets it for the next streamer start (video.gpu_keepalive); or set the Windows power mode and the NVIDIA power management to maximum performance",
                    Apply = () => { var st = new AppSettings(); st.GpuKeepalive = 90; st.Save(); }, ApplyText = "Keep the GPU awake (next start)" });

            // the display rate in force
            if (hs != null && hs.Rates != null && hs.Rates.Count > 1)
                s.Add(new Suggestion { Sev = Sev.Info, Knob = "display refresh rate", Source = "from the headset's handshake",
                    Title = $"The headset can run at {string.Join(" / ", hs.Rates.Select(x => F(x, "0")))} Hz",
                    Measured = (hs.IsVisionPro ? "the Vision Pro switches between 90 and 100 Hz as visionOS decides (100 under 50 Hz lighting); " : "the rate in force is the one the headset or its app set; ") + "the generation caps move with it (30 fps at 90 Hz, 33 at 100)",
                    Do = hs.IsVisionPro ? "nothing to choose: if a game flips between clean and dirty with the room's lighting, that is why" : "nothing to choose here: the rate is set in the headset or its app" });

            // debug logging costs send delay
            if (debugOn)
                s.Add(new Suggestion { Sev = Sev.Hint, Knob = "Debug logging", Source = "your settings",
                    Title = "Debug logging is on",
                    Measured = "it cost 4.6 ms of send delay per frame on the reference PC (encode p95 4.3 -> 9.0 ms); the debug sessions this page reads exist because it was on",
                    Do = "leave it on only while investigating, then turn it off", Apply = turnDebugOff, ApplyText = "Turn debug logging off" });

            // per game, from the records
            foreach (var g in facts.Games)
            {
                string who = $"{g.Name} ({g.When:yyyy-MM-dd})";
                string src = $"from your records, last session of {who} on {g.Headset}";
                bool gen = g.Level.Length > 0 && g.Level != "off";
                string lvl = g.Level == "off" ? "off" : Ui.FgName(g.Level);
                if (!gen && g.Hz > 0 && g.Fps > 0 && g.Fps < AdviceLimits.GameBelowRate * g.Hz && g.RepTyp > AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = "Frame generation", Source = src, Title = $"{g.Name}: frame generation would probably help",
                        Measured = $"it ran at {F(g.Fps, "0")} fps on a {F(g.Hz, "0")} Hz panel and the headset repeated {F(g.RepTyp)} % of its refreshes",
                        Do = "switch Frame generation on in the streamer window and leave it on Auto; some games look better raw (a 56 fps game was preferred to generated frames), so it is a taste, not a rule",
                        Apply = () => { var st = new AppSettings(); st.FrameGen = true; st.FrameGenRecommended = true; st.Save(); }, ApplyText = "Turn frame generation on (Auto)" });
                if (gen && g.HostRep >= AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = "Frame generation rate", Source = src, Title = $"{g.Name}: the game could not keep up with its rate ({lvl})",
                        Measured = $"the streamer re-sent {F(g.HostRep)} % of its outputs because the game had not delivered (frozen content the headset counts as shown); the headset itself repeated {F(g.RepTyp)} %",
                        Do = "choose the next lower rate (x3 under x2): Auto does it after one more run",
                        Apply = g.Level == "half" ? (Action)(() => { var st = new AppSettings(); st.FrameGen = true; st.FrameGenRate = "third"; st.FrameGenRecommended = false; st.Save(); }) : null,
                        ApplyText = "Use x3" });
                else if (gen && g.RepTyp >= AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = "Arrival / Wi-Fi", Source = src, Title = $"{g.Name}: the headset still repeated {F(g.RepTyp)} % of its refreshes at {lvl}",
                        Measured = $"typical window {F(g.RepTyp)} %, heavy parts {F(g.RepP90)} %, host repeats {F(g.HostRep)} %",
                        Do = "the game is keeping up, so look at the wireless link: a 5 GHz or 6 GHz channel without neighbours, the PC on Ethernet, the router in the room" });
            }
            return s.OrderByDescending(x => (int)x.Sev).ToList();
        }

        /// The suggestions as controls for the results page.
        public static Control Panel(List<Suggestion> list, int top = 0)
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 8, 0, 0) };
            var head = Ui.Line("Suggestions", Ui.Big); head.ForeColor = Ui.Accent; p.Controls.Add(head);
            var note = Ui.Line("From docs\\PERFORMANCE_KNOBS.md, with this PC's measurements: the wizard's tests of this run and, when there are any, your logs and game records. Each says what it measured; nothing is changed unless you press a button.");
            note.ForeColor = Color.DimGray; p.Controls.Add(note);
            if (list.Count == 0) { p.Controls.Add(Ui.Line("Nothing to suggest: no measurement points to a knob worth changing.")); return p; }
            // `top` > 0: the first few (the list is ordered, warnings first) and the rest behind "More suggestions"
            var more = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true };
            int n = 0;
            foreach (var x in list)
            {
                var into = top > 0 && n++ >= top ? more : p;
                var box = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 6, 0, 2), Padding = new Padding(8, 4, 8, 4), MinimumSize = new Size(780, 0), BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9) };
                var t = Ui.Line((x.Sev == Sev.Warn ? "⚠  " : x.Sev == Sev.Info ? "✓  " : "•  ") + x.Title, Ui.Bold);
                t.ForeColor = x.Sev == Sev.Warn ? Color.Firebrick : x.Sev == Sev.Info ? Color.SeaGreen : Color.Black;
                box.Controls.Add(t);
                var m = Ui.Line("Measured: " + x.Measured); m.ForeColor = Color.DimGray; box.Controls.Add(m);
                box.Controls.Add(Ui.Line("What to do: " + x.Do));
                var src = Ui.Line(x.Source + (x.Knob.Length > 0 ? "   ·   knob: " + x.Knob : ""), new Font("Segoe UI", 8.5f)); src.ForeColor = Color.DimGray; box.Controls.Add(src);
                if (x.Apply != null)
                {
                    var b = new Button { Text = x.ApplyText ?? "Apply", AutoSize = true, Margin = new Padding(3, 2, 3, 2) };
                    var ap = x.Apply;
                    b.Click += (s, e) => { ap(); b.Enabled = false; b.Text = "Done"; };
                    box.Controls.Add(b);
                }
                into.Controls.Add(box);
            }
            if (more.Controls.Count > 0) p.Controls.Add(Ui.Expander("More suggestions (" + more.Controls.Count + ")", more));
            return p;
        }
    }
}
