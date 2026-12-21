"""Offline checks for the workload and display joins. Run with python3 harness/test_pacing_lab.py."""
import csv
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import fg_age
import pacing_load


def table(path, header, rows):
    with path.open("w", newline="") as file:
        w = csv.writer(file)
        w.writerow(header.split())
        w.writerows(rows)


class PacingLab(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.folder = Path(tmp.name)

    def test_faults(self):
        for case, special in (("cpu", (22000, 0, 0, 0, 0)), ("stall", (14000, 8, 0, 0, 0)),
                              ("gpu", (14000, 0, 13, 0, 0))):
            rows = pacing_load.make(case, 100, 14, 13 if case == "gpu" else 0, 40, 8, 208)
            self.assertEqual(rows[39], special)
            self.assertEqual(rows.count((14000, 0, 0, 0, 0)), 99)
        rows = pacing_load.make("gpu", 100, 14, 5, 40, 8, 208, unit="alu")
        self.assertEqual(rows[39], (14000, 0, 0, 5, 0))
        mixed = pacing_load.make("mixed", 300, 14, 3, 800, 8, 208, unit="alu")
        self.assertEqual({r[2] for r in mixed}, {0})
        self.assertEqual({r[3] for r in mixed}, {3, 6})

    def test_workload_validation(self):
        path = self.folder / "workload.csv"
        rows = pacing_load.make("mixed", 2000, 14, 3, 800, 8, 208)
        pacing_load.write(path, rows)
        self.assertEqual(pacing_load.read(path, 2000), rows)
        with self.assertRaises(ValueError):
            pacing_load.read(path, 1999)
        for bad in ("1,100,0,257,0,0", "1,100,0,0,1025,0", "2,100,0,0,0,0", "1,-20,0,0,0,0", "1,2,3,4,5,6,7", "1,2,3,4,5"):
            path.write_text(",".join(pacing_load.HEADER) + "\n" + bad + "\n")
            with self.assertRaises(ValueError):
                pacing_load.read(path)
        # a profile written before the compute unit reads with no compute work
        path.write_text(",".join(pacing_load.OLD_HEADER) + "\n1,5,0,3,7\n")
        self.assertEqual(pacing_load.read(path), [(5, 0, 3, 0, 7)])

    def test_per_gpu_calibration(self):
        costs = [(10, 0, 1500, 400), (12, 3, 0, 0)]
        table_a = {"2": {"median_ms": 1, "n": 20}, "4": {"median_ms": 2, "n": 20}}
        table_b = {"2": {"median_ms": .5, "n": 20}, "8": {"median_ms": 2, "n": 20}}
        self.assertEqual(pacing_load.convert(costs, {"copies": table_a}), [(10, 0, 3, 0, 400), (12, 3, 0, 0, 0)])
        self.assertEqual(pacing_load.convert(costs, {"copies": table_b})[0][2], 6)
        self.assertEqual(pacing_load.convert(costs, {"alu": table_a}, "alu"), [(10, 0, 0, 3, 400), (12, 3, 0, 0, 0)])
        with self.assertRaises(ValueError):
            pacing_load.convert([(10, 0, 2400, 0)], {"copies": table_a})
        with self.assertRaises(ValueError):   # a copy sweep cannot convert into compute dispatches
            pacing_load.convert(costs, {"copies": table_a, "alu": {}}, "alu")

    def test_async_samples_and_stale_probe(self):
        pacing_load.write(self.folder / "workload.csv", [(10, 0, i, 0, 0) for i in range(1, 11)])
        timing = self.folder / "app_timing.csv"
        # the probe before the compute unit wrote no gpu_alu column: rebuild it
        table(timing, "frame gpu_copies gpu_sample_frame gpu_copy_ms", [(i, i, 0, 0) for i in range(1, 11)])
        with self.assertRaises(ValueError):
            pacing_load.verify(self.folder)
        table(timing, "frame gpu_copies gpu_alu gpu_sample_frame gpu_load_ms",
              [(i, i, 0, i - 3 if i > 3 else 0, 1.5) for i in range(1, 11)])
        self.assertEqual(pacing_load.verify(self.folder)["copies"]["7"], {"n": 1, "median_ms": 1.5})
        table(timing, "frame gpu_copies gpu_alu gpu_sample_frame gpu_load_ms",
              [(i, i, 1, i - 3 if i > 3 else 0, 1.5) for i in range(1, 11)])
        with self.assertRaises(ValueError):   # compute dispatches the profile did not command
            pacing_load.verify(self.folder)

    def test_calibration_per_unit(self):
        # copies only, compute only, both, idle: each unit is calibrated from the frames where the other is idle
        pattern = [(10, 0, 2, 0, 0), (10, 0, 0, 3, 0), (10, 0, 2, 3, 0), (10, 0, 0, 0, 0)]
        work = pattern * 5
        pacing_load.write(self.folder / "workload.csv", work)
        cost = {0: 1.0, 1: 2.0, 2: 3.0, 3: .01}
        table(self.folder / "app_timing.csv", "frame gpu_copies gpu_alu gpu_sample_frame gpu_load_ms",
              [(i, w[2], w[3], i - 1 if i > 1 else 0, cost[(i - 2) % 4] if i > 1 else 0) for i, w in enumerate(work, 1)])
        result = pacing_load.verify(self.folder)
        self.assertEqual(result["copies"], {"0": {"n": 3, "median_ms": .01}, "2": {"n": 4, "median_ms": 1.0}})
        self.assertEqual(result["alu"], {"0": {"n": 3, "median_ms": .01}, "3": {"n": 4, "median_ms": 2.0}})

    def test_two_generated_positions_and_repeat(self):
        d = self.folder
        table(d / "shim_frames.csv", "counter client_ts t_release", [(1, 77, 100)])
        table(d / "host_pipeline_fates.csv", "counter kind t a b",
              [(1, "A", 100.009, 1, 77)] +
              [(1, kind, 100.010 + .01 * i, 1, 800 + i) for i, kind in enumerate("GGRQ")])
        table(d / "host_pipeline.csv", "frame ts_ns bidx t_boundary t_send kind t_pos",
              [(1, 800 + i, i, 100.010 + i * .01, 100.013 + i * .01, kind, pos)
               for i, (kind, pos) in enumerate(zip("GGRQ", (.3333, .6667, 1, 1)))])
        table(d / "frames.csv", "ts_ns arrival_ns queue_dropped",
              [(800 + i, 13000000 + i * 10000000, 0) for i in range(4)])
        table(d / "display.csv", "shown_ts_ns tick_ns repeat",
              [(800, 17000000, 0), (801, 27000000, 0), (802, 37000000, 0),
               (802, 47000000, 1), (803, 57000000, 0), (803, 67000000, 1)])
        report, out = fg_age.analyse(d, 10, 0)
        self.assertEqual(list(sorted(report["by_position"])), ["G0.3333", "G0.6667", "Q", "R"])
        self.assertAlmostEqual(out[0]["send_age_ms"], 13)
        self.assertAlmostEqual(out[1]["display_age_ms"], 27)
        self.assertEqual(report["host_resends"], 1)
        self.assertEqual(report["repeated_ticks"], 1)
        self.assertEqual(report["tick_age_ms"]["p99"], 57)
        self.assertIsNone(report["throttle"])

    def test_throttle(self):
        sh = dict(t_throttle_enter=1, t_queue_lock=1.001, t_throttle_exit=1.007,
                  t_release=1.0075, counter=1, gpu_pending=2, throttle_timeout=0,
                  gated=0, cap_limited=0, t_target=1.020, app_cost_s=.017)
        out = [dict(frame=1, kind="G0.5000", release=1.0075, boundary=1.030)]
        group = fg_age.throttle([sh], out, 10)["queued"]
        self.assertEqual(group["crossed_and_slipped"], 1)
        self.assertEqual(group["timeouts"], 0)
        self.assertEqual(group["wait_ms"]["p95"], 6)
        self.assertEqual(group["reacquire_ms"]["p95"], .5)

    def test_slip_from_target(self):
        # x2: frames 2-3 one period behind their targets, then back on target; a re-send is never a first output
        shim = [dict(counter=n, t_release=n * .02 - .018, t_target=n * .02) for n in range(1, 7)]
        out = []
        for n in range(1, 7):
            late = .01 if n in (2, 3) else 0
            out += [dict(frame=n, kind="G0.5000", release=1, boundary=n * .02 + late),
                    dict(frame=n, kind="R", release=1, boundary=n * .02 + .01 + late)]
        out.insert(2, dict(frame=1, kind="Q", release=1, boundary=.05))
        result = fg_age.slip(shim, out, 10)
        self.assertEqual(result["source"], "t_target")
        self.assertEqual(result["outputs_per_frame"], 2)
        self.assertEqual(result["periods"], {"0": 4, "1": 2})
        self.assertEqual(result["runs"], [[1, 1, 0], [2, 3, 1], [4, 6, 0]])
        self.assertEqual(result["off_grid"], 0)
        shim[4]["t_target"] -= .007   # frame 5 predicted 7 ms early: rounds to one period, flagged
        result = fg_age.slip(shim, out, 10)
        self.assertEqual((result["off_grid_frames"], result["periods"]["1"]), ([5], 3))

    def test_slip_from_2_0_7_display_time(self):
        # no t_target column: display_time = target + photons (one period) + one period at x2; frame 1 carries no release
        shim = [dict(counter=n, t_release=0 if n == 1 else n * .02 - .018, display_time=n * .02 + .02) for n in range(1, 5)]
        out = [dict(frame=n, kind=k, release=1, boundary=n * .02 + .01 + j * .01)
               for n in range(1, 5) for j, k in enumerate(("G0.5000", "R"))]
        result = fg_age.slip(shim, out, 10)
        self.assertTrue(result["source"].startswith("display_time"))
        self.assertEqual(result["frames"], 3)
        self.assertEqual(result["mean_periods"], 1)
        self.assertEqual(result["runs"], [[2, 4, 1]])

    def test_calibration_levels(self):
        rows = pacing_load.make("calibrate", 200, 14, 0, 800, 8, 208, levels=(0, 64, 128))
        self.assertEqual([rows[i][2] for i in (0, 39, 40, 80, 120)], [0, 0, 64, 128, 0])
        self.assertEqual(pacing_load.make("calibrate", 320, 14, 0, 800, 8, 208)[280][2], 48)
        rows = pacing_load.make("calibrate", 200, 14, 0, 800, 8, 208, levels=(0, 64, 128), unit="alu")
        self.assertEqual((rows[40][2], rows[40][3]), (0, 64))

    def test_detect_recovery(self):
        for resume in (40, 100):
            outputs = []
            for n in range(1, 71):
                delay = int(30 <= n < resume)
                for j, kind in enumerate(("G0.5000", "R")):
                    tick = 2 * n + j + delay
                    outputs.append(dict(frame=n, bidx=tick, boundary=tick / 100, kind=kind,
                                        display_age_ms=20 + 10 * (j + delay)))
            result = fg_age.recovery(outputs, 30, 10)
            self.assertEqual(result.get("first_frame"), 40 if resume == 40 else None)
            self.assertEqual(result["event_offset_ticks"], 1)

    def test_reject_bad_stamp(self):
        shim = [dict(counter=1, client_ts=10, t_release=1)]
        fates = [dict(counter=1, kind="A", b=10, t=1.01), dict(counter=1, kind="G", b=42)]
        sent = [dict(frame=1, ts_ns=43, kind="G", t_pos=.5, t_boundary=1.02, t_send=1.03, bidx=5)]
        self.assertIsNone(fg_age.join_sent(shim, fates, sent)[0]["release"])

    def test_probe_and_harness_agree_on_columns(self):
        root = Path(__file__).resolve().parents[1]
        header = (root / "tools/probe/trace_load.h").read_text(encoding="utf-8")
        self.assertIn('"' + ",".join(pacing_load.HEADER) + '"', header)
        self.assertIn("values[3] > 256 || values[4] > 1024", header)   # pacing_load.LIMITS for copies and compute
        self.assertEqual(pacing_load.LIMITS[2:4], (256, 1024))
        probe = (root / "tools/probe/xr_probe.cpp").read_text(encoding="utf-8")
        self.assertIn(",cpu_ms,block_ms,gpu_copies,gpu_alu,post_ms,gpu_sample_frame,gpu_load_ms", probe)

    def test_both_probe_builds_stage_header(self):
        root = Path(__file__).resolve().parents[1]
        targets = json.loads((root / "harness/build_manifest.json").read_text(encoding="utf-8"))["targets"]
        self.assertIn(["tools/probe/trace_load.h", "_tmp/trace_load.h"], targets["probe"])
        self.assertTrue((root / "tools/probe/trace_load.h").is_file())
        script = (root / "build.ps1").read_text(encoding="utf-8-sig")
        self.assertIn(r'Put "$repo\tools\probe\trace_load.h" "$repo\_tmp\trace_load.h"', script)


if __name__ == "__main__":
    unittest.main()
