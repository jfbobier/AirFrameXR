// The base of every program but the stub: the version, the install layout (Paths), JSON as Dictionary / object[] trees with its accessors, the general log and the
// UI log (Log), and the process helpers (Procs, StreamerProc). .NET Framework 4.8 (part of Windows 10/11). The other shared pieces: Settings.cs (airframexr.json,
// the session), Ui.cs (the window helpers), Host.cs (alvr_host.exe as a child process), OpenXr.cs, Firewall.cs, GameRecords.cs.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;

// What Visual Studio adds to every project: WinForms' per-monitor DPI support (app.config, bin\*.config) only applies to an assembly that says it targets 4.7 or newer.
[assembly: System.Runtime.Versioning.TargetFramework(".NETFramework,Version=v4.8", FrameworkDisplayName=".NET Framework 4.8")]

namespace AirFrameXR
{
    public static class Version
    {
        public const string Number = "2.1.1";
        /// "1.1.0", plus " (debug build)" for a package built with the per-frame telemetry (bin\flavour.txt, written by the packaging step; docs/DEVELOPMENT.md)
        public static readonly string Text = Number + (IsDebugBuild() ? " (debug build)" : "");
        static bool IsDebugBuild()
        {
            try { return File.ReadAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "flavour.txt")).Trim() == "debug"; }
            catch { return false; }   // a developer run (uitest, a bare compile): no file, nothing said
        }
    }

    /// The portable folder: everything next to the exe, config/ and logs/ inside it.
    public static class Paths
    {
        /// The package root: AirFrameXR.exe (the one window, 2.0) and its .config are the root's only files, everything else lives in bin\ (the folder's parent is the root).
        public static readonly string Dir = RootOf(AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\'));
        static string RootOf(string d) => string.Equals(Path.GetFileName(d), "bin", StringComparison.OrdinalIgnoreCase) ? (Path.GetDirectoryName(d) ?? d) : d;
        public static string Bin => Path.Combine(Dir, "bin");
        public static string Config => Path.Combine(Dir, "config");
        public static string Logs => Path.Combine(Dir, "logs");
        public static string Docs => Path.Combine(Dir, "docs");
        /// The transient session ALVR reads at the streamer start: compiled from SessionBase and the settings by SessionCompiler at every start, never edited by a window.
        public static string Session => Path.Combine(Config, "session.json");
        /// The golden master of the ALVR settings: the only session file the windows (wizard, Settings, profiles, pairing) read and write.
        public static string SessionBase => Path.Combine(Config, "session.base.json");
        public static string SessionDefault => Path.Combine(Config, "session.default.json");
        public static string Settings => Path.Combine(Config, "airframexr.json");
        /// The files of config\ a person may edit by hand and the windows write back whole: when one cannot be read, the user is told (Json.TakeUnreadable, Ui.TellUnreadable).
        public static readonly string[] HandEdited = { "airframexr.json", "session.base.json", "user_fov_profiles.json" };
        // before 1.0 the project was called VisionALVR (config\visionalvr.json): a folder carried over keeps its settings, the old file stays as a backup
        static Paths() { try { var old = Path.Combine(Config, "visionalvr.json"); if (!File.Exists(Settings) && File.Exists(old)) File.Copy(old, Settings); } catch { } }
        public static string Host => Path.Combine(Bin, "alvr_host.exe");
        public static string MirrorDesktop => Path.Combine(Bin, "mirrordesktop.exe");
        public static string Manifest => Path.Combine(Bin, "virtualdesktop-openxr.json");
        public static string RegisterScript => Path.Combine(Bin, "register_openxr_runtime.ps1");
        /// the one window (2.0: streamer, statistics, settings and advanced settings in AirFrameXR.exe; the launcher, the tray and the separate exes are gone)
        public static string Runtime => Path.Combine(Dir, "AirFrameXR.exe");
    }

    /// Which programs run, by process name (no ".exe"): one walk of the process list for any number of names, every Process object released.
    public static class Procs
    {
        public static int Count(params string[] names)
        {
            int n = 0;
            foreach (var p in Process.GetProcesses())
                using (p)
                {
                    try { if (names.Any(x => string.Equals(p.ProcessName, x, StringComparison.OrdinalIgnoreCase))) n++; } catch { }   // a process that ended meanwhile
                }
            return n;
        }
        public static bool AnyRunning(params string[] names) => Count(names) > 0;
    }

    /// The streamer process: whether it runs, and the graceful close the launcher and the settings windows use (a setting that needs a streamer restart closes it and never starts it again).
    /// What a page or a dialog needs from the streamer (2.0: the streamer is a page of AirFrameXR.exe, StreamerPage, not a process of its own).
    public interface IStreamerControl
    {
        /// alvr_host.exe is running (streaming or waiting for the headset)
        bool HostRunning { get; }
        /// a game has the headset now: a restart would take it away for a few seconds
        bool GameRunning { get; }
        /// the host reported the headset connected (client_connected, until client_disconnected or the host's stop): the calibration waits for it
        bool HeadsetConnected { get; }
        /// when the headset last declared its views to the host (views_config); DateTime.MinValue = not since this window opened
        DateTime ViewsDeclaredAt { get; }
        /// stops the host (seconds: it waits for the host to exit) and restores what it changed (audio route, power plan)
        void StopHost();
        /// starts the host again (the session is compiled from the settings first), when it is not running
        void StartHost();
        /// a saved change takes effect at the next streamer start: the window says so and offers the restart; `whatEn` = `what` in English for the log
        /// (2.0.2: `what` is shown in the window's language), null = `what`
        void NeedsRestart(string what, string whatEn = null);
    }

    /// The streamer, for the pages and the dialogs. Inside AirFrameXR.exe (InProcess set by the main window) it is that window's host; in another process (uitest.exe, a
    /// harness copy) it is the AirFrameXR.exe process, as streamer.exe was until 2.0.
    public static class StreamerProc
    {
        public static IStreamerControl InProcess;
        public static bool Running => InProcess != null ? InProcess.HostRunning : Procs.AnyRunning("AirFrameXR");
        /// Stops the streamer and waits, up to 10 s: it blocks, so a window calls CloseThen instead.
        public static void Close()
        {
            if (InProcess != null) { InProcess.StopHost(); return; }
            foreach (var p in Process.GetProcessesByName("AirFrameXR"))
                using (p) { try { p.CloseMainWindow(); p.WaitForExit(10000); } catch { } }
        }
        /// The same stop without blocking the window: `then` runs on `ui`'s thread with whether the streamer still runs, unless the window is gone by then.
        public static void CloseThen(Control ui, Action<bool> then)
        {
            if (InProcess != null)
            {
                // the host is this process's child: stopping it on the window's thread keeps the page and the host in step; BeginInvoke lets the caller's click return first
                try { ui.BeginInvoke((Action)(() => { InProcess.StopHost(); if (!ui.IsDisposed) then(InProcess.HostRunning); })); } catch { }
                return;
            }
            System.Threading.Tasks.Task.Run(() =>
            {
                Close();
                bool still = Running;
                try { ui.BeginInvoke((Action)(() => { if (!ui.IsDisposed) then(still); })); } catch { }
            });
        }
        /// Starts the streamer: the host again inside AirFrameXR.exe, else the AirFrameXR.exe of this folder (minimized). False when it could not.
        public static bool Start()
        {
            if (InProcess != null) { InProcess.StartHost(); return true; }
            try { Process.Start(new ProcessStartInfo(Paths.Runtime) { WorkingDirectory = Paths.Dir, WindowStyle = ProcessWindowStyle.Minimized }); return true; }
            catch (Exception e) { Log.Write("ERROR", "cannot start AirFrameXR.exe: " + e.Message); return false; }
        }
        /// A change that takes effect at the next streamer start was saved: the main window offers the restart (nothing to do outside it: the next start reads it).
        public static void NeedsRestart(string what, string whatEn = null) { InProcess?.NeedsRestart(what, whatEn); }
    }

    /// JSON as Dictionary / object[] trees (JavaScriptSerializer), written back indented so session.json stays hand-editable.
    public static class Json
    {
        static readonly JavaScriptSerializer Ser = new JavaScriptSerializer { MaxJsonLength = int.MaxValue, RecursionLimit = 1000 };

        public static Dictionary<string, object> Parse(string text) => Ser.DeserializeObject(text) as Dictionary<string, object> ?? new Dictionary<string, object>();

        /// The file as a tree; an empty one when there is no file (not an error) and when the file cannot be read. The second case is remembered (LoadFailed): the
        /// caller continues from its defaults, and the first Save over that file keeps it aside first (KeepUnreadable), so a typing mistake in a hand-edited file
        /// costs nothing. Until 1.5.4 the two cases were the same, and the next save wrote the defaults over the settings, the pairing or the calibrations.
        public static Dictionary<string, object> Load(string path)
        {
            string why = null;
            for (int attempt = 0; attempt < 2; attempt++)   // a file caught while an editor was writing it is read once more
            {
                string text = null;
                try
                {
                    if (!File.Exists(path)) { Forget(path); return new Dictionary<string, object>(); }
                    text = File.ReadAllText(path);
                    if (text.Trim().Length == 0) { Forget(path); return new Dictionary<string, object>(); }   // an empty file holds nothing to lose
                    if (Ser.DeserializeObject(text) is Dictionary<string, object> d) { Forget(path); return d; }
                    why = "it is not a JSON object ({ ... })";
                }
                catch (Exception e) { why = Why(e.Message, text); }
                if (attempt == 0) Thread.Sleep(60);
            }
            Log.Write("WARN", $"cannot read {path}: {why}");
            lock (failed) failed[Key(path)] = why;
            return new Dictionary<string, object>();
        }

        /// The parser's message as one short line: it ends with the place as a character count and the whole rest of the file ("... expected. (81): { ..."), which
        /// becomes the line number; the file's content stays out of the log and the message box.
        static string Why(string message, string text)
        {
            var m = System.Text.RegularExpressions.Regex.Match(message ?? "", @"^(.*?) \((\d+)\): ", System.Text.RegularExpressions.RegexOptions.Singleline);
            if (m.Success && text != null && int.TryParse(m.Groups[2].Value, out int at))
                return m.Groups[1].Value.Trim() + " (line " + (text.Substring(0, Math.Min(at, text.Length)).Count(c => c == '\n') + 1) + ")";
            var one = (message ?? "").Split('\r', '\n')[0].Trim();
            return one.Length > 200 ? one.Substring(0, 200) + "..." : one;
        }

        // ---- files a load could not read: full path -> why. A load that reads the file again (repaired, or gone) forgets it.
        static readonly Dictionary<string, string> failed = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        static readonly HashSet<string> told = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        static string Key(string path) { try { return Path.GetFullPath(path); } catch { return path; } }
        static void Forget(string path) { lock (failed) { if (failed.Count > 0) failed.Remove(Key(path)); } }
        /// the last load of this file could not read it (the file is there): what the caller holds is its defaults, not the file
        public static bool LoadFailed(string path) { lock (failed) return failed.ContainsKey(Key(path)); }

        /// The hand-edited settings files (Paths.HandEdited) that could not be read and were not handed out yet, as (path, why): each once per process, for the
        /// window that tells the user (Ui.TellUnreadable).
        public static List<KeyValuePair<string, string>> TakeUnreadable()
        {
            var r = new List<KeyValuePair<string, string>>();
            string config; try { config = Path.GetFullPath(Paths.Config); } catch { return r; }
            lock (failed)
                foreach (var kv in failed)
                {
                    if (!string.Equals(Path.GetDirectoryName(kv.Key), config, StringComparison.OrdinalIgnoreCase)) continue;
                    if (!Paths.HandEdited.Contains(Path.GetFileName(kv.Key), StringComparer.OrdinalIgnoreCase)) continue;
                    if (told.Add(kv.Key)) r.Add(kv);
                }
            return r;
        }

        public const int BadCopiesKept = 5;
        /// Before a save over a file the last load could not read: the file is copied next to itself as <name>.bad-<yyyyMMdd-HHmmss> (every byte; the newest
        /// BadCopiesKept per file stay) and one warning names the copy. Returns the copy's path; null when the file was read, or is gone.
        static string KeepUnreadable(string path)
        {
            string why;
            lock (failed) { if (!failed.TryGetValue(Key(path), out why)) return null; failed.Remove(Key(path)); }
            try
            {
                if (!File.Exists(path)) return null;
                var copy = path + ".bad-" + DateTime.Now.ToString("yyyyMMdd-HHmmss", CultureInfo.InvariantCulture);
                File.Copy(path, copy, true);
                var all = Directory.GetFiles(Path.GetDirectoryName(Key(path)), Path.GetFileName(path) + ".bad-*").OrderBy(f => f, StringComparer.OrdinalIgnoreCase).ToList();
                for (int i = 0; i + BadCopiesKept < all.Count; i++) { try { File.Delete(all[i]); } catch { } }
                Log.Write("WARN", $"{path} could not be read ({why}): kept as {copy} before it is written again from the defaults");
                return copy;
            }
            catch (Exception e) { Log.Write("ERROR", $"{path} could not be read ({why}) and could not be copied aside before it is written again: {e.Message}"); return null; }
        }

        public static void Save(string path, Dictionary<string, object> root)
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path));
            KeepUnreadable(path);
            var sb = new StringBuilder();
            Write(sb, root, 0);
            var tmp = path + ".tmp";
            File.WriteAllText(tmp, sb.ToString(), new UTF8Encoding(false)); // no BOM: ALVR's serde_json rejects it
            if (SaveStrategy == 0) { if (File.Exists(path)) File.Replace(tmp, path, null); else File.Move(tmp, path); return; }   // the pre-1.3.5 way (kept for the race test)
            // An atomic rename over the target (MoveFileEx, MOVEFILE_REPLACE_EXISTING): a reader (the host reads session.json at every connection) sees the old file or the new one, never none.
            // File.Replace (ReplaceFile) moves the old file aside first, so the name can be missing for a moment.
            for (int i = 0; i < 100; i++)
            {
                if (MoveFileEx(tmp, path, 1 | 8)) return;
                System.Threading.Thread.Sleep(10);   // a reader has the target open for a moment (a read takes a millisecond): wait for it, up to a second
            }
            if (File.Exists(path)) File.Replace(tmp, path, null); else File.Move(tmp, path);   // last resort, as before
        }

        /// 1 = atomic rename (default), 0 = File.Replace (harness/json_atomic_check.py compares both)
        public static int SaveStrategy = 1;
        [System.Runtime.InteropServices.DllImport("kernel32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode, SetLastError = true)]
        static extern bool MoveFileEx(string existing, string replacement, int flags);

        static void Write(StringBuilder sb, object v, int ind)
        {
            string pad(int n) => new string(' ', n * 2);
            switch (v)
            {
                case null: sb.Append("null"); break;
                case string s: sb.Append(Ser.Serialize(s)); break;
                case bool b: sb.Append(b ? "true" : "false"); break;
                case Dictionary<string, object> d:
                    if (d.Count == 0) { sb.Append("{}"); break; }
                    sb.Append("{\n");
                    int i = 0;
                    foreach (var kv in d)
                    {
                        sb.Append(pad(ind + 1)).Append(Ser.Serialize(kv.Key)).Append(": ");
                        Write(sb, kv.Value, ind + 1);
                        sb.Append(++i < d.Count ? ",\n" : "\n");
                    }
                    sb.Append(pad(ind)).Append('}');
                    break;
                case System.Collections.IEnumerable list:
                    var items = list.Cast<object>().ToList();
                    if (items.Count == 0) { sb.Append("[]"); break; }
                    sb.Append("[\n");
                    for (int k = 0; k < items.Count; k++)
                    {
                        sb.Append(pad(ind + 1));
                        Write(sb, items[k], ind + 1);
                        sb.Append(k + 1 < items.Count ? ",\n" : "\n");
                    }
                    sb.Append(pad(ind)).Append(']');
                    break;
                case double dd: sb.Append(Num(dd)); break;
                case float ff: sb.Append(Num(ff)); break;
                case decimal m: sb.Append(m.ToString(CultureInfo.InvariantCulture)); break;
                default: sb.Append(Convert.ToString(v, CultureInfo.InvariantCulture)); break;
            }
        }

        // JSON has no NaN or Infinity, and one of them in a settings file stops the host from starting: write 0 instead
        static string Num(double d) => double.IsNaN(d) || double.IsInfinity(d) ? "0.0" : (d == Math.Floor(d) && Math.Abs(d) < 1e15) ? d.ToString("0.0", CultureInfo.InvariantCulture) : d.ToString("R", CultureInfo.InvariantCulture);

        public static object Get(Dictionary<string, object> root, string path)
        {
            object cur = root;
            foreach (var k in path.Split('.'))
            {
                if (!(cur is Dictionary<string, object> d) || !d.TryGetValue(k, out cur)) return null;
            }
            return cur;
        }

        public static void Set(Dictionary<string, object> root, string path, object value)
        {
            var keys = path.Split('.');
            var cur = root;
            for (int i = 0; i < keys.Length - 1; i++)
            {
                if (!(cur.TryGetValue(keys[i], out var next) && next is Dictionary<string, object> nd))
                {
                    nd = new Dictionary<string, object>();
                    cur[keys[i]] = nd;
                }
                cur = nd;
            }
            cur[keys[keys.Length - 1]] = value;
        }

        /// Removes the key (a setting back at its default stays out of the file); true when there was one.
        public static bool Remove(Dictionary<string, object> root, string path)
        {
            var keys = path.Split('.');
            object cur = root;
            for (int i = 0; i < keys.Length - 1; i++) if (!(cur is Dictionary<string, object> d && d.TryGetValue(keys[i], out cur))) return false;
            return cur is Dictionary<string, object> last && last.Remove(keys[keys.Length - 1]);
        }

        public static double Num(Dictionary<string, object> root, string path, double def)
        {
            var v = Get(root, path);
            try { return v == null || v is string || v is bool ? def : Convert.ToDouble(v, CultureInfo.InvariantCulture); } catch { return def; }
        }

        public static string Str(Dictionary<string, object> root, string path, string def) => Get(root, path) as string ?? def;
        public static bool Bool(Dictionary<string, object> root, string path, bool def) => Get(root, path) is bool b ? b : def;

        // ---- one key of a parsed object (a host event's data, a game or run record): no dotted path, `d` may be null, and whatever the value is gets converted
        /// the nested object, or null
        public static Dictionary<string, object> Obj(Dictionary<string, object> d, string k) => d != null && d.TryGetValue(k, out var v) ? v as Dictionary<string, object> : null;
        /// the value as a number (Convert.ToDouble: a number, a numeric text, a boolean); `def` when absent, null or not convertible
        public static double Val(Dictionary<string, object> d, string k, double def = double.NaN)
        {
            try { return d != null && d.TryGetValue(k, out var v) && v != null ? Convert.ToDouble(v, CultureInfo.InvariantCulture) : def; } catch { return def; }
        }
        /// the value as text (Convert.ToString); `def` when absent or null
        public static string Text(Dictionary<string, object> d, string k, string def = "") => d != null && d.TryGetValue(k, out var v) && v != null ? Convert.ToString(v, CultureInfo.InvariantCulture) : def;
        /// the value as a number in the format `f`; "-" when absent, null or not a number
        public static string Fmt(Dictionary<string, object> d, string k, string f)
        {
            var v = Val(d, k);
            return double.IsNaN(v) ? "-" : v.ToString(f, CultureInfo.InvariantCulture);
        }
        /// any value as a number, 0 when it is none (null included)
        public static double Number(object o) { try { return Convert.ToDouble(o, CultureInfo.InvariantCulture); } catch { return 0; } }
        /// the first `n` entries of the list at `path` as numbers; null when the list is absent, shorter or holds something else
        public static double[] Doubles(Dictionary<string, object> root, string path, int n)
        {
            var a = Get(root, path) as System.Collections.IList;
            if (a == null || a.Count < n) return null;
            try { var v = new double[n]; for (int i = 0; i < n; i++) v[i] = Convert.ToDouble(a[i], CultureInfo.InvariantCulture); return v; } catch { return null; }
        }
        /// the same as whole numbers (Convert.ToInt32)
        public static int[] Ints(Dictionary<string, object> root, string path, int n)
        {
            var a = Get(root, path) as System.Collections.IList;
            if (a == null || a.Count < n) return null;
            try { var v = new int[n]; for (int i = 0; i < n; i++) v[i] = Convert.ToInt32(a[i], CultureInfo.InvariantCulture); return v; } catch { return null; }
        }
        public static string Serialize(object o) => Ser.Serialize(o);
    }

    /// For a timer that polls a file: `read` runs again only when the file's write time or size changed since the last call (and on the first one, and every
    /// time while there is no file: the reader may be what creates it); otherwise the last result comes back. The result is shared between calls: a caller
    /// reads it, never changes it.
    public sealed class FileWatchCache<T>
    {
        readonly string path; readonly Func<T> read;
        DateTime stamp; long size = -2; T value;
        public FileWatchCache(string path, Func<T> read) { this.path = path; this.read = read; }
        public T Get()
        {
            DateTime s = DateTime.MinValue; long n = -1;
            try { var fi = new FileInfo(path); if (fi.Exists) { s = fi.LastWriteTimeUtc; n = fi.Length; } } catch { }
            if (n < 0 || n != size || s != stamp) { value = read(); stamp = s; size = n; }   // the state seen before the read: a write during it is read again at the next call
            return value;
        }
    }

    /// One writer thread behind a bounded queue (the same rules as the host's logsink.rs, docs/ARCHITECTURE.md "Logging"): `Add` never waits for the disk and never throws;
    /// a full queue drops the line and counts it; the thread appends what is queued in one write every 200 ms (at once for a warning or an error).
    /// `reopen`: the file is opened for each batch, so a roll-over by the host (a rename at midnight) is followed; otherwise it stays open.
    public sealed class LogWriter
    {
        readonly string path; readonly bool reopen;
        readonly System.Collections.Concurrent.BlockingCollection<string> q = new System.Collections.Concurrent.BlockingCollection<string>(4096);
        readonly Thread th; FileStream keep; long dropped, reported; volatile bool stop; readonly ManualResetEvent idle = new ManualResetEvent(true);
        public LogWriter(string path, bool reopen)
        {
            this.path = path; this.reopen = reopen;
            th = new Thread(Run) { IsBackground = true, Name = "log-writer" }; th.Start();
        }
        public void Add(string line)
        {
            idle.Reset();
            if (!q.TryAdd(line)) Interlocked.Increment(ref dropped);
        }
        /// Waits (2 s at most) until what is queued is on disk: at exit.
        public void Flush() { try { idle.WaitOne(2000); } catch { } }
        /// An append-only handle (FILE_APPEND_DATA, no write access): every write lands at the end of the file as it is then. The host and the shim
        /// append to the same AirFrameXR.log; with FileMode.Append and write access (until 2.0.1) a write went where the end was when the file was
        /// opened and overwrote what another process had appended since (logging review, 2026-12-10; the shim's fallback opens it the same way).
        static FileStream AppendOnly(string path) => new FileStream(path, FileMode.Append, System.Security.AccessControl.FileSystemRights.AppendData,
            FileShare.ReadWrite | FileShare.Delete, 4096, FileOptions.None);
        void Run()
        {
            var sb = new StringBuilder();
            while (!stop)
            {
                string s;
                if (!q.TryTake(out s, 200)) { idle.Set(); continue; }
                sb.Clear(); sb.Append(s);
                while (q.TryTake(out s)) sb.Append(s);
                long d = Interlocked.Read(ref dropped);
                if (d > reported) { sb.Append($"{DateTime.Now:yyyy-MM-dd HH:mm:ss.fff} [log] WARN  {d - reported} log lines dropped (queue full)\r\n"); reported = d; }
                try
                {
                    var b = Encoding.UTF8.GetBytes(sb.ToString());
                    if (reopen) { using (var fs = AppendOnly(path)) fs.Write(b, 0, b.Length); }
                    else { if (keep == null) keep = AppendOnly(path); keep.Write(b, 0, b.Length); keep.Flush(); }
                }
                catch { }
                if (q.Count == 0) idle.Set();
            }
        }
    }

    /// The general log logs\AirFrameXR.log, shared with the host (its own writer thread) and the shim: this process queues its lines and a thread appends them in batches,
    /// and, since 1.3.10, the UI's own log for what is only about the windows: logs\ui\<yyyymmdd-hhmmss>-<component>.log, one file per process and run (no appends from several
    /// processes), the last 20 per component kept. `Ui` lines follow the level of `log_level` in airframexr.json (error, warn, info; verbose; debug).
    public static class Log
    {
        static string component = "gui";
        public static string Component { get => component; set { component = value; UiStart(); } }
        static readonly object Lock = new object();
        static LogWriter general, ui;
        public static int UiLevel = 2;   // 0 error, 1 warn, 2 info, 3 verbose, 4 debug
        static readonly string[] Names = { "ERROR", "WARN", "INFO", "VERB", "DEBUG" };

        /// A line of the general log. `as`: the component the line is written for when it is not this program's own (the host's error output, read by the window that started it: "host").
        public static void Write(string level, string msg, string @as = null)
        {
            try
            {
                lock (Lock)
                {
                    if (general == null) { Directory.CreateDirectory(Paths.Logs); general = new LogWriter(Path.Combine(Paths.Logs, "AirFrameXR.log"), true); }
                    general.Add($"{DateTime.Now:yyyy-MM-dd HH:mm:ss.fff} [{@as ?? Component}] {level,-5} {msg}\r\n");
                }
                if (level == "WARN" || level == "ERROR") Ui(level, @as == null ? msg : "[" + @as + "] " + msg);   // the trail of the UI log has the warnings and errors of the general one
            }
            catch { }
        }

        /// A line of the UI log: `level` is "ERROR", "WARN", "INFO", "VERB" or "DEBUG".
        public static void Ui(string level, string msg)
        {
            try
            {
                int lv = Array.IndexOf(Names, level == "VERBOSE" ? "VERB" : level); if (lv < 0) lv = 2;
                if (ui == null || lv > UiLevel) return;
                ui.Add($"{DateTime.Now:yyyy-MM-dd HH:mm:ss.fff} [{Component}] {Names[lv],-5} {msg}\r\n");
            }
            catch { }
        }

        public static void Flush() { try { general?.Flush(); ui?.Flush(); } catch { } }

        static bool started;
        static void UiStart()
        {
            lock (Lock) { if (started) return; started = true; }
            try
            {
                var root = Json.Load(Paths.Settings);
                var lvl = Json.Str(root, "log_level", Json.Bool(root, "debug", false) ? "debug" : "info");
                var li = Array.IndexOf(new[] { "error", "warn", "info", "verbose", "debug" }, lvl.ToLowerInvariant());
                UiLevel = li < 0 ? 2 : li;
                var dir = Path.Combine(Paths.Logs, "ui");
                Directory.CreateDirectory(dir);
                var mine = Path.GetFileNameWithoutExtension(component);
                var old = new DirectoryInfo(dir).GetFiles("*-" + component + ".log").OrderBy(f => f.Name).ToList();
                for (int i = 0; i + 19 < old.Count; i++) { try { old[i].Delete(); } catch { } }   // 20 per component, this run's included
                ui = new LogWriter(Path.Combine(dir, DateTime.Now.ToString("yyyyMMdd-HHmmss") + "-" + component + ".log"), false);
                AppDomain.CurrentDomain.ProcessExit += (s, e) => Flush();
                Ui("INFO", $"{component} {Version.Text} started: {Environment.OSVersion}, CLR {Environment.Version}, {(Environment.Is64BitProcess ? "64" : "32")}-bit, args: {string.Join(" ", Environment.GetCommandLineArgs().Skip(1))}");
                AppDomain.CurrentDomain.UnhandledException += (s, e) => { Ui("ERROR", "unhandled exception" + (e.IsTerminating ? " (the process ends)" : "") + ": " + e.ExceptionObject); Write("ERROR", "unhandled exception: " + (e.ExceptionObject as Exception)?.Message); Flush(); };
                Application.ThreadException += (s, e) =>
                {
                    Ui("ERROR", "unhandled exception on the UI thread: " + e.Exception); Write("ERROR", "unhandled exception on the UI thread: " + e.Exception.Message);
                    using (var d = new ThreadExceptionDialog(e.Exception)) d.ShowDialog();   // what WinForms shows without a handler (Continue / Quit)
                };
                if (UiLevel >= 4)
                {
                    int first = 0;
                    AppDomain.CurrentDomain.FirstChanceException += (s, e) => { if (Interlocked.Increment(ref first) <= 100) Ui("DEBUG", "first-chance exception: " + e.Exception.GetType().Name + ": " + e.Exception.Message); };
                }
                Application.Idle += WatchForms;
            }
            catch { }
        }

        // the windows: each one that opens (found on the message loop's idle) gets its geometry, DPI and monitor logged, and its closing
        static readonly HashSet<Form> Seen = new HashSet<Form>();
        static bool envLogged;
        static void WatchForms(object s, EventArgs e)
        {
            try
            {
                if (Application.OpenForms.Count == Seen.Count && envLogged) return;
                if (!envLogged)
                {
                    envLogged = true;
                    var sc = Screen.AllScreens;
                    Ui("INFO", $"{sc.Length} monitor(s): " + string.Join("; ", sc.Select(m => $"{m.DeviceName} {m.Bounds.Width}x{m.Bounds.Height}{(m.Primary ? " primary" : "")}, work area {m.WorkingArea.Width}x{m.WorkingArea.Height}")));
                    using (var g = Graphics.FromHwnd(IntPtr.Zero)) Ui("INFO", $"system DPI {g.DpiX:0}x{g.DpiY:0} ({g.DpiX / 96 * 100:0} %), font {SystemFonts.MessageBoxFont.Name} {SystemFonts.MessageBoxFont.SizeInPoints} pt");
                    if (UiLevel >= 4) StartStallWatch();
                }
                foreach (Form f in Application.OpenForms)
                {
                    if (!Seen.Add(f)) continue;
                    var t0 = DateTime.Now; var kind = f.GetType().Name;
                    Ui("INFO", $"window opened: {kind} '{f.Text}' {f.Width}x{f.Height} at {f.Left},{f.Top} on {Screen.FromControl(f).DeviceName}, DPI {f.DeviceDpi}");
                    f.ResizeEnd += (a, b) => Ui("VERB", $"window {kind} now {f.Width}x{f.Height} at {f.Left},{f.Top} on {Screen.FromControl(f).DeviceName}");
                    f.DpiChanged += (a, b) => Ui("VERB", $"window {kind}: DPI changed to {b.DeviceDpiNew}");
                    f.FormClosed += (a, b) =>
                    {
                        Ui("INFO", $"window closed: {kind} after {(DateTime.Now - t0).TotalSeconds:0} s ({b.CloseReason})");
                        if (UiLevel >= 4) Ui("DEBUG", $"GDI objects {NativeCounts(0)}, USER objects {NativeCounts(1)}");
                        Seen.Remove(f);
                    };
                }
            }
            catch { }
        }

        [System.Runtime.InteropServices.DllImport("user32.dll")] static extern uint GetGuiResources(IntPtr hProcess, uint flags);
        static uint NativeCounts(uint kind) { try { return GetGuiResources(Process.GetCurrentProcess().Handle, kind); } catch { return 0; } }

        // debug: the UI thread's message loop must turn every 100 ms; a gap over 300 ms is a freeze the user saw as a window not drawing
        static long beat;
        static void StartStallWatch()
        {
            var timer = new System.Windows.Forms.Timer { Interval = 100 };
            timer.Tick += (a, b) => Interlocked.Exchange(ref beat, Stopwatch.GetTimestamp());
            Interlocked.Exchange(ref beat, Stopwatch.GetTimestamp()); timer.Start();
            new Thread(() =>
            {
                bool stalled = false; long since = 0;
                while (true)
                {
                    Thread.Sleep(100);
                    double ms = (Stopwatch.GetTimestamp() - Interlocked.Read(ref beat)) * 1000.0 / Stopwatch.Frequency;
                    if (ms > 300 && !stalled) { stalled = true; since = Stopwatch.GetTimestamp(); }
                    else if (ms <= 300 && stalled) { stalled = false; Ui("DEBUG", $"UI thread did not run for {(Stopwatch.GetTimestamp() - since) * 1000.0 / Stopwatch.Frequency + 300:0} ms"); }
                }
            }) { IsBackground = true, Name = "ui-stall-watch" }.Start();
        }
    }

    /// A child program's standard output within a time limit that holds (2.0.4, audit R12). The windows read a child's output to its end and
    /// only then waited "at most N seconds" for it: a child that never ended (a WMI query that hangs, a driver call in the system check) was
    /// read for ever, and the limit never started. Here the output is read on the side, the wait is the limit, and a child still running at
    /// the limit is stopped (only the child started here).
    public static class ChildOutput
    {
        /// What `psi` wrote to its standard output (psi redirects it), or null when it did not end within `ms` or could not be read.
        /// `started` runs once the child exists (to read its error output on the side); `exitCode` is -1 when there is none.
        public static string Run(ProcessStartInfo psi, int ms, out int exitCode, Action<Process> started = null)
        {
            exitCode = -1;
            using (var p = Process.Start(psi))
            {
                started?.Invoke(p);
                var read = p.StandardOutput.ReadToEndAsync();
                if (!p.WaitForExit(ms))
                {
                    try { p.Kill(); } catch { }
                    Log.Write("WARN", Path.GetFileName(psi.FileName) + " did not end within " + (ms / 1000) + " s: stopped, its answer is not used");
                    return null;
                }
                exitCode = p.ExitCode;
                // the child has ended: its output ends with it, unless a program it started still holds the pipe (2 s, then no answer)
                try { return read.Wait(2000) ? read.Result : null; } catch { return null; }
            }
        }
        public static string Run(ProcessStartInfo psi, int ms) => Run(psi, ms, out _);
    }
}
