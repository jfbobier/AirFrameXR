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

    /// a test's failure; `En` = its text in English for the log and the report (2.0.2: built twice from the lambda; null = the message is already English: the host's)
    public class TestFailed : Exception { public readonly string En; public TestFailed(string m, string en = null) : base(m) { En = en; } public TestFailed(Func<string> m) : base(m()) { En = Lang.Current == "en" ? null : Lang.InEnglish(m); } }
    public class TestSkipped : Exception { public readonly string En; public TestSkipped(string m) : base(m) { } public TestSkipped(Func<string> m) : base(m()) { En = Lang.Current == "en" ? null : Lang.InEnglish(m); } }

    public class TestStep
    {
        public string Name;
        public string NameEn;   // the English name, for the log and the wizard's report (Name is shown in the window's language)
        public TestState State = TestState.Pending;
        public string Note = "";
        public string NoteEn;   // Note in English (2.0.2: Note is in the window's language); null = Note is English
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
        public Action PrepareWarp;
        public string EncodeProfileArg => Existing ? ExistingEncodeProfile : Foveated ? "foveated" : "qp-map";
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
            if (err != null) { tcs.TrySetException(new TestFailed(err, h.StartErrorEn)); return tcs.Task; }
            var reg = c.Ct.Register(() => { h.Stop(2000); tcs.TrySetCanceled(); });
            Task.Delay(timeoutMs).ContinueWith(_ => { if (!tcs.Task.IsCompleted) { h.Stop(2000); tcs.TrySetResult(-1); } });
            return tcs.Task.ContinueWith(t => { reg.Dispose(); return t.Result; });
        }

        /// a test's note in the window's language, its English copy kept for the log and the report (2.0.2): `make` runs twice and only formats
        static string Note(TestStep st, Func<string> make) { st.NoteEn = Lang.Current == "en" ? null : Lang.InEnglish(make); return make(); }
        /// the audio note the same way (Results.AudioNoteEn)
        static string AudioNote(Results r, Func<string> make) { r.AudioNoteEn = Lang.Current == "en" ? null : Lang.InEnglish(make); return make(); }
        /// the audio note inside a note: the English one while the English copy is built
        static string AN(Results r) => Lang.ForcedEnglish && r.AudioNoteEn != null ? r.AudioNoteEn : r.AudioNote;

        public static List<TestStep> Build(TestContext c)
        {
            var steps = new List<TestStep>();

            steps.Add(new TestStep
            {
                Name = L.Tests_SystemCheck, NameEn = LE.Tests_SystemCheck,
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
                    if (!ok) throw new TestFailed(() => chk != null && chk.TryGetValue("reason", out var r) ? r as string : L.Tests_SystemCheckDidNotRun);
                    var nvenc = chk.TryGetValue("nvenc_api", out var nv) ? nv as string ?? "" : "";
                    return Note(st, () => string.Format(L.Tests_GpuSummary, ctx.R.GpuName, ctx.R.GpuArch, ctx.R.Driver, ctx.R.VramMb / 1024.0, nvenc));
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_EncoderSpeed, NameEn = LE.Tests_EncoderSpeed,
                Run = async (ctx, st) =>
                {
                    string result = null; string error = null;
                    ctx.Status(L.Tests_EncodingTestFrames);
                    async Task Measure(string profile)
                    {
                        result = null;
                        await Host(ctx, HostTests.EncoderArgs(profile), (n, d) =>
                        {
                            if (n == "setup_error") error = HostTests.Message(d, L.Tests_SetupError);
                            if (n != "bench" || d == null) return;
                            var r = ctx.R;
                            r.EncodeP50 = Json.Val(d, "p50_ms", 0); r.EncodeP95 = Json.Val(d, "p95_ms", 0); r.BudgetMs = Json.Val(d, "budget_ms", 0);
                            r.EncodeFits = HostTests.Flag(d, "fits");
                            r.EncW = (int)Json.Val(d, "width", 0); r.EncH = (int)Json.Val(d, "height", 0); r.Engines = (int)Json.Val(d, "nvenc_engines", 0);
                            r.SplitMode = (int)Json.Val(d, "split_encode_mode", 0); r.Slices = Json.Val(d, "slices_per_frame", 0);
                            result = string.Format(L.Tests_EncodedP50P95, r.EncW, r.EncH, r.EncodeP50, r.EncodeP95, r.BudgetMs, r.Engines);
                        }, 120000);
                        if (error != null) throw new TestFailed(error);
                        if (result == null) throw new TestFailed(() => L.Tests_EncoderNoResult);
                    }
                    await Measure(ctx.EncodeProfileArg);
                    // Only setup defaults can fall back. Keep the actual dimensions and
                    // timings of the second encode for the remaining tests.
                    if (ctx.PrepareWarp != null && !ctx.R.EncodeFits && ctx.R.EncodeP95 > 0 && ctx.R.BudgetMs > 0)
                    {
                        var first = ctx.R.EncodeP95;
                        ctx.PrepareWarp();
                        ctx.Foveated = true;
                        await Measure(ctx.EncodeProfileArg);
                        ctx.R.WholeFrameP95 = first;
                        result = string.Format(L.WizModel_WholeFrameTooSlow, first, ctx.R.BudgetMs * 0.9) + ". " + result;
                    }
                    if (!ctx.R.EncodeFits)
                    {
                        st.Warn();
                        var tight = ctx.R.EncodeP95 < ctx.R.BudgetMs;   // under the frame time, but over the 90 % the host asks for
                        var why = tight ? string.Format(L.Tests_TightP95, ctx.R.EncodeP95 / ctx.R.BudgetMs * 100) : L.Tests_TooSlow;
                        result += ctx.Fixed ? string.Format(L.Tests_WhyLowerInSetup, why)
                                            : string.Format(L.Tests_WhyForThisRate, why);
                    }
                    ctx.OnEncoderDone();
                    return result;
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_QualityBenchmark, NameEn = LE.Tests_QualityBenchmark,
                Run = async (ctx, st) =>
                {
                    if (ctx.Fixed) throw new TestSkipped(() => ctx.Existing ? L.Tests_NotNeededYourConfig : L.Tests_NotNeededProfile);
                    string error = null; int n = 0; string line = null;
                    ctx.Status(L.Tests_QualityStarting);
                    await Host(ctx, HostTests.QualityArgs, (ev, d) =>
                    {
                        switch (ev)
                        {
                            case "bq_result": n++; ctx.Status(string.Format(L.Tests_QualityMeasured, n)); break;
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
                                    line = string.Format(L.Tests_QualityRecommended, ctx.R.QualityText, ctx.R.QualityPsnr, ctx.R.QualityEncodeP95);
                                }
                                if (HostTests.GpuClockChanged(d)) { st.Warn(); line += L.Tests_GpuClockChanged; }
                                break;
                        }
                    }, 360000);
                    if (error != null) throw new TestFailed(error);
                    if (line == null) throw new TestFailed(() => L.Tests_QualityNoSummary);
                    return line;
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_NetworkTest, NameEn = LE.Tests_NetworkTest,
                Run = async (ctx, st) =>
                {
                    if (!ctx.HeadsetAvailable) throw new TestSkipped(() => L.Tests_NeedsHeadset);
                    if (ctx.Fixed)
                    {
                        // one step at the configured bitrate: pass or fail with the reasons, no search for another bitrate
                        string perr = null, verdict = null; bool ok = false; var why = new List<string>(); var plost = new List<double>();
                        var mbps = Math.Max(30, (int)Math.Round(ctx.ConfigMbps));
                        ctx.Status(string.Format(L.Tests_NetworkCheckWaiting, mbps));
                        await Host(ctx, HostTests.NetworkArgs(mbps.ToString(CultureInfo.InvariantCulture), Math.Max(ctx.StepSecs, 10), ctx.EncodeProfileArg), (n, d) =>
                        {
                            switch (n)
                            {
                                case "client_connected": ctx.Status(string.Format(L.Tests_NetworkCheckStreaming, mbps)); break;
                                case "setup_error": perr = HostTests.Message(d, L.Tests_SetupError); break;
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
                        if (verdict == null) throw new TestFailed(() => L.Tests_DidNotConnectOrFinish);
                        ctx.R.CleanMbps = ok ? mbps : 0;
                        ctx.R.LossPerS = plost.Count > 0 ? plost.Average() : -1;
                        if (!ok) { st.Warn(); return Note(st, () => string.Format(L.Tests_NotCleanOnLink, mbps, string.Join(", ", why))); }
                        return Note(st, () => string.Format(L.Tests_RanClean, mbps));
                    }
                    string error = null; int rec = 0; var lost = new List<double>(); string note = null;
                    double lastTarget = 0; bool lastOk = false;
                    var list = ctx.BitrateCeiling != null ? HostTests.RampSteps(ctx.BitrateCeiling()) : ctx.NetSteps;
                    var top = list.Split(',').Select(x => double.TryParse(x.Trim(), NumberStyles.Float, CultureInfo.InvariantCulture, out var v) ? v : 0).Max();
                    Log.Write("INFO", $"network test: steps {list} Mbps" + (ctx.BitrateCeiling != null ? " (up to what the proposal can use)" : ""));
                    ctx.Status(L.Tests_NetworkTestWaiting);
                    // one ramp: the streamer stops it at the first step that fails (1.5.2) and judges each step as it ends
                    await Host(ctx, HostTests.NetworkArgs(list, ctx.StepSecs, "foveated"), (n, d) =>
                    {
                        switch (n)
                        {
                            case "client_connected": ctx.Status(L.Tests_NetworkTestTesting); break;
                            case "setup_error": error = HostTests.Message(d, L.Tests_SetupError); break;
                            case "bench_step_start": ctx.Status(string.Format(L.Tests_NetworkTestMbps, d?["target_mbps"])); break;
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
                    if (note == null) throw new TestFailed(() => L.Tests_DidNotConnectOrFinish);
                    var allClean = lastOk && lastTarget >= top;
                    note = rec <= 0 ? L.Tests_NoStepPassed
                         : allClean ? string.Format(L.Tests_CleanEveryStep, top, rec)
                                    : string.Format(L.Tests_CleanUpTo, rec, lastTarget);
                    ctx.R.CleanMbps = rec;
                    ctx.R.LossPerS = lost.Count > 0 ? lost.Average() : -1;
                    if (rec <= 0) { st.Warn(); }
                    return note;
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_SceneTest, NameEn = LE.Tests_SceneTest,
                Run = async (ctx, st) =>
                {
                    if (!ctx.HeadsetAvailable) throw new TestSkipped(() => L.Tests_NeedsHeadset);
                    var probe = System.IO.Path.Combine(Paths.Dir, "bench", "xr_probe.exe");
                    var scene = System.IO.Path.Combine(Paths.Dir, "bench", "littlest_tokyo.vab");
                    var runtime = Paths.Manifest;
                    if (!System.IO.File.Exists(probe) || !System.IO.File.Exists(scene) || !System.IO.File.Exists(runtime)) throw new TestSkipped(() => L.Tests_SceneFilesMissing);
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
                            else if (n == "setup_error") error = HostTests.Message(d, L.Tests_SetupError);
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
                    // generation off for the first part, x2 when it is switched on; a GPU before the RTX 40 series never loads the neural network (2.0.7: FP8 RIFE does not run
                    // there): its frame generation part measures edge, what this PC plays with (the wizard has written edge too)
                    var synthArg = SystemCheck.NeuralSupported == false ? " --frame-gen-synthesis edge" : "";
                    var herr = host.Start($"--install-dir \"{Paths.Dir}\" --shim --daemon --gui --frame-gen off --frame-gen-rate half{synthArg}");
                    if (herr != null) throw new TestFailed(herr);
                    var reg = ctx.Ct.Register(() => { host.Stop(2000); exited.TrySetCanceled(); });
                    System.Diagnostics.Process app = null;
                    try
                    {
                        ctx.Status(L.Tests_SceneWaiting);
                        var t0 = DateTime.UtcNow;
                        while (!connected && error == null && !exited.Task.IsCompleted && (DateTime.UtcNow - t0).TotalSeconds < 120) await Task.Delay(300, ctx.Ct);
                        if (error != null) throw new TestFailed(error);
                        if (!connected) throw new TestFailed(() => L.Tests_DidNotConnect);
                        var nFrames = (int)(ctx.Fps * 32 + ctx.Fps / 2 * 30);   // 32 s at the headset's rate, then 30 s at half of it (frame generation x2 paces the game)
                        var psi = new System.Diagnostics.ProcessStartInfo(probe, $"\"{System.IO.Path.Combine(tmp, "scene.log")}\" {nFrames} 110 \"{poseCsv}\"")
                        { UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = tmp };
                        psi.EnvironmentVariables["XR_RUNTIME_JSON"] = runtime;
                        psi.EnvironmentVariables["XR_PROBE_SCENE"] = scene;
                        try { app = System.Diagnostics.Process.Start(psi); } catch (Exception e) { throw new TestFailed(() => L.Tests_CannotStartSceneApp + e.Message); }
                        ctx.Status(L.Tests_SceneInside);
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
                                    ctx.Status(L.Tests_SceneFrameGenOn);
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
                    if (frames <= 0) throw new TestFailed(() => L.Tests_SceneNoFrames);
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
                    if (yaw.Count == 0) throw new TestFailed(() => L.Tests_SceneNoHeadPose);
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
                    List<string> Problems()   // built inside the note: its English copy gets them in English (2.0.2)
                    {
                    var problems = new List<string>();
                    if (r.HeadSamplesPerS < WizardTargets.HeadSampleShare * ctx.Fps) problems.Add(string.Format(L.Tests_HeadTrackingOnly, r.HeadSamplesPerS, ctx.Fps));
                    if (!moved) problems.Add(L.Tests_NoHeadMovement);
                    if (w > 0 && Reference.Latency(r.TotalMs) == Rating.Poor) problems.Add(L.Tests_HighLatency);
                    if (r.FgRan && !r.FgHolds) problems.Add(r.FgSynthesis == "neural" ? L.Tests_NeuralDoesNotHold
                                                                                         : L.Tests_FrameGenDoesNotHold);
                    return problems;
                    }
                    if (Problems().Count > 0) st.Warn();
                    return Note(st, () => string.Format(L.Tests_HeadPoseReaches, r.HeadSamplesPerS, r.HeadGapP95Ms, r.HeadYawRangeDeg, r.HeadMoveCm, r.SceneAppFps, r.SameTsPct) +
                           (w > 0 ? string.Format(L.Tests_LatencyBreakdown, r.TotalMs, r.EncoderMs, r.NetworkMs, r.DecodeMs, r.DecoderQueueMs + r.VsyncQueueMs, r.DisplayedFps) : L.Tests_NoStatistics) +
                           (r.FgRan ? string.Format(L.Tests_FrameGenX2, (r.FgSynthesis == "" ? "?" : r.FgSynthesis), (r.FgSynthesis == "neural" ? string.Format(L.Tests_MsARun, r.FgNeuralMs) : "")) +
                                      string.Format(L.Tests_FgStreamedGame, r.FgStreamFps, ctx.Fps, r.FgAppFps) + (r.FgTotalMs > 0 && w > 0 ? string.Format(L.Tests_FgLatency, r.FgTotalMs, r.FgTotalMs - r.TotalMs) : "") : "") +
                           (Problems().Count > 0 ? " - " + string.Join("; ", Problems()) : ""));
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_SplitEncoding, NameEn = LE.Tests_SplitEncoding,
                Run = async (ctx, st) =>
                {
                    await Task.Yield();
                    var r = ctx.R;
                    // split encoding matters for the foveated frame too (forced 3 strips: 6.9 -> 2.5 ms at 4224x1664 on an RTX 5090), so every configuration is judged
                    if (r.SplitMode == 15 && r.Engines >= 2) { st.Warn(); return Note(st, () => string.Format(L.Tests_SplitOff, r.Engines)); }
                    var benchOn = r.Engines >= 2 && r.Slices >= 1.5;
                    string Live() => r.SceneRan ? string.Format(L.Tests_LiveStreamStrips, r.SliceLive) : "";   // inside the note (its English copy)
                    if (benchOn && (!r.SceneRan || r.SliceLive >= 1.5)) return Note(st, () => string.Format(L.Tests_SplitEngaged, r.Slices, r.Engines, Live()));
                    st.Warn();
                    if (r.Engines < 2) return Note(st, () => string.Format(L.Tests_SplitNotAvailable, r.Engines));
                    return Note(st, () => string.Format(L.Tests_SplitNotEngaged, r.Engines, r.Slices, Live()));
                },
            });

            steps.Add(new TestStep
            {
                Name = L.Tests_AudioOutput, NameEn = LE.Tests_AudioOutput,
                Run = async (ctx, st) =>
                {
                    var mode = new AppSettings().AudioCapture;
                    if (mode == "process")
                    {
                        // no virtual cable: the scene test played its music and Windows' process loopback listened to it
                        if (!ctx.R.SceneRan) throw new TestSkipped(() => L.Tests_AudioSceneDidNotRun);
                        if (ctx.R.AudioError != null)
                        {
                            ctx.R.AudioNote = AudioNote(ctx.R, () => L.Tests_LoopbackCouldNotStart + ctx.R.AudioError);
                            st.Warn();
                            return Note(st, () => AN(ctx.R) + L.Tests_LoopbackNeedsWindows);
                        }
                        if (ctx.R.AudioPeak < 0)
                        {
                            ctx.R.AudioNote = AudioNote(ctx.R, () => L.Tests_AudioNotMeasured);
                            throw new TestSkipped(() => L.Tests_AudioSceneEndedEarly);
                        }
                        if (ctx.R.AudioPeak < 0.02)
                        {
                            ctx.R.AudioNote = AudioNote(ctx.R, () => string.Format(L.Tests_AudioSilence, ctx.R.AudioPeak));
                            st.Warn();
                            return Note(st, () => AN(ctx.R) + L.Tests_AudioSilenceCheck);
                        }
                        ctx.R.AudioNote = AudioNote(ctx.R, () => string.Format(L.Tests_AudioCaptured, ctx.R.AudioPeak * 100));
                        if (ctx.R.HeardMusic == false)
                        {
                            ctx.R.AudioNote += L.Tests_YouDidNotHear;
                            st.Warn();
                            return Note(st, () => AN(ctx.R) + L.Tests_PcSideWorks);
                        }
                        return Note(st, () => AN(ctx.R) + (ctx.R.HeardMusic == true ? L.Tests_YouHeardIt : "") + L.Tests_HeadsetGetsPcSound);
                    }
                    var psi = new System.Diagnostics.ProcessStartInfo("powershell.exe", "-NoProfile -Command \"Get-CimInstance Win32_SoundDevice | ForEach-Object { $_.Name }\"")
                    { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true };
                    string text = await Task.Run(() => ChildOutput.Run(psi, 15000) ?? "");   // (2.0.4: 15 s that hold)
                    var names = text.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries).Select(x => x.Trim()).Where(x => x.Length > 0).ToList();
                    var cable = AudioRoute.FindCable();
                    ctx.R.AudioNote = AudioNote(ctx.R, () => names.Count == 0 ? L.Tests_NoAudioDevice : (cable != null ? string.Format(L.Tests_AudioDevicesCable, names.Count, cable) : string.Format(L.Tests_AudioDevicesNoCable, names.Count)));
                    if (names.Count == 0 || cable == null) st.Warn();
                    if (cable == null && ctx.AskCable != null) ctx.AskCable();
                    return Note(st, () => cable != null ? AN(ctx.R) + L.Tests_StreamerMakesItOutput
                                         : AN(ctx.R) + L.Tests_NoGameSoundUntilCable);
                },
            });
            return steps;
        }

        /// Runs the steps in order; `changed` is called (from the worker) whenever a step's state or note changes.
        public static async Task RunAll(List<TestStep> steps, TestContext c, Action<TestStep> changed)
        {
            foreach (var st in steps)
            {
                if (c.Ct.IsCancellationRequested) { st.State = TestState.Skipped; st.Note = L.Tests_Cancelled; changed(st); continue; }
                st.State = TestState.Running; st.Note = ""; st.NoteEn = null; changed(st);
                try
                {
                    st.Note = await st.Run(c, st);
                    st.State = st.Warned ? TestState.Warning : TestState.Passed;
                }
                catch (TestSkipped s) { st.State = TestState.Skipped; st.Note = s.Message; st.NoteEn = s.En; }
                catch (TaskCanceledException) { st.State = TestState.Skipped; st.Note = L.Tests_Cancelled; st.NoteEn = LE.Tests_Cancelled; }
                catch (AggregateException a) when (a.Flatten().InnerExceptions.All(x => x is OperationCanceledException)) { st.State = TestState.Skipped; st.Note = L.Tests_Cancelled; st.NoteEn = LE.Tests_Cancelled; }   // a wait cancelled inside a task (1.5.2: was logged as a failure with its stack)
                catch (OperationCanceledException) { st.State = TestState.Skipped; st.Note = L.Tests_Cancelled; st.NoteEn = LE.Tests_Cancelled; }
                catch (TestFailed f) { st.State = TestState.Failed; st.Note = f.Message; st.NoteEn = f.En; }
                catch (Exception e) { st.State = TestState.Failed; st.Note = e.Message; Log.Write("ERROR", $"test '{st.NameEn}': {e}"); }
                Log.Write(st.State == TestState.Failed ? "ERROR" : "INFO", $"wizard test '{st.NameEn}': {st.State} - {st.NoteEn ?? st.Note}");
                changed(st);
            }
        }
    }
}
