"""Readers of a run's artifacts (reports, the decoded stream, stamps and colours in frames) and the oracles the checks compare them with (the layer
test's expectations, the QP map and the mask footprint as the engine builds them). Part of harness/lib.py."""
import hashlib, json, math, shutil, subprocess
from pathlib import Path
from lib_builder import (CACHE, FFMPEG_WIN, FFMPEG, FFPROBE, sh, b_get)


# ---------------------------------------------------------------------------------------------------------

def stream_file(d, base="client"):
    """The mock client's received stream: client.ivf for AV1 (2.0.3, IVF from the first key frame), else client.hevc (HEVC, Annex B; empty when
    nothing was received). ffmpeg reads either by its content."""
    ivf = Path(d) / f"{base}.ivf"
    return ivf if ivf.exists() and ivf.stat().st_size > 32 else Path(d) / f"{base}.hevc"

def jload(p):
    try:
        return json.load(open(p))
    except Exception:
        return None


def report_from_stdout(path):
    """Fallback: the last {"event":"report"} JSON line printed by alvr_host."""
    try:
        for line in reversed(open(path, errors="replace").read().splitlines()):
            if '"event":"report"' in line.replace(" ", ""):
                return json.loads(line)["data"]
    except Exception:
        pass
    return None


def ffprobe_props(path):
    p = sh([FFPROBE, "-v", "error", "-select_streams", "v:0", "-show_entries",
            "stream=codec_name,profile,pix_fmt,width,height,color_range,color_space,color_transfer", "-of", "json", str(path)])
    try:
        return json.loads(p.stdout)["streams"][0]
    except Exception:
        return None


def win(path):
    return sh(["wslpath", "-w", str(path)]).stdout.strip()


def framemd5(path, hw=True):
    """Per-frame md5 list via Windows ffmpeg with D3D11VA (AMD iGPU), falling back to native software ffmpeg."""
    attempts = [([FFMPEG_WIN, "-hwaccel", "d3d11va"], win(path), "d3d11va"), ([FFMPEG], str(path), "software")] if hw else [([FFMPEG], str(path), "software")]
    for pre, arg, mode in attempts:
        if shutil.which(pre[0]) is None:
            continue
        p = sh(pre + ["-hide_banner", "-v", "error", "-i", arg, "-f", "framemd5", "-"], timeout=1800)
        sums = [l.split(",")[-1].strip() for l in p.stdout.splitlines() if l and not l.startswith("#")]
        if sums and "Error" not in p.stderr and "error" not in p.stderr.lower():
            return sums, mode, ""
        if sums:
            return sums, mode, p.stderr[:300]
    return [], "none", "decode failed"


def source_md5(source_rel):
    CACHE.mkdir(parents=True, exist_ok=True)
    local = CACHE / Path(source_rel.replace("\\", "/")).name
    if not local.exists():
        b_get(source_rel.replace("\\", "/"), local)
    key = CACHE / (local.name + "." + hashlib.sha1(str(local.stat().st_size).encode()).hexdigest()[:8] + ".md5.json")
    if key.exists():
        return json.load(open(key))
    sums, mode, err = framemd5(local)
    json.dump({"sums": sums, "mode": mode}, open(key, "w"))
    return {"sums": sums, "mode": mode}


def read_counters(path, block=128):
    """Decode the stamped 16-bit frame counter (16 blocks of block x block in the top-left) and the gray of the patch
    right of it, from every frame. Returns (counters, patch_values, decoder)."""
    vf = (f"split=2[a][b];[a]crop={16*block}:{block}:0:0,scale=16:1:flags=area,format=gray[c];"
          f"[b]crop={block}:{block}:{16*block}:0,scale=1:1:flags=area,format=gray,scale=16:1:flags=neighbor[g];[c][g]hstack")
    # software decode on purpose: the D3D11VA p010 download returns wrong values after crop/scale on this driver
    for pre, arg, mode in [([FFMPEG], str(path), "software")]:
        p = subprocess.run(pre + ["-hide_banner", "-v", "error", "-i", arg, "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, timeout=1800)
        data = p.stdout
        if data and len(data) % 32 == 0:
            vals, patch = [], []
            for i in range(0, len(data), 32):
                vals.append(sum((1 << b) for b in range(16) if data[i + b] > 127))
                patch.append(data[i + 16])
            return vals, patch, mode
    return [], [], "none"


# ---- ALVR foveated encoding oracle (independent Python port of FFR.cpp CalculateFoveationVars + the compress shader) ----
def fov_vars(eye_w, eye_h, cfg):
    """Port of FFR.cpp CalculateFoveationVars, including its float32 variables and double intermediates (the rounding decides whether
    the optimized size lands on a multiple of 32 or one step above it)."""
    import math
    import numpy as np
    f = np.float32
    tw, th = f(eye_w), f(eye_h)
    cx, cy = f(cfg["foveation_center_size_x"]), f(cfg["foveation_center_size_y"])
    sx, sy = f(cfg["foveation_center_shift_x"]), f(cfg["foveation_center_shift_y"])
    rx, ry = f(cfg["foveation_edge_ratio_x"]), f(cfg["foveation_edge_ratio_y"])
    d = float
    ex, ey = f(tw - f(cx * tw)), f(th - f(cy * th))
    cxa = f(1.0 - math.ceil(d(ex) / (d(rx) * 2.0)) * (d(rx) * 2.0) / d(tw))
    cya = f(1.0 - math.ceil(d(ey) / (d(ry) * 2.0)) * (d(ry) * 2.0) / d(th))
    exa, eya = f(tw - f(cxa * tw)), f(th - f(cya * th))
    sxa = f(math.ceil(d(f(sx * exa)) / (d(rx) * 2.0)) * (d(rx) * 2.0) / d(exa))
    sya = f(math.ceil(d(f(sy * eya)) / (d(ry) * 2.0)) * (d(ry) * 2.0) / d(eya))
    fsx = f(d(cxa) + (1.0 - d(cxa)) / d(rx))
    fsy = f(d(cya) + (1.0 - d(cya)) / d(ry))
    ow, oh = f(fsx * tw), f(fsy * th)
    owa = math.ceil(d(f(ow / f(32.0)))) * 32
    oha = math.ceil(d(f(oh / f(32.0)))) * 32
    ratio = (float(f(ow / f(owa))), float(f(oh / f(oha))))
    return {"opt_w": owa, "opt_h": oha, "ratio": ratio, "center": (float(cxa), float(cya)), "shift": (float(sxa), float(sya)),
            "edge": (float(rx), float(ry))}


def _fov_f(e, cs, sh, er):
    """The compress shader's output->source mapping for one axis (eye uv in, source uv out)."""
    c0 = (1.0 - cs) / 2.0
    c1 = (er - 1.0) * c0 * (sh + 1.0) / er
    c2 = (er - 1.0) * cs + 1.0
    lo = c0 * (sh + 1.0) / c2
    hi = c0 * (sh - 1.0) / c2 + 1.0
    center = e * c2 / er + c1
    d2, d3 = e * c2, (e - 1.0) * c2 + 1.0
    if e < lo:
        g1 = e / lo
        return g1 * center + (1.0 - g1) * d2
    if e > hi:
        g2 = (1.0 - e) / (1.0 - hi)
        return g2 * center + (1.0 - g2) * d3
    return center


def fov_forward(src, axis, v):
    """Source position (0..1 of the eye) -> position (0..1 of the optimized eye area) by inverting the monotone mapping."""
    cs, sh, er, ratio = v["center"][axis], v["shift"][axis], v["edge"][axis], v["ratio"][axis]
    lo, hi = 0.0, 1.0 / ratio
    for _ in range(60):
        mid = (lo + hi) / 2
        if _fov_f(mid, cs, sh, er) < src:
            lo = mid
        else:
            hi = mid
    return (lo + hi) / 2 * ratio


def stamp_points(cfg, block, foveated):
    """Where the left eye's stamp (16 counter blocks + gray patch, 64px blocks at the eye's top-left) sits in the decoded frame."""
    ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
    srcs = [(block * i + block // 2, block // 2) for i in range(16)] + [(16 * block + block // 2, block // 2)]
    if not foveated:
        return [(x, y) for x, y in srcs]
    v = fov_vars(ew, eh, cfg)
    return [(int(fov_forward(x / ew, 0, v) * v["opt_w"]), int(fov_forward(y / eh, 1, v) * v["opt_h"])) for x, y in srcs]


def read_stamps_at(path, pts):
    """Per frame, thresholds a 2x2 average at each point: returns (counters, gray_patch_values). Software decode."""
    n = len(pts)
    chains = ";".join(f"[a{i}]crop=2:2:{max(x - 1, 0)}:{max(y - 1, 0)},scale=1:1:flags=area,format=gray[b{i}]" for i, (x, y) in enumerate(pts))
    vf = f"split={n}" + "".join(f"[a{i}]" for i in range(n)) + ";" + chains + ";" + "".join(f"[b{i}]" for i in range(n)) + f"hstack=inputs={n}"
    p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(path), "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "gray", "-"], capture_output=True, timeout=1800)
    d = p.stdout
    vals, patch = [], []
    if d and len(d) % n == 0:
        for i in range(0, len(d), n):
            vals.append(sum((1 << b) for b in range(16) if d[i + b] > 127))
            patch.append(d[i + 16])
    return vals, patch


# ---- composition-layer oracle: independent pinhole projection of where each layer's test points must appear ----------------
PHASE_FRAMES = 90
CUBE_FACE = {"+X": (255, 0, 0), "-X": (0, 255, 0), "+Y": (0, 0, 255), "-Y": (255, 255, 0), "+Z": (255, 0, 255), "-Z": (0, 255, 255)}
QUAD_COLORS = {"TL": (255, 0, 0), "TR": (0, 255, 0), "BL": (0, 0, 255), "BR": (255, 255, 255)}


def layer_expectations(eye_w, eye_h, tan_l, tan_r, tan_u, tan_d, cube=False):
    """[(phase, name, (x, y) in the decoded frame, expectation)], expectation = ('rgb', (r, g, b), tol) | ('dark',) | ('notred',)."""
    import math

    def px(X, Y, Z, eye=0):
        nx = (X / -Z) / (tan_r if X >= 0 else tan_l)
        ny = (Y / -Z) / (tan_u if Y >= 0 else tan_d)
        return int((nx * 0.5 + 0.5) * eye_w) + eye * eye_w, int((0.5 - ny * 0.5) * eye_h)

    def ndc_px(nx, ny, eye=0):
        return int((nx * 0.5 + 0.5) * eye_w) + eye * eye_w, int((0.5 - ny * 0.5) * eye_h)

    out = []
    quads = {"TL": (-1, 1), "TR": (1, 1), "BL": (-1, -1), "BR": (1, -1)}
    for q, (sx, sy) in quads.items():                     # P0: head-locked quad 1x1 at z=-2
        out.append((0, f"headlocked_quad_{q}", px(0.25 * sx, 0.25 * sy, -2.0), ("rgb", QUAD_COLORS[q], 45)))
    out.append((0, "headlocked_quad_outside", px(0.75, 0.0, -2.0), ("dark",)))
    a = math.radians(25.0)                                # P1: world-locked quad, centered (0.3, 0, -2) relative to the head, yawed 25 deg
    lx = (math.cos(a), 0.0, -math.sin(a))
    for q, (sx, sy) in quads.items():
        X = 0.3 + 0.25 * sx * lx[0]
        Z = -2.0 + 0.25 * sx * lx[2]
        out.append((1, f"worldlocked_quad_{q}", px(X, 0.25 * sy, Z), ("rgb", QUAD_COLORS[q], 45)))
    R, A, asp = 2.5, 1.2, 2.0                             # P2: cylinder centered on the head, radius 2.5, 1.2 rad, aspect 2 -> 1.5 m tall
    h = R * A / asp
    for q, (sx, sy) in quads.items():
        th = sx * A / 4
        out.append((2, f"cylinder_{q}", px(R * math.sin(th), sy * h / 4, -R * math.cos(th)), ("rgb", QUAD_COLORS[q], 45)))
    out.append((2, "cylinder_outside_top", px(0.0, h / 2 + 0.35, -R), ("dark",)))
    if cube:                                              # P3 (cube mode): faces seen in the middle and at the four edges
        out.append((3, "cube_forward_-Z", ndc_px(0.0, 0.0), ("rgb", CUBE_FACE["-Z"], 45)))         # P3: cube
        out.append((3, "cube_up_+Y", ndc_px(0.0, 0.9), ("rgb", CUBE_FACE["+Y"], 45)))
        out.append((3, "cube_down_-Y", ndc_px(0.0, -0.9), ("rgb", CUBE_FACE["-Y"], 45)))
        out.append((3, "cube_left_+X_(OVR_left_handed)", ndc_px(-0.9, 0.0), ("rgb", CUBE_FACE["+X"], 45)))
        out.append((3, "cube_right_-X_(OVR_left_handed)", ndc_px(0.9, 0.0), ("rgb", CUBE_FACE["-X"], 45)))
    else:                                                 # P3 (default): submission order
        out.append((3, "order_later_quad_on_top_center", px(0.0, 0.0, -2.0), ("rgb", (0, 255, 0), 45)))
        out.append((3, "order_earlier_quad_visible_outside", px(0.4, 0.4, -2.0), ("rgb", (255, 0, 0), 45)))
    out.append((4, "left_eye_only_quad_left", px(-0.25, 0.25, -2.0, 0), ("rgb", QUAD_COLORS["TL"], 45)))   # P4: eye visibility
    out.append((4, "left_eye_only_quad_right_eye_absent", px(-0.25, 0.25, -2.0, 1), ("notred",)))
    out.append((5, "alpha_blend_center", px(0.0, 0.0, -2.0), ("rgb", (255, 188, 188), 40)))           # P5: white 50% over red, blended in linear light
    out.append((5, "alpha_opaque_below", px(0.4, 0.4, -2.0), ("rgb", (255, 0, 0), 45)))
    return out


def idle_rgb(sc):
    """The colour of the streamer's waiting picture, sent until the app's first frame (the lab starts the host with --idle-rgb: 00ff00 unless the
    scenario's host sets idle_rgb)."""
    v = str((sc.get("host") or {}).get("idle_rgb", "00ff00")).lstrip("#")
    return tuple(int(v[i:i + 2], 16) for i in (0, 2, 4))


def is_idle_px(px, rgb, tol=60):
    return all(abs(int(a) - b) <= tol for a, b in zip(px, rgb))


def lead_idle_frames(frames, rgb):
    """How many decoded frames at the start of the stream are the waiting picture (every sampled point at its colour). Their number follows the
    app's start-up (7 to 55 in the same scenario on the same laptop), so a fixed skip at the start does not cover them."""
    n = 0
    for fr in frames:
        if not all(is_idle_px(p, rgb) for p in fr):
            break
        n += 1
    return n


def read_rgb_at(path, pts, win=4):
    """Per decoded frame, the mean RGB of a win x win window at each point. Software decode (the D3D11VA download is unreliable here)."""
    n = len(pts)
    chains = ";".join(f"[a{i}]crop={win}:{win}:{max(x - win // 2, 0)}:{max(y - win // 2, 0)},scale=1:1:flags=area[b{i}]" for i, (x, y) in enumerate(pts))
    # a 1 x 1 window cannot be cropped from 4:2:0 (newer ffmpeg: the chroma plane would be 0 wide, "Invalid too big or non positive size"): convert to a full-resolution RGB format first
    vf = ("format=gbrp," if win < 2 else "") + f"split={n}" + "".join(f"[a{i}]" for i in range(n)) + ";" + chains + ";" + "".join(f"[b{i}]" for i in range(n)) + f"hstack=inputs={n},format=rgb24"
    p = subprocess.run([FFMPEG, "-hide_banner", "-v", "error", "-i", str(path), "-filter_complex", vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, timeout=3600)
    d = p.stdout
    stride = 3 * n
    return [[tuple(d[o + 3 * i: o + 3 * i + 3]) for i in range(n)] for o in range(0, len(d) - stride + 1, stride)]


def mask_footprint_hidden(poly, u0, u1, v0, v1):
    """Port of nvh.cpp footprintHidden: the block's footprint [u0, u1] x [v0, v1] lies wholly outside the convex polygon (separating axes)."""
    n = len(poly)
    if n < 3:
        return False
    xs, ys = [p[0] for p in poly], [p[1] for p in poly]
    if u1 < min(xs) or u0 > max(xs) or v1 < min(ys) or v0 > max(ys):
        return True
    area = sum(poly[k][0] * poly[(k + 1) % n][1] - poly[(k + 1) % n][0] * poly[k][1] for k in range(n))
    if abs(area) < 1e-12:
        return False
    sgn = 1.0 if area > 0 else -1.0
    for k in range(n):
        ax, ay = poly[k]
        ex, ey = poly[(k + 1) % n][0] - ax, poly[(k + 1) % n][1] - ay
        if ex * ex + ey * ey < 1e-12:
            continue
        nx, ny = sgn * ey, -sgn * ex
        if min(nx * (qx - ax) + ny * (qy - ay) for qx, qy in ((u0, v0), (u1, v0), (u1, v1), (u0, v1))) > 1e-6:
            return True
    return False


def mask_footprint_separation(poly, u0, u1, v0, v1, sx, sy):
    """Port of nvh.cpp footprintSeparation: how far (source px, the eye is sx x sy) a hidden footprint lies outside the convex polygon, the largest gap
    along the box's axes and the polygon's edge normals."""
    import math
    n = len(poly)
    if n < 3:
        return 0.0
    xs, ys = [p[0] for p in poly], [p[1] for p in poly]
    best = max((min(xs) - u1) * sx, (u0 - max(xs)) * sx, (min(ys) - v1) * sy, (v0 - max(ys)) * sy, 0.0)
    area = sum(poly[k][0] * poly[(k + 1) % n][1] - poly[(k + 1) % n][0] * poly[k][1] for k in range(n))
    if abs(area) < 1e-12:
        return best
    sgn = 1.0 if area > 0 else -1.0
    q = ((u0 * sx, v0 * sy), (u1 * sx, v0 * sy), (u1 * sx, v1 * sy), (u0 * sx, v1 * sy))
    for k in range(n):
        ax, ay = poly[k][0] * sx, poly[k][1] * sy
        ex, ey = poly[(k + 1) % n][0] * sx - ax, poly[(k + 1) % n][1] * sy - ay
        ln = math.hypot(ex, ey)
        if ln < 1e-6:
            continue
        nx, ny = sgn * ey / ln, -sgn * ex / ln
        best = max(best, min(nx * (x - ax) + ny * (y - ay) for x, y in q))
    return best


def qp_map_expected(cfg, w, h, foveated, c, e, t, mask=None, ramp=True, band=0.0, hidden_out=None, block=32, qmax=51):
    """Independent Python port of nvh.cpp build_qp_map (QP deltas per block: `block` and the top value `qmax` are the codec's, CodecTraits.h,
    as the encoder's description reports them: HEVC 32 px / 51, AV1 64 px / 127). cfg = the stream (lib_analyse.negotiated_cfg: the host's stream_built under openvr_config's key names). mask = {"left": [[u, v], ...],
    "right": [...]} (docs/PLAN_1_4_FOUNDATION.md F1): a block whose whole footprint lies outside its eye's polygon is hidden; its QP climbs from its
    own ramp value to +qmax across `band` (a fraction of the eye's source width, the host's nvidia_profile::MASK_QP_BAND as nvenc_config reports it;
    0 = +qmax at once) and is +qmax beyond. ramp False = the foveal ramp at 0. hidden_out (a list): filled with each block's hidden flag."""
    import math
    cx, cy = cfg["foveation_center_size_x"], cfg["foveation_center_size_y"]
    sx, sy = cfg["foveation_center_shift_x"], cfg["foveation_center_shift_y"]
    rx = ry = 1.0
    ratio = (1.0, 1.0)
    if foveated:
        ew, eh = cfg["eye_resolution_width"], cfg["eye_resolution_height"]
        v = fov_vars(ew, eh, cfg)
        cx, cy = v["center"]
        sx, sy = v["shift"]
        rx, ry = cfg["foveation_edge_ratio_x"], cfg["foveation_edge_ratio_y"]
        ratio = v["ratio"]

    def axis(cs, sh, er):
        c0, c2 = (1 - cs) / 2, (er - 1) * cs + 1
        lo, hi = c0 * (sh + 1) / c2, c0 * (sh - 1) / c2 + 1
        s0, s1 = _fov_f(lo, cs, sh, er), _fov_f(hi, cs, sh, er)
        return (cs, sh, er), (s0 + s1) / 2, max(1e-4, (s1 - s0) / 2)
    ax, ay = axis(cx, sx, rx), axis(cy, sy, ry)
    cols, rows = (w + block - 1) // block, (h + block - 1) // block
    eye_w = w / 2
    src_w, src_h = cfg["eye_resolution_width"], cfg["eye_resolution_height"]   # the eye before the foveation (nvh.cpp m_renderWidth / 2, m_renderHeight)
    band_px = band * src_w
    out = []

    def lround(x):   # C lroundf: half away from zero
        return int(math.floor(x + 0.5)) if x >= 0 else -int(math.floor(-x + 0.5))

    def src(v, a, r):
        try:
            s_ = _fov_f(v / r, *a[0])
        except ZeroDivisionError:
            return 0.5
        return s_ if math.isfinite(s_) else 0.5
    for j in range(rows):
        for i in range(cols):
            px, py = min((i + .5) * block, w - .5), min((j + .5) * block, h - .5)
            left = px < eye_w
            pe = px / eye_w if left else (w - px) / eye_w
            exx, eyy = pe / ratio[0], (py / h) / ratio[1]
            sxs, sys_ = _fov_f(exx, *ax[0]), _fov_f(eyy, *ay[0])
            d = math.hypot((sxs - ax[1]) / ax[2], (sys_ - ay[1]) / ay[2])
            tt = min(1.0, max(0.0, (d - 1) / max(1e-3, t)))
            tt = tt * tt * (3 - 2 * tt)
            val = int(math.floor(c + (e - c) * tt + 0.5)) if ramp else 0
            poly = (mask or {}).get("left" if left else "right")
            hidden = False
            if poly and len(poly) >= 3:
                x0, x1, y0, y1 = i * block, min((i + 1) * block, w), j * block, min((j + 1) * block, h)
                pa, pb = (x0 / eye_w, x1 / eye_w) if left else ((w - x1) / eye_w, (w - x0) / eye_w)
                u0, u1 = sorted((src(pa, ax, ratio[0]), src(pb, ax, ratio[0])))
                v0, v1 = sorted((src(y0 / h, ay, ratio[1]), src(y1 / h, ay, ratio[1])))
                if mask_footprint_hidden(poly, u0, u1, v0, v1):
                    hidden = True
                    sep = mask_footprint_separation(poly, u0, u1, v0, v1, src_w, src_h) if band_px > 0 else 0.0
                    val = lround(val + (qmax - val) * sep / band_px) if band_px > 0 and sep < band_px else qmax
            if hidden_out is not None:
                hidden_out.append(hidden)
            out.append(max(-qmax, min(qmax, val)))
    return cols, rows, out


def region_detail(frame_gray, w, h, cols, rows, data, lo_val, hi_val):
    """Mean horizontal |difference| (retained detail) over CTBs whose delta equals lo_val (center) vs hi_val (edge)."""
    import numpy as np
    img = frame_gray.astype(np.int16).reshape(h, w)
    dx = np.abs(np.diff(img, axis=1))
    res = {}
    for name, val in (("center", lo_val), ("edge", hi_val)):
        acc, n = 0.0, 0
        for j in range(rows):
            for i in range(cols):
                if data[j * cols + i] == val:
                    blk = dx[j * 32:(j + 1) * 32, i * 32:min((i + 1) * 32, w - 1)]
                    if blk.size:
                        acc += blk.mean()
                        n += 1
        res[name] = (acc / n) if n else None
        res[name + "_ctbs"] = n
    return res
