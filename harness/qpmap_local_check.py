#!/usr/bin/env python3
"""The encoder's QP map against the harness's Python port, on this PC, without a GPU and without the builder.

tools/wsl/check_msvc.sh builds nvenc/qpmap_test.exe (the host's C++ library with the real MSVC compiler) and calls this script twice:
  qpmap_local_check.py cases <cases.txt>      writes the cases the program reads
  qpmap_local_check.py compare <dump dir>     compares each dumped map with lib.qp_map_expected (the port the lab scenarios use)

The cases (HEVC and, since 2.0.3, AV1) are what the encode profiles produce (tools/host/src/nvidia_profile.rs): `qp-map` (the whole frame, no warp, the QP ramp around
the sharp region and the mask's band to the codec's top: HEVC +51, AV1 +127) at the lab's and the Vision Pro's eye sizes, with and without a mask; and, as controls, the
`foveated` profile's map through the warp with the same mask and a plain ramp. A map passes like in the lab (lib_evaluate qpmap_matches_oracle):
at most 0.5 % of the blocks differ, and the hidden-block counts agree. Exit 0 = every case passes."""
import json, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).parent))
import lib

OCTAGON = {"left": [[0, 0], [0.6, 0], [1, 0.4], [1, 0.6], [0.6, 1], [0.4, 1], [0, 0.6]],
           "right": [[0.4, 0], [0.6, 0], [1, 0.4], [1, 0.6], [0.6, 1], [0.4, 1], [0, 0.6], [0, 0.4]]}   # the lab's mask (e2e_qpmap_mask_fill)
T_WARP, T_FULL, BAND = 1.0, 0.25, 0.10   # nvidia_profile.rs QP_MAP_TRANSITION (warped), QP_MAP_TRANSITION_FULL_FRAME, MASK_QP_BAND
# per codec (CodecTraits.h, nvidia_profile.rs qp_map_center_delta / qp_map_edge_delta): ALVR value, the map's centre and edge constants, its block and top value
CODEC = {"hevc": (1, -3, 6, 32, 51), "av1": (2, -12, 24, 64, 127)}
FIX = dict(cs=(0.45, 0.4), sh=(0.4, 0.1), er=(4.0, 5.0))   # harness/fixtures/session.user.json's foveation numbers
ALIGNED = {
    (1920, 2368): dict(cs=(.599, .547), sh=(.532, -.129), er=(1.600, 2.048)),
    (3424, 3200): dict(cs=(.603, .523), sh=(.529, -.124), er=(1.604, 2.015)),
}
CASES = [
    ("aligned_balanced", (1920, 2368), True, OCTAGON, "hevc"),
    ("aligned_sharp", (3424, 3200), True, OCTAGON, "hevc"),
    ("aligned_sharp_av1", (3424, 3200), True, OCTAGON, "av1"),
    # name, eye, foveated, mask, codec
    ("qp_map_profile_lab_mask", (1760, 1600), False, OCTAGON, "hevc"),
    ("qp_map_profile_lab_nomask", (1760, 1600), False, None, "hevc"),
    ("qp_map_profile_avp_mask", (3648, 3200), False, OCTAGON, "hevc"),
    ("qp_map_profile_small_mask", (1248, 1120), False, OCTAGON, "hevc"),
    ("foveated_profile_mask", (3552, 3200), True, OCTAGON, "hevc"),
    ("foveated_profile_nomask", (3552, 3200), True, None, "hevc"),
    # AV1 (2.0.3): the map on 64 px superblocks, four times HEVC's constants, the mask's hidden blocks at +127
    ("av1_qp_map_profile_lab_mask", (1760, 1600), False, OCTAGON, "av1"),
    ("av1_qp_map_profile_quest_nomask", (2048, 2208), False, None, "av1"),
    ("av1_foveated_profile_mask", (3552, 3200), True, OCTAGON, "av1"),
]


def cfg_of(eye):
    geom = ALIGNED.get(eye, FIX)
    return {"eye_resolution_width": eye[0], "eye_resolution_height": eye[1],
            "foveation_center_size_x": geom["cs"][0], "foveation_center_size_y": geom["cs"][1],
            "foveation_center_shift_x": geom["sh"][0], "foveation_center_shift_y": geom["sh"][1],
            "foveation_edge_ratio_x": geom["er"][0], "foveation_edge_ratio_y": geom["er"][1]}


def main(argv):
    if len(argv) == 3 and argv[1] == "cases":
        lines = []
        for name, eye, fov, mask, codec in CASES:
            cv, C, E, _, _ = CODEC[codec]
            geom = ALIGNED.get(eye, FIX)
            pts = lambda p: f"{len(p)} " + " ".join(f"{v}" for q in p for v in q) if p else "0"
            lines.append(f"{name} {eye[0]} {eye[1]} {int(fov)} {geom['cs'][0]} {geom['cs'][1]} {geom['sh'][0]} {geom['sh'][1]} {geom['er'][0]} {geom['er'][1]} "
                         f"{C} {E} {T_WARP if fov else T_FULL} {BAND} {cv} {pts(mask and mask['left'])} {pts(mask and mask['right'])}")
        Path(argv[2]).write_text("\n".join(lines) + "\n")
        return 0
    if len(argv) == 3 and argv[1] == "compare":
        bad = 0
        for name, eye, fov, mask, codec in CASES:
            _, C, E, block, qmax = CODEC[codec]
            p = Path(argv[2]) / f"{name}.json"
            if not p.exists():
                print(f"CHECK FAIL {name}: no dump"); bad += 1; continue
            d = json.loads(p.read_text())
            hid = []
            cols, rows, exp = lib.qp_map_expected(cfg_of(eye), d["w"], d["h"], fov, C, E, T_WARP if fov else T_FULL, mask=mask, ramp=True, band=BAND if mask else 0.0, hidden_out=hid,
                                              block=block, qmax=qmax)
            got = d["data"]
            dims = (cols, rows) == (d["cols"], d["rows"]) and len(got) == len(exp)
            mism = sum(1 for x, y in zip(exp, got) if x != y) if dims else len(exp)
            eh = sum(hid) if mask else 0
            et = sum(1 for f, v in zip(hid, exp) if f and v >= qmax) if mask else 0
            ok = (dims and mism <= max(1, int(0.005 * len(got))) and bool(d["foveated"]) == fov
                  and abs(d["mask_hidden"] - eh) <= max(1, int(0.005 * len(got))) and abs(d["mask_top"] - et) <= max(1, int(0.005 * len(got))))
            hist = {v: got.count(v) for v in sorted(set(got))}
            print(f"CHECK {'PASS' if ok else 'FAIL'} {name}: frame {d['w']}x{d['h']} ({'warp' if d['foveated'] else 'no warp'}), {len(got)} blocks, {mism} differ from the port; "
                  f"hidden {d['mask_hidden']} (port {eh}), at +{qmax} {d['mask_top']} (port {et}); QP values {min(got)}..{max(got)}, "
                  f"{hist.get(C, 0)} blocks at {C}, {sum(n for v, n in hist.items() if v >= E and v < qmax)} at +{E}..+{qmax - 1} ({codec}, {block} px)")
            bad += 0 if ok else 1
        print(f"qpmap_local_check: {'PASS' if not bad else 'FAIL'} ({len(CASES) - bad}/{len(CASES)})")
        return 1 if bad else 0
    print(__doc__)
    return 3


if __name__ == "__main__":
    sys.exit(main(sys.argv))
