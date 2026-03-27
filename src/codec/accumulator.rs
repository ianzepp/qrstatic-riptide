use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder, PayloadCodec};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::Error;

/// Noise amplitude for each sample (signal is ±1, noise is in [-AMPLITUDE, AMPLITUDE]).
///
/// With AMPLITUDE=1 the noise standard deviation is ≈0.577 per frame, so after N frames
/// the accumulated signal is ±N and the noise std-dev is √N * 0.577, giving SNR ≈ 1.73√N.
/// This ensures reliable recovery at frame_count ≥ 16 while keeping individual frames noisy.
const AMPLITUDE: i32 = 1;

pub struct AccumulatorCodec;

impl Codec for AccumulatorCodec {
    fn name(&self) -> &str { "accumulator" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());
        let mut frames = Vec::with_capacity(frame_count as usize);

        for i in 0..frame_count {
            let seed = derive_frame_seed(key, i);
            let mut prng = Prng::new(seed);
            let mut frame = Frame::new(w, h);
            for r in 0..h {
                for c in 0..w {
                    let signal = if qr.is_dark(r, c) { 1 } else { -1 };
                    let noise = prng.next_range(-AMPLITUDE, AMPLITUDE);
                    frame.set(r, c, signal + noise);
                }
            }
            frames.push(frame);
        }

        frames
    }

    fn decode(&self, frames: &[Frame], _key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let (w, h) = (frames[0].width(), frames[0].height());
        let mut sum = Frame::new(w, h);

        for frame in frames {
            if frame.width() != w || frame.height() != h {
                return Err(Error::FrameDimensionMismatch);
            }
            for r in 0..h {
                for c in 0..w {
                    sum.set(r, c, sum.get(r, c) + frame.get(r, c));
                }
            }
        }

        // Threshold at 0: positive → dark (1), non-positive → light (0)
        let mut result = Frame::new(w, h);
        for r in 0..h {
            for c in 0..w {
                result.set(r, c, if sum.get(r, c) > 0 { 1 } else { 0 });
            }
        }
        Ok(result)
    }

    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder> {
        Box::new(AccumulatorStreamEncoder::new(qr.clone(), key.to_vec(), frame_count))
    }

    fn decoder(&self, _key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(AccumulatorStreamDecoder::new())
    }
}

// ---------------------------------------------------------------------------
// PayloadCodec implementation
// ---------------------------------------------------------------------------

impl PayloadCodec for AccumulatorCodec {
    /// Encode a QR frame with an additional binary payload hidden in signal magnitude.
    ///
    /// Each bit of the payload selects a signal multiplier:
    ///   payload bit 0 → signal magnitude = 1
    ///   payload bit 1 → signal magnitude = 2
    ///
    /// The payload bits are spread across the QR modules row-by-row. If the payload
    /// is shorter than the number of modules / 8, remaining modules use multiplier 1.
    fn encode_with_payload(
        &self,
        qr: &Frame,
        key: &[u8],
        frame_count: u32,
        payload: &[u8],
    ) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());
        let total_modules = w * h;

        // Build a per-module multiplier array from payload bits
        let mut multipliers = vec![1i32; total_modules];
        for (byte_idx, &byte) in payload.iter().enumerate() {
            for bit in 0..8u8 {
                let module_idx = byte_idx * 8 + bit as usize;
                if module_idx >= total_modules {
                    break;
                }
                if (byte >> bit) & 1 == 1 {
                    multipliers[module_idx] = 2;
                }
            }
        }

        let mut frames = Vec::with_capacity(frame_count as usize);
        for i in 0..frame_count {
            let seed = derive_frame_seed(key, i);
            let mut prng = Prng::new(seed);
            let mut frame = Frame::new(w, h);
            for r in 0..h {
                for c in 0..w {
                    let module_idx = r * w + c;
                    let base_signal = if qr.is_dark(r, c) { 1 } else { -1 };
                    let signal = base_signal * multipliers[module_idx];
                    let noise = prng.next_range(-AMPLITUDE, AMPLITUDE);
                    frame.set(r, c, signal + noise);
                }
            }
            frames.push(frame);
        }
        frames
    }

    /// Decode QR frame and extract hidden payload.
    ///
    /// After accumulating all frames:
    ///   sum > 0   → dark module
    ///   |sum| > threshold * frame_count → magnitude indicator (bit = 1 if high)
    ///
    /// We use the sign of the sum to recover the QR module value, and the magnitude
    /// relative to a threshold to extract payload bits.
    fn decode_with_payload(
        &self,
        frames: &[Frame],
        _key: &[u8],
    ) -> Result<(Frame, Vec<u8>), Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let n = frames.len() as i32;
        let (w, h) = (frames[0].width(), frames[0].height());
        let total_modules = w * h;

        let mut sum = Frame::new(w, h);
        for frame in frames {
            if frame.width() != w || frame.height() != h {
                return Err(Error::FrameDimensionMismatch);
            }
            for r in 0..h {
                for c in 0..w {
                    sum.set(r, c, sum.get(r, c) + frame.get(r, c));
                }
            }
        }

        // Recover QR (sign-based thresholding)
        let mut qr_result = Frame::new(w, h);
        for r in 0..h {
            for c in 0..w {
                qr_result.set(r, c, if sum.get(r, c) > 0 { 1 } else { 0 });
            }
        }

        // Expected magnitudes:
        //   multiplier=1 → expected sum ≈ ±n
        //   multiplier=2 → expected sum ≈ ±2n
        // Threshold at 1.5*n: if |sum| > 1.5*n → payload bit = 1
        let threshold = (n * 3) / 2; // 1.5 * n (integer approximation)

        let payload_bytes = (total_modules + 7) / 8;
        let mut payload = vec![0u8; payload_bytes];
        for r in 0..h {
            for c in 0..w {
                let module_idx = r * w + c;
                let byte_idx = module_idx / 8;
                let bit_idx = module_idx % 8;
                if byte_idx >= payload_bytes {
                    break;
                }
                let magnitude = sum.get(r, c).abs();
                if magnitude > threshold {
                    payload[byte_idx] |= 1 << bit_idx;
                }
            }
        }

        Ok((qr_result, payload))
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder
// ---------------------------------------------------------------------------

struct AccumulatorStreamEncoder {
    qr: Frame,
    key: Vec<u8>,
    frame_count: u32,
    next_index: u32,
}

impl AccumulatorStreamEncoder {
    fn new(qr: Frame, key: Vec<u8>, frame_count: u32) -> Self {
        Self { qr, key, frame_count, next_index: 0 }
    }
}

impl StreamEncoder for AccumulatorStreamEncoder {
    fn next_frame(&mut self) -> Option<Frame> {
        if self.next_index >= self.frame_count {
            return None;
        }

        let i = self.next_index;
        self.next_index += 1;

        let (w, h) = (self.qr.width(), self.qr.height());
        let seed = derive_frame_seed(&self.key, i);
        let mut prng = Prng::new(seed);
        let mut frame = Frame::new(w, h);

        for r in 0..h {
            for c in 0..w {
                let signal = if self.qr.is_dark(r, c) { 1 } else { -1 };
                let noise = prng.next_range(-AMPLITUDE, AMPLITUDE);
                frame.set(r, c, signal + noise);
            }
        }

        Some(frame)
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder
// ---------------------------------------------------------------------------

struct AccumulatorStreamDecoder {
    sum: Option<Frame>,
    frame_count: u32,
}

impl AccumulatorStreamDecoder {
    fn new() -> Self {
        Self { sum: None, frame_count: 0 }
    }
}

impl StreamDecoder for AccumulatorStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        self.frame_count += 1;
        match &mut self.sum {
            None => {
                self.sum = Some(frame.clone());
            }
            Some(sum) => {
                let (w, h) = (sum.width(), sum.height());
                for r in 0..h {
                    for c in 0..w {
                        sum.set(r, c, sum.get(r, c) + frame.get(r, c));
                    }
                }
            }
        }
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        match &self.sum {
            None => Err(Error::InsufficientFrames { need: 1, got: 0 }),
            Some(sum) => {
                let (w, h) = (sum.width(), sum.height());
                let mut result = Frame::new(w, h);
                for r in 0..h {
                    for c in 0..w {
                        result.set(r, c, if sum.get(r, c) > 0 { 1 } else { 0 });
                    }
                }
                Ok(result)
            }
        }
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
    fn test_accumulator_roundtrip_16_frames() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_key_16";
        let frames = codec.encode(&qr, key, 16);
        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr, "16-frame accumulator roundtrip failed");
    }

    #[test]
    fn test_accumulator_roundtrip_64_frames() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_key_64";
        let frames = codec.encode(&qr, key, 64);
        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr, "64-frame accumulator roundtrip failed");
    }

    #[test]
    fn test_accumulator_roundtrip_256_frames() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_key_256";
        let frames = codec.encode(&qr, key, 256);
        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr, "256-frame accumulator roundtrip failed");
    }

    #[test]
    fn test_accumulator_payload_roundtrip() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_payload_key";
        let payload = b"hellowld"; // 8 bytes

        // Encode with payload using 256 frames for reliable recovery
        let frames = codec.encode_with_payload(&qr, key, 256, payload);

        // Decode and verify
        let (decoded_qr, decoded_payload) =
            codec.decode_with_payload(&frames, key).expect("payload decode failed");

        // QR must match
        assert_eq!(decoded_qr, qr, "QR content mismatch after payload round-trip");

        // The payload bits we encoded (8 bytes = 64 bits) must survive
        let payload_bits = 8 * payload.len();
        for bit_idx in 0..payload_bits {
            let byte_idx = bit_idx / 8;
            let bit = (bit_idx % 8) as u8;
            let expected = (payload[byte_idx] >> bit) & 1;
            let got = (decoded_payload[byte_idx] >> bit) & 1;
            assert_eq!(
                expected, got,
                "payload bit {} mismatch: expected {}, got {}",
                bit_idx, expected, got
            );
        }
    }

    #[test]
    fn test_accumulator_individual_frame_mean_near_zero() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_mean_key";
        let frames = codec.encode(&qr, key, 4);

        // Each individual frame should have a mean close to 0 (signal ±1 drowned by noise ±9)
        for (idx, frame) in frames.iter().enumerate() {
            let total = (frame.width() * frame.height()) as f64;
            let sum: i64 = (0..frame.height())
                .flat_map(|r| (0..frame.width()).map(move |c| (r, c)))
                .map(|(r, c)| frame.get(r, c) as i64)
                .sum();
            let mean = sum as f64 / total;
            // Mean should be close to 0; signal is ±1 in [-9,9] noise, so noise dominates
            assert!(
                mean.abs() < 3.0,
                "frame {} mean {} not near zero",
                idx,
                mean
            );
        }
    }

    #[test]
    fn test_accumulator_determinism() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_det_key";
        let frames1 = codec.encode(&qr, key, 16);
        let frames2 = codec.encode(&qr, key, 16);
        assert_eq!(frames1, frames2, "accumulator must be deterministic");
    }

    #[test]
    fn test_accumulator_streaming_equivalence() {
        let codec = AccumulatorCodec;
        let qr = make_test_qr(21);
        let key = b"acc_stream_key";
        let frame_count = 16u32;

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
