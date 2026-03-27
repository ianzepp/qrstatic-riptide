pub mod qr;
pub mod crypto;
pub mod codec;
pub mod frame;

pub use frame::Frame;
pub use codec::{Codec, StreamEncoder, StreamDecoder, PayloadCodec};

use std::fmt;

/// Unified error type for all qrstatic operations.
#[derive(Debug, Clone)]
pub enum Error {
    /// Payload exceeds QR version capacity
    PayloadTooLarge { max_bytes: usize, got: usize },
    /// Invalid QR version number
    InvalidVersion(u8),
    /// Not enough frames to decode
    InsufficientFrames { need: u32, got: u32 },
    /// Frames have mismatched dimensions
    FrameDimensionMismatch,
    /// Decoding failed (QR or codec)
    DecodeFailed,
    /// General invalid input
    InvalidInput(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::PayloadTooLarge { max_bytes, got } =>
                write!(f, "payload too large: max {} bytes, got {}", max_bytes, got),
            Error::InvalidVersion(v) =>
                write!(f, "invalid QR version: {}", v),
            Error::InsufficientFrames { need, got } =>
                write!(f, "insufficient frames: need {}, got {}", need, got),
            Error::FrameDimensionMismatch =>
                write!(f, "frame dimension mismatch"),
            Error::DecodeFailed =>
                write!(f, "decode failed"),
            Error::InvalidInput(msg) =>
                write!(f, "invalid input: {}", msg),
        }
    }
}
