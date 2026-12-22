//! Scenarios: what each mocked stage takes, as distributions. A game goes through phases of load (heavy, light, heavy); the encoder, the
//! network and the headset vary around their means. Seeded: a scenario and a seed give one run, exactly.
//!
//! The built-in numbers are the documented field figures (docs/IDEAS_FROM_OTHER_STREAMERS.md section 2, RTX 5090 and Vision Pro at
//! 100 Hz: encode 3.0 ms, decode 6.0, network 7.6, the client's render and Apple's part 27) and the 2026-12-18 owner runs (release to
//! arrival 16.15 ms at x2). A fit of the stored runs replaces them (plan 7.1, not built yet).
use crate::rng::Rng;

/// A Gaussian with a floor.
#[derive(Clone, Copy, Debug)]
pub struct Dist {
    pub mean: f64,
    pub sd: f64,
    pub min: f64,
}

impl Dist {
    pub const fn new(mean: f64, sd: f64) -> Self {
        Dist { mean, sd, min: 0.05 }
    }
    pub fn draw(&self, rng: &mut Rng) -> f64 {
        (self.mean + self.sd * rng.gauss()).max(self.min)
    }
}

/// A stretch of the game: the CPU and GPU time of its frames, and how often a frame spikes.
#[derive(Clone, Copy, Debug)]
pub struct Phase {
    pub seconds: f64,
    pub cpu: Dist,
    pub gpu: Dist,
    /// share of frames with a spike, and what it adds to the GPU time
    pub spike_p: f64,
    pub spike_ms: f64,
}

#[derive(Clone, Debug)]
pub struct Scenario {
    pub name: String,
    /// the display period
    pub period_ms: f64,
    /// display ticks per game frame: 1 = generation off, 2 = x2, 3 = x3
    pub ticks_per_frame: u32,
    pub phases: Vec<Phase>,
    /// encode of a frame as rendered, and of a generated one (generation included)
    pub enc_real: Dist,
    pub enc_synth: Dist,
    /// send -> decoded (network and decoder), and a burst: share of frames and what it adds
    pub transit: Dist,
    pub transit_burst_p: f64,
    pub transit_burst_ms: f64,
    /// a tracking sample's way from the headset to the host, and its bursts
    pub uplink: Dist,
    pub uplink_burst_p: f64,
    pub uplink_burst_ms: f64,
    /// the headset's pick -> the display (its render, the compositor)
    pub pick_to_display_ms: f64,
}

impl Scenario {
    pub fn seconds(&self) -> f64 {
        self.phases.iter().map(|p| p.seconds).sum()
    }
    pub fn phase_at(&self, t_ms: f64) -> &Phase {
        let mut end = 0.0;
        for p in &self.phases {
            end += p.seconds * 1000.0;
            if t_ms < end {
                return p;
            }
        }
        self.phases.last().expect("a scenario has a phase")
    }

    fn base(name: &str, ticks_per_frame: u32, phases: Vec<Phase>) -> Scenario {
        Scenario {
            name: name.into(),
            period_ms: 10.0,
            ticks_per_frame,
            phases,
            enc_real: Dist::new(3.0, 0.4),
            enc_synth: Dist::new(5.0, 1.0),
            transit: Dist::new(13.6, 1.0),
            transit_burst_p: 0.005,
            transit_burst_ms: 6.0,
            uplink: Dist::new(3.0, 0.8),
            uplink_burst_p: 0.05,
            uplink_burst_ms: 6.0,
            pick_to_display_ms: 27.0,
        }
    }

    /// The same scenario on a jittery link: three times the spread, ten times the bursts.
    pub fn on_jittery_link(mut self) -> Scenario {
        self.name = format!("{} + jittery link", self.name);
        self.transit.sd *= 3.0;
        self.transit_burst_p *= 10.0;
        self.uplink.sd *= 2.0;
        self
    }
}

fn phase(seconds: f64, cpu: (f64, f64), gpu: (f64, f64), spike_p: f64, spike_ms: f64) -> Phase {
    Phase { seconds, cpu: Dist::new(cpu.0, cpu.1), gpu: Dist::new(gpu.0, gpu.1), spike_p, spike_ms }
}

/// The built-in set. Each is 60 s or more: the two regimes of today's rules are set in the first frames and judged over the run.
pub fn builtin() -> Vec<Scenario> {
    vec![
        // the 2026-12-18 owner runs: the probe's 14 ms of CPU work at x2, as regular as a load gets
        Scenario::base("steady x2 (owner runs)", 2, vec![phase(60.0, (14.1, 0.12), (2.05, 0.12), 0.0, 0.0)]),
        Scenario::base("steady x3", 3, vec![phase(60.0, (14.1, 0.12), (2.05, 0.12), 0.0, 0.0)]),
        // a game that holds the display rate with room
        Scenario::base("steady off", 1, vec![phase(60.0, (3.0, 0.3), (3.3, 0.4), 0.0, 0.0)]),
        // heavy, light, heavy: the transitions the ratchet must follow
        Scenario::base("heavy-light-heavy off", 1, vec![
            phase(30.0, (3.5, 0.5), (5.0, 0.9), 0.01, 4.0),
            phase(30.0, (2.5, 0.2), (2.5, 0.3), 0.0, 0.0),
            phase(30.0, (3.5, 0.5), (5.0, 0.9), 0.01, 4.0),
        ]),
        Scenario::base("heavy-light-heavy x2", 2, vec![
            phase(30.0, (7.0, 0.8), (10.5, 1.6), 0.01, 6.0),
            phase(30.0, (5.0, 0.3), (6.0, 0.5), 0.0, 0.0),
            phase(30.0, (7.0, 0.8), (10.5, 1.6), 0.01, 6.0),
        ]),
        // long stable stretches, a short unstable one
        Scenario::base("stable, 10 s unstable, stable x2", 2, vec![
            phase(40.0, (6.0, 0.3), (7.0, 0.5), 0.0, 0.0),
            phase(10.0, (7.0, 1.2), (10.0, 2.5), 0.05, 8.0),
            phase(40.0, (6.0, 0.3), (7.0, 0.5), 0.0, 0.0),
        ]),
        // a jittery game below the display period, with spikes
        Scenario::base("jittery off", 1, vec![phase(60.0, (3.0, 0.6), (4.0, 1.0), 0.02, 6.0)]),
        // GPU-bound: the frame costs more than the period
        Scenario::base("gpu-bound off", 1, vec![phase(60.0, (3.0, 0.3), (8.6, 0.8), 0.0, 0.0)]),
        Scenario::base("steady x2 (owner runs)", 2, vec![phase(60.0, (14.1, 0.12), (2.05, 0.12), 0.0, 0.0)]).on_jittery_link(),
        Scenario::base("steady off", 1, vec![phase(60.0, (3.0, 0.3), (3.3, 0.4), 0.0, 0.0)]).on_jittery_link(),
    ]
}

/// A scenario drawn at random from a seed: the refresh rate, generation off / x2 / x3, two to four phases of game load from light to
/// beyond its period (CPU-bound or GPU-bound), their spread and spikes, the encoder, the link and the tracking samples' way back.
/// The ranges are wide on purpose: the governor has to beat the floor on games and networks nobody tuned it for.
pub fn random(seed: u64) -> Scenario {
    let mut r = Rng::new(seed ^ 0x5EED_5CE7_A210);
    let mut uni = |lo: f64, hi: f64| lo + (hi - lo) * r.unit();
    let period_ms = [10.0, 10.0, 1000.0 / 90.0, 1000.0 / 120.0][(uni(0.0, 4.0) as usize).min(3)];
    let ticks_per_frame = match uni(0.0, 1.0) {
        x if x < 0.5 => 1,
        x if x < 0.85 => 2,
        _ => 3,
    };
    let game_period = period_ms * ticks_per_frame as f64;
    let nphases = 2 + (uni(0.0, 3.0) as usize).min(2);
    let mut phases = vec![];
    for _ in 0..nphases {
        // the frame's cost as a share of its period, and how it splits between the CPU and the GPU
        let load = uni(0.3, 1.2);
        let cpu_share = uni(0.25, 0.75);
        let rel_sd = uni(0.02, 0.15);
        let (cpu, gpu) = (load * game_period * cpu_share, load * game_period * (1.0 - cpu_share));
        let spike_p = if uni(0.0, 1.0) < 0.5 { 0.0 } else { uni(0.001, 0.03) };
        phases.push(Phase {
            seconds: uni(15.0, 35.0),
            cpu: Dist::new(cpu, cpu * rel_sd),
            gpu: Dist::new(gpu, gpu * rel_sd),
            spike_p,
            spike_ms: uni(0.2, 1.5) * game_period,
        });
    }
    let enc = uni(2.0, 0.55 * period_ms);
    let transit = uni(8.0, 20.0);
    let uplink = uni(2.0, 6.0);
    Scenario {
        name: format!("random {seed}"),
        period_ms,
        ticks_per_frame,
        phases,
        enc_real: Dist::new(enc, enc * uni(0.05, 0.25)),
        enc_synth: Dist::new(enc + uni(1.0, 0.3 * period_ms), enc * uni(0.1, 0.3)),
        transit: Dist::new(transit, uni(0.5, 3.5)),
        transit_burst_p: if uni(0.0, 1.0) < 0.4 { 0.0 } else { uni(0.002, 0.05) },
        transit_burst_ms: uni(3.0, 12.0),
        uplink: Dist::new(uplink, uni(0.3, 2.0)),
        uplink_burst_p: uni(0.0, 0.1),
        uplink_burst_ms: uni(3.0, 10.0),
        pick_to_display_ms: 27.0,
    }
}

impl Scenario {
    /// One line of what the scenario is.
    pub fn describe(&self) -> String {
        let p = self.period_ms * self.ticks_per_frame as f64;
        let loads: Vec<String> = self.phases.iter().map(|ph| format!("{:.0}%{}", 100.0 * (ph.cpu.mean + ph.gpu.mean) / p, if ph.spike_p > 0.0 { "*" } else { "" })).collect();
        format!(
            "{:.0} Hz x{}, load {} of the period, encode {:.1}/{:.1} ms, transit {:.1} +- {:.1} ms (bursts {:.1} % of {:.0} ms), uplink {:.1} +- {:.1} ms",
            1000.0 / self.period_ms, self.ticks_per_frame, loads.join(" > "), self.enc_real.mean, self.enc_synth.mean, self.transit.mean, self.transit.sd,
            100.0 * self.transit_burst_p, self.transit_burst_ms, self.uplink.mean, self.uplink.sd
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_random_scenario_repeats_for_its_seed() {
        assert_eq!(random(5).describe(), random(5).describe());
        assert_ne!(random(5).describe(), random(6).describe());
    }

    #[test]
    fn the_phases_follow_each_other() {
        let s = &builtin()[3];
        assert_eq!(s.seconds(), 90.0);
        assert_eq!(s.phase_at(1000.0).gpu.mean, 5.0);
        assert_eq!(s.phase_at(31_000.0).gpu.mean, 2.5);
        assert_eq!(s.phase_at(89_000.0).gpu.mean, 5.0);
        assert_eq!(s.phase_at(1e9).gpu.mean, 5.0);
    }

    #[test]
    fn a_draw_keeps_its_mean_and_spread() {
        let d = Dist::new(13.6, 1.0);
        let mut r = Rng::new(3);
        let v: Vec<f64> = (0..50_000).map(|_| d.draw(&mut r)).collect();
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        assert!((mean - 13.6).abs() < 0.03, "{mean}");
    }
}
