import unittest
import governor_arrivals as logs
import governor_lanes as lanes


class Timing(unittest.TestCase):
    def test_remove_change_in_vsync_queue(self):
        # Client submits 8 ms later. Its predicted presentation is 10 ms later.
        previous = (20000., 10., 14., 5.)
        current = (20008., 10., 16., 6.)
        self.assertEqual(logs.difference(previous, current), 0.)
        self.assertEqual(logs.difference(previous, (20011., *current[1:])), 3.)
        self.assertIsNone(logs.difference(previous, (20011., 0., 16., 6.)))
        self.assertIsNone(logs.difference(previous, (20200., *current[1:])))

    def test_unanswered_opportunities_remain_in_denominator(self):
        a = lanes.pulse_stats([(3, 2, 15., 5), (1, 0, 9., 5)])
        self.assertEqual(a["before_poll_pct"], 20.)
        self.assertEqual(a["mean_signal_ms"], 6.)

    def test_only_host_can_miss_a_signal(self):
        r = dict(arm="reserve_remote", signals=3, timely=2, missed=4, signal_sum_ms=15.)
        self.assertEqual(lanes.signals(r), (3, 2, 15., 4))
        for k, v in (("missed", 2), ("timely", 4), ("signal_sum_ms", "nan"),
                     ("arm", "forecast_select"), ("arm", "reserve")):
            with self.subTest(k=k), self.assertRaises(ValueError):
                lanes.signals({**r, k:v})


if __name__ == "__main__":
    unittest.main()
