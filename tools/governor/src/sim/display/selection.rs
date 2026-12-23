//! Optional advances at the end of an already-open display poll.
use super::*;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    #[default]
    Original,
    Close,
    Ready,
    Pair,
    OnceTake,
    OnceWait,
}

#[derive(Clone, Copy, Debug)]
struct State {
    real: bool,
    previous_hold: bool,
    disturbed: bool,
    wait_t: f64,
    lag: i64,
    recent_miss: bool,
    after_early: i64,
}

impl State {
    fn allows(self, rule: Rule) -> bool {
        match rule {
            Rule::Close | Rule::OnceTake | Rule::OnceWait => true,
            Rule::Original => false,
            Rule::Ready => self.previous_hold || self.wait_t >= 0.35,
            // Preserve the real endpoint for its scheduled tick if it arrived
            // late. An interpolation can advance during uninterrupted playback.
            Rule::Pair => {
                self.previous_hold || self.wait_t >= 0.35 || (!self.real && !self.disturbed)
            }
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Decisions {
    opportunities: u64,
    advances: u64,
    real: u64,
    disturbed: u64,
    last: Option<i64>,
    trial: Option<(usize, State)>,
}

impl Client<'_> {
    // This is reached only when the ordinary picker left the poll open.
    pub(super) fn at_deadline(
        &self,
        j: i64,
        now: f64,
        shown: &[Shown],
        log: &mut Decisions,
    ) -> bool {
        let Some(v) = self.ready.front() else {
            return false;
        };
        let Some(cmd) = v.command else { return false };
        if v.target != Some(j + 1)
            || self.last.is_some_and(|id| v.id <= id)
            || self.after_miss_pick(j, cmd).is_some()
        {
            return false;
        }
        let state = State {
            real: v.picture.2,
            previous_hold: self.empty_run > 0,
            disturbed: shown.iter().rev().take(6).any(|x| x.picture.is_none()),
            wait_t: (now - v.decoded) / self.period,
            lag: j - v.stamp,
            recent_miss: self.miss_at.is_some_and(|m| j - m <= 8),
            after_early: log.last.map_or(-1, |tick| j - tick),
        };
        let rule = self.model.selection;
        let mut take = state.allows(rule);
        // In the paired experiment, the intervention is the first optional
        // decision after a seed-keyed landmark. Both policies otherwise take.
        if matches!(rule, Rule::OnceWait | Rule::OnceTake)
            && log.trial.is_none()
            && now >= 5500. + 22000. * Rng::new(self.seed ^ 0x51c9e3).unit()
        {
            log.trial = Some((shown.len(), state));
            take = rule == Rule::OnceTake;
        }
        if take {
            log.last = Some(j);
        }
        if now >= 5000. {
            log.opportunities += 1;
            log.advances += u64::from(take);
            log.real += u64::from(take && state.real);
            log.disturbed += u64::from(take && state.disturbed);
        }
        take
    }
}

pub const HEADER: &str = ",opportunities,advances,early_real,early_disturbed";
pub const PROBE: &str = ",idx,actual_real,prev_hold,disturbed,wait_T,lag_T,after_miss,since_early,first,next,fresh4,fresh8,fresh32,real32,age8,age32,tail32,hitch32,spacing32,pose32";
impl Decisions {
    pub fn csv(&self) -> String {
        format!(
            ",{},{},{},{}",
            self.opportunities, self.advances, self.real, self.disturbed
        )
    }
    // Scoring only. Exactly the same span around the same poll in each twin.
    pub fn intervention(&self, shown: &[Shown], period: f64) -> String {
        let Some((i, s)) = self
            .trial
            .filter(|(i, _)| *i >= 12 && *i + 32 <= shown.len())
        else {
            return ",-1".repeat(PROBE.matches(',').count());
        };
        let mut out = format!(
            ",{i},{},{},{},{},{},{},{}",
            s.real as u8,
            s.previous_hold as u8,
            s.disturbed as u8,
            s.wait_t,
            s.lag,
            s.recent_miss as u8,
            s.after_early
        );
        let mut fresh = 0;
        let mut real = 0;
        let mut ages = 0.;
        let mut tail = 0;
        let mut hitch = 0;
        let mut run = shown[..i]
            .iter()
            .rev()
            .take_while(|x| x.picture.is_none())
            .count();
        let Some(mut release) = shown[..i].iter().rev().find_map(|x| x.picture.map(|p| p.1)) else {
            return ",-1".repeat(PROBE.matches(',').count());
        };
        let mut eight = 0.;
        let ticks = &shown[i..i + 32];
        out += &format!(
            ",{},{}",
            ticks[0].picture.is_some() as u8,
            ticks[1].picture.is_some() as u8
        );
        for (n, x) in ticks.iter().enumerate() {
            if let Some(p) = x.picture {
                release = p.1;
                real += p.2 as usize;
                fresh += 1;
                run = 0;
            } else {
                run += 1;
                tail += usize::from(run >= 2);
                hitch += usize::from(run == 3);
            }
            ages += x.t - release;
            if n == 3 || n == 7 {
                out += &format!(",{fresh}");
            }
            if n == 7 {
                eight = ages / 8.;
            }
        }
        let span = &shown[i - 12..i + 32];
        let times: Vec<_> = span.iter().filter_map(|x| x.picture.map(|_| x.t)).collect();
        let spacing: Vec<_> = times.windows(2).map(|p| p[1] - p[0]).collect();
        let pose: Vec<_> = span
            .iter()
            .filter_map(|x| x.pose_ticks.map(|a| a as f64))
            .collect();
        let st = crate::metrics::alternations(&spacing, period / 2.);
        let pt = crate::metrics::alternations(&pose, 0.5);
        out + &format!(
            ",{fresh},{real},{eight},{},{tail},{hitch},{st},{pt}",
            ages / 32.
        )
    }
}
#[cfg(test)]
mod tests {
    use super::super::tests::video;
    use super::*;

    fn state(wait_t: f64) -> State {
        State {
            wait_t,
            real: true,
            disturbed: false,
            previous_hold: false,
            lag: 3,
            recent_miss: false,
            after_early: -1,
        }
    }

    #[test]
    fn late_pictures_have_different_successor_risks() {
        let late = state(0.34);
        assert!(late.allows(Rule::Close));
        assert!(!late.allows(Rule::Ready));
        assert!(!late.allows(Rule::Pair));
        assert!(state(0.35).allows(Rule::Ready));
        let mid = State {
            real: false,
            ..late
        };
        assert!(mid.allows(Rule::Pair));
        assert!(!mid.allows(Rule::Ready));
        assert!(!State {
            disturbed: true,
            ..mid
        }
        .allows(Rule::Pair));
        for rule in [Rule::Ready, Rule::Pair] {
            assert!(State {
                previous_hold: true,
                disturbed: true,
                ..late
            }
            .allows(rule));
        }
    }

    #[test]
    fn only_optional_unseen_one_tick_advances_are_measured() {
        let tr = Trace::default();
        let mut c = Client::new(
            Model {
                selection: Rule::Ready,
                target_slots: 2,
                ..Model::default()
            },
            1,
            &tr,
            10.,
        );
        c.at_close = true;
        let mut v = video(7, 3, Kind::Real);
        v.command = Some(Directive::Ordered);
        v.decoded = 5000.;
        c.ready.push_back(v);
        let mut d = Decisions::default();
        assert!(!c.at_deadline(5, 5004., &[], &mut d));
        assert!(!c.at_deadline(6, 5002., &[], &mut d));
        assert!(c.at_deadline(6, 5004., &[], &mut d));
        c.last = Some(v.id);
        assert!(!c.at_deadline(6, 5004., &[], &mut d));
        c.last = None;
        c.empty_run = 2;
        assert!(!c.at_deadline(6, 5004., &[], &mut d));
        assert_eq!(c.pick(Headset::InOrder, 6), Some(0));
        c.empty_run = 0;
        c.ready.push_back(video(8, 4, Kind::Real));
        assert!(!c.at_deadline(6, 5004., &[], &mut d));
        assert_eq!(c.pick(Headset::InOrder, 6), Some(0));
        assert_eq!((d.opportunities, d.advances), (2, 1));
    }

    #[test]
    fn intervention_changes_only_one_vote_and_censors_incomplete_windows() {
        let tr = Trace::default();
        let mut c = Client::new(
            Model {
                selection: Rule::OnceWait,
                ..Model::default()
            },
            1,
            &tr,
            10.,
        );
        c.at_close = true;
        let mut v = video(7, 3, Kind::Real);
        v.command = Some(Directive::Ordered);
        c.ready.push_back(v);
        let mut log = Decisions::default();
        let mut shown = vec![
            Shown {
                t: 100.,
                picture: Some((80., 70., true)),
                pose_ticks: Some(3)
            };
            12
        ];
        assert!(c.at_deadline(6, 5000., &shown, &mut log));
        assert!(!c.at_deadline(6, 30000., &shown, &mut log));
        assert!(c.at_deadline(6, 30100., &shown, &mut log));
        assert_eq!(
            log.intervention(&shown, 10.),
            ",-1".repeat(PROBE.matches(',').count())
        );
        for j in 0..32 {
            shown.push(Shown {
                t: 110. + j as f64 * 10.,
                picture: None,
                pose_ticks: None,
            });
        }
        let s = log.intervention(&shown, 10.);
        let v: Vec<_> = s.split(',').skip(1).collect();
        assert_eq!(v.len(), PROBE.matches(',').count());
        assert_eq!(&v[14..18], &["75", "195", "31", "1"]);
    }
}
