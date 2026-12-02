// What the streamer stored about the games: the records (config\games\<exe>.json, Games), the zip for a bug report (LogExport), and how two of their numbers are
// read everywhere they are shown (HeadsetShown, Latency).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    /// config\games\<exe name without .exe>.json, one file per game, written by the streamer (tools/host/src/games.rs documents the layout).
    public static class Games
    {
        public static string Dir => Path.Combine(Paths.Config, "games");
        public static string Stem(string exe)
        {
            var n = Path.GetFileName(exe ?? "");
            if (n.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) n = n.Substring(0, n.Length - 4);
            foreach (var c in "<>:\"/\\|?*") n = n.Replace(c, '_');
            return n.Length == 0 ? "unknown" : n;
        }
        public static string FileOf(string exe) => Path.Combine(Dir, Stem(exe) + ".json");
        public static Dictionary<string, object> Load(string exe) => Json.Load(FileOf(exe));
        public static IEnumerable<string> Files() => Directory.Exists(Dir) ? Directory.GetFiles(Dir, "*.json") : new string[0];
        /// The desktop mirror is a game to the engine (it keeps its record and log) but not to the person: no list, label, advice or clean-up shows it.
        public static bool IsHidden(string exe) => string.Equals(Path.GetFileName(exe ?? ""), "mirrordesktop.exe", StringComparison.OrdinalIgnoreCase);
        /// The same for a record file name (config\games\mirrordesktop.json).
        public static bool IsHiddenFile(string file) => IsHidden(Path.GetFileNameWithoutExtension(file) + ".exe");
    }

    /// One zip for a bug report: a game's record (when given), the general log, the game's and the mirror's newest run logs, the newest debug run, info.txt. No dialog of its own and
    /// nothing is started: the caller shows where the file went.
    public static class LogExport
    {
        public static string DefaultName(string stem) => $"AirFrameXR-{(string.IsNullOrEmpty(stem) ? "logs" : stem)}-{DateTime.Now:yyyyMMdd-HHmm}.zip";

        /// Writes the zip to `path` (replacing a file there) and returns the entry names.
        public static List<string> Write(string path, string stem)
        {
            var names = new List<string>();
            if (File.Exists(path)) File.Delete(path);
            using (var z = System.IO.Compression.ZipFile.Open(path, System.IO.Compression.ZipArchiveMode.Create))
            {
                void add(string file, string name)
                {
                    if (!File.Exists(file)) return;
                    // the logs are being written by the streamer: read with sharing
                    using (var src = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                    using (var dst = z.CreateEntry(name).Open()) src.CopyTo(dst);
                    names.Add(name);
                }
                if (!string.IsNullOrEmpty(stem)) add(Games.FileOf(stem), "game/" + stem + ".json");
                add(Path.Combine(Paths.Logs, "AirFrameXR.log"), "AirFrameXR.log");
                // the game's newest run logs (logs\\games\\<exe>\\<time>.log, 1.3.10) and the newest rolled-over main log (the day before)
                var games = Path.Combine(Paths.Logs, "games");
                if (!string.IsNullOrEmpty(stem) && Directory.Exists(games))
                    foreach (var gd in new DirectoryInfo(games).GetDirectories().Where(d => d.Name.StartsWith(stem, StringComparison.OrdinalIgnoreCase)))
                        foreach (var f in gd.GetFiles("*.log").OrderByDescending(x => x.Name).Take(3)) add(f.FullName, "games/" + gd.Name + "/" + f.Name);
                var rolled = new DirectoryInfo(Paths.Logs).GetFiles("AirFrameXR.*.log").OrderByDescending(x => x.Name).FirstOrDefault();
                if (rolled != null) add(rolled.FullName, rolled.Name);
                add(Path.Combine(Paths.Logs, "mirrordesktop.log"), "mirrordesktop.log");   // before 1.3.10: the desktop mirror's own log
                var md = Path.Combine(Paths.Logs, "mirrordesktop");   // 1.3.10: one file per run (what the mirror saw of the controllers and of a game starting)
                if (Directory.Exists(md)) foreach (var f in new DirectoryInfo(md).GetFiles("*.log").OrderByDescending(x => x.Name).Take(3)) add(f.FullName, "mirrordesktop/" + f.Name);
                var dbg = Path.Combine(Paths.Logs, "debug");
                if (Directory.Exists(dbg))
                {
                    var newest = new DirectoryInfo(dbg).GetDirectories().OrderByDescending(d => d.LastWriteTime).FirstOrDefault();
                    if (newest != null) foreach (var f in newest.GetFiles()) add(f.FullName, "debug/" + newest.Name + "/" + f.Name);
                }
                using (var w = new StreamWriter(z.CreateEntry("info.txt").Open())) w.WriteLine($"AirFrameXR {Version.Text}\n{DateTime.Now:s}\n{Environment.OSVersion}");
                names.Add("info.txt");
            }
            Log.Write("INFO", "logs exported to " + path);
            return names;
        }

        /// Save dialog (disposed before the work starts), the export, and the inline result in `status`: "Saved to <file>" with an Open folder link. Never starts Explorer itself.
        public static void Run(IWin32Window owner, string stem, Label status, LinkLabel open)
        {
            string path;
            using (var dlg = new SaveFileDialog { Filter = "Zip|*.zip", FileName = DefaultName(stem) })
            {
                if (dlg.ShowDialog(owner) != DialogResult.OK) return;
                path = dlg.FileName;
            }
            try
            {
                Write(path, stem);
                status.ForeColor = Color.SeaGreen; status.Text = "Saved to " + path;
                open.Tag = path; open.Visible = true;
            }
            catch (Exception ex) { status.ForeColor = Color.Firebrick; status.Text = "Export failed: " + ex.Message; open.Visible = false; Log.Write("ERROR", "log export failed: " + ex.Message); }
            status.Visible = true;
        }

        public static void Reveal(string path)
        {
            try { Process.Start("explorer.exe", "/select,\"" + path + "\""); } catch { }
        }
    }

    /// "Headset shows" (1.3.10): frames the headset really displayed per second = its display rate x the share of its display ticks that showed a new frame
    /// (`headset_repeated_typ` is made of the headset's own tick counts). The host's `displayed_fps` counts unique timestamps, which under-counts when
    /// two frames carry one timestamp (Dead Space: 86 reported, 97 shown), so it stays as the "reported" figure only.
    public static class HeadsetShown
    {
        /// run record `s` (display_hz, headset_repeated_typ, net.displayed_fps); falls back to the reported figure when the rate or the share is missing
        public static double Fps(double displayHz, double repeatedShare, double reportedFps)
        {
            if (!double.IsNaN(displayHz) && displayHz > 0 && !double.IsNaN(repeatedShare) && repeatedShare >= 0 && repeatedShare <= 1) return displayHz * (1 - repeatedShare);
            return reportedFps;
        }
    }

    /// A latency the engine could not measure is shown as n/a, not as a number: above one second, or when over 10 % of the run's client samples were dropped
    /// by the engine's aggregator as garbage (`latency_outliers` of `samples`; docs/permanent_record/PLAN_0.5.md U7).
    public static class Latency
    {
        public const string Why = "n/a: the headset's latency samples were not usable (a duration that wrapped, or too many dropped). The other numbers are fine.";
        public static bool Absurd(double ms, double outliers = 0, double samples = 0) =>
            ms < 0 || ms > 1000 || (samples > 0 && !double.IsNaN(outliers) && outliers / samples > 0.10);
        /// ALVR's own breakdown of the streamer's share of the latency: encoder + transport (network) + decoder, in ms; null when any part is missing or not believable.
        public static double? Streamer(double enc, double net, double dec, double outliers = 0, double samples = 0) =>
            double.IsNaN(enc) || double.IsNaN(net) || double.IsNaN(dec) || Absurd(enc, outliers, samples) || Absurd(net, outliers, samples) || Absurd(dec, outliers, samples) ? (double?)null : enc + net + dec;
        public const string Meaning = "ALVR's total: from the head pose the headset sent to the picture shown on it. The streamer's own share (encode + network + decode) is small; the rest is the game's time from that pose to its frame (its render queue, the frame-generation hold) and the headset's queues. A low streamer share next to a high total means the time is spent before the encoder, not in the stream.";
        /// "enc 6 + net 7 + dec 6 + game and queues 78": the total split so it adds up (what the streamer does, then the remainder).
        public static string Split(double total, double enc, double net, double dec, string fmt = "0")
        {
            if (double.IsNaN(total) || double.IsNaN(enc) || double.IsNaN(net) || double.IsNaN(dec)) return "";
            var rest = Math.Max(0, total - enc - net - dec);
            return $"enc {enc.ToString(fmt, CultureInfo.InvariantCulture)} + net {net.ToString(fmt, CultureInfo.InvariantCulture)} + dec {dec.ToString(fmt, CultureInfo.InvariantCulture)} + game and queues {rest.ToString(fmt, CultureInfo.InvariantCulture)}";
        }
        /// "-" when nothing was measured, "n/a" when it was and is not believable, else the number.
        public static string Text(double ms, double outliers = 0, double samples = 0, string fmt = "0") =>
            double.IsNaN(ms) ? "-" : Absurd(ms, outliers, samples) ? "n/a" : ms.ToString(fmt, CultureInfo.InvariantCulture);
    }
}
