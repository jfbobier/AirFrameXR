//! Measurements at the headset. Every scored display tick is a new real,
//! a new interpolation or a repeat, regardless of the tracking stamp.
use crate::metrics::{alternations, percentile, tiers, Shown};

#[derive(Debug)]
pub struct Measurements {
    pub ticks: usize,
    pub real: usize,
    pub generated: usize,
    pub repeats: usize,
    pub repeat_tail: usize,
    pub longest: usize,
    pub hitches: usize,
    pub judder_min: f64,
    pub onset_judder_min: f64,
    pub pose_judder_min: f64,
    pub uneven: f64,
    pub age_ms: f64,
    pub age_p95_ms: f64,
    pub age_p99_ms: f64,
    pub onset_ms: f64,
}

pub fn measure(shown: &[Shown], period: f64, start_ms: f64) -> Result<Measurements, &'static str> {
    let cut = shown.partition_point(|s| s.t < start_ms);
    let scored = &shown[cut..];
    if scored.is_empty() {
        return Err("empty measurement window");
    }
    let mut release = shown[..cut]
        .iter()
        .rev()
        .find_map(|s| s.picture.map(|p| p.1));
    let (mut real, mut generated, mut run, mut longest, mut hitches, mut repeat_tail) =
        (0, 0, 0, 0, 0, 0);
    let mut ages = Vec::with_capacity(scored.len());
    let mut onset_sum = 0.;
    for s in scored {
        if let Some((_, input, is_real)) = s.picture {
            if is_real {
                real += 1;
            } else {
                generated += 1;
            }
            release = Some(input);
            onset_sum += s.t - input;
            run = 0;
        } else {
            run += 1;
            longest = longest.max(run);
            // A five-tick freeze is worse than a three-tick one even at equal hitch count.
            repeat_tail += usize::from(run >= 2);
            hitches += usize::from(run == 3);
        }
        let age = s.t - release.ok_or("no picture at measurement start")?;
        if !age.is_finite() || age < 0. {
            return Err("invalid input age");
        }
        ages.push(age);
    }
    if real + generated == 0 {
        return Err("no new pictures in measurement window");
    }
    let ticks = scored.len();
    let t = tiers(scored, period);
    // Keep the inherited combined guard. Attribute its two components over
    // exactly the window used by tiers, starting at the first fresh picture.
    let sample = &scored[scored.iter().position(|s| s.picture.is_some()).unwrap()..];
    let times: Vec<_> = sample
        .iter()
        .filter(|s| s.picture.is_some())
        .map(|s| s.t)
        .collect();
    let spacing: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let poses: Vec<_> = sample
        .iter()
        .filter_map(|s| s.pose_ticks)
        .map(|n| n as f64 * period)
        .collect();
    let per_min = |values: &[f64]| alternations(values, period / 2.) as f64 * 60. / t.seconds;
    let onset_judder_min = per_min(&spacing);
    let pose_judder_min = per_min(&poses);
    assert!((onset_judder_min + pose_judder_min - t.judder_min).abs() < 1e-7);
    ages.sort_by(f64::total_cmp);
    Ok(Measurements {
        ticks,
        real,
        generated,
        repeats: ticks - real - generated,
        repeat_tail,
        longest,
        hitches,
        judder_min: t.judder_min,
        onset_judder_min,
        pose_judder_min,
        uneven: t.uneven,
        age_ms: ages.iter().sum::<f64>() / ticks as f64,
        age_p95_ms: percentile(&ages, 0.95),
        age_p99_ms: percentile(&ages, 0.99),
        onset_ms: onset_sum / (real + generated) as f64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracking_age_swings_are_distinct_from_spacing_swings() {
        let mut ticks: Vec<_> = (0..30).map(|i| tick(i, Some(true))).collect();
        for (i, s) in ticks.iter_mut().enumerate() {
            s.pose_ticks = Some(5 + (i % 2) as i64);
        }
        let sample = measure(&ticks, 10., 0.).unwrap();
        assert!(sample.pose_judder_min > 0.);
        assert_eq!(sample.onset_judder_min, 0.);
        for (i, s) in ticks.iter_mut().enumerate() {
            s.pose_ticks = Some(5);
            if i % 3 == 1 {
                s.picture = None;
            }
        }
        let sample = measure(&ticks, 10., 0.).unwrap();
        assert_eq!(sample.pose_judder_min, 0.);
        assert!(sample.onset_judder_min > 0.);
    }

    fn tick(i: usize, real: Option<bool>) -> Shown {
        let t = i as f64 * 10. + 60.;
        Shown {
            t,
            picture: real.map(|r| (t - 20., t - 40., r)),
            pose_ticks: Some(3),
        }
    }
    #[test]
    fn score_leading_and_trailing_holds_and_age_each_tick() {
        let v = [
            tick(0, Some(true)),
            tick(1, None),
            tick(2, Some(false)),
            tick(3, Some(true)),
            tick(4, None),
            tick(5, None),
            tick(6, None),
            tick(7, None),
        ];
        let m = measure(&v, 10., 70.).unwrap();
        assert_eq!((m.ticks, m.real, m.generated, m.repeats), (7, 1, 1, 5));
        assert_eq!((m.hitches, m.longest, m.repeat_tail), (1, 4, 3));
        assert_eq!((m.onset_ms, m.age_p95_ms), (40., 80.));
        assert!((m.age_ms - 390. / 7.).abs() < 1e-9);
    }
    #[test]
    fn no_video_is_invalid() {
        assert!(measure(&[tick(1, None)], 10., 0.).is_err());
        assert!(measure(&[tick(1, Some(true)), tick(2, None)], 10., 80.).is_err());
        assert!(measure(&[], 10., 0.).is_err());
    }
}
