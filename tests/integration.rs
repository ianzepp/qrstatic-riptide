use qrstatic::codec::{self, Codec, PayloadCodec};
use qrstatic::qr;

/// Full pipeline roundtrip: message → QR → codec encode → codec decode → QR decode → message
fn roundtrip(codec_name: &str, message: &[u8], frame_count: u32) {
    let codec = codec::codec_by_name(codec_name).expect("unknown codec");
    let key = b"test_secret_key";

    // Encode
    let qr_matrix = qr::matrix::encode(message, qr::version::Ecl::H)
        .unwrap_or_else(|e| panic!("QR encode failed for codec {}: {}", codec_name, e));
    let frames = codec.encode(&qr_matrix, key, frame_count);

    // Decode
    let decoded_qr = codec.decode(&frames, key)
        .unwrap_or_else(|e| panic!("codec decode failed for {}: {}", codec_name, e));
    let decoded_message = qr::decode::decode(&decoded_qr)
        .unwrap_or_else(|e| panic!("QR decode failed for codec {}: {}", codec_name, e));

    assert_eq!(
        decoded_message, message,
        "roundtrip mismatch for codec '{}' with {} frames",
        codec_name, frame_count
    );
}

#[test]
fn test_xor_roundtrip() {
    roundtrip("xor", b"Hello, world!", 5);
}

#[test]
fn test_xor_single_frame_impossible() {
    // XOR with 1 frame is degenerate (just the QR itself) — test 2 frames minimum
    roundtrip("xor", b"Hello", 2);
}

#[test]
fn test_accumulator_roundtrip_16() {
    roundtrip("accumulator", b"Hello, world!", 16);
}

#[test]
fn test_accumulator_roundtrip_64() {
    roundtrip("accumulator", b"Hello, world!", 64);
}

#[test]
fn test_accumulator_roundtrip_256() {
    roundtrip("accumulator", b"Test message", 256);
}

#[test]
fn test_biased_roundtrip() {
    roundtrip("biased", b"Hello, world!", 500);
}

#[test]
fn test_windowed_roundtrip() {
    // WindowedCodecWithSize is used here to test the sliding-window property:
    // encode 50 frames with window_size=10, then verify multiple windows decode correctly.
    use qrstatic::codec::windowed::WindowedCodecWithSize;

    let window_size = 10u32;
    let total_frames = 50u32;
    let codec = WindowedCodecWithSize::new(window_size);
    let key = b"test_key";
    let message = b"Hello";

    let qr_matrix = qr::matrix::encode(message, qr::version::Ecl::H).unwrap();
    let frames = codec.encode(&qr_matrix, key, total_frames);

    // Decode from different windows — each window of size 10 should reveal the QR
    for start in [0, 5, 20, 40] {
        let window = &frames[start..start + window_size as usize];
        let decoded = codec.decode(window, key)
            .unwrap_or_else(|e| panic!("windowed decode failed at start={}: {}", start, e));
        let msg = qr::decode::decode(&decoded)
            .unwrap_or_else(|e| panic!("QR decode failed at start={}: {}", start, e));
        assert_eq!(msg, message, "windowed roundtrip mismatch at start={}", start);
    }
}

#[test]
fn test_multilayer_roundtrip() {
    roundtrip("multilayer", b"Secret message", 64);
}

#[test]
fn test_audio_roundtrip() {
    roundtrip("audio", b"Hello", 32);
}

#[test]
fn test_empty_message() {
    roundtrip("xor", b"", 3);
}

#[test]
fn test_max_length_message() {
    // V10-H supports up to ~119 bytes in byte mode
    let msg = vec![b'A'; 100];
    roundtrip("xor", &msg, 5);
}

#[test]
fn test_determinism_across_runs() {
    let codec = codec::codec_by_name("xor").unwrap();
    let key = b"determinism_test";
    let qr_matrix = qr::matrix::encode(b"Test", qr::version::Ecl::H).unwrap();

    let frames1 = codec.encode(&qr_matrix, key, 5);
    let frames2 = codec.encode(&qr_matrix, key, 5);
    assert_eq!(frames1, frames2, "encode must be deterministic");
}

#[test]
fn test_accumulator_payload() {
    let codec = qrstatic::codec::accumulator::AccumulatorCodec;
    let key = b"payload_test";
    let payload = b"hidden data!";
    let qr_matrix = qr::matrix::encode(b"Hello", qr::version::Ecl::H).unwrap();

    let frames = codec.encode_with_payload(&qr_matrix, key, 64, payload);
    let (decoded_qr, decoded_payload) = codec
        .decode_with_payload(&frames, key)
        .expect("payload decode failed");

    let msg = qr::decode::decode(&decoded_qr).expect("QR decode after payload failed");
    assert_eq!(msg, b"Hello");
    // decode_with_payload returns a full-width payload (one bit per QR module / 8),
    // so we only compare the prefix corresponding to the original payload length.
    assert_eq!(&decoded_payload[..payload.len()], payload.as_slice());
}
