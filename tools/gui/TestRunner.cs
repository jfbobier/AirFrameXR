// The wizard's tests: each one is a TestStep with a state the checklist shows; they run in sequence, a failure does not stop the others.
// The measurements are made by alvr_host.exe modes that already exist (--bench, --benchmark-quality, --benchmark-network, --live) and
// collected into Results.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;

namespace AirFrameXR
{
    public enum TestState { Pending, Running, Passed, Warning, Failed, Skipped }

    public class TestFailed : Exception { public TestFailed(string m) : base(m) { } }
    public class TestSkipped : Exception { public TestSkipped(string m) : base(m) { } }

    public class TestStep
    {
        public string Name;
        public TestState State = TestState.Pending;
        public string Note = "";
        public Func<TestContext, TestStep, Task<string>> Run;   // returns the note; may call Warn(); throws TestFailed / TestSkipped
        public bool Warned;
        public void Warn() { Warned = true; }
    }

    public class TestContext
    {
        public Handshake HS = new Handshake();
        public Dictionary<string, object> Check;
        public Results R = new Results();
        public double Fps = 90;
        /// shows the blocking "no virtual audio cable" dialog (set by the wizard; null in the lab)
        public Action AskCable;
        /// asks the person whether they heard the scene's music in the headset (set by the wizard; null in the lab, then the answer stays unknown)
        public Func<bool?> AskHeard;
        public bool HeadsetAvailable;
        /// the most bitrate the proposal can ask for, known once the encoder test has run (Proposal.BitrateCeiling; set by the wizard): the generic path's network
        /// ramp goes no higher (HostTests.RampSteps). Null (no wizard): the fixed steps below
        public Func<double> BitrateCeiling;
        public string NetSteps = "100,150,200,250,300,350,400";
        /// the community profile in use (null: the generic path with its searches) and the bitrate it asks for; the tests then verify that configuration
        public HmdProfile Profile;
        public double ConfigMbps;
        /// the user's own ALVR / AirFrameXR settings are used as they are (third option of the wizard): the tests verify them like a profile, nothing is searched or changed
        public bool Existing;
        public string ExistingEncodeProfile = "foveated";
        /// the generic path's Encoding choice (the setup page's Foveated box): the encoder test measures that encoding, the bitrate ceiling is sized for it
        public bool Foveated = true;
        /// a fixed configuration to verify (a profile or the existing settings), as opposed to the generic path with its searches
        public bool Fixed => Profile != null || Existing;
        public string EncodeProfileArg => Profile != null ? (Profile.Foveated ? "foveated" : "qp-map") : Existing ? ExistingEncodeProfile : Foveated ? "foveated" : "qp-map";
        public int StepSecs = 6;
        public Action<string> Status = s => { };
        /// called when the encoder test is done: the wizard applies the interim proposal (so the later tests run at a configuration the encoder can sustain)
        public Action OnEncoderDone = () => { };
        public CancellationToken Ct;
    }

    /// alvr_host.exe's test modes as the wizard's tests (Tests, below) and the Settings window's single tests (Configure.cs) both start and read them: the
    /// command lines and the pieces of the events they share. What each window makes of an event (a checklist note here, a list row there) stays its own.
    public static class HostTests
    {
        static string Base => $"--install-dir \"{Paths.Dir}\" ";
        /// The generic path's network ramp (2.0, owner 2026-12-05: the wizard was too long, the network test most of all): three steps up to the most the proposal
        /// can use. The proposal never takes more than that ceiling (twice the stream's comfortable bitrate, Proposal.Build), so the ramp of 1.5 (100 to 400 Mbps in
        /// steps of 50, then on to 800 on a cable: 7 to 12 steps of 8 s) measured mostly bitrates nothing used. The top step carries the host's 10 % headroom, so a
        /// clean top step recommends the ceiling itself; the first is at most 100 Mbps, the old ramp's first, because a link that passes no step gets the ceiling
        /// (Build's rule without a clean result); the host still stops at the first step that fails. 250 Mbps: 90, 190, 280; 60: 30, 50, 70; 330: 100, 250, 370.
        public static string RampSteps(double ceilingMbps)
        {
            var top = Math.Max(70, Math.Ceiling(ceilingMbps / 0.9 / 10) * 10);
            var steps = new[] { Math.Min(100, top / 3), top * 2 / 3, top }.Select(x => Math.Max(30, Math.Round(x / 10) * 10)).Distinct();
            return string.Join(",", steps.Select(x => x.ToString("0", CultureInfo.InvariantCulture)));
        }

        /// the encoder alone on generated frames: one `bench` event (p50_ms, p95_ms, fits, width, height, fps, nvenc_engines, ...)
        public static string EncoderArgs(string encodeProfile) => Base + $"--live --bench 300 --noise-temporal --encode-profile {encodeProfile}";
        /// the benchmark scene through foveation and NVENC at about 30 settings: `bq_result` per configuration, `bq_summary` with the three proposals at the end
        public static string QualityArgs => Base + "--benchmark-quality";
        /// random frames to the headset at each bitrate of `mbps` ("100,150,200" or one value): `bench_step` per step, `bench_result` (recommended_mbps, steps) at the end
        public static string NetworkArgs(string mbps, int stepSeconds, string encodeProfile) => Base + $"--benchmark-network {mbps} --bench-step-s {stepSeconds} --connect-timeout 120 --seconds 900 --encode-profile {encodeProfile}";

        /// a true flag of an event ("fits", "realtime", "ok")
        public static bool Flag(Dictionary<string, object> d, string k) => d != null && d.TryGetValue(k, out var v) && v is bool b && b;
        /// the text of a `setup_error` / `bq_error` event; `def` when it carries none
        public static string Message(Dictionary<string, object> d, string def) => d != null && d.TryGetValue("message", out var m) ? m as string : def;
        /// one of the quality benchmark's proposals ("lowest_latency", "recommended", "best_quality") in its `bq_summary`: label, psnr.weighted, encode_ms.p95, eye; null when there is none
        public static Dictionary<string, object> Proposal(Dictionary<string, object> summary, string which) => Json.Obj(Json.Obj(summary, "proposals"), which);
        /// the GPU clock changed during the quality benchmark (its `bq_summary`): the numbers are not comparable (a laptop on battery, another GPU app)
        public static bool GpuClockChanged(Dictionary<string, object> summary) => Json.Obj(summary, "gpu_clocks") is Dictionary<string, object> clk && clk.TryGetValue("stable", out var s) && s is bool sb && !sb;
        /// the per-step verdicts of a `bench_result`, in the order of the steps
        public static Dictionary<string, object>[] Steps(Dictionary<string, object> result) => result != null && result.TryGetValue("steps", out var s) && s is object[] a ? a.Select(x => x as Dictionary<string, object>).ToArray() : new Dictionary<string, object>[0];
        /// why a step failed (its `why` list), as texts
        public static List<string> Why(Dictionary<string, object> step) => step != null && step.TryGetValue("why", out var w) && w is object[] a ? a.Select(x => x?.ToString() ?? "").ToList() : new List<string>();
    }

    public static class Tests
    {
        /// Runs alvr_host.exe with `args`, handing its events to `on`; completes with the exit code (-1 on timeout / cancel).
        public static Task<int> Host(TestContext c, string args, Action<string, Dictionary<string, object>> on, int timeoutMs)
        {
            var tcs = new TaskCompletionSource<int>();
            var h = new HostProcess();
            h.OnEvent += (n, d) => { try { on(n, d); } catch (Exception e) { Log.Write("ERROR", "test event handler: " + e.Message); } };
            h.OnExit += code => tcs.TrySetResult(code);
            var err = h.Start(args);
            if (err != null) { tcs.TrySetException(new TestFailed(err)); return tcs.Task; }
            var reg = c.Ct.Register(() => { h.Stop(2000); tcs.TrySetCanceled(); });
            Task.Delay(timeoutMs).ContinueWith(_ => { if (!tcs.Task.IsCompleted) { h.Stop(2000); tcs.TrySetResult(-1); } });
            return tcs.Task.ContinueWith(t => { reg.Dispose(); return t.Result; });
        }

        public static List<TestStep> Build(TestContext c)
        {
            var steps = new List<TestStep>();

            steps.Add(new TestStep
            {
                Name = "System check (GPU, driver, hardware encoder)",
                Run = async (ctx, st) =>
                {
                    await Task.Yield();
                    var chk = ctx.Check;
                    var gpu = Json.Obj(chk, "gpu");
                    ctx.R.GpuName = gpu != null && gpu.TryGetValue("name", out var n) ? n as string ?? "" : "";
                    ctx.R.GpuArch = gpu != null && gpu.TryGetValue("arch_name", out var a) ? a as string ?? "" : "";
                    ctx.R.Driver = gpu != null && gpu.TryGetValue("driver", out var d) ? d as string ?? "" : "";
                    ctx.R.VramMb = (int)Json.Val(gpu, "vram_mb", 0);
                    var ok = chk != null && chk.TryGetValue("ok", out var o) && o is bool ob && ob;
                    if (!ok) throw new TestFailed(chk != null && chk.TryGetValue("reason", out var r) ? r as string : "the system check did not run");
                    var nvenc = chk.TryGetValue("nvenc_api", out var nv) ? nv as string ?? "" : "";
                    return $"{ctx.R.GpuName} ({ctx.R.GpuArch}), driver {ctx.R.Driver}, {ctx.R.VramMb / 1024.0:0} GB, NVENC API {nvenc}";
                },
            });

            steps.Add(new TestStep
            {
                Name = "Encoder speed at the chosen resolution and refresh rate",
                Run = async (ctx, st) =>
                {
                    string result = null; string error = null;
                    ctx.Status("Encoding test frames with the hardware encoder...");
                    await Host(ctx, HostTests.EncoderArgs(ctx.EncodeProfileArg), (n, d) =>
                    {
                        if (n == "setup_error") error = HostTests.Message(d, "setup error");
                        if (n != "bench" || d == null) return;
                        var r = ctx.R;
                        r.EncodeP50 = Json.Val(d, "p50_ms", 0); r.EncodeP95 = Json.Val(d, "p95_ms", 0); r.BudgetMs = Json.Val(d, "budget_ms", 0);
                        r.EncodeFits = HostTests.Flag(d, "fits");
                        r.EncW = (int)Json.Val(d, "width", 0); r.EncH = (int)Json.Val(d, "height", 0); r.Engines = (int)Json.Val(d, "nvenc_engines", 0);
                        r.SplitMode = (int)Json.Val(d, "split_encode_mode", 0); r.Slices = Json.Val(d, "slices_per_frame", 0);
                        result = $"{r.EncW}x{r.EncH} encoded: p50 {r.EncodeP50:0.0} ms, p95 {r.EncodeP95:0.0} ms of {r.BudgetMs:0.0} ms per frame; {r.Engines} NVENC engine(s)";
                    }, 120000);
                    if (error != null) throw new TestFailed(error);
                    if (result == null) throw new TestFailed("the encoder test produced no result (see logs\\AirFrameXR.log)");
                    if (!ctx.R.EncodeFits)
                    {
                        st.Warn();
                        var tight = ctx.R.EncodeP95 < ctx.R.BudgetMs;   // under the frame time, but over the 90 % the host asks for
                        var why = tight ? $"tight: p95 is {ctx.R.EncodeP95 / ctx.R.BudgetMs * 100:0}% of the frame time (under 90% leaves room for a slow frame)" : "too slow";
                        result += ctx.Fixed ? $" - {why}: lower the resolution or the refresh rate in the setup if the stream stutters"
                                            : $" - {why} for this rate: the later tests and the proposal use a lower resolution or rate";
                    }
                    ctx.OnEncoderDone();
                    return result;
                },
            });

            steps.Add(new TestStep
            {
                Name = "Picture quality benchmark (about 1.5 minutes)",
                Run = async (ctx, st) =>
                {
                    if (ctx.Fixed) throw new TestSkipped(ctx.Existing ? "not needed: your configuration is used as it is" : "not needed: the profile gives the stream settings");
                    string error = null; int n = 0; string line = null;
                    ctx.Status("Quality benchmark: starting...");
                    await Host(ctx, HostTests.QualityArgs, (ev, d) =>
                    {
                        switch (ev)
                        {
                            case "bq_result": n++; ctx.Status($"Quality benchmark: {n} configurations measured..."); break;
                            case "bq_error":
                            case "setup_error": error = HostTests.Message(d, ev); break;
                            case "bq_summary":
                                var rec = HostTests.Proposal(d, "recommended");
                                if (rec != null)
                                {
                                    ctx.R.QualityLabel = rec.TryGetValue("label", out var l) ? l as string ?? "" : "";
                                    ctx.R.QualityPsnr = Json.Val(Json.Obj(rec, "psnr"), "weighted", 0);
                                    if (rec.TryGetValue("eye", out var eye) && eye is object[] ea && ea.Length == 2) { ctx.R.QualityEyeW = (int)Convert.ToDouble(ea[0], CultureInfo.InvariantCulture); ctx.R.QualityEyeH = (int)Convert.ToDouble(ea[1], CultureInfo.InvariantCulture); }
                                    ctx.R.QualityEncodeP95 = Json.Val(Json.Obj(rec, "encode_ms"), "p95", 0);
                                    line = $"recommended: {ctx.R.QualityLabel} ({ctx.R.QualityPsnr:0.0} dB, encode p95 {ctx.R.QualityEncodeP95:0.0} ms)";
                                }
                                if (HostTests.GpuClockChanged(d)) { st.Warn(); line += " - the GPU clock changed during the test (laptop on battery?)"; }
                                break;
                        }
                    }, 360000);
                    if (error != null) throw new TestFailed(error);
                    return line ?? throw new TestFailed("the quality benchmark produced no summary");
                },
            });

            steps.Add(new TestStep
            {
                Name = "Network test with the headset",
                Run = async (ctx, st) =>
                {
                    if (!ctx.HeadsetAvailable) throw new TestSkipped("needs the headset connected");
                    if (ctx.Fixed)
                    {
                        // one step at the configured bitrate: pass or fail with the reasons, no search for another bitrate
                        string perr = null, verdict = null; bool ok = false; var why = new List<string>(); var plost = new List<double>();
                        var mbps = Math.Max(30, (int)Math.Round(ctx.ConfigMbps));
                        ctx.Status($"Network check at {mbps} Mbps: waiting for the headset (open the headset app)...");
                        await Host(ctx, HostTests.NetworkArgs(mbps.ToString(CultureInfo.InvariantCulture), Math.Max(ctx.StepSecs, 10), ctx.EncodeProfileArg), (n, d) =>
                        {
                            switch (n)
                            {
                                case "client_connected": ctx.Status($"Network check: headset connected, streaming {mbps} Mbps..."); break;
                                case "setup_error": perr = HostTests.Message(d, "setup error"); break;
                                case "bench_step": plost.Add(Json.Val(d, "packets_lost_per_s", 0)); break;
                                case "bench_result":
                                    var s0 = HostTests.Steps(d).FirstOrDefault();
                                    ok = HostTests.Flag(s0, "ok");
                                    why.AddRange(HostTests.Why(s0));
                                    verdict = "done";
                                    break;
                            }
                        }, 600000);
                        if (perr != null) throw new TestFailed(perr);
                        if (verdict == null) throw new TestFailed("the headset did not connect or the test did not finish");
                        ctx.R.CleanMbps = ok ? mbps : 0;
                        ctx.R.LossPerS = plost.Count > 0 ? plost.Average() : -1;
                        if (!ok) { st.Warn(); return $"{mbps} Mbps did NOT run clean on your link: {string.Join(", ", why)}. Pick a lower network variant or bitrate in the setup (nothing was searched)."; }
                        return $"{mbps} Mbps ran clean (no packet loss, the headset kept its frame rate, the network latency did not rise)";
                    }
                    string error = null; int rec = 0; var lost = new List<double>(); string note = null;
                    double lastTarget = 0; bool lastOk = false;
                    var list = ctx.BitrateCeiling != null ? HostTests.RampSteps(ctx.BitrateCeiling()) : ctx.NetSteps;
                    var top = list.Split(',').Select(x => double.TryParse(x.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var v) ? v : 0).Max();
                    Log.Write("INFO", $"network test: steps {list} Mbps" + (ctx.BitrateCeiling != null ? " (up to what the proposal can use)" : ""));
                    ctx.Status("Network test: waiting for the headset (open the headset app)...");
                    // one ramp: the streamer stops it at the first step that fails (1.5.2) and judges each step as it ends
                    await Host(ctx, HostTests.NetworkArgs(list, ctx.StepSecs, "foveated"), (n, d) =>
                    {
                        switch (n)
                        {
                            case "client_connected": ctx.Status("Network test: headset connected, testing..."); break;
                            case "setup_error": error = HostTests.Message(d, "setup error"); break;
                            case "bench_step_start": ctx.Status($"Network test: {d?["target_mbps"]} Mbps..."); break;
                            case "bench_step":
                                lost.Add(Json.Val(d, "packets_lost_per_s", 0)); lastTarget = Json.Val(d, "target_mbps", 0);
                                lastOk = HostTests.Flag(d, "ok");
                                break;
                            case "bench_result":
                                rec = Math.Max(rec, (int)Json.Val(d, "recommended_mbps", 0));
                                note = "done";
                                break;
                        }
                    }, 600000);
                    if (error != null) throw new TestFailed(error);
                    if (note == null) throw new TestFailed("the headset did not connect or the test did not finish");
                    var allClean = lastOk && lastTarget >= top;
                    note = rec <= 0 ? "no step passed: check the Wi-Fi link (5/6 GHz, close to the router) and try lower bitrates"
                         : allClean ? $"clean at every step up to {top:0} Mbps: {rec} Mbps, the most this stream can use, is safe on your link"
                                    : $"clean up to {rec} Mbps (the highest clean step minus 10%; {lastTarget:0} Mbps did not hold)";
                    ctx.R.CleanMbps = rec;
                    ctx.R.LossPerS = lost.Count > 0 ? lost.Average() : -1;
                    if (rec <= 0) { st.Warn(); }
                    return note;
                },
            });

            steps.Add(new TestStep
            {
                Name = "Scene test: Littlest Tokyo through the real pipeline (head tracking, frames, latency), then 30 s with frame generation",
                Run = async (ctx, st) =>
                {
                    if (!ctx.HeadsetAvailable) throw new TestSkipped("needs the headset connected");
                    var probe = System.IO.Path.Combine(Paths.Dir, "bench", "xr_probe.exe");
                    var scene = System.IO.Path.Combine(Paths.Dir, "bench", "littlest_tokyo.vab");
                    var runtime = Paths.Manifest;
                    if (!System.IO.File.Exists(probe) || !System.IO.File.Exists(scene) || !System.IO.File.Exists(runtime)) throw new TestSkipped("bench\\xr_probe.exe, bench\\littlest_tokyo.vab or bin\\virtualdesktop-openxr.json is missing from this folder");
                    var tmp = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "airframexr_scene_test");
                    System.IO.Directory.CreateDirectory(tmp);
                    var poseCsv = System.IO.Path.Combine(tmp, "pose.csv");
                    try { System.IO.File.Delete(poseCsv); } catch { }
                    string error = null; bool connected = false, gameOn = false, gameDone = false;
                    DateTime gameStart = DateTime.MinValue;
                    double frames = 0, fpsW = 0, sameTs = 0, trkN = 0, gapP95 = 0, slices = 0, encMs = 0;
                    double w = 0, total = 0, enc = 0, net = 0, dec = 0, dq = 0, vq = 0, df = 0;
                    // the last 30 seconds: frame generation x2 switched on live (the streamer's stdin), measured after 6 s of settling
                    bool fgOn = false; DateTime fgStart = DateTime.MinValue;
                    double fFrames = 0, fFpsW = 0, fW = 0, fTotal = 0, fDisp = 0;
                    var fgWin = new List<Dictionary<string, object>>();
                    var host = new HostProcess();
                    Environment.SetEnvironmentVariable("AIRFRAMEXR_AUDIO_CAPTURE", new AppSettings().AudioCapture == "process" ? "process" : null);   // the host captures like the streamer does
                    host.OnEvent += (n, d) =>
                    {
                        try
                        {
                            if (n == "client_connected") connected = true;
                            else if (n == "setup_error") error = HostTests.Message(d, "setup error");
                            else if (n == "game_started") { gameOn = true; gameStart = DateTime.UtcNow; }
                            else if (n == "game_ended") gameDone = true;
                            else if (n == "encoder_stats" && fgOn && !gameDone && (DateTime.UtcNow - fgStart).TotalSeconds > 6 && d != null)
                            {
                                var f = Math.Max(1, Json.Val(d, "frames", 0));
                                fFrames += f; fFpsW += f * Json.Val(d, "fps", 0);
                                var cl = Json.Obj(d, "client");
                                if (cl != null) { var sm = Math.Max(1, Json.Val(cl, "samples", 0)); fW += sm; fTotal += sm * Json.Val(cl, "total_latency_ms", 0); fDisp += sm * Json.Val(cl, "displayed_fps", 0); }
                            }
                            else if (n == "fg_perf" && fgOn && !gameDone && (DateTime.UtcNow - fgStart).TotalSeconds > 12 && d != null) fgWin.Add(d);
                            else if (n == "encoder_stats" && gameOn && !fgOn && !gameDone && (DateTime.UtcNow - gameStart).TotalSeconds > 5 && d != null)
                            {
                                // the first seconds (scene loading, the encoder settling) are left out
                                var f = Math.Max(1, Json.Val(d, "frames", 0));
                                frames += f; fpsW += f * Json.Val(d, "fps", 0); sameTs += Json.Val(d, "same_ts_frames", 0); encMs += f * Json.Val(d, "encode_ms_avg", 0);
                                slices += f * Json.Val(d, "slices_per_packet", 0);
                                var gap = Json.Obj(d, "tracking_gap_ms");
                                trkN += Json.Val(gap, "n", 0); gapP95 = Math.Max(gapP95, Json.Val(gap, "p95", 0));
                                var cl = Json.Obj(d, "client");
                                if (cl != null)
                                {
                                    var sm = Math.Max(1, Json.Val(cl, "samples", 0));
                                    w += sm; total += sm * Json.Val(cl, "total_latency_ms", 0); enc += sm * Json.Val(cl, "encode_ms", 0); net += sm * Json.Val(cl, "network_ms", 0);
                                    dec += sm * Json.Val(cl, "decode_ms", 0); dq += sm * Json.Val(cl, "decoder_queue_ms", 0); vq += sm * Json.Val(cl, "vsync_queue_ms", 0);
                                    df += sm * Json.Val(cl, "displayed_fps", 0);
                                }
                            }
                        }
                        catch (Exception e) { Log.Write("ERROR", "scene test event handler: " + e.Message); }
                    };
                    var exited = new TaskCompletionSource<int>();
                    host.OnExit += code => exited.TrySetResult(code);
                    var herr = host.Start($"--install-dir \"{Paths.Dir}\" --shim --daemon --gui --frame-gen off --frame-gen-rate half");   // generation off for the first part, x2 when it is switched on
                    if (herr != null) throw new TestFailed(herr);
                    var reg = ctx.Ct.Register(() => { host.Stop(2000); exited.TrySetCanceled(); });
                    System.Diagnostics.Process app = null;
                    try
                    {
                        ctx.Status("Scene test: waiting for the headset (open the headset app)...");
                        var t0 = DateTime.UtcNow;
                        while (!connected && error == null && !exited.Task.IsCompleted && (DateTime.UtcNow - t0).TotalSeconds < 120) await Task.Delay(300, ctx.Ct);
                        if (error != null) throw new TestFailed(error);
                        if (!connected) throw new TestFailed("the headset did not connect");
                        var nFrames = (int)(ctx.Fps * 32 + ctx.Fps / 2 * 30);   // 32 s at the headset's rate, then 30 s at half of it (frame generation x2 paces the game)
                        var psi = new System.Diagnostics.ProcessStartInfo(probe, $"\"{System.IO.Path.Combine(tmp, "scene.log")}\" {nFrames} 110 \"{poseCsv}\"")
                        { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = tmp };
                        psi.EnvironmentVariables["XR_RUNTIME_JSON"] = runtime;
                        psi.EnvironmentVariables["XR_PROBE_SCENE"] = scene;
                        try { app = System.Diagnostics.Process.Start(psi); } catch (Exception e) { throw new TestFailed("cannot start the scene app: " + e.Message); }
                        ctx.Status("Scene test: you are inside Littlest Tokyo. Look around slowly (left, right, up, down) for about a minute...");
                        // the scene plays its music: Windows' process loopback (the API the host captures the game audio with) listens for 4 s once the scene has loaded
                        var audioTask = Task.Run(() =>
                        {
                            for (int i = 0; i < 40 && !ctx.Ct.IsCancellationRequested; i++) System.Threading.Thread.Sleep(200);
                            if (app.HasExited) return;
                            var err = ProcessLoopbackMeter.Measure(4, out var pk, out _);
                            ctx.R.AudioError = err; if (err == null) ctx.R.AudioPeak = pk;
                        });
                        await Task.Run(() =>
                        {
                            while (!app.HasExited && !ctx.Ct.IsCancellationRequested)
                            {
                                if (!fgOn && gameOn && (DateTime.UtcNow - gameStart).TotalSeconds >= 32)
                                {
                                    host.Send("frame_gen on");
                                    fgStart = DateTime.UtcNow; fgOn = true;
                                    ctx.Status("Scene test: frame generation (x2) is on for the last 30 seconds. Keep looking around...");
                                }
                                System.Threading.Thread.Sleep(200);
                            }
                        });
                        try { await audioTask; } catch { }
                        if (error != null) throw new TestFailed(error);
                    }
                    finally
                    {
                        try { if (app != null && !app.HasExited) app.Kill(); } catch { }
                        host.Stop(4000);
                        reg.Dispose();
                    }
                    ctx.Ct.ThrowIfCancellationRequested();
                    if (frames <= 0) throw new TestFailed("the scene app streamed no frames (see logs): the runtime may be registered for another folder or the scene app could not start");
                    var r = ctx.R;
                    r.SceneRan = true;
                    r.HeardMusic = ctx.AskHeard?.Invoke();   // the music has just stopped: the question is about the last 30 seconds
                    var secs = frames / Math.Max(1, fpsW / frames);
                    r.SceneAppFps = fpsW / frames;
                    r.SameTsPct = 100.0 * sameTs / frames;
                    r.HeadSamplesPerS = trkN / Math.Max(1, secs);
                    r.HeadGapP95Ms = gapP95;
                    r.SliceLive = slices / frames;
                    // the head pose as the scene app received it (headset -> host -> shim -> app): its range during the test
                    var yaw = new List<double>(); var xs = new List<double>(); var ys = new List<double>(); var zs = new List<double>();
                    try
                    {
                        foreach (var line in System.IO.File.ReadAllLines(poseCsv).Skip(1 + (int)ctx.Fps))   // the first second holds the start-up re-anchor
                        {
                            var c = line.Split(',');
                            if (c.Length < 5) continue;
                            yaw.Add(double.Parse(c[1], CultureInfo.InvariantCulture)); xs.Add(double.Parse(c[2], CultureInfo.InvariantCulture)); ys.Add(double.Parse(c[3], CultureInfo.InvariantCulture)); zs.Add(double.Parse(c[4], CultureInfo.InvariantCulture));
                        }
                    }
                    catch { }
                    if (yaw.Count == 0) throw new TestFailed("the scene app received no head pose from the headset");
                    // unwrap the yaw so a turn through +-180 is not counted as a jump
                    double acc = yaw[0], mn = acc, mx = acc;
                    for (int i = 1; i < yaw.Count; i++) { var dlt = yaw[i] - yaw[i - 1]; while (dlt > Math.PI) dlt -= 2 * Math.PI; while (dlt < -Math.PI) dlt += 2 * Math.PI; acc += dlt; mn = Math.Min(mn, acc); mx = Math.Max(mx, acc); }
                    r.HeadYawRangeDeg = (mx - mn) * 180 / Math.PI;
                    r.HeadMoveCm = 100 * Math.Max(xs.Max() - xs.Min(), Math.Max(ys.Max() - ys.Min(), zs.Max() - zs.Min()));
                    if (w > 0)
                    {
                        r.TotalMs = total / w; r.EncoderMs = enc / w; r.NetworkMs = net / w; r.DecodeMs = dec / w; r.DecoderQueueMs = dq / w; r.VsyncQueueMs = vq / w;
                        r.DisplayedFps = df / w;
                    }
                    // the frame generation part: what the stream kept of the rate, at what latency, with which synthesis and at what cost
                    if (fFrames > 0)
                    {
                        r.FgRan = true;
                        r.FgStreamFps = fFpsW / fFrames;
                        if (fW > 0) { r.FgTotalMs = fTotal / fW; r.FgDisplayedFps = fDisp / fW; }
                        if (fgWin.Count > 0)
                        {
                            var apps = fgWin.Select(x => Json.Val(x, "app_fps", 0)).OrderBy(x => x).ToList();
                            r.FgAppFps = apps[apps.Count / 2];
                            var gen = Json.Obj(fgWin[fgWin.Count - 1], "gen");
                            var nn = Json.Obj(gen, "neural");
                            var info = gen != null && gen.TryGetValue("info", out var iv) ? iv as string ?? "" : "";
                            r.FgSynthesis = info.Contains("synthesis neural") && nn != null && Json.Val(nn, "on", 0) == 1 ? "neural" : "edge";
                            if (nn != null) { r.FgNeuralMs = Json.Val(nn, "ms_avg", 0); r.FgNeuralFailures = (int)Json.Val(nn, "failures", 0); }
                        }
                        r.FgHolds = r.FgStreamFps >= WizardTargets.FrameGenHoldsShare * ctx.Fps && r.FgNeuralFailures == 0;
                    }
                    var moved = r.HeadYawRangeDeg >= WizardTargets.HeadTurnDeg || r.HeadMoveCm >= WizardTargets.HeadMoveCm;
                    var problems = new List<string>();
                    if (r.HeadSamplesPerS < WizardTargets.HeadSampleShare * ctx.Fps) problems.Add($"head tracking arrives at only {r.HeadSamplesPerS:0}/s (expected about {ctx.Fps:0})");
                    if (!moved) problems.Add("no head movement was seen: look around during the test to verify tracking");
                    if (w > 0 && Reference.Latency(r.TotalMs) == Rating.Poor) problems.Add("high latency");
                    if (r.FgRan && !r.FgHolds) problems.Add(r.FgSynthesis == "neural" ? "neural frame generation does not hold the rate on this PC at this size: the configuration will use edge"
                                                                                         : "frame generation does not hold the rate at this size");
                    if (problems.Count > 0) st.Warn();
                    return $"head pose reaches the scene ({r.HeadSamplesPerS:0}/s, gaps up to {r.HeadGapP95Ms:0} ms; turned {r.HeadYawRangeDeg:0} deg, moved {r.HeadMoveCm:0} cm); streamed {r.SceneAppFps:0} fps, {r.SameTsPct:0.#}% repeated head samples" +
                           (w > 0 ? $"; latency {r.TotalMs:0.0} ms (encode {r.EncoderMs:0.0}, network {r.NetworkMs:0.0}, decode {r.DecodeMs:0.0}, headset queues {r.DecoderQueueMs + r.VsyncQueueMs:0.0}), {r.DisplayedFps:0} fps shown" : "; the headset sent no statistics") +
                           (r.FgRan ? $"; frame generation x2 ({(r.FgSynthesis == "" ? "?" : r.FgSynthesis)}{(r.FgSynthesis == "neural" ? $", {r.FgNeuralMs:0.0} ms a run" : "")}): " +
                                      $"{r.FgStreamFps:0} of {ctx.Fps:0} fps streamed, game {r.FgAppFps:0} fps" + (r.FgTotalMs > 0 && w > 0 ? $", latency {r.FgTotalMs:0.0} ms ({r.FgTotalMs - r.TotalMs:+0.0;-0.0} ms)" : "") : "") +
                           (problems.Count > 0 ? " - " + string.Join("; ", problems) : "");
                },
            });

            steps.Add(new TestStep
            {
                Name = "Split encoding (one frame cut in strips, one per NVENC engine)",
                Run = async (ctx, st) =>
                {
                    await Task.Yield();
                    var r = ctx.R;
                    // split encoding matters for the foveated frame too (forced 3 strips: 6.9 -> 2.5 ms at 4224x1664 on an RTX 5090), so every configuration is judged
                    if (r.SplitMode == 15 && r.Engines >= 2) { st.Warn(); return $"OFF: video.split_encode is \"off\" in config\\airframexr.json, so every frame is encoded in one piece although this GPU has {r.Engines} NVENC engines. Delete that line, or save a configuration at the end of the setup wizard: it turns split encoding back on."; }
                    var benchOn = r.Engines >= 2 && r.Slices >= 1.5;
                    var live = r.SceneRan ? $"; the live stream carried {r.SliceLive:0.#} strips per frame" : "";
                    if (benchOn && (!r.SceneRan || r.SliceLive >= 1.5)) return $"engaged: {r.Slices:0.#} strips per frame on {r.Engines} NVENC engines (encoder test){live}";
                    st.Warn();
                    if (r.Engines < 2) return $"not available on this GPU: it has {r.Engines} NVENC engine (split encoding needs 2 or more), so every frame is encoded in one piece; the encoder speed test above shows what that costs here.";
                    return $"NOT engaged although the GPU has {r.Engines} NVENC engines: {r.Slices:0.#} strip(s) per frame in the encoder test{live}. Expect a longer encode time (see the encoder speed test above); if the stream stutters, lower the resolution or the refresh rate.";
                },
            });

            steps.Add(new TestStep
            {
                Name = "Audio output",
                Run = async (ctx, st) =>
                {
                    var mode = new AppSettings().AudioCapture;
                    if (mode == "process")
                    {
                        // no virtual cable: the scene test played its music and Windows' process loopback listened to it
                        if (!ctx.R.SceneRan) throw new TestSkipped("the scene test (it plays music through this PC's sound) did not run");
                        if (ctx.R.AudioError != null)
                        {
                            ctx.R.AudioNote = "Windows' process loopback could not start: " + ctx.R.AudioError;
                            st.Warn();
                            return ctx.R.AudioNote + ". This needs Windows 10 version 2004 or newer; in Settings choose \"Virtual cable (VB-CABLE)\" for the game audio instead.";
                        }
                        if (ctx.R.AudioPeak < 0)
                        {
                            ctx.R.AudioNote = "not measured (the scene ended too early)";
                            throw new TestSkipped("the scene test ended before the music could be measured");
                        }
                        if (ctx.R.AudioPeak < 0.02)
                        {
                            ctx.R.AudioNote = $"silence during the scene test (peak {ctx.R.AudioPeak:0.000})";
                            st.Warn();
                            return ctx.R.AudioNote + " although the scene plays music: check that Windows' sound output is not muted and the volume mixer does not have xr_probe.exe at zero. The streamer can mute your PC speakers while it runs; this test hears the sound before that.";
                        }
                        ctx.R.AudioNote = $"the scene's music was captured by Windows' process loopback (peak {ctx.R.AudioPeak * 100:0} %)";
                        if (ctx.R.HeardMusic == false)
                        {
                            ctx.R.AudioNote += "; you did not hear it in the headset";
                            st.Warn();
                            return ctx.R.AudioNote + ". The PC side works, so check the headset side: the volume in the headset, the headset app's sound settings, and that \"Stream game audio\" is ticked in Settings.";
                        }
                        return ctx.R.AudioNote + (ctx.R.HeardMusic == true ? "; you heard it in the headset" : "") + ": the headset gets the PC's sound, no virtual cable needed (games started as administrator are captured too)";
                    }
                    var psi = new System.Diagnostics.ProcessStartInfo("powershell.exe", "-NoProfile -Command \"Get-CimInstance Win32_SoundDevice | ForEach-Object { $_.Name }\"")
                    { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
                    string text;
                    using (var p = System.Diagnostics.Process.Start(psi)) { text = await Task.Run(() => { var o = p.StandardOutput.ReadToEnd(); p.WaitForExit(15000); return o; }); }
                    var names = text.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries).Select(x => x.Trim()).Where(x => x.Length > 0).ToList();
                    var cable = AudioRoute.FindCable();
                    ctx.R.AudioNote = names.Count == 0 ? "no audio device found" : (cable != null ? $"{names.Count} audio device(s), virtual cable: {cable}" : $"{names.Count} audio device(s), NO virtual cable");
                    if (names.Count == 0 || cable == null) st.Warn();
                    if (cable == null && ctx.AskCable != null) ctx.AskCable();
                    return cable != null ? ctx.R.AudioNote + " (the streamer makes it the Windows output while it runs)"
                                         : ctx.R.AudioNote + ": the headset gets no game sound until a virtual cable (VB-CABLE, vb-audio.com/Cable) is installed";
                },
            });
            return steps;
        }

        /// Runs the steps in order; `changed` is called (from the worker) whenever a step's state or note changes.
        public static async Task RunAll(List<TestStep> steps, TestContext c, Action<TestStep> changed)
        {
            foreach (var st in steps)
            {
                if (c.Ct.IsCancellationRequested) { st.State = TestState.Skipped; st.Note = "cancelled"; changed(st); continue; }
                st.State = TestState.Running; st.Note = ""; changed(st);
                try
                {
                    st.Note = await st.Run(c, st);
                    st.State = st.Warned ? TestState.Warning : TestState.Passed;
                }
                catch (TestSkipped s) { st.State = TestState.Skipped; st.Note = s.Message; }
                catch (TaskCanceledException) { st.State = TestState.Skipped; st.Note = "cancelled"; }
                catch (AggregateException a) when (a.Flatten().InnerExceptions.All(x => x is OperationCanceledException)) { st.State = TestState.Skipped; st.Note = "cancelled"; }   // a wait cancelled inside a task (1.5.2: was logged as a failure with its stack)
                catch (OperationCanceledException) { st.State = TestState.Skipped; st.Note = "cancelled"; }
                catch (TestFailed f) { st.State = TestState.Failed; st.Note = f.Message; }
                catch (Exception e) { st.State = TestState.Failed; st.Note = e.Message; Log.Write("ERROR", $"test '{st.Name}': {e}"); }
                Log.Write(st.State == TestState.Failed ? "ERROR" : "INFO", $"wizard test '{st.Name}': {st.State} - {st.Note}");
                changed(st);
            }
        }
    }
}
