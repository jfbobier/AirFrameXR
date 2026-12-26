//! ALVR's client statistics, aggregated per window (status lines every 10 s, encoder_stats every 2 s, benchmark steps), and the headset's
//! own count of the display periods it repeated. Fed by logs.rs: server_core's typed records (`alvr_record`), and the headset's `va_ticks` log line.
use crate::logs::{self, debug_file_line, qpc_now, Level};
use serde_json::{json, Value};

#[derive(Default, Clone)]
pub(crate) struct Agg {
    n: u32,
    total: f64,
    game: f64,
    compositor: f64,
    encoder: f64,
    network: f64,
    decoder: f64,
    decoder_queue: f64,
    client_compositor: f64,
    vsync_queue: f64,
    client_frame_s: f64, // sum of 1 / client_fps over the samples with a sane value (client_n)
    client_n: u32,
    vsync_n: u32,        // samples with a sane vsync_queue (the client's unsigned subtraction can wrap to ~3e10 ms)
    vsync_late: u32,     // samples whose vsync_queue wrapped: the client finished its frame after the vsync it aimed at
    since: Option<std::time::Instant>, // first sample of the window
    server_fps: f64,
    throughputs: Vec<f64>, // bit/s per sample: the window reports their median (see window_json: one frame presented right after another gives an absurd ratio)
    bitrates: Vec<f64>,
    lat_n: u32,          // samples whose latency fields are sane (the others are outliers, see Sample::is_outlier)
    outliers: u32,
    totals: Vec<f64>,    // seconds, per sane sample: the window reports their median, a few garbage samples cannot move it
    encoders: Vec<f64>,
    networks: Vec<f64>,
    decoders: Vec<f64>,
}

/// One client frame's statistics (seconds, fps, bits per second).
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Sample {
    pub(crate) total: f64, pub(crate) game: f64, pub(crate) compositor: f64, pub(crate) encoder: f64, pub(crate) network: f64, pub(crate) decoder: f64, pub(crate) decoder_queue: f64,
    pub(crate) client_compositor: f64, pub(crate) vsync_queue: f64, pub(crate) client_fps: f64, pub(crate) server_fps: f64, pub(crate) throughput_bps: f64, pub(crate) bitrate_bps: f64,
}

impl Sample {
    /// A duration that went negative and wrapped (a re-stamped or generated frame whose timestamps do not pair with the client's) reads as years:
    /// any component outside 0..2 s or a total above 5 s is not a latency, it is garbage (Lies of P showed 4 958 802 102 ms on the streamer).
    pub(crate) fn is_outlier(&self) -> bool {
        let bad = |x: f64| !(0.0..=2.0).contains(&x);
        bad(self.game) || bad(self.compositor) || bad(self.encoder) || bad(self.network) || bad(self.decoder) || bad(self.decoder_queue) || bad(self.client_compositor)
            || !(0.0..=5.0).contains(&self.total)
    }
}

pub(crate) fn median(v: &mut Vec<f64>) -> Option<f64> {
    if v.is_empty() { return None; }
    crate::stats::sort_f64(v);
    Some(v[v.len() / 2])
}

/// the first outliers of a run are kept raw in the debug folder to find where they come from
static OUTLIER_LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

const ZERO: Agg = Agg {
    n: 0, total: 0.0, game: 0.0, compositor: 0.0, encoder: 0.0, network: 0.0, decoder: 0.0, decoder_queue: 0.0,
    client_compositor: 0.0, vsync_queue: 0.0, client_frame_s: 0.0, client_n: 0, vsync_n: 0, vsync_late: 0, since: None, server_fps: 0.0, throughputs: Vec::new(), bitrates: Vec::new(),
    lat_n: 0, outliers: 0, totals: Vec::new(), encoders: Vec::new(), networks: Vec::new(), decoders: Vec::new(),
};
/// Windows: 0 = encoder_stats (2 s), 1 = status (10 s), 2 = benchmark step (filled only while the network benchmark measures a step:
/// nothing takes it otherwise, and its per-frame lists grew for the whole session until 1.5.4).
static BENCH_WINDOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WINDOWS: std::sync::Mutex<[Agg; 3]> = std::sync::Mutex::new([ZERO, ZERO, ZERO]);
static PACKETS_LOST_TOTAL: std::sync::Mutex<usize> = std::sync::Mutex::new(0);
/// the headset's own count: frames it displayed, and display periods it had to repeat (a gap between displayed frames of more than
/// 1.5 periods = that many periods without a new frame); cumulative, for the automatic level's verdict on "generation off"
static CLIENT_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static CLIENT_MISSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The gaps between two displayed frames, in display periods, binned (1.3.10, read-only): below 0.75, about 1, 1.25 to 1.75 (not a whole
/// number of periods: a late frame, not a skipped refresh), about 2, 2.25 to 3.25, above 3.25. One line per minute in the game's run log, so
/// "headset repeated" can be checked against what the gaps really are. See `gap_bin`.
static GAP_BINS: [std::sync::atomic::AtomicU64; 6] = [
    std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0),
    std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0), std::sync::atomic::AtomicU64::new(0),
];
static GAP_LOGGED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Bin of a gap `ratio` display periods long (see GAP_BINS). The edges sit halfway between whole periods, so a gap of 2 periods with a
/// millisecond of jitter is still "about 2", and 1.5 periods (a late frame, no skipped refresh) has a bin of its own.
fn gap_bin(ratio: f64) -> usize {
    if ratio < 0.75 { 0 } else if ratio < 1.25 { 1 } else if ratio < 1.75 { 2 } else if ratio < 2.25 { 3 } else if ratio < 3.25 { 4 } else { 5 }
}

/// Once a minute while frames arrive: the bins since the last line, with the repeat share they imply (whole periods skipped, counted from the
/// "about 2" and later bins) and the share of irregular gaps (1.25 to 1.75 periods).
fn log_gap_bins() {
    let mut last = GAP_LOGGED.lock().unwrap();
    let now = std::time::Instant::now();
    let due = match *last { Some(t) => now.duration_since(t).as_secs() >= 60, None => { *last = Some(now); false } };
    if !due { return; }
    *last = Some(now);
    let b: Vec<u64> = GAP_BINS.iter().map(|a| a.swap(0, std::sync::atomic::Ordering::Relaxed)).collect();
    let n: u64 = b.iter().sum();
    if n == 0 { return; }
    let skipped = b[3] + 2 * b[4] + 3 * b[5];   // periods without a new frame, from the whole-period bins (the >3.25 bin counted as 3 at least)
    // in the running game's log only (it was a third of the main log's lines in a real session)
    logs::run_line(Level::Info, "host", format!(
        "client frame gaps (display periods) over the last minute, {n} frames: <0.75 {}, ~1 {}, 1.25-1.75 {} ({:.1} %, late but not skipped), ~2 {}, 2.25-3.25 {}, >3.25 {}; periods skipped {:.1} % of periods shown",
        b[0], b[1], b[2], 100.0 * b[2] as f64 / n as f64, b[3], b[4], b[5], 100.0 * skipped as f64 / (n + skipped) as f64));
}

/// The headset's own display-tick counts (1.3.10): the visionOS and the Quest client each send a `va_ticks {...}` line through the client log every 10 s:
/// what each of its display ticks showed (`fresh` = a new frame; `resubmit`, `reprojected`, `none` = the same frame again or nothing; `drops` = frames its
/// decoder queue discarded). This is what "headset repeated" is made of when it is there; the gaps between reported frames (above) are the fallback
/// for a client that does not send it (stock ALVR, an older build). One definition on both platforms: repeated = (resubmit + reprojected + none) / ticks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ticks {
    pub(crate) client: String,
    pub(crate) secs: f64,
    pub(crate) ticks: u64,
    pub(crate) fresh: u64,
    pub(crate) resubmit: u64,
    pub(crate) reprojected: u64,
    pub(crate) none: u64,
    pub(crate) drops: u64,
    detail: String,
}

// Quest reports CPU time through swapchain release. It cannot measure GPU
// completion from this clock. A valid window may have no matched timestamps.
fn quest_performance(value: &Value, fresh: u64, drops: u64, none: u64) -> Option<String> {
    let count = |key: &str| value[key].as_u64();
    let ms = |key: &str| count(key).map(|us| us as f64 / 1000.);
    let (samples, late, timed) = (count("samples")?, count("late")?, count("timed")?);
    let (trims, overflow) = (count("trims")?, count("overflow")?);
    if samples > timed || late > timed || timed > fresh || trims.checked_add(overflow)? > drops {
        return None;
    }
    let mut text = format!(", wait avg {:.2} ms", ms("wait_us")?);
    if samples > 0 {
        text.push_str(&format!(
            ", p95 decode {:.1} ms, queue {:.1} ms, CPU submit {:.1} ms ({samples} matched)",
            ms("decode95_us")?, ms("queue95_us")?, ms("submit95_us")?));
    } else {
        text.push_str(", no matched timings");
    }
    text.push_str(&format!(", late {late}/{timed}, trims {trims}, overflow {overflow}"));
    // Older Quest builds only report timings. Ignore incomplete or inconsistent
    // direct-sampling counters without losing the rest of the report.
    if let (Some(direct), Some(errors), Some(peak), Some(waits)) =
        (count("direct"), count("import_errors"), count("in_flight"), count("gpu_waits"))
    {
        if direct == fresh && errors <= none && waits <= direct && peak <= u32::MAX as u64
            && (peak == 0) == (direct == 0)
        {
            text.push_str(&format!(
                ", direct {direct}, import errors {errors}, peak in flight {peak}, GPU waits {waits}"));
        }
    }
    Some(text)
}

fn performance(value: &Value) -> Option<String> {
    let number = |k: &str| value[k].as_u64();
    let ms = |k: &str| number(k).map(|us| us as f64 / 1000.0);
    let q = number("q")?;
    let quality = if q == 0 { String::new() } else { format!(", quality {q}%") };
    Some(format!(
        ", wait avg {:.2} ms, GPU p95 {:.1} ms, past deadline {}/{}, past presentation {}, full {}, catch-up {}, reuse {}{}",
        ms("wait_us")?, ms("gpu95_us")?, number("miss")?, number("samples")?, number("late")?,
        number("full")?, number("catchup")?, number("reuse")?, quality))
}

impl Ticks {
    /// Share of the ticks that did not show a new frame (0 when no tick was counted).
    pub(crate) fn repeated(&self) -> f64 {
        if self.ticks == 0 { 0.0 } else { (self.ticks.saturating_sub(self.fresh)) as f64 / self.ticks as f64 }
    }
}

/// The `va_ticks` line inside a client log message ("Client name: [error] va_ticks {...}" or the bare line), None when the message has none or it is not valid.
pub(crate) fn parse_ticks(msg: &str) -> Option<Ticks> {
    let at = msg.find("va_ticks {")?;
    let v: Value = serde_json::from_str(msg[at + "va_ticks ".len()..].trim()).ok()?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    // Keep one line per window. Accept numbers only. A missing or malformed
    // extension has no bearing on the baseline repeated-tick counters.
    let mut detail = if v["client"] == "quest" {
        quest_performance(&v["perf"], n("fresh"), n("drops"), n("none"))
    } else {
        performance(&v["perf"])
    }.unwrap_or_default();
    if let Some(saved) = v["retained_real"].as_u64().filter(|_| !detail.is_empty()) {
        detail.push_str(&format!(", retained real {saved}"));
    }
    let t = Ticks { detail, client: v["client"].as_str().unwrap_or("?").to_string(), secs: v["t"].as_f64().unwrap_or(0.0), ticks: n("ticks"), fresh: n("fresh"),
        resubmit: n("resubmit"), reprojected: n("reprojected"), none: n("none"), drops: n("drops") };
    // the counts must add up (a client that miscounts must not move the figure)
    if t.ticks == 0 || t.fresh.checked_add(t.resubmit)?.checked_add(t.reprojected)?.checked_add(t.none)? != t.ticks || t.secs <= 0.0 { return None; }
    Some(t)
}

static TICKS_TOTAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static TICKS_FRESH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// the gap-based counters when the first `va_ticks` window arrived: the figure continues from there, so the totals never jump (a run's baseline may predate it)
static TICKS_ANCHOR: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

/// A `va_ticks` window arrived: counted, and one line in the run's log.
pub(crate) fn ticks(t: &Ticks) {
    use std::sync::atomic::Ordering::Relaxed;
    {
        let mut a = TICKS_ANCHOR.lock().unwrap();
        if a.is_none() {
            *a = Some((CLIENT_FRAMES.load(Relaxed), CLIENT_MISSED.load(Relaxed)));
        }
    }
    TICKS_TOTAL.fetch_add(t.ticks, Relaxed);
    TICKS_FRESH.fetch_add(t.fresh, Relaxed);
    logs::run_line(Level::Info, "client", format!(
        "headset ticks ({}): {:.0} s, {} ticks, {:.1} % without a new frame (resubmit {}, reprojected {}, none {}), {} frames dropped by its queue{}",
        t.client, t.secs, t.ticks, 100.0 * t.repeated(), t.resubmit, t.reprojected, t.none, t.drops, t.detail));
}

/// (frames the headset displayed new, display ticks that showed no new frame) so far: from the headset's own tick counts when it sends them, else from the gaps between
/// the frames it reported.
pub(crate) fn client_frames_missed() -> (u64, u64) {
    use std::sync::atomic::Ordering::Relaxed;
    match *TICKS_ANCHOR.lock().unwrap() {
        Some((f0, m0)) => {
            let (total, fresh) = (TICKS_TOTAL.load(Relaxed), TICKS_FRESH.load(Relaxed));
            (f0 + fresh, m0 + total.saturating_sub(fresh))
        }
        None => (CLIENT_FRAMES.load(Relaxed), CLIENT_MISSED.load(Relaxed)),
    }
}


impl Agg {
    fn add(&mut self, x: &Sample) {
        self.n += 1;
        self.since.get_or_insert_with(std::time::Instant::now);
        if x.is_outlier() {
            self.outliers += 1;
        } else {
            self.lat_n += 1;
            self.total += x.total;
            self.game += x.game;
            self.compositor += x.compositor;
            self.encoder += x.encoder;
            self.network += x.network;
            self.decoder += x.decoder;
            self.decoder_queue += x.decoder_queue;
            self.client_compositor += x.client_compositor;
            self.totals.push(x.total);
            self.encoders.push(x.encoder);
            self.networks.push(x.network);
            self.decoders.push(x.decoder);
        }
        if (0.0..1.0).contains(&x.vsync_queue) {
            self.vsync_queue += x.vsync_queue;
            self.vsync_n += 1;
        } else {
            self.vsync_late += 1;
        }
        // client_fps is per frame (1 / gap between two displayed frames): average the gaps, not the rates, which
        // overweighted short gaps; 0 and absurd values (1704 fps seen) are dropped
        if x.client_fps > 1.0 && x.client_fps < 500.0 {
            self.client_frame_s += 1.0 / x.client_fps;
            self.client_n += 1;
        }
        self.server_fps += x.server_fps;
        self.throughputs.push(x.throughput_bps);
        self.bitrates.push(x.bitrate_bps);
    }
}

pub(crate) fn graph(g: &alvr_events::GraphStatistics) {
    let x = Sample {
        total: g.total_pipeline_latency_s as f64, game: g.game_time_s as f64, compositor: g.server_compositor_s as f64, encoder: g.encoder_s as f64,
        network: g.network_s as f64, decoder: g.decoder_s as f64, decoder_queue: g.decoder_queue_s as f64, client_compositor: g.client_compositor_s as f64,
        vsync_queue: g.vsync_queue_s as f64, client_fps: g.client_fps as f64, server_fps: g.server_fps as f64, throughput_bps: g.throughput_bps as f64, bitrate_bps: g.bitrate_bps as f64,
    };
    if x.is_outlier() && OUTLIER_LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 10 {
        debug_file_line("client_stats_outliers.jsonl", &format!("{{\"t\":{:.6},\"sample\":\"{:?}\"}}", qpc_now(), x));
    }
    let bench = BENCH_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
    for (w, a) in WINDOWS.lock().unwrap().iter_mut().enumerate() {
        if w < 2 || bench {
            a.add(&x);
        }
    }
    let g = &x;
    if g.client_fps > 1.0 && g.client_fps < 500.0 {
        let gap_s = 1.0 / g.client_fps;
        let period_s = crate::phase::period_ns() as f64 / 1e9;
        CLIENT_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        GAP_BINS[gap_bin(gap_s / period_s)].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        log_gap_bins();
        if gap_s > 1.5 * period_s {
            CLIENT_MISSED.fetch_add(((gap_s / period_s).round() as u64).saturating_sub(1), std::sync::atomic::Ordering::Relaxed);
        }
    }
}

pub(crate) fn summary(s: &alvr_events::StatisticsSummary) {
    *PACKETS_LOST_TOTAL.lock().unwrap() = s.packets_lost_total;
}

pub(crate) fn packets_lost_total() -> usize {
    *PACKETS_LOST_TOTAL.lock().unwrap()
}

/// The network benchmark starts measuring a bitrate step: the benchmark window empties and fills from now on.
pub(crate) fn bench_window_start() {
    BENCH_WINDOW.store(true, std::sync::atomic::Ordering::Relaxed);
    take(2);
}

/// The benchmark window since `bench_window_start` (as `take`), which then stops filling until the next step starts.
pub(crate) fn bench_window_take() -> Option<Value> {
    BENCH_WINDOW.store(false, std::sync::atomic::Ordering::Relaxed);
    take(2)
}

/// Averages of window `w` since its last take (milliseconds, fps, Mbps), then resets it. None if no client statistics arrived.
pub(crate) fn take(w: usize) -> Option<Value> {
    let a = std::mem::take(&mut WINDOWS.lock().unwrap()[w]);
    window_json(a)
}

/// The window as JSON. Latency figures are medians of the sane samples (None = null when every sample was an outlier); `latency_outliers` counts the dropped ones.
fn window_json(mut a: Agg) -> Option<Value> {
    if a.n == 0 {
        return None;
    }
    let lat_n = a.lat_n.max(1) as f64;
    let lat = |x: f64| -> Value { if a.lat_n > 0 { json!((x / lat_n * 1000.0 * 100.0).round() / 100.0) } else { Value::Null } };
    let med = |v: &mut Vec<f64>| -> Value { median(v).map(|m| json!((m * 1000.0 * 100.0).round() / 100.0)).unwrap_or(Value::Null) };
    let (total_ms, encode_ms, network_ms, decode_ms) = (med(&mut a.totals), med(&mut a.encoders), med(&mut a.networks), med(&mut a.decoders));
    let n = a.n as f64;
    let r1 = |x: f64| (x * 10.0).round() / 10.0;
    // ALVR's per-frame rate is the frame's bits over the gap since the previous frame was presented, the gap floored at 1 us: two frames
    // presented back to back give a sample of 1e5 Mbit/s, and one such sample moved the mean of a 77 min Dead Space run to 6801 Mbps
    // (ALVR's own per-second rate said 220-290 for a 275 Mbps stream, 2026-11-09). The median is not moved by a handful of them.
    let mbps = |v: &mut Vec<f64>| median(v).map(|m| r1(m / 1e6)).unwrap_or(0.0);
    let client_fps = if a.client_n > 0 { r1(a.client_n as f64 / a.client_frame_s) } else { 0.0 };
    let vsync_queue_ms = if a.vsync_n > 0 { (a.vsync_queue / a.vsync_n as f64 * 1000.0 * 100.0).round() / 100.0 } else { 0.0 };
    // frames the headset reported as displayed, per second of window (frames it skipped never report)
    let secs = a.since.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
    let displayed_fps = if secs > 0.5 { r1(n / secs) } else { client_fps };
    Some(json!({
        "samples": a.n,
        "latency_outliers": a.outliers,
        "total_latency_ms": total_ms, "game_ms": lat(a.game), "server_compositor_ms": lat(a.compositor),
        "encode_ms": encode_ms, "network_ms": network_ms, "decode_ms": decode_ms,
        "decoder_queue_ms": lat(a.decoder_queue), "client_compositor_ms": lat(a.client_compositor), "vsync_queue_ms": vsync_queue_ms, "vsync_late": a.vsync_late,
        "client_fps": client_fps, "displayed_fps": displayed_fps, "server_fps": (a.server_fps / n * 10.0).round() / 10.0,
        "throughput_mbps": mbps(&mut a.throughputs), "bitrate_mbps": mbps(&mut a.bitrates),
    }))
}

#[cfg(test)]
mod tests {
    #[test]
    fn quest_ticks_accept_optional_cpu_timings_and_keep_basic_counts() {
        let mut window = serde_json::json!({
            "client":"quest", "t":10, "ticks":900, "fresh":890, "none":10, "drops":3
        });
        let read = |v: &serde_json::Value| super::parse_ticks(&format!("Client Quest: va_ticks {v}")).unwrap();
        let basic = read(&window);
        assert!(basic.detail.is_empty());
        window["perf"] = serde_json::json!({
            "wait_us":503,"samples":870,"decode95_us":4100,"queue95_us":900,"submit95_us":1200,
            "late":2,"timed":890,"trims":1,"overflow":2
        });
        let rich = read(&window);
        assert_eq!(rich.repeated(), basic.repeated());
        assert!(rich.detail.contains("p95 decode 4.1 ms, queue 0.9 ms, CPU submit 1.2 ms (870 matched)"));
        assert!(rich.detail.ends_with("late 2/890, trims 1, overflow 2"));
        let mut direct = window.clone();
        direct["perf"]["direct"] = 890.into();
        direct["perf"]["import_errors"] = 1.into();
        direct["perf"]["in_flight"] = 3.into();
        direct["perf"]["gpu_waits"] = 2.into();
        assert!(read(&direct).detail.ends_with("direct 890, import errors 1, peak in flight 3, GPU waits 2"));
        for (key, bad) in [("direct", 891), ("import_errors", 11), ("in_flight", 0), ("gpu_waits", 891)] {
            let mut corrupt = direct.clone();
            corrupt["perf"][key] = bad.into();
            assert_eq!(read(&corrupt), rich);
            corrupt["perf"][key] = serde_json::Value::Null;
            assert_eq!(read(&corrupt), rich);
        }
        for k in ["samples","late","timed","trims","overflow","decode95_us","queue95_us","submit95_us","wait_us"] {
            let mut bad = window.clone();
            bad["perf"][k] = serde_json::Value::Null;
            assert_eq!(read(&bad), basic);
        }
        window["perf"]["late"] = 891.into();
        assert_eq!(read(&window), basic);
        window["perf"] = serde_json::json!({"wait_us":1500,"samples":0,"timed":0,"late":0,"trims":0,"overflow":0});
        assert!(read(&window).detail.contains("no matched timings"));
    }

    #[test]
    fn va_ticks_line_is_parsed_and_checked() {
        let line = "Client Vision Pro: [error] va_ticks {\"v\":1,\"client\":\"visionos\",\"t\":10.01,\"ticks\":1000,\"fresh\":960,\"resubmit\":10,\"reprojected\":20,\"none\":10,\"drops\":3}";
        let t = super::parse_ticks(line).unwrap();
        assert_eq!((t.client.as_str(), t.ticks, t.fresh, t.drops), ("visionos", 1000, 960, 3));
        assert!((t.repeated() - 0.04).abs() < 1e-9);
        assert!(t.detail.is_empty());
        let perf = r#""perf":{"wait_us":503,"gpu95_us":1300,"samples":990,"miss":3,"late":1,"full":32,"catchup":1,"reuse":20,"q":95}"#;
        let rich = line.replace("\"drops\":3", &format!("\"drops\":3,{perf}"));
        let parsed = super::parse_ticks(&rich).unwrap();
        assert!(parsed.detail.contains("wait avg 0.50 ms, GPU p95 1.3 ms, past deadline 3/990"));
        assert!(parsed.detail.ends_with("quality 95%"));
        assert_eq!(parsed.repeated(), t.repeated());
        let bad = rich.replace("1300", "\"oops\"");
        assert_eq!(super::parse_ticks(&bad).unwrap(), t);
        // counts that do not add up, an empty window, or no line at all
        assert!(super::parse_ticks("va_ticks {\"t\":10,\"ticks\":10,\"fresh\":5,\"none\":1}").is_none());
        assert!(super::parse_ticks("va_ticks {\"t\":10,\"ticks\":0}").is_none());
        assert!(super::parse_ticks("Client x: [info] hello").is_none());
    }

    use super::*;

    #[test]
    fn gap_bins_sit_between_whole_periods() {
        // 100 Hz: a 20 ms gap with a millisecond of jitter is still "about 2" periods, a 15 ms one is a late frame, not a skipped refresh
        let p = 10.0;
        assert_eq!(gap_bin(9.9 / p), 1);
        assert_eq!(gap_bin(20.9 / p), 3);
        assert_eq!(gap_bin(19.0 / p), 3);
        assert_eq!(gap_bin(15.0 / p), 2);
        assert_eq!(gap_bin(17.4 / p), 2);
        assert_eq!(gap_bin(30.0 / p), 4);
        assert_eq!(gap_bin(80.0 / p), 5);
        assert_eq!(gap_bin(3.0 / p), 0);
    }

    fn clean(total_ms: f64) -> Sample {
        Sample { total: total_ms / 1000.0, game: 0.011, compositor: 0.002, encoder: 0.006, network: 0.009, decoder: 0.014, decoder_queue: 0.003, client_compositor: 0.002,
                 vsync_queue: 0.004, client_fps: 90.0, server_fps: 90.0, throughput_bps: 1.2e8, bitrate_bps: 1.2e8 }
    }
    fn window(samples: &[Sample]) -> Value {
        let mut a = ZERO;
        for s in samples { a.add(s); }
        window_json(a).unwrap()
    }

    #[test]
    fn clean_samples_are_unchanged() {
        let w = window(&[clean(50.0), clean(52.0), clean(54.0)]);
        assert_eq!(w["latency_outliers"], 0);
        assert_eq!(w["total_latency_ms"].as_f64().unwrap(), 52.0);
        assert_eq!(w["encode_ms"].as_f64().unwrap(), 6.0);
        assert_eq!(w["decode_ms"].as_f64().unwrap(), 14.0);
    }

    #[test]
    fn a_wrapped_duration_is_dropped_and_counted() {
        let mut bad = clean(50.0);
        bad.total = 4_958_802.102;   // seconds: the streamer showed 4 958 802 102 ms
        bad.encoder = 137.0;
        let w = window(&[clean(50.0), bad, clean(52.0), bad, clean(54.0)]);
        assert_eq!(w["latency_outliers"], 2);
        assert_eq!(w["samples"], 5);
        assert_eq!(w["total_latency_ms"].as_f64().unwrap(), 52.0);
        assert_eq!(w["encode_ms"].as_f64().unwrap(), 6.0);
        assert!(w["game_ms"].as_f64().unwrap() < 12.0);
    }

    #[test]
    fn a_negative_component_is_an_outlier() {
        let mut bad = clean(50.0);
        bad.network = -0.001;
        assert!(bad.is_outlier());
        let mut slow = clean(50.0);
        slow.total = 5.5;
        assert!(slow.is_outlier());
        assert!(!clean(200.0).is_outlier());
    }

    #[test]
    fn a_few_absurd_rates_do_not_move_the_bitrate() {
        // 2000 frames at 275 Mbit/s and 5 presented back to back (1 us gap: 1e11 bit/s)
        let mut v: Vec<Sample> = (0..2000).map(|_| { let mut s = clean(50.0); s.bitrate_bps = 2.75e8; s.throughput_bps = 2.7e8; s }).collect();
        for _ in 0..5 { let mut s = clean(50.0); s.bitrate_bps = 1.0e11; s.throughput_bps = 1.0e11; v.push(s); }
        let w = window(&v);
        assert_eq!(w["bitrate_mbps"].as_f64().unwrap(), 275.0);
        assert_eq!(w["throughput_mbps"].as_f64().unwrap(), 270.0);
    }

    #[test]
    fn a_window_of_outliers_reports_no_latency() {
        let mut bad = clean(50.0);
        bad.decoder = 3.0e9;
        let w = window(&[bad, bad]);
        assert_eq!(w["latency_outliers"], 2);
        assert!(w["total_latency_ms"].is_null() && w["game_ms"].is_null() && w["decode_ms"].is_null());
        assert!(w["displayed_fps"].as_f64().is_some());   // the frame counts still stand
    }
}
