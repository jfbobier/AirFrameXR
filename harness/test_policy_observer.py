import tempfile
import unittest
from pathlib import Path

from policy_observer import observe


class ObserverTest(unittest.TestCase):
    def test_only_unique_exact_outputs_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / "host_frames.csv").write_text(
                "ts_ns,t_send,output_ts_ns,picture_kind\n"
                "7,10,9007199254740993,Generated\n8,11,9007199254740992,Real\n"
                "1,12,3,Unknown\n1,13,3,Unknown\n1,14,5,Real\n2,15,9,Real\n0,16,0,Real\n7,17\n"
            )
            (path / "client_frames.csv").write_text(
                "ts_ns,t_recv,decode_ms\n9007199254740993,10.25,4\n9007199254740992,10.5,nan\n"
                "3,15,3\n5,17,2\n5,18,3\n7,20,4\nbad,21,5\n"
            )
            report, pairs = observe(path)
            c = report["coverage"]
            self.assertEqual(c["matched"], 2)
            self.assertEqual(c["ambiguous_stamps"], 2)
            self.assertEqual(report["stage_ms"]["decode_ms"]["n"], 1)
            self.assertEqual(pairs[0]["send_to_report_ms"], 250.)
            self.assertIsNone(pairs[1]["send_to_report_ms"])
            for side in ("client", "host"):
                self.assertEqual(c[side + "_rows"], c["matched"] + sum(
                    c[f"{key}_{side}_rows"] for key in ("ambiguous", "unmatched", "invalid")
                ))

    def test_legacy_does_not_guess_picture_kind(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)
            (path / "host_frames.csv").write_text("ts_ns,t_send\n1,10\n")
            (path / "client_frames.csv").write_text("ts_ns,t_recv\n1,11\n")
            self.assertEqual(observe(path)[0]["matched_host_kinds"], {"Unrecorded": 1})
