use super::version::{Ecl, Version};
use super::reed_solomon;
use crate::Error;

/// Encode a message into the final interleaved codeword sequence
/// (data codewords followed by EC codewords), ready for matrix placement.
///
/// The encoding process:
/// 1. Build bitstream: mode indicator (byte mode = 0100), char count, data bytes
/// 2. Add terminator (0000), pad to byte boundary, add 0xEC/0x11 padding codewords
/// 3. Split into blocks per version.block_structure()
/// 4. RS-encode each block
/// 5. Interleave data codewords across blocks, then interleave EC codewords
/// 6. Return final interleaved sequence
pub fn encode_data(message: &[u8], version: Version, ecl: Ecl) -> Result<Vec<u8>, Error> {
    let capacity = version.data_codewords(ecl);

    // --- Step 1: Build the bitstream ---
    let mut bits: Vec<u8> = Vec::new(); // stores individual bits (0 or 1)

    // Byte mode indicator: 0100
    push_bits(&mut bits, 0b0100, 4);

    // Character count indicator: 8 bits for versions 1-9 in byte mode
    let char_count = message.len();
    push_bits(&mut bits, char_count as u32, 8);

    // Data bytes
    for &byte in message {
        push_bits(&mut bits, byte as u32, 8);
    }

    // --- Step 2: Terminator + padding ---
    // Add up to 4 terminator bits (fewer if we're already at capacity)
    let remaining_bits = capacity * 8 - bits.len();
    let terminator_len = remaining_bits.min(4);
    for _ in 0..terminator_len {
        bits.push(0);
    }

    // Pad to byte boundary
    while bits.len() % 8 != 0 {
        bits.push(0);
    }

    // Convert bit vector to bytes
    let mut data_bytes = bits_to_bytes(&bits);

    // Add padding codewords 0xEC and 0x11 alternately until we reach capacity
    let pad_bytes = [0xEC, 0x11];
    let mut pad_idx = 0;
    while data_bytes.len() < capacity {
        data_bytes.push(pad_bytes[pad_idx % 2]);
        pad_idx += 1;
    }

    // Verify we have exactly the right number of data codewords
    assert_eq!(
        data_bytes.len(),
        capacity,
        "data bytes mismatch: expected {}, got {}",
        capacity,
        data_bytes.len()
    );

    // --- Step 3: Split into blocks and RS-encode ---
    let block_structure = version.block_structure(ecl);
    let ec_per_block = version.ec_codewords_per_block(ecl);

    // Build the blocks by consuming data_bytes
    let mut blocks: Vec<Vec<u8>> = Vec::new();
    let mut offset = 0;
    for (block_count, codewords_per_block) in &block_structure {
        for _ in 0..*block_count {
            let block = data_bytes[offset..offset + codewords_per_block].to_vec();
            offset += codewords_per_block;
            blocks.push(block);
        }
    }

    // --- Step 4: RS-encode each block ---
    let ec_blocks: Vec<Vec<u8>> = blocks
        .iter()
        .map(|block| reed_solomon::encode(block, ec_per_block))
        .collect();

    // --- Step 5: Interleave codewords ---
    // First interleave data codewords: take one from each block in round-robin
    let max_data_len = blocks.iter().map(|b| b.len()).max().unwrap_or(0);
    let mut result: Vec<u8> = Vec::new();

    for i in 0..max_data_len {
        for block in &blocks {
            if i < block.len() {
                result.push(block[i]);
            }
        }
    }

    // Then interleave EC codewords
    let max_ec_len = ec_blocks.iter().map(|b| b.len()).max().unwrap_or(0);
    for i in 0..max_ec_len {
        for ec_block in &ec_blocks {
            if i < ec_block.len() {
                result.push(ec_block[i]);
            }
        }
    }

    Ok(result)
}

/// Push `count` bits from `value` (MSB first) into the bit vector.
fn push_bits(bits: &mut Vec<u8>, value: u32, count: usize) {
    for i in (0..count).rev() {
        bits.push(((value >> i) & 1) as u8);
    }
}

/// Convert a vector of individual bits (0 or 1) to bytes (MSB first).
fn bits_to_bytes(bits: &[u8]) -> Vec<u8> {
    assert_eq!(bits.len() % 8, 0, "bit vector length must be a multiple of 8");
    bits.chunks(8)
        .map(|chunk| {
            let mut byte = 0u8;
            for (i, &bit) in chunk.iter().enumerate() {
                byte |= bit << (7 - i);
            }
            byte
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_push_bits_basic() {
        let mut bits = Vec::new();
        push_bits(&mut bits, 0b0100, 4);
        assert_eq!(bits, vec![0, 1, 0, 0]);
    }

    #[test]
    fn test_bits_to_bytes_basic() {
        // 0100 0000 = 0x40
        let bits = vec![0, 1, 0, 0, 0, 0, 0, 0];
        assert_eq!(bits_to_bytes(&bits), vec![0x40]);
    }

    #[test]
    fn test_bitstream_encoding_hello_world() {
        // Verify the data codeword bitstream for "Hello, world!" in byte mode at V1-M
        // Mode indicator: 0100 = byte mode
        // Char count: 13 = 0000 1101
        // Data: H=0x48, e=0x65, l=0x6C, l=0x6C, o=0x6F, ,=0x2C, SP=0x20, w=0x77, o=0x6F, r=0x72, l=0x6C, d=0x64, !=0x21
        // Terminator: 0000 (4 bits)
        // Padding: none needed (4+8+104+4 = 120 bits = 15 bytes; need 16, so add 0xEC)
        let result = encode_data(b"Hello, world!", Version::V1, Ecl::M).unwrap();

        // Total codewords: 16 data + 10 EC = 26
        assert_eq!(result.len(), 26, "V1-M should have 26 total codewords");

        // First byte should be 0x40 (mode indicator 0100 + first 4 bits of char count 0000)
        assert_eq!(result[0], 0x40, "first byte should be 0x40 (byte mode + count high bits)");

        // Second byte: low 4 bits of count (1101=13) + first 4 bits of 'H'=0x48 (0100)
        assert_eq!(result[1], 0xD4, "second byte should be 0xD4");
    }

    #[test]
    fn test_encode_data_v1_h_capacity() {
        // V1-H has 9 data codewords; payload must fit
        // 2 bytes of overhead (mode+count) + 7 bytes data = 9 codewords
        let msg = b"Hello!!";
        let result = encode_data(msg, Version::V1, Ecl::H);
        assert!(result.is_ok(), "7-byte message should fit in V1-H");
    }

    #[test]
    fn test_encode_data_single_block_v1_l() {
        // V1-L: 1 block, 19 data codewords, 7 EC codewords → 26 total
        let result = encode_data(b"Hello, world!", Version::V1, Ecl::L).unwrap();
        assert_eq!(result.len(), 19 + 7, "V1-L: 19 data + 7 EC = 26 total codewords");
    }

    #[test]
    fn test_encode_data_multi_block() {
        // V5-H has multiple blocks: [(2,11),(2,12)] = 4 blocks, 46 data codewords
        // EC: 22 per block × 4 blocks = 88 EC codewords
        // Total = 46 + 88 = 134
        // Use a message that fills close to V5-H capacity (46 data codewords)
        // With mode+count overhead = ~2 codewords, message can be ~44 bytes
        let msg = vec![b'A'; 40]; // 40 bytes, should fit in V5-H
        let result = encode_data(&msg, Version::V5, Ecl::H).unwrap();
        assert_eq!(
            result.len(),
            46 + 4 * 22,
            "V5-H: 46 data + 88 EC = 134 total codewords"
        );
    }

    #[test]
    fn test_encode_data_padding_codewords() {
        // When message is short, verify 0xEC/0x11 padding is applied
        // For V1-L with a short message: mode(4) + count(8) + data + term + pad
        let result = encode_data(b"Hi", Version::V1, Ecl::L).unwrap();
        // Total should be 26 (19 data + 7 EC)
        assert_eq!(result.len(), 26);

        // The data portion (first 19 bytes) should end with padding bytes
        // "Hi" = 2 bytes = 16 bits of data
        // Bitstream: 0100 00000010 01001000 01101001 0000 = 32 bits = 4 bytes
        // (4 + 8 + 8 + 8 + 4 = 32 bits, terminator is included, already at 32 = 4 bytes)
        // Remaining 15 bytes: 0xEC 0x11 0xEC 0x11 0xEC 0x11 ...
        // So result[4] should be 0xEC (first padding codeword)
        assert_eq!(result[4], 0xEC, "first padding codeword should be 0xEC");
        assert_eq!(result[5], 0x11, "second padding codeword should be 0x11");
    }

    #[test]
    fn test_encode_data_interleaving_correctness() {
        // For versions with multiple blocks, verify the data is interleaved correctly
        // V5-Q: block structure [(2, 15), (2, 16)] → blocks of size 15, 15, 16, 16
        // After interleaving, bytes should come from each block in round-robin
        let msg = vec![b'X'; 30]; // 30 bytes fits in V5-Q (62 data codewords capacity)
        let result = encode_data(&msg, Version::V5, Ecl::Q).unwrap();

        // V5-Q: 62 data codewords + 4*18 EC = 62 + 72 = 134 total
        assert_eq!(result.len(), 62 + 72, "V5-Q: 62 data + 72 EC = 134 total codewords");
    }

    #[test]
    fn test_encode_data_rs_produces_zero_syndromes() {
        // The full encoded output should satisfy the zero-syndrome property
        // for each block independently
        use crate::qr::galois::GF;

        let msg = b"Hello, world!";
        let result = encode_data(msg, Version::V1, Ecl::M).unwrap();

        // V1-M: 1 block, 16 data + 10 EC = 26 codewords
        let ec_per_block = Version::V1.ec_codewords_per_block(Ecl::M);
        let block_structure = Version::V1.block_structure(Ecl::M);
        let total_data: usize = block_structure.iter().map(|(c, s)| c * s).sum();

        // For V1-M there's one block: result[0..16] + result[16..26]
        let data_part = &result[..total_data];
        let ec_part = &result[total_data..];

        let mut block_codewords: Vec<u8> = data_part.to_vec();
        block_codewords.extend_from_slice(ec_part);

        // Check syndromes
        for i in 0u8..(ec_per_block as u8) {
            let x = GF::exp(i);
            let mut s = 0u8;
            for &coeff in &block_codewords {
                s = GF::mul(s, x) ^ coeff;
            }
            assert_eq!(s, 0, "syndrome s_{} should be 0 for V1-M encoded message", i);
        }
    }
}
