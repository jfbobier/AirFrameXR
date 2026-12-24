//! What the minilab must keep true, whatever is tuned: the model repeats, the floor shows what the archived runs showed, and the
//! governor keeps its promises on the scenarios it was built on.
use airframexr_governor::{
    floor::{Fixes, Floor},
    governor::Governor,
    metrics,
    scenario::{self, Scenario},
    sim::{self, Run},
};

fn game(name: &str) -> Scenario {
    scenario::builtin().into_iter().find(|s| s.name == name).unwrap_or_else(|| panic!("no built-in scenario {name}"))
}

fn floor(sc: &Scenario, seed: u64) -> Run {
    sim::run(sc, seed, Box::new(Floor::new(sc.ticks_per_frame)))
}

fn governor(sc: &Scenario, seed: u64) -> Run {
    sim::run(sc, seed, Box::new(Governor::new(sc.ticks_per_frame)))
}

/// The slack of the frames used after `from_ms`: the tick that first used a frame, minus its arrival.
fn slack_after(r: &Run, from_ms: f64) -> f64 {
    let s: Vec<f64> = r.stats.slack.iter().filter(|s| s.0 >= from_ms).map(|s| s.1).collect();
    metrics::median(&s)
}

#[test]
fn a_run_repeats_for_its_seed() {
    let sc = game("heavy-light-heavy x2");
    let (a, b) = (governor(&sc, 3), governor(&sc, 3));
    assert_eq!(a.shown.len(), b.shown.len());
    assert!(a.shown.iter().zip(&b.shown).all(|(x, y)| x.t == y.t && x.picture == y.picture));
    let c = governor(&sc, 4);
    assert!(a.shown.iter().zip(&c.shown).any(|(x, y)| x.picture != y.picture), "another seed is another run");
}

/// The 2026-12-18 owner runs (docs/PLAN_2_0_8.md): the frames of a steady x2 game stand a whole period in the host's intake from the
/// first frames to the end (`queued / reals` 0.99, arrival to the boundary that takes it 13.1 to 13.4 ms), because the shim's cost
/// envelope starts at 4 ms.
#[test]
fn the_floor_shows_the_standing_period_of_the_archived_runs() {
    let sc = game("steady x2 (owner runs)");
    // which regime a run starts in depends on where its first frames fall, as in the lab (20 of 24 runs standing on 2026-12-03 / 04,
    // six of six on 12-18): most seeds stand, some run tight
    let mut standing = 0;
    for seed in 1..=16 {
        let r = floor(&sc, seed);
        let slack = slack_after(&r, 10_000.0);
        if slack > sc.period_ms {
            assert!(slack < 1.6 * sc.period_ms, "seed {seed}: {slack:.1} ms");
            assert!(r.counters.contains("fg queued/reals 1.00") || r.counters.contains("fg queued/reals 0.99"), "seed {seed}: {}", r.counters);
            standing += 1;
        } else {
            assert!(slack < 4.0, "seed {seed}: neither regime, {slack:.1} ms");
        }
    }
    assert!(standing >= 10, "{standing} of 16 seeds stand a period");
}

/// 2.1.0's changes to the rules (the warm start above all): the steady games of the archived runs no longer stand a period.
#[test]
fn the_2_1_0_rules_leave_no_standing_period_in_a_steady_game() {
    for name in ["steady x2 (owner runs)", "steady x3"] {
        let sc = game(name);
        for seed in 1..=16 {
            let r = sim::run(&sc, seed, Box::new(Floor::with_fixes(sc.ticks_per_frame, Fixes::v2_1_0(sc.period_ms, sc.ticks_per_frame))));
            let slack = slack_after(&r, 10_000.0);
            assert!(slack < 4.0, "{name}, seed {seed}: {slack:.1} ms, {}", r.counters);
        }
    }
}

#[test]
fn the_governor_leaves_no_standing_period_in_a_steady_game() {
    for name in ["steady x2 (owner runs)", "steady x3"] {
        let sc = game(name);
        for seed in 1..=4 {
            let slack = slack_after(&governor(&sc, seed), 10_000.0);
            assert!(slack > 0.0 && slack < 3.0, "{name}, seed {seed}: {slack:.1} ms");
        }
    }
}

#[test]
fn the_governor_drops_nothing_and_freezes_nothing_on_the_built_in_games() {
    for sc in scenario::builtin() {
        for seed in 1..=3 {
            let r = governor(&sc, seed);
            let shown: Vec<_> = r.shown.iter().filter(|s| s.t >= 5_000.0).copied().collect();
            let t = metrics::tiers(&shown, sc.period_ms);
            assert_eq!(r.stats.client_dropped, 0, "{}, seed {seed}", sc.name);
            assert_eq!(t.hitches_min, 0.0, "{}, seed {seed}", sc.name);
            assert!(t.uneven < 0.02, "{}, seed {seed}: {:.1} % of the seconds uneven", sc.name, 100.0 * t.uneven);
        }
    }
}

/// A short unstable stretch must not set the rest of the session: half a minute after it, the game runs at the slack it had before.
#[test]
fn an_unstable_stretch_is_forgotten() {
    let sc = game("stable, 10 s unstable, stable x2");
    for seed in 1..=4 {
        let r = governor(&sc, seed);
        let window = |from: f64, to: f64| {
            let s: Vec<f64> = r.stats.slack.iter().filter(|s| s.0 >= from && s.0 < to).map(|s| s.1).collect();
            metrics::median(&s)
        };
        let (before, during, after) = (window(30_000.0, 40_000.0), window(42_000.0, 50_000.0), window(85_000.0, 90_000.0));
        assert!(during > before + 1.0, "seed {seed}: the margin grew in the unstable stretch ({before:.1} -> {during:.1} ms)");
        assert!((after - before).abs() < 1.5, "seed {seed}: {before:.1} ms before, {after:.1} ms after");
    }
}
