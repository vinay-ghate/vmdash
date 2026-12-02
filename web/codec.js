// Frame codec. Uses the Rust/WASM build (pkg/) when present, else an identical JS implementation.
export const K = { OPEN: 1, DATA: 2, RESIZE: 3, CLOSE: 4, OPENED: 5, EXIT: 6, ERROR: 7 };

const jsCodec = {
  impl: 'js',
  encode(kind, chan, payload) {
    const out = new Uint8Array(3 + payload.length);
    out[0] = kind; out[1] = chan >> 8; out[2] = chan & 255;
    out.set(payload, 3);
    return out;
  },
  kind: (b) => (b.length >= 3 ? b[0] : 0),
  chan: (b) => (b.length >= 3 ? (b[1] << 8) | b[2] : 0),
  payload: (b) => (b.length >= 3 ? b.subarray(3) : new Uint8Array(0)),
  size: (c, r) => new Uint8Array([c >> 8, c & 255, r >> 8, r & 255]),
};

export async function loadCodec() {
  try {
    const m = await import('./pkg/vmdash_wasm.js');
    await m.default();
    return {
      impl: 'wasm',
      encode: (k, c, p) => m.encode_frame(k, c, p),
      kind: (b) => m.frame_kind(b),
      chan: (b) => m.frame_chan(b),
      payload: (b) => m.frame_payload(b),
      size: (c, r) => m.pack_size(c, r),
    };
  } catch {
    return jsCodec;
  }
}
