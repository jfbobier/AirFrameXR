//! Measurement only. Count the state at the repeat, not a presumed root cause.
use super::Client;

pub const HEADER:&str=",sampled_outputs,deadline_age,over100_pct,rep_miss,rep_same,rep_ready,rep_wire,rep_empty,hitch_miss,hitch_same,hitch_ready,hitch_wire,hitch_empty,drop_g,drop_r,resends,skips";

#[derive(Clone, Debug, Default)]
pub struct Timing {
    deadline: Option<f64>,
    samples: u64,
    age: f64,
    stale: u64,
    repeats: [usize; 5],
    hitches: [usize; 5],
    run: usize,
    pub(super) unshown: [usize; 2],
}
impl Timing {
    pub(super) fn received(&mut self, deadline: f64) {
        self.deadline = Some(deadline);
    }
    pub(in crate::sim) fn output(&mut self, now: f64) {
        if let Some(at) = self.deadline {
            self.samples += 1;
            self.age += now - at;
            self.stale += u64::from(now - at > 100.);
        }
    }
    pub(super) fn tick(&mut self, c: &Client<'_>, fresh: bool, missed: bool, picked: bool) {
        if fresh {
            self.run = 0;
            return;
        }
        let idx = if missed {
            0
        } else if picked {
            1
        } else if !c.ready.is_empty() {
            2
        } else if c
            .transit
            .iter()
            .any(|v| c.last.is_none_or(|last| v.id > last))
        {
            3
        } else {
            4
        };
        self.run += 1;
        self.repeats[idx] += 1;
        self.hitches[idx] += usize::from(self.run == 3);
    }
    pub fn csv(&self, repeats: usize, hitches: usize, again: u64, skips: u64) -> String {
        assert_eq!(self.repeats.iter().sum::<usize>(), repeats);
        assert_eq!(self.hitches.iter().sum::<usize>(), hitches);
        let n = self.samples.max(1) as f64;
        let mut line = format!(
            ",{},{},{}",
            self.samples,
            self.age / n,
            100. * self.stale as f64 / n
        );
        for x in self
            .repeats
            .iter()
            .chain(&self.hitches)
            .chain(&self.unshown)
        {
            line.push_str(&format!(",{x}"));
        }
        format!("{line},{again},{skips}")
    }
}
