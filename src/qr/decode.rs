use crate::frame::Frame;
use crate::Error;
use super::version::{Ecl, Version};

/// Decode a QR code matrix back to the original message bytes.
pub fn decode(matrix: &Frame) -> Result<Vec<u8>, Error> {
    let size = matrix.width();
    if size != matrix.height() {
        return Err(Error::DecodeFailed);
    }

    // 1. Determine version from matrix size
    let version = version_from_size(size)?;

    // 2. Read format information to get ECC level and mask index
    let (ecl, mask_index) = read_format_info(matrix, size)?;

    // 3. Build the function module grid (same logic as encoder)
    let is_function = build_function_grid(version, size);

    // 4. Unmask data modules
    let mut unmasked = matrix.clone();
    apply_mask_decode(&mut unmasked, &is_function, mask_index, size);

    // 5. Extract codewords via reverse zigzag scan
    let codewords = extract_codewords(&unmasked, &is_function, size);

    // 6. De-interleave the codeword stream into blocks (data + EC each)
    let blocks = deinterleave(&codewords, version, ecl);

    // 7. RS-decode each block
    let ec_per_block = version.ec_codewords_per_block(ecl);
    let mut data = Vec::new();
    for block in blocks {
        let decoded = super::reed_solomon::decode(&block, ec_per_block)?;
        data.extend_from_slice(&decoded);
    }

    // 8. Parse the bitstream to recover the message
    parse_bitstream(&data, version)
}

// ─── Version from size ───────────────────────────────────────────────────────

fn version_from_size(size: usize) -> Result<Version, Error> {
    // size = 17 + 4 * version_number
    if size < 21 || (size - 17) % 4 != 0 {
        return Err(Error::InvalidVersion(0));
    }
    let n = (size - 17) / 4;
    Version::from_number(n)
}

// ─── Format Information ──────────────────────────────────────────────────────

/// Read and validate format information from the matrix.
/// Tries both copy locations; returns the valid one.
/// Returns (ECC level, mask index 0-7).
fn read_format_info(matrix: &Frame, size: usize) -> Result<(Ecl, u8), Error> {
    // Format info location 1 (around top-left finder):
    // Bits 0-14 at positions listed in the encoder's loc1 array, bit i at loc1[i].
    // We read and reconstruct the 15-bit masked word, then XOR off mask 0x5412,
    // validate BCH, and extract ECL + mask.

    let loc1: &[(usize, usize)] = &[
        (8, 0), (8, 1), (8, 2), (8, 3), (8, 4), (8, 5), (8, 7), (8, 8),
        (7, 8), (5, 8), (4, 8), (3, 8), (2, 8), (1, 8), (0, 8),
    ];

    let mut word1 = 0u32;
    for (bit_idx, &(r, c)) in loc1.iter().enumerate() {
        let bit = matrix.get(r, c) as u32;
        word1 |= bit << bit_idx;
    }

    // Location 2: top-right and bottom-left finders
    // loc2[0] = bit 14, loc2[1] = bit 13, ..., loc2[14] = bit 0
    let loc2 = {
        let mut v: Vec<(usize, usize)> = Vec::new();
        for r in 0..7usize {
            v.push((r, size - 1));
        }
        v.push((8, size - 8));
        for r in 0..7usize {
            v.push((size - 7 + r, 8));
        }
        v
    };

    let mut word2 = 0u32;
    for (idx, &(r, c)) in loc2.iter().enumerate() {
        let bit_pos = 14 - idx;
        let bit = matrix.get(r, c) as u32;
        word2 |= bit << bit_pos;
    }

    // Try location 1 first, then location 2
    if let Some(result) = decode_format_word(word1) {
        return Ok(result);
    }
    if let Some(result) = decode_format_word(word2) {
        return Ok(result);
    }

    Err(Error::DecodeFailed)
}

/// Decode a 15-bit format word (masked), validate BCH, return (Ecl, mask_index).
fn decode_format_word(masked: u32) -> Option<(Ecl, u8)> {
    // Remove the XOR mask
    let word = masked ^ 0x5412;

    // Validate BCH: the 15-bit word should divide evenly by the generator (0x537).
    // Equivalently, BCH check: word mod g(x) == 0.
    if !format_bch_valid(word) {
        return None;
    }

    // Extract 5-bit data: high 5 bits (bits 14-10)
    let data5 = word >> 10;

    // 2-bit ECL field (bits 4-3 of data5, i.e., bits 14-13 of data5 >> 3)
    let ecl_bits = (data5 >> 3) & 0b11;
    let ecl = match ecl_bits {
        0b01 => Ecl::L,
        0b00 => Ecl::M,
        0b11 => Ecl::Q,
        0b10 => Ecl::H,
        _ => return None,
    };

    // 3-bit mask index (bits 2-0 of data5)
    let mask_index = (data5 & 0b111) as u8;

    Some((ecl, mask_index))
}

/// Validate BCH(15,5) by checking that the 15-bit word has zero remainder
/// when divided by generator 0x537 = x^10 + x^8 + x^5 + x^4 + x^2 + x + 1.
fn format_bch_valid(word: u32) -> bool {
    let mut val = word;
    let gen: u32 = 0x537;
    for i in (0..5).rev() {
        if (val >> (i + 10)) & 1 == 1 {
            val ^= gen << i;
        }
    }
    (val & 0x3FF) == 0
}

// ─── Function Grid ───────────────────────────────────────────────────────────

/// Build the is_function grid, marking all non-data modules.
/// This mirrors the encoder's logic exactly.
fn build_function_grid(version: Version, size: usize) -> Vec<Vec<bool>> {
    let mut is_function = vec![vec![false; size]; size];

    // Finder patterns (7×7) + separators
    mark_finder_areas(&mut is_function, size);

    // Timing patterns: row 6 and col 6
    for i in 8..size - 8 {
        is_function[6][i] = true;
        is_function[i][6] = true;
    }

    // Alignment patterns
    mark_alignment_patterns(&mut is_function, version, size);

    // Dark module
    is_function[4 * version.number() + 9][8] = true;

    // Format info areas
    for c in 0..=8 {
        is_function[8][c] = true;
    }
    for r in 0..=8 {
        is_function[r][8] = true;
    }
    for r in (size - 7)..size {
        is_function[r][8] = true;
    }
    for c in (size - 8)..size {
        is_function[8][c] = true;
    }

    // Version info areas (V7+)
    if version.number() >= 7 {
        for r in 0..6 {
            for c in (size - 11)..=(size - 9) {
                is_function[r][c] = true;
            }
        }
        for r in (size - 11)..=(size - 9) {
            for c in 0..6 {
                is_function[r][c] = true;
            }
        }
    }

    is_function
}

fn mark_finder_areas(is_function: &mut Vec<Vec<bool>>, size: usize) {
    // Top-left finder (rows 0-6, cols 0-6) + separator (row 7 cols 0-7, col 7 rows 0-7)
    for r in 0..8 {
        for c in 0..8 {
            is_function[r][c] = true;
        }
    }
    // Top-right finder (rows 0-6, cols size-7..size-1) + separator
    for r in 0..8 {
        for c in (size - 8)..size {
            is_function[r][c] = true;
        }
    }
    // Bottom-left finder (rows size-7..size-1, cols 0-6) + separator
    for r in (size - 8)..size {
        for c in 0..8 {
            is_function[r][c] = true;
        }
    }
}

fn mark_alignment_patterns(
    is_function: &mut Vec<Vec<bool>>,
    version: Version,
    size: usize,
) {
    let positions = version.alignment_positions();
    let n = positions.len();
    for i in 0..n {
        for j in 0..n {
            let row = positions[i];
            let col = positions[j];
            // Skip if overlapping finder area
            let tl = row <= 8 && col <= 8;
            let tr = row <= 8 && col + 4 >= size - 8;
            let bl = row + 4 >= size - 8 && col <= 8;
            if tl || tr || bl {
                continue;
            }
            // Mark 5×5 alignment pattern area
            for dr in -2i32..=2 {
                for dc in -2i32..=2 {
                    let r = (row as i32 + dr) as usize;
                    let c = (col as i32 + dc) as usize;
                    is_function[r][c] = true;
                }
            }
        }
    }
}

// ─── Mask Application ────────────────────────────────────────────────────────

/// Apply (undo) the mask to data modules only.
/// Since masking is XOR, applying it again undoes it.
fn apply_mask_decode(matrix: &mut Frame, is_function: &[Vec<bool>], mask_index: u8, size: usize) {
    for r in 0..size {
        for c in 0..size {
            if !is_function[r][c] && mask_bit(mask_index, r, c) {
                let v = matrix.get(r, c);
                matrix.set(r, c, v ^ 1);
            }
        }
    }
}

/// Return true if the mask at (row, col) with given mask index should be flipped.
fn mask_bit(mask_index: u8, row: usize, col: usize) -> bool {
    let (r, c) = (row as i32, col as i32);
    match mask_index {
        0 => (r + c) % 2 == 0,
        1 => r % 2 == 0,
        2 => c % 3 == 0,
        3 => (r + c) % 3 == 0,
        4 => (r / 2 + c / 3) % 2 == 0,
        5 => (r * c) % 2 + (r * c) % 3 == 0,
        6 => ((r * c) % 2 + (r * c) % 3) % 2 == 0,
        7 => ((r + c) % 2 + (r * c) % 3) % 2 == 0,
        _ => unreachable!("mask_index must be 0-7"),
    }
}

// ─── Codeword Extraction ─────────────────────────────────────────────────────

/// Extract codewords from the unmasked matrix using the reverse zigzag scan.
/// This exactly mirrors `place_data` in matrix.rs.
fn extract_codewords(matrix: &Frame, is_function: &[Vec<bool>], size: usize) -> Vec<u8> {
    let mut bits: Vec<u8> = Vec::new();

    let mut upward = true;
    let mut col = size as isize - 1;
    while col >= 0 {
        let col_idx = col as usize;
        let right_col = col_idx;
        let left_col = if col_idx == 0 { break } else { col_idx - 1 };

        let rows: Vec<usize> = if upward {
            (0..size).rev().collect()
        } else {
            (0..size).collect()
        };

        for row in rows {
            for &c in &[right_col, left_col] {
                if c == 6 {
                    continue; // skip timing column
                }
                if !is_function[row][c] {
                    bits.push(matrix.get(row, c) as u8);
                }
            }
        }

        upward = !upward;

        if col_idx == 0 || col_idx == 1 {
            break;
        }
        col -= 2;
        if col == 6 {
            col = 5;
        }
    }

    // Pack bits into bytes (MSB first)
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

// ─── De-interleaving ─────────────────────────────────────────────────────────

/// De-interleave the codeword stream back into individual blocks,
/// each containing data codewords + EC codewords.
///
/// The interleaving done by the encoder is:
/// 1. Round-robin data codewords across all blocks (short blocks padded by being absent)
/// 2. Round-robin EC codewords across all blocks
///
/// De-interleaving reverses this to reconstruct each block as [data... | ec...].
fn deinterleave(codewords: &[u8], version: Version, ecl: Ecl) -> Vec<Vec<u8>> {
    let block_structure = version.block_structure(ecl);
    let ec_per_block = version.ec_codewords_per_block(ecl);

    // Build block size list from block_structure
    let mut block_sizes: Vec<usize> = Vec::new();
    for (count, size) in &block_structure {
        for _ in 0..*count {
            block_sizes.push(*size);
        }
    }
    let num_blocks = block_sizes.len();
    let max_data = *block_sizes.iter().max().unwrap_or(&0);

    // De-interleave data portion: take bytes round-robin (skip blocks that ran out)
    let mut blocks: Vec<Vec<u8>> = vec![Vec::new(); num_blocks];
    let mut idx = 0usize;
    for i in 0..max_data {
        for (b, &bsize) in block_sizes.iter().enumerate() {
            if i < bsize {
                if idx < codewords.len() {
                    blocks[b].push(codewords[idx]);
                    idx += 1;
                }
            }
        }
    }

    // De-interleave EC portion: all blocks have the same number of EC codewords
    for _i in 0..ec_per_block {
        for b in 0..num_blocks {
            if idx < codewords.len() {
                blocks[b].push(codewords[idx]);
                idx += 1;
            }
        }
    }

    blocks
}

// ─── Bitstream Parsing ───────────────────────────────────────────────────────

/// Parse the decoded data codeword bytes to recover the original message.
/// Handles byte mode (mode indicator 0100); returns error for other modes.
fn parse_bitstream(data: &[u8], _version: Version) -> Result<Vec<u8>, Error> {
    if data.is_empty() {
        return Ok(Vec::new());
    }

    // Build bit iterator from data bytes
    let mut bits: Vec<u8> = Vec::with_capacity(data.len() * 8);
    for &byte in data {
        for i in (0..8).rev() {
            bits.push((byte >> i) & 1);
        }
    }

    let mut pos = 0usize;

    let read_bits = |bits: &[u8], pos: &mut usize, count: usize| -> Option<u32> {
        if *pos + count > bits.len() {
            return None;
        }
        let mut val = 0u32;
        for i in 0..count {
            val = (val << 1) | (bits[*pos + i] as u32);
        }
        *pos += count;
        Some(val)
    };

    // Read mode indicator (4 bits)
    let mode = match read_bits(&bits, &mut pos, 4) {
        Some(m) => m,
        None => return Ok(Vec::new()), // terminator / empty
    };

    if mode == 0 {
        // Terminator
        return Ok(Vec::new());
    }

    if mode != 0b0100 {
        // Only byte mode supported in this implementation
        return Err(Error::DecodeFailed);
    }

    // Character count (8 bits for versions 1-9 in byte mode)
    let char_count = match read_bits(&bits, &mut pos, 8) {
        Some(c) => c as usize,
        None => return Err(Error::DecodeFailed),
    };

    // Read char_count bytes
    let mut message = Vec::with_capacity(char_count);
    for _ in 0..char_count {
        match read_bits(&bits, &mut pos, 8) {
            Some(byte) => message.push(byte as u8),
            None => return Err(Error::DecodeFailed),
        }
    }

    Ok(message)
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::matrix;

    #[test]
    fn test_version_from_size() {
        assert_eq!(version_from_size(21).unwrap(), Version::V1);
        assert_eq!(version_from_size(25).unwrap(), Version::V2);
        assert_eq!(version_from_size(57).unwrap(), Version::V10);
        assert!(version_from_size(20).is_err());
        assert!(version_from_size(22).is_err());
    }

    #[test]
    fn test_roundtrip_hello_world() {
        let msg = b"Hello, world!";
        let encoded = matrix::encode(msg, Ecl::M).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for 'Hello, world!' at ECL-M");
    }

    #[test]
    fn test_roundtrip_v1_h() {
        // V1-H has 9 data codewords; payload <= 7 bytes (with 2-byte overhead)
        let msg = b"Hello!!";
        let encoded = matrix::encode_with_version(msg, Version::V1, Ecl::H).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for V1-H");
    }

    #[test]
    fn test_roundtrip_v5_h() {
        // V5-H supports ~44 bytes of payload
        let msg = b"The quick brown fox jumps";
        let encoded = matrix::encode_with_version(msg, Version::V5, Ecl::H).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for V5-H");
    }

    #[test]
    fn test_roundtrip_v10_h() {
        // V10-H supports ~120 bytes of payload
        let msg = b"This is a longer message to test V10-H roundtrip!";
        let encoded = matrix::encode_with_version(msg, Version::V10, Ecl::H).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for V10-H");
    }

    #[test]
    fn test_roundtrip_all_ecl_levels() {
        let msg = b"Test message";
        for &ecl in &[Ecl::L, Ecl::M, Ecl::Q, Ecl::H] {
            let encoded = matrix::encode(msg, ecl).unwrap();
            let decoded = decode(&encoded).unwrap();
            assert_eq!(
                decoded, msg,
                "roundtrip failed for ECL {:?}",
                ecl
            );
        }
    }

    #[test]
    fn test_roundtrip_v1_l() {
        let msg = b"Hello, world!";
        let encoded = matrix::encode_with_version(msg, Version::V1, Ecl::L).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for V1-L");
    }

    #[test]
    fn test_roundtrip_empty_message() {
        // Empty message: just mode + count + terminator
        let msg = b"";
        // Need a version that can hold this tiny payload
        let encoded = matrix::encode(msg, Ecl::L).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, msg, "roundtrip failed for empty message");
    }

    #[test]
    fn test_format_info_roundtrip() {
        // Verify that format info can be read back correctly for all ECL + mask combinations
        for &ecl in &[Ecl::L, Ecl::M, Ecl::Q, Ecl::H] {
            // Encode a message and verify ECL can be decoded back
            let msg = b"Hi";
            let encoded = matrix::encode(msg, ecl).unwrap();
            let size = encoded.width();
            let (decoded_ecl, _mask) = read_format_info(&encoded, size).unwrap();
            assert_eq!(decoded_ecl, ecl, "format info ECL mismatch for {:?}", ecl);
        }
    }
}
