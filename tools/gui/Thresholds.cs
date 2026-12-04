// Every limit the windows judge a measurement against, in one place. Three sets for three purposes, and they are not meant to agree with each other:
//   GuardLimits     the VR guard (VrGuard.cs, the streamer window's footer after every game): is this run broken enough to tell the user, as a warning or an alert?
//                   Benchmarked by the owner on field sessions (2026-12-01, docs/PLAN_VR_GUARD.md section 3): the references are in the comments.
//   WizardTargets   the setup wizard's verdict (Verdict.cs, WizardModel.cs: Targets, Reference, Proposal; the scene test of TestRunner.cs): how a test result rates
//                   (Good / Ok / Poor) against rules of thumb, and what the proposal is sized from.
//   AdviceLimits    the suggestions of the wizard's results page and of Check my setup (Advice.cs, docs/PERFORMANCE_KNOBS.md): is a knob worth proposing, from the
//                   tests, the newest debug session and the last session of the recent games.
// The guard and the suggestions overlap on one question (a game below its rate, or a headset repeating frames: frame generation, its rate, the link); they look at
// different records in different windows with different limits, on purpose: the guard judges one run where it happened, the suggestions a setup.
namespace AirFrameXR
{
    public static class GuardLimits
    {
        // Provisional thresholds (docs/PLAN_VR_GUARD.md section 3), relative to the display period where it applies; to calibrate on the owner's sessions,
        // the testers' and the lab (the plan's M2). Their references are in the comments.
        /// The per-axis scale of a stream whose encode time p95 must come down to `okShare` of the frame's budget, the encode time taken as proportional to the
        /// encoded pixels (owner 2026-12-03, docs/PLAN_VR_GUARD.md 10.4: no law more complex than that; a proposal that falls short is followed by another after the
        /// next session). One function for the wizard's proposal and the VR guard's, so the two cannot drift apart. Above 1 when the encoder has room.
        public static double EncodeAxisScale(double okShare, double budgetMs, double p95Ms) => System.Math.Sqrt(okShare * budgetMs / p95Ms);
        /// a run shorter than this is not judged (warm-up, a menu, a crash)
        public const double MinSeconds = 60;
        /// the game below this share of its target: the display rate, or its half / third with frame generation
        public const double GameBelowTarget = 0.90;
        /// a game WITHOUT frame generation is a finding only below this average (owner 2026-12-03, plan 10.0: SWGR at 80 fps and 100 Hz without generation is the
        /// recommended setup, not a fault), or below GameBelowTarget x the display rate where that is lower (a 72 Hz Quest). Between it and the display rate: nothing
        public const double NoGenGameFps = 70;
        /// the encoder's mailbox: pictures replaced there while the encoder was still busy, as a share of the display periods, from which the encoder finding names
        /// the loss and is judged before frame generation (plan 9.1; provisional: the Discord case read 25 %, healthy runs to be read from the first ledgers)
        public const double OverrunShare = 0.05;
        /// frame generation: the stream below this share of the display rate while the game holds its target (lab: RTX 5090 0.99-1.00; RTX 3080 Ti with
        /// neural 0.66-0.90, with edge 1.00)
        public const double StreamBelowRate = 0.95;
        /// the encoder: encode p95 above this many display periods (the Enshrouded tester: about 11 ms at a 10 ms period; 3080 Ti with neural: 20-35 ms)
        public const double EncodeP95Periods = 1.0;
        /// the headset repeating more than this share of its display periods in a typical window while the stream is full
        public const double HeadsetRepeatedTyp = 0.10;
        /// boundaries skipped for want of a tracking sample (owner's sessions 0.5-0.9 %, kt 21-47 %)
        public const double TrackingSkipped = 0.05;
        // Two levels (owner 2026-12-01: not the alert all the time): a warning (the footer, dark orange) and an alert (the footer, red, and a Windows notification
        // when the streamer window is not in view). Alerts: a streamer-side cause with the stream below `AlertStreamShare` of the display rate, tracking drop-outs
        // above `AlertTrackingSkipped`, Smooth Motion, the network part above `NetworkAlertMs` or spikes above `SpikeAlertMs`. Everything else is a warning (a
        // game below its own target is the game's choice; a high total latency is felt but not broken).
        public const double AlertStreamShare = 0.80;
        public const double AlertTrackingSkipped = 0.10;
        // Latency (ALVR's total, from the head pose the headset sent to the picture it shows, a median on a 10 ms grid, and its parts), in ms: what a user feels
        // does not scale with the display rate. Benchmarks in docs/PLAN_VR_GUARD.md section 3 (the owner's 24 field sessions, the web).
        /// the total: owner 57-67 ms healthy; 75-100 ms is where users start to complain. Raised from 75 to 85 (owner, 2026-12-01 evening: Mortal Shell 2 read 77 with
        /// the encode part at 4.6 and the network at 7 ms, all of it the game's own time: a warning there should not trip on a healthy stream)
        public const double LatencyMs = 85;
        /// the encode part (ALVR's: the encoder plus the frame's wait for its display slot): owner 2.8-7.4 ms; "below 10 ms" (owner)
        public const double EncodeMs = 10;
        /// the network part (ALVR's: a whole frame's time across the link, so it grows with the bitrate): owner 5.9-8.2 ms at 200-280 Mbps; 1-4 ms on a good link at
        /// lower bitrates (the web). A warning above 20 ms, an alert above 30 (owner, 2026-12-01: the network is where the streamer has the least control, some users
        /// simply have a bad Wi-Fi; not measured between 10 and 20 ms, only Hellraiser 10.1 with other problems). Wi-Fi saturation shows as spikes first.
        public const double NetworkWarnMs = 20, NetworkAlertMs = 30;
        /// spikes: p95 more than this above the median, a warning / an alert (owner 0-10 ms; SWGR +15-20, Hellraiser at 41 % repeats +22, the Enshrouded tester
        /// about +90)
        public const double SpikeWarnMs = 15, SpikeAlertMs = 30;
        /// the headset's decode: Vision Pro, owner 3.9-7.0 ms, the Enshrouded tester at its limit 11+; a Quest decodes slower as a matter of course (12-15 ms with
        /// HEVC / AV1 is usual for Virtual Desktop users; no field data from our Quest client yet)
        public const double DecodeMs = 10;
        public const double DecodeMsQuest = 15;
        /// the network part the guard's bitrate aims at when the part is over its limit (a frame's network time scales with its bits)
        public const double NetworkTargetMs = 15;
        /// stutter in the heavy parts: the headset repeating more than this share of its display periods in the worst tenth of the run's 10-second windows while
        /// the typical window is fine (owner's healthy sessions 1.2-5.8 %; Silas 30.7, SWGR 13.0, Mortal Shell 49.9), over at least `StutterMinWindows` windows
        /// (a lab run of 4 windows reads 14.8 % on noise)
        public const double StutterP90 = 0.10;
        public const int StutterMinWindows = 10;
    }

    public static class WizardTargets
    {
        /// bitrate, in bits per encoded pixel per frame: forum guidance of about 200 Mbps for 2 x 4K at 90 Hz (and ALVR's own 100-150 Mbps HEVC for a Quest-class
        /// stream) both come to about 0.13; 0.18 is the comfortable value. Foveated encoding is measured on the encoded size (what is sent).
        public const double MinBpp = 0.13, GoodBpp = 0.18;
        /// the encoder's p95 per frame, in ms: 5-10 ms is the usual budget
        public const double EncodeGoodMs = 6, EncodeOkMs = 10;
        /// ALVR's network part, in ms: about 10
        public const double NetworkGoodMs = 10, NetworkOkMs = 20;
        /// the headset's decode, in ms: 5-8 at high bitrates
        public const double DecodeGoodMs = 8, DecodeOkMs = 14;
        /// ALVR's total latency, in ms
        public const double LatencyGoodMs = 50, LatencyOkMs = 80;
        /// the rules bench\reference.json may override (Reference.Get; these are the defaults): the encoder's p95 as a share of the frame time, packets lost
        /// per second, frames shown as a share of the refresh rate
        public const double EncodeGoodShare = 0.70, EncodeOkShare = 0.90, LossOkPerS = 1.0, FpsGoodShare = 0.97, FpsOkShare = 0.90;
        /// packets lost per second that still count as none
        public const double LossGoodPerS = 0.01;
        /// the scene test: head samples per second as a share of the refresh rate, and the turn (degrees) or the move (cm) that shows the scene saw the head
        public const double HeadSampleShare = 0.8, HeadTurnDeg = 5, HeadMoveCm = 3;
        /// frames that carry the previous frame's head sample, in % of the frames: good below, acceptable below
        public const double SameSampleGoodPct = 5, SameSampleOkPct = 15;
        /// the scene test's 30 s with frame generation x2: the stream holds this share of the refresh rate (the wizard writes the edge synthesis otherwise)
        public const double FrameGenHoldsShare = 0.95;
        /// split encoding counts as engaged from this many strips per frame on two or more engines
        public const double SplitEngagedStrips = 1.5;
    }

    public static class AdviceLimits
    {
        /// the encoder's p95 as a share of the display period: a hint from, a warning from (the generator needs 1-3 ms per output on top)
        public const double EncodeHintShare = 0.5, EncodeWarnShare = 0.7;
        /// tracking gaps (p95, ms) above which the tracking arrives in bursts; the share of gaps over 15 ms in the logs that says the same; head samples per
        /// second below this share of the refresh rate
        public const double TrackGapP95Ms = 15, TrackBurstShare = 0.05, HeadSampleShare = 0.8;
        /// frames that carry the previous frame's head sample, in % of the frames
        public const double SameSamplePct = 5;
        /// the GPU in a low power state while streaming: at least this many samples, the video clock below (MHz), the GPU less busy than (%)
        public const int GpuMinSamples = 5;
        public const double GpuVideoClockMhz = 900, GpuBusyPct = 30;
        /// the last session of a game: it ran below this share of the display rate, the headset repeated more than / the streamer re-sent at least this % (the
        /// guard's own limits for the same symptoms are GuardLimits.GameBelowTarget and HeadsetRepeatedTyp: 0.90 and 10 %)
        public const double GameBelowRate = 0.9, RepeatedPct = 5;
        /// a debug-session window counts as the game streaming from this many fps (menus and idle are 30 fps green frames), and a session needs this many of them
        public const double StreamingWindowFps = 50;
        public const int MinWindows = 3;
    }
}
