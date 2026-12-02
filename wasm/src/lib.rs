//! Browser side of the frame codec. Same code the server uses, compiled to WASM.
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn encode_frame(kind: u8, chan: u16, payload: &[u8]) -> Vec<u8> {
    vmdash_proto::encode(kind, chan, payload)
}

/// 0 means malformed (no valid frame kind is 0).
#[wasm_bindgen]
pub fn frame_kind(buf: &[u8]) -> u8 {
    vmdash_proto::decode(buf).map(|f| f.0).unwrap_or(0)
}

#[wasm_bindgen]
pub fn frame_chan(buf: &[u8]) -> u16 {
    vmdash_proto::decode(buf).map(|f| f.1).unwrap_or(0)
}

#[wasm_bindgen]
pub fn frame_payload(buf: &[u8]) -> Vec<u8> {
    vmdash_proto::decode(buf).map(|f| f.2.to_vec()).unwrap_or_default()
}

#[wasm_bindgen]
pub fn pack_size(cols: u16, rows: u16) -> Vec<u8> {
    vmdash_proto::pack_size(cols, rows).to_vec()
}
