//! Opt-in ×2 recovery lab. Pickers observe misses after they occur. Test windows
//! are selected offline, independently of the picker's actions or feedback.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Schedule {
    #[default]
    Legacy,
    Scattered,
    Isolated,
}

impl Schedule {
    pub fn planned(self, j: u64, seed: u64) -> bool {
        match self {
            Self::Legacy => {
                let slot = j + seed % 71;
                slot % 227 == 0 || slot % 1379 < 2
            }
            Self::Scattered => {
                // Independent timing within each block. At least 45 clean ticks between runs.
                let mut rng = Rng::new(seed ^ 0xe67b ^ (j / 180).wrapping_mul(0x9e3779b97f4a7c15));
                let start = rng.next_u64() % 132;
                let len = if rng.chance(0.25) { 2 } else { 1 };
                (start..start + len).contains(&(j % 180))
            }
            Self::Isolated => j == 1000 + seed % 97,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    #[default]
    Normal,
    Keep,
    Bypass,
    Remap,
    Shield,
    Drain,
    Repair,
    Swap,
    Local,
    Short,
    Select,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reaction {
    #[default]
    Every,
    Retained,
    Delayed,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Trial {
    pub schedule: Schedule,
    pub action: Action,
    /// An attempted submission used the selected surface before failing.
    pub consume: bool,
    pub mixed: bool,
    pub reaction: Reaction,
    /// Run the same network faults but suppress injected missed presentations.
    pub placebo: bool,
}

impl Trial {
    pub fn with_arm(mut self, arm: &str) -> Self {
        self.action = match arm.split_once('_').map(|(_, a)| a) {
            None => Action::Normal,
            Some("keep") => Action::Keep,
            Some("bypass") => Action::Bypass,
            Some("remap") => Action::Remap,
            Some("shield") => Action::Shield,
            Some("drain") => Action::Drain,
            Some("repair") => Action::Repair,
            Some("local") => Action::Local,
            Some("short") => Action::Short,
            Some("select" | "remote") => Action::Select,
            Some("swap") => Action::Swap,
            _ => panic!("unknown recovery policy"),
        };
        self
    }
}

#[derive(Default, Debug, Clone)]
pub struct Aftermath {
    pub local_picks: u64,
    pub local_acks: u64,
    pub queued_real_drops: u64,
    pub queued_synth_drops: u64,
    pub displaced: u64,
    pub chosen_lost: u64,
    pub overdue_ready: u64,
}

impl Action {
    fn horizon(self) -> i64 {
        match self {
            Self::Keep | Self::Bypass | Self::Remap | Self::Short => 2,
            Self::Normal => 0,
            _ => 8,
        }
    }

    fn recycles(self) -> bool {
        matches!(
            self,
            Self::Repair | Self::Swap | Self::Local | Self::Short | Self::Select
        )
    }
}

impl Client<'_> {
    // Failure injection only. The type of a failed submission becomes
    // observable by the controller when the submission actually fails.
    pub(super) fn consumes(&self, j: i64) -> bool {
        let t = self.model.trial;
        t.consume
            || (t.mixed
                && Rng::new(self.seed ^ 0xf303 ^ (j as u64 / 180).wrapping_mul(0x4bf0b91e76c27039))
                    .chance(0.5))
    }

    pub(super) fn note_miss(&mut self, j: i64) {
        if self.model.trial.reaction == Reaction::Every || !self.consumes(j) {
            self.miss_at = Some(j);
        }
    }

    // Delay the local actuation by one presentation period. Keep the
    // original end of the recovery interval, including on a double miss.
    fn delay(&self) -> i64 {
        i64::from(self.model.trial.reaction == Reaction::Delayed)
    }

    fn elapsed(&self, j: i64) -> i64 {
        self.miss_at.map_or(i64::MAX, |m| j - m)
    }

    pub(super) fn local_receipt(&self, j: i64, target: Option<i64>) -> bool {
        let limit = match self.model.trial.action {
            Action::Remap | Action::Short => 2,
            Action::Select if target.is_some_and(|t| t != j) => 8,
            Action::Shield | Action::Repair | Action::Swap => 8,
            _ => 0,
        };
        (1 + self.delay()..=limit).contains(&self.elapsed(j))
    }

    pub(super) fn after_miss_pick(&self, j: i64, command: Directive) -> Option<usize> {
        let a = self.model.trial.action;
        let elapsed = self.elapsed(j);
        let head = self.ready.front()?;
        if !(1 + self.delay()..=a.horizon()).contains(&elapsed)
            || matches!(a, Action::Normal | Action::Shield)
        {
            return self.governed_pick(j, command);
        }
        let due = |v: &Video| v.target.is_none_or(|k| k <= j);
        let repeated = Some(head.id) == self.last;
        if a == Action::Remap && !repeated && head.target.is_some_and(|t| t <= j + 1) {
            // Assign the next two local opportunities in arrival order.
            return Some(0);
        }
        if a == Action::Keep {
            return self.governed_pick(j, Directive::Ordered);
        }
        if head.target.is_some_and(|t| t < j) {
            let next = self.ready.get(1);
            let paired_real = next
                .is_some_and(|q| due(q) && !head.picture.2 && q.picture.2 && head.id.0 == q.id.0);
            if a == Action::Bypass && paired_real {
                return Some(1);
            }
            let any_due = matches!(a, Action::Drain | Action::Repair);
            if any_due || (a.recycles() && !head.picture.2) {
                // Use only the existing poll allowance. At close the head is the fallback.
                if next.is_none() && !self.at_close {
                    return None;
                }
                if paired_real || (any_due && next.is_some_and(due)) {
                    return Some(1);
                }
            }
        }
        self.governed_pick(j, command)
    }

    // A full queue normally refuses the incoming picture. During recovery
    // recycle an obsolete interpolation instead when its real is already here.
    pub(super) fn replace_index(&self, v: Video) -> Option<usize> {
        let a = self.model.trial.action;
        if !a.recycles() || !(self.delay()..a.horizon()).contains(&self.elapsed(self.last_poll)) {
            return None;
        }
        self.ready.iter().enumerate().find_map(|(k, g)| {
            let r = self.ready.get(k + 1).unwrap_or(&v);
            (!g.picture.2
                && g.id.0 == r.id.0
                && r.picture.2
                && g.target.is_some_and(|t| t <= self.last_poll))
            .then_some(k)
        })
    }
}

pub const EXTRA:&str=",windows,burst_windows,fresh8,real8,age8,age32,recovery_tick,unsettled,tail8,extra_holds,local_picks,local_acks,dropped_real,dropped_synth,displaced,chosen_lost,overdue_ready,f1,f2,f3,f4,f5,f6,f7,f8,r1,r2,r3,r4,r5,r6,r7,r8,a1,a2,a3,a4,a5,a6,a7,a8";

/// Measure the same complete windows in every arm including the placebo.
/// The first of the eight opportunities is immediately after the last missed tick.
/// Time to three consecutive fresh pictures is censored at nine ticks.
pub fn windows(shown: &[Shown], seed: u64, trial: Trial, c: &Aftermath) -> String {
    let scheduled = |j: usize| trial.schedule.planned(j as u64, seed);
    let mut sums = [0.; 41];
    let mut release = 0.;
    for (j, s) in shown.iter().enumerate() {
        if let Some(pic) = s.picture {
            release = pic.1;
        }
        if s.t < 5000.
            || j + 32 >= shown.len()
            || !scheduled(j)
            || (1..=32).any(|i| scheduled(j + i))
        {
            continue;
        }
        sums[0] += 1.;
        sums[1] += f64::from(j > 0 && scheduled(j - 1));
        let mut last = release;
        let mut stable = 0;
        let mut time = 9;
        let mut holding = s.picture.is_none();
        let mut prefix = true;
        for (i, tick) in shown[j + 1..=j + 32].iter().enumerate() {
            if let Some(p) = tick.picture {
                last = p.1;
            }
            let age = tick.t - last;
            if i >= 8 {
                sums[5] += age / 24.;
                continue;
            }
            let fresh = tick.picture.is_some();
            let real = tick.picture.is_some_and(|p| p.2);
            sums[2] += f64::from(fresh);
            sums[3] += f64::from(real);
            sums[4] += age / 8.;
            stable = if fresh { stable + 1 } else { 0 };
            if stable == 3 {
                time = time.min(i + 1);
            }
            if holding && !fresh {
                sums[8] += 1.;
            }
            holding = !fresh;
            prefix &= holding;
            sums[9] += f64::from(prefix);
            sums[17 + i] += f64::from(fresh);
            sums[25 + i] += f64::from(real);
            sums[33 + i] += age;
        }
        sums[6] += time as f64;
        sums[7] += f64::from(time == 9);
    }
    let n = sums[0].max(1.);
    for x in &mut sums[2..] {
        *x /= n;
    }
    for (k, value) in [
        c.local_picks,
        c.local_acks,
        c.queued_real_drops,
        c.queued_synth_drops,
        c.displaced,
        c.chosen_lost,
        c.overdue_ready,
    ]
    .iter()
    .enumerate()
    {
        sums[10 + k] = *value as f64;
    }
    sums.iter().map(|x| format!(",{x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::video;
    use super::*;
    use crate::{
        governor::{Governor, Method},
        scenario,
    };

    #[test]
    fn after_miss_wait_for_paired_real_only_until_poll_close() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        c.model.trial.action = Action::Select;
        let mid = video(3, 1, Kind::Synth(0.5));
        c.ready.push_back(mid);
        let pick = |c: &Client, j| c.after_miss_pick(j, Directive::Ordered);
        assert_eq!(pick(&c, 4), Some(0));
        c.miss_at = Some(3);
        assert_eq!(pick(&c, 4), None);
        c.at_close = true;
        assert_eq!(pick(&c, 4), Some(0));
        c.ready.push_back(video(4, 1, Kind::Real));
        assert_eq!(pick(&c, 4), Some(0)); // unrelated
        c.ready[1] = video(3, 1, Kind::Real);
        c.ready[1].target = Some(5);
        assert_eq!(pick(&c, 4), Some(0)); // not due
        assert_eq!(pick(&c, 5), Some(1));
        assert_eq!(pick(&c, 11), Some(1));
        assert_eq!(pick(&c, 12), Some(0)); // expired
        c.ready[0] = video(2, 1, Kind::Real);
        assert_eq!(pick(&c, 5), Some(0));
    }

    #[test]
    fn recycle_only_overdue_pairs_in_the_recovery_interval() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        c.model.trial.action = Action::Select;
        c.model.target_slots = 2;
        c.ready
            .extend([video(2, 1, Kind::Real), video(3, 1, Kind::Synth(0.5))]);
        let v = video(3, 1, Kind::Real);
        c.last_poll = 3;
        assert_eq!(c.replace_index(v), None);
        c.miss_at = Some(2);
        c.last_poll = 2;
        assert_eq!(c.replace_index(v), None);
        c.last_poll = 10;
        assert_eq!(c.replace_index(v), None);
        c.last_poll = 3;
        assert_eq!(c.replace_index(video(4, 1, Kind::Real)), None);
        assert_eq!(c.admit(v, Headset::InOrder).unwrap().id, (3, 0.5));
        assert_eq!(c.ready.len(), 2);
        assert!(c.ready.iter().all(|v| v.picture.2));
    }

    #[test]
    fn only_shifted_receipts_are_local_under_select() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        c.model.trial.action = Action::Select;
        c.miss_at = Some(7);
        assert!(!c.local_receipt(7, Some(5)));
        assert!(c.local_receipt(8, Some(7)));
        assert!(!c.local_receipt(8, Some(8)));
        assert!(!c.local_receipt(8, None));
        assert!(c.local_receipt(15, Some(16)));
        assert!(!c.local_receipt(16, Some(15)));
        c.model.trial.action = Action::Short;
        assert!(c.local_receipt(9, Some(9)));
        assert!(!c.local_receipt(10, Some(8)));
    }

    #[test]
    fn a_late_local_signal_cannot_replace_a_picture_in_the_first_period() {
        let trace = Trace::default();
        let mut c = Client::new(Model::default(), 1, &trace, 10.);
        c.model.trial.action = Action::Select;
        c.model.trial.reaction = Reaction::Delayed;
        c.model.trial.consume = true;
        c.note_miss(2);
        assert_eq!(c.miss_at, None);
        c.model.trial.consume = false;
        c.note_miss(3);
        c.ready
            .extend([video(3, 1, Kind::Synth(0.5)), video(3, 1, Kind::Real)]);
        assert!(!c.local_receipt(4, Some(3)));
        assert!(c.local_receipt(5, Some(3)));
        assert_eq!(c.after_miss_pick(4, Directive::Ordered), Some(0));
        assert_eq!(c.after_miss_pick(5, Directive::Ordered), Some(1));
        let incoming = video(4, 1, Kind::Real);
        c.last_poll = 3;
        assert_eq!(c.replace_index(incoming), None);
        c.last_poll = 4;
        assert_eq!(c.replace_index(incoming), Some(0));
        c.last_poll = 11;
        assert_eq!(c.replace_index(incoming), None);
    }

    #[test]
    fn known_hold_trajectory_counts_visible_age_and_carry() {
        let mut shown: Vec<_> = (0..1033)
            .map(|j| {
                let t = 10. * j as f64;
                Shown {
                    t,
                    picture: Some((t - 40., t - 40., j % 2 == 0)),
                    pose_ticks: Some(1),
                }
            })
            .collect();
        for s in &mut shown[1000..1002] {
            s.picture = None;
        }
        let trial = Trial {
            schedule: Schedule::Isolated,
            ..Trial::default()
        };
        let csv = windows(&shown, 0, trial, &Aftermath::default());
        let row: BTreeMap<_, _> = EXTRA
            .split(',')
            .skip(1)
            .zip(csv.split(',').skip(1).map(|s| s.parse::<f64>().unwrap()))
            .collect();
        for (key, value) in [
            ("windows", 1.),
            ("fresh8", 7.),
            ("real8", 4.),
            ("age8", 42.5),
            ("age32", 40.),
            ("a1", 60.),
            ("a2", 40.),
            ("tail8", 1.),
            ("extra_holds", 1.),
            ("recovery_tick", 4.),
            ("unsettled", 0.),
        ] {
            assert!((row[key] - value).abs() < 1e-8, "{key}");
        }
        assert!(windows(&shown[..1032], 0, trial, &Aftermath::default()).starts_with(",0,"));
    }

    #[test]
    fn lost_surface_is_distinct_from_an_unavailable_poll() {
        let sc = &scenario::builtin()[0];
        assert_eq!(sc.ticks_per_frame, 2);
        let simulate = |consume, placebo| {
            let model = Model {
                condition: Condition::Compositor,
                target_slots: 2,
                trial: Trial {
                    schedule: Schedule::Scattered,
                    action: Action::Select,
                    consume,
                    placebo,
                    ..Trial::default()
                },
                ..Model::default()
            };
            let g = Governor::predictive(2, sc.period_ms, Method::Forecast);
            run(sc, 41, Box::new(g), model, &Trace::default())
        };
        let a = simulate(false, false);
        let b = simulate(true, false);
        let c = simulate(false, true);
        assert_eq!(a.stats.flow.missed, b.stats.flow.missed);
        assert_eq!(a.stats.flow.after.chosen_lost, 0);
        assert!(b.stats.flow.after.chosen_lost > 0);
        assert_eq!(c.stats.flow.missed, 0);
        assert_eq!(c.stats.flow.after.displaced, 0);
        assert_eq!(a.shown.len(), c.shown.len());
        for (j, s) in a.shown.iter().enumerate() {
            if Schedule::Scattered.planned(j as u64, 41) {
                assert!(s.picture.is_none() && b.shown[j].picture.is_none());
            }
        }
    }
}
