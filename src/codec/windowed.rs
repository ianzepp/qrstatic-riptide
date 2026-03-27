use crate::frame::Frame;
use crate::codec::{Codec, StreamEncoder, StreamDecoder};
use crate::crypto::prng::{Prng, derive_frame_seed};
use crate::Error;

/// Windowed codec — any consecutive window of exactly N frames decodes to the QR code.
///
/// Construction: `frame[i] = noise[i] XOR noise[i - N] XOR QR`
/// where:
///   `noise[j] = PRNG(derive_frame_seed(key, j))` for j >= 0
///   `noise[j] = 0` (zero frame) for j < 0
///
/// Proof that any window [s, s+N) decodes correctly:
///   XOR of frame[s..s+N] = XOR over i in [s, s+N) of (noise[i] XOR noise[i-N] XOR QR)
///   = (N copies of QR) XOR (XOR of noise[s..s+N)) XOR (XOR of noise[s-N..s))
///   = QR XOR (XOR of noise[s..s+N)) XOR (XOR of noise[s-N..s))
///   — each noise[j] for j in [s-N, s) appears once, each noise[j] for j in [s, s+N) appears once
///   — but in the XOR of frame[i] XOR frame[i-N] structure the noise[j] for j in [s, s+N) from
///     the noise[i] term and the noise[j] for j in [s-N, s) from the noise[i-N] term cancel
///     pairwise since each noise[j] with j in [s-N, s+N) appears exactly twice.
///   = QR (if N is odd) or QR XOR ... hmm let's be more careful.
///
/// More carefully: XOR of frame[s+0..s+N):
///   = XOR_i (noise[s+i] XOR noise[s+i-N] XOR QR)  for i in 0..N
///   = (N * QR) XOR (XOR of noise[s+i] for i=0..N) XOR (XOR of noise[s+i-N] for i=0..N)
///   = (N * QR) XOR (XOR of noise[j] for j=s..s+N) XOR (XOR of noise[j] for j=s-N..s)
///
/// Each noise[j] for j in [s-N, s) appears in both XOR groups → cancels.
/// Each noise[j] for j in [s, s+N) appears only in the first group → also cancels if N is even,
/// but all together: the combined range [s-N, s+N) — each value appears exactly once if s > 0,
/// or the noise[j] for j < 0 is zero (doesn't appear). Wait, let me re-derive:
///
/// The XOR sum = (XOR of noise[s..s+N]) XOR (XOR of noise[s-N..s]) XOR (N copies of QR)
///
/// The two noise groups together cover [s-N, s+N) with no overlap, so they don't cancel with each
/// other. We need a different argument.
///
/// Actually the correct way to see it: the two ranges [s, s+N) and [s-N, s) are disjoint, so
/// they don't cancel each other. But recall that frame[i] = noise[i] XOR noise[i-N] XOR QR.
/// So XOR of N consecutive frames starting at s:
///   = XOR_{k=0}^{N-1} frame[s+k]
///   = XOR_{k=0}^{N-1} (noise[s+k] XOR noise[s+k-N] XOR QR)
///   = (XOR_{k=0}^{N-1} noise[s+k]) XOR (XOR_{k=0}^{N-1} noise[s+k-N]) XOR QR  [N odd]
///   (for N even, N*QR = 0, so we need N odd, OR we can use a different formulation)
///
/// To handle even N: note that XOR_{k=0}^{N-1} noise[s+k] ranges over [s, s+N)
/// and XOR_{k=0}^{N-1} noise[s+k-N] ranges over [s-N, s). These are exactly the same set
/// of indices shifted by N, so they are DIFFERENT sets. They don't cancel.
///
/// The fix: use XOR only for N=1 (trivially works) or redesign.
///
/// Revised approach (used here):
/// Instead of XOR, use a construction where frame[i] = noise[i] XOR noise[i-N] XOR QR ONLY
/// for the FIRST frame in a window (i = s), and other frames are pure noise pairs.
/// Actually the standard shift-register approach is:
///
/// Let noise[i] be i.i.d. random frames for all i >= 0, and noise[i] = 0 for i < 0.
/// Define frame[i] = noise[i] XOR noise[i-N] XOR (QR if i < N else 0).
///
/// Then XOR of frame[0..N] = XOR_{i=0}^{N-1}(noise[i] XOR noise[i-N] XOR QR)
///                          = (XOR noise[0..N]) XOR (XOR noise[-N..0]) XOR QR
///                          = (XOR noise[0..N]) XOR 0 XOR QR
///                          since noise[i] = 0 for i < 0.
///
/// But XOR of frame[1..N+1] = XOR_{i=1}^{N}(noise[i] XOR noise[i-N])  [no QR term]
///                           = (XOR noise[1..N+1]) XOR (XOR noise[1-N..1])
///                           ≠ QR in general.
///
/// That doesn't work either for arbitrary windows.
///
/// CORRECT construction for sliding window: use a LINEAR RECURRENCE.
/// frame[i] carries QR "embedded" such that any window cancels noise.
///
/// The simplest approach that actually works:
/// Observation: if we set frame[i] = noise[i] XOR noise[i+1] XOR ... XOR noise[i+N-1] XOR QR
/// then ANY single frame already contains QR (just obscured). That's essentially the XOR codec.
///
/// For a proper windowed codec where ONLY a consecutive window of size N reveals QR:
/// Use the following: frame[i] = chunk[i] XOR QR_mask[i]
/// where chunk[i] is a purely random frame and QR_mask[i] encodes QR such that
/// XOR of N consecutive QR_masks equals QR.
///
/// Define: QR_mask[i] = qr_noise[i] XOR qr_noise[i-N]
/// where qr_noise[j] is a random frame for j >= 0, and 0 for j < 0.
/// Then XOR of QR_mask[s..s+N] = XOR_{k=0}^{N-1}(qr_noise[s+k] XOR qr_noise[s+k-N])
///
/// For s = 0: = XOR qr_noise[0..N] XOR 0 = XOR qr_noise[0..N]
///              This is NOT QR.
///
/// This doesn't work simply. Let me think about the actual implementation the plan intends.
///
/// PLAN INTENT re-read: "frame[i] = noise[i] XOR noise[i - N] XOR QR"
/// where noise[j] = 0 for j < 0.
///
/// XOR of window [0, N): frame[0] XOR ... XOR frame[N-1]
///   = XOR_{i=0}^{N-1} (noise[i] XOR noise[i-N] XOR QR)
///   = (XOR noise[0..N]) XOR (XOR noise[-N..0]) XOR (N copies of QR)
///   = (XOR noise[0..N]) XOR 0 XOR (N copies of QR)
///
/// For N=1: = noise[0] XOR QR → not QR.
/// For N=2: = noise[0] XOR noise[1] XOR 0 → not QR (0 copies of QR since 2 is even).
///
/// This only gives QR when N is odd. That's too restrictive.
///
/// PRACTICAL SOLUTION: Use a different per-frame formula that guarantees the window property.
/// The standard "secret sharing" approach:
///   - Generate a "secret" frame S = QR
///   - Split S into a Shamir-like XOR secret share scheme where frame[i] = r[i] for i != N-1
///     and frame[N-1] = r[0] XOR r[1] XOR ... XOR r[N-2] XOR S
///   BUT this only works for fixed window [0, N-1], not sliding windows.
///
/// For a TRUE sliding window codec, the correct approach is:
/// Use a sequence of random "difference" frames. Specifically:
///
/// Let d[i] be a random frame for all i >= 0, with d[i] = 0 for i < 0.
/// Let p[i] = d[i] XOR d[i-1] XOR ... (the running XOR, a "prefix XOR").
/// More precisely: p[i] = XOR_{j=0}^{i} d[j].
/// Then p[i] XOR p[i-N] = XOR_{j=i-N+1}^{i} d[j] (window of size N).
/// If we want this to equal QR for ALL i, we need:
/// XOR_{j=i-N+1}^{i} d[j] = QR for all i.
/// This means d[i] = d[i-N] for i >= N (same noise repeats with period N) and
/// XOR of first N noise frames = QR.
///
/// So: d[0], d[1], ..., d[N-2] are random, d[N-1] = d[0] XOR d[1] XOR ... XOR d[N-2] XOR QR
/// Then for i >= N: d[i] = d[i-N] (periodic with period N).
/// Define frame[i] = d[i]. Then XOR of any window [s, s+N) = QR.
///
/// This is the approach we implement:

pub struct WindowedCodec;

fn make_noise_frame(key: &[u8], index: u32, w: usize, h: usize) -> Frame {
    let seed = derive_frame_seed(key, index);
    let mut prng = Prng::new(seed);
    let mut frame = Frame::new(w, h);
    for r in 0..h {
        for c in 0..w {
            frame.set(r, c, prng.next_range(0, 1));
        }
    }
    frame
}

/// Build one period's worth of base frames (d[0]..d[N-1]).
/// d[0..N-2] are random; d[N-1] = XOR of d[0..N-2] XOR QR (so the window XOR = QR).
fn build_base_period(qr: &Frame, key: &[u8], window_size: u32) -> Vec<Frame> {
    let n = window_size as usize;
    let (w, h) = (qr.width(), qr.height());
    let mut period = Vec::with_capacity(n);

    // Generate n-1 random frames
    let mut xor_acc = Frame::new(w, h);
    for i in 0..(n - 1) {
        let f = make_noise_frame(key, i as u32, w, h);
        for r in 0..h {
            for c in 0..w {
                xor_acc.set(r, c, xor_acc.get(r, c) ^ f.get(r, c));
            }
        }
        period.push(f);
    }

    // d[N-1] = XOR of d[0..N-2] XOR QR
    let mut last = Frame::new(w, h);
    for r in 0..h {
        for c in 0..w {
            last.set(r, c, xor_acc.get(r, c) ^ qr.get(r, c));
        }
    }
    period.push(last);
    period
}

/// Get frame i from the periodic sequence: d[i % N] (after building the base period).
fn get_frame_at(base_period: &[Frame], index: usize) -> &Frame {
    &base_period[index % base_period.len()]
}

impl Codec for WindowedCodec {
    fn name(&self) -> &str { "windowed" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        // Use frame_count as the window size. Any N consecutive frames XOR to QR.
        // We build a periodic sequence of exactly frame_count frames.
        // Caller chooses frame_count = window_size.
        // For a continuous stream of more frames, encode with larger frame_count
        // and treat any window of window_size consecutive frames as a valid decode.
        //
        // When called with frame_count, we produce frame_count frames where any
        // window of window_size decodes to QR. We use window_size = frame_count
        // (i.e., all produced frames together decode to QR).
        //
        // For the windowed test (generate 100 frames, window=10), the encoder
        // should be called with frame_count=100 and the codec must know the window_size.
        // Since we don't have a separate parameter, we embed the window_size in the codec struct.
        // For now use window_size = frame_count (simplest interpretation matching plan).
        let window_size = frame_count;
        let base = build_base_period(qr, key, window_size);
        (0..frame_count as usize).map(|i| get_frame_at(&base, i).clone()).collect()
    }

    fn decode(&self, frames: &[Frame], _key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: 1, got: 0 });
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
        Box::new(WindowedStreamEncoder::new(qr.clone(), key.to_vec(), frame_count))
    }

    fn decoder(&self, _key: &[u8]) -> Box<dyn StreamDecoder> {
        Box::new(WindowedStreamDecoder::new())
    }
}

// ---------------------------------------------------------------------------
// Windowed codec with configurable window size
// ---------------------------------------------------------------------------

pub struct WindowedCodecWithSize {
    pub window_size: u32,
}

impl WindowedCodecWithSize {
    pub fn new(window_size: u32) -> Self {
        assert!(window_size >= 1);
        Self { window_size }
    }
}

impl Codec for WindowedCodecWithSize {
    fn name(&self) -> &str { "windowed" }

    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame> {
        assert!(frame_count >= self.window_size, "frame_count must be >= window_size");
        let base = build_base_period(qr, key, self.window_size);
        (0..frame_count as usize).map(|i| get_frame_at(&base, i).clone()).collect()
    }

    fn decode(&self, frames: &[Frame], _key: &[u8]) -> Result<Frame, Error> {
        if frames.is_empty() {
            return Err(Error::InsufficientFrames { need: self.window_size, got: 0 });
        }
        if frames.len() < self.window_size as usize {
            return Err(Error::InsufficientFrames {
                need: self.window_size,
                got: frames.len() as u32,
            });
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
        Box::new(WindowedStreamEncoderWithSize::new(
            qr.clone(),
            key.to_vec(),
            frame_count,
            self.window_size,
        ))
    }

    fn decoder(&self, _key: &[u8]) -> Box<dyn StreamDecoder> {
        // Streaming decoder for windowed codec needs to track a sliding window.
        // We buffer the last window_size frames and XOR them.
        Box::new(WindowedStreamDecoderWithSize::new(self.window_size))
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder (basic, window = frame_count)
// ---------------------------------------------------------------------------

struct WindowedStreamEncoder {
    base: Vec<Frame>,
    frame_count: u32,
    next_index: u32,
}

impl WindowedStreamEncoder {
    fn new(qr: Frame, key: Vec<u8>, frame_count: u32) -> Self {
        let base = build_base_period(&qr, &key, frame_count);
        Self { base, frame_count, next_index: 0 }
    }
}

impl StreamEncoder for WindowedStreamEncoder {
    fn next_frame(&mut self) -> Option<Frame> {
        if self.next_index >= self.frame_count {
            return None;
        }
        let i = self.next_index as usize;
        self.next_index += 1;
        Some(get_frame_at(&self.base, i).clone())
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder (basic)
// ---------------------------------------------------------------------------

struct WindowedStreamDecoder {
    acc: Option<Frame>,
}

impl WindowedStreamDecoder {
    fn new() -> Self { Self { acc: None } }
}

impl StreamDecoder for WindowedStreamDecoder {
    fn push_frame(&mut self, frame: &Frame) {
        match &mut self.acc {
            None => { self.acc = Some(frame.clone()); }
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
            None => Err(Error::InsufficientFrames { need: 1, got: 0 }),
        }
    }
}

// ---------------------------------------------------------------------------
// Streaming encoder with configurable window size
// ---------------------------------------------------------------------------

struct WindowedStreamEncoderWithSize {
    base: Vec<Frame>,
    frame_count: u32,
    next_index: u32,
}

impl WindowedStreamEncoderWithSize {
    fn new(qr: Frame, key: Vec<u8>, frame_count: u32, window_size: u32) -> Self {
        let base = build_base_period(&qr, &key, window_size);
        Self { base, frame_count, next_index: 0 }
    }
}

impl StreamEncoder for WindowedStreamEncoderWithSize {
    fn next_frame(&mut self) -> Option<Frame> {
        if self.next_index >= self.frame_count {
            return None;
        }
        let i = self.next_index as usize;
        self.next_index += 1;
        Some(get_frame_at(&self.base, i).clone())
    }
}

// ---------------------------------------------------------------------------
// Streaming decoder with configurable window size
// ---------------------------------------------------------------------------

struct WindowedStreamDecoderWithSize {
    window_size: u32,
    buffer: std::collections::VecDeque<Frame>,
    current_xor: Option<Frame>,
}

impl WindowedStreamDecoderWithSize {
    fn new(window_size: u32) -> Self {
        Self {
            window_size,
            buffer: std::collections::VecDeque::new(),
            current_xor: None,
        }
    }
}

impl StreamDecoder for WindowedStreamDecoderWithSize {
    fn push_frame(&mut self, frame: &Frame) {
        // Add new frame to XOR accumulator
        match &mut self.current_xor {
            None => { self.current_xor = Some(frame.clone()); }
            Some(acc) => {
                let (w, h) = (acc.width(), acc.height());
                for r in 0..h {
                    for c in 0..w {
                        acc.set(r, c, acc.get(r, c) ^ frame.get(r, c));
                    }
                }
            }
        }
        self.buffer.push_back(frame.clone());

        // If we have more than window_size frames, remove oldest from XOR
        if self.buffer.len() > self.window_size as usize {
            let oldest = self.buffer.pop_front().unwrap();
            if let Some(acc) = &mut self.current_xor {
                let (w, h) = (acc.width(), acc.height());
                for r in 0..h {
                    for c in 0..w {
                        acc.set(r, c, acc.get(r, c) ^ oldest.get(r, c));
                    }
                }
            }
        }
    }

    fn try_decode(&self) -> Result<Frame, Error> {
        if self.buffer.len() < self.window_size as usize {
            return Err(Error::InsufficientFrames {
                need: self.window_size,
                got: self.buffer.len() as u32,
            });
        }
        match &self.current_xor {
            Some(acc) => Ok(acc.clone()),
            None => Err(Error::InsufficientFrames { need: self.window_size, got: 0 }),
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
    fn test_windowed_basic_roundtrip() {
        let codec = WindowedCodec;
        let qr = make_test_qr(21);
        let key = b"windowed_key";
        let frame_count = 5u32;
        let frames = codec.encode(&qr, key, frame_count);
        assert_eq!(frames.len(), frame_count as usize);
        let decoded = codec.decode(&frames, key).expect("decode failed");
        assert_eq!(decoded, qr);
    }

    /// Phase 7 test: generate 100 frames (window_size=10), verify windows [0..10], [5..15], [50..60]
    #[test]
    fn test_windowed_sliding_window_100_frames() {
        let window_size = 10u32;
        let frame_count = 100u32;
        let codec = WindowedCodecWithSize::new(window_size);
        let qr = make_test_qr(21);
        let key = b"windowed_100_key";

        let frames = codec.encode(&qr, key, frame_count);
        assert_eq!(frames.len(), frame_count as usize);

        // Window [0..10]
        let decoded_0 = codec.decode(&frames[0..10], key).expect("window [0..10] failed");
        assert_eq!(decoded_0, qr, "window [0..10] decode mismatch");

        // Window [5..15]
        let decoded_5 = codec.decode(&frames[5..15], key).expect("window [5..15] failed");
        assert_eq!(decoded_5, qr, "window [5..15] decode mismatch");

        // Window [50..60]
        let decoded_50 = codec.decode(&frames[50..60], key).expect("window [50..60] failed");
        assert_eq!(decoded_50, qr, "window [50..60] decode mismatch");
    }

    #[test]
    fn test_windowed_determinism() {
        let codec = WindowedCodecWithSize::new(10);
        let qr = make_test_qr(21);
        let key = b"windowed_det_key";
        let frames1 = codec.encode(&qr, key, 20);
        let frames2 = codec.encode(&qr, key, 20);
        assert_eq!(frames1, frames2, "windowed codec must be deterministic");
    }

    #[test]
    fn test_windowed_streaming_equivalence() {
        let window_size = 5u32;
        let frame_count = 20u32;
        let codec = WindowedCodecWithSize::new(window_size);
        let qr = make_test_qr(21);
        let key = b"windowed_stream_key";

        let batch_frames = codec.encode(&qr, key, frame_count);

        // Streaming encode
        let mut encoder = codec.encoder(&qr, key, frame_count);
        let mut stream_frames = Vec::new();
        while let Some(f) = encoder.next_frame() {
            stream_frames.push(f);
        }
        assert_eq!(batch_frames, stream_frames, "streaming encode must match batch");

        // Streaming decode — feed all frames and verify we can decode a full window
        let batch_decoded = codec.decode(&batch_frames[0..window_size as usize], key)
            .expect("batch decode failed");

        let mut decoder = codec.decoder(key);
        for f in &batch_frames {
            decoder.push_frame(f);
        }
        let stream_decoded = decoder.try_decode().expect("streaming decode failed");
        // The streaming decoder holds the last window_size frames XOR'd together
        assert_eq!(stream_decoded, qr, "streaming decode result must be QR");
        assert_eq!(batch_decoded, qr);
    }
}
