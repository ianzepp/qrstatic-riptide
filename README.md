# qrstatic

A zero-dependency Rust library that hides QR codes inside sequences of noise-like data frames. Each individual frame appears as random static; only when the correct number of frames are accumulated does a readable QR code emerge. The frame count acts as a secret key.

Everything is implemented from scratch using only `std` -- GF(2^8) arithmetic, SHA-256, PRNG, Reed-Solomon error correction, full QR encoding/decoding, and six steganographic codec strategies.

## How it works

1. **Encode** a message into a standard QR code matrix (versions 1-10, ECC levels L/M/Q/H)
2. **Split** the QR matrix into N noise-like frames using a chosen codec and secret key
3. **Transmit** the frames -- each one individually looks like random static
4. **Accumulate** all N frames with the same key to recover the original QR code
5. **Decode** the QR matrix back to the original message

The number of frames N and the secret key are both required to reconstruct the QR code. Without them, the frames are indistinguishable from noise.

## Quick start

```bash
# Build
cargo build --release

# Encode a message into 10 XOR frames
./target/release/qrstatic encode --codec xor --frames 10 --key mysecret "Hello, world!"

# Pipe encode output directly into decode
./target/release/qrstatic encode --codec xor --frames 10 --key mysecret "Hello, world!" \
  | ./target/release/qrstatic decode --codec xor --key mysecret

# List available codecs
./target/release/qrstatic codecs
```

## CLI usage

```
Usage: qrstatic <command> [options]

Commands:
  encode   --codec <name> --frames <n> --key <key> <message>
  decode   --codec <name> --key <key> < frames.json
  codecs   List available codecs

Options:
  --codec   Codec to use (default: xor)
  --frames  Number of frames to generate (default: 10)
  --key     Secret key string (default: default)
```

Frames are output as JSON arrays to stdout (encode) and read from stdin (decode).

## Library usage

```rust
use qrstatic::codec::{self, Codec};
use qrstatic::qr;

// Encode a message into a QR matrix
let qr_matrix = qr::matrix::encode(b"Hello, world!", qr::version::Ecl::H).unwrap();

// Choose a codec and encode into frames
let codec = codec::codec_by_name("xor").unwrap();
let key = b"secret_key";
let frames = codec.encode(&qr_matrix, key, 10);

// Each frame looks like random noise...
// Decode back to QR matrix
let decoded_qr = codec.decode(&frames, key).unwrap();

// Decode the QR matrix back to the original message
let message = qr::decode::decode(&decoded_qr).unwrap();
assert_eq!(message, b"Hello, world!");
```

### Streaming API

All codecs support streaming encode/decode for memory-efficient processing:

```rust
use qrstatic::codec::{self, Codec};
use qrstatic::qr;

let codec = codec::codec_by_name("accumulator").unwrap();
let qr_matrix = qr::matrix::encode(b"Hello", qr::version::Ecl::H).unwrap();
let key = b"key";

// Streaming encode: produce frames one at a time
let mut encoder = codec.encoder(&qr_matrix, key, 64);
while let Some(frame) = encoder.next_frame() {
    // transmit or store frame
}

// Streaming decode: feed frames incrementally
let frames = codec.encode(&qr_matrix, key, 64);
let mut decoder = codec.decoder(key);
for frame in &frames {
    decoder.push_frame(frame);
}
let decoded = decoder.try_decode().unwrap();
```

### Payload hiding

Some codecs support hiding additional binary data beyond the QR message:

```rust
use qrstatic::codec::{PayloadCodec, Codec};
use qrstatic::codec::accumulator::AccumulatorCodec;
use qrstatic::qr;

let codec = AccumulatorCodec;
let qr_matrix = qr::matrix::encode(b"Hello", qr::version::Ecl::H).unwrap();

let frames = codec.encode_with_payload(&qr_matrix, b"key", 64, b"hidden data");
let (decoded_qr, payload) = codec.decode_with_payload(&frames, b"key").unwrap();
// payload contains the hidden bytes (caller must know the original length)
```

## Codecs

Six codec strategies are available, ranging from simple to sophisticated:

### XOR

```
codec: "xor"    frames: 2+
```

Information-theoretically secure. Generates N-1 random frames seeded from the key, then computes the final frame as `QR XOR (frame_1 XOR frame_2 XOR ... XOR frame_{N-1})`. Decoding XORs all N frames to recover the QR matrix. Any single missing frame makes recovery impossible.

### Accumulator

```
codec: "accumulator"    frames: 16-256    supports: PayloadCodec
```

Each frame adds `signal + noise` where signal is +1/-1 per QR module (dark/light) and noise is drawn from a symmetric distribution. After N frames, the signal magnitude grows as N while noise grows as sqrt(N), giving SNR = sqrt(N). Threshold at 0 to recover the QR. Hidden payloads are encoded by doubling the signal magnitude for payload-bit-1 modules.

### Biased

```
codec: "biased"    frames: 100-10000
```

Each pixel is sampled from a Bernoulli distribution with probability `0.5 + epsilon` for dark modules and `0.5 - epsilon` for light modules, where epsilon is a small configurable bias (default 0.1). After N frames, accumulated values separate into two distinct clusters. Threshold at N/2 to recover. Requires `N > (3 / (4 * epsilon))^2` for reliable recovery.

### Windowed

```
codec: "windowed"    frames: continuous stream
```

Produces a continuous stream where any consecutive window of exactly N frames decodes to the QR code. Uses a periodic construction: N-1 random frames followed by a computed frame, repeating with period N. Useful for streaming scenarios where the receiver may start listening at any point.

### Multilayer

```
codec: "multilayer"    frames: 32+
```

Recursive multi-layer encoding. Layer 1 carries a key that unlocks layer 2, encoded with a stronger signal amplitude (4x vs 1x). Decoding layer 1 reveals the key needed to interpret layer 2's content from the same set of frames. Layer keys are derived via SHA-256 chain from the master key.

### Audio (DSSS)

```
codec: "audio"    frames: 32-512    supports: PayloadCodec
```

Direct Sequence Spread Spectrum encoding. Each QR module bit is spread across multiple audio-rate samples using a pseudorandom PN sequence: `sample = cover_noise + alpha * qr_bit * pn_chip`. The decoder correlates received samples against the known PN sequence to recover each bit. Payload hiding uses a secondary PN channel with a different seed. Frames are stored as 1-D integer sample arrays with width/height metadata.

## Architecture

```
qrstatic/
├── Cargo.toml              # Zero dependencies
└── src/
    ├── lib.rs              # Public API re-exports, Error enum
    ├── main.rs             # CLI binary
    ├── frame.rs            # Frame newtype over Vec<Vec<i32>>
    ├── qr/
    │   ├── mod.rs
    │   ├── galois.rs       # GF(2^8) field arithmetic (exp/log tables)
    │   ├── version.rs      # QR version tables V1-V10, ECC levels
    │   ├── reed_solomon.rs # RS encoder + full decoder (Berlekamp-Massey)
    │   ├── encode.rs       # QR data encoding (byte mode, interleaving)
    │   ├── matrix.rs       # QR matrix construction (patterns, masking)
    │   └── decode.rs       # QR matrix decoding pipeline
    ├── crypto/
    │   ├── mod.rs
    │   ├── sha256.rs       # SHA-256 (NIST test vectors)
    │   └── prng.rs         # Deterministic PRNG (SHA-256 counter mode)
    └── codec/
        ├── mod.rs          # Codec/StreamEncoder/StreamDecoder/PayloadCodec traits
        ├── xor.rs          # XOR codec
        ├── accumulator.rs  # Signed accumulation codec
        ├── biased.rs       # Probability-biased codec
        ├── windowed.rs     # Sliding-window codec
        ├── multilayer.rs   # Multi-layer recursive codec
        └── audio.rs        # Audio DSSS codec
```

## Implementation details

### From-scratch primitives

Every component is implemented without external crates:

- **GF(2^8) arithmetic** -- Lookup-table-based field operations using primitive polynomial `x^8 + x^4 + x^3 + x^2 + 1` (0x11D). EXP[512] and LOG[256] tables computed at compile time via `const` evaluation.

- **SHA-256** -- Full implementation with proper message padding, 64-round compression, and NIST test vector validation (empty string, "abc", and a multi-block message).

- **PRNG** -- SHA-256 in counter mode. Per-frame seeds derived deterministically: `seed = SHA256(master_key || frame_index_le_bytes)`. Guarantees identical noise sequences on encoder and decoder.

- **Reed-Solomon** -- Complete encoder (generator polynomial construction, systematic encoding via polynomial long division) and decoder (syndrome computation, Berlekamp-Massey algorithm for error locator, Chien search for error positions, Forney's algorithm for error magnitudes).

### QR encoding

Supports QR versions 1-10 at all four ECC levels (L, M, Q, H), covering payloads up to ~120 bytes at ECC-H. The encoding pipeline:

1. Auto-select the smallest version that fits the payload
2. Build byte-mode bitstream (mode indicator, character count, data bytes, terminator, padding)
3. Split into blocks per version's block structure
4. RS-encode each block
5. Interleave data and EC codewords across blocks
6. Place into QR matrix: finder patterns, timing patterns, alignment patterns, dark module
7. Two-column zigzag data placement (skipping column 6)
8. Evaluate all 8 mask patterns with 4-rule penalty scoring
9. Apply best mask, write BCH-encoded format info and version info (V7+)

### QR decoding

Full reverse pipeline:

1. Determine version from matrix dimensions
2. Read format info (with fallback to second copy) to extract ECC level and mask
3. Reconstruct function pattern grid, unmask data modules
4. Extract codewords via zigzag traversal
5. De-interleave into blocks
6. RS error-correct each block
7. Parse bitstream to recover original message bytes

### Codec trait system

All codecs implement a common dyn-compatible `Codec` trait:

```rust
pub trait Codec {
    fn name(&self) -> &str;
    fn encode(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Vec<Frame>;
    fn decode(&self, frames: &[Frame], key: &[u8]) -> Result<Frame, Error>;
    fn encoder(&self, qr: &Frame, key: &[u8], frame_count: u32) -> Box<dyn StreamEncoder>;
    fn decoder(&self, key: &[u8]) -> Box<dyn StreamDecoder>;
}
```

Codecs that support hidden payloads additionally implement `PayloadCodec`:

```rust
pub trait PayloadCodec: Codec {
    fn encode_with_payload(&self, qr: &Frame, key: &[u8], frame_count: u32, payload: &[u8]) -> Vec<Frame>;
    fn decode_with_payload(&self, frames: &[Frame], key: &[u8]) -> Result<(Frame, Vec<u8>), Error>;
}
```

## Testing

```bash
# Run all tests (40+ unit tests + 13 integration tests)
cargo test

# Build release binary
cargo build --release
```

The test suite covers:

- **Primitives**: GF(2^8) field properties (identity, inverse, commutativity), SHA-256 NIST vectors, PRNG determinism and divergence
- **Reed-Solomon**: Zero-syndrome verification, error correction up to capacity, beyond-capacity detection
- **QR round-trip**: Encode/decode at multiple versions and ECC levels, format info BCH validation, mask penalty scoring
- **Codecs**: Round-trip correctness, streaming equivalence, determinism, individual frame randomness, wrong-key rejection
- **Integration**: Full message-to-message pipeline through all 6 codecs, edge cases (empty message, max-length), payload hiding

## Constraints

- **Zero external dependencies** -- only `std` is used. This is a hard requirement.
- **QR versions 1-10** -- covers payloads up to ~120 bytes at ECC-H. Higher versions are not implemented.
- **No image I/O** -- the library operates on numeric grids (`Frame`), not image files. Rendering is left to the consumer.
- **No `no_std`** -- uses standard library allocations and I/O.

## License

This project is unlicensed. See the repository for details.
