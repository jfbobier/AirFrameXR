//! Decisions before release and before encoding. No scenario parameters or future events.
use super::*;
use crate::sim::display::Pulse;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Keep planned releases away from estimated tracking packet arrivals.
    Phase,
    /// Wait briefly on a duplicate render sample.
    Latch,
    /// Phase and latch together.
    Sync,
    /// Target the middle of each tracking period, with a bounded latch.
    Center,
    /// Record predicted admission conflicts while retaining Elastic decisions.
    Shadow,
    /// Replace the trim decision when there is enough feedback.
    Admit,
    /// Elastic, tighter upstream margin and deadline-aware wait.
    Forecast,
    /// Guard with a smaller upstream margin and deadline-aware wait.
    Reserve,
    /// Omit on either the old rule or a predicted conflict.
    Overlay,
    /// Guard with only the smaller margin.
    Margin,
    /// Guard with only the deadline-aware wait.
    Window,
    /// Forecast with continuously capped margins, even when prediction expires.
    Clamp,
    /// Clamp while fresh, fixed local pacing when the pulse is stale.
    Bounded,
    /// Reserve when fresh, the same fixed fallback as Bounded otherwise.
    Guarded,
    /// Fixed pacing without pulses. Receipt phase correction still runs.
    Fixed,
    /// Independently test the three nominal Guard values without status updates.
    Constant { game: bool, head: bool, trim: bool },
    /// Fixed pacing without extending the normal render wait.
    Short,
}

#[derive(Default)]
struct Samples(VecDeque<f64>);

impl Samples {
    fn add(&mut self, value: f64) {
        if self.0.len() == 64 {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }
    fn quantile(&self, q: f64) -> Option<f64> {
        if self.0.len() < 8 {
            return None;
        }
        let mut data = [0.; 64];
        let n = self.0.len();
        for (x, v) in data.iter_mut().zip(&self.0) {
            *x = *v;
        }
        let i = ((n - 1) as f64 * q).round() as usize;
        Some(*data[..n].select_nth_unstable_by(i, f64::total_cmp).1)
    }
}

#[derive(Clone, Copy, Debug)]
struct Sent {
    target: Option<i64>,
    tick: u64,
    sent: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Decision {
    pub generated: i64,
    pub real: i64,
    pub alone: i64,
    pub first_tick: u64,
    pub omit: bool,
    pub conflict: bool,
    pub capacity: bool,
    pub in_flight: usize,
}

pub(super) struct Predict {
    method: Method,
    arrival: Samples,
    last_sample: Option<i64>,
    render_stamp: Option<i64>,
    waits: u64,

    projected: u64,
    link: Samples,
    enc_g: Samples,
    enc_r: Samples,
    pulse: Option<Pulse>,
    sent: VecDeque<Sent>,
    current: Option<(u64, Decision)>,
}

impl Predict {
    pub(super) fn ignore_pulse(&self, p: &Pulse, h: &Host) -> bool {
        matches!(
            self.method,
            Method::Fixed | Method::Constant { .. } | Method::Short
        ) || (matches!(self.method, Method::Bounded | Method::Guarded)
            && h.now - p.deadline_ms > 100.)
    }
    fn new(method: Method) -> Self {
        Self {
            method,
            arrival: Samples::default(),
            last_sample: None,
            render_stamp: None,
            waits: 0,

            projected: 0,
            link: Samples::default(),
            enc_g: Samples::default(),
            enc_r: Samples::default(),
            pulse: None,
            sent: VecDeque::new(),
            current: None,
        }
    }
    // Measure the arrival phase in the host's clock. A missing sample does not shift its successors.
    fn sample(&mut self, h: &Host) {
        let Some(&j) = h.samples.back() else { return };
        if self.last_sample.is_none_or(|old| j > old) {
            self.arrival.add(h.sample_at - j as f64 * h.period);
            self.last_sample = Some(j);
        }
    }
    pub(super) fn wait(&mut self, h: &Host, planned: f64, late: u32) -> Option<f64> {
        if !matches!(self.method, Method::Latch | Method::Sync | Method::Center) || late >= 3 {
            return None;
        }
        let latest = h.samples.back().copied()?;
        if Some(latest) != self.render_stamp {
            return None;
        }
        let until = planned + 0.28 * h.period;
        if until <= h.now + 1e-8 {
            return None;
        }
        self.waits += 1;
        Some(until)
    }
    pub(super) fn render(&mut self, h: &Host) {
        self.render_stamp = h.samples.back().copied();
    }
    pub(super) fn adjust(&mut self, h: &Host, err: Option<f64>, normal: f64, dt: f64) -> f64 {
        if self.method == Method::Latch {
            return normal;
        }
        let (Some(err), Some(offset)) = (err, self.arrival.quantile(0.50)) else {
            return normal;
        };
        let t = h.period;
        if h.now - h.sample_at > 2. * t {
            return normal;
        }
        let phase = (h.now - offset).rem_euclid(t);
        let spread = self.arrival.quantile(0.85).unwrap() - self.arrival.quantile(0.15).unwrap();
        let guard = (spread * 0.85 + 1.3).clamp(0.22 * t, 0.40 * t);
        let desired = (phase - err).rem_euclid(t);
        let mut correction = err;
        if self.method == Method::Center {
            correction = (phase - 0.5 * t).clamp(err - 0.45 * t, err + 0.45 * t);
        } else if desired < guard || desired > t - guard {
            let boundary = if desired < guard {
                desired
            } else {
                desired - t
            };
            // Earlier is safer when on the sample boundary. Prefer the current
            // side in the hysteresis band so that jitter cannot reverse the move.
            let after = boundary > 0.08 * t || (boundary > -0.05 * t && phase < 0.5 * t);
            correction += boundary + if after { -guard } else { guard };
        }
        let step = (dt * 0.017).min(0.25);
        let mv = if correction.abs() > 0.22 {
            correction.clamp(-step, step)
        } else {
            0.
        };
        self.projected += u64::from((mv - normal).abs() > 1e-8);
        mv
    }
    fn received(&mut self, p: &Pulse) {
        if p.fresh {
            self.link.add(p.cost[4]);
        }
        if let Some(last) = p.decoded_tick {
            while self.sent.front().is_some_and(|x| x.tick <= last) {
                self.sent.pop_front();
            }
        }
        self.pulse = Some(*p);
    }
    fn encoded(&mut self, o: &Output, now: f64, cost: f64) {
        if matches!(o.kind, Kind::Synth(_)) {
            self.enc_g.add(cost)
        } else {
            self.enc_r.add(cost)
        }
        if self.sent.len() >= 64 {
            self.sent.pop_front();
        }
        self.sent.push_back(Sent {
            sent: now,
            tick: o.tick,
            target: o.target,
        });
    }
    // Estimate the first usable tick for a generated output, the real endpoint
    // on the next encoder slot, and the real alone if we omit the interpolation.
    fn project(&self, h: &Host, tick: u64, target: i64) -> Option<Decision> {
        let p = self.pulse?;
        let t = h.period;
        if h.now - p.deadline_ms > 100. || p.deadline_ms - h.now > t || p.capacity == 0 {
            return None;
        }
        let link = self.link.quantile(0.5)?;
        let real = self.enc_r.quantile(0.50)?;
        let synth = self.enc_g.quantile(0.50)?;
        let margin = (self.link.quantile(0.85)? - link).clamp(0., 0.45 * t);
        let slot = |time: f64| p.tick + ((time - p.deadline_ms) / t).ceil() as i64;
        if (target - slot(h.now + link + synth)).abs() > 4 {
            return None;
        }
        let mut tail = (p.tick + (p.capacity - p.free) as i64).max(p.queue_tail.unwrap_or(p.tick));
        let mut arrivals = 0;
        for s in &self.sent {
            let ready = slot(s.sent + link).max(p.tick + 1);
            if s.tick < tick && ready > tail - p.capacity as i64 + 1 {
                tail = (tail + 1).max(ready).max(s.target.unwrap_or(ready));
                arrivals += 1;
            }
        }
        let available = slot(h.now + synth + link);
        let following = slot(h.tick_time_of(tick + 1).max(h.now + synth) + real + link);
        let single = slot(h.now + real + link + margin);
        let generated = available.max(target).max(tail + 1);
        let endpoint = following.max(target + 1);
        let blocked = (tail - available + 1) >= p.capacity as i64;
        let conflict = generated >= endpoint;
        let useful = single.max(tail + 1).max(target) <= generated + 1;
        let omit = (conflict || blocked) && useful;
        Some(Decision {
            generated,
            first_tick: tick,
            real: endpoint.max(generated + 1),
            alone: single.max(target).max(tail + 1),
            omit,
            conflict,
            capacity: blocked,
            in_flight: arrivals,
        })
    }
    pub(super) fn choose(
        &mut self,
        h: &Host,
        tick: u64,
        d: Option<i64>,
        f: Frame,
        old: bool,
    ) -> bool {
        self.current = None;
        let Some(mut x) = d.and_then(|v| self.project(h, tick, tick as i64 + v)) else {
            return old;
        };
        // A shadow recommendation is recorded even when the older rule already
        // shortened this pair. Only the flags actually sent test its marginal value.
        let skip = match self.method {
            Method::Admit => x.omit,
            Method::Overlay => old || x.omit,
            _ => old,
        };
        if self.method != Method::Shadow {
            x.omit = skip;
        }
        self.current = Some((f.n, x));
        skip
    }
}

impl Governor {
    pub fn predictive(m: u32, period: f64, method: Method) -> Self {
        let off = matches!(
            method,
            Method::Phase | Method::Latch | Method::Sync | Method::Center
        );
        assert_eq!(m, if off { 1 } else { 2 });
        let mut g = Self::coordinated(
            m,
            period,
            if matches!(
                method,
                Method::Guarded | Method::Reserve | Method::Margin | Method::Window
            ) {
                Strategy::Guard
            } else {
                Strategy::Elastic
            },
        );
        if off && method != Method::Latch {
            g.tune.stamp_guard_ms = 0.;
        }
        g.predict = Some(Predict::new(method));
        g
    }
    pub(super) fn limit_pair(&self, h: &Host, game: f64, head: f64) -> (f64, f64) {
        let Some(p) = &self.predict else {
            return (game, head);
        };
        if p.method == Method::Clamp {
            return (game.min(0.22 * h.period), head.min(0.90 * h.period));
        }
        if self.m != 2 || p.pulse.is_none_or(|a| h.now - a.deadline_ms > 100.) {
            return (game, head);
        }
        let (a, b) = match p.method {
            Method::Forecast | Method::Bounded => (0.22, 0.90),
            Method::Guarded | Method::Reserve | Method::Margin => (0.28, 1.05),
            _ => return (game, head),
        };
        (game.min(a * h.period), head.min(b * h.period))
    }
    pub(super) fn fixed_limits(&self) -> (f64, f64, f64) {
        match self.predict.as_ref().map(|p| p.method) {
            Some(Method::Constant { game, head, trim }) => (
                if game { 0.28 } else { 0.22 },
                if head { 1.03 } else { 0.88 },
                if trim { 1.53 } else { 1.40 },
            ),
            _ => (0.22, 0.88, 1.40),
        }
    }
    // No scenario knowledge. Age is measured against the last accepted
    // headset deadline converted to the simulated host clock.
    pub(super) fn fixed_pacing(&self, h: &Host) -> bool {
        self.predict.as_ref().is_some_and(|p| match p.method {
            Method::Fixed | Method::Constant { .. } | Method::Short => true,
            Method::Bounded | Method::Guarded => {
                p.pulse.is_none_or(|a| h.now - a.deadline_ms > 100.)
            }
            _ => false,
        })
    }

    pub(super) fn time_for_pair(&self, h: &Host, tick: u64, tick_time: f64) -> f64 {
        let end = tick_time + self.tune.latest_start_ms;
        let Some(p) = &self.predict else { return end };
        if self.fixed_pacing(h) && p.method != Method::Short {
            return end.max(tick_time + 0.60 * h.period);
        }
        if self.m != 2
            || !matches!(
                p.method,
                Method::Forecast
                    | Method::Reserve
                    | Method::Window
                    | Method::Clamp
                    | Method::Bounded
                    | Method::Guarded
            )
        {
            return end;
        }
        let (Some(clock), Some(d), Some(service), Some(link)) = (
            p.pulse,
            self.d,
            p.enc_g.quantile(0.65),
            p.link.quantile(0.65),
        ) else {
            return end;
        };
        if h.now - clock.deadline_ms > 100. {
            return end;
        }
        let deadline = clock.deadline_ms + (tick as i64 + d - clock.tick) as f64 * h.period;
        (deadline - service - link).clamp(end, end.max(tick_time + 0.60 * h.period))
    }

    pub(super) fn got_sample(&mut self, h: &Host) {
        if let Some(p) = &mut self.predict {
            if self.m == 1 {
                p.sample(h)
            }
        }
    }
    pub(super) fn got_pulse(&mut self, pulse: &Pulse) {
        if let Some(p) = &mut self.predict {
            if self.m == 2 {
                p.received(pulse)
            }
        }
    }
    pub(super) fn got_encoded(&mut self, o: &Output, now: f64, cost: f64) {
        if let Some(p) = &mut self.predict {
            if self.m == 2 {
                p.encoded(o, now, cost)
            }
        }
    }
    pub(super) fn estimate(&self, o: &Output) -> Option<Decision> {
        if o.kind == Kind::Again {
            return None;
        }
        self.predict
            .as_ref()?
            .current
            .filter(|(n, _)| *n == o.b.n)
            .map(|(_, x)| x)
    }
    pub(super) fn phase_stats(&self) -> (u64, u64) {
        self.predict
            .as_ref()
            .map_or((0, 0), |p| (p.waits, p.projected))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> Host {
        Host {
            period: 10.,
            tick_time: 1000.,
            now: 1000.,
            tick: 100,
            ticks_per_frame: 2,
            intake: VecDeque::new(),
            intake_waiting: 0,
            samples: VecDeque::from([98, 99]),
            sample_at: 999.,
            last_sent_stamp: 98,
        }
    }
    fn frame() -> Frame {
        Frame {
            n: 40,
            release: 981.,
            arrival: 999.,
            stamp: 97,
            told: 1020.,
            ticket: 100,
        }
    }
    fn pulse() -> Pulse {
        Pulse {
            deadline_ms: 980.,
            tick: 98,
            free: 2,
            capacity: 2,
            decoded_tick: Some(95),
            queue_tail: None,
            fresh: true,
            missed_submit: false,
            forced: false,
            refused: false,
            cost: [0., 0., 0., 0., 10., 0., 0., 0.],
        }
    }
    fn trained(method: Method) -> Predict {
        let mut p = Predict::new(method);
        for _ in 0..12 {
            p.enc_r.add(4.);
            p.enc_g.add(6.);
            p.received(&pulse());
        }
        p
    }
    #[test]
    fn no_forecast_before_training_or_on_stale_feedback() {
        let mut h = host();
        let mut p = Predict::new(Method::Admit);
        p.received(&pulse());
        assert!(p.project(&h, 100, 102).is_none());
        p = trained(Method::Admit);
        let a = p.project(&h, 100, 102).unwrap();
        assert_eq!((a.generated, a.real, a.omit), (102, 103, false));
        h.now += 110.;
        assert!(p.project(&h, 100, 102).is_none());
        assert!(p.choose(&h, 100, Some(2), frame(), true));
    }
    #[test]
    fn pending_video_changes_prediction_until_decoded() {
        let h = host();
        let mut p = trained(Method::Admit);
        p.sent.push_back(Sent {
            sent: 996.,
            tick: 99,
            target: Some(102),
        });
        let x = p.project(&h, 100, 102).unwrap();
        assert!(x.conflict && x.omit);
        assert_eq!((x.generated, x.real, x.in_flight), (103, 104, 1));
        p.received(&Pulse {
            decoded_tick: Some(99),
            ..pulse()
        });
        assert!(p.sent.is_empty());
        assert!(!p.project(&h, 100, 102).unwrap().conflict);
    }
    #[test]
    fn shadow_and_overlay_log_the_same_conflict_but_only_one_acts() {
        for method in [Method::Shadow, Method::Overlay] {
            let mut p = trained(method);
            p.received(&Pulse {
                queue_tail: Some(103),
                free: 0,
                ..pulse()
            });
            assert_eq!(
                p.choose(&host(), 100, Some(2), frame(), false),
                method == Method::Overlay
            );
            let x = p.current.unwrap().1;
            assert!(x.capacity && x.omit);
        }
    }
    #[test]
    fn predicted_wait_has_a_deadline_and_reverts_when_reports_stop() {
        let mut g = Governor::predictive(2, 10., Method::Reserve);
        let mut h = host();
        g.d = Some(3);
        g.predict = Some(trained(Method::Reserve));
        assert_eq!(g.time_for_pair(&h, 100, 1000.), 1006.);
        assert_eq!(g.limit_pair(&h, 10., 10.).0, 0.28 * 10.);
        h.now = 1110.;
        assert_eq!(g.time_for_pair(&h, 111, 1110.), 1113.);
        assert_eq!(g.limit_pair(&h, 10., 10.), (10., 10.));
    }
    #[test]
    fn fixed_wait_and_short_wait_differ_only_in_cutoff() {
        let h = host();
        for (method, ms) in [(Method::Fixed, 6.), (Method::Short, 3.)] {
            let mut g = Governor::predictive(2, 10., method);
            g.pulse(&pulse(), &h);
            assert!(g.fixed_pacing(&h));
            assert!(g.predict.as_ref().unwrap().pulse.is_none());
            assert_eq!(g.time_for_pair(&h, 100, 1000.), 1000. + ms);
            assert_eq!(g.update_budget(&h), 2.2);
        }
    }

    #[test]
    fn expired_budget_rejects_continuously_arriving_old_reports() {
        let mut h = host();
        let mut g = Governor::predictive(2, 10., Method::Bounded);
        assert!(g.fixed_pacing(&h));
        h.now = 1080.;
        g.pulse(&pulse(), &h);
        assert!(!g.fixed_pacing(&h));
        h.now = 1091.;
        let late = Pulse {
            deadline_ms: 990.,
            tick: 99,
            ..pulse()
        };
        g.pulse(&late, &h);
        assert_eq!(g.predict.as_ref().unwrap().pulse.unwrap().tick, 98);
        assert!(g.fixed_pacing(&h));
        assert_eq!(g.time_for_pair(&h, 109, 1090.), 1096.);
        assert_eq!(g.update_budget(&h), 2.2);
        assert!(matches!(
            g.command(&h),
            Some(crate::sim::display::Directive::Ordered)
        ));
        g.pulse(
            &Pulse {
                deadline_ms: 1090.,
                tick: 109,
                ..pulse()
            },
            &h,
        );
        assert!(!g.fixed_pacing(&h));
        let mut clamp = Governor::predictive(2, 10., Method::Clamp);
        clamp.pulse(&late, &h);
        assert_eq!(clamp.limit_pair(&h, 10., 10.), (2.2, 9.));
        assert_eq!(clamp.time_for_pair(&h, 109, 1090.), 1093.);
    }

    #[test]
    fn guarded_switches_from_reserve_to_fixed_limits() {
        let mut h = host();
        let mut g = Governor::predictive(2, 10., Method::Guarded);
        g.pulse(&pulse(), &h);
        assert!(!g.fixed_pacing(&h));
        assert_eq!(g.limit_pair(&h, 10., 15.), (0.28 * 10., 10.5));
        h.now = 1080.01;
        assert!(g.fixed_pacing(&h));
        assert_eq!(g.update_budget(&h), 2.2);
        assert_eq!(g.time_for_pair(&h, 108, 1080.), 1086.);
    }

    #[test]
    fn latch_is_bounded_and_yields_to_a_fresh_pose_or_slow_game() {
        let mut p = Predict::new(Method::Center);
        let mut h = host();
        h.ticks_per_frame = 1;
        p.render(&h);
        assert_eq!(p.wait(&h, h.now, 0), Some(1002.8));
        assert_eq!(p.wait(&h, 994., 0), None);
        assert_eq!(p.wait(&h, h.now, 3), None);
        h.samples.push_back(100);
        assert_eq!(p.wait(&h, h.now, 0), None);
        assert_eq!(p.render_stamp, Some(99));
    }
    #[test]
    fn quantiles_only_cover_the_last_64_observations() {
        let mut s = Samples::default();
        for i in 0..80 {
            s.add(i as f64)
        }
        assert_eq!(s.quantile(0.), Some(16.));
        assert_eq!(s.quantile(1.), Some(79.));
    }

    #[test]
    fn static_reserves_fixed_headroom_without_status() {
        let h = host();
        let mut g = Governor::predictive(
            2,
            10.,
            Method::Constant {
                game: true,
                head: true,
                trim: true,
            },
        );
        g.pulse(&pulse(), &h);
        assert!(g.predict.as_ref().unwrap().pulse.is_none());
        assert_eq!(g.fixed_limits(), (0.28, 1.03, 1.53));
        assert_eq!(g.update_budget(&h), 0.28 * 10.);
        assert_eq!(g.tune.headset_cap_ms, 1.03 * 10.);
        assert_eq!(g.time_for_pair(&h, 100, 1000.), 1006.);
    }

    #[test]
    fn reject_retired_phase_data_even_if_presented_in_order() {
        let h = host();
        let mut g = Governor::predictive(2, 10., Method::Fixed).with_current_mapping();
        g.d = Some(2);
        g.d_since = 99;
        let r = Report {
            tick: 98,
            target: Some(101),
            shown_at: Some(101),
            slack_ms: 2.,
            early_ms: -1.,
        };
        assert_eq!(g.report(&r, &h), 0.);
        assert_eq!(g.head_last, 0.);
        g.report(
            &Report {
                tick: 99,
                target: Some(101),
                shown_at: Some(101),
                ..r
            },
            &h,
        );
        assert_eq!(g.head_last, h.now);
    }
}
