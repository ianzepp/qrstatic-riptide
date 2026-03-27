pub mod xor;
pub mod accumulator;
pub mod biased;
pub mod multilayer;
pub mod windowed;
pub mod audio;

use crate::frame::Frame;
use crate::Error;

/// Common interface for all steganographic codecs.
pub trait Codec {
    /// Short unique name for this codec (e.g., "xor", "accumulator").
    fn name(&self) -> &str;

    /// Generate all frames that encode the given QR grid.
    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame>;

    /// Decode a QR grid from accumulated frames.
    fn decode(&self, frames: &[Frame], key: &[u8]) -> Result<Frame, Error>;

    /// Create a streaming encoder.
    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder>;

    /// Create a streaming decoder.
    fn decoder(&self, key: &[u8]) -> Box<dyn StreamDecoder>;
}

/// Streaming frame encoder — produces frames one at a time.
pub trait StreamEncoder {
    /// Generate the next frame. Returns None when all frames have been produced.
    fn next_frame(&mut self) -> Option<Frame>;
}

/// Streaming frame decoder — accumulates frames and attempts decoding.
pub trait StreamDecoder {
    /// Feed a frame into the accumulator.
    fn push_frame(&mut self, frame: &Frame);

    /// Attempt to decode the current accumulated state.
    fn try_decode(&self) -> Result<Frame, Error>;
}

/// Extended codec trait for codecs that support hiding additional binary payloads.
pub trait PayloadCodec: Codec {
    fn encode_with_payload(&self, qr: &Frame, key: &[u8], frame_count: u32, payload: &[u8]) -> Vec<Frame>;
    fn decode_with_payload(&self, frames: &[Frame], key: &[u8]) -> Result<(Frame, Vec<u8>), Error>;
}

/// Look up a codec by name.
pub fn codec_by_name(name: &str) -> Option<Box<dyn Codec>> {
    match name {
        "xor" => Some(Box::new(xor::XorCodec)),
        "accumulator" => Some(Box::new(accumulator::AccumulatorCodec)),
        "biased" => Some(Box::new(biased::BiasedCodec::new(0.1))),
        "windowed" => Some(Box::new(windowed::WindowedCodec)),
        "multilayer" => Some(Box::new(multilayer::MultilayerCodec::new(2))),
        "audio" => Some(Box::new(audio::AudioCodec::new(0.5, 64))),
        _ => None,
    }
}
