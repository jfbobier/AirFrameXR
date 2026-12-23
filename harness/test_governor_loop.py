"""Coverage of the closed-loop analysis invariants."""
import unittest

import governor_loop as loop


class Attribution(unittest.TestCase):
    def test_stage_sum_and_receipts(self):
        row = {k: 1 for k in loop.STAGES + loop.JUDDER + loop.COUNTERS}
        row["age"] = 8.
        row["judder_min"] = 2.
        self.assertEqual(loop.diagnostics(row)["held"], 1.)
        for key, value in (("age", 10.), ("age", float("nan")), ("judder_min", 4.), ("encoder", -1.), ("host", float("nan")),
                           ("pending_peak", 513), ("forced_acks", 3)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                loop.diagnostics({**row, key: value})

    def test_strict_count_and_means_are_case_weighted(self):
        row = {k: 0 for k in loop.COUNTERS + loop.STAGES + loop.JUDDER + loop.score.MEASURED + loop.score.DIAGNOSTICS}
        row.update({"delta_" + k: 0 for k in loop.score.DELTAS})
        row.update(suite="test", mode="x2", budget_T="", arm="elastic", reasons="younger",
                   seeds=8, worst_freeze_ms=10., supported=0, strict=1, fps=90., verdict="gain")
        other = dict(row, strict=0, seeds=4, fps=100., worst_freeze_ms=30.)
        result, = loop.summarize([row, other])
        self.assertEqual(result["gains"], 2)
        self.assertEqual(result["strict"], 1)
        self.assertEqual(result["runs"], 12)
        self.assertEqual(result["worst_freeze_ms"], 30.)
        self.assertEqual(result["fps"], 95.)


if __name__ == "__main__":
    unittest.main()
