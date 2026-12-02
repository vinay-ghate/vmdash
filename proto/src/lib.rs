//! Wire format shared by the gateway (native) and the browser (WASM).
//!
//! Every WebSocket binary message is one frame:
//! `[kind: u8][channel: u16 big-endian][payload...]`
//! Many terminals are multiplexed over one socket, one channel per terminal.

// client -> server
pub const OPEN: u8 = 1; // payload: cols u16, rows u16
pub const DATA: u8 = 2; // both directions, raw terminal bytes
pub const RESIZE: u8 = 3; // payload: cols u16, rows u16
pub const CLOSE: u8 = 4;
// server -> client
pub const OPENED: u8 = 5;
pub const EXIT: u8 = 6; // payload: exit code i32 big-endian
pub const ERROR: u8 = 7; // payload: utf-8 message

pub const HEADER_LEN: usize = 3;

pub fn encode(kind: u8, chan: u16, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(HEADER_LEN + payload.len());
    v.push(kind);
    v.extend_from_slice(&chan.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

/// Returns (kind, channel, payload) or None if the buffer is too short.
pub fn decode(buf: &[u8]) -> Option<(u8, u16, &[u8])> {
    if buf.len() < HEADER_LEN {
        return None;
    }
    Some((buf[0], u16::from_be_bytes([buf[1], buf[2]]), &buf[HEADER_LEN..]))
}

pub fn pack_size(cols: u16, rows: u16) -> [u8; 4] {
    let c = cols.to_be_bytes();
    let r = rows.to_be_bytes();
    [c[0], c[1], r[0], r[1]]
}

pub fn unpack_size(p: &[u8]) -> Option<(u16, u16)> {
    if p.len() < 4 {
        return None;
    }
    Some((u16::from_be_bytes([p[0], p[1]]), u16::from_be_bytes([p[2], p[3]])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let f = encode(DATA, 513, b"ls\r");
        assert_eq!(decode(&f), Some((DATA, 513, &b"ls\r"[..])));
    }

    #[test]
    fn short_buffer_rejected() {
        assert!(decode(&[1, 0]).is_none());
        assert_eq!(decode(&[1, 0, 7]), Some((1, 7, &[][..])));
    }

    #[test]
    fn size_roundtrip() {
        assert_eq!(unpack_size(&pack_size(120, 40)), Some((120, 40)));
        assert!(unpack_size(&[0, 1]).is_none());
    }
}
