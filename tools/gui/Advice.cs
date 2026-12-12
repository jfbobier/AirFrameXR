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
                            When = DateTimeOffset.FromUnixTimeSeconds((long)Json.Val(s, "start", 0)).LocalDateTime, Fps = Json.Val(s, "rendered_fps"), Hz = Json.Val(s, "display_hz"), RepTyp = HeadsetShown.Repeated(s) * 100, RepP90 = Json.Val(s, "headset_repeated_p90") * 100,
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
            string logSrc = facts.Windows > 0 ? string.Format(L.Advice_FromYourLogs, facts.Run, facts.Windows) : "";

            // encoder headroom: the generator needs 1-3 ms per output on top of the encode (docs: GPU and encoder family)
            double enc = r != null && r.EncodeP95 > 0 ? r.EncodeP95 : double.NaN; string encSrc = L.Advice_FromEncoderTest;
            if (!double.IsNaN(facts.EncodeP95) && (double.IsNaN(enc) || r == null)) { enc = facts.EncodeP95; encSrc = logSrc; }
            if (!double.IsNaN(enc) && enc >= AdviceLimits.EncodeHintShare * period)
                s.Add(new Suggestion { Sev = enc >= AdviceLimits.EncodeWarnShare * period ? Sev.Warn : Sev.Hint, Knob = L.Advice_KnobNvencPreset, Source = encSrc,
                    Title = L.Advice_EncoderLittleRoom,
                    Measured = string.Format(L.Advice_EncoderMeasured, F(enc), F(period), F(100 * enc / period, "0")),
                    Do = L.Advice_EncoderDo });

            // tracking spacing = Wi-Fi quality in one number
            double gapP95 = double.NaN; string gapSrc = "";
            if (r != null && r.SceneRan && r.HeadGapP95Ms > 0) { gapP95 = r.HeadGapP95Ms; gapSrc = L.Advice_FromSceneTest; }
            else if (!double.IsNaN(facts.TrackGapP95)) { gapP95 = facts.TrackGapP95; gapSrc = logSrc; }
            bool lowRate = r != null && r.SceneRan && fps > 0 && r.HeadSamplesPerS > 0 && r.HeadSamplesPerS < AdviceLimits.HeadSampleShare * fps;
            bool burstLogs = !double.IsNaN(facts.TrackOver15Share) && facts.TrackOver15Share > AdviceLimits.TrackBurstShare;
            if ((!double.IsNaN(gapP95) && gapP95 > AdviceLimits.TrackGapP95Ms) || lowRate || burstLogs)
                s.Add(new Suggestion { Sev = Sev.Warn, Knob = L.Advice_KnobWirelessLink, Source = gapSrc.Length > 0 ? gapSrc : logSrc,
                    Title = L.Advice_TrackingBursts,
                    Measured = (double.IsNaN(gapP95) ? "" : string.Format(L.Advice_TrackingGapsP95, F(gapP95))) + (burstLogs ? string.Format(L.Advice_GapsOver15Ms, F(100 * facts.TrackOver15Share, "0.0")) : "") + (lowRate ? string.Format(L.Advice_SamplesAgainstHz, F(r.HeadSamplesPerS, "0"), F(fps, "0")) : ""),
                    Do = L.Advice_WifiDo });
            if (r != null && r.SceneRan && r.SameTsPct >= AdviceLimits.SameSamplePct)
                s.Add(new Suggestion { Sev = Sev.Hint, Knob = L.Advice_KnobTrackingStamps, Source = L.Advice_FromSceneTest,
                    Title = L.Advice_SameHeadSample,
                    Measured = string.Format(L.Advice_SameSampleMeasured, F(r.SameTsPct, "0.0")),
                    Do = L.Advice_SameSampleDo });

            // GPU power state: a laptop GPU that idles while it streams makes the encode slow
            if (facts.GpuSamples >= AdviceLimits.GpuMinSamples && !double.IsNaN(facts.VideoMhz) && facts.VideoMhz > 0 && facts.VideoMhz < AdviceLimits.GpuVideoClockMhz && facts.GpuPct < AdviceLimits.GpuBusyPct)
                s.Add(new Suggestion { Sev = Sev.Warn, Knob = "--gpu-keepalive", Source = logSrc,
                    Title = L.Advice_GpuLowPower,
                    Measured = string.Format(L.Advice_GpuMeasured, facts.Pstate, F(facts.VideoMhz, "0"), F(facts.GpuPct, "0")),
                    Do = L.Advice_GpuDo,
                    Apply = () => { var st = new AppSettings(); st.GpuKeepalive = 90; st.Save(); }, ApplyText = L.Advice_KeepGpuAwake });

            // the display rate in force
            if (hs != null && hs.Rates != null && hs.Rates.Count > 1)
                s.Add(new Suggestion { Sev = Sev.Info, Knob = L.Advice_KnobRefreshRate, Source = L.Advice_FromHandshake,
                    Title = string.Format(L.Advice_HeadsetCanRunAt, string.Join(" / ", hs.Rates.Select(x => F(x, "0")))),
                    Measured = (hs.IsVisionPro ? L.Advice_RateVisionPro : L.Advice_RateInForce) + L.Advice_RateCapsMove,
                    Do = hs.IsVisionPro ? L.Advice_RateDoVisionPro : L.Advice_RateDoOther });

            // debug logging costs send delay
            if (debugOn)
                s.Add(new Suggestion { Sev = Sev.Hint, Knob = L.Advice_KnobDebugLogging, Source = L.Advice_YourSettings,
                    Title = L.Advice_DebugLoggingOn,
                    Measured = L.Advice_DebugMeasured,
                    Do = L.Advice_DebugDo, Apply = turnDebugOff, ApplyText = L.Advice_TurnDebugOff });

            // per game, from the records
            foreach (var g in facts.Games)
            {
                string who = $"{g.Name} ({g.When:yyyy-MM-dd})";
                string src = string.Format(L.Advice_FromYourRecords, who, g.Headset);
                bool gen = g.Level.Length > 0 && g.Level != "off";
                string lvl = g.Level == "off" ? "off" : Ui.FgName(g.Level);
                if (!gen && g.Hz > 0 && g.Fps > 0 && g.Fps < AdviceLimits.GameBelowRate * g.Hz && g.RepTyp > AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = L.Advice_KnobFrameGen, Source = src, Title = string.Format(L.Advice_FrameGenWouldHelp, g.Name),
                        Measured = string.Format(L.Advice_FrameGenMeasured, F(g.Fps, "0"), F(g.Hz, "0"), F(g.RepTyp)),
                        Do = L.Advice_FrameGenDo,
                        Apply = () => { var st = new AppSettings(); st.FrameGen = true; st.FrameGenRecommended = true; st.Save(); }, ApplyText = L.Advice_TurnFrameGenOn });
                if (gen && g.HostRep >= AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = L.Advice_KnobFrameGenRate, Source = src, Title = string.Format(L.Advice_GameCouldNotKeepUp, g.Name, lvl),
                        Measured = string.Format(L.Advice_ReSentMeasured, F(g.HostRep), F(g.RepTyp)),
                        Do = L.Advice_LowerRateDo,
                        Apply = g.Level == "half" ? (Action)(() => { var st = new AppSettings(); st.FrameGen = true; st.FrameGenRate = "third"; st.FrameGenRecommended = false; st.Save(); }) : null,
                        ApplyText = L.Advice_UseX3 });
                else if (gen && g.RepTyp >= AdviceLimits.RepeatedPct)
                    s.Add(new Suggestion { Sev = Sev.Hint, Knob = L.Advice_KnobArrivalWifi, Source = src, Title = string.Format(L.Advice_StillRepeated, g.Name, F(g.RepTyp), lvl),
                        Measured = string.Format(L.Advice_RepeatsMeasured, F(g.RepTyp), F(g.RepP90), F(g.HostRep)),
                        Do = L.Advice_KeepingUpDo });
            }
            return s.OrderByDescending(x => (int)x.Sev).ToList();
        }

        /// The suggestions as controls for the results page.
        public static Control Panel(List<Suggestion> list, int top = 0)
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 8, 0, 0) };
            var head = Ui.Line(L.Advice_Suggestions, Ui.Big); head.ForeColor = Ui.Accent; p.Controls.Add(head);
            var note = Ui.Line(L.Advice_PanelNote);
            note.ForeColor = Color.DimGray; p.Controls.Add(note);
            if (list.Count == 0) { p.Controls.Add(Ui.Line(L.Advice_NothingToSuggest)); return p; }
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
                var m = Ui.Line(L.Advice_Measured + x.Measured); m.ForeColor = Color.DimGray; box.Controls.Add(m);
                box.Controls.Add(Ui.Line(L.Advice_WhatToDo + x.Do));
                var src = Ui.Line(x.Source + (x.Knob.Length > 0 ? L.Advice_Knob + x.Knob : ""), new Font("Segoe UI", 8.5f)); src.ForeColor = Color.DimGray; box.Controls.Add(src);
                if (x.Apply != null)
                {
                    var b = new Button { Text = x.ApplyText ?? L.Advice_Apply, AutoSize = true, Margin = new Padding(3, 2, 3, 2) };
                    var ap = x.Apply;
                    b.Click += (s, e) => { ap(); b.Enabled = false; b.Text = L.Advice_Done; };
                    box.Controls.Add(b);
                }
                into.Controls.Add(box);
            }
            if (more.Controls.Count > 0) p.Controls.Add(Ui.Expander(L.Advice_MoreSuggestions + more.Controls.Count + ")", more));
            return p;
        }
    }
}
