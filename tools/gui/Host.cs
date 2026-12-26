// alvr_host.exe as a child process of a window: its events (HostProcess) and its error output (HostErrors), the headset discovery (Discovery), the system check
// (SystemCheck), and the Quest over USB hint.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Text;
using System.Threading;
using System.Windows.Forms;

namespace AirFrameXR
{
    /// What alvr_host.exe writes to its error output: a refused argument, a setup problem, an encoder that failed, a panic. Several of its fatal exits say why only
    /// there, and until 1.5.4 no window read it. Every line goes to the general log as "[host] ERROR"; the last few are kept for the window's own message.
    public sealed class HostErrors
    {
        const int Kept = 5, MaxLogged = 200;
        readonly Queue<string> last = new Queue<string>();
        readonly ManualResetEvent ended = new ManualResetEvent(false);
        int count;

        /// a line of the error output; null = its end
        public void Line(string line)
        {
            if (line == null) { ended.Set(); return; }
            line = line.Trim();
            if (line.Length == 0) return;
            int n;
            lock (last) { last.Enqueue(line); while (last.Count > Kept) last.Dequeue(); n = ++count; }
            if (n <= MaxLogged) Log.Write("ERROR", line, "host");
            else if (n == MaxLogged + 1) Log.Write("ERROR", $"more error output follows (not logged after {MaxLogged} lines)", "host");
        }

        /// Waits, half a second at most, until the error output was read to its end: the process's exit is raised before its last lines are, and the window
        /// that says why it stopped wants them.
        public void WaitEnd(int ms = 500) { try { ended.WaitOne(ms); } catch { } }

        /// the last lines, oldest first
        public string[] Last { get { lock (last) return last.ToArray(); } }

        /// The last line that says something (a panic ends with a "note:" about backtraces), 200 characters at most; null when there was none.
        public string LastLine
        {
            get
            {
                var l = Last;
                for (int i = l.Length - 1; i >= 0; i--)
                    if (!l[i].StartsWith("note:", StringComparison.OrdinalIgnoreCase)) return l[i].Length > 200 ? l[i].Substring(0, 200) + "..." : l[i];
                return null;
            }
        }
    }

    /// alvr_host.exe as a child process: JSON events from its stdout, commands to its stdin (end of stdin = it quits).
    public class HostProcess
    {
        public event Action<string, Dictionary<string, object>> OnEvent;
        public event Action<int> OnExit;
        public event Action<string> OnStderr;
        Process p;
        HostErrors errors;
        volatile bool stopping;   // Stop() asked it to quit: nobody waits for its last words
        public bool Running => p != null && !p.HasExited;
        /// the last line the host wrote to its error output since its last start (HostErrors.LastLine); null = none
        public string LastError => errors?.LastLine;

        /// the last Start's refusal in English (2.0.2: Start returns it in the window's language; a log takes this one)
        public string StartErrorEn { get; private set; }

        internal const string HeadsetTelemetryVariable = "AIRFRAMEXR_HEADSET_TELEMETRY";

        public string Start(string args, bool? hmdDebug = null)
        {
            StartErrorEn = null;
            if (!File.Exists(Paths.Host)) { StartErrorEn = LE.Host_MissingFrom + Paths.Dir; return L.Host_MissingFrom + Paths.Dir; }
            var psi = new ProcessStartInfo(Paths.Host, args)
            {
                UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true,
                RedirectStandardInput = true, WorkingDirectory = Paths.Dir, StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8,
            };
            // Set only this child’s initial value, before it can accept the first headset.
            if (hmdDebug.HasValue) psi.EnvironmentVariables[HeadsetTelemetryVariable] = hmdDebug.Value ? "1" : "0";
            p = new Process { StartInfo = psi, EnableRaisingEvents = true };
            p.OutputDataReceived += (s, e) =>
            {
                if (e.Data == null || !e.Data.StartsWith("{")) return;
                try
                {
                    var d = Json.Parse(e.Data);
                    OnEvent?.Invoke(d.TryGetValue("event", out var n) ? n as string : "", d.TryGetValue("data", out var x) ? x as Dictionary<string, object> : null);
                }
                catch { }
            };
            var err = errors = new HostErrors();   // this start's: the general log gets every line, whoever started the host (the streamer window, a test, the discovery)
            p.ErrorDataReceived += (s, e) => { err.Line(e.Data); if (e.Data != null) OnStderr?.Invoke(e.Data); };
            stopping = false;
            p.Exited += (s, e) =>
            {
                if (!stopping) err.WaitEnd();   // an exit nobody asked for: its last lines first, the window shows them
                try { OnExit?.Invoke(SafeExitCode()); }
                catch (InvalidOperationException) { }   // the window that listened closed during the wait above (its BeginInvoke has no handle any more)
            };
            try { p.Start(); } catch (Exception e) { StartErrorEn = LE.Host_CannotStart + e.Message; return L.Host_CannotStart + e.Message; }
            p.BeginOutputReadLine();
            p.BeginErrorReadLine();
            return null;
        }

        int SafeExitCode() { try { return p.ExitCode; } catch { return -1; } }

        public event Action<string> OnSend;   // every command, running or not (harness/streamer_events.py)
        public void Send(string line) { Log.Ui("INFO", "host command: " + line); OnSend?.Invoke(line); try { if (Running) { p.StandardInput.WriteLine(line); p.StandardInput.Flush(); } } catch { } }

        /// Asks the host to quit (it un-mutes the PC speakers on the way out); kills it after the timeout.
        public void Stop(int timeoutMs = 6000)
        {
            if (!Running) return;
            stopping = true;
            Send("quit");
            try { p.StandardInput.Close(); } catch { }
            if (!p.WaitForExit(timeoutMs)) { try { p.Kill(); } catch { } }
        }
    }

    /// Headset discovery, done by alvr_host.exe (`--discover`, ALVR's own code: mDNS/Bonjour for the Vision Pro, which never
    /// broadcasts on UDP 9943, and the UDP 9943 broadcast of Quest-style clients). The GUI only shows the `headset_seen` events.
    public class Discovery : IDisposable
    {
        public class Found { public string Hostname, Ip, Protocol, ServerProtocol, Via; public bool Compatible; public DateTime Seen; }
        public event Action<Found> OnFound;
        public event Action<string> OnError;
        public event Action OnExit;   // the discovery process ended (its time ran out or it failed)
        HostProcess host;

        public string Start(double seconds = 3600)
        {
            host = new HostProcess();
            host.OnEvent += (name, d) =>
            {
                if (name == "headset_seen" && d != null)
                    OnFound?.Invoke(new Found
                    {
                        Hostname = Json.Text(d, "hostname"), Ip = Json.Text(d, "ip"), Protocol = Json.Text(d, "protocol"), ServerProtocol = Json.Text(d, "server_protocol"),
                        Via = Json.Text(d, "via"), Compatible = d.TryGetValue("compatible", out var c) && c is bool b && b, Seen = DateTime.Now,
                    });
                else if (name == "discovery_error" && d != null) OnError?.Invoke(Json.Text(d, "message"));
            };
            host.OnExit += code => OnExit?.Invoke();
            return host.Start($"--install-dir \"{Paths.Dir}\" --discover {seconds.ToString(CultureInfo.InvariantCulture)}");
        }

        public void Dispose() { try { host?.Stop(1000); } catch { } }
    }

    /// `alvr_host --system-check`: the GPU (NVML architecture: Ada = 8, Blackwell = 10) and ALVR's protocol id.
    public static class SystemCheck
    {
        /// the last answer that came back (the window and the setup wizard run the check at their start): what the windows ask about this PC's GPU afterwards
        public static Dictionary<string, object> Last { get; private set; }

        /// Neural frame generation needs an RTX 40 series (Ada, NVML architecture 8) or newer: 2.0.7's FP8 network has native kernels for sm_89 and sm_120 only
        /// (docs/RIFE_FP8.md). false on an older GPU, where the streamer draws with edge anyway: the windows then show, test and write edge. null when no check
        /// answered with an architecture (the window's tests, a failed check): the windows keep neural as the default and the streamer decides.
        public static bool? NeuralSupported
        {
            get { var a = Json.Val(Json.Obj(Last, "gpu"), "arch", -1); return a < 0 ? (bool?)null : a >= 8; }
        }

        /// uitest: a stand-in answer (null: none), for the pages that read NeuralSupported when they are built
        public static void ForTest(Dictionary<string, object> answer) => Last = answer;

        public static Dictionary<string, object> Run()
        {
            try
            {
                var psi = new ProcessStartInfo(Paths.Host, "--system-check") { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, RedirectStandardError = true, StandardErrorEncoding = Encoding.UTF8 };
                var err = new HostErrors();   // its error output into the general log (read on the side: the answer is on the standard output)
                // 15 s that hold (ChildOutput, 2.0.4): the output was read to its end before the wait began, so a host that hung kept this thread
                var outp = ChildOutput.Run(psi, 15000, out _, p => { p.ErrorDataReceived += (s, e) => err.Line(e.Data); p.BeginErrorReadLine(); });
                if (outp != null) err.WaitEnd();
                foreach (var line in (outp ?? "").Split('\n'))
                {
                    if (!line.TrimStart().StartsWith("{")) continue;
                    var d = Json.Parse(line);
                    if (d.TryGetValue("data", out var x) && x is Dictionary<string, object> data) { Last = data; return data; }
                }
            }
            catch (Exception e) { Log.Write("ERROR", "system check failed: " + e.Message); }
            return null;
        }
    }

    /// "Meta Quest over USB": pure UI. A Quest on a USB cable is not on the network; ADBForwarder (ALVR's console app) forwards the ALVR ports to it
    /// through adb, and the Quest then reaches the PC as 127.0.0.1 (nothing is broadcast, so it has to be entered by address). Nothing here touches adb.
    public static class QuestUsb
    {
        public const string Address = "127.0.0.1";
        public const string DownloadUrl = "https://github.com/alvr-org/ADBForwarder";

        /// A small dialog with the steps and the download link; true when the user chose to use 127.0.0.1 as the headset address.
        /// The "Meta Quest on a USB cable?" link for the bottom of a headset page: hidden, shown by `Arm` when nothing was found after a few seconds.
        public static LinkLabel Hint(Action onClick)
        {
            var l = new LinkLabel { Text = L.Host_QuestOnUsbCable, AutoSize = true, Font = Ui.Body, Margin = new Padding(3, 8, 3, 3), Visible = false };
            l.LinkClicked += (s, e) => onClick();
            return l;
        }

        /// Shows `hint` after `seconds` unless `seen()` says a headset was found by then.
        public static void Arm(LinkLabel hint, Func<bool> seen, int seconds = 8)
        {
            hint.Visible = false;
            var t = new System.Windows.Forms.Timer { Interval = seconds * 1000 };
            t.Tick += (s, e) => { t.Stop(); t.Dispose(); if (!hint.IsDisposed) hint.Visible = !seen(); };
            t.Start();
        }

        public static bool Ask(IWin32Window owner)
        {
            using (var f = new DpiForm())
            {
                f.Text = L.Host_QuestOverUsbTitle;
                f.Icon = Ui.AppIcon();
                f.AutoScaleDimensions = new SizeF(96F, 96F);
                f.AutoScaleMode = AutoScaleMode.Dpi;
                f.Font = Ui.Body;
                f.BackColor = Color.White;
                f.FormBorderStyle = FormBorderStyle.FixedDialog;
                f.MaximizeBox = f.MinimizeBox = false;
                f.ShowInTaskbar = false;
                f.StartPosition = FormStartPosition.CenterParent;
                f.AutoSize = true;
                f.AutoSizeMode = AutoSizeMode.GrowAndShrink;
                var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Padding = new Padding(12) };
                var title = Ui.Line(L.Host_QuestOverUsbCable, Ui.Big);
                title.ForeColor = Ui.Accent;
                p.Controls.Add(title);
                p.Controls.Add(Ui.Line(L.Host_QuestNotOnNetwork));
                p.Controls.Add(Ui.Line(L.Host_UsbTethering));
                p.Controls.Add(Ui.Line(string.Format(L.Host_AdbForwarder, Address)));
                var link = new LinkLabel { Text = DownloadUrl, AutoSize = true, Font = Ui.Body, Margin = new Padding(3) };
                link.LinkClicked += (s, e) => { try { System.Diagnostics.Process.Start(DownloadUrl); } catch { } };
                p.Controls.Add(link);
                var buttons = new FlowLayoutPanel { AutoSize = true, FlowDirection = FlowDirection.RightToLeft, Dock = DockStyle.Fill, Margin = new Padding(0, 8, 0, 0) };
                var cancel = new Button { Text = L.Host_Close, AutoSize = true, DialogResult = DialogResult.Cancel };
                var use = new Button { Text = string.Format(L.Host_UseAddress, Address), AutoSize = true, Font = Ui.Bold, DialogResult = DialogResult.OK };
                buttons.Controls.Add(cancel);
                buttons.Controls.Add(use);
                p.Controls.Add(buttons);
                f.Controls.Add(p);
                f.CancelButton = cancel;
                return f.ShowDialog(owner) == DialogResult.OK;
            }
        }
    }
}
