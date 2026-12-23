"""Invariants for the delay sweep and one-period selection experiment."""
import unittest
import governor_host as host
import governor_score as score


class ReturnPath(unittest.TestCase):
    def test_event_partition(self):
        row = {k: 0 for k in host.COUNTS + host.TIMES}
        for k in host.STATES:
            row["rep_" + k] = row["hitch_" + k] = 1
        row.update(period=10, ticks=6000, repeats=5, hitches=5)
        self.assertEqual(host.timing(row)["hitch_same_min"], 1.)
        for k, n in (("hitches", 6), ("rep_empty", -1), ("over100_pct", 101),
                     ("ticks", 0), ("deadline_age", float("nan"))):
            with self.subTest(key=k), self.assertRaises(ValueError):
                host.timing({**row, k: n})

    def test_unmatched_cases_rejected(self):
        with self.assertRaises(ValueError):
            list(host.contrast({"A": {}}, {"B": {}}, "x", "p2"))

    def test_earlier_selection_is_matched_to_its_own_host(self):
        def runs(age):
            template = {k: 0.0 for k in score.DELTAS}
            return {k: dict(template, longest_ms=10., age=age) for k in [1, 2]}
        sample = {("A", 2, 10.): {"reserve": runs(82), "forecast": runs(77),
                                   "reserve_close": runs(81)}}
        row, = host.contrast(sample, sample, "close2", "ordinary poll close")
        self.assertEqual((row["delta_age"], row["wins"], row["fails"]), (-1., 1, 0))


if __name__ == "__main__":
    unittest.main()
