// What the frame pipeline will do with the current settings, before a game runs: the stream's per-eye size (the "fit" keeps the pixel density the
// user chose over whatever box the headset declares), the game's render size (floor = the stream's density over the rectangle the game is told,
// ceiling = the stream's own eye size: 1.4-foundation E4 removed the reference ceiling above it), the encoded frame (ALVR's foveated layout, the exact maths of FFR.cpp), where the
// foveation's full-density band sits in degrees, the NVENC strips to expect (the split rules of the Video Codec SDK guide, section 8.14) and the
// warnings to show. A port of harness/fov_stream_geometry.py `model()`; harness/pipeline_model_check.py compares the two over a grid.
// Pure maths: the only file access is in FromSettings. docs/FOV_PIPELINE_OPTIM.md section 2b.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Linq;

namespace AirFrameXR
{
    public static class PipelineModel
    {
        public const int MaxEyeWidth = 4096, MaxEyeHeight = 8192;   // what NVENC takes: 8192 across side by side, 8192 high (Nvenc.CheckEye says the same)
        public const int SplitMinRowsHevc = 2112, SplitMinRowsAv1 = 2048;

        public class Inputs
        {
            /// the box the headset declares, tangents per edge (outer, inner, upper, lower), the two eyes averaged (AppSettings.ReadClientFov)
            public double[] Declared;
            /// the rectangle the game is told (the override's tangents), null = the declared box
            public double[] Rect;
            /// the stream's per-eye size in the session (openvr_config.eye_resolution_*)
            public int[] Eye;
            /// the density reference: the eye size the user chose and the box the headset declared then (video.stream_reference_eye / _fov); null = none saved
            public int[] ReferenceEye;
            public double[] ReferenceFov;
            /// video.stream_fit_window: size the stream from the reference density over the declared box
            public bool Fit;
            /// the render quality slider 0..1
            public double Quality;
            public bool Foveated = true;
            /// centre size x, y, centre shift x, y, edge ratio x, y (session foveated_encoding.content)
            public double[] Geometry = { 0.45, 0.4, 0.4, 0.1, 4.0, 5.0 };
            /// NVENC split mode: 0 auto, 1 auto-forced, 2 / 3 / 4 strips, 15 off
            public int SplitMode = 3;
            public int Preset = 3;
            public string Tuning = "ll";
            /// the GPU's NVENC engine count; -1 = not known yet
            public int Engines = -1;
        }

        public class Result
        {
            public int[] FitEye, Floor, Ceiling, Game, Frame, Encoded;
            public double[] Rect;
            public bool Foveated;
            /// the full-density band in degrees: x = outer (negative) .. inner, y = down (negative) .. up; null without foveation
            public double[] BandX, BandY;
            /// centre size x, y, shift x, y that keep the reference frame's band on this frame; null without a fit reference or foveation
            public double[] Reanchored;
            /// strips NVENC is expected to use (0 = engines unknown) and why
            public int Strips; public string StripsWhy = "";
            public List<string> Warnings = new List<string>();
            public List<string> Info = new List<string>();
        }

        /// ALVR floors an Absolute size to 32 (server_core connection.rs align32)
        public static int Align32Floor(double v) => (int)Math.Floor(v / 32.0) * 32;

        /// ovrshim/render_size.h EvenAtLeast64 (std::lround: half away from zero)
        public static int EvenAtLeast64(double v) => Math.Max(64, ((int)Math.Round(v, MidpointRounding.AwayFromZero) + 1) / 2 * 2);

        /// ovrshim/render_size.h GameRenderSize: quality 0 = the floor, 1 = the ceiling, even and at least 64
        public static int[] GameRenderSize(double[] floor, double[] ceiling, double q)
        {
            q = Math.Max(0, Math.Min(1, q));
            return new[] { EvenAtLeast64(floor[0] + (ceiling[0] - floor[0]) * q), EvenAtLeast64(floor[1] + (ceiling[1] - floor[1]) * q) };
        }

        /// ALVR's FFR.cpp CalculateFoveationVars, float arithmetic where the C++ uses float (the rounding decides whether the optimized size lands on a
        /// multiple of 32 or one step above it): optimized eye width / height (aligned to 32), the aligned centre size and shift.
        public static void FfrVars(int eyeW, int eyeH, double csX, double csY, double shX, double shY, double erX, double erY,
                                   out int optW, out int optH, out float centerX, out float centerY, out float shiftX, out float shiftY)
        {
            float tw = eyeW, th = eyeH;
            float cx = (float)csX, cy = (float)csY, sx = (float)shX, sy = (float)shY, rx = (float)erX, ry = (float)erY;
            float ex = (float)(tw - (float)(cx * tw)), ey = (float)(th - (float)(cy * th));
            float cxa = (float)(1.0 - Math.Ceiling((double)ex / ((double)rx * 2.0)) * ((double)rx * 2.0) / (double)tw);
            float cya = (float)(1.0 - Math.Ceiling((double)ey / ((double)ry * 2.0)) * ((double)ry * 2.0) / (double)th);
            float exa = (float)(tw - (float)(cxa * tw)), eya = (float)(th - (float)(cya * th));
            float sxa = (float)(Math.Ceiling((double)(float)(sx * exa) / ((double)rx * 2.0)) * ((double)rx * 2.0) / (double)exa);
            float sya = (float)(Math.Ceiling((double)(float)(sy * eya) / ((double)ry * 2.0)) * ((double)ry * 2.0) / (double)eya);
            float fsx = (float)((double)cxa + (1.0 - (double)cxa) / (double)rx);
            float fsy = (float)((double)cya + (1.0 - (double)cya) / (double)ry);
            float ow = (float)(fsx * tw), oh = (float)(fsy * th);
            optW = (int)Math.Ceiling((double)(float)(ow / 32f)) * 32;
            optH = (int)Math.Ceiling((double)(float)(oh / 32f)) * 32;
            centerX = cxa; centerY = cya; shiftX = sxa; shiftY = sya;
        }

        /// the full-density band of ALVR's compress shader in source eye uv (0 = the outer edge): [start, start + cs]
        public static double[] BandSource(double cs, double sh) { var start = (1.0 - cs) * (1.0 + sh) / 2.0; return new[] { start, start + cs }; }

        /// centre size and shift for a wanted band [start, start + width]
        public static double[] BandParams(double start, double width)
        {
            // a band as wide as the frame has no room to shift: the formula divides 0 by 0 there (a NaN reached session.json once and the host refused to start)
            if (!(width < 1.0 - 1e-9)) return new[] { Math.Min(1.0, Math.Max(0.0, width)), 0.0 };
            return new[] { width, 2.0 * start / (1.0 - width) - 1.0 };
        }

        /// strips NVENC is expected to encode for a frame of this height (SDK 13.0 guide 8.14), and why
        public static int SplitStrips(int height, int mode, int engines, int preset, string tuning, string codec, out string why)
        {
            if (engines < 2) { why = "one NVENC engine: no split"; return 1; }
            if (mode == 15) { why = "split mode off"; return 1; }
            if (mode == 2 || mode == 3 || mode == 4)
            {
                var n = Math.Min(mode, engines);
                why = $"forced {mode}-strip mode" + (n < mode ? $" capped by {engines} engines" : "");
                return n;
            }
            if (mode == 1) { why = "auto-forced: the driver chooses the strip count"; return Math.Min(engines, 3); }
            var min = codec == "av1" ? SplitMinRowsAv1 : SplitMinRowsHevc;
            if (height < min) { why = $"auto mode splits only frames at least {min} high ({codec.ToUpperInvariant()}); this one is {height}"; return 1; }
            if ((tuning == "hq" && preset > 2) || ((tuning == "ll" || tuning == "ull") && preset > 4)) { why = $"auto mode does not split with P{preset} {tuning}: P1-P2 high quality or P1-P4 low latency only"; return 1; }
            why = "auto mode: height and preset allow it, the driver chooses the strip count";
            return Math.Min(engines, 3);
        }

        static double Deg(double t) => Math.Atan(t) * 180.0 / Math.PI;
        static double R1(double v) => Math.Round(v, 1, MidpointRounding.AwayFromZero);

        /// the stream's per-eye size the fit gives over `declared` at the reference density (floored to 32, not capped)
        public static int[] FitEye(int[] referenceEye, double[] referenceFov, double[] declared)
        {
            double fw = referenceFov[0] + referenceFov[1], fh = referenceFov[2] + referenceFov[3];
            // the ratio first, plus a hair, so the same box gives back the same size (3200 x 1.66 / 1.66 lands under 3200 in floating point); the oracle does the same
            return new[] { Align32Floor(referenceEye[0] * ((declared[0] + declared[1]) / fw) + 1e-6), Align32Floor(referenceEye[1] * ((declared[2] + declared[3]) / fh) + 1e-6) };
        }

        public static Result Compute(Inputs i)
        {
            var r = new Result();
            var d = i.Declared;
            double[] dspan = { d[0] + d[1], d[2] + d[3] };
            var rect = (i.Rect ?? d).Select((v, k) => Math.Min(v, d[k])).ToArray();
            double[] rspan = { rect[0] + rect[1], rect[2] + rect[3] };
            r.Rect = rect;
            bool useFit = i.Fit && i.ReferenceEye != null && i.ReferenceFov != null;
            int[] fitEye;
            if (useFit)
            {
                var raw = FitEye(i.ReferenceEye, i.ReferenceFov, d);
                if (raw[0] > MaxEyeWidth || raw[1] > MaxEyeHeight)
                    r.Warnings.Add($"The stream's {raw[0]} x {raw[1]} per eye exceeds what NVENC encodes ({2 * MaxEyeWidth} across side by side, {MaxEyeHeight} high): capped.");
                fitEye = new[] { Math.Min(raw[0], MaxEyeWidth), Math.Min(raw[1], MaxEyeHeight) };
            }
            else
            {
                fitEye = new[] { i.Eye[0], i.Eye[1] };
                if (fitEye[0] > MaxEyeWidth || fitEye[1] > MaxEyeHeight)
                    r.Warnings.Add($"The stream's {fitEye[0]} x {fitEye[1]} per eye exceeds what NVENC encodes ({2 * MaxEyeWidth} across side by side, {MaxEyeHeight} high).");
            }
            double wr = rspan[0] / dspan[0], hr = rspan[1] / dspan[1];
            double[] floor = { fitEye[0] * wr, fitEye[1] * hr };
            double[] ceiling = { fitEye[0], fitEye[1] };   // the engine's ceiling is the stream's eye size (1.4-foundation E4: IPC renderCeiling is gone)
            r.FitEye = fitEye;
            r.Floor = new[] { EvenAtLeast64(floor[0]), EvenAtLeast64(floor[1]) };
            r.Ceiling = new[] { (int)ceiling[0], (int)ceiling[1] };
            r.Game = GameRenderSize(floor, ceiling, i.Quality);
            r.Frame = new[] { 2 * fitEye[0], fitEye[1] };
            r.Foveated = i.Foveated;
            var g = i.Geometry;
            if (i.Foveated)
            {
                FfrVars(fitEye[0], fitEye[1], g[0], g[1], g[2], g[3], g[4], g[5], out var ow, out var oh, out var cxa, out var cya, out var sxa, out var sya);
                r.Encoded = new[] { 2 * ow, oh };
                var bx = BandSource(cxa, sxa); var by = BandSource(cya, sya);
                r.BandX = new[] { R1(Deg(-d[0] + bx[0] * dspan[0])), R1(Deg(-d[0] + bx[1] * dspan[0])) };
                r.BandY = new[] { R1(Deg(d[2] - by[1] * dspan[1])), R1(Deg(d[2] - by[0] * dspan[1])) };
                if (useFit)
                {
                    var f = i.ReferenceFov; double[] fspan = { f[0] + f[1], f[2] + f[3] };
                    FfrVars(i.ReferenceEye[0], i.ReferenceEye[1], g[0], g[1], g[2], g[3], g[4], g[5], out _, out _, out var rcx, out var rcy, out var rsx, out var rsy);
                    var rbx = BandSource(rcx, rsx); var rby = BandSource(rcy, rsy);
                    double[] tx = { -f[0] + rbx[0] * fspan[0], -f[0] + rbx[1] * fspan[0] };          // tan, outer .. inner
                    double[] ty = { f[2] - rby[0] * fspan[1], f[2] - rby[1] * fspan[1] };           // tan, up .. down
                    double ux0 = Math.Max(0.0, (tx[0] + d[0]) / dspan[0]), ux1 = Math.Min(1.0, (tx[1] + d[0]) / dspan[0]);
                    double uy0 = Math.Max(0.0, (d[2] - ty[0]) / dspan[1]), uy1 = Math.Min(1.0, (d[2] - ty[1]) / dspan[1]);
                    var px = BandParams(ux0, ux1 - ux0); var py = BandParams(uy0, uy1 - uy0);
                    r.Reanchored = new[] { Math.Round(px[0], 3), Math.Round(py[0], 3), Math.Round(px[1], 3), Math.Round(py[1], 3) };
                }
            }
            else r.Encoded = new[] { 2 * fitEye[0], fitEye[1] };
            if (i.Engines < 0)
            {
                r.Strips = 0; r.StripsWhy = "the GPU's NVENC engine count is not known yet";
                r.Info.Add("The GPU's NVENC engine count is not known yet: run the streamer once.");
            }
            else
            {
                r.Strips = SplitStrips(r.Encoded[1], i.SplitMode, i.Engines, i.Preset, i.Tuning ?? "ll", "hevc", out var why);
                r.StripsWhy = why;
                if (i.Engines >= 2 && r.Strips < Math.Min(i.Engines, 3))
                    r.Warnings.Add($"Split encoding: {r.Strips} strip(s) expected ({why}). A forced mode splits at any size.");
            }
            if (i.Quality > 0 && r.Game[0] == r.Floor[0] && r.Game[1] == r.Floor[1] && ceiling[0] <= floor[0] + 1e-9 && ceiling[1] <= floor[1] + 1e-9)
                r.Warnings.Add("The render quality slider has no room: the game's size and its ceiling are the same (set a larger resolution).");
            return r;
        }

        /// One line for the Advanced window and the logs: "Game renders W x H per eye -> frame ... -> encoded ... -> N NVENC strip(s) (why)".
        public static string Summary(Result r)
        {
            string X(int[] v) => v == null ? "-" : v[0] + " × " + v[1];
            var strips = r.Strips > 0 ? $"{r.Strips} NVENC strip{(r.Strips > 1 ? "s" : "")} ({r.StripsWhy})" : "NVENC strips: " + r.StripsWhy;
            return $"Game renders {X(r.Game)} per eye -> frame {X(r.Frame)} -> encoded {X(r.Encoded)} ({(r.Foveated ? "foveated" : "full frame")}) -> {strips}.";
        }

        public static string BandText(Result r)
        {
            if (!r.Foveated || r.BandX == null) return "";
            var c = CultureInfo.InvariantCulture;
            return $"Foveation keeps full detail from {Math.Abs(r.BandX[0]).ToString("0.0", c)}° outward to {r.BandX[1].ToString("0.0", c)}° toward the nose, and from {Math.Abs(r.BandY[0]).ToString("0.0", c)}° down to {r.BandY[1].ToString("0.0", c)}° up; the rest of the frame is compressed.";
        }

        // ---- foveation from Apple's rate map (docs/PICTURE_EDGES_DESIGN.md section 5b, step D) --------------------------------------------------
        // A port of harness/fov_stream_geometry.py (load_ratemap .. density_eye); harness/ratemap_check.py compares the two. Settings only: the result goes to session.json
        // (ApplyGeometry) through the foveation parameters the host already reads. Nothing calls ApplyGeometry yet: the A/B of the zero-loss geometry on the 5090 decides.

        /// Apple's rasterization rate map: the panel's frustum P (outer, inner, upper, lower tangents), the full-rate density in px per tangent unit per axis, and one table
        /// per axis of [degrees from the eye's axis, rate] (x: negative = outer; y: negative = down).
        public class RateMap { public double[] P, Density; public double[][] X, Y; /** the profile's recommended eye size (stream.eye_resolution): what the stock app renders, the default reference of the render choice */ public int[] RecommendedEye; /** the profile's quality reference: bits per encoded pixel the stream is sized for (0 = none: the size stays the user's) */ public double Bpp; }

        public static class RateMapFoveation
        {
            /// STEP 0 SWITCH (docs/PICTURE_EDGES_DESIGN.md section 11): true = the client declares the frustum upside down, so the vertical table is read mirrored (up becomes down).
            /// Default false = the documented orientation (50 up / 45 down). Settled by the client's `[proj]` log line; this is the only place the vertical orientation lives.
            public static bool VerticalFlipped = false;

            static double[][] Table(object o) => ((object[])o).Select(r => ((object[])r).Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray()).ToArray();

            /// the headset profile's `ratemap` block (profiles/apple-vision-pro.profile.json); null when absent
            public static RateMap FromProfile(Dictionary<string, object> profile)
            {
                if (profile == null || !profile.TryGetValue("ratemap", out var ro) || !(ro is Dictionary<string, object> rm)) return null;
                var p = ((object[])rm["frustum_tan"]).Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray();
                var lp = ((object[])rm["logical_px"]).Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray();
                double bpp = profile.TryGetValue("stream_budget", out var sb) && sb is Dictionary<string, object> sbd && sbd.ContainsKey("reference_bits_per_pixel") ? Convert.ToDouble(sbd["reference_bits_per_pixel"], CultureInfo.InvariantCulture) : 0;
                int[] rec = null;
                if (profile.TryGetValue("stream", out var so) && so is Dictionary<string, object> sd && sd.TryGetValue("eye_resolution", out var eo) && eo is object[] ea && ea.Length >= 2) rec = new[] { (int)Convert.ToDouble(ea[0], CultureInfo.InvariantCulture), (int)Convert.ToDouble(ea[1], CultureInfo.InvariantCulture) };
                return new RateMap { P = p, Density = new[] { lp[0] / (p[0] + p[1]), lp[1] / (p[2] + p[3]) }, X = Table(rm["x"]), Y = Table(rm["y"]), Bpp = bpp, RecommendedEye = rec };
            }

            public static RateMap Load(string path) { try { return FromProfile(Json.Load(path)); } catch { return null; } }

            /// the rate at `d` degrees: linear between samples, the end value beyond them (never zero)
            public static double RateAt(double[][] tbl, double d)
            {
                if (d <= tbl[0][0]) return tbl[0][1];
                if (d >= tbl[tbl.Length - 1][0]) return tbl[tbl.Length - 1][1];
                for (int k = 0; k + 1 < tbl.Length; k++)
                    if (tbl[k][0] <= d && d <= tbl[k + 1][0]) return tbl[k][1] + (tbl[k + 1][1] - tbl[k][1]) * (d - tbl[k][0]) / (tbl[k + 1][0] - tbl[k][0]);
                return tbl[tbl.Length - 1][1];
            }

            /// the rate on an axis (0 = x, 1 = y) at `d` degrees, with the step-0 switch applied to the vertical one
            public static double Rate(RateMap rm, int axis, double d) => axis == 0 ? RateAt(rm.X, d) : RateAt(rm.Y, VerticalFlipped ? -d : d);

            /// ALVR's compress shader, output -> source mapping of one axis (harness/lib.py _fov_f)
            public static double FovF(double e, double cs, double sh, double er)
            {
                double c0 = (1.0 - cs) / 2.0, c1 = (er - 1.0) * c0 * (sh + 1.0) / er, c2 = (er - 1.0) * cs + 1.0;
                double lo = c0 * (sh + 1.0) / c2, hi = c0 * (sh - 1.0) / c2 + 1.0, center = e * c2 / er + c1;
                double d2 = e * c2, d3 = (e - 1.0) * c2 + 1.0;
                if (e < lo) { var g1 = e / lo; return g1 * center + (1.0 - g1) * d2; }
                if (e > hi) { var g2 = (1.0 - e) / (1.0 - hi); return g2 * center + (1.0 - g2) * d3; }
                return center;
            }

            static double AxisDeg(double s, double loT, double hiT, int axis) => Deg(axis == 0 ? -loT + s * (loT + hiT) : hiT - s * (loT + hiT));

            /// worst over-compression on one axis (r / max(1, m / rate)); cs, sh are ALVR's aligned values. loT / hiT: x outer / inner, y down / up tangents
            public static double AxisLoss(double cs, double sh, double er, double loT, double hiT, int axis, RateMap rm, double m, int n, out double atDeg, out double rAt, out double allowAt, double[] freeDeg = null)
            {
                double fs = cs + (1.0 - cs) / er;
                var es = new double[n]; var src = new double[n];
                for (int i = 0; i < n; i++) { es[i] = i / (double)(n - 1); src[i] = FovF(es[i], cs, sh, er); }
                double worst = 0; atDeg = 0; rAt = 0; allowAt = 0;
                for (int i = 0; i < n; i++)
                {
                    int a = Math.Max(0, i - 1), b = Math.Min(n - 1, i + 1);
                    double r = (src[b] - src[a]) / (es[b] - es[a]) / fs;
                    double d = AxisDeg(src[i], loT, hiT, axis);
                    double allow = Math.Max(1.0, m / Math.Max(1e-6, Rate(rm, axis, d)));
                    if (freeDeg != null && (d < freeDeg[0] || d > freeDeg[1])) allow = 1e9;   // outside the restriction window the game draws nothing: any compression is free
                    if (r / allow > worst) { worst = r / allow; atDeg = Math.Round(d, 1); rAt = Math.Round(r, 2); allowAt = Math.Round(allow, 2); }
                }
                return worst;
            }

            /// the interval where rate >= contour, clipped to the view, in source eye uv (x from the outer edge, y from the top)
            static void BandUv(double[] view, int axis, RateMap rm, double contour, out double u0, out double u1, out double d0, out double d1)
            {
                double loT = axis == 0 ? view[0] : view[3], hiT = axis == 0 ? view[1] : view[2];
                double loD = -Deg(loT), hiD = Deg(hiT);
                double first = double.NaN, last = double.NaN, near = 0, nearAbs = double.MaxValue;
                for (int i = 0; i <= 2000; i++)
                {
                    double d = loD + (hiD - loD) * i / 2000;
                    if (Math.Abs(d) < nearAbs) { nearAbs = Math.Abs(d); near = d; }
                    if (Rate(rm, axis, d) >= contour) { if (double.IsNaN(first)) first = d; last = d; }
                }
                if (double.IsNaN(first)) { first = last = near; }
                double a = Math.Tan(first * Math.PI / 180.0), b = Math.Tan(last * Math.PI / 180.0), span = loT + hiT;
                d0 = first; d1 = last;
                if (axis == 0) { u0 = (a + loT) / span; u1 = (b + loT) / span; }
                else { u0 = (hiT - b) / span; u1 = (hiT - a) / span; }
            }

            /// rules 1-2 of section 5b: band = rate >= contour clipped to the view, er = (1 / rate at the edge that allows more + 1) / 2 in [1, 10]
            /// (cs x, cs y, shift x, shift y, edge ratio x, edge ratio y)
            public static double[] RuleGeometry(double[] view, RateMap rm, double contour = 0.5)
            {
                var o = new double[6];
                for (int axis = 0; axis < 2; axis++)
                {
                    BandUv(view, axis, rm, contour, out var u0, out var u1, out _, out _);
                    var bp = BandParams(u0, u1 - u0);
                    double loT = axis == 0 ? view[0] : view[3], hiT = axis == 0 ? view[1] : view[2];
                    double edge = Math.Max(Rate(rm, axis, -Deg(loT)), Rate(rm, axis, Deg(hiT)));
                    o[axis] = bp[0]; o[2 + axis] = bp[1]; o[4 + axis] = Math.Min(10.0, Math.Max(1.0, (1.0 / edge + 1.0) / 2.0));
                }
                return o;
            }

            static double Worst(double size, double cs, double sh, double er, double loT, double hiT, int axis, RateMap rm, double m, out int opt, double[] freeDeg = null)
            {
                FfrVars((int)size, (int)size, cs, cs, sh, sh, er, er, out var ow, out _, out var cx, out _, out var sx, out _);
                opt = ow;
                return AxisLoss(cx, sx, er, loT, hiT, axis, rm, m, 801, out _, out _, out _, freeDeg);
            }

            /// rule 3 of section 5b, exact: per axis, over band contours 0.30 .. 0.95, the largest er (bisection) whose worst over-compression after ALVR's alignment is <= 1,
            /// keeping the contour with the fewest encoded pixels on that axis. eye = the per-eye stream size; returns cs x, cs y, shift x, shift y, er x, er y
            public static double[] ZeroLoss(double[] view, int[] eye, RateMap rm, double m = 1.0)
            {
                var best = new double[2][];
                for (int axis = 0; axis < 2; axis++)
                {
                    double loT = axis == 0 ? view[0] : view[3], hiT = axis == 0 ? view[1] : view[2];
                    double size = eye[axis];
                    double[] cand = null; int candPx = 0;
                    for (int k = 30; k < 96; k += 5)
                    {
                        BandUv(view, axis, rm, k / 100.0, out var u0, out var u1, out _, out _);
                        var bp = BandParams(u0, u1 - u0);
                        double cs = bp[0], sh = bp[1];
                        if (Worst(size, cs, sh, 1.0, loT, hiT, axis, rm, m, out _) > 1.0 + 1e-6) continue;
                        double a = 1.0, b = 10.0;
                        if (Worst(size, cs, sh, b, loT, hiT, axis, rm, m, out _) <= 1.0 + 1e-6) a = b;
                        else for (int it = 0; it < 22; it++) { double mid = (a + b) / 2; if (Worst(size, cs, sh, mid, loT, hiT, axis, rm, m, out _) <= 1.0 + 1e-6) a = mid; else b = mid; }
                        Worst(size, cs, sh, a, loT, hiT, axis, rm, m, out var px);
                        if (cand == null || px < candPx) { cand = new[] { cs, sh, a }; candPx = px; }
                    }
                    best[axis] = cand ?? new[] { 0.45, 0.0, 1.0 };   // nothing under the map even without compression: cannot happen with a map <= 1 everywhere, kept safe
                }
                return new[] { best[0][0], best[1][0], best[0][1], best[1][1], best[0][2], best[1][2] };
            }

            /// The share of Apple's loss the foveation may add (AirFrameXR 1.3.5, owner 2026-11-07): the zero-loss geometry compressed each angle exactly as much as Apple's map already
            /// loses there, and on a headset that showed as soft, over-compressed edges (the decoder's own softening comes on top). The compression allowed is max(1, Margin / rate).
            public const double Margin = 0.6;
            /// ALVR's own defaults (center_size 0.45 x 0.40, edge_ratio 4 x 5): the foveation is always milder than these, whatever the map allows: a centre 10 % larger and an
            /// edge ratio 20 % lower at the most.
            public static readonly double[] AlvrCenter = { 0.45 * 1.1, 0.40 * 1.1 }, AlvrEdge = { 4.0 * 0.8, 5.0 * 0.8 };
            const double WindowMarginDeg = 2.0;

            /// The foveation the stream gets: the zero-loss geometry at `Margin`, never stronger than ALVR's defaults (a centre at least that large, an edge ratio at most that high),
            /// and, when a restriction window is on (outer, inner, upper, lower tangents), centred on that window: outside it (plus two degrees) the game draws nothing, so the edge
            /// may be compressed as far as the cap allows. (cs x, cs y, shift x, shift y, er x, er y)
            /// `insideFollowsMap` (docs/FOV_CONTRACT_PLAN.md phase 0, the Faster / Sharper stream sizes): with a window, the full-density band is chosen among Apple's map contours
            /// as without one, instead of the whole window at full density (which paid full density out to 50 degrees, where the map keeps 30 % or less); outside the window stays free.
            public static double[] Milder(double[] view, int[] eye, RateMap rm, double[] window = null, bool insideFollowsMap = false)
            {
                var o = new double[6];
                for (int axis = 0; axis < 2; axis++)
                {
                    double loT = axis == 0 ? view[0] : view[3], hiT = axis == 0 ? view[1] : view[2], span = loT + hiT, size = eye[axis];
                    double[] free = null; double[] best = null; int bestPx = 0;
                    var bands = new List<double[]>();
                    if (window != null)
                    {
                        double gLo = axis == 0 ? window[0] : window[3], gHi = axis == 0 ? window[1] : window[2];
                        gLo = Math.Min(loT, Math.Tan(Math.Atan(gLo) + WindowMarginDeg * Math.PI / 180)); gHi = Math.Min(hiT, Math.Tan(Math.Atan(gHi) + WindowMarginDeg * Math.PI / 180));
                        free = new[] { -Deg(gLo), Deg(gHi) };
                        if (insideFollowsMap) for (int k = 30; k < 96; k += 5) { BandUv(view, axis, rm, k / 100.0, out var a0, out var a1, out _, out _); bands.Add(new[] { a0, a1 }); }
                        else bands.Add(axis == 0 ? new[] { (loT - gLo) / span, (loT + gHi) / span } : new[] { (hiT - gHi) / span, (hiT + gLo) / span });
                    }
                    else for (int k = 30; k < 96; k += 5) { BandUv(view, axis, rm, k / 100.0, out var a0, out var a1, out _, out _); bands.Add(new[] { a0, a1 }); }
                    foreach (var b in bands)
                    {
                        double u0 = Math.Max(0, Math.Min(1, b[0])), u1 = Math.Max(0, Math.Min(1, b[1]));
                        if (u1 - u0 < AlvrCenter[axis])   // never a smaller centre than ALVR's default: widen the band around its middle, inside the frame
                        {
                            double mid = (u0 + u1) / 2, w = AlvrCenter[axis];
                            u0 = Math.Max(0, Math.Min(1 - w, mid - w / 2)); u1 = u0 + w;
                        }
                        var bp = BandParams(u0, u1 - u0);
                        double cs = bp[0], sh = bp[1];
                        if (Worst(size, cs, sh, 1.0, loT, hiT, axis, rm, Margin, out _, free) > 1.0 + 1e-6) continue;
                        double lo = 1.0, hi = AlvrEdge[axis];
                        double er;
                        if (Worst(size, cs, sh, hi, loT, hiT, axis, rm, Margin, out _, free) <= 1.0 + 1e-6) er = hi;
                        else { for (int it = 0; it < 22; it++) { double mid2 = (lo + hi) / 2; if (Worst(size, cs, sh, mid2, loT, hiT, axis, rm, Margin, out _, free) <= 1.0 + 1e-6) lo = mid2; else hi = mid2; } er = lo; }
                        Worst(size, cs, sh, er, loT, hiT, axis, rm, Margin, out var px, free);
                        if (best == null || px < bestPx) { best = new[] { cs, sh, er }; bestPx = px; }
                    }
                    best = best ?? new[] { AlvrCenter[axis], 0.0, 1.0 };
                    o[axis] = best[0]; o[2 + axis] = SafeShift(size, best[0], best[1], best[2]); o[4 + axis] = best[2];
                }
                return o;
            }

            /// ALVR's compress shader (CompressAxisAlignedPixelShader.hlsl) divides by (1 - hiBound) and by loBound, with hiBound = c0 (shift - 1) / c2 + 1 and loBound = c0 (shift + 1) / c2
            /// over the numbers FFR.cpp aligns (float32). A centre that touches a frame edge asks for a shift of +-1, and the alignment rounds it to exactly +-1 (or within a float's last
            /// digit of it): hiBound is then exactly 1 (loBound 0), the division gives infinity, every uv is NaN and the headset shows black or garbage (2026-11-10: restriction
            /// 0.8 / 0.7 / 0.65 / 0.8 on a 1.22 / 0.70 / 0.96 / 0.81 box; harness/milder_check.py). The shift is taken towards 0 in 0.001 steps (the three numbers are written with 3 decimals)
            /// until the aligned one is clear of +-1: the band loses a sliver of full density at the frame edge (a few tenths of a percent of the eye), never the picture.
            public static double SafeShift(double size, double centre, double shift, double edgeRatio)
            {
                double cs = Math.Round(centre, 3), er = Math.Round(edgeRatio, 3), sh = Math.Round(shift, 3);
                if (cs >= 0.999 || er <= 1.0 || size < 2) return sh;   // no compressed edge: nothing to divide
                for (int i = 0; i < 2000; i++)
                {
                    float tw = (float)size, c = (float)cs, s = (float)sh, r = (float)er;
                    float e = (float)(tw - (float)(c * tw));
                    float ca = (float)(1.0 - Math.Ceiling((double)e / ((double)r * 2.0)) * ((double)r * 2.0) / (double)tw);
                    float ea = (float)(tw - (float)(ca * tw));
                    if (!(ea > 0)) return sh;
                    float sa = (float)(Math.Ceiling((double)(float)(s * ea) / ((double)r * 2.0)) * ((double)r * 2.0) / (double)ea);
                    float c0 = (1f - ca) / 2f, c2 = (r - 1f) * ca + 1f;
                    float lo = c0 * (sa + 1f) / c2, hi = c0 * (sa - 1f) / c2 + 1f;
                    if (Math.Abs(1f - hi) >= 1e-4f && Math.Abs(lo) >= 1e-4f) return sh;
                    sh = Math.Round(sh - Math.Sign(sh) * 0.001, 3);
                }
                return sh;
            }

            /// section 5 density rule: eye = min(target density x the view's span per axis, NVENC's cap, what the encode test fits), 32-aligned (floor)
            public static int[] DensityEye(double[] view, RateMap rm, double fraction = 1.0, int[] fits = null)
            {
                double rawX = rm.Density[0] * fraction * (view[0] + view[1]), rawY = rm.Density[1] * fraction * (view[2] + view[3]);
                double limX = fits != null ? Math.Min(MaxEyeWidth, fits[0]) : MaxEyeWidth, limY = fits != null ? Math.Min(MaxEyeHeight, fits[1]) : MaxEyeHeight;
                return new[] { Align32Floor(Math.Min(rawX, limX)), Align32Floor(Math.Min(rawY, limY)) };
            }

            /// writes the six foveation numbers where the host reads them (session_settings.video.foveated_encoding.content.* and ALVR's cache openvr_config.foveation_*),
            /// rounded to 3 decimals as the scenarios carry them
            public static void ApplyGeometry(Dictionary<string, object> session, double[] g)
            {
                string[] keys = { "center_size_x", "center_size_y", "center_shift_x", "center_shift_y", "edge_ratio_x", "edge_ratio_y" };
                for (int k = 0; k < 6; k++)
                {
                    if (double.IsNaN(g[k]) || double.IsInfinity(g[k])) continue;   // never write a number JSON cannot hold: the file keeps what it had for this key
                    var v = Math.Round(g[k], 3);
                    Json.Set(session, "session_settings.video.foveated_encoding.content." + keys[k], v);
                    Json.Set(session, "openvr_config.foveation_" + keys[k], v);
                }
            }
        }

        /// The game's render choice (AirFrameXR 1.3.5, owner 2026-11-07): what the game would render without the restriction (the declared resolution over the whole view: `Reference`),
        /// what the restricted box costs at that same pixel density (`PixelForPixel`, 100 %), the cheapest (`Floor`: the stream's own density over the box) and the dearest useful
        /// (`Ceiling`: the stream's own size, above 100 %: supersampling). The percentage is the number of pixels relative to `PixelForPixel`. The engine takes a quality between floor and
        /// ceiling (ovrshim/render_size.h), so the percentage is turned into that quality here; nothing in the engine changed.
        public static class RenderPlan
        {
            public class Plan
            {
                public int[] Reference, PixelForPixel, Floor, Ceiling, Chosen;
                public double Quality, FloorPct, MaxPct, CeilingPct, ChosenPct, ReferenceMpx, ChosenMpx, SavingPct;
            }

            static double Area(int[] z) => (double)z[0] * z[1];

            /// reference = the declared eye size, declared / box = outer, inner, upper, lower tangents (the headset's and the game's), stream = the stream's per-eye size,
            /// pct = the requested percentage (0 or less = the floor), allowAbove = may the choice go above 100 %. Null when an input is missing.
            public static Plan Make(int[] reference, double[] declared, double[] box, int[] stream, double pct, bool allowAbove)
            {
                if (reference == null || declared == null || box == null || stream == null) return null;
                double pw = declared[0] + declared[1], ph = declared[2] + declared[3], gw = Math.Min(box[0], declared[0]) + Math.Min(box[1], declared[1]), gh = Math.Min(box[2], declared[2]) + Math.Min(box[3], declared[3]);
                if (!(pw > 0) || !(ph > 0) || !(gw > 0) || !(gh > 0)) return null;
                double wr = gw / pw, hr = gh / ph;
                var floorBase = new[] { stream[0] * wr, stream[1] * hr }; var ceilD = new double[] { stream[0], stream[1] };
                var p = new Plan { Reference = reference };
                p.PixelForPixel = new[] { EvenAtLeast64(reference[0] * wr), EvenAtLeast64(reference[1] * hr) };
                p.Floor = GameRenderSize(floorBase, ceilD, 0); p.Ceiling = GameRenderSize(floorBase, ceilD, 1);
                double a1 = Area(p.PixelForPixel);
                p.FloorPct = 100 * Area(p.Floor) / a1; p.CeilingPct = 100 * Area(p.Ceiling) / a1;
                p.MaxPct = allowAbove ? p.CeilingPct : Math.Min(100, p.CeilingPct);
                double q = 0;
                if (pct > 0)
                {
                    double want = Math.Max(p.FloorPct, Math.Min(p.MaxPct, pct)) / 100 * a1;
                    double lo = 0, hi = 1;
                    for (int i = 0; i < 40; i++)
                    {
                        double mid = (lo + hi) / 2, w = floorBase[0] + (ceilD[0] - floorBase[0]) * mid, h = floorBase[1] + (ceilD[1] - floorBase[1]) * mid;
                        if (w * h < want) lo = mid; else hi = mid;
                    }
                    q = (lo + hi) / 2;
                }
                p.Quality = Math.Round(Math.Max(0, Math.Min(1, q)), 3);
                p.Chosen = GameRenderSize(floorBase, ceilD, p.Quality);
                p.ChosenPct = 100 * Area(p.Chosen) / a1;
                p.ReferenceMpx = Area(reference) / 1e6; p.ChosenMpx = Area(p.Chosen) / 1e6;
                p.SavingPct = 100 * (1 - Area(p.Chosen) / Area(reference));
                return p;
            }
        }

        /// How the Vision Pro's stream is sized (docs/FOV_CONTRACT_PLAN.md, phase 0; `video.stream_density`). All densities are at the centre of the view:
        /// px / (tan left + tan right) x pi / 180 per axis, never px / degrees (over the Vision Pro's frustum that reads about 1.5 x the centre value).
        ///  * "bitrate" (the default, unchanged since 1.3.5): the pixels the bitrate buys at the profile's bits per pixel (ChooseEye), the restriction window at full density.
        ///  * "faster": the golden resolution's density over the headset's whole box at FoV sliders 1, over the box it declares: a smaller box gives a smaller stream, the same sharpness.
        ///  * "sharper": the golden resolution's pixel count over the box the headset declares: a smaller box (the headset app's sliders) gives a denser stream.
        /// Both new modes are capped at Apple's full-rate density (the rate map: 2292 px per tangent unit, 40 px/deg) and NVENC's width, and their foveation follows Apple's map inside
        /// the restriction window (Milder insideFollowsMap). The bitrate is a result: the bits per encoded pixel it leaves are shown, not used to size anything.
        public static class StreamDensity
        {
            public const string Key = "video.stream_density";
            /// 1.4 (owner 2026-11-19, the three presets measured in SWGR that night): "performance" (3/4 of the default density), "balanced" (the default density, the
            /// default: 1.3 x the old sharpness at 76 fps against 93 there), "sharp" (the default pixels over the box; 52 fps there, frame generation recommended);
            /// "bitrate" = the 1.3 sizing, only when set by hand. The phase-0 names "faster" / "sharper" are read as balanced / sharp.
            public static string Mode(AppSettings st)
            {
                var m = Json.Str(st.Root, Key, "balanced");
                if (m == "faster") return "balanced";
                if (m == "sharper") return "sharp";
                return m == "performance" || m == "sharp" || m == "bitrate" ? m : "balanced";
            }
            /// Performance's share of the default density (per axis): the old 1.3 sizing's real centre density in SWGR, 17.1 x 18.4 px/deg against 22.5 x 24.7
            public const double PerformanceShare = 0.75;

            /// The box the AirFrameXR client declares with its FoV sliders at 1 (outer, inner, upper, lower; the two eyes averaged): the host's pilot views (tools/host/src/main.rs
            /// AVP_DEFAULT_FOV), which the 2026-11-14 shim lines confirm (outer 1.215 at 85 % of the declared box = 1.43 = 1.79 x 0.8). Wider than Apple's per-view frustum in the rate map
            /// (1.73 / 1.00 / 1.19 / 1.00): the client circumscribes the canted views. The reference of Faster's density and of the slider advice.
            public static readonly double[] AvpBoxAtFov1 = { 1.7909, 1.02175, 1.2211, 1.02175 };
            /// the 1.3.11 client's slider range (FovScale.swift fovScaleRange)
            public const double SliderMin = 0.6, SliderMax = 1.4;

            /// The neural frame generation network's input scale, a fraction of the eye (docs/PLAN_DYNAMIC_NEURAL_SIZE.md section 8, rule B; owner 2026-11-30 and 12-01). The
            /// network computes only motion and blend fields (the picture is composed at full resolution), so its size sets the precision of the motion, not the sharpness, and its
            /// GPU time grows with its pixels. It is held at a reference density in network pixels per tangent unit, half the default Balanced density (the profile's recommended
            /// eye over the Vision Pro box at FoV 1: 648.5 x 713.4 for 3648 x 3200): the owner's settings (960 x 1184 over 0.92 / 0.58 / 0.90 / 0.77) land on the cap, and Sharp,
            /// supersampling or a raised golden resolution no longer make the network, and its cost, grow. Never above `NeuralCap` (the network as before 1.5.4); the larger of the
            /// two axes keeps both at or above the reference. The engine reads it from airframexr.json (`NeuralScaleKey`); the lab's env AIRFRAMEXR_FG_NEURAL_SCALE overrides it.
            public const string NeuralScaleKey = "video.frame_gen_neural_scale";
            public const double NeuralCap = 0.5;
            public static double NeuralScale(int[] eye, double[] box, int[] reference)
            {
                if (eye == null || box == null || reference == null || box.Length < 4 || reference.Length < 2 || eye[0] <= 0 || eye[1] <= 0) return NeuralCap;
                double kx = NeuralCap * reference[0] / (AvpBoxAtFov1[0] + AvpBoxAtFov1[1]), ky = NeuralCap * reference[1] / (AvpBoxAtFov1[2] + AvpBoxAtFov1[3]);
                double s = Math.Max(kx * (box[0] + box[1]) / eye[0], ky * (box[2] + box[3]) / eye[1]);
                if (double.IsNaN(s) || double.IsInfinity(s)) return NeuralCap;
                return Math.Max(0.1, Math.Min(NeuralCap, Math.Ceiling(s * 1000 - 1e-9) / 1000));   // rounded up to 0.001: never below the reference density
            }

            /// the per-eye stream size of a mode from the golden resolution over `view` (the box the headset declares); null for "bitrate" (ChooseEye sizes it)
            public static int[] Eye(string mode, int[] golden, double[] view, RateMap rm)
            {
                if (mode == "faster") mode = "balanced"; else if (mode == "sharper") mode = "sharp";
                if (mode != "performance" && mode != "balanced" && mode != "sharp" || golden == null || view == null || rm == null) return null;
                double sx = view[0] + view[1], sy = view[2] + view[3];
                double share = mode == "performance" ? PerformanceShare : 1.0;
                double dx = mode == "sharp" ? golden[0] / sx : share * golden[0] / (AvpBoxAtFov1[0] + AvpBoxAtFov1[1]);
                double dy = mode == "sharp" ? golden[1] / sy : share * golden[1] / (AvpBoxAtFov1[2] + AvpBoxAtFov1[3]);
                dx = Math.Min(dx, rm.Density[0]); dy = Math.Min(dy, rm.Density[1]);
                return new[] { Math.Max(256, Math.Min(MaxEyeWidth, Align32Floor(dx * sx + 1e-6))), Math.Max(256, Math.Min(MaxEyeHeight, Align32Floor(dy * sy + 1e-6))) };
            }

            /// centre px/deg per axis of an eye size over a box (outer, inner, upper, lower tangents)
            public static double[] Ppd(int[] eye, double[] box) => new[] { eye[0] / (box[0] + box[1]) * Math.PI / 180, eye[1] / (box[2] + box[3]) * Math.PI / 180 };

            /// The headset app's FoV sliders (horizontal, vertical) that still cover the window: per axis the smallest factor on AvpBoxAtFov1 that keeps both edges, rounded up to
            /// 0.01, within the slider's range. A slider scales both edges of its axis, so the outer edge stays wider than the window (the nose side decides).
            public static double[] Sliders(double[] window)
            {
                if (window == null) return null;
                double h = Math.Max(window[0] / AvpBoxAtFov1[0], window[1] / AvpBoxAtFov1[1]), v = Math.Max(window[2] / AvpBoxAtFov1[2], window[3] / AvpBoxAtFov1[3]);
                double R(double x) => Math.Max(SliderMin, Math.Min(SliderMax, Math.Ceiling(x * 100 - 1e-6) / 100));
                return new[] { R(h), R(v) };
            }

            /// What a compile chose and what reaches the eye: the window shows it, the log line carries it.
            public class Result
            {
                public string Mode, BoxSource;
                public double[] View, Window, StreamPpd, GamePpd, Sliders;
                public int[] Golden, Eye, Encoded, Game;
                public double Mpx, Bpp, Mbps, Fps, HeadsetPpd;
            }

            /// the numbers of a compile: the encoded frame of geometry `g`, its bits per pixel at the session's bitrate, the densities of the stream (over the box) and of the game
            /// (over the window it is told, the render plan's size; without a window the game renders the stream's own size over the box)
            public static Result Describe(string mode, string boxSource, int[] golden, int[] eye, double[] g, double[] view, double[] window, int[] game, RateMap rm, double mbps, double fps)
            {
                FfrVars(eye[0], eye[1], g[0], g[1], g[2], g[3], g[4], g[5], out var ow, out var oh, out _, out _, out _, out _);
                var r = new Result { Mode = mode, BoxSource = boxSource, View = view, Window = window, Golden = golden, Eye = eye, Encoded = new[] { 2 * ow, oh }, Mbps = mbps, Fps = fps };
                r.Mpx = 2.0 * ow * oh / 1e6;
                r.Bpp = mbps > 0 && fps > 0 && r.Mpx > 0 ? mbps * 1e6 / (fps * r.Mpx * 1e6) : 0;
                r.StreamPpd = Ppd(eye, view);
                r.Game = game ?? eye;
                r.GamePpd = Ppd(r.Game, window ?? view);
                r.HeadsetPpd = rm.Density[0] * Math.PI / 180;
                r.Sliders = Sliders(window);
                return r;
            }

            static string F1(double v) => v.ToString("0.0", CultureInfo.InvariantCulture);
            public static string PpdText(double[] p) => F1(p[0]) + " x " + F1(p[1]);
            public static string SliderText(double[] s) => s == null ? "" : "H " + s[0].ToString("0.00", CultureInfo.InvariantCulture) + " / V " + s[1].ToString("0.00", CultureInfo.InvariantCulture);
        }

        /// The step D wiring (docs/PICTURE_EDGES_DESIGN.md sections 5b and 9; owner 2026-11-06): the foveation of the stream is computed from the picture edges V (the Vision Pro
        /// card's profile, or the whole panel the headset declares = "Apple's default") and Apple's rasterization map, over the stream size already in session.json. It compresses
        /// nothing below what the map keeps at that angle (the zero-loss geometry), so it never costs picture, and it takes the place of the static numbers of the profile. Only the
        /// foveation numbers are written: the stream size stays the user's choice (the density rule of section 5 is not applied).
        public static class PictureEdgesFoveation
        {
            public static string ProfilePath => Path.Combine(Paths.Dir, "profiles", "apple-vision-pro.profile.json");

            // an array read from the file is an object[], a list the card has just set in the same settings object is a List<object>: both are the profile's numbers
            static double[] Four(object o) => (o as System.Collections.IEnumerable)?.Cast<object>().Select(x => Convert.ToDouble(x, CultureInfo.InvariantCulture)).ToArray();

            /// V as one box (outer, inner, upper, lower): the per-edge union of the two eyes of video.headset_view (four numbers, or {left, right}), never wider than the
            /// panel the headset declares (the client declares the smaller of the two); absent = the whole panel; no headset seen yet = Apple's frustum from the map
            /// The box the game is told (video.fov_override: outer, inner, upper, lower), never past the frame `view`; null when the restriction is off.
            public static double[] RestrictionWindow(AppSettings st, double[] view)
            {
                if (!st.FovOverride) return null;
                var w = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
                if (w.Any(x => !(x > 0.05))) return null;
                for (int k = 0; k < 4; k++) w[k] = Math.Min(w[k], view[k]);
                return w;
            }

            public static double[] View(AppSettings st, RateMap rm)
            {
                var panel = AppSettings.ReadClientFov() ?? rm.P;
                var t = Json.Get(st.Root, "video.headset_view");
                double[] a = null, b = null;
                if (t is Dictionary<string, object> d) { a = Four(d.ContainsKey("left") ? d["left"] : null); b = Four(d.ContainsKey("right") ? d["right"] : null); }
                else a = b = Four(t);
                if (a == null || a.Length != 4) return panel;
                if (b == null || b.Length != 4) b = a;
                var v = new double[4];
                for (int k = 0; k < 4; k++) v[k] = Math.Min(Math.Max(a[k], b[k]), panel[k]);
                return v.All(x => x > 0.05) ? v : panel;
            }

            /// The stream size from the bitrate budget (the user's constant bitrate, the profile's default being 300 Mbps; owner 2026-11-06): the encoded frame gets
            /// bitrate / (fps x the profile's bits per pixel) pixels, spent as density (px per tangent unit, equal on both axes) over V, never above Apple's own full-rate
            /// density or NVENC's cap: the same bitrate costs what the shipped foveation cost, a lower bitrate gives a smaller stream (less to encode, send and decode), a higher
            /// one more density up to Apple's. Null when the budget cannot be computed. `mpx` = the encoded megapixels of the answer.
            public static int[] ChooseEye(double[] view, RateMap rm, double bitrateMbps, double fps, out double mpx, double[] window = null)
            {
                mpx = 0;
                if (rm == null || rm.Bpp <= 0 || bitrateMbps <= 0 || fps <= 0) return null;
                double budget = bitrateMbps * 1e6 / (fps * rm.Bpp), sx = view[0] + view[1], sy = view[2] + view[3];
                int[] EyeAt(double d) => new[] { Math.Max(256, Math.Min(MaxEyeWidth, Align32Floor(d * sx))), Math.Max(256, Math.Min(MaxEyeHeight, Align32Floor(d * sy))) };
                double Px(int[] e)
                {
                    var g = RateMapFoveation.Milder(view, e, rm, window);
                    FfrVars(e[0], e[1], g[0], g[1], g[2], g[3], g[4], g[5], out var ow, out var oh, out _, out _, out _, out _);
                    return 2.0 * ow * oh;
                }
                double hi = Math.Max(rm.Density[0], rm.Density[1]), lo = 600;
                int[] best;
                if (Px(EyeAt(hi)) <= budget) best = EyeAt(hi);
                else if (Px(EyeAt(lo)) >= budget) best = EyeAt(lo);
                else
                {
                    for (int i = 0; i < 20; i++) { var mid = (lo + hi) / 2; if (Px(EyeAt(mid)) <= budget) lo = mid; else hi = mid; }
                    best = EyeAt(lo);
                }
                mpx = Px(best) / 1e6;
                return best;
            }

            static readonly string[] Keys = { "center_size_x", "center_size_y", "center_shift_x", "center_shift_y", "edge_ratio_x", "edge_ratio_y" };

            /// Computes the foveation for the stream size in `session` and writes it there. Vision Pro only (the map is Apple's). `explicit`: the user just chose a picture-edges
            /// profile, finished a fit, or is setting up (clears the hand-edit flag); false: a passive recompute (the streamer starting) that leaves hand-edited numbers alone.
            /// Returns what it wrote, one line, or null when it wrote nothing. The caller saves the session (and the settings when the flag changed).
            /// the numbers of the last Apply in this process (a compile or a preview): what the FOV card shows and what the streamer compares the headset's box with; null = nothing computed
            public static StreamDensity.Result Last;

            /// Apply's sizing and foveation for given inputs, nothing read or written (the UI harness: a pretend headset; no fit, no typed size, no render percentage)
            public static StreamDensity.Result PreviewFor(string mode, int[] golden, double[] view, double[] window, RateMap rm, double mbps, double fps)
            {
                if (rm == null || golden == null || view == null) return null;
                var fovea = window != null && Enumerable.Range(0, 4).All(k => window[k] >= view[k] - 1e-6) ? null : window;
                var eye = (mode != "bitrate" ? StreamDensity.Eye(mode, golden, view, rm) : ChooseEye(view, rm, mbps, fps, out _, fovea)) ?? golden;
                var g = RateMapFoveation.Milder(view, eye, rm, fovea, mode != "bitrate");
                var plan = window != null ? RenderPlan.Make(rm.RecommendedEye ?? golden, view, window, eye, 0, false) : null;
                return StreamDensity.Describe(mode, "a test box", golden, eye, g, view, window, plan?.Chosen, rm, mbps, fps);
            }

            public static string Apply(AppSettings st, Dictionary<string, object> session, bool explicitChoice, RateMap rm = null)
            {
                Last = null;
                if (st.Kind != HeadsetKind.VisionPro) return null;
                rm = rm ?? RateMapFoveation.Load(ProfilePath);
                if (rm == null) return null;
                // with a mask the six numbers are always computed (docs/PLAN_1_4_FOUNDATION.md F4: the Settings fields show them, read-only)
                if (st.FoveationManual && MaskEncoding.Active(st, out _) == null) { if (!explicitChoice) return null; st.FoveationManual = false; }
                var view = View(st, rm);
                var window = RestrictionWindow(st, view);   // the restriction profile in force, capped at the frame: where the game draws; null = it draws everywhere
                // 1.4 (docs/FOV_CONTRACT_PLAN.md): with a preset and a restriction, the headset app declares the restriction itself (video.client_box, sent by the host
                // over the Reserved message): the stream covers exactly it, at the preset's density. Capped at the Vision Pro's own box, not at the box saved at the last
                // connection (that is the last box sent, which would never let a wider profile through).
                double[] clientBox = null;
                if (StreamDensity.Mode(st) != "bitrate" && st.FovOverride)
                {
                    var w = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
                    if (w.All(x => x > 0.05)) { clientBox = Enumerable.Range(0, 4).Select(k => Math.Round(Math.Min(w[k], StreamDensity.AvpBoxAtFov1[k]), 4)).ToArray(); view = clientBox; window = clientBox; }
                }
                if (clientBox != null) Json.Set(st.Root, "video.client_box", clientBox); else Json.Remove(st.Root, "video.client_box");
                // a restriction as wide as the frame draws everywhere too: nothing outside it to compress, so the foveation follows Apple's map alone (with the window it came out as a
                // centre as large as the frame, no foveation at all, and the stream sized for the bitrate fell to 1984 x 1600 over a 0.6 box)
                var fovea = window != null && Enumerable.Range(0, 4).All(k => window[k] >= view[k] - 1e-6) ? null : window;
                var eye = StreamEyeExpected(session);
                var golden = eye;
                var c = CultureInfo.InvariantCulture;
                string sized = "";
                var mode = StreamDensity.Mode(st);
                string boxSource = clientBox != null ? "the restriction, sent to the headset app to declare (1.4 app)"
                    : AppSettings.ReadClientFov() != null ? "the box the headset declared at its last connection" : "Apple's frustum (no saved headset box was read: " + (AppSettings.ClientFovProblem() ?? "?") + ")";
                double sMbps = Json.Num(session, "session_settings.video.bitrate.mode.ConstantMbps", 0), sFps = Json.Num(session, "session_settings.video.preferred_fps", 0);
                // Faster / Sharper (docs/FOV_CONTRACT_PLAN.md phase 0): the stream size follows the golden resolution and the box the headset declares, not the bitrate
                if (mode != "bitrate" && eye != null)   // 1.4: the presets size the stream from the golden resolution (a size typed in Settings is that base); the fit tick and the typed-size flag are 1.3's
                {
                    var chosen = StreamDensity.Eye(mode, eye, view, rm);
                    if (chosen != null)
                    {
                        sized = $" (stream sharpness {mode}: {chosen[0]} x {chosen[1]} from the golden {eye[0]} x {eye[1]} over the box)";
                        eye = chosen;
                        WriteStreamEye(session, eye[0], eye[1]);
                    }
                }
                // the stream size follows the bitrate (a constant bitrate, the user's: the profile only suggests 300 Mbps) unless the user fits the stream to the headset's window
                // (the older tick) or set the size by hand (the flag above)
                else if (!st.StreamFitWindow && !st.StreamSizeManual && Json.Str(session, "session_settings.video.bitrate.mode.variant", "") == "ConstantMbps")   // a size typed in Settings is kept (the foveation is still computed for it)
                {
                    double mbps = Json.Num(session, "session_settings.video.bitrate.mode.ConstantMbps", 0), fps = Json.Num(session, "session_settings.video.preferred_fps", 0);
                    // the keep-size switch (Advanced): size for the whole panel the headset asks for at FoV 1, so a smaller declared view gets denser pixels instead of a smaller stream
                    double mpx;
                    var chosen = st.StreamKeepPanelSize ? ChooseEye(rm.P, rm, mbps, fps, out mpx, null) : ChooseEye(view, rm, mbps, fps, out mpx, fovea);
                    if (chosen != null)
                    {
                        sized = $" (stream sized for {mbps.ToString("0", c)} Mbps at {fps.ToString("0", c)} Hz: {mpx.ToString("0.0", c)} Mpx encoded{(eye != null && (eye[0] != chosen[0] || eye[1] != chosen[1]) ? $", was {eye[0]} x {eye[1]}" : "")})";
                        eye = chosen;
                        SaveEyeChoice(session, st, eye[0], eye[1]);
                    }
                }
                if (eye == null || eye[0] < 256 || eye[1] < 256) return null;
                var g = RateMapFoveation.Milder(view, eye, rm, fovea, mode != "bitrate");
                RateMapFoveation.ApplyGeometry(session, g);
                FfrVars(eye[0], eye[1], g[0], g[1], g[2], g[3], g[4], g[5], out var encW, out var encH, out _, out _, out _, out _);   // what the encoder is given, for the log
                // the render choice follows the stream size and the box: the percentage the user chose is turned into the engine's quality again at every start and every choice
                string render = "";
                var reference = st.RenderReferenceEye ?? rm.RecommendedEye;
                int[] game = null;
                if (window != null)
                {
                    var plan = mode != "bitrate" ? RenderPlan.Make(reference, view, window, eye, 0, false)   // 1.4 presets: the game renders the stream's own density over the window
                                                 : RenderPlan.Make(reference, view, window, eye, st.RenderSpendPct, st.RenderAboveStream);
                    if (plan != null)
                    {
                        Json.Set(st.Root, "video.fov_render_quality", plan.Quality);
                        game = plan.Chosen;
                        render = $"; the game renders {plan.Chosen[0]} x {plan.Chosen[1]} ({plan.ChosenMpx.ToString("0.0", c)} Mpx, {plan.ChosenPct.ToString("0", c)} % of pixel for pixel, saves {plan.SavingPct.ToString("0", c)} % against {reference[0]} x {reference[1]})";
                    }
                }
                var logLine = $"foveation from the picture edges {string.Join(" / ", view.Select(x => x.ToString("0.00", c)))} and Apple's map{sized}, over {eye[0]} x {eye[1]} per eye (encoded {encW} x {encH} per eye, {(2.0 * encW * encH / 1e6).ToString("0.0", c)} Mpx both): centre {g[0].ToString("0.000", c)} x {g[1].ToString("0.000", c)}, shift {g[2].ToString("0.000", c)} / {g[3].ToString("0.000", c)}, edge ratio {g[4].ToString("0.000", c)} / {g[5].ToString("0.000", c)}" + (window != null ? $" (centred on the restriction {string.Join(" / ", window.Select(x => x.ToString("0.00", c)))}" + (mode != "bitrate" ? ", full density where Apple's map keeps it" : "") + ")" : "") + " (never stronger than ALVR's 0.45 x 0.40, 4 / 5)";
                // what reaches the eye (docs/FOV_CONTRACT_PLAN.md): one line a log reader can compare between sessions
                var d = StreamDensity.Describe(mode, boxSource, golden, eye, g, view, window, game, rm, sMbps, sFps);
                Last = d;
                var density = $"; density at the centre: stream {StreamDensity.PpdText(d.StreamPpd)} px/deg, game {StreamDensity.PpdText(d.GamePpd)} px/deg, the headset samples up to {d.HeadsetPpd.ToString("0.0", c)}; "
                    + $"{d.Bpp.ToString("0.00", c)} bits per encoded pixel at {sMbps.ToString("0", c)} Mbps / {sFps.ToString("0", c)} Hz; stream sharpness {mode}; the box is {boxSource}"
                    + (d.Sliders != null ? $"; headset FoV sliders that cover the restriction: {StreamDensity.SliderText(d.Sliders)}" : "");
                return logLine + render + density;
            }

            /// A window's choice (a profile picked, a fit finished, the wizard saving): the picture-edges foveation is computed again at the next streamer start (SessionCompiler), so the
            /// numbers set by hand give way here: the hand-edit flag is cleared when `explicitChoice`. Nothing is written to a session file: the golden master is never changed by a computation.
            public static string ApplyToFiles(AppSettings st, bool explicitChoice)
            {
                try
                {
                    if (explicitChoice && st.FoveationManual) { st.FoveationManual = false; st.Save(); Log.Write("INFO", "foveation: computed again at the next streamer start (the numbers set by hand give way)"); }
                    return null;
                }
                catch (Exception e) { Log.Write("WARN", "foveation flag not saved: " + e.Message); return null; }
            }
        }

        /// 1.4-foundation (docs/PLAN_1_4_FOUNDATION.md F3 / F5): the encoding's foveation, one writer. Two choices (owner 2026-11-20): "foveated", which takes the mask
        /// of the profile in use when it has one, or "no foveation" (video.encode_profile full-split). ALVR's foveation is separable (one curve across, one down) and
        /// cannot follow the mask's cut corners, so its six numbers stay what PictureEdgesFoveation computes; the mask goes to the encoder as a per-eye outline in the
        /// stream eye's uv (video.encode_mask, polygon_uv_v1), where every 32 x 32 block wholly outside it gets a QP that climbs to the highest across a band past
        /// the outline (nvenc/hostlib/nvh.cpp, tools/host/src/nvidia_profile.rs MASK_QP_BAND).
        public static class MaskEncoding
        {
            public const string Key = "video.encode_mask", Kind = "polygon_uv_v1";

            /// the profile in use when its rectangle is the restriction in force (picked in the FOV card, numbers not changed since); null otherwise
            public static UserFov ProfileInForce(AppSettings st, IList<UserFov> store = null)
            {
                var id = Json.Str(st.Root, "video.fov_profile", "");
                if (id == "" || !st.FovOverride) return null;
                var u = (store ?? UserFovStore.Load()).FirstOrDefault(x => x.Id == id);
                if (u == null) return null;
                var w = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
                return Enumerable.Range(0, 4).All(k => Math.Abs(w[k] - u.Tan[k]) < 0.005) ? u : null;
            }

            /// the mask the encoding takes: the profile in force when it has a mask and the encoding is foveated; null = none (and why)
            public static UserFov Active(AppSettings st, out string why, IList<UserFov> store = null)
            {
                why = null;
                if (st.EncodeProfile == "full-split") { why = "no foveation"; return null; }
                var u = ProfileInForce(st, store);
                if (u == null) { why = st.FovOverride ? "the restriction is not a profile's (or was changed since)" : "no restriction"; return null; }
                if (!u.HasMask) { why = $"the profile '{u.Name}' has no mask"; return null; }
                return u;
            }

            /// a convex polygon (tangents: x outward from the nose, y up) in the eye's uv over `view` (outer, inner, upper, lower: x = 0 at the outer edge, y = 0
            /// at the top), clipped to the eye (Sutherland-Hodgman, so it stays convex)
            public static List<double[]> ToUv(IList<double[]> tan, double[] view)
            {
                double sx = view[0] + view[1], sy = view[2] + view[3];
                var p = tan.Select(q => new[] { (view[0] - q[0]) / sx, (view[2] - q[1]) / sy }).ToList();
                Func<double[], double>[] inside = { q => q[0], q => 1 - q[0], q => q[1], q => 1 - q[1] };
                foreach (var f in inside)
                {
                    var o = new List<double[]>();
                    for (int k = 0; k < p.Count; k++)
                    {
                        var a = p[k]; var b = p[(k + 1) % p.Count];
                        double fa = f(a), fb = f(b);
                        if (fa >= 0) o.Add(a);
                        if ((fa >= 0) != (fb >= 0)) { var t = fa / (fa - fb); o.Add(new[] { a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1]) }); }
                    }
                    p = o;
                    if (p.Count < 3) return p;
                }
                // equal neighbours (a corner the mask does not cut) say nothing: dropped
                var d = new List<double[]>();
                foreach (var q in p) if (d.Count == 0 || Math.Abs(q[0] - d[d.Count - 1][0]) > 1e-9 || Math.Abs(q[1] - d[d.Count - 1][1]) > 1e-9) d.Add(q);
                if (d.Count > 1 && Math.Abs(d[0][0] - d[d.Count - 1][0]) < 1e-9 && Math.Abs(d[0][1] - d[d.Count - 1][1]) < 1e-9) d.RemoveAt(d.Count - 1);
                return d;
            }

            /// the share of the eye a uv polygon leaves out (0 = none)
            public static double HiddenShare(IList<double[]> uv)
            {
                double a = 0;
                for (int k = 0; k < uv.Count; k++) { var q = uv[k]; var r = uv[(k + 1) % uv.Count]; a += q[0] * r[1] - r[0] * q[1]; }
                return Math.Max(0, 1 - Math.Abs(a) / 2);
            }

            /// the settings object for the host, or null when an eye's outline leaves nothing
            public static Dictionary<string, object> Build(UserFov u, double[] view, out double hiddenLeft, out double hiddenRight)
            {
                hiddenLeft = hiddenRight = 0;
                var l = ToUv(FovMask.Polygon(u.TanLeft ?? u.Tan, u.MaskLeft), view);
                var r = ToUv(FovMask.Polygon(u.TanRight ?? u.Tan, u.MaskRight), view);
                // the encoder's test needs a convex outline: anything else is refused (no mask) rather than sent (a self-crossing one hid the whole picture, field 2026-11-20)
                if (!FovMask.IsConvex(l) || !FovMask.IsConvex(r)) return null;
                hiddenLeft = HiddenShare(l); hiddenRight = HiddenShare(r);
                object Pts(List<double[]> p) => p.Select(q => (object)new List<object> { Math.Round(q[0], 4), Math.Round(q[1], 4) }).ToList();
                return new Dictionary<string, object> { ["kind"] = Kind, ["profile"] = u.Name ?? u.Id, ["left"] = Pts(l), ["right"] = Pts(r) };
            }

            /// The compile's step: the session's foveation on / off from the encode profile (so the host never has to overrule the session), and the mask for
            /// the box the stream was sized for (`view`, null = not known: no mask). Writes video.encode_mask into `scratch` (or removes it). Returns the log text.
            public static string Apply(AppSettings scratch, Dictionary<string, object> session, double[] view, IList<UserFov> store = null)
            {
                var c = CultureInfo.InvariantCulture;
                if (scratch.EncodeProfile != "session")
                {
                    bool on = scratch.EncodeProfile != "full-split";
                    Json.Set(session, "session_settings.video.foveated_encoding.enabled", on);
                    Json.Set(session, "openvr_config.enable_foveated_encoding", on);
                }
                var u = Active(scratch, out var why, store);
                Dictionary<string, object> m = null; double hl = 0, hr = 0;
                if (u != null && view != null && view.All(x => x > 0.05)) m = Build(u, view, out hl, out hr);
                if (m != null) Json.Set(scratch.Root, Key, m); else Json.Remove(scratch.Root, Key);
                if (scratch.EncodeProfile == "full-split") return "encoding: no foveation (full frame)";
                if (m == null) return "encoding: foveated, no mask (" + (why ?? (view == null ? "the stream's box is not known" : "the outline leaves nothing or is not convex")) + ")";
                return $"encoding: foveated from the mask of '{u.Name}' (it hides {(100 * hl).ToString("0.0", c)} % / {(100 * hr).ToString("0.0", c)} % of the left / right stream eye; outside it the QP climbs to the highest across a band past the outline)";
            }
        }

        // ---- the files -------------------------------------------------------------------------------------------------------------------------
        /// encoder facts from the session and the settings: foveated, its geometry, split mode, preset, engines (-1 = unknown)
        public static void ReadEncoder(AppSettings st, Dictionary<string, object> session, Inputs i)
        {
            const string F = "session_settings.video.foveated_encoding.";
            bool full = st.EncodeProfile == "full-split";
            i.Foveated = !full && Json.Bool(session, F + "enabled", true);
            i.Geometry = new[] { Json.Num(session, F + "content.center_size_x", 0.45), Json.Num(session, F + "content.center_size_y", 0.4), Json.Num(session, F + "content.center_shift_x", 0.4),
                Json.Num(session, F + "content.center_shift_y", 0.1), Json.Num(session, F + "content.edge_ratio_x", 4.0), Json.Num(session, F + "content.edge_ratio_y", 5.0) };
            i.SplitMode = full || st.SplitEncode ? 3 : 15;
            var p = Json.Str(session, "session_settings.video.encoder_config.nvenc.quality_preset.variant", "P3");
            i.Preset = p.Length == 2 && p[0] == 'P' && char.IsDigit(p[1]) ? p[1] - '0' : 3;
            i.Tuning = "ll";   // nvidia_profile.rs: low latency
            i.Engines = ReadEngines();
        }

        /// config\airframexr_gpu.json, written by the streamer at its encoder's creation: {"name","driver","nvenc_engines"}; -1 when absent
        public static int ReadEngines()
        {
            try
            {
                var p = Path.Combine(Paths.Config, "airframexr_gpu.json");
                if (!File.Exists(p)) return -1;
                var v = Json.Num(Json.Load(p), "nvenc_engines", -1);
                return v >= 0 ? (int)v : -1;
            }
            catch { return -1; }
        }

        /// the stream's per-eye size from the session (openvr_config, the negotiated cache the host reads too), null when unknown
        public static int[] StreamEye(Dictionary<string, object> session)
        {
            int w = (int)Json.Num(session, "openvr_config.eye_resolution_width", 0), h = (int)Json.Num(session, "openvr_config.eye_resolution_height", 0);
            return w > 0 && h > 0 ? new[] { w, h } : null;
        }

        /// the stream's per-eye size as the next connection negotiates it: the Absolute transcoding size floored to 32 on both axes (server_core align32), else ALVR's
        /// negotiated cache from the last connection. The setting first: the cache is stale between a save and the next connection (a user saw the old size in the FOV card, 2026-11-05)
        public static int[] StreamEyeExpected(Dictionary<string, object> session)
        {
            var e = SessionEye(session);
            return e != null ? new[] { e[0] / 32 * 32, e[1] / 32 * 32 } : StreamEye(session);
        }

        /// The per-eye size the user chose (the wizard's settings panel, the Settings window): it becomes the density reference of the stream fit (stream_reference_eye, with the
        /// box the headset declared) and is written as it is into the session it is given (the golden master from a window; the compiled copy from SessionCompiler): the fit, the
        /// restriction and the bitrate never change what the user chose, SessionCompiler derives the stream size from it at every streamer start. The caller saves the settings and
        /// the session. Returns the size written.
        public static int[] SaveEyeChoice(Dictionary<string, object> session, AppSettings settings, int w, int h)
        {
            settings.StreamReferenceEye = new[] { w, h };
            var clientFov = AppSettings.ReadClientFov();
            if (clientFov != null) settings.StreamReferenceFov = clientFov;
            WriteStreamEye(session, w, h);
            return new[] { w, h };
        }

        /// A per-eye size the user typed (the Settings window; the VR guard's lighter stream applies the same): the density reference, the fit, both resolution keys and
        /// ALVR's negotiated cache, as the wizard's panel does (until 1.3.4 the Settings window wrote the two resolution keys only: the FOV card kept showing the old size
        /// and the fit tick wrote the old reference back into the session, a user's report of 2026-11-05). A size that differs from the expected one is the user's: it is
        /// kept (the size no longer follows the bitrate; the foveation is still computed for it) and it is the declared resolution of the game's render choice. The
        /// caller saves the settings and the session.
        public static int[] SaveTypedEye(Dictionary<string, object> session, AppSettings settings, int w, int h)
        {
            var was = StreamEyeExpected(session);
            if (was != null && (was[0] != w || was[1] != h)) { settings.StreamSizeManual = true; settings.RenderReferenceEye = new[] { w, h }; }
            return SaveEyeChoice(session, settings, w, h);
        }

        /// the session's transcoding size as the Settings panel writes it (Absolute), null when not Absolute
        public static int[] SessionEye(Dictionary<string, object> session)
        {
            const string V = "session_settings.video.transcoding_view_resolution.";
            if (Json.Str(session, V + "variant", "") != "Absolute") return null;
            int w = (int)Json.Num(session, V + "Absolute.width", 0), h = (int)Json.Num(session, V + "Absolute.height.content", 0);
            return w > 0 && h > 0 ? new[] { w, h } : null;
        }

        /// writes the stream's per-eye size everywhere the Settings panel does (both resolution keys, Absolute, and ALVR's negotiated cache)
        public static void WriteStreamEye(Dictionary<string, object> session, int w, int h) => Session.SetStreamEye(session, w, h);

        /// the inputs from the files: the headset's declared box (null = not known yet), the override, the session, the settings
        public static Inputs FromSettings(AppSettings st, Dictionary<string, object> session)
        {
            var declared = AppSettings.ReadClientFov();
            if (declared == null) return null;
            var i = new Inputs { Declared = declared, Eye = StreamEyeExpected(session) ?? new[] { 3552, 3200 }, ReferenceEye = st.StreamReferenceEye, ReferenceFov = st.StreamReferenceFov, Fit = st.StreamFitWindow, Quality = st.FovRenderQuality };
            if (st.FovOverride && st.FovFits(declared))
            {
                var saved = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
                if (saved.All(v => v > 0)) i.Rect = saved.Select((v, k) => Math.Abs(v - declared[k]) < 0.005 ? declared[k] : Math.Min(v, declared[k])).ToArray();
            }
            ReadEncoder(st, session, i);
            return i;
        }
    }

    /// session.json is not a setting file: it is compiled at every streamer start from the golden master (config\session.base.json, the only session file the windows edit), the
    /// settings (config\airframexr.json) and the headset's declared box. The user's resolution, the restriction, the fit, the bitrate and the foveation are parameters; the stream
    /// size and the foveation geometry are results. A hand-edit of session.json is lost at the next start on purpose. ALVR's own pairing is the one thing taken back from the
    /// running session (a headset ALVR trusted while the streamer ran). The engine reads its derived values from airframexr.json, so they are
    /// written there: the render quality (video.fov_render_quality), the box the headset app declares (video.client_box), the encode mask, and since 1.5.4 the neural
    /// network's input scale (video.frame_gen_neural_scale, StreamDensity.NeuralScale).
    public static class SessionCompiler
    {
        static Dictionary<string, object> Clone(Dictionary<string, object> d) => Json.Parse(Json.Serialize(d));

        /// The compiled session for these settings, nothing written (what the FOV panel shows, what Compile saves). `scratch` receives the derived settings.
        public static Dictionary<string, object> Build(Dictionary<string, object> golden, double[] declared, out string log, out AppSettings scratch)
        {
            var s = Clone(golden);
            scratch = new AppSettings();   // a private copy: the derived values below never reach the file but the one named in Compile
            var chosen = PipelineModel.SessionEye(s) ?? PipelineModel.StreamEye(s) ?? scratch.StreamReferenceEye;
            log = null;
            if (chosen == null) return s;
            var eye = chosen;
            bool preset = scratch.Kind == HeadsetKind.VisionPro && PipelineModel.StreamDensity.Mode(scratch) != "bitrate";   // 1.4: the presets replace the fit
            if (!preset && scratch.StreamFitWindow && declared != null && scratch.StreamReferenceEye != null && scratch.StreamReferenceFov != null)
            {
                var fe = PipelineModel.FitEye(scratch.StreamReferenceEye, scratch.StreamReferenceFov, declared);
                eye = new[] { Math.Min(fe[0], PipelineModel.MaxEyeWidth), Math.Min(fe[1], PipelineModel.MaxEyeHeight) };
            }
            PipelineModel.WriteStreamEye(s, eye[0], eye[1]);
            var fov = PipelineModel.PictureEdgesFoveation.Apply(scratch, s, false);
            var now = PipelineModel.StreamEye(s) ?? eye;
            // the mask over the box the stream was sized for: the Vision Pro's compiled view, another headset's declared box
            var maskView = scratch.Kind == HeadsetKind.VisionPro ? (PipelineModel.PictureEdgesFoveation.Last?.View ?? declared) : declared;
            var enc = PipelineModel.MaskEncoding.Apply(scratch, s, maskView);
            // the neural network's input scale (StreamDensity.NeuralScale): over the box the stream was sized for, against the profile's recommended eye (not the user's golden
            // resolution, so a raised one does not raise the network); a headset without a box (a Quest: its resolution is set directly) keeps the cap
            double ns = PipelineModel.StreamDensity.NeuralCap;
            string nsFrom = "a fraction of the resolution, no box";
            if (scratch.Kind == HeadsetKind.VisionPro)
            {
                var nbox = PipelineModel.PictureEdgesFoveation.Last?.View ?? declared;
                var rmN = PipelineModel.RateMapFoveation.Load(PipelineModel.PictureEdgesFoveation.ProfilePath);
                if (nbox != null && rmN?.RecommendedEye != null)
                {
                    ns = PipelineModel.StreamDensity.NeuralScale(now, nbox, rmN.RecommendedEye);
                    nsFrom = "the reference density over the box";
                }
            }
            Json.Set(scratch.Root, PipelineModel.StreamDensity.NeuralScaleKey, ns);
            var nsText = $"neural network scale {ns.ToString("0.000", CultureInfo.InvariantCulture)} ({Math.Round(now[0] * ns)} x {Math.Round(now[1] * ns)} per eye, {nsFrom})";
            log = $"session compiled: {now[0]} x {now[1]} per eye from the golden {chosen[0]} x {chosen[1]}" + (fov != null ? "; " + fov : "") + "; " + enc + "; " + nsText;
            return s;
        }

        /// What the next start would compile; never writes.
        public static Dictionary<string, object> Preview(AppSettings st, double[] declared)
        {
            try { return Build(Session.Load(), declared, out _, out _); }
            catch (Exception e) { Log.Write("WARN", "session preview: " + e.Message); return Session.Load(); }
        }

        /// Before the host starts: takes ALVR's pairing back, compiles, writes config\session.json (atomic). Returns the log line; never throws (a failure is a warning and the
        /// previous session.json stays).
        public static string Compile(AppSettings st, double[] declared)
        {
            try
            {
                var aside = FovForHeadsetKind();
                if (aside != null) Log.Write("INFO", aside);
                var golden = Session.Load();
                AbsorbPairing(golden);
                var s = Build(golden, declared, out var log, out var scratch);
                Json.Save(Paths.Session, s);
                var real = new AppSettings();
                var q = Json.Get(scratch.Root, "video.fov_render_quality");
                bool changed = false;
                if (q != null && Math.Abs(Json.Num(real.Root, "video.fov_render_quality", -1) - Json.Num(scratch.Root, "video.fov_render_quality", -1)) > 1e-9)
                { Json.Set(real.Root, "video.fov_render_quality", q); changed = true; }
                // 1.4: the box the headset app declares (the host sends it), a derived value like the render quality
                var cb = Json.Get(scratch.Root, "video.client_box"); var cbReal = Json.Get(real.Root, "video.client_box");
                string S(object o) => o == null ? "" : Json.Serialize(o);
                if (S(cb) != S(cbReal)) { if (cb != null) Json.Set(real.Root, "video.client_box", cb); else Json.Remove(real.Root, "video.client_box"); changed = true; }
                // 1.4-foundation: the mask the encoder takes (F3), derived like the box
                var em = Json.Get(scratch.Root, PipelineModel.MaskEncoding.Key); var emReal = Json.Get(real.Root, PipelineModel.MaskEncoding.Key);
                if (S(em) != S(emReal)) { if (em != null) Json.Set(real.Root, PipelineModel.MaskEncoding.Key, em); else Json.Remove(real.Root, PipelineModel.MaskEncoding.Key); changed = true; }
                // 1.5.4: the neural network's input scale (StreamDensity.NeuralScale), derived like the render quality
                var nsk = PipelineModel.StreamDensity.NeuralScaleKey;
                var ns = Json.Get(scratch.Root, nsk);
                if (ns != null && Math.Abs(Json.Num(real.Root, nsk, -1) - Json.Num(scratch.Root, nsk, -1)) > 1e-9) { Json.Set(real.Root, nsk, ns); changed = true; }
                if (changed) real.Save();
                return log ?? "session compiled (no stream size known yet)";
            }
            catch (Exception e) { Log.Write("WARN", "session compile failed: " + e.Message); return null; }
        }

        /// 1.5.2 (owner, 2026-11-27): the field-of-view restriction, and with it the mask of its profile, is the Vision Pro's. A Quest or another headset runs on its own view (Meta
        /// calibrates it): with one paired, a restriction in the settings is set aside under video.fov_set_aside, kept for the Vision Pro, which gets it back when it is paired again.
        /// Here, at every compile (each streamer start and the wizard's pairing), so a settings file carried over from a Vision Pro cannot reach another headset (field, 2026-11-27:
        /// the Vision Pro's restriction was told to the Quest's games and its mask hid 71 % of the Quest's stream). Returns the log line, null when nothing changed.
        static readonly string[] FovKeys = { "fov_override", "fov_outer", "fov_inner", "fov_upper", "fov_lower", "fov_profile", "fov_for", "fov_for_headset", "fov_override_right" };
        public static string FovForHeadsetKind()
        {
            var st = new AppSettings();
            var kind = st.Kind;
            if (kind == HeadsetKind.None) return null;
            var stash = Json.Get(st.Root, "video.fov_set_aside") as Dictionary<string, object>;
            if (kind != HeadsetKind.VisionPro && st.FovOverride)
            {
                var keep = new Dictionary<string, object>();
                foreach (var k in FovKeys) { var v = Json.Get(st.Root, "video." + k); if (v != null) keep[k] = v; Json.Remove(st.Root, "video." + k); }
                Json.Set(st.Root, "video.fov_set_aside", keep);
                st.Save();
                return $"field of view: the restriction is the Vision Pro's; {st.HeadsetName} runs on its own view (the restriction is kept for the Vision Pro)";
            }
            if (kind == HeadsetKind.VisionPro && stash != null)
            {
                if (!st.FovOverride) foreach (var kv in stash) Json.Set(st.Root, "video." + kv.Key, kv.Value);   // a restriction chosen since wins
                Json.Remove(st.Root, "video.fov_set_aside");
                st.Save();
                return st.FovOverride ? "field of view: the Vision Pro's restriction is back" : null;
            }
            return null;
        }

        /// A headset ALVR trusted while the streamer ran is in the live file only: taken into the golden master (as Disconnected) when the live file is newer than the master
        /// (a pairing made in a window after that wins).
        static void AbsorbPairing(Dictionary<string, object> golden)
        {
            if (!File.Exists(Paths.Session) || File.GetLastWriteTimeUtc(Paths.Session) <= File.GetLastWriteTimeUtc(Paths.SessionBase)) return;
            var live = Json.Get(Json.Load(Paths.Session), "client_connections") as Dictionary<string, object>;
            if (live == null || live.Count == 0) return;
            var cc = Json.Parse(Json.Serialize(new Dictionary<string, object> { ["c"] = live }))["c"] as Dictionary<string, object>;
            foreach (var v in cc.Values) if (v is Dictionary<string, object> c && c.ContainsKey("connection_state")) c["connection_state"] = "Disconnected";
            if (Json.Serialize(cc) == Json.Serialize(Json.Get(golden, "client_connections"))) return;
            golden["client_connections"] = cc;
            Session.Save(golden);
            Log.Write("INFO", "session: the pairing ALVR made while the streamer ran was taken into session.base.json");
        }
    }
}
