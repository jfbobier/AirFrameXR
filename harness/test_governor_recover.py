import unittest

import governor_recover as lab


class RecoveryTests(unittest.TestCase):
    def row(self):
        row = dict.fromkeys(lab.EXTRA, "0")
        row.update(windows="12", burst_windows="3", fresh8="8", real8="4", age8="61",
                   age32="58", recovery_tick="3", m="2", ticks="3000", missed="16",
                   local_picks="8", local_acks="5", displaced="3", dropped_synth="7")
        for i in range(1, 9):
            row.update({f"f{i}": "1", f"r{i}": "0.5", f"a{i}": "61"})
        return row

    def test_tick_and_total_agree(self):
        row = self.row()
        self.assertEqual(lab.audit(row)["age8"], 61)
        for k, v in (("f1", "0"), ("r2", "1.1"), ("a8", "60"), ("real8", "5"),
                     ("age32", "nan"), ("tail8", "1"), ("windows", "0"),
                     ("local_acks", "9"), ("chosen_lost", "17"), ("displaced", "8")):
            with self.subTest(k=k), self.assertRaises(ValueError):
                lab.audit({**row, k: v})

    def test_placebo_identity_and_exposure(self):
        row = self.row()
        parent = dict(row, arm="forecast")
        arm = dict(row, arm="forecast_swap", age8="60")
        lab.check_pair(arm, parent)
        for k in ("ticks", "missed", "windows", "burst_windows"):
            with self.subTest(k=k), self.assertRaises(ValueError):
                lab.check_pair({**arm, k: "1"}, parent)
        with self.assertRaises(ValueError):
            lab.check_pair(dict(arm, missed="0"), dict(parent, missed="0"))
        lab.check_pair(dict(arm, missed="0", age8="61"), dict(parent, missed="0"))

    def test_mode_and_recovery_time(self):
        for k, v in (("m", "1"), ("m", "3"), ("recovery_tick", "10"), ("unsettled", "1.1")):
            with self.subTest(k=k), self.assertRaises(ValueError):
                lab.audit({**self.row(), k: v})


if __name__ == "__main__":
    unittest.main()
