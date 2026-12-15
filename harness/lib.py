"""Harness library: builder access, process orchestration, analysis, checks. Stdlib only.

The name every harness script imports (`import lib; lib.X`). The code is in five parts, in dependency order: lib_builder (the builder and the constants),
lib_artifacts (artifact readers and oracles), lib_run (one scenario run), lib_analyse (analyse and the analyse_* functions), lib_evaluate (evaluate).
Every name of every part is re-exported here, so `lib.b_run`, `lib.run_scenario`, `lib.analyse`, `lib.evaluate`, ... are what they always were."""
import hashlib, json, math, os, re, shutil, subprocess, sys, threading, time   # not used here: the names `lib` always had (lib.subprocess, lib.json, ...)
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import mathutil

from lib_builder import (ROOT, BUILDER, _builder_root, ROOTNAME, RESULTS, CACHE, HOST_EXE, CLIENT_EXE, FFMPEG_WIN, FFMPEG, FFPROBE, CLIENT_FLAGS,
    Blocked, sh, _VS, vs_install, b_run, b_popen, b_put, b_get, b_size, version, preflight, foreign_host, kill_stale, derive_session, argline,
    _builder_ip, BUILDER_IP, LOCAL_BIN, builder_client_hostname, win_scratch, TaskProc, start_limited)
from lib_artifacts import (jload, report_from_stdout, ffprobe_props, win, framemd5, source_md5, read_counters, fov_vars, _fov_f, fov_forward,
    stamp_points, read_stamps_at, PHASE_FRAMES, CUBE_FACE, QUAD_COLORS, layer_expectations, idle_rgb, is_idle_px, lead_idle_frames, read_rgb_at,
    mask_footprint_hidden, mask_footprint_separation, qp_map_expected, region_detail, stream_file)
from lib_run import (_audio_ps, _audio_parse, _audio_start, _audio_restore, launch_app, kill_local_stale, topology, gpu_idle_gate, fetch_run,
    run_scenario)
from lib_analyse import (negotiated_cfg, analyse_mirror, analyse_fov_restrict, analyse_handover, analyse_handover_chain, analyse_eye_colors,
    analyse_vdxr_trace, analyse_mirror_clicks, host_views_fov, analyse_fg, analyse_layers, read_frame_classes, rle, read_csv, pct, analyse_pacing,
    analyse_display, analyse_pipeline, analyse_ts, analyse_app_timing, analyse_qpmap, analyse_tool, analyse, analyse_modsim, analyse_identity,
    analyse_stamp_truth)
from lib_evaluate import (evaluate)
