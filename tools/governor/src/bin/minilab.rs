//! The minilab: every built-in scenario under the floor (today's rules) and under the governor, over several seeds; the reward's tiers
//! of each, and a verdict per scenario.
//!
//!     cargo run --release --bin minilab -- [--seeds N] [--only TEXT] [--counters] [--random N] [--profiles FOLDER]
//!
//! `--random N`: N scenarios drawn at random in place of the built-in ones. `--profiles FOLDER`: the built-in games on the encoder
//! and link of every recorded session in the folder (harness/minilab_profile.py), and the floor's model checked against what each
//! session's headset measured. With either, only the scenarios the governor loses are printed in full.
use airframexr_governor::{
    floor::Floor,
    governor::{Governor, Tuning},
    metrics::{self, Tiers},
    scenario::{self, Scenario},
    sim::{self, Policy},
};

/// `--headset-cap MS`: the most slack the governor may ask of the headset (the depth of its buffer)
static mut HEADSET_CAP: Option<f64> = None;

fn policy(name: &str, sc: &Scenario) -> Box<dyn Policy> {
    match name {
        "floor" => Box::new(Floor::new(sc.ticks_per_frame)),
        _ => {
            let mut t = Tuning::default();
            if let Some(cap) = unsafe { HEADSET_CAP } {
                t.headset_cap_ms = cap;
            }
            // AFX_DIRECT=1: without generation, the frame keeps the sample it was rendered with and is encoded on arrival (plan 4.2)
            if std::env::var("AFX_DIRECT").is_ok() {
                t.restamp = false;
            }
            match std::env::var("AFX_HEADSET").as_deref() {
                Ok("newest") => t.headset = sim::Headset::Newest,
                Ok("target") => t.headset = sim::Headset::Target,
                _ => {}
            }
            if std::env::var("AFX_PACED").is_ok() {
                t.direct = false;
            }
            Box::new(Governor::with(sc.ticks_per_frame, t))
        }
    }
}

/// The first seconds of a run are the start of a game (a loading screen in the field): the tiers judge what follows.
const START_MS: f64 = 5_000.0;

struct Row {
    tiers: Tiers,
    per_seed: Vec<Tiers>,
    slack: f64,
    dropped_per_1000: f64,
    counters: String,
}

fn run_all(name: &str, sc: &Scenario, seeds: u64) -> Row {
    let mut all = vec![];
    let (mut slack, mut dropped, mut counters) = (0.0, 0.0, String::new());
    for seed in 1..=seeds {
        let r = sim::run(sc, seed, policy(name, sc));
        let shown: Vec<_> = r.shown.iter().filter(|s| s.t >= START_MS).copied().collect();
        all.push(metrics::tiers(&shown, sc.period_ms));
        // the slack of the run's second half: where the schedule has settled
        let half = sc.seconds() * 500.0;
        let s: Vec<f64> = r.stats.slack.iter().filter(|s| s.0 >= half).map(|s| s.1).collect();
        slack += metrics::median(&s);
        let sent = (r.stats.real + r.stats.synth).max(1);
        dropped += 1000.0 * r.stats.client_dropped as f64 / sent as f64;
        if seed == 1 {
            counters = r.counters;
            if std::env::var("AFX_TIMELINE").is_ok() {
                let secs = sc.seconds() as usize;
                let per = |v: &[f64]| { let mut c = vec![0u32; secs + 1]; for t in v { c[((*t / 1000.0) as usize).min(secs)] += 1; } c };
                let (d, e) = (per(&r.stats.drop_times), per(&r.stats.empty_times));
                let sl: Vec<(usize, f64)> = r.stats.slack.iter().map(|s| ((s.0 / 1000.0) as usize, s.1)).collect();
                eprintln!("{name}: per second: dropped at the headset / ticks with nothing decoded / median slack");
                for i in 0..secs {
                    let v: Vec<f64> = sl.iter().filter(|s| s.0 == i).map(|s| s.1).collect();
                    eprintln!("  {i:3} s  {:3}  {:3}  {:6.2}", d[i], e[i], metrics::median(&v));
                }
            }
        }
    }
    Row { tiers: metrics::mean(&all), per_seed: all, slack: slack / seeds as f64, dropped_per_1000: dropped / seeds as f64, counters }
}

/// The governor against the floor on one quantity, seed by seed (lower is better): 1 better, -1 worse, 0 equal. A difference counts
/// when its mean over the seeds is beyond the tolerance and beyond twice its standard error.
fn paired(g: &[Tiers], f: &[Tiers], q: fn(&Tiers) -> f64, tol: f64) -> i32 {
    let d: Vec<f64> = g.iter().zip(f).map(|(a, b)| q(a) - q(b)).collect();
    let n = d.len() as f64;
    let mean = d.iter().sum::<f64>() / n;
    let se = (d.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt() / n.sqrt();
    let bar = tol.max(2.0 * se);
    if mean < -bar { 1 } else if mean > bar { -1 } else { 0 }
}

/// Tier by tier: stability (hitches, uneven seconds, cadence judder), frame rate, latency (the score). The level changes are shown and not judged:
/// a latency that moves slowly with the game's load is not seen.
fn compare(g: &[Tiers], f: &[Tiers]) -> [i32; 3] {
    let t1 = {
        let c = [paired(g, f, |t| t.hitches_min, 0.2), paired(g, f, |t| t.uneven, 0.01), paired(g, f, |t| t.judder_min, 0.2)];
        if c.contains(&-1) { -1 } else if c.contains(&1) { 1 } else { 0 }
    };
    [t1, paired(g, f, |t| -t.fps, 0.3), paired(g, f, |t| t.score_ms, 0.5)]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let seeds: u64 = arg("--seeds").and_then(|v| v.parse().ok()).unwrap_or(16);
    let only = arg("--only");
    let show_counters = args.iter().any(|a| a == "--counters");

    let random: u64 = arg("--random").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut scenarios: Vec<Scenario> = if random > 0 { (1..=random).map(scenario::random).collect() } else { scenario::builtin() };
    let quiet = random > 0 || arg("--profiles").is_some();
    let link_scale: f64 = arg("--link-scale").and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let cap_ms: Option<f64> = arg("--headset-cap").and_then(|v| v.parse().ok());
    unsafe { HEADSET_CAP = cap_ms };
    if let Some(dir) = arg("--profiles") {
        let games = scenario::builtin();
        let games: Vec<&Scenario> = games.iter().filter(|g| !g.name.contains("jittery link")).collect();
        let mut files: Vec<_> = std::fs::read_dir(&dir).expect("the profiles folder").filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().map_or(false, |x| x == "profile")).collect();
        files.sort();
        scenarios.clear();
        println!("the floor's model against the recorded headsets: decoder queue p50 / p90 (ms) and ticks without a new frame, real | model");
        for f in &files {
            let Some((period, mut replay)) = std::fs::read_to_string(f).ok().and_then(|t| scenario::read_profile(&t)) else { continue };
            // ALVR's network figure is a remainder that also holds the tracking sample's way up: `--link-scale` shrinks its spread
            // around the median (0.5: half of it is the way down)
            let mut sorted = replay.transit.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let med = metrics::percentile(&sorted, 0.5);
            for t in &mut replay.transit {
                *t = med + link_scale * (*t - med);
            }
            let name = f.file_stem().unwrap().to_string_lossy().to_string();
            // checked on the steady x2 game: the session's own game is not in the profile
            let sc = scenario::on_recorded(games[0], &name, period, &replay);
            let r = sim::run(&sc, 1, policy("floor", &sc));
            let mut w = r.stats.waits.clone();
            w.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!(
                "  {name} ({}): {:5.1} / {:5.1} | {:5.1} / {:5.1}    {:5.2} % | {:5.2} %",
                replay.date, replay.queue_p50, replay.queue_p90, metrics::percentile(&w, 0.5), metrics::percentile(&w, 0.9),
                100.0 * replay.stale, 100.0 * r.stats.client_empty as f64 / r.stats.head_ticks.max(1) as f64
            );
            for g in &games {
                scenarios.push(scenario::on_recorded(g, &name, period, &replay));
            }
        }
        println!();
    }
    println!(
        "{:<36} {:<9} {:>7} {:>7} {:>7} {:>6} {:>7} {:>7} {:>7} {:>7} {:>8} {:>6} {:>7}",
        "scenario", "policy", "hitch/m", "judder/m", "uneven", "fps", "age ms", "steps/s", "score", "slack", "drop/1k", "pose", "flips/s"
    );
    let (mut wins, mut ties, mut losses) = (0, 0, 0);
    let mut totals: Vec<(Tiers, Tiers)> = vec![];
    for sc in scenarios {
        if only.as_ref().map_or(false, |o| !sc.name.contains(o.as_str())) {
            continue;
        }
        let rows: Vec<(&str, Row)> = ["floor", "governor"].iter().map(|p| (*p, run_all(p, &sc, seeds))).collect();
        let c = compare(&rows[1].1.per_seed, &rows[0].1.per_seed);
        let lost = c.iter().find(|v| **v != 0) == Some(&-1);
        totals.push((rows[0].1.tiers, rows[1].1.tiers));
        if quiet && !lost && !show_counters {
            // a random scenario the governor does not lose: counted, not printed
            if c.iter().any(|v| *v == 1) { wins += 1 } else { ties += 1 }
            continue;
        }
        if random > 0 {
            println!("{}: {}", sc.name, sc.describe());
        }
        for (p, r) in &rows {
            let t = &r.tiers;
            println!(
                "{:<36} {:<9} {:>7.2} {:>7.2} {:>6.1}% {:>6.1} {:>7.2} {:>7.2} {:>7.2} {:>7.2} {:>8.1} {:>6.2} {:>7.2}",
                sc.name, p, t.hitches_min, t.judder_min, 100.0 * t.uneven, t.fps, t.age_ms, t.steps_s, t.score_ms, r.slack, r.dropped_per_1000, t.pose_ticks, t.pose_flips_s
            );
            if show_counters {
                println!("    {}", r.counters);
            }
        }
        let word = |v: i32| match v {
            1 => "better",
            0 => "equal",
            _ => "WORSE",
        };
        let verdict = match c.iter().find(|v| **v != 0) {
            Some(1) => {
                wins += 1;
                "governor wins"
            }
            Some(_) => {
                losses += 1;
                "FLOOR WINS"
            }
            None => {
                ties += 1;
                "tie"
            }
        };
        println!("    -> {verdict}: stability {}, frame rate {}, latency {}\n", word(c[0]), word(c[1]), word(c[2]));
    }
    println!("governor against the floor, {} scenarios x {seeds} seeds: {wins} wins, {ties} ties, {losses} losses", wins + ties + losses);
    let f: Vec<Tiers> = totals.iter().map(|t| t.0).collect();
    let g: Vec<Tiers> = totals.iter().map(|t| t.1).collect();
    for (name, t) in [("floor", metrics::mean(&f)), ("governor", metrics::mean(&g))] {
        println!(
            "  mean of all, {name:<8}: hitches {:.2} /min, judder {:.2} /min, uneven seconds {:.1} %, {:.1} % of the ticks with a new picture, age {:.1} ms, steps {:.2} /s, score {:.1}",
            t.hitches_min, t.judder_min, 100.0 * t.uneven, 100.0 * (1.0 - t.stale), t.age_ms, t.steps_s, t.score_ms
        );
    }
}
