"""Small pure helpers shared by the harness analyses (stdlib only, nothing happens at import)."""
import math


def pct(v, p, empty=float("nan")):
    """Nearest-rank percentile, p in 0..1: the sorted value at index int(p * n), the last one at most; `empty` when there are no values.
    The harness has one other convention: harness/metrics.py `pct(v, q)` is numpy's interpolating percentile with q in 0..100."""
    v = sorted(v)
    return v[min(len(v) - 1, int(len(v) * p))] if v else empty


def qang(a, b):
    """Angle (deg) between two orientations (x y z w). The vector part of the relative rotation is exact near 0; 2*acos(|dot|) is not
    (a dot product of 7-digit quaternions cannot resolve less than ~0.03 deg: it made noise look like pose errors)."""
    x1, y1, z1, w1 = a
    x2, y2, z2, w2 = -b[0], -b[1], -b[2], b[3]
    vx = w1 * x2 + x1 * w2 + y1 * z2 - z1 * y2
    vy = w1 * y2 - x1 * z2 + y1 * w2 + z1 * x2
    vz = w1 * z2 + x1 * y2 - y1 * x2 + z1 * w2
    w = w1 * w2 - x1 * x2 - y1 * y2 - z1 * z2
    return math.degrees(2 * math.atan2(math.sqrt(vx * vx + vy * vy + vz * vz), abs(w)))
