//! HEVC Annex-B: the access-unit splitter for `--file` sources and the decoder-config split of every encoded packet (moved unchanged from
//! `annexb.rs`, 2.0.3: one module per codec behind `codec::Codec`).

use super::AccessUnit;

/// Position of the next Annex-B start code at or after `from` (a preceding zero byte counts as part of it: 4-byte code).
/// Skips 3 bytes whenever the third byte of the window rules out a start code there (packets are ~0.3-3 MB, scanned on the
/// encode thread before the frame goes to the network).
fn next_start(buf: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 3 <= buf.len() {
        let b2 = buf[i + 2];
        if b2 > 1 {
            i += 3;
        } else if b2 == 1 && buf[i] == 0 && buf[i + 1] == 0 {
            return Some(if i > 0 && buf[i - 1] == 0 { i - 1 } else { i });
        } else {
            i += 1;
        }
    }
    None
}

/// NAL unit type of the NAL whose start code begins at `s`.
fn nal_type(buf: &[u8], s: usize) -> Option<u8> {
    let sc = if buf[s..].starts_with(&[0, 0, 0]) { 4 } else { 3 };
    buf.get(s + sc).map(|h| (h >> 1) & 0x3f)
}

fn nal_ranges(buf: &[u8]) -> Vec<(usize, usize)> {
    // (start of start-code, end) for every NAL
    let mut starts = vec![];
    let mut i = 0;
    while let Some(s) = next_start(buf, i) {
        starts.push(s);
        i = s + 3;
    }
    (0..starts.len()).map(|k| (starts[k], *starts.get(k + 1).unwrap_or(&buf.len()))).collect()
}

/// VCL NAL units (slices) in an access unit.
pub(crate) fn count_vcl(buf: &[u8]) -> usize {
    let (mut n, mut i) = (0, 0);
    while let Some(s) = next_start(buf, i) {
        n += nal_type(buf, s).is_some_and(|t| t < 32) as usize;
        i = s + 3;
    }
    n
}

pub(crate) fn split_access_units(buf: &[u8]) -> Vec<AccessUnit> {
    let mut aus: Vec<AccessUnit> = vec![];
    let mut cur: Vec<u8> = vec![];
    let (mut cur_has_vcl, mut cur_idr) = (false, false);
    for (s, e) in nal_ranges(buf) {
        let sc = if buf[s] == 0 && buf[s + 1] == 0 && buf[s + 2] == 0 { 4 } else { 3 };
        let hdr = buf[s + sc];
        let nal_type = (hdr >> 1) & 0x3f;
        let is_vcl = nal_type < 32;
        let first_slice = is_vcl && buf.get(s + sc + 2).is_some_and(|b| b & 0x80 != 0);
        let starts_au = matches!(nal_type, 32..=35 | 39) || first_slice;
        if starts_au && cur_has_vcl {
            aus.push(AccessUnit { data: std::mem::take(&mut cur), is_idr: cur_idr });
            cur_has_vcl = false;
            cur_idr = false;
        }
        if is_vcl {
            cur_has_vcl = true;
            cur_idr |= matches!(nal_type, 19 | 20);
        }
        cur.extend_from_slice(&buf[s..e]);
    }
    if cur_has_vcl {
        aus.push(AccessUnit { data: cur, is_idr: cur_idr });
    }
    aus
}

/// Mirrors ALVR NalParsing.cpp: if the packet starts with VPS, the first 3 NALs (VPS, SPS, PPS) are the
/// decoder config and only the remainder is sent as the frame.
pub(crate) fn split_config(au: &[u8]) -> (Option<&[u8]>, &[u8]) {
    // only the first 4 NALs matter: no full scan of the frame
    let Some(mut s) = next_start(au, 0) else { return (None, au) };
    if nal_type(au, s) != Some(32) {
        return (None, au);
    }
    for _ in 0..3 {
        match next_start(au, s + 3) {
            Some(n) => s = n,
            None => return (None, au), // fewer than 4 NALs
        }
    }
    (Some(&au[..s]), &au[s..])
}
