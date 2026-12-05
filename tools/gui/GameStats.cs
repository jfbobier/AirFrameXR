// The Statistics page of AirFrameXR.exe (until 2.0 performance.exe, a window of its own): the games that have run (left) and what was stored for the selected one (right): the last session as a strip and
// tiles, the trends, the last run over time, the recent sessions, and an export of the logs. Data: config\games\<exe>.json written by the streamer. Its drawings are in StatsCharts.cs.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class StatsPage : Page
    {
        readonly AppSettings settings = new AppSettings();
        readonly ListBox games = new ListBox { Dock = DockStyle.Fill, IntegralHeight = false, BorderStyle = BorderStyle.None, Font = Ui.Body };
        readonly FlowLayoutPanel right = new FlowLayoutPanel { Dock = DockStyle.Fill, FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true, Padding = new Padding(12, 8, 12, 8), BackColor = Color.White };
        readonly List<string> stems = new List<string>();   // parallel to the list box rows
        readonly Dictionary<string, Dictionary<string, object>> data = new Dictionary<string, Dictionary<string, object>>();

        public StatsPage(string select)
        {
            // the one preference (debug logging and the logs folder are in the window's footer since 2.0)
            var autoDel = new CheckBox { Text = "Delete the records of games that are no longer installed", AutoSize = true, Checked = settings.AutoDeleteGameLogs, Margin = new Padding(3, 4, 3, 4) };
            autoDel.CheckedChanged += (s, e) => { bool on = autoDel.Checked; settings.Change(st => st.AutoDeleteGameLogs = on); if (autoDel.Checked) { Scan(); Fill(null); } };
            var bottom = new FlowLayoutPanel { Dock = DockStyle.Bottom, AutoSize = true, Padding = new Padding(10, 2, 10, 4), BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9) };
            bottom.Controls.Add(autoDel);

            var left = new Panel { Dock = DockStyle.Left, Width = 260, Padding = new Padding(8), BackColor = Color.FromArgb(0xF3, 0xF5, 0xF9) };
            left.Controls.Add(games);
            games.BackColor = left.BackColor;
            Controls.Add(right);
            Controls.Add(left);
            Controls.Add(bottom);
            games.SelectedIndexChanged += (s, e) => Render();
            right.SizeChanged += (s, e) => FitDrawings();
            if (settings.AutoDeleteGameLogs) Scan();
            Fill(select);
            Load += (s, e) => { ActiveControl = games; right.AutoScrollPosition = Point.Empty; };   // focus on the list of games: a control lower in the right pane would scroll it
        }

        /// Games recorded since the page was built (a game ended while the window was open) show when it comes back to the front; the selection stays.
        protected override void PageShown(bool first)
        {
            if (first) return;
            var sel = games.SelectedIndex >= 0 && games.SelectedIndex < stems.Count ? stems[games.SelectedIndex] : null;
            Fill(sel);
        }

        static string N(double v, string fmt = "0.0") => double.IsNaN(v) ? "-" : v.ToString(fmt, CultureInfo.InvariantCulture);

        // a record whose game has recorded paths and none of them exists any more: the game was uninstalled
        void Scan()
        {
            foreach (var f in Games.Files().Where(f => !Games.IsHiddenFile(f)).ToList())
            {
                var g = Json.Load(f);
                if (g.TryGetValue("paths", out var p) && p is object[] arr && arr.Length > 0 && !arr.Any(o => File.Exists(o as string ?? "")))
                {
                    try { File.Delete(f); Log.Write("INFO", "logs: deleted the record of an uninstalled game: " + Path.GetFileName(f)); } catch { }
                }
            }
        }

        void Fill(string select)
        {
            games.Items.Clear(); stems.Clear(); data.Clear();
            var rows = new List<(string stem, string label, long when)>();
            foreach (var f in Games.Files().Where(f => !Games.IsHiddenFile(f)))
            {
                var g = Json.Load(f);
                var stem = Path.GetFileNameWithoutExtension(f);
                data[stem] = g;
                var name = Json.Text(g, "name"); if (name.Length == 0) name = Json.Text(g, "exe", stem);
                long when = 0;
                if (g.TryGetValue("sessions", out var so) && so is object[] ss && ss.Length > 0 && ss[ss.Length - 1] is Dictionary<string, object> last) when = (long)(Json.Val(last, "updated") is double u && !double.IsNaN(u) ? u : 0);
                rows.Add((stem, name, when));
            }
            foreach (var r in rows.OrderByDescending(r => r.when).ThenBy(r => r.label)) { stems.Add(r.stem); games.Items.Add(r.label); }
            if (stems.Count == 0) { Render(); return; }
            var i = select != null ? stems.IndexOf(Games.Stem(select)) : -1;
            games.SelectedIndex = i >= 0 ? i : 0;
        }

        void Render()
        {
            right.SuspendLayout();
            right.Controls.Clear();
            if (games.SelectedIndex < 0 || games.SelectedIndex >= stems.Count)
            {
                right.Controls.Add(Ui.Line("No game has been recorded yet. Play one with the streamer running (a run of 20 seconds or more is recorded when the game ends).", Ui.Body));
                right.ResumeLayout(); return;
            }
            var stem = stems[games.SelectedIndex];
            var g = data[stem];
            var exe = Json.Text(g, "exe", stem);
            right.Controls.Add(new Label { Text = games.SelectedItem.ToString(), AutoSize = true, Font = new Font("Segoe UI", 14f, FontStyle.Bold), Margin = new Padding(3, 0, 3, 0) });
            var paths = g.TryGetValue("paths", out var po) && po is object[] pa ? pa.Select(x => x as string).Where(x => !string.IsNullOrEmpty(x)).ToArray() : new string[0];
            right.Controls.Add(new Label { Text = exe + (paths.Length > 0 ? "   " + paths[0] : ""), AutoSize = true, ForeColor = Color.DimGray, MaximumSize = new Size(Math.Max(400, Ui.Design(right, right.ClientSize.Width - 40)), 0), Margin = new Padding(3, 0, 3, 8) });

            var sessions = g.TryGetValue("sessions", out var so) && so is object[] sa ? sa.OfType<Dictionary<string, object>>().ToList() : new List<Dictionary<string, object>>();
            if (sessions.Count == 0)
                right.Controls.Add(Ui.Line("No session stored for this game yet (migrated from an older version: the next run fills this in).", Ui.Body));
            else
            {
                var last = sessions[sessions.Count - 1];
                right.Controls.Add(new Label { Text = $"Last session: {When(last)}, {N(Json.Val(last, "seconds") / 60)} min on {Json.Text(last, "headset")}, {Mode(Json.Text(last, "level"))}", AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 0, 3, 4) });
                int wrap = Math.Max(400, Ui.Design(right, right.ClientSize.Width - 40));
                var sharp = SharpnessLine(last, HmdProfiles.LoadAll());
                if (sharp != null) right.Controls.Add(new Label { Text = sharp, AutoSize = true, MaximumSize = new Size(wrap, 0), Margin = new Padding(3, 0, 3, 2) });
                var split = SplitLine(Json.Obj(Json.Obj(last, "pipeline"), "nvenc"));
                if (split.Text != null)
                    right.Controls.Add(new Label { Text = split.Text, AutoSize = true, MaximumSize = new Size(wrap, 0), Margin = new Padding(3, 0, 3, 6),
                                                   ForeColor = split.State == Split.Engaged ? Color.SeaGreen : split.State == Split.NotEngaged ? Color.Firebrick : Color.DimGray });
                right.Controls.Add(Strip(last));
                right.Controls.Add(Details(last));
                if (sessions.Count >= 2)
                {
                    right.Controls.Add(new Label { Text = $"Trends over the last {sessions.Count} sessions", AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 8, 3, 4) });
                    right.Controls.Add(Trends(sessions));
                }
                var timeline = Timeline(LogTimeline.ForRecord(Paths.Logs, Json.Text(last, "log"), exe));
                if (timeline != null)
                {
                    right.Controls.Add(new Label { Text = "The last run over time (what the run's log recorded: logs\\games\\<game>\\)", AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 8, 3, 4) });
                    right.Controls.Add(timeline);
                }
                right.Controls.Add(new Label { Text = $"Sessions (the last {sessions.Count}, newest first)", AutoSize = true, Font = Ui.Bold, Margin = new Padding(3, 8, 3, 4) });
                right.Controls.Add(SessionList(sessions));
            }
            var tools = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0, 8, 0, 0) };
            var export = new Button { Text = "Export log...", AutoSize = true };
            var exported = new Label { AutoSize = true, Visible = false, Margin = new Padding(3, 4, 3, 0), MaximumSize = new Size(Math.Max(400, Ui.Design(right, right.ClientSize.Width - 40)), 0) };
            var reveal = new LinkLabel { Text = "Open folder", AutoSize = true, Visible = false, Margin = new Padding(3, 4, 3, 0) };
            reveal.LinkClicked += (s, e) => LogExport.Reveal(reveal.Tag as string);
            export.Click += (s, e) => LogExport.Run(this, stem, exported, reveal);
            var del = new Button { Text = "Forget this game", AutoSize = true };
            del.Click += (s, e) =>
            {
                if (MessageBox.Show(this, "Delete the stored record of " + games.SelectedItem + "? (The game itself is not touched.)", "AirFrameXR", MessageBoxButtons.OKCancel, MessageBoxIcon.Question) != DialogResult.OK) return;
                try { File.Delete(Games.FileOf(exe)); } catch { }
                Fill(null);
            };
            tools.Controls.Add(export);
            tools.Controls.Add(del);
            right.Controls.Add(tools);
            var result = new FlowLayoutPanel { AutoSize = true, Margin = new Padding(0) };
            result.Controls.Add(exported); result.Controls.Add(reveal);
            right.Controls.Add(result);
            foreach (Control c in right.Controls) if (!(c.Tag is string t && t == "noscale")) Ui.LateScale(c, this);   // rebuilt after the window loaded; widths above are design units (the drawings size themselves in pixels)
            FitDrawings();
            right.ResumeLayout();
            right.AutoScrollPosition = Point.Empty;   // a rebuilt pane starts at its top, whatever the last one was scrolled to
        }

        /// Split encoding in the session (owner 2026-12-05): green when the GPU has the NVENC engines for it and the frames came in the strips it should give (the settings
        /// ask for three: two on a GPU with two engines), red when the GPU has the engines and the frames came in fewer (switched off by hand, a feature NVIDIA does not allow
        /// with it, or the driver's own refusal: the VR guard's finding 3b), grey on a GPU with one engine (nothing to split on). No line for a record without the encoder block.
        internal enum Split { None, Engaged, NotEngaged, OneEngine }
        internal static (Split State, string Text) SplitLine(Dictionary<string, object> nv)
        {
            double engines = Json.Val(nv, "engines"), want = Json.Val(nv, "expected_strips"), seen = Json.Val(nv, "slices_seen"), mode = Json.Val(nv, "split_mode"), cond = Json.Val(nv, "conditions_met");
            if (nv == null || double.IsNaN(engines) || engines < 1 || double.IsNaN(seen) || seen <= 0) return (Split.None, null);
            if (engines < 2) return (Split.OneEngine, "Split encoding: not available, this GPU has one NVENC engine (each frame is encoded whole).");
            // the strips this GPU should give: the encoder's own expectation when it is two or more; else (switched off, a condition not met, the driver's automatic mode)
            // what the default three-strip mode gives on these engines
            double target = want >= 2 ? want : want < 0 ? 2 : Math.Min(3, engines);   // -1: the driver's automatic mode, any split counts
            if (mode != 15 && seen + 0.05 >= target)
                return (Split.Engaged, $"Split encoding engaged: each frame in {N(seen, "0")} strips on the GPU's {N(engines, "0")} NVENC engines.");
            string why = mode == 15 ? " Split encoding was switched off (video.split_encode in airframexr.json)."
                       : cond == 0 ? " A feature NVIDIA's encoder does not allow with split encoding was in use."
                       : " The streamer asked for it and the driver did not split.";
            return (Split.NotEngaged, $"Split encoding did not engage: {N(seen, "0.#")} strip(s) a frame although the GPU has {N(engines, "0")} NVENC engines ({N(target, "0")} expected).{why}");
        }

        /// Sharpness in pixels per degree (PPD) across (owner 2026-12-05, asked by a Vision Pro user), per platform:
        ///  * a headset whose profile has a rasterization map (the Vision Pro: its compositor samples the stream through Apple's map) at the centre of the view:
        ///    px / (tan outer + tan inner) x pi / 180 (PipelineModel.StreamDensity.Ppd, the Settings' field of view panel's measure), against the map's full-rate
        ///    density (about 40); over its wide, canted box a figure per degree on average reads about 1.5 x the centre, and a maxer at 4096 px per eye (25.4 at the
        ///    centre of 40) would have read "set by the display";
        ///  * a headset whose profile gives its panel's sharpness (`display.ppd` with `display.panel`: a Quest) on that scale, the owner's formula: a stream of the
        ///    panel's width is the panel's sharpness, so px / panel width x the panel's PPD (a Quest 3: 2064 px = 21.5, 2683 px = 27.9); linear in the width, not
        ///    in the pixel count (1.5 x the pixels is 1.22 x the sharpness). A game told a narrower window gets its pixels over fewer degrees (x box / window);
        ///  * any other headset on average over the view: horizontal px / horizontal field of view in degrees (atan outer + atan inner), no headset figure.
        /// The box is the one the headset declared in the session (its FoV sliders included), the two eyes averaged. The game: the width it was told over the window it
        /// was told (the restriction on a Vision Pro). The stream: its eye over the box (with the warp the centre band keeps that density, the edges get less). What
        /// reaches the eye is the smallest; the line names it. null: the record lacks the box.
        internal static string SharpnessLine(Dictionary<string, object> s, List<HmdProfile> profiles)
        {
            var p = Json.Obj(s, "pipeline");
            double[] f = null;
            try { f = p != null && p.TryGetValue("declared_fov", out var fo) && fo is object[] fa && fa.Length >= 8 ? fa.Take(8).Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray() : null; } catch { }
            var eye = I2(p, "stream_eye");
            if (f == null || f.Any(x => !(x > 0) || x > 20) || eye == null || eye[0] <= 0) return null;
            var prof = HmdProfiles.MatchName(Json.Text(s, "headset"), profiles);
            bool centre = prof != null && prof.CentrePpd > 0;
            // left eye: outer (left), inner, upper, lower; right eye: inner (left), outer (right), upper, lower
            double[] box = { (f[0] + f[5]) / 2, (f[1] + f[4]) / 2, (f[2] + f[6]) / 2, (f[3] + f[7]) / 2 };
            bool panel = !centre && prof != null && prof.DisplayPpd > 0 && prof.DisplayPanelW > 0;
            double Deg(double outer, double inner) => (Math.Atan(outer) + Math.Atan(inner)) * 180 / Math.PI;
            double boxDeg = Deg(box[0], box[1]);
            double Ppd(int px, double outer, double inner) => centre ? px / (outer + inner) * Math.PI / 180
                                                             : panel ? px / (double)prof.DisplayPanelW * prof.DisplayPpd * boxDeg / Deg(outer, inner)
                                                             : px / Deg(outer, inner);
            var parts = new List<(string Name, double Ppd)> { ("the stream", Ppd(eye[0], box[0], box[1])) };
            var game = I2(p, "game_render");
            if (game != null && game[0] > 0)
            {
                double[] sc = { 1, 1, 1, 1 };
                try { if (p.TryGetValue("fov_scale", out var so) && so is object[] sa && sa.Length >= 4) sc = sa.Take(4).Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray(); } catch { }
                if (sc.All(x => x > 0 && x <= 1.5)) parts.Insert(0, ("the game", Ppd(game[0], box[0] * sc[0], box[1] * sc[1])));
            }
            var hsName = prof == null ? "" : prof.DisplayName.Split('(')[0].Replace("Apple ", "").Replace("Meta ", "").Trim();
            if (centre) parts.Add(("the " + hsName + "'s limit", prof.CentrePpd));
            else if (prof != null && prof.DisplayPpd > 0) parts.Add(("the " + hsName + "'s display", prof.DisplayPpd));
            double low = parts.Min(x => x.Ppd);
            var tied = parts.Where(x => x.Ppd - low < 0.05).Select(x => x.Name).ToList();   // a tie (the game told the stream's own size, a stream of the panel's width) names each
            var by = new List<string> { tied.Count <= 2 ? string.Join(" and ", tied) : string.Join(", ", tied.Take(tied.Count - 1)) + " and " + tied[tied.Count - 1] };
            var list = string.Join(", ", parts.Select(x => x.Name + " " + N(x.Ppd)));
            return centre ? $"Sharpness at the centre of the view: {N(low)} pixels per degree (PPD) across, set by {string.Join(" and ", by)} ({list})."
                          : $"Sharpness: {N(low)} pixels per degree (PPD) across the view, set by {string.Join(" and ", by)} ({list}).";
        }

        static string Mode(string level) => level == "off" ? "generation off" : "generation " + Ui.FgName(level);
        static string When(Dictionary<string, object> ses)
        {
            var t = Json.Val(ses, "start");
            return double.IsNaN(t) ? "?" : DateTimeOffset.FromUnixTimeSeconds((long)t).LocalDateTime.ToString("yyyy-MM-dd HH:mm");
        }

        // the drawings are as wide as the page, in pixels
        void FitDrawings()
        {
            int w = Math.Max(Ui.Px(this, 400), right.ClientSize.Width - Ui.Px(this, 40) - (right.VerticalScroll.Visible ? SystemInformation.VerticalScrollBarWidth : 0));
            foreach (Control c in right.Controls) if (c.Tag is string t && t == "noscale") { c.Width = w; if (c is PipelineStrip ps) ps.Rebuild(); }
        }

        /// the way of a frame, left to right: game, generation, encoder, network, decoder, headset; the latency split under it
        Control Strip(Dictionary<string, object> s)
        {
            var net = Json.Obj(s, "net"); var pipe = Json.Obj(s, "pipeline"); var nv = Json.Obj(pipe, "nvenc");
            var rep = HeadsetShown.Repeated(s) * 100; var hostRep = Json.Val(s, "host_repeats_typ") * 100; var resub = HeadsetShown.Resubmits(s) * 100;
            var strip = new PipelineStrip();
            var game = Json.Val(s, "rendered_fps_low");
            strip.Stages.Add(new Stage { Title = "Game", Value = N(Json.Val(s, "rendered_fps")) + " fps", Note = "slowest tenth " + N(game) + (I2(pipe, "game_render") != null ? ", " + X(I2(pipe, "game_render")) + " per eye" : "") });
            var lvl = Json.Text(s, "level");
            strip.Stages.Add(new Stage { Title = "Generation", Value = N(Json.Val(s, "streamed_fps")) + " fps", Note = (lvl == "off" || lvl.Length == 0 ? "off" : Ui.FgName(lvl)) + ", host repeats " + N(hostRep) + " %", Alarm = hostRep >= 5 ? Color.Firebrick : (Color?)null });
            double enc = Json.Val(net, "encode_ms"), tr = Json.Val(net, "network_ms"), dec = Json.Val(net, "decode_ms");
            bool foveated = pipe != null && pipe.TryGetValue("foveated", out var fv) && fv is bool fvb && fvb;
            double seen = Json.Val(nv, "slices_seen"), want = Json.Val(nv, "expected_strips"); bool split = !double.IsNaN(seen) && !double.IsNaN(want) && want > 0 && seen + 0.05 < want;
            strip.Stages.Add(new Stage { Title = "Encode", Value = N(enc, "0") + " ms", Note = split ? "split encoding did not engage: " + N(seen, "0") + " strip(s), " + N(want, "0") + " expected" : ((nv != null ? "NVENC p95 " + N(Json.Val(nv, "encode_p95_ms")) + " ms, " : "") + (pipe == null ? "" : foveated ? X(I2(pipe, "encoded")) + " foveated" : "full frame")), Alarm = split ? Color.Firebrick : (Color?)null });
            var lost = Json.Val(net, "packets_lost");
            strip.Stages.Add(new Stage { Title = "Network", Value = net != null ? N(Json.Val(net, "bitrate_mbps"), "0") + " Mbps" : "-", Note = $"{N(tr, "0")} ms, {N(lost, "0")} packets lost", Alarm = lost > 0 ? Color.Firebrick : (Color?)null });
            strip.Stages.Add(new Stage { Title = "Decode", Value = N(dec, "0") + " ms", Note = "on the headset" });
            strip.Stages.Add(new Stage { Title = "Headset", Value = net != null ? N(HeadsetShown.Fps(s)) + " fps" : "-", Note = "shown, repeated periods " + N(rep) + " %" + (resub > 0 ? " (" + N(resub) + " % resubmits)" : "") + ", " + N(Json.Val(net, "displayed_fps"), "0") + " reported by timestamp", Alarm = rep >= 5 ? Color.Firebrick : (Color?)null });
            if (net != null)
            {
                bool bad = Latency.Absurd(Json.Val(net, "latency_ms"), Json.Val(net, "latency_outliers"), Json.Val(net, "latency_samples")) || Latency.Absurd(Json.Val(net, "latency_p95_ms")) || double.IsNaN(enc) || double.IsNaN(tr) || double.IsNaN(dec);
                strip.Latency = new LatencyParts { Total = Json.Val(net, "latency_ms"), Enc = enc, Net = tr, Dec = dec, Bad = bad };
            }
            return strip;
        }

        /// what is not in the strip, one click away: the pipeline's sizes and settings, the other numbers
        Control Details(Dictionary<string, object> s)
        {
            var net = Json.Obj(s, "net");
            int maxW = Math.Max(400, Ui.Design(right, right.ClientSize.Width - 40));
            var more = new FlowLayoutPanel { AutoSize = true, WrapContents = true, MaximumSize = new Size(maxW, 0), Margin = new Padding(0) };
            var rep = HeadsetShown.Repeated(s) * 100; var hostRep = Json.Val(s, "host_repeats_typ") * 100;
            more.Controls.Add(Ui.MakeTile("Streamed", N(Json.Val(s, "streamed_fps")) + " fps", "display " + N(Json.Val(s, "display_hz"), "0") + " Hz"));
            more.Controls.Add(Ui.MakeTile("Host repeats", N(hostRep) + " %", "of its outputs"));
            if (net != null)
            {
                more.Controls.Add(Ui.MakeTile("Bitrate", N(Json.Val(net, "bitrate_mbps"), "0") + " Mbps", "sent " + N(Json.Val(net, "throughput_mbps"), "0")));
                var lost = Json.Val(net, "packets_lost");
                more.Controls.Add(Ui.MakeTile("Packets lost", N(lost, "0"), "during the session", lost > 0 ? Color.Firebrick : (Color?)null));
                var p95 = Json.Val(net, "latency_p95_ms");
                more.Controls.Add(Ui.MakeTile("Latency p95", Latency.Absurd(p95) ? "n/a" : N(p95, "0") + " ms", "slowest twentieth"));
            }
            var all = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0) };
            var pipe = Json.Obj(s, "pipeline");
            if (pipe != null) all.Controls.Add(Ui.Expander("Frame pipeline details (sizes and settings)", PipelineRow(pipe, net, maxW, rep)));
            all.Controls.Add(Ui.Expander("More numbers", more));
            return all;
        }

        /// the last run of this game as the general log saw it: a chart for each series the log has (fps, the GPU memory)
        Control Timeline(LogTimeline.Run run)
        {
            if (run == null) return null;
            string Lbl(DateTime t) => t.ToString("yyyy-MM-dd HH:mm:ss", CultureInfo.InvariantCulture);
            var blue = Ui.Accent; var orange = Color.FromArgb(0xF5, 0x8A, 0x1F); var grey = Color.FromArgb(0x7A, 0x84, 0x99);
            var charts = new List<TrendChart>();
            if (run.PerfT.Count >= 2 && run.App.Concat(run.Stream).Any(v => v > 0))
            {
                LogTimeline.Downsample(run.PerfT, run.App, 240, out var pt, out var pa); LogTimeline.Downsample(run.PerfT, run.Stream, 240, out _, out var ps);
                var fps = new TrendChart { Title = "Frames per second", Labels = pt.Select(Lbl).ToArray(), AxisLabel = l => l.Substring(11, 5) };
                fps.Series.Add(new TrendSeries { Name = "game", Color = blue, V = pa.ToArray() });
                fps.Series.Add(new TrendSeries { Name = "streamed", Color = orange, V = ps.ToArray() });
                charts.Add(fps);
            }
            if (run.GpuT.Count >= 2)
            {
                LogTimeline.Downsample(run.GpuT, run.GpuMb, 240, out var gt, out var gv);
                var gpu = new TrendChart { Title = "GPU memory in use (MB)", Unit = " MB", Labels = gt.Select(Lbl).ToArray(), AxisLabel = l => l.Substring(11, 5) };
                gpu.Series.Add(new TrendSeries { Name = "used", Color = blue, V = gv.ToArray() });
                charts.Add(gpu);
            }
            if (charts.Count == 0) return null;
            int cols = charts.Count, rows = 1;   // side by side
            var row = new TableLayoutPanel { ColumnCount = cols, RowCount = rows, Margin = new Padding(3, 0, 3, 6), Tag = "noscale", Height = rows * Ui.Px(this, 148) };
            for (int i = 0; i < cols; i++) row.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100f / cols));
            for (int i = 0; i < rows; i++) row.RowStyles.Add(new RowStyle(SizeType.Percent, 100f / rows));
            foreach (var c in charts) { c.Dock = DockStyle.Fill; c.Margin = new Padding(0, 0, 8, 8); row.Controls.Add(c); }
            return row;
        }

        /// a small chart per question, over the stored sessions, oldest on the left
        Control Trends(List<Dictionary<string, object>> sessions)
        {
            double[] V(Func<Dictionary<string, object>, double> f) => sessions.Select(f).ToArray();
            double Lat(Dictionary<string, object> x) { var n = Json.Obj(x, "net"); return n == null || Latency.Absurd(Json.Val(n, "latency_ms"), Json.Val(n, "latency_outliers"), Json.Val(n, "latency_samples")) ? double.NaN : Json.Val(n, "latency_ms"); }
            double Str(Dictionary<string, object> x) { var n = Json.Obj(x, "net"); return n == null ? double.NaN : Latency.Streamer(Json.Val(n, "encode_ms"), Json.Val(n, "network_ms"), Json.Val(n, "decode_ms"), Json.Val(n, "latency_outliers"), Json.Val(n, "latency_samples")) ?? double.NaN; }
            var labels = sessions.Select(x => When(x) + "  " + (Json.Text(x, "level") == "off" || Json.Text(x, "level").Length == 0 ? "no generation" : Ui.FgName(Json.Text(x, "level")))).ToArray();
            var blue = Ui.Accent; var orange = Color.FromArgb(0xF5, 0x8A, 0x1F); var grey = Color.FromArgb(0x7A, 0x84, 0x99);
            var fps = new TrendChart { Title = "Frames per second", Unit = "", Labels = labels };
            fps.Series.Add(new TrendSeries { Name = "game", Color = blue, V = V(x => Json.Val(x, "rendered_fps")) });
            fps.Series.Add(new TrendSeries { Name = "headset shows", Color = orange, V = V(x => Json.Obj(x, "net") == null ? double.NaN : HeadsetShown.Fps(x)) });
            var lat = new TrendChart { Title = "Latency (ms)", Unit = " ms", Labels = labels };
            lat.Series.Add(new TrendSeries { Name = "total", Color = blue, V = V(Lat) });
            lat.Series.Add(new TrendSeries { Name = "enc + net + dec", Color = grey, V = V(Str) });
            var rpt = new TrendChart { Title = "Repeated frames (%)", Unit = " %", Labels = labels };
            rpt.Series.Add(new TrendSeries { Name = "headset", Color = orange, V = V(x => HeadsetShown.Repeated(x) * 100) });
            rpt.Series.Add(new TrendSeries { Name = "host", Color = grey, V = V(x => Json.Val(x, "host_repeats_typ") * 100) });
            var row = new TableLayoutPanel { ColumnCount = 3, RowCount = 1, Margin = new Padding(3, 0, 3, 6), Tag = "noscale", Height = Ui.Px(this, 140) };
            for (int i = 0; i < 3; i++) row.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 33.33f));
            row.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
            foreach (var c in new[] { fps, lat, rpt }) { c.Dock = DockStyle.Fill; row.Controls.Add(c); }
            return row;
        }

        static int[] I2(Dictionary<string, object> d, string k)
        {
            try { return d != null && d.TryGetValue(k, out var v) && v is object[] a && a.Length >= 2 ? new[] { Convert.ToInt32(a[0], CultureInfo.InvariantCulture), Convert.ToInt32(a[1], CultureInfo.InvariantCulture) } : null; } catch { return null; }
        }
        static string X(int[] v) => v == null ? "-" : v[0] + " \u00D7 " + v[1];

        /// the record's `pipeline` block (written by the streamer at the end of a run): one tile per stage, in the order the frame goes through them
        Control PipelineRow(Dictionary<string, object> p, Dictionary<string, object> net, int maxW, double repeatedPct)
        {
            var row = new FlowLayoutPanel { AutoSize = true, WrapContents = true, MaximumSize = new Size(maxW, 0), Margin = new Padding(0) };
            var q = Json.Val(p, "render_quality");
            row.Controls.Add(Ui.MakeTile("Game", X(I2(p, "game_render")), "per eye" + (double.IsNaN(q) ? "" : ", quality " + N(q * 100, "0") + " %")));
            var eye = I2(p, "stream_eye");
            row.Controls.Add(Ui.MakeTile("Frame", eye == null ? "-" : X(new[] { 2 * eye[0], eye[1] }), "stream over the headset's box"));
            var fg = Json.Obj(p, "frame_gen");
            bool fgOn = fg != null && fg.TryGetValue("on", out var fo) && fo is bool fb && fb;
            row.Controls.Add(Ui.MakeTile("Generation", fgOn ? "on" : "off", fgOn ? "flow " + X(I2(fg, "flow_size")) + ", " + N(Json.Val(fg, "flow_ms")) + " ms" : ""));
            bool fov = p.TryGetValue("foveated", out var fv) && fv is bool fvb && fvb;
            row.Controls.Add(Ui.MakeTile("Foveation", fov ? X(I2(p, "encoded")) : "full frame", ""));
            var nv = Json.Obj(p, "nvenc");
            double seen = Json.Val(nv, "slices_seen"), want = Json.Val(nv, "expected_strips");
            bool bad = !double.IsNaN(seen) && !double.IsNaN(want) && want > 0 && seen + 0.05 < want;
            var preset = Json.Val(nv, "preset");
            row.Controls.Add(Ui.MakeTile("Encoder", N(Json.Val(nv, "encode_p50_ms")) + " ms", $"p95 {N(Json.Val(nv, "encode_p95_ms"))} ms, {N(seen)} strip(s) seen, {N(want, "0")} expected" + (double.IsNaN(preset) ? "" : ", P" + N(preset, "0")), bad ? Color.Firebrick : (Color?)null));
            row.Controls.Add(Ui.MakeTile("Network", net != null ? N(Json.Val(net, "bitrate_mbps"), "0") + " Mbps" : "-", ""));
            row.Controls.Add(Ui.MakeTile("Headset", net != null ? "decode " + N(Json.Val(net, "decode_ms"), "0") + " ms" : "-", "repeated " + N(repeatedPct) + " %"));
            return row;
        }

        Control SessionList(List<Dictionary<string, object>> sessions)
        {
            var lv = new ListView { View = View.Details, FullRowSelect = true, GridLines = false, Height = 150, Width = Math.Max(400, Ui.Design(right, right.ClientSize.Width - 40)), HeaderStyle = ColumnHeaderStyle.Nonclickable, Margin = new Padding(3) };
            string[] cols = { "Date", "Headset", "Gen.", "Min", "Game fps", "Shown fps", "Repeat %", "Lat. ms", "E+N+D ms" };   // short headers: the nine fit the page without a sideways bar (Gen. = frame generation level, Repeat = repeated periods, E+N+D = encoder + network + decoder)
            int[] w = { 125, 125, 55, 45, 55, 60, 75, 65, 90 };
            for (int i = 0; i < cols.Length; i++) Ui.Col(lv, cols[i], w[i]);
            Ui.FitWidth(lv, 1600);   // the page's width (and again when the window changes), not the width the page had when this list was built
            foreach (var s in Enumerable.Reverse(sessions))
            {
                var net = Json.Obj(s, "net");
                lv.Items.Add(new ListViewItem(new[] { When(s), Json.Text(s, "headset"), Mode(Json.Text(s, "level")).Replace("generation ", ""), N(Json.Val(s, "seconds") / 60), N(Json.Val(s, "rendered_fps")), net != null ? N(HeadsetShown.Fps(s)) : "-",
                    N(HeadsetShown.Repeated(s) * 100), net != null ? Latency.Text(Json.Val(net, "latency_ms"), Json.Val(net, "latency_outliers"), Json.Val(net, "latency_samples")) : "-",
                    net != null ? (Latency.Streamer(Json.Val(net, "encode_ms"), Json.Val(net, "network_ms"), Json.Val(net, "decode_ms"), Json.Val(net, "latency_outliers"), Json.Val(net, "latency_samples")) is double sl ? N(sl, "0") : "n/a") : "-" }));
            }
            Ui.FitColumns(lv);
            return lv;
        }
    }
}
