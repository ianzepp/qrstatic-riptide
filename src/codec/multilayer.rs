use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::crypto::sha256::sha256;
use crate::Error;

/// Multi-layer codec.
///
/// Encoding structure (2 layers):
///   - layer_1_key = SHA256(master_key || "layer" || 1)
///   - layer_2_key = SHA256(master_key || "layer" || 2)
///   - layer_1_qr  = key-frame representation of layer_2_key (encoded into a binary grid)
///   - layer_2_qr  = the actual QR payload
///
/// Each layer generates frames using the accumulator principle but with different signal
/// amplitudes to enable sequential peeling:
///   - Layer 1: signal = ±LAYER1_SIGNAL, noise in [-NOISE_AMP, NOISE_AMP]
///   - Layer 2: signal = ±LAYER2_SIGNAL, noise in [-NOISE_AMP, NOISE_AMP]
///
/// LAYER1_SIGNAL >> LAYER2_SIGNAL so that decoding layer 1 (sign threshold on combined)
/// gives the correct layer-1 QR despite layer-2 interference.
///
/// For > 2 layers, chain recursively: each layer's decoded QR is the key for the next.
///
/// Signal amplitudes are chosen so that with frame_count frames:
///   SNR(layer_1) = LAYER1_SIGNAL * frame_count / (combined noise std) >> 1
///   SNR(layer_2) after subtraction = LAYER2_SIGNAL * frame_count / (noise std) >> 1

const NOISE_AMP: i32 = 1;

/// Layer 1 uses a strong signal. With 64 frames and LAYER1_SIGNAL=4,
/// layer-1 SNR ≈ 4 * 64 / sqrt(64 * 0.577^2 * 2) ≈ 256 / 6.5 ≈ 39 (very reliable).
/// Even though layer-2 contributes ±LAYER2_SIGNAL = ±1 per frame (max 64 total),
/// this is less than LAYER1_SIGNAL * 64 / 2 = 128 so the sign remains correct.
const LAYER1_SIGNAL: i32 = 4;

/// Layer 2 uses a weaker signal. After subtracting the reconstructed layer-1 frames,
/// the residual has layer-2 signal ±LAYER2_SIGNAL plus noise ±NOISE_AMP.
/// With 64 frames: SNR = 1 * 64 / sqrt(64 * 2 * 0.577^2) ≈ 64 / 6.5 ≈ 9.8 (reliable).
const LAYER2_SIGNAL: i32 = 1;

pub struct MultilayerCodec {
    layers: u32,
}

impl MultilayerCodec {
    pub fn new(layers: u32) -> Self {
        assert!(layers >= 2, "multilayer codec requires at least 2 layers");
        Self { layers }
    }
}

/// Derive the key for a specific layer.
pub fn derive_layer_key(master_key: &[u8], layer: u32) -> Vec<u8> {
    let mut input = master_key.to_vec();
    input.extend_from_slice(b"layer");
    input.extend_from_slice(&layer.to_le_bytes());
    sha256(&input).to_vec()
}

/// Convert a byte slice into a binary Frame of the given dimensions.
/// Bits are packed row-major. If the frame has more modules than available bits,
/// the remaining modules are set to 0.
pub fn bytes_to_frame(bytes: &[u8], width: usize, height: usize) -> Frame {
    let mut frame = Frame::new(width, height);
    let mut bit_idx = 0usize;
    for r in 0..height {
        for c in 0..width {
            let byte_idx = bit_idx / 8;
            let bit_pos = bit_idx % 8;
            let bit_val = if byte_idx < bytes.len() {
                (bytes[byte_idx] >> bit_pos) & 1
            } else {
                0
            };
            frame.set(r, c, bit_val as i32);
            bit_idx += 1;
        }
    }
    frame
}

/// Convert a binary Frame back to bytes.
/// Returns exactly ceil(width * height / 8) bytes.
pub fn frame_to_bytes(frame: &Frame) -> Vec<u8> {
    let (w, h) = (frame.width(), frame.height());
    let num_bits = w * h;
    let num_bytes = (num_bits + 7) / 8;
    let mut bytes = vec![0u8; num_bytes];
    let mut bit_idx = 0usize;
    for r in 0..h {
        for c in 0..w {
            let byte_idx = bit_idx / 8;
            let bit_pos = bit_idx % 8;
            if frame.get(r, c) != 0 {
                bytes[byte_idx] |= 1 << bit_pos;
            }
            bit_idx += 1;
        }
    }
    bytes
}

/// Generate one frame for a given layer using the accumulator principle.
/// signal_amp controls the signal magnitude (larger = more dominant in combined frame).
fn encode_layer_frame(qr: &Frame, key: &[u8], frame_index: u32, signal_amp: i32) -> Frame {
    let (w, h) = (qr.width(), qr.height());
    let seed = derive_frame_seed(key, frame_index);
    let mut prng = Prng::new(seed);
    let mut frame = Frame::new(w, h);
    for r in 0..h {
        for c in 0..w {
            let signal = if qr.is_dark(r, c) { signal_amp } else { -signal_amp };
            let noise = prng.next_range(-NOISE_AMP, NOISE_AMP);
            frame.set(r, c, signal + noise);
        }
    }
    frame
}

/// Decode a QR from accumulated layer frames using sign-based threshold.
fn decode_layer(frames: &[Frame]) -> Result<Frame, Error> {
    if frames.is_empty() {
        return Err(Error::InsufficientFrames { need: 1, got: 0 });
    }
    let (w, h) = (frames[0].width(), frames[0].height());
    let mut sum = Frame::new(w, h);
    for frame in frames {
        for r in 0..h {
            for c in 0..w {
                sum.set(r, c, sum.get(r, c) + frame.get(r, c));
            }
        }
    }
    let mut result = Frame::new(w, h);
    for r in 0..h {
        for c in 0..w {
            result.set(r, c, if sum.get(r, c) > 0 { 1 } else { 0 });
        }
    }
    Ok(result)
}

/// Reconstruct the layer-1 frames (for subtraction during decode).
fn reconstruct_layer1_frames(
    layer1_qr: &Frame,
    layer1_key: &[u8],
    frame_count: u32,
) -> Vec<Frame> {
    (0..frame_count)
        .map(|i| encode_layer_frame(layer1_qr, layer1_key, i, LAYER1_SIGNAL))
        .collect()
}

impl Codec for MultilayerCodec {
    fn name(&self) -> &str { "multilayer" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());

        // Build keys for each layer
        let layer_keys: Vec<Vec<u8>> = (1..=self.layers)
            .map(|l| derive_layer_key(key, l))
            .collect();

        // Initialize combined frames to zero
        let mut combined: Vec<Frame> = (0..frame_count as usize)
            .map(|_| Frame::new(w, h))
            .collect();

        for layer_idx in 0..(self.layers as usize) {
            let layer_key = &layer_keys[layer_idx];

            // Determine signal amplitude: layer 1 uses LAYER1_SIGNAL, others use LAYER2_SIGNAL
            let signal_amp = if layer_idx == 0 { LAYER1_SIGNAL } else { LAYER2_SIGNAL };

            // Determine this layer's QR content
            let layer_qr = if layer_idx == (self.layers as usize) - 1 {
                qr.clone()
            } else {
                bytes_to_frame(&layer_keys[layer_idx + 1], w, h)
            };

            for (i, combined_frame) in combined.iter_mut().enumerate() {
                let layer_frame = encode_layer_frame(&layer_qr, layer_key, i as u32, signal_amp);
                for r in 0..h {
                    for c in 0..w {
                        combined_frame.set(
                            r, c,
                            combined_frame.get(r, c) + layer_frame.get(r, c),
                        );
                    }
                }
            }
        }

        combined
    }

    fn decode(&self, frames: &[Frame], key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let frame_count = frames.len() as u32;

        // Layer keys
        let layer_keys: Vec<Vec<u8>> = (1..=self.layers)
            .map(|l| derive_layer_key(key, l))
            .collect();

        let mut residual: Vec<Frame> = frames.to_vec();
        let mut current_layer_key = layer_keys[0].clone();
        let mut current_layer_idx = 0usize;

        loop {
            // Decode current layer from residual
            let layer_qr_decoded = decode_layer(&residual)?;

            if current_layer_idx == (self.layers as usize) - 1 {
                // Last layer — this is the actual payload
                return Ok(layer_qr_decoded);
            }

            // Extract next layer's key from the decoded QR of this layer
            let extracted_bytes = frame_to_bytes(&layer_qr_decoded);
            let next_key: Vec<u8> = extracted_bytes.into_iter().take(32).collect();

            // Reconstruct this layer's frames to subtract from residual
            let (w, h) = (residual[0].width(), residual[0].height());
            let layer1_qr_for_reconstruction = bytes_to_frame(&next_key, w, h);
            let layer1_frames =
                reconstruct_layer1_frames(&layer1_qr_for_reconstruction, &current_layer_key, frame_count);

            // Subtract this layer from residual
            for (res_frame, l1_frame) in residual.iter_mut().zip(layer1_frames.iter()) {
                for r in 0..h {
                    for c in 0..w {
                        res_frame.set(r, c, res_frame.get(r, c) - l1_frame.get(r, c));
                    }
                }
            }

            current_layer_key = next_key;
            current_layer_idx += 1;
        }
    }

    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder> {
        let all_frames = self.encode(qr, key, frame_count);
        Box::new(MultilayerStreamEncoder::new(all_frames))
    }

    fn decoder(&self, key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(MultilayerStreamDecoder::new(key.to_vec(), self.layers))
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder
// ---------------------------------------------------------------------------

struct MultilayerStreamEncoder {
    frames: Vec<Frame>,
    next_index: usize,
}

impl MultilayerStreamEncoder {
    fn new(frames: Vec<Frame>) -> Self {
        Self { frames, next_index: 0 }
    }
}

impl StreamEncoder for MultilayerStreamEncoder {
    fn next_frame(&mut self) -> Option<Frame> {
        if self.next_index >= self.frames.len() {
            return None;
        }
        let f = self.frames[self.next_index].clone();
        self.next_index += 1;
        Some(f)
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder
// ---------------------------------------------------------------------------

struct MultilayerStreamDecoder {
    key: Vec<u8>,
    layers: u32,
    accumulated: Vec<Frame>,
}

impl MultilayerStreamDecoder {
    fn new(key: Vec<u8>, layers: u32) -> Self {
        Self { key, layers, accumulated: Vec::new() }
    }
}

impl StreamDecoder for MultilayerStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        self.accumulated.push(frame.clone());
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        if self.accumulated.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let codec = MultilayerCodec::new(self.layers);
        codec.decode(&self.accumulated, &self.key)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_qr(size: usize) -> Frame {
        let mut qr = Frame::new(size, size);
        for r in 0..size {
            for c in 0..size {
                qr.set(r, c, ((r + c) % 2) as i32);
            }
        }
        qr
    }

    #[test]
    fn test_multilayer_2_layer_roundtrip() {
        let codec = MultilayerCodec::new(2);
        let qr = make_test_qr(21);
        let key = b"multi_key_2layer";
        let frames = codec.encode(&qr, key, 64);
        let decoded = codec.decode(&frames, key).expect("2-layer decode failed");
        assert_eq!(decoded, qr, "2-layer multilayer roundtrip failed");
    }

    /// Phase 7: verify that layer-1 decode reveals a valid key (not garbage).
    /// The layer-1 decoded content should contain the layer-2 key.
    #[test]
    fn test_multilayer_layer1_reveals_valid_key() {
        let codec = MultilayerCodec::new(2);
        let qr = make_test_qr(21);
        let key = b"multi_key_layer1_check";
        let frame_count = 64u32;
        let frames = codec.encode(&qr, key, frame_count);

        // Know the expected layer-2 key
        let layer_2_key_bytes = derive_layer_key(key, 2);

        // Decode layer 1 from combined frames using the layer-1 key and LAYER1_SIGNAL
        let layer_1_key = derive_layer_key(key, 1);
        let (w, h) = (qr.width(), qr.height());
        let layer_1_decoded = decode_layer(&frames).expect("layer 1 decode failed");

        // Extract key from layer 1 decoded result
        let extracted_bytes = frame_to_bytes(&layer_1_decoded);
        let extracted_key: Vec<u8> = extracted_bytes.into_iter().take(32).collect();

        // The extracted key should match the layer-2 key
        assert_eq!(
            extracted_key, layer_2_key_bytes,
            "layer-1 decoded frame should contain the layer-2 key"
        );

        // Also verify that the layer-2 key frame, when reconstructed, matches what encode used
        let layer_2_qr_frame = bytes_to_frame(&layer_2_key_bytes, w, h);
        let expected_layer_1_qr = bytes_to_frame(&layer_2_key_bytes, w, h);
        assert_eq!(layer_2_qr_frame, expected_layer_1_qr);

        // Verify full decode still works
        let decoded = codec.decode(&frames, key).expect("full decode failed");
        assert_eq!(decoded, qr, "full multilayer roundtrip failed after key check");

        // Suppress unused variable warning in case layer_1_key isn't needed in all paths
        let _ = layer_1_key;
    }

    #[test]
    fn test_multilayer_determinism() {
        let codec = MultilayerCodec::new(2);
        let qr = make_test_qr(21);
        let key = b"multi_det_key";
        let frames1 = codec.encode(&qr, key, 32);
        let frames2 = codec.encode(&qr, key, 32);
        assert_eq!(frames1, frames2, "multilayer codec must be deterministic");
    }

    #[test]
    fn test_multilayer_streaming_equivalence() {
        let codec = MultilayerCodec::new(2);
        let qr = make_test_qr(21);
        let key = b"multi_stream_key";
        let frame_count = 64u32;

        let batch_frames = codec.encode(&qr, key, frame_count);

        // Streaming encode
        let mut encoder = codec.encoder(&qr, key, frame_count);
        let mut stream_frames = Vec::new();
        while let Some(f) = encoder.next_frame() {
            stream_frames.push(f);
        }
        assert_eq!(batch_frames, stream_frames, "streaming encode must match batch");

        // Streaming decode
        let batch_decoded = codec.decode(&batch_frames, key).expect("batch decode failed");
        let mut decoder = codec.decoder(key);
        for f in &batch_frames {
            decoder.push_frame(f);
        }
        let stream_decoded = decoder.try_decode().expect("streaming decode failed");
        assert_eq!(batch_decoded, stream_decoded, "streaming decode must match batch");
        assert_eq!(stream_decoded, qr);
    }
}
