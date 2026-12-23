//! Allocate timing margin jointly. All inputs are current host measurements
//! or delayed client reports. No scenario distributions or floor outcomes.
use super::*;
use crate::sim::display::{Directive, Pulse};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// Local recovery only, preserving the previous trim/direct host loops.
    Client,
    /// Tighter shared slack allowance.
    Joint,
    /// Retain more margin for generated outputs.
    Guard,
    /// Allocate slack using delayed receiver measurements and host queue age.
    Elastic,
    /// Same allocation with plain in-order selection.
    Host,
}

pub(super) struct Budget {
    strategy: Strategy,
    last: Option<f64>,
    service: Option<f64>,
    pressure: f64,
    wait: f64,
    misses: f64,
    credit: f64,
    limit: f64,
    force: u64,
    stale: u64,
    in_fallback: bool,
    capacity: usize,
    last_shown: Option<i64>,
}

impl Budget {
    pub(super) fn new(strategy: Strategy) -> Self {
        Self {
            strategy,
            last: None,
            service: None,
            pressure: 0.,
            wait: 0.,
            misses: 0.,
            credit: 0.,
            limit: 1.,
            force: 0,
            stale: 0,
            in_fallback: false,
            capacity: 2,
            last_shown: None,
        }
    }
    fn observe(&mut self, p: &Pulse, h: &Host) {
        self.last = Some(h.now);
        self.capacity = p.capacity;
        self.in_fallback = false;
        let t = h.period;
        let fg = h.ticks_per_frame > 1;
        let alpha = 0.06;
        // Avoid adding link margin for a skipped compositor submission.
        if !p.missed_submit {
            self.misses += 0.025 * (f64::from(!p.fresh) - self.misses);
        }
        if p.refused || p.forced || p.free == 0 {
            self.credit = 1.;
        } else {
            self.credit *= 0.96;
        }
        if p.fresh {
            let c = p.cost;
            let service = c[1] + c[3] + c[4];
            let normal = self.service.get_or_insert(service);
            let variable = (service - *normal).clamp(-t, t);
            *normal += 0.015 * variable;
            // Subtract the intrinsic interpolation lag of an unshortened pair.
            let total = c[..6].iter().sum::<f64>() - *normal - (h.ticks_per_frame - 1) as f64 * t;
            self.pressure += alpha * ((total / t).clamp(-1., 4.) - self.pressure);
            self.wait += alpha * ((c[5] / t).min(3.) - self.wait);
        }
        let miss_reserve = (self.misses * 10.).min(0.35);
        let base = match (fg, self.strategy) {
            (true, Strategy::Joint) => 1.25,
            (true, Strategy::Guard) => 1.85,
            (true, _) => 1.55,
            (false, Strategy::Joint) => 1.35,
            (false, _) => 1.0,
        };
        let target = (base + miss_reserve - 0.4 * self.credit).max(0.5);
        self.limit += 0.1 * (target - self.limit);
    }

    pub(super) fn active(&self, now: f64) -> bool {
        self.strategy != Strategy::Client && self.last.is_some_and(|at| now - at <= 250.)
    }

    // Reserve part of the total for link jitter. Return unused margin to the
    // upstream loop. Capacity limits requested margin, not actual queue age.
    pub(super) fn margins(&self, t: f64, game: f64, paced: bool) -> (f64, f64) {
        if self.strategy != Strategy::Joint {
            let over = (self.pressure - self.limit).clamp(0., 1.);
            // A late game can repeat despite a full receiver. Do not add
            // downstream buffering to solve persistent source starvation.
            let jitter = (self.misses * 8.).min(1.);
            let idle = (1. - self.misses * 4.).max(0.);
            let mut head = if paced {
                if self.strategy == Strategy::Guard {
                    1.03 - 0.20 * over - 0.10 * self.credit
                } else {
                    0.88 - 0.30 * over - 0.14 * self.credit
                }
            } else {
                1.0 + 0.32 * jitter * idle - 0.2 * over - 0.20 * self.credit
            };
            head = head.min(self.capacity as f64 * 0.6).clamp(0.55, 1.4);
            let upstream = (self.limit - head.min(self.wait + 0.20)).clamp(0.75, 1.45);
            return ((t * upstream).max(1.), (t * head).max(1.));
        }
        let reserve = if paced {
            (game / t).clamp(0.15, 0.60)
        } else {
            0.
        };
        let maximum = if paced { 1.0 } else { 1.5 };
        let excess = (self.pressure - self.limit).max(0.);
        let head = (self.limit - reserve - 0.25 * excess).clamp(0.50, maximum);
        let upstream = (self.limit - head.min(self.wait + 0.3)).clamp(0.25, 0.85);
        ((t * upstream).max(1.), (t * head).max(1.))
    }

    pub(super) fn shorten(&self, host: f64, period: f64, queued: bool) -> bool {
        let cost = host / period;
        if self.strategy != Strategy::Joint {
            let debt = (self.pressure - self.limit).clamp(-0.5, 0.5);
            let overdue = if self.strategy == Strategy::Guard {
                (1.53 - 0.24 * debt).clamp(1.4, 1.60)
            } else {
                (1.34 - 0.20 * debt).clamp(1.24, 1.44)
            };
            return cost >= overdue || (queued && cost >= 1.0 && debt > 0.0);
        }
        // Use current host backlog to offset delayed estimates at the client.
        let downstream = (self.wait + 0.25 * (self.pressure - self.limit)).clamp(0., 1.);
        let threshold = (self.limit + 0.25 - downstream).clamp(0.80, 1.5);
        cost >= threshold && (queued || self.pressure > self.limit - 0.25 || cost >= 1.5)
    }
}

impl Governor {
    pub fn coordinated(m: u32, period: f64, strategy: Strategy) -> Self {
        let mut g = Self::with(
            m,
            Tuning {
                restamp: m > 1,
                headset_cap_ms: period,
                ..Tuning::default()
            },
        );
        g.recovery = Recovery::TrimLatePair;
        g.budget = Some(Budget::new(strategy));
        g
    }

    pub(super) fn command(&self, h: &Host) -> Option<Directive> {
        let b = self.budget.as_ref()?;
        let recover =
            !self.fixed_pacing(h) && b.active(h.now) && (b.pressure > b.limit || b.credit > 0.3);
        if b.strategy == Strategy::Host {
            return None;
        }
        Some(if recover {
            Directive::Recover
        } else {
            Directive::Ordered
        })
    }

    pub(super) fn client_feedback(&mut self, p: &Pulse, h: &Host) {
        if let Some(b) = &mut self.budget {
            b.observe(p, h);
            if p.forced {
                b.force += 1;
            }
        }
    }

    pub(super) fn update_budget(&mut self, h: &Host) -> f64 {
        let paced = !self.direct();
        if self.fixed_pacing(h) {
            let (up, down, _) = self.fixed_limits();
            let head = down * h.period;
            let game = up * h.period;
            self.tune.headset_cap_ms = head;
            self.head.target_ms = self.head.target_ms.min(head);
            self.game.target_ms = self.game.target_ms.min(game);
            return game;
        }
        let Some(b) = self.budget.as_mut() else {
            return self.m as f64 * h.period;
        };
        if b.active(h.now) {
            let (game, head) = b.margins(h.period, self.game.target_ms, paced);
            let (game, head) = self.limit_pair(h, game, head);
            self.tune.headset_cap_ms = head;
            self.head.target_ms = self.head.target_ms.min(head);
            self.game.target_ms = self.game.target_ms.min(game);
            return game;
        }
        if b.last.is_some_and(|t| h.now - t > 250.) && !b.in_fallback {
            b.stale += 1;
            b.in_fallback = true;
        }
        self.tune.headset_cap_ms = h.period;
        self.m as f64 * h.period
    }
    // Explicitly retire the old target mapping after an early pick. Suppress
    // repeated adjustments from reports for outputs already in flight.
    pub(super) fn corrected(&mut self, r: &Report, h: &Host) -> bool {
        let Some(b) = self.budget.as_mut() else {
            return false;
        };
        let Some(j) = r.shown_at else {
            return false;
        };
        if b.last_shown.is_some_and(|last| j <= last) {
            return true;
        }
        b.last_shown = Some(j);
        if b.strategy == Strategy::Client {
            return false;
        }
        if let (Some(target), Some(d)) = (r.target, self.d.as_mut()) {
            if j < target {
                if r.tick >= self.d_since {
                    *d -= (target - j).min(2);
                    self.d_since = self.last_tick_out + 1;
                    self.head.slacks.clear();
                    self.head_last = h.now;
                }
                return true;
            }
        }
        false
    }

    pub(super) fn decision_counts(&self) -> [u64; 3] {
        [
            self.shortened,
            self.budget.as_ref().map_or(0, |b| b.stale),
            self.budget.as_ref().map_or(0, |b| b.force),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        Host {
            now: 1000.,
            tick: 100,
            period: 10.,
            ticks_per_frame: 2,
            tick_time: 1000.,
            intake: VecDeque::new(),
            intake_waiting: 0,
            samples: VecDeque::new(),
            sample_at: 0.,
            last_sent_stamp: -1,
        }
    }

    fn pulse() -> Pulse {
        Pulse {
            tick: 98,
            deadline_ms: 980.,
            decoded_tick: None,
            queue_tail: None,
            fresh: true,
            missed_submit: false,
            free: 2,
            capacity: 2,
            refused: false,
            forced: false,
            cost: [5., 14., 7., 5., 14., 3., 27., 0.],
        }
    }

    #[test]
    fn missed_submit_does_not_raise_the_jitter_reserve() {
        let mut b = Budget::new(Strategy::Elastic);
        let h = host();
        let mut p = pulse();
        p.fresh = false;
        p.missed_submit = true;
        b.observe(&p, &h);
        assert_eq!(b.misses, 0.);
        p.missed_submit = false;
        b.observe(&p, &h);
        assert!(b.misses > 0.);
    }

    #[test]
    fn receiver_backpressure_changes_host_decisions_and_stale_feedback_expires() {
        let mut g = Governor::coordinated(2, 10., Strategy::Elastic);
        let mut h = host();
        let mut p = pulse();
        for _ in 0..100 {
            g.client_feedback(&p, &h);
        }
        let normal = g.update_budget(&h);
        assert!(matches!(g.command(&h), Some(Directive::Ordered)));
        p.cost[5] = 25.;
        p.refused = true;
        for _ in 0..100 {
            g.client_feedback(&p, &h);
        }
        assert!(g.update_budget(&h) < normal);
        assert!(matches!(g.command(&h), Some(Directive::Recover)));
        h.now += 251.;
        assert_eq!(g.update_budget(&h), 20.);
        assert_eq!(g.update_budget(&h), 20.);
        assert!(matches!(g.command(&h), Some(Directive::Ordered)));
        assert_eq!(g.decision_counts()[1], 1);
        g.client_feedback(&p, &h);
        assert!(g.update_budget(&h) < 20.);
    }

    #[test]
    fn early_pick_corrects_the_mapping_once_for_in_flight_outputs() {
        let mut g = Governor::coordinated(2, 10., Strategy::Elastic);
        g.d = Some(6);
        g.last_tick_out = 102;
        let mut r = Report {
            tick: 100,
            target: Some(106),
            shown_at: Some(103),
            early_ms: 0.,
            slack_ms: 0.,
        };
        assert!(g.corrected(&r, &host()));
        assert_eq!(g.d, Some(4));
        r.tick = 101;
        r.shown_at = Some(104);
        assert!(g.corrected(&r, &host()));
        assert_eq!(g.d, Some(4));
        r.shown_at = Some(102);
        r.tick = 103;
        assert!(g.corrected(&r, &host()));
        assert_eq!(g.d, Some(4));
    }
}
