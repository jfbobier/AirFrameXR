"""Checks for ×2 timing interventions, aggregation and controlled factor changes."""
import csv
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import governor_selection as study
import governor_score as score


class Selection(unittest.TestCase):
    def test_factor_differences_hold_the_other_two_caps_equal(self):
        rows = []
        for i in range(3):
            for n, policy in enumerate(score.FACTOR_NAMES):
                row = {k: 0 for k in (*score.DELTAS, "host", "queue", "trimmed")}
                row.update(case=str(i), arm=policy + "_close",
                           age=i + (n & 1) + 2 * (n & 2) + 4 * (n & 4))
                rows.append(row)
        result = list(study.changes("factor", rows))
        self.assertEqual([r["delta_age"] for r in result], [1, 4, 16])
        self.assertEqual(result[0]["age_lo"], 1)

    def test_probe_pairs_and_censoring(self):
        example = dict.fromkeys((*study.SIGNALS, *study.OUTCOMES), 0)
        example.update(case="test", m=2, ticks=1000, period=10, seed=10, idx=100, wait_T=0.35)
        rows = [dict(example, arm=f"{h}_{a}", first=int(a == "take"),
                     next=int(a == "wait"), age32=80 + int(a == "wait"))
                for h in study.POLICIES for a in ("take", "wait")]
        with tempfile.TemporaryDirectory() as directory, patch.object(score, "metrics"), \
                patch.object(study.loop, "diagnostics"), patch.object(study.host, "timing"):
            path = Path(directory) / "probe.csv"

            def write(items):
                with path.open("w", newline="") as f:
                    writer = csv.DictWriter(f, fieldnames=rows[0].keys())
                    writer.writeheader()
                    writer.writerows(items)

            write(rows)
            both = next(r for r in study.probe_summary(path)
                        if r["host"] == "both" and r["kind"] == "all" and r["readiness"] == "ready")
            self.assertEqual((both["decisions"], both["age32"], both["lost_next"]), (2, -1, 1))
            write(rows[:-1])
            with self.assertRaises(ValueError):
                list(study.twins(path))
            write(rows + rows[:1])
            with self.assertRaises(ValueError):
                list(study.twins(path))
            write([dict(rows[0], idx=99), *rows[1:]])
            with self.assertRaises(ValueError):
                list(study.twins(path))
            write([dict(x, idx=-1) for x in rows])
            self.assertEqual(list(study.twins(path)), [None, None])

    def test_repeatability_of_interval(self):
        self.assertEqual(study.interval([1., 1., 1.]), (1., 1.))
        lo, hi = study.interval([0., 2., 4.])
        self.assertAlmostEqual(lo + hi, 4.)


if __name__ == "__main__":
    unittest.main()
