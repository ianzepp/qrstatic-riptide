use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::Error;

/// Biased Bernoulli codec.
///
/// Each pixel is drawn from Bernoulli(0.5 + ε) for dark QR modules and
/// Bernoulli(0.5 - ε) for light modules. After N frames, the accumulated
/// counts separate into two distributions with means (0.5 ± ε)*N. Threshold
/// at N/2 to recover the original QR.
///
/// Statistical guarantee: with N frames the SNR (signal / std-dev) =
///   ε * N / sqrt(N * 0.25) = 2ε√N
/// so ε=0.1, N=500 gives SNR = 2*0.1*22.4 ≈ 4.5 → essentially error-free.
pub struct BiasedCodec {
    pub epsilon: f64,
}

impl BiasedCodec {
    pub fn new(epsilon: f64) -> Self {
        assert!(epsilon > 0.0 && epsilon <= 0.5, "epsilon must be in (0, 0.5]");
        Self { epsilon }
    }
}

impl Codec for BiasedCodec {
    fn name(&self) -> &str { "biased" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        let (w, h) = (qr.width(), qr.height());
        let mut frames = Vec::with_capacity(frame_count as usize);

        for i in 0..frame_count {
            let seed = derive_frame_seed(key, i);
            let mut prng = Prng::new(seed);
            let mut frame = Frame::new(w, h);

            for r in 0..h {
                for c in 0..w {
                    let p = if qr.is_dark(r, c) {
                        0.5 + self.epsilon
                    } else {
                        0.5 - self.epsilon
                    };
                    let sample = if prng.next_f64() < p { 1 } else { 0 };
                    frame.set(r, c, sample);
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
        let n = frames.len() as i64;
        let (w, h) = (frames[0].width(), frames[0].height());
        let mut counts = vec![vec![0i64; w]; h];

        for frame in frames {
            if frame.width() != w || frame.height() != h {
                return Err(Error::FrameDimensionMismatch);
            }
            for r in 0..h {
                for c in 0..w {
                    counts[r][c] += frame.get(r, c) as i64;
                }
            }
        }

        // Threshold at n/2: above → dark (1), below or equal → light (0)
        let threshold = n / 2;
        let mut result = Frame::new(w, h);
        for r in 0..h {
            for c in 0..w {
                result.set(r, c, if counts[r][c] > threshold { 1 } else { 0 });
            }
        }
        Ok(result)
    }

    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder> {
        Box::new(BiasedStreamEncoder::new(
            qr.clone(),
            key.to_vec(),
            frame_count,
            self.epsilon,
        ))
    }

    fn decoder(&self, _key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(BiasedStreamDecoder::new())
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder
// ---------------------------------------------------------------------------

struct BiasedStreamEncoder {
    qr: Frame,
    key: Vec<u8>,
    frame_count: u32,
    next_index: u32,
    epsilon: f64,
}

impl BiasedStreamEncoder {
    fn new(qr: Frame, key: Vec<u8>, frame_count: u32, epsilon: f64) -> Self {
        Self { qr, key, frame_count, next_index: 0, epsilon }
    }
}

impl StreamEncoder for BiasedStreamEncoder {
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
                let p = if self.qr.is_dark(r, c) {
                    0.5 + self.epsilon
                } else {
                    0.5 - self.epsilon
                };
                let sample = if prng.next_f64() < p { 1 } else { 0 };
                frame.set(r, c, sample);
            }
        }
        Some(frame)
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder
// ---------------------------------------------------------------------------

struct BiasedStreamDecoder {
    counts: Option<Vec<Vec<i64>>>,
    frame_count: u32,
}

impl BiasedStreamDecoder {
    fn new() -> Self {
        Self { counts: None, frame_count: 0 }
    }
}

impl StreamDecoder for BiasedStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        self.frame_count += 1;
        let (w, h) = (frame.width(), frame.height());
        match &mut self.counts {
            None => {
                let mut counts = vec![vec![0i64; w]; h];
                for r in 0..h {
                    for c in 0..w {
                        counts[r][c] += frame.get(r, c) as i64;
                    }
                }
                self.counts = Some(counts);
            }
            Some(counts) => {
                for r in 0..h {
                    for c in 0..w {
                        counts[r][c] += frame.get(r, c) as i64;
                    }
                }
            }
        }
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        match &self.counts {
            None => Err(Error::InsufficientFrames { need: 1, got: 0 }),
            Some(counts) => {
                let h = counts.len();
                let w = if h > 0 { counts[0].len() } else { 0 };
                let n = self.frame_count as i64;
                let threshold = n / 2;

                let mut result = Frame::new(w, h);
                for r in 0..h {
                    for c in 0..w {
                        result.set(r, c, if counts[r][c] > threshold { 1 } else { 0 });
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
    fn test_biased_roundtrip_500_frames() {
        let codec = BiasedCodec::new(0.1);
        let qr = make_test_qr(21);
        let key = b"biased_key_500";
        let frames = codec.encode(&qr, key, 500);
        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr, "biased roundtrip at ε=0.1, 500 frames failed");
    }

    #[test]
    fn test_biased_insufficient_frames_mismatches() {
        // With only 10 frames at ε=0.05 the SNR is 2*0.05*sqrt(10) ≈ 0.316 — should fail.
        // We don't expect an Error (thresholding always succeeds), but the result should
        // differ from the original QR with high probability.
        let codec = BiasedCodec::new(0.05);
        let qr = make_test_qr(21);
        let key = b"biased_few_frames";
        let frames = codec.encode(&qr, key, 10);
        let decoded = codec.decode(&frames, key).expect("decode should not error");
        // With SNR ≈ 0.3 the decoded frame should differ from the original.
        // This is probabilistic; with 441 modules a mismatch is nearly certain.
        assert_ne!(
            decoded, qr,
            "10 frames at ε=0.05 should NOT reliably recover the QR"
        );
    }

    #[test]
    fn test_biased_individual_frame_mean_near_half() {
        let codec = BiasedCodec::new(0.1);
        let qr = make_test_qr(21);
        let key = b"biased_mean_key";
        let frames = codec.encode(&qr, key, 4);

        for (idx, frame) in frames.iter().enumerate() {
            let total = (frame.width() * frame.height()) as f64;
            let ones: f64 = (0..frame.height())
                .flat_map(|r| (0..frame.width()).map(move |c| (r, c)))
                .filter(|&(r, c)| frame.get(r, c) == 1)
                .count() as f64;
            let mean = ones / total;
            // Mean should be close to 0.5 (within ε of 0.1)
            assert!(
                mean > 0.35 && mean < 0.65,
                "frame {} mean {} not near 0.5",
                idx,
                mean
            );
        }
    }

    #[test]
    fn test_biased_determinism() {
        let codec = BiasedCodec::new(0.1);
        let qr = make_test_qr(21);
        let key = b"biased_det_key";
        let frames1 = codec.encode(&qr, key, 16);
        let frames2 = codec.encode(&qr, key, 16);
        assert_eq!(frames1, frames2, "biased codec must be deterministic");
    }

    #[test]
    fn test_biased_streaming_equivalence() {
        let codec = BiasedCodec::new(0.1);
        let qr = make_test_qr(21);
        let key = b"biased_stream_key";
        let frame_count = 500u32;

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
