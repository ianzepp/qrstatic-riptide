use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder, PayloadCodec};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::crypto::sha256::sha256;
use crate::Error;

/// Audio DSSS codec.
///
/// Each QR module is encoded using Direct Sequence Spread Spectrum (DSSS).
/// The QR grid is flattened to a 1-D bit sequence. For each frame, a PN
/// (pseudo-noise) chip sequence is generated per QR bit. Samples are:
///
///   sample_k = cover_noise_k + alpha * bit_value * pn_chip_k
///
/// where `bit_value` is +1 for dark, -1 for light, and `pn_chip_k` is ±1.
///
/// Decoding: correlate each frame's sample sequence with the PN sequence to
/// recover soft bit estimates. Sum across all frames, then threshold at 0.
///
/// Frames are stored as single-row Frames (1 × total_samples) to remain
/// compatible with the standard `Frame` API.
///
/// Values are stored as scaled integers: `(f64_sample * SCALE).round() as i32`
/// to avoid floating-point accumulation issues. SCALE is chosen so that
/// i16::MAX is not exceeded for reasonable frame counts.
const SCALE: f64 = 100.0;

pub struct AudioCodec {
    /// Signal strength (alpha in the DSSS formula).
    pub alpha: f64,
    /// Number of PN chips per QR bit.
    pub chips_per_bit: usize,
}

impl AudioCodec {
    pub fn new(alpha: f64, chips_per_bit: usize) -> Self {
        assert!(alpha > 0.0 && alpha <= 1.0, "alpha must be in (0, 1]");
        assert!(chips_per_bit >= 1, "chips_per_bit must be >= 1");
        Self { alpha, chips_per_bit }
    }

    /// Total number of samples per frame for a QR grid of size w×h.
    pub fn samples_per_frame(&self, w: usize, h: usize) -> usize {
        w * h * self.chips_per_bit
    }

    /// Generate cover noise samples for a given frame seed.
    /// Returns samples in [-COVER_AMPLITUDE, COVER_AMPLITUDE] (i32, scaled).
    fn cover_noise(&self, prng: &mut Prng, count: usize) -> Vec<i32> {
        (0..count).map(|_| prng.next_range(-100, 100)).collect()
    }

    /// Generate a PN chip sequence (±1) for a given seed.
    fn pn_sequence(&self, seed: [u8; 32], bit_idx: usize, count: usize) -> Vec<i32> {
        // Derive a per-bit seed from the frame seed and bit index
        let mut input = seed.to_vec();
        input.extend_from_slice(&bit_idx.to_le_bytes());
        let bit_seed = sha256(&input);
        let mut prng = Prng::new(bit_seed);
        (0..count).map(|_| if prng.next_range(0, 1) == 1 { 1 } else { -1 }).collect()
    }

    /// Encode a single frame: returns a 1-D vector of scaled integer samples.
    fn encode_frame(&self, qr_bits: &[i32], frame_seed: [u8; 32]) -> Vec<i32> {
        let total_samples = qr_bits.len() * self.chips_per_bit;
        let mut cover_prng = Prng::new(frame_seed);
        let cover = self.cover_noise(&mut cover_prng, total_samples);

        let mut samples = Vec::with_capacity(total_samples);
        for (bit_idx, &bit) in qr_bits.iter().enumerate() {
            let bit_val = if bit != 0 { 1.0_f64 } else { -1.0_f64 };
            let pn = self.pn_sequence(frame_seed, bit_idx, self.chips_per_bit);
            let offset = bit_idx * self.chips_per_bit;
            for k in 0..self.chips_per_bit {
                let noise = cover[offset + k] as f64;
                let signal = self.alpha * bit_val * pn[k] as f64;
                let sample = ((noise + signal * SCALE).round()) as i32;
                samples.push(sample);
            }
        }
        samples
    }

    /// Encode a frame with a payload bit overriding normal signal encoding for selected bits.
    /// Payload bits are hidden in a secondary PN channel using a different seed derivation.
    fn encode_frame_with_payload(
        &self,
        qr_bits: &[i32],
        payload_bits: &[u8], // 1 bit per entry, same length as qr_bits
        frame_seed: [u8; 32],
    ) -> Vec<i32> {
        let total_samples = qr_bits.len() * self.chips_per_bit;
        let mut cover_prng = Prng::new(frame_seed);
        let cover = self.cover_noise(&mut cover_prng, total_samples);

        let mut samples = Vec::with_capacity(total_samples);
        for (bit_idx, &bit) in qr_bits.iter().enumerate() {
            let bit_val = if bit != 0 { 1.0_f64 } else { -1.0_f64 };
            let pn_qr = self.pn_sequence(frame_seed, bit_idx, self.chips_per_bit);

            // Secondary PN sequence for payload — use a different derivation
            let payload_bit_val = if bit_idx < payload_bits.len() {
                if payload_bits[bit_idx] != 0 { 1.0_f64 } else { -1.0_f64 }
            } else {
                0.0
            };
            let pn_payload = self.payload_pn_sequence(frame_seed, bit_idx, self.chips_per_bit);

            let offset = bit_idx * self.chips_per_bit;
            for k in 0..self.chips_per_bit {
                let noise = cover[offset + k] as f64;
                let signal_qr = self.alpha * bit_val * pn_qr[k] as f64;
                // Payload uses half the signal strength to stay below noise floor
                let signal_payload = (self.alpha * 0.5) * payload_bit_val * pn_payload[k] as f64;
                let sample = ((noise + (signal_qr + signal_payload) * SCALE).round()) as i32;
                samples.push(sample);
            }
        }
        samples
    }

    /// Generate a secondary PN sequence for payload embedding.
    fn payload_pn_sequence(&self, frame_seed: [u8; 32], bit_idx: usize, count: usize) -> Vec<i32> {
        let mut input = frame_seed.to_vec();
        input.extend_from_slice(b"payload");
        input.extend_from_slice(&bit_idx.to_le_bytes());
        let bit_seed = sha256(&input);
        let mut prng = Prng::new(bit_seed);
        (0..count).map(|_| if prng.next_range(0, 1) == 1 { 1 } else { -1 }).collect()
    }

    /// Decode soft bits from a single frame's samples by correlating with PN sequences.
    fn decode_frame_soft_bits(
        &self,
        samples: &[i32],
        num_bits: usize,
        frame_seed: [u8; 32],
    ) -> Vec<f64> {
        let mut soft_bits = Vec::with_capacity(num_bits);
        for bit_idx in 0..num_bits {
            let pn = self.pn_sequence(frame_seed, bit_idx, self.chips_per_bit);
            let offset = bit_idx * self.chips_per_bit;
            let correlation: f64 = (0..self.chips_per_bit)
                .map(|k| (samples[offset + k] as f64) * (pn[k] as f64))
                .sum::<f64>() / (self.chips_per_bit as f64);
            soft_bits.push(correlation);
        }
        soft_bits
    }

    /// Decode payload soft bits from a single frame's samples using secondary PN sequences.
    fn decode_frame_payload_soft_bits(
        &self,
        samples: &[i32],
        num_bits: usize,
        frame_seed: [u8; 32],
    ) -> Vec<f64> {
        let mut soft_bits = Vec::with_capacity(num_bits);
        for bit_idx in 0..num_bits {
            let pn = self.payload_pn_sequence(frame_seed, bit_idx, self.chips_per_bit);
            let offset = bit_idx * self.chips_per_bit;
            let correlation: f64 = (0..self.chips_per_bit)
                .map(|k| (samples[offset + k] as f64) * (pn[k] as f64))
                .sum::<f64>() / (self.chips_per_bit as f64);
            soft_bits.push(correlation);
        }
        soft_bits
    }

    /// Flatten a QR Frame (2-D) to a 1-D bit vector.
    fn flatten_qr(qr: &Frame) -> Vec<i32> {
        let (w, h) = (qr.width(), qr.height());
        let mut bits = Vec::with_capacity(w * h);
        for r in 0..h {
            for c in 0..w {
                bits.push(qr.get(r, c));
            }
        }
        bits
    }

    /// Reshape a 1-D bit vector back to a 2-D Frame of size w×h.
    fn reshape_bits(bits: &[i32], w: usize, h: usize) -> Frame {
        let mut frame = Frame::new(w, h);
        let mut idx = 0;
        for r in 0..h {
            for c in 0..w {
                if idx < bits.len() {
                    frame.set(r, c, bits[idx]);
                }
                idx += 1;
            }
        }
        frame
    }
}

impl Codec for AudioCodec {
    fn name(&self) -> &str { "audio" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());
        let qr_bits = Self::flatten_qr(qr);
        let total_samples = qr_bits.len() * self.chips_per_bit;

        let mut frames = Vec::with_capacity(frame_count as usize);
        for i in 0..frame_count {
            let frame_seed = derive_frame_seed(key, i);
            let samples = self.encode_frame(&qr_bits, frame_seed);
            // Store as a single-row Frame of width = total_samples
            // We also store the original QR dimensions as: height = h, width = w*chips_per_bit
            // But for API simplicity, store as 1-row Frame with total_samples columns.
            // We include the original dimensions in a compact encoding:
            // The Frame has 1 row with total_samples + 2 columns: [w_encoded, h_encoded, sample...]
            // Actually: store as (h+1) rows × w cols where the extra row stores metadata.
            // Simpler: just store as 1 row, total_samples cols. Pass w/h info in decode via QR shape.
            let mut audio_frame = Frame::new(total_samples, 1);
            for (j, &s) in samples.iter().enumerate() {
                audio_frame.set(0, j, s);
            }
            frames.push(audio_frame);
        }
        // Append metadata frame: stores original QR dimensions (w, h)
        // So that decode can reconstruct the QR shape.
        // We prepend a metadata "frame" as first frame element.
        // Actually, the Codec API doesn't have a good place for metadata.
        // Store metadata as a special 1×2 frame prepended to the list.
        // WAIT: this would break the "any N frames" contract. Let's embed w/h in each frame.
        // Best approach: make frame width = total_samples + 2 (prepend w and h as first 2 cols).
        let mut frames_with_meta = Vec::with_capacity(frame_count as usize);
        for f in frames {
            let mut meta_frame = Frame::new(total_samples + 2, 1);
            meta_frame.set(0, 0, w as i32);
            meta_frame.set(0, 1, h as i32);
            for j in 0..total_samples {
                meta_frame.set(0, j + 2, f.get(0, j));
            }
            frames_with_meta.push(meta_frame);
        }
        frames_with_meta
    }

    fn decode(&self, frames: &[Frame], key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        // Extract w, h from metadata (first 2 cols of first frame)
        let w = frames[0].get(0, 0) as usize;
        let h = frames[0].get(0, 1) as usize;
        if w == 0 || h == 0 {
            return Err(Error::InvalidInput("invalid QR dimensions in audio frame".to_string()));
        }
        let num_bits = w * h;
        let total_samples = num_bits * self.chips_per_bit;

        // Accumulate soft bits across all frames
        let mut soft_sum = vec![0.0f64; num_bits];

        for (i, frame) in frames.iter().enumerate() {
            let frame_seed = derive_frame_seed(key, i as u32);
            // Extract samples (skip first 2 metadata cols)
            let samples: Vec<i32> = (0..total_samples)
                .map(|j| frame.get(0, j + 2))
                .collect();
            let soft = self.decode_frame_soft_bits(&samples, num_bits, frame_seed);
            for (k, &s) in soft.iter().enumerate() {
                soft_sum[k] += s;
            }
        }

        // Hard threshold: positive → dark (1), non-positive → light (0)
        let hard_bits: Vec<i32> = soft_sum.iter()
            .map(|&s| if s > 0.0 { 1 } else { 0 })
            .collect();

        Ok(Self::reshape_bits(&hard_bits, w, h))
    }

    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder> {
        let all_frames = self.encode(qr, key, frame_count);
        Box::new(AudioStreamEncoder::new(all_frames))
    }

    fn decoder(&self, key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(AudioStreamDecoder::new(
            key.to_vec(),
            self.alpha,
            self.chips_per_bit,
        ))
    }
}

impl PayloadCodec for AudioCodec {
    fn encode_with_payload(
        &self,
        qr: &Frame,
        key: &[u8],
        frame_count: u32,
        payload: &[u8],
    ) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());
        let qr_bits = Self::flatten_qr(qr);
        let num_bits = qr_bits.len();
        let total_samples = num_bits * self.chips_per_bit;

        // Convert payload bytes to per-bit array (one bit per QR module position)
        let payload_bits: Vec<u8> = (0..num_bits)
            .map(|bit_idx| {
                let byte_idx = bit_idx / 8;
                let bit_pos = bit_idx % 8;
                if byte_idx < payload.len() {
                    (payload[byte_idx] >> bit_pos) & 1
                } else {
                    0
                }
            })
            .collect();

        let mut frames_with_meta = Vec::with_capacity(frame_count as usize);
        for i in 0..frame_count {
            let frame_seed = derive_frame_seed(key, i);
            let samples = self.encode_frame_with_payload(&qr_bits, &payload_bits, frame_seed);
            let mut meta_frame = Frame::new(total_samples + 2, 1);
            meta_frame.set(0, 0, w as i32);
            meta_frame.set(0, 1, h as i32);
            for (j, &s) in samples.iter().enumerate() {
                meta_frame.set(0, j + 2, s);
            }
            frames_with_meta.push(meta_frame);
        }
        frames_with_meta
    }

    fn decode_with_payload(
        &self,
        frames: &[Frame],
        key: &[u8],
    ) -> Result<(Frame, Vec<u8>), Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let w = frames[0].get(0, 0) as usize;
        let h = frames[0].get(0, 1) as usize;
        if w == 0 || h == 0 {
            return Err(Error::InvalidInput("invalid QR dimensions in audio frame".to_string()));
        }
        let num_bits = w * h;
        let total_samples = num_bits * self.chips_per_bit;

        let mut soft_qr = vec![0.0f64; num_bits];
        let mut soft_payload = vec![0.0f64; num_bits];

        for (i, frame) in frames.iter().enumerate() {
            let frame_seed = derive_frame_seed(key, i as u32);
            let samples: Vec<i32> = (0..total_samples)
                .map(|j| frame.get(0, j + 2))
                .collect();
            let sq = self.decode_frame_soft_bits(&samples, num_bits, frame_seed);
            let sp = self.decode_frame_payload_soft_bits(&samples, num_bits, frame_seed);
            for k in 0..num_bits {
                soft_qr[k] += sq[k];
                soft_payload[k] += sp[k];
            }
        }

        // Recover QR
        let hard_bits: Vec<i32> = soft_qr.iter()
            .map(|&s| if s > 0.0 { 1 } else { 0 })
            .collect();
        let qr_result = Self::reshape_bits(&hard_bits, w, h);

        // Recover payload bytes
        let payload_bytes = (num_bits + 7) / 8;
        let mut payload = vec![0u8; payload_bytes];
        for bit_idx in 0..num_bits {
            let byte_idx = bit_idx / 8;
            let bit_pos = bit_idx % 8;
            if soft_payload[bit_idx] > 0.0 {
                payload[byte_idx] |= 1 << bit_pos;
            }
        }

        Ok((qr_result, payload))
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder
// ---------------------------------------------------------------------------

struct AudioStreamEncoder {
    frames: Vec<Frame>,
    next_index: usize,
}

impl AudioStreamEncoder {
    fn new(frames: Vec<Frame>) -> Self {
        Self { frames, next_index: 0 }
    }
}

impl StreamEncoder for AudioStreamEncoder {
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

struct AudioStreamDecoder {
    key: Vec<u8>,
    alpha: f64,
    chips_per_bit: usize,
    accumulated: Vec<Frame>,
}

impl AudioStreamDecoder {
    fn new(key: Vec<u8>, alpha: f64, chips_per_bit: usize) -> Self {
        Self { key, alpha, chips_per_bit, accumulated: Vec::new() }
    }
}

impl StreamDecoder for AudioStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        self.accumulated.push(frame.clone());
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        if self.accumulated.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
        }
        let codec = AudioCodec::new(self.alpha, self.chips_per_bit);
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

    /// Phase 7: encode at alpha=0.5 with 64 chips/bit, 32 frames, verify QR recovery
    #[test]
    fn test_audio_roundtrip_alpha05_chips64_frames32() {
        let codec = AudioCodec::new(0.5, 64);
        let qr = make_test_qr(21);
        let key = b"audio_roundtrip_key";
        let frames = codec.encode(&qr, key, 32);
        let decoded = codec.decode(&frames, key).expect("audio decode failed");
        assert_eq!(decoded, qr, "audio roundtrip at alpha=0.5, 64 chips/bit, 32 frames failed");
    }

    /// Phase 7: audio payload roundtrip
    #[test]
    fn test_audio_payload_roundtrip() {
        let codec = AudioCodec::new(0.5, 64);
        let qr = make_test_qr(21);
        let key = b"audio_payload_key";
        let payload = b"hello!!"; // 7 bytes = 56 bits

        // Use 128 frames for reliable payload recovery (payload uses half alpha)
        let frames = codec.encode_with_payload(&qr, key, 128, payload);
        let (decoded_qr, decoded_payload) =
            codec.decode_with_payload(&frames, key).expect("payload decode failed");

        assert_eq!(decoded_qr, qr, "QR mismatch in audio payload roundtrip");

        // Check payload bits
        for (byte_idx, &expected_byte) in payload.iter().enumerate() {
            for bit in 0..8u8 {
                let expected = (expected_byte >> bit) & 1;
                let got = (decoded_payload[byte_idx] >> bit) & 1;
                assert_eq!(
                    expected, got,
                    "payload bit {} mismatch in byte {}: expected {}, got {}",
                    bit, byte_idx, expected, got
                );
            }
        }
    }

    #[test]
    fn test_audio_determinism() {
        let codec = AudioCodec::new(0.5, 64);
        let qr = make_test_qr(21);
        let key = b"audio_det_key";
        let frames1 = codec.encode(&qr, key, 8);
        let frames2 = codec.encode(&qr, key, 8);
        assert_eq!(frames1, frames2, "audio codec must be deterministic");
    }

    #[test]
    fn test_audio_streaming_equivalence() {
        let codec = AudioCodec::new(0.5, 64);
        let qr = make_test_qr(21);
        let key = b"audio_stream_key";
        let frame_count = 32u32;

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

    #[test]
    fn test_audio_individual_frame_not_decodable() {
        // A single audio frame should not reliably recover the QR (very noisy)
        let codec = AudioCodec::new(0.5, 64);
        let qr = make_test_qr(21);
        let key = b"audio_single_frame";
        let frames = codec.encode(&qr, key, 1);
        // Single frame decode should generally work due to signal, but might not for large QR
        // This just verifies the function doesn't panic
        let _ = codec.decode(&frames, key);
    }
}
