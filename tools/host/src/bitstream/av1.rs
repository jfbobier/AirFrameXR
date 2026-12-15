//! AV1 as NVENC hands it over and as ALVR's clients take it: low-overhead OBUs with the size field on every OBU, one temporal unit per packet, the
//! sequence header at the start of every key frame (docs/PLAN_CODEC_GENERIC_ENCODER.md 4.4). The decoder config sent to the headset is empty (ALVR's
//! contract for AV1; Android documents AV1's csd-0 as optional), so nothing is split off a packet.
use super::AccessUnit;

/// OBU types (AV1 specification 6.2.2) this module looks at.
const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_TEMPORAL_DELIMITER: u8 = 2;
const OBU_TILE_GROUP: u8 = 4;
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

/// Independently coded parts of a frame (frame and tile-group OBUs): the split check's count, as HEVC's VCL NAL units are.
pub(crate) fn count_parts(buf: &[u8]) -> usize {
    obus(buf).iter().filter(|(t, _, _)| *t == OBU_FRAME || *t == OBU_TILE_GROUP).count()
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
        assert_eq!(count_parts(KEY), 1);
        assert!(has_sequence_header(KEY) && !has_sequence_header(INTER));
        assert!(starts_with_temporal_delimiter(KEY));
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
