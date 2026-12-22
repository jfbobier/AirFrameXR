//! The reward (docs/PLAN_2_1_FRAME_GOVERNOR.md, section 3), computed from what each display tick of the headset shows.
//!
//! One measured quantity per picture, the onset age: the display time of the first tick that shows it, minus its content time (the
//! release of its game frame; interpolated for a generated picture). Its flatness is the stability, its level is the latency.

/// One display tick of the headset.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    /// display time of the tick, ms
    pub t: f64,
    /// the new picture this tick shows, if any: (content time, input time, a rendered frame and not a generated one). The content time
    /// is the display time its game frame was told to render for (what a game animates to): the cadence is judged on it. The input
    /// time is that frame's release (the game reads the controllers after it): the age is measured from it. Both interpolated for a
    /// generated picture.
    pub picture: Option<(f64, f64, bool)>,
    /// a frame was shown (a new picture, or one sent again): the display ticks between its tracking sample and this tick
    pub pose_ticks: Option<i64>,
}

/// What an isolated step costs, in ms of age per step per second (plan 3.3; a start value, not pinned).
pub const J_MS_S: f64 = 1.5;

#[derive(Clone, Copy, Debug, Default)]
pub struct Tiers {
    pub seconds: f64,
    // tier 1: stability
    /// runs of 3 or more ticks without a new picture, per minute
    pub hitches_min: f64,
    /// the median onset age of a 1 s window moved by half a period or more against the window before, and the two windows after it
    /// stayed at the new level: a change of regime, not a late frame's second. Per minute
    pub shifts_min: f64,
    /// share of the 1 s windows in which more than 5 % of the pictures carry a step: a stretch of uneven pacing, a beat
    pub uneven: f64,
    /// cadence judder, per minute: runs of five or more swings in a row, alternating up and down, each at least half a period, in the
    /// time from one new picture to the next or in the age of the shown frames' tracking sample (plan 4.8: what a regime that flips,
    /// 25 / 35 ms or 57 / 67 ms, looks like)
    pub judder_min: f64,
    // tier 2: frame rate
    /// rendered frames shown per second
    pub fps: f64,
    // tier 3: latency
    pub age_ms: f64,
    /// steps per second. A step: a picture held one tick more or less than the stream's cadence, or a content jump that differs from the
    /// cadence by a period (a difference under 1 ms is none). A repeated tick is 1, a skipped frame is 1, a repeat and a skip are 2.
    pub steps_s: f64,
    /// age + J x steps
    pub score_ms: f64,
    // beside the tiers
    /// share of ticks without a new picture
    pub stale: f64,
    /// the stream's cadence: ticks per picture (the most frequent hold)
    pub cadence: u32,
    /// the guard on the pose path (plan 3.4): the age of the shown frames' tracking sample in ticks, and how often it changes from one
    /// shown frame to the next, per second (an alternating sample age trembles on the Vision Pro)
    pub pose_ticks: f64,
    pub pose_flips_s: f64,
}

pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let i = ((sorted.len() - 1) as f64 * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Runs of five or more consecutive swings of a series that alternate in sign, each at least `min_swing`.
pub fn alternations(series: &[f64], min_swing: f64) -> u64 {
    let (mut runs, mut run, mut last) = (0u64, 0u32, 0.0f64);
    for w in series.windows(2) {
        let swing = w[1] - w[0];
        if swing.abs() >= min_swing && (run == 0 || swing * last < 0.0) {
            run += 1;
        } else {
            if run >= 5 {
                runs += 1;
            }
            run = if swing.abs() >= min_swing { 1 } else { 0 };
        }
        last = swing;
    }
    runs + (run >= 5) as u64
}

pub fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    percentile(&s, 0.5)
}

/// The tiers of a run. `period_ms`: the display period. Ticks before the first picture are left out (nothing was streaming).
pub fn tiers(shown: &[Shown], period_ms: f64) -> Tiers {
    let Some(first) = shown.iter().position(|s| s.picture.is_some()) else {
        return Tiers::default();
    };
    let shown = &shown[first..];
    let t0 = shown[0].t;
    let seconds = ((shown[shown.len() - 1].t - t0 + period_ms) / 1000.0).max(1e-9);

    // hitches: runs of 3 or more ticks without a new picture
    let (mut hitches, mut run, mut stale) = (0u64, 0u32, 0u64);
    // pictures: (display time, content time, rendered, ticks held, input time)
    let mut pics: Vec<(f64, f64, bool, u32, f64)> = vec![];
    for s in shown {
        match s.picture {
            Some((c, input, r)) => {
                if run >= 3 {
                    hitches += 1;
                }
                run = 0;
                pics.push((s.t, c, r, 1, input));
            }
            None => {
                run += 1;
                stale += 1;
                pics.last_mut().expect("the first tick has a picture").3 += 1;
            }
        }
    }
    if run >= 3 {
        hitches += 1;
    }
    let rendered = pics.iter().filter(|p| p.2).count();
    let age_ms = pics.iter().map(|p| p.0 - p.4).sum::<f64>() / pics.len() as f64;

    // the cadence: the most frequent hold (the last picture's hold is cut by the end of the run)
    let mut count = [0u32; 8];
    for p in &pics[..pics.len().saturating_sub(1)] {
        count[(p.3 as usize).min(7)] += 1;
    }
    let cadence = (1..8).max_by_key(|h| (count[*h], std::cmp::Reverse(*h))).unwrap_or(1) as u32;
    let cadence = if count[cadence as usize] == 0 { 1 } else { cadence };

    // steps per picture: its hold against the cadence, and its content jump against the cadence
    let nwin = (seconds.ceil() as usize).max(1);
    let mut win_pics = vec![0u32; nwin];
    let mut win_steps = vec![0u32; nwin];
    let mut win_age: Vec<Vec<f64>> = vec![Vec::new(); nwin];
    let mut steps = 0.0;
    for (i, p) in pics.iter().enumerate() {
        let mut s = 0.0;
        if i + 1 < pics.len() {
            s += (p.3 as f64 - cadence as f64).abs();
        }
        if i > 0 {
            let d = ((p.1 - pics[i - 1].1) - cadence as f64 * period_ms).abs();
            if d >= 1.0 {
                s += d / period_ms;
            }
        }
        steps += s;
        let w = (((p.0 - t0) / 1000.0) as usize).min(nwin - 1);
        win_pics[w] += 1;
        if s > 0.0 {
            win_steps[w] += 1;
        }
        win_age[w].push(p.0 - p.4);
    }
    let (mut uneven, mut wn, mut shifts) = (0u32, 0u32, 0u64);
    // a window with almost nothing shown is a hitch's, not a level
    let med: Vec<Option<f64>> = (0..nwin).map(|w| if win_pics[w] < 5 { None } else { Some(median(&win_age[w])) }).collect();
    let half = period_ms / 2.0;
    for w in 0..nwin {
        if med[w].is_none() {
            continue;
        }
        wn += 1;
        if win_steps[w] as f64 > 0.05 * win_pics[w] as f64 {
            uneven += 1;
        }
        if w >= 1 && w + 2 < nwin {
            if let (Some(a), Some(b), Some(c), Some(d)) = (med[w - 1], med[w], med[w + 1], med[w + 2]) {
                if (b - a).abs() >= half && (c - b).abs() < half && (d - b).abs() < half {
                    shifts += 1;
                }
            }
        }
    }

    let onsets: Vec<f64> = pics.windows(2).map(|w| w[1].0 - w[0].0).collect();
    let pose_ms: Vec<f64> = shown.iter().filter_map(|s| s.pose_ticks).map(|p| p as f64 * period_ms).collect();
    let judder = alternations(&onsets, period_ms / 2.0) + alternations(&pose_ms, period_ms / 2.0);
    let poses: Vec<i64> = shown.iter().filter_map(|s| s.pose_ticks).collect();
    let pose_flips = poses.windows(2).filter(|w| w[0] != w[1]).count();
    let steps_s = steps / seconds;
    Tiers {
        seconds,
        hitches_min: hitches as f64 * 60.0 / seconds,
        shifts_min: shifts as f64 * 60.0 / seconds,
        uneven: if wn > 0 { uneven as f64 / wn as f64 } else { 0.0 },
        judder_min: judder as f64 * 60.0 / seconds,
        fps: rendered as f64 / seconds,
        age_ms,
        steps_s,
        score_ms: age_ms + J_MS_S * steps_s,
        stale: stale as f64 / shown.len() as f64,
        cadence,
        pose_ticks: poses.iter().sum::<i64>() as f64 / poses.len().max(1) as f64,
        pose_flips_s: pose_flips as f64 / seconds,
    }
}

/// The mean of several runs' tiers (the seeds of one scenario).
pub fn mean(all: &[Tiers]) -> Tiers {
    let n = all.len().max(1) as f64;
    let f = |g: fn(&Tiers) -> f64| all.iter().map(g).sum::<f64>() / n;
    Tiers {
        seconds: f(|t| t.seconds),
        hitches_min: f(|t| t.hitches_min),
        shifts_min: f(|t| t.shifts_min),
        uneven: f(|t| t.uneven),
        judder_min: f(|t| t.judder_min),
        fps: f(|t| t.fps),
        age_ms: f(|t| t.age_ms),
        steps_s: f(|t| t.steps_s),
        score_ms: f(|t| t.score_ms),
        stale: f(|t| t.stale),
        cadence: all.first().map(|t| t.cadence).unwrap_or(1),
        pose_ticks: f(|t| t.pose_ticks),
        pose_flips_s: f(|t| t.pose_flips_s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: f64 = 10.0;

    /// `hold[i]` ticks for picture i, the content advancing `content_step` per picture, the first shown at age `age0`
    fn stream(holds: &[u32], content_step: f64, age0: f64) -> Vec<Shown> {
        let mut v = vec![];
        let mut tick = 0u32;
        for (i, h) in holds.iter().enumerate() {
            for k in 0..*h {
                let t = tick as f64 * T + 100.0;
                let c = i as f64 * content_step + 100.0 - age0;
                v.push(Shown { t, picture: if k == 0 { Some((c, c, true)) } else { None }, pose_ticks: if k == 0 { Some(4) } else { None } });
                tick += 1;
            }
        }
        v
    }

    #[test]
    fn a_frame_per_tick_is_flat() {
        let m = tiers(&stream(&[1; 1000], T, 40.0), T);
        assert_eq!((m.hitches_min, m.shifts_min, m.steps_s, m.uneven, m.cadence), (0.0, 0.0, 0.0, 0.0, 1));
        assert!((m.age_ms - 40.0).abs() < 1e-9 && (m.fps - 100.0).abs() < 0.2, "{m:?}");
    }

    #[test]
    fn a_locked_half_rate_is_as_flat_as_the_full_rate() {
        // each frame shown two ticks, the game released every two periods: steady, at half the frame rate
        let m = tiers(&stream(&[2; 500], 2.0 * T, 40.0), T);
        assert_eq!((m.hitches_min, m.shifts_min, m.steps_s, m.uneven, m.cadence), (0.0, 0.0, 0.0, 0.0, 2));
        assert!((m.fps - 50.0).abs() < 0.2 && (m.stale - 0.5).abs() < 1e-9, "{m:?}");
    }

    #[test]
    fn one_late_frame_in_order_is_one_step_and_a_shift() {
        // frame 500 is a tick late and the frames behind it follow in order: the age goes up one period and stays
        let mut holds = vec![1u32; 1000];
        holds[499] = 2;
        let m = tiers(&stream(&holds, T, 40.0), T);
        assert_eq!((m.hitches_min, m.uneven), (0.0, 0.0));
        assert!((m.steps_s * m.seconds - 1.0).abs() < 1e-9, "{m:?}");
        assert!((m.shifts_min * m.seconds / 60.0 - 1.0).abs() < 1e-9, "the level moved a whole period and stayed: {m:?}");
    }

    #[test]
    fn a_repeat_and_a_skip_are_two_steps_and_no_shift() {
        // tick 200 shows nothing new and its frame is never shown: the content jumps two periods at tick 201, the age is unchanged
        let mut v = stream(&[1; 400], T, 40.0);
        v[200].picture = None;
        let m = tiers(&v, T);
        assert!((m.steps_s * m.seconds - 2.0).abs() < 1e-9, "{m:?}");
        assert_eq!((m.hitches_min, m.shifts_min, m.uneven), (0.0, 0.0, 0.0));
        assert!((m.age_ms - 40.0).abs() < 1e-9, "{m:?}");
    }

    #[test]
    fn three_ticks_without_a_picture_are_a_hitch() {
        let mut v = stream(&[1; 400], T, 40.0);
        for s in &mut v[100..103] {
            s.picture = None;
        }
        assert!(tiers(&v, T).hitches_min > 0.0);
        let mut v = stream(&[1; 400], T, 40.0);
        for s in &mut v[100..102] {
            s.picture = None;
        }
        assert_eq!(tiers(&v, T).hitches_min, 0.0);
    }

    #[test]
    fn a_stretch_of_repeats_and_skips_is_uneven_and_a_single_one_is_not() {
        // 8 % of the frames dropped for two seconds of a ten second run
        let mut v = stream(&[1; 1000], T, 40.0);
        for i in (300..500).step_by(12) {
            v[i].picture = None;
        }
        let m = tiers(&v, T);
        assert!((m.uneven - 0.2).abs() < 1e-9, "{m:?}");
        let mut v = stream(&[1; 1000], T, 40.0);
        v[300].picture = None;
        assert_eq!(tiers(&v, T).uneven, 0.0);
    }

    #[test]
    fn judder_is_an_alternation_that_lasts() {
        // one late frame swings up and down once: no judder
        let mut v = stream(&[1; 400], T, 40.0);
        v[200].picture = None;
        assert_eq!(tiers(&v, T).judder_min, 0.0);
        // holds of 1 and 2 ticks in turn for half a second: the interval between pictures swings 10 ms each way
        let mut holds = vec![1u32; 300];
        for i in 100..130 {
            holds[i] = 1 + (i % 2) as u32;
        }
        assert!(tiers(&stream(&holds, T, 40.0), T).judder_min > 0.0);
        // the tracking sample's age flipping between 4 and 5 ticks
        let mut v = stream(&[1; 400], T, 40.0);
        for (i, s) in v.iter_mut().enumerate().skip(100).take(20) {
            s.pose_ticks = Some(4 + (i % 2) as i64);
        }
        assert!(tiers(&v, T).judder_min > 0.0);
        assert_eq!(alternations(&[10.0, 20.0, 10.0, 20.0, 10.0], 5.0), 0, "four swings are not five");
        assert_eq!(alternations(&[10.0, 20.0, 10.0, 20.0, 10.0, 20.0], 5.0), 1);
    }

    #[test]
    fn an_uneven_70_fps_on_100_hz_is_uneven_all_along() {
        // 7 frames per 10 ticks, the content advancing evenly: holds 1 and 2 alternate
        let holds: Vec<u32> = (0..700).map(|i| if i % 7 == 1 || i % 7 == 3 || i % 7 == 5 { 2 } else { 1 }).collect();
        let m = tiers(&stream(&holds, T * 10.0 / 7.0, 40.0), T);
        assert!(m.uneven > 0.99 && m.steps_s > 20.0, "{m:?}");
        assert!((m.fps - 70.0).abs() < 0.5, "{m:?}");
    }
}
