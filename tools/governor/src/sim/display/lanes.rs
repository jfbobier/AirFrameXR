//! Optional ×2 control timing experiment. Notification, reverse transport
//! and a hypothetical server reply have separate causal boundaries.
use super::*;

#[derive(Clone, Copy, Debug)]
pub struct Lane {
    pub remote: bool,
    pub reply_ms: f64,
    pub notice_ms: f64,
    pub spread_ms: f64,
}

impl Lane {
    pub fn new(reply_ms: f64, notice_ms: f64, spread_ms: f64) -> Self {
        for d in [reply_ms, notice_ms, spread_ms] {
            assert!(d.is_finite() && d >= 0.);
        }
        Self {
            remote: false,
            reply_ms,
            notice_ms,
            spread_ms,
        }
    }

    // One disturbance per direction and wall-time slot. This is a sensitivity
    // distribution, not an inferred one-way Wi-Fi delay from the archived reports.
    pub(super) fn jitter(self, seed: u64, now: f64, period: f64, reply: bool) -> f64 {
        let slot = (now / period) as u64;
        let salt = if reply { 0xff31b } else { 0xe5641 };
        let mut rng = Rng::new(seed ^ salt ^ slot.wrapping_mul(0x9e3779b97f4a7c15));
        self.spread_ms * rng.unit().powi(3)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Signals {
    pub count: u64,
    pub timely: u64,
    pub sum_ms: f64,
}

impl Sim<'_> {
    pub(in crate::sim) fn recovery_signal(&mut self, tick: i64) {
        let c = self.display.as_mut().unwrap();
        let elapsed = self.now - (self.p0 + tick as f64 * c.period);
        let signals = &mut self.stats.flow.signals;
        signals.count += 1;
        signals.sum_ms += elapsed;
        // The final modeled poll can be followed by network events past the next grid slot.
        signals.timely += u64::from(elapsed < c.period);
        // Keep the original eight-tick expiry. Ignore stale responses.
        if c.miss_at.is_none_or(|last| tick > last) && c.last_poll < tick + 8 {
            c.note_miss(tick);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        governor::{Governor, Method},
        scenario,
    };

    fn play(remote: bool, up: f64, reply: f64, notice: f64, condition: Condition) -> Run {
        let sc = &scenario::builtin()[0];
        let mut lane = Lane::new(reply, notice, 0.);
        lane.remote = remote;
        let model = Model {
            lane: Some(lane),
            condition,
            target_slots: 2,
            feedback_ms: up,
            trial: resume::Trial {
                action: resume::Action::Select,
                schedule: resume::Schedule::Scattered,
                ..Default::default()
            },
            ..Default::default()
        };
        let g = Governor::predictive(2, sc.period_ms, Method::Forecast);
        run(sc, 713, Box::new(g), model, &Trace::default())
    }

    #[test]
    fn local_timing_is_independent_of_host_permission() {
        let a = play(false, 1., 1., 0., Condition::Compositor);
        let b = play(false, 1., 29., 0., Condition::Compositor);
        assert_eq!(a.stats.flow.signals.timely, a.stats.flow.missed);
        assert_eq!(a.stats.flow.signals.sum_ms, 0.);
        assert_eq!(a.stats.flow.stages, b.stats.flow.stages);
        assert!(a.stats.flow.after.displaced > 0);
    }

    #[test]
    fn host_needs_both_legs_and_the_device_must_detect_the_miss() {
        for (up, down, notice) in [(1., 1., 0.), (2., 1., 6.), (8., 8., 0.), (26., 1., 0.)] {
            let r = play(true, up, down, notice, Condition::Compositor);
            let signals = &r.stats.flow.signals;
            let delay = up + down + notice;
            assert!(signals.count > 0);
            assert_eq!(signals.count, r.stats.flow.missed);
            assert!((signals.sum_ms / signals.count as f64 - delay).abs() < 1e-6);
            assert_eq!(signals.timely, if delay < 10. { signals.count } else { 0 });
        }
    }

    #[test]
    fn missing_pulses_block_remote_but_not_local_action() {
        let a = play(true, 1., 1., 0., Condition::All);
        let b = play(false, 1., 1., 0., Condition::All);
        assert_eq!(a.stats.flow.missed, b.stats.flow.missed);
        assert!(a.stats.flow.signals.count < a.stats.flow.missed);
        assert_eq!(b.stats.flow.signals.count, b.stats.flow.missed);
    }

    #[test]
    fn zero_time_host_approval_reproduces_local_selection() {
        let a = play(true, 0., 0., 0., Condition::Compositor);
        let b = play(false, 0., 0., 0., Condition::Compositor);
        assert_eq!(a.stats.flow.stages, b.stats.flow.stages);
        assert_eq!(a.stats.flow.after.displaced, b.stats.flow.after.displaced);
    }
}
