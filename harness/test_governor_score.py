"""Run with python3 -m unittest discover -s harness -p test_governor_score.py."""
import csv
import tempfile
import unittest
from pathlib import Path

import governor_score as score


def screen(m, budget=0.5, width=0, **changes):
    # Beneficial frame rates are positive in published deltas.
    diff = {k: (0., 0.) for k in score.DELTAS}
    for k, v in changes.items():
        mean, se = v if isinstance(v, tuple) else (v, 0.)
        diff[k] = (-mean if k in ("fps", "real_fps") else mean, se)
    return score.judge(diff, m, 10., budget, width)[0]


class Objectives(unittest.TestCase):
    def test_fg_age_gain_preserves_both_kinds_of_throughput(self):
        self.assertEqual(screen(2, age=-2.), "gain")
        self.assertEqual(screen(2, age=-2., real_fps=-0.4, fps=2.), "tradeoff")
        self.assertEqual(screen(3, age=-2., fps=-0.4), "tradeoff")
        self.assertEqual(screen(3, real_fps=1.), "secondary")

    def test_off_budget_in_periods(self):
        self.assertEqual(screen(1, fps=1., age=4.), "gain")
        self.assertEqual(screen(1, budget=0., fps=1., age=4.), "tradeoff")
        self.assertEqual(screen(1, fps=1., age=5.01), "tradeoff")
        self.assertEqual(screen(1, budget=1., fps=1., age=5.01), "gain")
        self.assertEqual(screen(1, age=-4.), "flat")

    def test_equal_fps_fewer_repeated_periods_in_long_runs(self):
        self.assertEqual(screen(1, tail_pct=-0.2), "gain")
        self.assertEqual(screen(1, judder_min=-15.), "secondary")
        self.assertEqual(screen(1, fps=2., hitches_min=0.3), "tradeoff")
        self.assertEqual(screen(2, age=-8., p95=11.), "tradeoff")

    def test_paired_sensitivity(self):
        self.assertEqual(screen(2, age=(-0.8, 0.2)), "gain")
        self.assertEqual(screen(2, width=2, age=(-0.8, 0.2)), "flat")
        with self.assertRaises(ValueError):
            score.paired({1: {}, 2: {}}, {1: {}, 3: {}})

    def test_accounting_and_incomplete_pairs(self):
        r = dict(case="sample", seed=1, arm="floor", m=1, period=10, ticks=100, real=90,
                 generated=0, repeats=10, tail=1, longest=2, hitches=0, uneven=0, judder_min=0,
                 age=52, p95=56, p99=59, onset=51, picks=95, wait50=4, wait90=9, host_lead=2)
        self.assertEqual(score.metrics(r)["fps"], 90)
        for invalid in [dict(ticks=101), dict(real=89, generated=1), dict(age=float("nan"))]:
            with self.assertRaises(ValueError):
                score.metrics({**r, **invalid})
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "check.csv"
            for bad, msg in [({}, "incomplete panel"), (dict(ticks=101, repeats=11), "unequal display exposure")]:
                with path.open("w", newline="") as f:
                    w = csv.DictWriter(f, fieldnames=r.keys())
                    w.writeheader()
                    w.writerows([r, {**r, "arm": "direct", **bad}])
                with self.assertRaisesRegex(ValueError, msg):
                    score.load(path)


if __name__ == "__main__":
    unittest.main()
