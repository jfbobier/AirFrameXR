//! AV1 as NVENC hands it over and as ALVR's clients take it: low-overhead OBUs with the size field on every OBU, one temporal unit per packet, the
//! sequence header at the start of every key frame (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.4). The decoder config sent to the headset is empty (ALVR's
//! contract for AV1; Android documents AV1's csd-0 as optional), so nothing is split off a packet.
use super::AccessUnit;

/// OBU types (AV1 specification 6.2.2) this module looks at.
const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;
const OBU_FRAME_HEADER: u8 = 3;
const OBU_FRAME: u8 = 6;

/// leb128 (AV1 specification 4.10.5) at `buf[i..]`: (value, bytes read), None when cut short or longer than 8 bytes.
fn leb128(buf: &[u8], mut i: usize) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for k in 0..8 {
        let b = *buf.get(i)?;
        v |= ((b & 0x7f) as u64) << (7 * k);
        i += 1;
        if b & 0x80 == 0 {
            return Some((v, k + 1));
        }
    }
    None
}

/// The OBUs of a temporal unit: (type, start of the OBU, end). Stops at the first OBU without a size field (the low-overhead format requires it) or
/// one that runs past the buffer.
fn obus(buf: &[u8]) -> Vec<(u8, usize, usize)> {
    let mut out = vec![];
    let mut i = 0;
    while i < buf.len() {
        let h = buf[i];
        let (ty, ext, has_size) = ((h >> 3) & 0x0f, (h >> 2) & 1, (h >> 1) & 1);
        if h & 0x80 != 0 || has_size == 0 {
            break;
        }
        let hdr = 1 + ext as usize;
        let Some((size, n)) = leb128(buf, i + hdr) else { break };
        let end = i + hdr + n + size as usize;
        if end > buf.len() {
            break;
        }
        out.push((ty, i, end));
        i = end;
    }
    out
}

/// The OBU's payload: after its header (1 byte, 2 with the extension) and its size field. With the extension's temporal and spatial ids.
fn payload(buf: &[u8], start: usize, end: usize) -> Option<(&[u8], u32, u32)> {
    let h = buf[start];
    let ext = (h >> 2) & 1 == 1;
    let (tid, sid) = if ext { let e = *buf.get(start + 1)?; ((e >> 5) as u32, ((e >> 3) & 3) as u32) } else { (0, 0) };
    let (_, n) = leb128(buf, start + 1 + ext as usize)?;
    Some((&buf[start + 1 + ext as usize + n..end], tid, sid))
}

/// Reads AV1's bits most significant first (specification 4.10).
struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    /// f(n), n <= 32
    fn f(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.pos / 8)?;
            v = (v << 1) | ((byte >> (7 - self.pos % 8)) & 1) as u64;
            self.pos += 1;
        }
        Some(v as u32)
    }
    fn flag(&mut self) -> Option<bool> {
        Some(self.f(1)? == 1)
    }
    /// uvlc() (4.10.3)
    fn uvlc(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros >= 32 {
                return Some(u32::MAX);
            }
        }
        Some((self.f(zeros)? as u64 + (1u64 << zeros) - 1).min(u32::MAX as u64) as u32)
    }
    /// ns(n) (4.10.7)
    fn ns(&mut self, n: u32) -> Option<u32> {
        let w = 32 - n.leading_zeros();   // FloorLog2(n) + 1
        let m = (1u32 << w) - n;
        let v = self.f(w - 1)?;
        if v < m {
            return Some(v);
        }
        Some((v << 1) - m + self.f(1)?)
    }
}

/// What a frame header needs from the sequence header (specification 5.5): kept from the last key frame (NVENC sends it on key frames only).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct SequenceHeader {
    reduced_still_picture_header: bool,
    decoder_model_info_present: bool,
    equal_picture_interval: bool,
    buffer_removal_time_length: u32,
    frame_presentation_time_length: u32,
    operating_points: usize,
    operating_point_idc: [u32; 32],
    decoder_model_present_for_op: [bool; 32],
    frame_width_bits: u32,
    frame_height_bits: u32,
    max_frame_width: u32,
    max_frame_height: u32,
    frame_id_numbers_present: bool,
    delta_frame_id_length: u32,
    additional_frame_id_length: u32,
    use_128x128_superblock: bool,
    enable_order_hint: bool,
    enable_ref_frame_mvs: bool,
    seq_force_screen_content_tools: u32,
    seq_force_integer_mv: u32,
    order_hint_bits: u32,
    enable_superres: bool,
}

const SELECT: u32 = 2;   // SELECT_SCREEN_CONTENT_TOOLS, SELECT_INTEGER_MV
const KEY_FRAME: u32 = 0;
const INTRA_ONLY_FRAME: u32 = 2;
const SWITCH_FRAME: u32 = 3;

fn sequence_header(p: &[u8]) -> Option<SequenceHeader> {
    let mut r = Bits { b: p, pos: 0 };
    let mut s = SequenceHeader::default();
    r.f(3)?; // seq_profile
    r.f(1)?; // still_picture
    s.reduced_still_picture_header = r.flag()?;
    if s.reduced_still_picture_header {
        r.f(5)?; // seq_level_idx[0]
        s.operating_points = 1;
    } else {
        let mut buffer_delay_length = 0;
        if r.flag()? {
            // timing_info
            r.f(32)?;
            r.f(32)?;
            s.equal_picture_interval = r.flag()?;
            if s.equal_picture_interval {
                r.uvlc()?;
            }
            s.decoder_model_info_present = r.flag()?;
            if s.decoder_model_info_present {
                buffer_delay_length = r.f(5)? + 1;
                r.f(32)?;
                s.buffer_removal_time_length = r.f(5)? + 1;
                s.frame_presentation_time_length = r.f(5)? + 1;
            }
        }
        let initial_display_delay_present = r.flag()?;
        s.operating_points = r.f(5)? as usize + 1;
        for i in 0..s.operating_points {
            s.operating_point_idc[i] = r.f(12)?;
            if r.f(5)? > 7 {
                r.f(1)?; // seq_tier
            }
            if s.decoder_model_info_present {
                s.decoder_model_present_for_op[i] = r.flag()?;
                if s.decoder_model_present_for_op[i] {
                    r.f(buffer_delay_length)?;
                    r.f(buffer_delay_length)?;
                    r.f(1)?;
                }
            }
            if initial_display_delay_present && r.flag()? {
                r.f(4)?;
            }
        }
    }
    s.frame_width_bits = r.f(4)? + 1;
    s.frame_height_bits = r.f(4)? + 1;
    s.max_frame_width = r.f(s.frame_width_bits)? + 1;
    s.max_frame_height = r.f(s.frame_height_bits)? + 1;
    s.frame_id_numbers_present = !s.reduced_still_picture_header && r.flag()?;
    if s.frame_id_numbers_present {
        s.delta_frame_id_length = r.f(4)? + 2;
        s.additional_frame_id_length = r.f(3)? + 1;
    }
    s.use_128x128_superblock = r.flag()?;
    r.f(1)?; // enable_filter_intra
    r.f(1)?; // enable_intra_edge_filter
    if s.reduced_still_picture_header {
        s.seq_force_screen_content_tools = SELECT;
        s.seq_force_integer_mv = SELECT;
    } else {
        r.f(4)?; // interintra compound, masked compound, warped motion, dual filter
        s.enable_order_hint = r.flag()?;
        if s.enable_order_hint {
            r.f(1)?; // enable_jnt_comp
            s.enable_ref_frame_mvs = r.flag()?;
        }
        s.seq_force_screen_content_tools = if r.flag()? { SELECT } else { r.f(1)? };
        s.seq_force_integer_mv = if s.seq_force_screen_content_tools > 0 { if r.flag()? { SELECT } else { r.f(1)? } } else { SELECT };
        if s.enable_order_hint {
            s.order_hint_bits = r.f(3)? + 1;
        }
    }
    s.enable_superres = r.flag()?;
    Some(s)
}

/// tile_log2 (5.9.15)
fn tile_log2(blk: u32, target: u32) -> u32 {
    let mut k = 0;
    while (blk << k) < target {
        k += 1;
    }
    k
}

/// A frame's tile layout, (columns, rows), from its frame header (specification 5.9.2 up to tile_info, 5.9.15). `upscaled_height` is the size
/// of the reference frames (the same for every frame of a session: the encoder is built once). None for a frame shown again
/// (show_existing_frame: no tiles) or a header this reader does not follow (short reference signalling with a size taken from a reference).
fn tile_layout(seq: &SequenceHeader, p: &[u8], temporal_id: u32, spatial_id: u32, last_size: Option<(u32, u32)>) -> Option<((u32, u32), (u32, u32))> {
    let mut r = Bits { b: p, pos: 0 };
    let (frame_type, show_frame, error_resilient);
    if seq.reduced_still_picture_header {
        (frame_type, show_frame, error_resilient) = (KEY_FRAME, true, true);
    } else {
        if r.flag()? {
            return None; // show_existing_frame
        }
        frame_type = r.f(2)?;
        show_frame = r.flag()?;
        if show_frame && seq.decoder_model_info_present && !seq.equal_picture_interval {
            r.f(seq.frame_presentation_time_length)?; // temporal_point_info
        }
        if !show_frame {
            r.f(1)?; // showable_frame
        }
        error_resilient = if frame_type == SWITCH_FRAME || (frame_type == KEY_FRAME && show_frame) { true } else { r.flag()? };
    }
    let intra = frame_type == KEY_FRAME || frame_type == INTRA_ONLY_FRAME;
    let disable_cdf_update = r.flag()?;
    let allow_screen_content_tools = if seq.seq_force_screen_content_tools == SELECT { r.f(1)? } else { seq.seq_force_screen_content_tools };
    let mut force_integer_mv = 0;
    if allow_screen_content_tools > 0 {
        force_integer_mv = if seq.seq_force_integer_mv == SELECT { r.f(1)? } else { seq.seq_force_integer_mv };
    }
    if intra {
        force_integer_mv = 1;
    }
    if seq.frame_id_numbers_present {
        r.f(seq.additional_frame_id_length + seq.delta_frame_id_length)?; // current_frame_id (idLen)
    }
    let frame_size_override = if frame_type == SWITCH_FRAME { true } else if seq.reduced_still_picture_header { false } else { r.flag()? };
    r.f(seq.order_hint_bits)?; // order_hint
    if !(intra || error_resilient) {
        r.f(3)?; // primary_ref_frame
    }
    if seq.decoder_model_info_present && r.flag()? {
        // buffer_removal_time_present_flag
        for op in 0..seq.operating_points {
            if seq.decoder_model_present_for_op[op] {
                let idc = seq.operating_point_idc[op];
                if idc == 0 || ((idc >> temporal_id) & 1 == 1 && (idc >> (spatial_id + 8)) & 1 == 1) {
                    r.f(seq.buffer_removal_time_length)?;
                }
            }
        }
    }
    let refresh_all = frame_type == SWITCH_FRAME || (frame_type == KEY_FRAME && show_frame);
    let refresh_frame_flags = if refresh_all { 0xff } else { r.f(8)? };
    if (!intra || refresh_frame_flags != 0xff) && error_resilient && seq.enable_order_hint {
        for _ in 0..8 {
            r.f(seq.order_hint_bits)?; // ref_order_hint
        }
    }
    // frame_size() + superres_params() + compute_image_size(): (upscaled width, height) and the coded width in 4x4 units' terms
    let frame_size = |r: &mut Bits, upscaled: Option<(u32, u32)>| -> Option<(u32, u32, u32)> {
        let (w, h) = match upscaled {
            Some(s) => s,
            None if frame_size_override => (r.f(seq.frame_width_bits)? + 1, r.f(seq.frame_height_bits)? + 1),
            None => (seq.max_frame_width, seq.max_frame_height),
        };
        let denom = if seq.enable_superres && r.flag()? { r.f(3)? + 9 } else { 8 };
        Some((w, h, (w * 8 + denom / 2) / denom))
    };
    let render_size = |r: &mut Bits| -> Option<()> {
        if r.flag()? {
            r.f(32)?; // render_width_minus_1, render_height_minus_1
        }
        Some(())
    };
    let (upscaled_w, frame_h, frame_w);
    if intra {
        (upscaled_w, frame_h, frame_w) = frame_size(&mut r, None)?;
        render_size(&mut r)?;
        if allow_screen_content_tools > 0 && upscaled_w == frame_w {
            r.f(1)?; // allow_intrabc
        }
    } else {
        let short_signaling = seq.enable_order_hint && r.flag()?;
        if short_signaling {
            r.f(6)?; // last_frame_idx, gold_frame_idx
        }
        for _ in 0..7 {
            if !short_signaling {
                r.f(3)?; // ref_frame_idx
            }
            if seq.frame_id_numbers_present {
                r.f(seq.delta_frame_id_length)?; // delta_frame_id_minus_1
            }
        }
        if frame_size_override && !error_resilient {
            // frame_size_with_refs(): every reference has the session's one size
            let mut found = false;
            for _ in 0..7 {
                if r.flag()? {
                    found = true;
                    break;
                }
            }
            if found {
                (upscaled_w, frame_h, frame_w) = frame_size(&mut r, Some(last_size?))?;
            } else {
                (upscaled_w, frame_h, frame_w) = frame_size(&mut r, None)?;
                render_size(&mut r)?;
            }
        } else {
            (upscaled_w, frame_h, frame_w) = frame_size(&mut r, None)?;
            render_size(&mut r)?;
        }
        if force_integer_mv == 0 {
            r.f(1)?; // allow_high_precision_mv
        }
        if !r.flag()? {
            r.f(2)?; // is_filter_switchable == 0: interpolation_filter
        }
        r.f(1)?; // is_motion_mode_switchable
        if !(error_resilient || !seq.enable_ref_frame_mvs) {
            r.f(1)?; // use_ref_frame_mvs
        }
    }
    if !(seq.reduced_still_picture_header || disable_cdf_update) {
        r.f(1)?; // disable_frame_end_update_cdf
    }
    // tile_info()
    let (mi_cols, mi_rows) = (2 * ((frame_w + 7) >> 3), 2 * ((frame_h + 7) >> 3));
    let (sb_shift, sb_round) = if seq.use_128x128_superblock { (5, 31) } else { (4, 15) };
    let (sb_cols, sb_rows) = ((mi_cols + sb_round) >> sb_shift, (mi_rows + sb_round) >> sb_shift);
    let sb_size = sb_shift + 2;
    let max_tile_width_sb = 4096 >> sb_size;
    let mut max_tile_area_sb = (4096 * 2304) >> (2 * sb_size);
    let min_log2_tile_cols = tile_log2(max_tile_width_sb, sb_cols);
    let max_log2_tile_cols = tile_log2(1, sb_cols.min(64));
    let max_log2_tile_rows = tile_log2(1, sb_rows.min(64));
    let min_log2_tiles = min_log2_tile_cols.max(tile_log2(max_tile_area_sb, sb_rows * sb_cols));
    let (mut cols, mut rows) = (0, 0);
    if r.flag()? {
        // uniform_tile_spacing_flag
        let mut cols_log2 = min_log2_tile_cols;
        while cols_log2 < max_log2_tile_cols && r.flag()? {
            cols_log2 += 1;
        }
        let w = (sb_cols + (1 << cols_log2) - 1) >> cols_log2;
        cols = sb_cols.div_ceil(w);
        let mut rows_log2 = min_log2_tiles.saturating_sub(cols_log2);
        while rows_log2 < max_log2_tile_rows && r.flag()? {
            rows_log2 += 1;
        }
        let h = (sb_rows + (1 << rows_log2) - 1) >> rows_log2;
        rows = sb_rows.div_ceil(h);
    } else {
        let (mut start, mut widest) = (0, 0);
        while start < sb_cols {
            let size = r.ns((sb_cols - start).min(max_tile_width_sb))? + 1;
            widest = widest.max(size);
            start += size;
            cols += 1;
        }
        max_tile_area_sb = if min_log2_tiles > 0 { (sb_rows * sb_cols) >> (min_log2_tiles + 1) } else { sb_rows * sb_cols };
        let max_tile_height_sb = (max_tile_area_sb / widest).max(1);
        start = 0;
        while start < sb_rows {
            start += r.ns((sb_rows - start).min(max_tile_height_sb))? + 1;
            rows += 1;
        }
    }
    Some(((cols, rows), (upscaled_w, frame_h)))
}

/// The split check's count for AV1: the tile rows of each frame (NVENC's split encode cuts the frame into horizontal strips that come out as tile
/// rows, all in one tile-group OBU, so counting OBUs cannot see it; measured 2026-12-15 on the 5090, split 3: 2432x1152 = 1 x 3 tiles, 4224x1664 =
/// 2 x 3, 7104x3200 = 2 x 6). Keeps the last sequence header: an inter frame's header cannot be read without it.
#[derive(Default)]
pub(crate) struct TileReader {
    seq: Option<SequenceHeader>,
    size: Option<(u32, u32)>,
}

impl TileReader {
    /// (tile columns, tile rows) of the temporal unit's frame; None for a unit without a frame header, before the first sequence header, or a
    /// header the reader does not follow.
    pub(crate) fn tiles(&mut self, buf: &[u8]) -> Option<(u32, u32)> {
        let mut layout = None;
        for (ty, start, end) in obus(buf) {
            let (p, tid, sid) = payload(buf, start, end)?;
            match ty {
                OBU_SEQUENCE_HEADER => self.seq = sequence_header(p),
                OBU_FRAME_HEADER | OBU_FRAME if layout.is_none() => {
                    let (t, size) = tile_layout(self.seq.as_ref()?, p, tid, sid, self.size)?;
                    self.size = Some(size);
                    layout = Some(t);
                }
                _ => {}
            }
        }
        layout
    }

    /// The split check's parts: tile rows (0 when the frame's header could not be read).
    pub(crate) fn count_parts(&mut self, buf: &[u8]) -> usize {
        self.tiles(buf).map_or(0, |(_, rows)| rows as usize)
    }
}

/// Whether the temporal unit carries a sequence header (NVENC repeats it on every key frame: `repeatSeqHdr`).
pub(crate) fn has_sequence_header(buf: &[u8]) -> bool {
    obus(buf).iter().any(|(t, _, _)| *t == OBU_SEQUENCE_HEADER)
}

/// The temporal units of an IVF file (`--file` replay of an AV1 stream): IVF's frame headers give them directly; a key frame is one that carries a
/// sequence header. Empty when the buffer is not IVF ("DKIF").
pub(crate) fn split_ivf(buf: &[u8]) -> Vec<AccessUnit> {
    if buf.len() < 32 || &buf[0..4] != b"DKIF" {
        return vec![];
    }
    let hdr_len = u16::from_le_bytes([buf[6], buf[7]]) as usize;
    let mut i = hdr_len.max(32);
    let mut out = vec![];
    while i + 12 <= buf.len() {
        let n = u32::from_le_bytes([buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]) as usize;
        let s = i + 12;
        if s + n > buf.len() {
            break;
        }
        let data = buf[s..s + n].to_vec();
        out.push(AccessUnit { is_idr: has_sequence_header(&data), data });
        i = s + n;
    }
    out
}

/// Whether a buffer starts like a temporal unit (a temporal delimiter OBU with its size field).
pub(crate) fn starts_with_temporal_delimiter(buf: &[u8]) -> bool {
    buf.first().is_some_and(|h| (h >> 3) & 0x0f == OBU_TEMPORAL_DELIMITER && (h >> 1) & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    // a temporal unit: temporal delimiter (size 0), sequence header (2 bytes), frame (3 bytes); then one frame without a sequence header
    const KEY: &[u8] = &[0x12, 0x00, 0x0a, 0x02, 0xaa, 0xbb, 0x32, 0x03, 0x01, 0x02, 0x03];
    const INTER: &[u8] = &[0x12, 0x00, 0x32, 0x02, 0x04, 0x05];

    #[test]
    fn obus_are_walked_by_their_size_fields() {
        assert_eq!(obus(KEY).iter().map(|o| o.0).collect::<Vec<_>>(), vec![2, 1, 6]);
        assert!(has_sequence_header(KEY) && !has_sequence_header(INTER));
        assert!(starts_with_temporal_delimiter(KEY));
    }

    // NVENC's headers (temporal delimiter, sequence header on the key frame, frame header; the tile groups left out) from the 5090, split 3,
    // 2026-12-14/15: 2432x1152, 4224x1664 and 7104x3200. The layouts are ffmpeg's trace_headers reading of the same frames.
    const Q3_KEY: &[u8] = &[0x12, 0x00, 0x0a, 0x0f, 0x00, 0x00, 0x00, 0x76, 0xea, 0x5f, 0xe3, 0xf8, 0x04, 0x33, 0xa0, 0x21, 0xa0, 0x30, 0x80, 0x1a, 0x1b, 0x10, 0x00, 0xfd, 0x67, 0x99, 0x40, 0x40, 0x18, 0x38, 0x38, 0x38, 0x20, 0x08, 0x00, 0x00, 0x00, 0x00, 0x02, 0x03, 0x0c, 0x30, 0xc0, 0x40, 0x01, 0x00, 0x30, 0x50];
    const Q3_INTER: &[u8] = &[0x12, 0x00, 0x1a, 0x21, 0x30, 0x04, 0x08, 0x0a, 0x72, 0xee, 0x47, 0xeb, 0x3c, 0xd5, 0x43, 0x40, 0x18, 0x38, 0x38, 0x38, 0x20, 0x08, 0x00, 0x00, 0x00, 0x00, 0x02, 0x0b, 0x2c, 0xb2, 0xc1, 0x40, 0x01, 0x00, 0x30, 0x60, 0x10];
    const AVP_KEY: &[u8] = &[0x12, 0x00, 0x0a, 0x0f, 0x00, 0x00, 0x00, 0x8f, 0x2a, 0x0f, 0xf9, 0xfc, 0x02, 0x19, 0xd0, 0x10, 0xd0, 0x18, 0x40, 0x1a, 0x1c, 0x10, 0x00, 0x83, 0xfb, 0xaf, 0x19, 0xd8, 0x40, 0x18, 0x38, 0x38, 0x38, 0x20, 0x08, 0x00, 0x00, 0x00, 0x00, 0x02, 0x05, 0x14, 0x51, 0x40, 0x40, 0x01, 0x00, 0x30, 0x50];
    const AVP_INTER: &[u8] = &[0x12, 0x00, 0x1a, 0x22, 0x30, 0x04, 0x08, 0x0a, 0x72, 0xee, 0x44, 0x1f, 0xdd, 0x78, 0xd9, 0x03, 0x40, 0x18, 0x38, 0x38, 0x38, 0x20, 0x08, 0x00, 0x00, 0x00, 0x00, 0x02, 0x0d, 0x34, 0xd3, 0x41, 0x40, 0x01, 0x00, 0x30, 0x60, 0x10];
    const BIG_KEY: &[u8] = &[0x12, 0x00, 0x0a, 0x0f, 0x00, 0x00, 0x00, 0x8f, 0x2f, 0x77, 0xf8, 0xfe, 0x01, 0x0c, 0xe8, 0x08, 0x68, 0x0c, 0x20, 0x1a, 0x1d, 0x10, 0x00, 0xdf, 0xfb, 0xcb, 0xbc, 0xe5, 0xc3, 0x84, 0x01, 0x83, 0x83, 0x83, 0x82, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x20, 0xf3, 0xcf, 0x3c, 0x24, 0x00, 0x10, 0x03, 0x05];
    const BIG_INTER: &[u8] = &[0x12, 0x00, 0x1a, 0x23, 0x30, 0x04, 0x08, 0x0a, 0x72, 0xee, 0x46, 0xff, 0xde, 0x5d, 0xe7, 0x2d, 0xe8, 0x34, 0x01, 0x83, 0x83, 0x83, 0x82, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x21, 0x04, 0x10, 0x40, 0x14, 0x00, 0x10, 0x03, 0x06, 0x01];

    #[test]
    fn nvenc_split_strips_are_read_as_tile_rows() {
        for (key, inter, tiles) in [(Q3_KEY, Q3_INTER, (1, 3)), (AVP_KEY, AVP_INTER, (2, 3)), (BIG_KEY, BIG_INTER, (2, 6))] {
            let mut r = TileReader::default();
            assert_eq!(r.tiles(inter), None, "an inter frame before any sequence header cannot be read");
            assert_eq!(r.tiles(key), Some(tiles));
            assert_eq!(r.tiles(inter), Some(tiles), "the inter frame, read with the key frame's sequence header");
            assert_eq!(r.count_parts(inter), tiles.1 as usize);
        }
    }

    #[test]
    fn the_sequence_header_is_read_as_nvenc_writes_it() {
        let (_, s, e) = obus(BIG_KEY)[1];
        let (p, _, _) = payload(BIG_KEY, s, e).unwrap();
        let seq = sequence_header(p).unwrap();
        assert_eq!((seq.max_frame_width, seq.max_frame_height), (7104, 3200));
        assert!(!seq.use_128x128_superblock && !seq.reduced_still_picture_header && !seq.decoder_model_info_present);
    }

    #[test]
    fn an_obu_without_a_size_field_stops_the_walk() {
        assert!(obus(&[0x30, 0x01, 0x02]).is_empty());
    }

    #[test]
    fn ivf_frames_become_temporal_units_and_key_frames_carry_the_sequence_header() {
        let mut f = b"DKIF".to_vec();
        f.extend_from_slice(&[0, 0, 32, 0]);
        f.extend_from_slice(b"AV01");
        f.resize(32, 0);
        for tu in [KEY, INTER] {
            f.extend_from_slice(&(tu.len() as u32).to_le_bytes());
            f.extend_from_slice(&[0u8; 8]);
            f.extend_from_slice(tu);
        }
        let aus = split_ivf(&f);
        assert_eq!(aus.len(), 2);
        assert!(aus[0].is_idr && !aus[1].is_idr);
        assert_eq!(aus[1].data, INTER);
        assert!(split_ivf(KEY).is_empty());
    }
}
