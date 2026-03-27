use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::Error;

pub struct XorCodec;

impl Codec for XorCodec {
    fn name(&self) -> &str { "xor" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        assert!(frame_count >= 2, "XOR codec needs at least 2 frames");
        let (w, h) = (qr.width(), qr.height());
        let mut frames = Vec::with_capacity(frame_count as usize);
        let mut xor_acc = Frame::new(w, h); // running XOR of all noise frames

        // Generate N-1 random frames
        for i in 0..(frame_count - 1) {
            let seed = derive_frame_seed(key, i);
            let mut prng = Prng::new(seed);
            let mut frame = Frame::new(w, h);
            for r in 0..h {
                for c in 0..w {
                    let val = prng.next_range(0, 1);
                    frame.set(r, c, val);
                    xor_acc.set(r, c, xor_acc.get(r, c) ^ val);
                }
            }
            frames.push(frame);
        }

        // Final frame: QR XOR accumulated noise
        let mut final_frame = Frame::new(w, h);
        for r in 0..h {
            for c in 0..w {
                final_frame.set(r, c, qr.get(r, c) ^ xor_acc.get(r, c));
            }
        }
        frames.push(final_frame);
        frames
    }

    fn decode(&self, frames: &[Frame], _key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 2, got: 0 });
        }
        let (w, h) = (frames[0].width(), frames[0].height());
        let mut result = Frame::new(w, h);
        for frame in frames {
            if frame.width() != w || frame.height() != h {
                return Err(Error::FrameDimensionMismatch);
            }
            for r in 0..h {
                for c in 0..w {
                    result.set(r, c, result.get(r, c) ^ frame.get(r, c));
                }
            }
        }
        Ok(result)
    }

    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder> {
        Box::new(XorStreamEncoder::new(qr.clone(), key.to_vec(), frame_count))
    }

    fn decoder(&self, _key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(XorStreamDecoder::new())
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder
// ---------------------------------------------------------------------------

struct XorStreamEncoder {
    qr: Frame,
    key: Vec<u8>,
    frame_count: u32,
    /// Index of the next frame to emit (0-based).
    next_index: u32,
    /// Running XOR accumulator of all noise frames emitted so far.
    xor_acc: Frame,
}

impl XorStreamEncoder {
    fn new(qr: Frame, key: Vec<u8>, frame_count: u32) -> Self {
        assert!(frame_count >= 2, "XOR codec needs at least 2 frames");
        let (w, h) = (qr.width(), qr.height());
        Self {
            qr,
            key,
            frame_count,
            next_index: 0,
            xor_acc: Frame::new(w, h),
        }
    }
}

impl StreamEncoder for XorStreamEncoder {
    fn next_frame(&mut self) -> Option<Frame> {
        if self.next_index >= self.frame_count {
            return None;
        }

        let i = self.next_index;
        self.next_index += 1;

        let (w, h) = (self.qr.width(), self.qr.height());

        if i < self.frame_count - 1 {
            // Noise frame
            let seed = derive_frame_seed(&self.key, i);
            let mut prng = Prng::new(seed);
            let mut frame = Frame::new(w, h);
            for r in 0..h {
                for c in 0..w {
                    let val = prng.next_range(0, 1);
                    frame.set(r, c, val);
                    self.xor_acc.set(r, c, self.xor_acc.get(r, c) ^ val);
                }
            }
            Some(frame)
        } else {
            // Final frame: QR XOR accumulated noise
            let mut final_frame = Frame::new(w, h);
            for r in 0..h {
                for c in 0..w {
                    final_frame.set(r, c, self.qr.get(r, c) ^ self.xor_acc.get(r, c));
                }
            }
            Some(final_frame)
        }
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder
// ---------------------------------------------------------------------------

struct XorStreamDecoder {
    /// Running XOR of all frames pushed so far.
    acc: Option<Frame>,
}

impl XorStreamDecoder {
    fn new() -> Self {
        Self { acc: None }
    }
}

impl StreamDecoder for XorStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        match &mut self.acc {
            None => {
                self.acc = Some(frame.clone());
            }
            Some(acc) => {
                let (w, h) = (acc.width(), acc.height());
                for r in 0..h {
                    for c in 0..w {
                        acc.set(r, c, acc.get(r, c) ^ frame.get(r, c));
                    }
                }
            }
        }
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        match &self.acc {
            Some(acc) => Ok(acc.clone()),
            None => Err(Error::InsufficientFrames { need: 2, got: 0 }),
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;

    /// Build a simple deterministic QR-like frame for testing.
    fn make_test_qr(size: usize) -> Frame {
        let mut qr = Frame::new(size, size);
        for r in 0..size {
            for c in 0..size {
                // Checkerboard pattern so roughly half are dark.
                qr.set(r, c, ((r + c) % 2) as i32);
            }
        }
        qr
    }

    #[test]
    fn test_xor_roundtrip() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"test_key_phase5";
        let frame_count = 5u32;

        let frames = codec.encode(&qr, key, frame_count);
        assert_eq!(frames.len(), frame_count as usize);

        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr, "decoded QR must match original");
    }

    #[test]
    fn test_individual_frames_distribution() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"distribution_key";
        let frames = codec.encode(&qr, key, 5);

        // Check the first N-1 noise frames (not the final composite frame).
        for (idx, frame) in frames[..4].iter().enumerate() {
            let total = (frame.width() * frame.height()) as f64;
            let ones: f64 = (0..frame.height())
                .flat_map(|r| (0..frame.width()).map(move |c| (r, c)))
                .filter(|&(r, c)| frame.get(r, c) == 1)
                .count() as f64;
            let ratio = ones / total;
            // Should be close to 0.5; allow generous tolerance.
            assert!(
                ratio > 0.3 && ratio < 0.7,
                "frame {} has ratio {} far from 0.5",
                idx,
                ratio
            );
        }
    }

    #[test]
    fn test_determinism() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"determinism_key";
        let frame_count = 4u32;

        let frames1 = codec.encode(&qr, key, frame_count);
        let frames2 = codec.encode(&qr, key, frame_count);

        assert_eq!(frames1, frames2, "same key+count must produce identical frames");
    }

    #[test]
    fn test_streaming_encode_matches_batch() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"stream_key";
        let frame_count = 5u32;

        let batch_frames = codec.encode(&qr, key, frame_count);

        let mut encoder = codec.encoder(&qr, key, frame_count);
        let mut stream_frames = Vec::new();
        while let Some(f) = encoder.next_frame() {
            stream_frames.push(f);
        }

        assert_eq!(batch_frames, stream_frames, "streaming encode must match batch encode");
    }

    #[test]
    fn test_streaming_decode_matches_batch() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"stream_decode_key";
        let frame_count = 5u32;

        let frames = codec.encode(&qr, key, frame_count);

        // Batch decode
        let batch_result = codec.decode(&frames, key).expect("batch decode failed");

        // Streaming decode
        let mut decoder = codec.decoder(key);
        for f in &frames {
            decoder.push_frame(f);
        }
        let stream_result = decoder.try_decode().expect("streaming decode failed");

        assert_eq!(batch_result, stream_result, "streaming decode must match batch decode");
        assert_eq!(stream_result, qr);
    }

    #[test]
    fn test_wrong_frame_count_does_not_recover_qr() {
        let codec = XorCodec;
        let qr = make_test_qr(21);
        let key = b"wrong_count_key";
        let frame_count = 5u32;

        let frames = codec.encode(&qr, key, frame_count);

        // Decode with only 4 of the 5 frames — should NOT recover the original QR.
        let partial = &frames[..4];
        let partial_decoded = codec.decode(partial, key).expect("partial decode should not error");
        assert_ne!(partial_decoded, qr, "partial frames should NOT recover the original QR");
    }

    #[test]
    fn test_codec_by_name_xor() {
        let codec = crate::codec::codec_by_name("xor")
            .expect("codec_by_name(\"xor\") must return Some");
        assert_eq!(codec.name(), "xor");

        // Basic sanity: can encode and decode.
        let qr = make_test_qr(21);
        let key = b"registry_key";
        let frames = codec.encode(&qr, key, 3);
        let decoded = codec.decode(&frames, key).expect("decode via registry failed");
        assert_eq!(decoded, qr);
    }
}
