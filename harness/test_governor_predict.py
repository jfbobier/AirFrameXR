import csv
import tempfile
import unittest
from pathlib import Path

import governor_predict as gp
import governor_traces as traces


class PredictTests(unittest.TestCase):
    def test_shadow_counts(self):
        row = dict.fromkeys(gp.EXTRA, "0")
        row.update(arm="shadow", m="2", forecasts="5", g_shown="4", omits="3",
                   flag_sent="3", flag_shown="2", flag_adjacent="1")
        self.assertEqual(gp.audit(row)["flag_adjacent"], 1)
        for k, v in (("flag_adjacent", "3"), ("g_exact", "5"), ("r_shown", "6"),
                     ("flag_ontime", "3"), ("arm", "admit"), ("stamp_gap", "nan")):
            with self.subTest(k=k), self.assertRaises(ValueError):
                gp.audit({**row, k: v})

    def test_native_pose_cannot_be_restamped(self):
        row = dict.fromkeys(gp.EXTRA, "0")
        row.update(m="1", arm="center", stamp_gap="0.25")
        with self.assertRaises(ValueError):
            gp.audit(row)

    def test_nominal_display_grid_is_independent_of_median_sample_gap(self):
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp)
            out = src / "nominal"
            old = src / "median"
            out.mkdir()
            old.mkdir()
            (src / "shim_frames.csv").write_text("t_release,t_submit,t_publish\n1,1.1,1.2\n")
            (src / "host_pipeline.csv").write_text("t_send,slot,encode_ms\n1,0,3.1\n")
            (src / "client_graph.csv").write_text("t_recv,network_ms,decode_ms\n1,7,5\n")
            with (src / "head_samples.csv").open("w", newline="") as f:
                w = csv.writer(f)
                w.writerow(["t", "ts_ns"])
                # Two short gaps for each long one. The display still runs at 100 Hz.
                for k in range(301):
                    ns = 10_000_000 * k - 50_000 * (k % 3)
                    w.writerow([ns / 1e9, ns])
            traces.field(src, old)
            traces.field(src, out, nominal_grid=True)
            def last(path):
                return int(next(path.glob("*.samples")).read_text().splitlines()[-1].split()[1])
            self.assertEqual(last(out), 300)
            self.assertGreater(last(old), 300)


if __name__ == "__main__":
    unittest.main()
