// The verdict of a run of the tests: the measurements against the targets for the stream that is sent, then what to do about the poor ones.
// Shared by the setup wizard (results page) and its --diagnose mode.
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Globalization;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public static class Verdict
    {
        public static FlowLayoutPanel Build(Handshake hs, TestContext ctx, HmdProfile profile, Proposal proposal, double ctxFps, double ctxScale, bool ctxFoveation)
        {
            var p = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoScroll = true };
            var r = ctx?.R ?? new Results();
            var prof = hs.Profile;
            // what the setup is judged against: rules of thumb scaled to the stream that is sent (the encoded size when it was measured)
            var rate = proposal != null ? proposal.Fps : ctxFps;
            var ew = r.EncW > 0 ? r.EncW : (int)(hs.PanelW * ctxScale * 2 * (hs.Foveation ? 0.35 : 1.0));
            var eh = r.EncH > 0 ? r.EncH : (int)(hs.PanelH * ctxScale * (hs.Foveation ? 0.52 : 1.0));
            var tg = Targets.For(ew, eh, ctxFps);
            var list = new ListView { View = View.Details, FullRowSelect = true, Width = 790, Height = 350, ShowItemToolTips = true };
            Ui.Col(list, L.Verdict_ColMeasurement, 220); Ui.Col(list, L.Verdict_ColYourValue, 190); Ui.Col(list, L.Verdict_ColTargetForYourSetup, 280); Ui.Col(list, L.Verdict_ColVerdict, 90);
            var bad = new List<string>();
            void add(string name, string val, string target, Rating rt, string advice = null)
            {
                var it = new ListViewItem(new[] { name, val, target, rt == Rating.Unknown ? "-" : rt == Rating.Good ? L.Verdict_Good : rt == Rating.Ok ? L.Verdict_Ok : L.Verdict_Poor }) { ToolTipText = name + ": " + val + "\n" + target, Tag = rt };
                it.ForeColor = rt == Rating.Good ? Color.SeaGreen : rt == Rating.Ok ? Color.DarkOrange : rt == Rating.Poor ? Color.Firebrick : Color.Gray;
                list.Items.Add(it);
                if (rt == Rating.Poor && advice != null) bad.Add(advice);
            }
            var frame = r.BudgetMs > 0 ? r.BudgetMs : tg.FrameMs;
            add(L.Verdict_EncoderTimePerFrame, r.EncodeP95 > 0 ? string.Format(L.Verdict_EncodeMsFrameMs, r.EncodeP95, frame) : "-", string.Format(L.Verdict_EncodeTarget, Reference.Get("encode_ok") * 100), Reference.EncodeBudget(r.EncodeP95, frame),
                L.Verdict_AdviceEncoderSlow);
            if (profile != null)
            {
                var cfgMbps = ctx != null ? ctx.ConfigMbps : 0;
                add(L.Verdict_NetworkAtConfiguredBitrate, cfgMbps <= 0 ? "-" : (r.CleanMbps > 0 ? string.Format(L.Verdict_MbpsClean, cfgMbps) : string.Format(L.Verdict_MbpsNotClean, cfgMbps)), L.Verdict_NetworkTarget,
                    cfgMbps <= 0 ? Rating.Unknown : (r.CleanMbps > 0 ? Rating.Good : Rating.Poor), string.Format(L.Verdict_AdviceLinkNotClean, cfgMbps, prof.WifiAdvice));
                if (profile.SplitEncode > 0)
                    add(L.Verdict_SplitEncoding, r.Slices <= 0 ? "-" : (r.Engines >= 2 && r.Slices >= WizardTargets.SplitEngagedStrips ? string.Format(L.Verdict_SplitEngaged, r.Slices, r.Engines) : string.Format(L.Verdict_SplitNotEngaged, r.Engines)), L.Verdict_SplitTarget,
                        r.Slices <= 0 ? Rating.Unknown : (r.Engines >= 2 && r.Slices >= WizardTargets.SplitEngagedStrips ? Rating.Good : Rating.Ok));
            }
            else
            add(L.Verdict_CleanNetworkBitrate, r.CleanMbps > 0 ? $"{r.CleanMbps:0} Mbps" : "-", string.Format(L.Verdict_BitrateTarget, tg.MinMbps, tg.GoodMbps, ew, eh, ctxFps), Reference.Bitrate(r.CleanMbps, tg),
                string.Format(L.Verdict_AdviceLinkTooSlow, tg.MinMbps, prof.WifiAdvice));
            add(L.Verdict_PacketsLostPerSecond, r.LossPerS >= 0 && r.CleanMbps > 0 ? $"{r.LossPerS:0.00}" : "-", L.Verdict_LossTarget, Reference.Loss(r.CleanMbps > 0 ? r.LossPerS : -1), string.Format(L.Verdict_AdvicePacketLoss, prof.WifiAdvice));
            add(L.Verdict_TotalLatency,r.TotalMs > 0 ? $"{r.TotalMs:0.0} ms" : "-", string.Format(L.Verdict_LatencyTarget, WizardTargets.LatencyGoodMs, WizardTargets.LatencyOkMs), Reference.Latency(r.TotalMs));
            add(L.Verdict_SubNetwork, r.NetworkMs > 0 ? $"{r.NetworkMs:0.0} ms" : "-", string.Format(L.Verdict_AboutMs, WizardTargets.NetworkGoodMs), Reference.Network(r.NetworkMs));
            add(L.Verdict_SubHeadsetDecoder, r.DecodeMs > 0 ? $"{r.DecodeMs:0.0} ms" : "-", string.Format(L.Verdict_DecodeTarget, WizardTargets.DecodeGoodMs), Reference.Decode(r.DecodeMs));
            add(L.Verdict_SubEncoderAlvr, r.EncoderMs > 0 ? $"{r.EncoderMs:0.0} ms" : "-", "", Rating.Unknown);
            add(L.Verdict_SubHeadsetQueues, r.DecoderQueueMs + r.VsyncQueueMs > 0 ? $"{r.DecoderQueueMs + r.VsyncQueueMs:0.0} ms" : "-", "", Rating.Unknown);
            add(L.Verdict_FramesShownRefresh, r.DisplayedFps > 0 ? string.Format(L.Verdict_FpsOfFps, r.DisplayedFps, ctxFps) : "-", string.Format(L.Verdict_PctOrMore, Reference.Get("fps_good_share") * 100), Reference.FpsShare(r.DisplayedFps > 0 ? r.DisplayedFps / ctxFps : 0));
            if (r.SceneRan)
            {
                add(L.Verdict_HeadTracking, string.Format(L.Verdict_HeadTrackingValue, r.HeadSamplesPerS, r.HeadGapP95Ms, r.HeadYawRangeDeg), string.Format(L.Verdict_HeadTrackingTarget, ctxFps), r.HeadSamplesPerS >= WizardTargets.HeadSampleShare * ctxFps && (r.HeadYawRangeDeg >= WizardTargets.HeadTurnDeg || r.HeadMoveCm >= WizardTargets.HeadMoveCm) ? Rating.Good : Rating.Ok);
                add(L.Verdict_RepeatedHeadSamples, string.Format(L.Verdict_PctOfFrames, r.SameTsPct), L.Verdict_RepeatedSamplesTarget, r.SameTsPct < WizardTargets.SameSampleGoodPct ? Rating.Good : r.SameTsPct < WizardTargets.SameSampleOkPct ? Rating.Ok : Rating.Poor);
            }
            if (r.FgRan)
            {
                // the scene test's last 30 seconds with frame generation x2: neural keeps its place only if the stream holds the rate (the wizard writes edge otherwise)
                var synth = r.FgSynthesis == "neural" ? string.Format(L.Verdict_NeuralMsARun, r.FgNeuralMs) : r.FgSynthesis == "" ? L.Verdict_SynthesisUnknown : r.FgSynthesis;
                add(L.Verdict_FrameGenX2, string.Format(L.Verdict_FrameGenValue, r.FgStreamFps, ctxFps, r.FgAppFps, synth), L.Verdict_FrameGenTarget,
                    r.FgHolds ? Rating.Good : Rating.Poor,
                    r.FgSynthesis == "neural"
                        ? L.Verdict_AdviceNeuralTooSlow
                        : L.Verdict_AdviceFrameGenNotHolding);
                if (r.FgTotalMs > 0 && r.TotalMs > 0)
                    add(L.Verdict_SubLatencyFrameGen, string.Format(L.Verdict_LatencyFgValue, r.FgTotalMs, r.FgTotalMs - r.TotalMs), string.Format(L.Verdict_LatencyTarget, WizardTargets.LatencyGoodMs, WizardTargets.LatencyOkMs), Reference.Latency(r.FgTotalMs));
            }
            add(L.Verdict_VideoCodec, hs.Enc10 ? L.Verdict_Hevc10Bit : L.Verdict_Hevc8Bit, prof.CodecAdvice, hs.Enc10 || !prof.Tuned ? Rating.Good : Rating.Ok);
            // OpenXR API layers that load into every game: some capture the controllers before any runtime sees them
            var layersOn = XrLayers.ActiveImplicit();
            var risky = layersOn.Where(l => l.MayCaptureInput).ToList();
            add(L.Verdict_OpenXrLayers, layersOn.Count == 0 ? L.Verdict_None : string.Join(", ", layersOn.Select(l => l.Name)), L.Verdict_LayersTarget,
                risky.Count > 0 ? Rating.Poor : layersOn.Count > 0 ? Rating.Ok : Rating.Good,
                string.Format(L.Verdict_AdviceLayersCapture, string.Join(", ", risky.Select(l => l.Name))));
            // Windows Firewall: one rule that lets this folder's alvr_host.exe in; a moved folder or an old install leaves clutter
            var fw = Firewall.AnalyzeCached(Paths.Host);
            var fwClean = fw.State == FirewallState.Allowed && fw.Clutter == 0;
            add(L.Verdict_WindowsFirewall, fw.State == FirewallState.Allowed ? (fw.Clutter == 0 ? L.Verdict_FwAllowed : string.Format(L.Verdict_FwAllowedLeftover, fw.Clutter)) : fw.State == FirewallState.Blocked ? L.Verdict_FwBlocked : fw.State == FirewallState.Missing ? L.Verdict_FwNoRule : L.Verdict_FwCouldNotBeRead,
                L.Verdict_FwTarget,
                fwClean ? Rating.Good : fw.State == FirewallState.Allowed ? Rating.Ok : fw.State == FirewallState.Unknown ? Rating.Unknown : Rating.Poor,
                fw.Headline + L.Verdict_ReviewRulesBelow);
            add(L.Verdict_Gpu, string.IsNullOrEmpty(r.GpuName) ? "-" : r.GpuName, string.Format(L.Verdict_GpuTarget, r.Engines, r.VramMb / 1024.0), Rating.Unknown);
            var details = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true };
            details.Controls.Add(list); Ui.FitWidth(list, 790);
            Ui.FitColumns(list);
            if (!fwClean && fw.State != FirewallState.Unknown)
            {
                var fwReview = new Button { Text = L.Verdict_ReviewFirewallRules, AutoSize = true, Margin = new Padding(3, 6, 3, 6) };
                fwReview.Click += (s2, e2) => { using (var f = new FirewallForm()) f.ShowDialog(fwReview.FindForm()); };
                details.Controls.Add(fwReview);
            }
            if (layersOn.Count > 0)
            {
                var review = new Button { Text = L.Verdict_ReviewOpenXrLayers, AutoSize = true, Margin = new Padding(3, 6, 3, 6) };
                review.Click += (s2, e2) => { using (var f = new LayersForm()) f.ShowDialog(review.FindForm()); };
                details.Controls.Add(review);
            }
            var count = new Func<string, int>(v => list.Items.Cast<ListViewItem>().Count(x => x.Tag.ToString() == v));
            var verdict = count("Poor") > 0 ? L.Verdict_Limited : (count("Ok") > 0 ? L.Verdict_GoodOverall : (count("Good") > 0 ? L.Verdict_Excellent : L.Verdict_NotEnough));
            var vl = Ui.Line(verdict, Ui.Big);
            vl.ForeColor = count("Poor") > 0 ? Color.Firebrick : count("Ok") > 0 ? Color.DarkOrange : Color.SeaGreen;
            p.Controls.Add(vl);
            // (until 2.0 a line here said the link carried far more than the stream needs: the network test now stops at what the proposal can use, so it no longer measures the spare)
            foreach (var a in bad.Distinct()) p.Controls.Add(Ui.Line("\u2022 " + a));
            details.Controls.Add(Ui.Line(string.Format(L.Verdict_NetworkAdviceFor, prof.Label, prof.WifiAdvice)));
            // suggestions from docs/PERFORMANCE_KNOBS.md: this run's measurements, and the logs when there are any
            try
            {
                var settings = new AppSettings();
                var facts = LogFacts.Read(Paths.Logs, Games.Dir);
                p.Controls.Add(Advice.Panel(Advice.From(r, hs, ctxFps, settings.Debug, facts, () => AppSettings.Update(st => st.Debug = false)), 3));
            }
            catch (Exception e) { Log.Write("WARN", "suggestions: " + e.Message); }
            var note = Ui.Line(L.Verdict_TargetsNote);
            note.ForeColor = Color.DimGray;
            details.Controls.Add(note);
            p.Controls.Add(Ui.Expander(L.Verdict_DetailsEveryMeasurement, details));
            return p;
        }
    }
}
