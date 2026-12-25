//! CPU-only comparison of scheduling policies. See docs/GOVERNOR_MODES.md and docs/GOVERNOR_PREDICT.md.
use airframexr_governor::{
    floor::{Fixes, Floor},
    governor::{Governor, Method, Recovery, Strategy, Tuning},
    metrics, outcomes,
    scenario::{self, Dist, Scenario},
    sim::{
        display::{self, Condition, Model, Trace},
        Headset, Policy,
    },
};
use std::{
    env, fs,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

/// `--arms a,b+c,...` with `--panel policy`: the candidate changes to today's rules (floor::Fixes), paired against `fifo`.
static ARMS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// One arm of `--arms`: `fifo` (today's rules), `center` (OFF only), `bridge` (x2 only), or candidate changes joined by `+`:
/// warm, hostsync (10 s apart), trim (host resync on every passed-over frame), shimsync (10 s apart), shimfast (every time),
/// waitN (the generation's arrival wait, N ms).
fn fixes_arm(arm: &str, sc: &Scenario) -> Option<Box<dyn Policy>> {
    let m = sc.ticks_per_frame;
    match arm {
        "fifo" => return Some(Box::new(Floor::with_phase_settling(m))),
        "v210" => return (m > 1).then(|| Box::new(Floor::with_fixes(m, Fixes::v2_1_0(sc.period_ms, m))) as Box<dyn Policy>),
        "v211" => return (m > 1).then(|| Box::new(Floor::with_fixes(m, Fixes::v2_1_1(sc.period_ms, m))) as Box<dyn Policy>),
        "center" => return (m == 1).then(|| Box::new(Governor::predictive(1, sc.period_ms, Method::Center)) as Box<dyn Policy>),
        "bridge" => return (m == 2).then(|| Box::new(Governor::local_host(sc.period_ms)) as Box<dyn Policy>),
        // the other generation-off controllers of docs/GOVERNOR_PREDICT.md, for comparison with Center
        "phase" | "latch" | "sync" | "direct" | "elastic" => return (m == 1).then(|| policy(arm, sc)),
        _ => {}
    }
    // only the envelope, the running start and the late pick apply to generation off
    if m == 1
        && (arm.starts_with("v210+")
            || !arm.split('+').any(|p| p.starts_with("dec") || p.starts_with("env") || p.starts_with("pm") || p.starts_with("rs") || p.starts_with("lp")))
    {
        return None;
    }
    // the late pick acts with generation off only
    if m > 1 && arm.split('+').all(|p| p.starts_with("lp")) {
        return None;
    }
    // v210+... / v211+...: what 2.1.0 / 2.1.1 ships, with the parts after it changed
    let (mut x, parts) = if let Some(rest) = arm.strip_prefix("v210+") {
        (Fixes::v2_1_0(sc.period_ms, m), rest)
    } else if let Some(rest) = arm.strip_prefix("v211+") {
        (Fixes::v2_1_1(sc.period_ms, m), rest)
    } else {
        (Fixes::default(), arm)
    };
    for part in parts.split('+') {
        match part {
            "warm" => x.warm = true,
            "warmc" => (x.warm, x.warm_capped) = (true, true),
            "inorder" => x.in_order = true,
            w if w.starts_with("rs") => x.running_start_ms = Some(w[2..].parse::<f64>().expect("rsN: N/10 ms") / 10.),
            "noslide" => x.no_slide = true,
            "noresend" => x.no_resend = true,
            "nosync" => (x.host_resync, x.shim_resync) = (false, false),
            "notrim" => x.trim_periods = None,
            // bleedT[-H[-C]]: OFXR's phase trim, slack target T/10 ms over H rendered frames (3), steps of at most C/10 ms (20);
            // T = r: the resync's headroom (the release moves only while the queue stands)
            w if w.starts_with("bleed") => {
                let mut it = w[5..].split('-');
                let t = it.next().expect("bleedT");
                if t == "r" {
                    (x.bleed_standing, x.bleed_target_ms) = (true, Some(0.));
                } else {
                    x.bleed_target_ms = Some(t.parse::<f64>().expect("bleedT: T/10 ms") / 10.);
                }
                x.bleed_heads = it.next().map_or(3, |n| n.parse().expect("bleedT-H"));
                x.bleed_cap_ms = it.next().map(|c| c.parse::<f64>().expect("bleedT-H-C: C/10 ms") / 10.);
            }
            // lpN: the late pick's window, N/10 ms (generation off)
            w if w.starts_with("lp") => x.late_pick_ms = Some(w[2..].parse::<f64>().expect("lpN: N/10 ms") / 10.),
            // trimmN: the multiplier less N/100 periods (x2 1.53, x3 2.53 for trimm47)
            w if w.starts_with("trimm") => x.trim_periods = Some(m as f64 - w[5..].parse::<f64>().expect("trimmN") / 100.),
            w if w.starts_with("trim") && w.len() > 4 => x.trim_periods = Some(w[4..].parse::<f64>().expect("trimN: N/100 periods") / 100.),
            "hostsync" => (x.host_resync, x.resync_gap_ms) = (true, 10_000.),
            "trim" => (x.host_resync, x.resync_gap_ms) = (true, 0.),
            "shimsync" => (x.shim_resync, x.resync_gap_ms) = (true, 10_000.),
            "shimfast" => (x.shim_resync, x.resync_gap_ms) = (true, 0.),
            // decN: envelope decay N/10 ms per frame; envN-Q: quantile Q % of the last N samples
            w if w.starts_with("pm") => x.phase_margin_ms = Some(w[2..].parse().expect("pmN: N ms")),
            w if w.starts_with("dec") => x.env_decay_ms = Some(w[3..].parse::<f64>().expect("decN") / 10.),
            w if w.starts_with("env") => {
                let (n, q) = w[3..].split_once('-').expect("envN-Q");
                x.env_window = n.parse().expect("envN");
                x.env_quantile = q.parse::<f64>().expect("Q") / 100.;
            }
            w if w.starts_with("waitp") => x.arrival_wait_ms = Some(sc.period_ms * w[5..].parse::<f64>().expect("waitpN: N % of the period") / 100.),
            w if w.starts_with("wait") => x.arrival_wait_ms = Some(w[4..].parse().expect("waitN: N ms")),
            // headroom resyncs: hN / sN = host / shim action after N standing frames; safety in ms after a dash (h45-1)
            w if w.starts_with('h') || w.starts_with('s') => {
                let (n, safety) = w[1..].split_once('-').unwrap_or((&w[1..], "1"));
                x.resync_frames = n.parse().expect("hN or sN");
                x.resync_safety_ms = safety.parse().expect("safety ms");
                x.resync_gap_ms = 0.;
                if w.starts_with('h') { x.host_resync = true } else { x.shim_resync = true }
            }
            _ => panic!("unknown arm part {part}"),
        }
    }
    Some(Box::new(Floor::with_fixes(m, x)))
}

/// Content steps: adjacent ticks with new pictures whose content time advances more than 1.5 periods (a double step, or a game
/// frame that took longer than its slot).
fn content_jumps(shown: &[metrics::Shown], period: f64, start: f64) -> usize {
    let mut last: Option<f64> = None;
    let mut jumps = 0;
    for s in shown.iter().filter(|s| s.t >= start) {
        match s.picture {
            Some((content, _, _)) => {
                if last.is_some_and(|c| content - c > 1.5 * period) {
                    jumps += 1;
                }
                last = Some(content);
            }
            None => last = None,
        }
    }
    jumps
}

struct Case {
    sc: Scenario,
    trace: Trace,
}

fn stress() -> Vec<Scenario> {
    let b = scenario::builtin();
    let mut v = vec![];
    for idx in [2, 0, 1] {
        for name in [
            "cpu", "gpu", "encoder", "edge", "burst", "uplink", "stall", "ramp",
        ] {
            let mut s = b[idx].clone();
            s.name = format!("{name}-x{}", s.ticks_per_frame);
            let p = s.period_ms * s.ticks_per_frame as f64;
            match name {
                "cpu" => s.phases[0].cpu = Dist::new(p * 1.25, p * 0.03),
                "gpu" => {
                    s.phases[0].cpu = Dist::new(p * 0.15, 0.3);
                    s.phases[0].gpu = Dist::new(p * 1.25, p * 0.03);
                }
                "encoder" | "edge" => {
                    s.enc_real = if name == "encoder" {
                        Dist::new(11., 1.)
                    } else {
                        Dist::new(9.6, 1.8)
                    };
                    s.enc_synth = s.enc_real;
                }
                "burst" => {
                    s.transit_burst_p = 0.01;
                    s.transit_burst_ms = 35.;
                }
                "uplink" => {
                    s.uplink_burst_p = 0.01;
                    s.uplink_burst_ms = 70.;
                }
                "stall" => {
                    s.phases[0].spike_p = 0.005;
                    s.phases[0].spike_ms = 150.;
                }
                _ => {
                    let light = s.phases[0];
                    s.phases = [0.6, 0.85, 1.05, 1.25, 1.05, 0.85, 0.6]
                        .iter()
                        .map(|f| {
                            let mut ph = light;
                            ph.seconds = 10.;
                            ph.cpu = Dist::new(p * 0.15, 0.3);
                            ph.gpu = Dist::new(p * f, 0.04 * p);
                            ph
                        })
                        .collect();
                }
            }
            v.push(s);
        }
    }
    v
}

fn trace(path: &Path) -> Trace {
    let mut t = Trace::default();
    for line in fs::read_to_string(path.with_extension("game"))
        .unwrap()
        .lines()
    {
        let (a, b) = line.split_once(' ').unwrap();
        let (a, b) = (a.parse::<f64>().unwrap(), b.parse::<f64>().unwrap());
        assert!(a.is_finite() && b.is_finite() && a >= 0. && b > 0.);
        t.game.push((a.max(0.01), b));
    }
    assert!(!t.game.is_empty());
    let service = path.with_extension("service");
    if service.exists() {
        for line in fs::read_to_string(service).unwrap().lines() {
            let (pos, d) = line.split_once(' ').unwrap();
            let ms = d.parse::<f64>().unwrap();
            assert!(ms.is_finite() && ms > 0.);
            t.service[pos.parse::<usize>().unwrap()].push(ms);
        }
        let kinds = if path.file_stem().unwrap().to_str().unwrap().ends_with("-x3") {
            3
        } else {
            2
        };
        assert!(t.service[..kinds].iter().all(|a| !a.is_empty()));
    }
    let samples = path.with_extension("samples");
    if samples.exists() {
        for line in fs::read_to_string(samples).unwrap().lines() {
            let (a, b) = line.split_once(' ').unwrap();
            let (a, b) = (a.parse::<f64>().unwrap(), b.parse::<i64>().unwrap());
            assert!(
                a.is_finite() && a >= 0. && t.tracking.last().is_none_or(|&(prev, _)| a >= prev)
            );
            t.tracking.push((a, b));
        }
    }
    t
}

fn cases(suite: &str, folder: &str, scale: f64, count: u64, offset: u64) -> Vec<Case> {
    let b = scenario::builtin();
    let games = match suite {
        "built" => b,
        "stress" => stress(),
        "random" => (offset..offset + count).map(scenario::random).collect(),
        "probe" => {
            let mut files: Vec<_> = fs::read_dir(folder)
                .unwrap()
                .map(|f| f.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "service"))
                .collect();
            files.sort();
            return files
                .into_iter()
                .map(|f| {
                    let name = f.file_stem().unwrap().to_str().unwrap();
                    let mut sc = if name.ends_with("-x3") {
                        b[1].clone()
                    } else {
                        assert!(name.ends_with("-x2"));
                        b[0].clone()
                    };
                    sc.name = name.to_owned();
                    sc.phases[0].seconds = 30.;
                    Case {
                        sc,
                        trace: trace(&f),
                    }
                })
                .collect();
        }
        "profiles" | "trace" | "matched" => {
            let mut files: Vec<_> = fs::read_dir(folder)
                .expect("provide --dir for replays")
                .map(|f| f.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "profile"))
                .collect();
            files.sort();
            let mut v = vec![];
            for f in files {
                let (p, mut r) = scenario::read_profile(&fs::read_to_string(&f).unwrap())
                    .expect("invalid profile");
                assert!(
                    p.is_finite()
                        && (4.0..=30.).contains(&p)
                        && r.transit
                            .iter()
                            .chain(&r.encode)
                            .all(|x| x.is_finite() && *x >= 0.)
                );
                let med = metrics::median(&r.transit);
                for x in &mut r.transit {
                    *x = med + scale * (*x - med);
                }
                let name = f.file_stem().unwrap().to_str().unwrap();
                if suite == "matched" {
                    // Reuse the same measured work per release and same link across modes.
                    // Synthetic per-kind encoder service, since a historical OFF recording
                    // cannot tell us how much a generated output would have cost.
                    for m in 1..=3 {
                        let mut sc = scenario::on_recorded(&b[2], name, p, &r);
                        sc.ticks_per_frame = m;
                        sc.name = format!("{name}-as-{m}");
                        sc.phases[0].seconds = 45.;
                        v.push(Case {
                            sc,
                            trace: trace(&f),
                        });
                    }
                } else if suite == "trace" {
                    let g = if name.ends_with("-x2") {
                        &b[0]
                    } else if name.ends_with("-x3") {
                        &b[1]
                    } else {
                        assert!(name.ends_with("-off"));
                        &b[2]
                    };
                    let mut sc = scenario::on_recorded(g, name, p, &r);
                    sc.name = name.to_owned();
                    sc.phases[0].seconds = 45.;
                    v.push(Case {
                        sc,
                        trace: trace(&f),
                    });
                } else {
                    for g in b.iter().filter(|g| !g.name.contains("jittery link")) {
                        v.push(Case {
                            sc: scenario::on_recorded(g, name, p, &r),
                            trace: Trace::default(),
                        });
                    }
                }
            }
            return v;
        }
        _ => panic!("choose built, random, profiles, trace, matched, probe or stress"),
    };
    games
        .into_iter()
        .map(|sc| Case {
            sc,
            trace: Trace::default(),
        })
        .collect()
}

fn policy(arm: &str, s: &Scenario) -> Box<dyn Policy> {
    let m = s.ticks_per_frame;
    let mut t = Tuning {
        headset_cap_ms: s.period_ms,
        ..Default::default()
    };
    let mut recovery = Recovery::Keep;
    match arm {
        "clamp" => return Box::new(Governor::predictive(2, s.period_ms, Method::Clamp)),
        "static" | "game" | "head" | "trimcap" | "gamehead" | "gametrim" | "headtrim" => {
            let method = Method::Constant {
                game: matches!(arm, "static" | "game" | "gamehead" | "gametrim"),
                head: matches!(arm, "static" | "head" | "gamehead" | "headtrim"),
                trim: matches!(arm, "static" | "trimcap" | "gametrim" | "headtrim"),
            };
            return Box::new(Governor::predictive(2, s.period_ms, method));
        }
        "fixed_current" | "guarded_current" => {
            let method = if arm == "fixed_current" {
                Method::Fixed
            } else {
                Method::Guarded
            };
            return Box::new(Governor::predictive(2, s.period_ms, method).with_current_mapping());
        }
        "guarded" => return Box::new(Governor::predictive(2, s.period_ms, Method::Guarded)),
        "bounded" => return Box::new(Governor::predictive(2, s.period_ms, Method::Bounded)),
        "fixed" => return Box::new(Governor::predictive(2, s.period_ms, Method::Fixed)),
        "shortwait" => return Box::new(Governor::predictive(2, s.period_ms, Method::Short)),
        "floor" => return Box::new(Floor::new(m)),
        "phase" | "latch" | "sync" | "center" | "shadow" | "admit" | "forecast" | "reserve"
        | "margin" | "overlay" | "window" => {
            let action = match arm {
                "phase" => Method::Phase,
                "latch" => Method::Latch,
                "sync" => Method::Sync,
                "center" => Method::Center,
                "shadow" => Method::Shadow,
                "admit" => Method::Admit,
                "forecast" => Method::Forecast,
                "margin" => Method::Margin,
                "overlay" => Method::Overlay,
                "window" => Method::Window,
                _ => Method::Reserve,
            };
            return Box::new(Governor::predictive(m, s.period_ms, action));
        }
        "client" => return Box::new(Governor::coordinated(m, s.period_ms, Strategy::Client)),
        "joint" => return Box::new(Governor::coordinated(m, s.period_ms, Strategy::Joint)),
        "guard" => return Box::new(Governor::coordinated(m, s.period_ms, Strategy::Guard)),
        "host" => return Box::new(Governor::coordinated(m, s.period_ms, Strategy::Host)),
        "elastic" => return Box::new(Governor::coordinated(m, s.period_ms, Strategy::Elastic)),
        "claude" => t = Tuning::default(),
        "cap" => {}
        "short" => t.headset_cap_ms = s.period_ms * 0.6,
        "shed" => recovery = Recovery::ShedOldRender,
        "real" => recovery = Recovery::SkipFirstSynth,
        "trim" => recovery = Recovery::TrimLatePair,
        "due" => {
            t.headset = Headset::Target;
            t.restamp = m > 1;
        }
        "both" => {
            t.headset = Headset::Target;
            recovery = Recovery::TrimLatePair;
        }
        "free" => {
            t.restamp = false;
            t.stamp_guard_ms = 0.;
        }
        "deep" => {
            t.restamp = false;
            t.headset_cap_ms = s.period_ms * 2.;
        }
        "native" => {
            t.restamp = false;
            t.direct = false;
        }
        "direct" => t.restamp = false,
        "buffer" => {
            t.restamp = false;
            t.headset_cap_ms = s.period_ms * 1.5;
        }
        _ => unreachable!(),
    }
    Box::new(Governor::with(m, t).with_recovery(recovery))
}
fn timing_panel(panel: &str) -> bool {
    matches!(
        panel,
        "host" | "close" | "guarded" | "factors" | "selector" | "intervene" | "policy"
    )
}

fn recovery_panel(panel: &str) -> bool {
    matches!(panel, "recover" | "lanes") || timing_panel(panel)
}

fn loop_counters(panel: &str) -> bool {
    matches!(panel, "loop" | "predict") || recovery_panel(panel)
}

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let opts = args.chunks_exact(2);
    assert!(opts.remainder().is_empty(), "expected --key value pairs");
    for pair in opts {
        assert!(
            matches!(
                pair[0].as_str(),
                "--suite"
                    | "--dir"
                    | "--seeds"
                    | "--first"
                    | "--count"
                    | "--offset"
                    | "--scale"
                    | "--poll"
                    | "--delay"
                    | "--skew"
                    | "--slots"
                    | "--encode"
                    | "--panel"
                    | "--condition"
                    | "--post-submit"
                    | "--target-overflow"
                    | "--service-order"
                    | "--stamps"
                    | "--workers"
                    | "--misses"
                    | "--failure"
                    | "--reaction"
                    | "--pulse-ms"
                    | "--reply"
                    | "--notice"
                    | "--spread"
                    | "--arms"
            ),
            "unknown option {}",
            pair[0]
        );
    }
    let arg = |k: &str, default: &str| {
        args.chunks_exact(2)
            .find(|a| a[0] == k)
            .map_or_else(|| default.to_owned(), |a| a[1].clone())
    };
    let n = |k: &str, d: &str| arg(k, d).parse::<u64>().unwrap();
    let f = |k: &str, d: &str| arg(k, d).parse::<f64>().unwrap();
    let suite = arg("--suite", "built");
    let panel = arg("--panel", "main");
    assert!(matches!(panel.as_str(), "main" | "follow" | "all") || loop_counters(&panel));
    if args.iter().any(|x| x == "--arms") {
        assert_eq!(panel, "policy", "--arms needs --panel policy");
        let arms: Vec<String> = arg("--arms", "").split(',').map(str::to_owned).collect();
        assert!(arms.first().is_some_and(|a| a == "fifo"), "--arms starts with fifo, the reference");
        ARMS.set(arms).unwrap();
    }
    let seeds = n("--seeds", "8");
    let workers = n("--workers", "6");
    let first = n("--first", "1");
    let scale = f("--scale", "0.5");
    assert!(seeds > 0 && workers > 0 && scale.is_finite() && scale >= 0.);
    let mut trial = display::resume::Trial::default();
    if recovery_panel(&panel) {
        trial.schedule = match arg("--misses", "legacy").as_str() {
            "legacy" => display::resume::Schedule::Legacy,
            "scattered" => display::resume::Schedule::Scattered,
            "once" => display::resume::Schedule::Isolated,
            _ => panic!("expected legacy, scattered or once"),
        };
        match arg("--failure", "retained").as_str() {
            "retained" => {}
            "consumed" => trial.consume = true,
            "mixed" => {
                assert_eq!(trial.schedule, display::resume::Schedule::Scattered);
                trial.mixed = true;
            }
            "placebo" => trial.placebo = true,
            _ => panic!("expected retained, consumed, mixed or placebo"),
        }
        trial.reaction = match arg("--reaction", "every").as_str() {
            "every" => display::resume::Reaction::Every,
            "retained" => display::resume::Reaction::Retained,
            "delayed" => display::resume::Reaction::Delayed,
            _ => panic!("expected every, retained or delayed"),
        };
    } else {
        assert!(!args
            .iter()
            .any(|x| matches!(x.as_str(), "--misses" | "--failure" | "--reaction")));
    }
    let lane = if timing_panel(&panel) {
        assert!(!args.iter().any(|x| x == "--reply"));
        Some(display::lanes::Lane::new(
            0.,
            f("--notice", "0"),
            f("--spread", "0"),
        ))
    } else if panel == "lanes" {
        assert!(
            !trial.consume && !trial.mixed && trial.reaction == display::resume::Reaction::Every
        );
        assert!(matches!(
            arg("--condition", "clean").as_str(),
            "compositor" | "all"
        ));
        Some(display::lanes::Lane::new(
            f("--reply", "1"),
            f("--notice", "0"),
            f("--spread", "0"),
        ))
    } else {
        assert!(!args
            .iter()
            .any(|x| matches!(x.as_str(), "--reply" | "--notice" | "--spread")));
        None
    };
    if panel == "intervene" {
        // The probe changes a real submission opportunity on just one tick.
        assert!(
            !trial.consume && !trial.mixed,
            "paired probes require retained failures"
        );
    }
    let model = Model {
        fifo: panel == "policy",
        picture_kind: false,
        standing_ms: 0.,
        max_extra_queue_ms: f64::INFINITY,
        one_bit: false,
        trial,
        lane,
        source_keyed: match arg("--service-order", "stream").as_str() {
            "source" => true,
            "stream" => false,
            _ => panic!("expected stream or source"),
        },
        condition: match arg("--condition", "clean").as_str() {
            "clean" => Condition::Clean,
            "feedback" => Condition::Feedback,
            "compositor" => Condition::Compositor,
            "offset" => Condition::Offset,
            "all" => Condition::All,
            _ => panic!("unknown condition"),
        },
        poll_ms: f("--poll", if panel == "policy" { "8" } else { "4" }),
        protect_target: match arg("--target-overflow", "evict").as_str() {
            "evict" => false,
            "protect" => true,
            _ => panic!("expected evict or protect for --target-overflow"),
        },
        post_submit_ms: f("--post-submit", "0"),
        unique_stamps: match arg("--stamps", "all").as_str() {
            "all" => false,
            "unique" => true,
            _ => panic!("--stamps expects all or unique"),
        },
        early_at_close: false,
        selection: display::selection::Rule::Original,
        pulse_ms: if args.iter().any(|x| x == "--pulse-ms") {
            assert!(timing_panel(&panel));
            let d = f("--pulse-ms", "20");
            assert!(d.is_finite() && d >= 0.);
            Some(d)
        } else {
            None
        },
        feedback_ms: f("--delay", "20"),
        skew_ppm: f("--skew", "0"),
        target_slots: n("--slots", "4") as usize,
        profile_encode: match arg(
            "--encode",
            if suite == "trace" { "profile" } else { "kind" },
        )
        .as_str()
        {
            "kind" => false,
            "profile" => true,
            _ => panic!("--encode expects kind or profile"),
        },
    };
    assert!(
        suite != "matched" || !model.profile_encode,
        "matched requires per-kind service"
    );
    let mut cases = cases(
        &suite,
        &arg("--dir", ""),
        scale,
        n("--count", "100"),
        n("--offset", "30001"),
    );
    if panel == "predict" {
        cases.retain(|c| c.sc.ticks_per_frame <= 2);
    }
    if panel != "policy" && recovery_panel(&panel) {
        cases.retain(|c| c.sc.ticks_per_frame == 2);
    }
    assert!(!cases.is_empty());
    eprintln!(
        "{suite} {} cases x {seeds} seeds from {first}, {panel} panel, scale {scale}, {model:?}",
        cases.len()
    );
    let extra = if loop_counters(&panel) {
        ",interp,render,host,encoder,transit,queue,display,held,trimmed,forced,catchups,missed,lost,reordered,expired,obsolete,pending_peak,fallbacks,forced_acks,onset_judder_min,pose_judder_min"
    } else {
        ""
    };
    let audit = if matches!(
        panel.as_str(),
        "recover" | "lanes" | "host" | "close" | "guarded"
    ) {
        display::resume::EXTRA
    } else if panel == "predict" {
        ",waits,waited_ms,projected,render_lag,stamp_gap,render_judder,forecasts,conflicts,full_queue,in_flight,omits,suppressed,flag_sent,flag_shown,flag_ontime,g_shown,g_exact,g_abs_error,g_dropped,r_shown,r_exact,r_abs_error,flag_adjacent"
    } else {
        ""
    };
    let signals = if timing_panel(&panel) {
        display::timing::HEADER
    } else if panel == "lanes" {
        ",signals,timely,signal_sum_ms"
    } else {
        ""
    };
    let details = match panel.as_str() {
        "selector" | "factors" => display::selection::HEADER,
        "intervene" => display::selection::PROBE,
        _ => "",
    };
    let fixes = if ARMS.get().is_some() { ",jumps,resyncs,trims,standing,releases,arrivals,intake_full,host_superseded,fg_dropped,shortened,host_real,host_synth,bleed_later,bleed_earlier,bleed_offset" } else { "" };
    println!("suite,case,seed,arm,m,period,ticks,real,generated,repeats,tail,hitches,longest,judder_min,uneven,age,p95,p99,onset,overflow,overruns,empty,picks,wait50,wait90,host_lead,submitted,duplicate_stamps,reports,report50,report90{extra}{audit}{signals}{details}{fixes}");
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= cases.len() * seeds as usize {
                    break;
                }
                let case = &cases[i / seeds as usize];
                let seed = first + i as u64 % seeds;
                run_case(case, seed, &suite, &panel, model);
            });
        }
    });
}

fn run_case(case: &Case, seed: u64, suite: &str, panel: &str, model: Model) {
    let Case { sc, trace } = case;
    let m = sc.ticks_per_frame;
    let period = sc.period_ms * (1. + model.skew_ppm * 1e-6);
    let mut arms = vec!["floor"];
    if let Some(list) = ARMS.get() {
        arms = list.iter().map(String::as_str).collect();
    } else if panel == "policy" {
        arms = vec!["fifo", "fifokind"];
        if m == 2 {
            arms.extend(["fifoflag", "bridgefifokind", "standing", "burst1", "burst2"]);
        }
    } else if panel == "factors" {
        arms.extend([
            "fixed_close",
            "game_close",
            "head_close",
            "trimcap_close",
            "gamehead_close",
            "gametrim_close",
            "headtrim_close",
            "static_close",
            "guarded_close",
        ]);
    } else if panel == "selector" {
        arms.extend([
            "reserve",
            "guarded",
            "fixed",
            "guarded_close",
            "fixed_close",
            "guarded_ready",
            "fixed_ready",
            "guarded_pair",
            "fixed_pair",
            "guarded_current",
            "fixed_current",
            "static_close",
            "static_pair",
        ]);
    } else if panel == "intervene" {
        arms = vec!["guarded_take", "guarded_wait", "fixed_take", "fixed_wait"];
    } else if panel == "guarded" {
        arms.extend([
            "reserve_close",
            "bounded_close",
            "fixed_close",
            "guarded_close",
        ]);
    } else if panel == "close" {
        arms.extend([
            "forecast",
            "reserve",
            "bounded",
            "fixed",
            "forecast_close",
            "reserve_close",
            "bounded_close",
            "fixed_close",
        ]);
    } else if panel == "host" {
        arms.extend([
            "forecast",
            "reserve",
            "clamp",
            "bounded",
            "fixed",
            "shortwait",
        ]);
    } else if panel == "lanes" {
        arms.extend([
            "forecast",
            "reserve",
            "forecast_select",
            "reserve_select",
            "forecast_remote",
            "reserve_remote",
        ]);
    } else if panel == "recover" {
        arms.extend([
            "reserve",
            "forecast",
            "reserve_keep",
            "reserve_bypass",
            "reserve_remap",
            "reserve_shield",
            "reserve_drain",
            "reserve_repair",
            "reserve_swap",
            "reserve_local",
            "reserve_select",
            "reserve_short",
            "forecast_select",
            "forecast_short",
            "forecast_swap",
        ]);
    } else if panel == "predict" {
        if m == 1 {
            arms.extend([
                "elastic", "direct", "cap", "phase", "latch", "sync", "center",
            ]);
        } else {
            arms.extend([
                "elastic", "trim", "guard", "shadow", "admit", "forecast", "reserve", "margin",
                "window", "overlay",
            ]);
        }
    } else if panel == "loop" {
        arms.extend([
            "cap",
            if m == 1 { "direct" } else { "trim" },
            "client",
            "joint",
            if m == 1 { "buffer" } else { "guard" },
            "elastic",
            "host",
        ]);
    } else if panel != "follow" {
        arms.extend(if m == 1 {
            ["claude", "cap", "native", "direct", "buffer"]
        } else {
            ["claude", "cap", "short", "shed", "real"]
        });
    }
    if panel == "follow" || panel == "all" {
        arms.extend(if m == 1 {
            ["free", "due", "deep"]
        } else {
            ["trim", "due", "both"]
        });
    }
    for arm in arms {
        let mut model = model;
        let parent = if matches!(panel, "factors" | "selector" | "intervene") {
            use display::selection::Rule;
            if arm != "floor" {
                model.trial.action = display::resume::Action::Select;
            }
            let (base, suffix) = arm.split_once('_').unwrap_or((arm, ""));
            model.selection = match suffix {
                "" => Rule::Original,
                "close" => Rule::Close,
                "pair" | "current" => Rule::Pair,
                "ready" => Rule::Ready,
                "take" => Rule::OnceTake,
                "wait" => Rule::OnceWait,
                _ => unreachable!(),
            };
            if suffix == "current" {
                arm
            } else {
                base
            }
        } else if matches!(panel, "host" | "close" | "guarded") {
            if arm != "floor" {
                model.trial.action = display::resume::Action::Select;
            }
            model.early_at_close = arm.ends_with("_close");
            arm.trim_end_matches("_close")
        } else if matches!(panel, "recover" | "lanes") {
            if let Some(ref mut lane) = model.lane {
                lane.remote = arm.ends_with("_remote");
            }
            model.trial = model.trial.with_arm(arm);
            arm.split('_').next().unwrap()
        } else {
            arm
        };
        let selected = if panel == "policy" {
            model.picture_kind = m > 1 && !matches!(arm, "fifo" | "fifoflag");
            model.one_bit = arm == "fifoflag";
            // Sensitivity to the extra queue wait the replacement reports.
            model.max_extra_queue_ms = match arm {
                "burst1" => 1.,
                "burst2" => 2.,
                _ => f64::INFINITY,
            };
            if arm == "standing" {
                model.standing_ms = sc.period_ms * 1.1;
            }
            if ARMS.get().is_some() {
                model.picture_kind = false;
                model.one_bit = false;
                match fixes_arm(arm, sc) {
                    Some(p) => p,
                    None => continue,
                }
            } else if arm == "bridgefifokind" {
                Box::new(Governor::local_host(sc.period_ms)) as Box<dyn Policy>
            } else {
                Box::new(Floor::with_phase_settling(m))
            }
        } else {
            policy(parent, sc)
        };
        let mut r = display::run(sc, seed, selected, model, trace);
        assert_eq!(
            r.stats.content_reversals, 0,
            "{} {arm} seed {seed}",
            sc.name
        );
        assert_eq!(
            r.stats.unmatched_reports, 0,
            "{} {arm} seed {seed}",
            sc.name
        );
        let a = outcomes::measure(&r.shown, period, 5000.)
            .unwrap_or_else(|e| panic!("{} {arm} seed {seed} {e}", sc.name));
        assert!(m != 1 || a.generated == 0);
        let picks = r
            .shown
            .iter()
            .filter(|x| x.t >= 5000. && x.pose_ticks.is_some())
            .count();
        let (reports, q50, q90) = reported(&r.shown, &r.stats.waits, 5000.);
        r.stats.waits.sort_by(f64::total_cmp);
        let w50 = metrics::percentile(&r.stats.waits, 0.5);
        let w90 = metrics::percentile(&r.stats.waits, 0.9);
        let lead = r.stats.slack.iter().map(|v| v.1).sum::<f64>() / r.stats.slack.len() as f64;
        let flow = &r.stats.flow;
        assert_eq!(flow.ticks, r.stats.head_ticks);
        assert_eq!(flow.measured, a.ticks as u64);
        let stages = flow.stages.map(|v| v / a.ticks as f64);
        assert!((stages.iter().sum::<f64>() - a.age_ms).abs() < 1e-6);
        let mut extra = if loop_counters(panel) {
            let clocks = stages
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>()
                .join(",");
            format!(
                ",{clocks},{},{},{},{},{},{},{},{},{},{},{},{},{}",
                r.stats.decisions[0],
                flow.forced,
                flow.recovered,
                flow.missed,
                flow.lost,
                flow.old,
                flow.expired,
                flow.obsolete,
                flow.max_pending,
                r.stats.decisions[1],
                r.stats.decisions[2],
                a.onset_judder_min,
                a.pose_judder_min
            )
        } else {
            String::new()
        };
        if panel == "predict" {
            extra += &flow.audit.csv(r.stats.alignment, period, a.ticks);
        }
        if matches!(panel, "recover" | "lanes" | "host" | "close" | "guarded") {
            extra += &display::resume::windows(&r.shown, seed, model.trial, &flow.after);
        }
        if panel == "lanes" {
            let x = &flow.signals;
            extra += &format!(",{},{},{}", x.count, x.timely, x.sum_ms);
        }
        if timing_panel(panel) {
            extra += &flow
                .timing
                .csv(a.repeats, a.hitches, r.stats.again, r.stats.skips);
        }
        if matches!(panel, "selector" | "factors") {
            extra += &flow.selection.csv();
        }
        if panel == "intervene" {
            extra += &flow.selection.intervention(&r.shown, period);
        }
        if ARMS.get().is_some() {
            let standing = r.counters.split("fg queued/reals ").nth(1).and_then(|v| v.split(',').next()).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(f64::NAN);
            let count = |key: &str| r.counters.split(key).nth(1).and_then(|v| v.trim_start().split(|c: char| !c.is_ascii_digit()).next()).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            let s = &r.stats;
            let (resyncs, trims) = (count("resyncs "), count("trims "));
            extra += &format!(",{},{resyncs},{trims},{standing},{},{},{},{},{},{},{},{}", content_jumps(&r.shown, period, 5000.),
                s.releases, s.arrivals, s.superseded, count("superseded ") + count("shed "), count("fg dropped "), count("shortened "), s.real, s.synth);
            extra += &format!(",{},{},{}", count("bleed later "), count("earlier "), r.counters.split("offset ").last().and_then(|v| v.split(' ').next()).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0));
        }
        let name = sc.name.replace('"', "\"\"");
        println!(
            "{suite},\"{name}\",{seed},{arm},{m},{period},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{picks},{w50},{w90},{lead},{},{},{reports},{q50},{q90}{extra}",
            a.ticks, a.real, a.generated, a.repeats, a.repeat_tail, a.hitches, a.longest,
            a.judder_min, a.uneven, a.age_ms, a.age_p95_ms, a.age_p99_ms, a.onset_ms,
            r.stats.overflow, r.stats.overruns, r.stats.client_empty,
            r.stats.real + r.stats.synth + r.stats.again, r.stats.duplicate_stamps
        );
    }
}

// Approximate the visionOS completion callback. A decoded frame may be picked
// even if markSubmitted suppresses a second report with the same tracking stamp.
// This observation filter does not affect selection, feedback or the score.
fn reported(shown: &[metrics::Shown], waits: &[f64], start: f64) -> (usize, f64, f64) {
    let mut last = None;
    let mut it = waits.iter();
    let mut visible = Vec::new();
    for (j, s) in shown.iter().enumerate() {
        if let Some(lag) = s.pose_ticks {
            let wait = it.next().expect("one wait per pick");
            let stamp = j as i64 - lag;
            if last.replace(stamp) != Some(stamp) && s.t >= start {
                visible.push(*wait);
            }
        }
    }
    assert!(it.next().is_none());
    visible.sort_by(f64::total_cmp);
    (
        visible.len(),
        metrics::percentile(&visible, 0.5),
        metrics::percentile(&visible, 0.9),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn submission_reporting_spans_empty_ticks_and_warmup() {
        let tick = |t, pose_ticks| metrics::Shown {
            t,
            pose_ticks,
            picture: None,
        };
        let v = [
            tick(0., Some(3)),
            tick(10., None),
            tick(20., Some(5)),
            tick(30., Some(4)),
        ];
        assert_eq!(reported(&v, &[2., 3., 7.], 10.), (1, 7., 7.));
    }
}
