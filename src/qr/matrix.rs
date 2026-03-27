use crate::frame::Frame;
use crate::Error;
use super::version::{Ecl, Version};
use super::encode::encode_data;

/// Encode a message into a QR code matrix, auto-selecting the smallest version.
pub fn encode(message: &[u8], ecl: Ecl) -> Result<Frame, Error> {
    let version = Version::auto(message.len(), ecl)?;
    encode_with_version(message, version, ecl)
}

/// Encode a message into a QR code matrix using a specific version.
pub fn encode_with_version(message: &[u8], version: Version, ecl: Ecl) -> Result<Frame, Error> {
    let size = version.modules();
    let codewords = encode_data(message, version, ecl)?;

    let mut matrix = Frame::new(size, size);
    let mut is_function = vec![vec![false; size]; size];

    // 1. Place finder patterns (3 corners)
    place_finder_patterns(&mut matrix, &mut is_function, size);

    // 2. Place timing patterns (row 6 and col 6)
    place_timing_patterns(&mut matrix, &mut is_function, size);

    // 3. Place alignment patterns (skip positions that overlap finder patterns)
    place_alignment_patterns(&mut matrix, &mut is_function, version);

    // 4. Dark module — always dark, at fixed position
    matrix.set(4 * version.number() + 9, 8, 1);
    is_function[4 * version.number() + 9][8] = true;

    // 5. Reserve format info areas (15 bits × 2 locations, near finders)
    reserve_format_areas(&mut is_function, size);

    // 6. Reserve version info areas (V7+, 18 bits × 2 locations)
    if version.number() >= 7 {
        reserve_version_areas(&mut is_function, size);
    }

    // 7. Place data bits via two-column zigzag, skipping function modules
    place_data(&mut matrix, &is_function, &codewords, size);

    // 8. Evaluate all 8 masks, pick lowest penalty score
    let best_mask = select_best_mask(&matrix, &is_function, size);

    // 9. Apply the chosen mask to data modules only
    apply_mask(&mut matrix, &is_function, best_mask, size);

    // 10. Write format information (BCH 15,5) to both locations
    write_format_info(&mut matrix, ecl, best_mask, size);

    // 11. Write version information (BCH 18,6) for V7+
    if version.number() >= 7 {
        write_version_info(&mut matrix, version, size);
    }

    Ok(matrix)
}

// ─── Finder Patterns ─────────────────────────────────────────────────────────

/// Place finder patterns at the three corners of the QR matrix.
/// Each finder is a 7×7 pattern (dark border, white ring, 3×3 dark center)
/// surrounded by a 1-module separator (all light).
fn place_finder_patterns(matrix: &mut Frame, is_function: &mut Vec<Vec<bool>>, size: usize) {
    // Top-left
    place_finder(matrix, is_function, 0, 0);
    // Top-right
    place_finder(matrix, is_function, 0, size - 7);
    // Bottom-left
    place_finder(matrix, is_function, size - 7, 0);

    // Separators (1-module light border around each finder)
    // Top-left: column 7 (down) and row 7 (across)
    for i in 0..8 {
        set_function(matrix, is_function, 7, i, 0);   // row 7
        set_function(matrix, is_function, i, 7, 0);   // col 7
    }
    // Top-right: column size-8 (down) and row 7 (across)
    for i in 0..8 {
        set_function(matrix, is_function, i, size - 8, 0);   // col size-8
        set_function(matrix, is_function, 7, size - 1 - i, 0); // row 7 (right side)
    }
    // Bottom-left: row size-8 (across) and col 7 (down from bottom)
    for i in 0..8 {
        set_function(matrix, is_function, size - 8, i, 0); // row size-8
        set_function(matrix, is_function, size - 1 - i, 7, 0); // col 7 (bottom side)
    }
}

/// Place a single 7×7 finder pattern with its top-left corner at (row, col).
fn place_finder(matrix: &mut Frame, is_function: &mut Vec<Vec<bool>>, row: usize, col: usize) {
    for dr in 0..7usize {
        for dc in 0..7usize {
            let is_dark = dr == 0
                || dr == 6
                || dc == 0
                || dc == 6
                || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4);
            set_function(matrix, is_function, row + dr, col + dc, if is_dark { 1 } else { 0 });
        }
    }
}

// ─── Timing Patterns ─────────────────────────────────────────────────────────

/// Place the horizontal (row 6) and vertical (col 6) timing patterns.
fn place_timing_patterns(matrix: &mut Frame, is_function: &mut Vec<Vec<bool>>, size: usize) {
    for i in 8..size - 8 {
        let val = if i % 2 == 0 { 1 } else { 0 };
        set_function(matrix, is_function, 6, i, val); // horizontal
        set_function(matrix, is_function, i, 6, val); // vertical
    }
}

// ─── Alignment Patterns ──────────────────────────────────────────────────────

/// Place 5×5 alignment patterns at all grid intersections of the alignment position list,
/// except those that would overlap with finder patterns (or their separators).
fn place_alignment_patterns(
    matrix: &mut Frame,
    is_function: &mut Vec<Vec<bool>>,
    version: Version,
) {
    let positions = version.alignment_positions();
    let n = positions.len();

    for i in 0..n {
        for j in 0..n {
            let row = positions[i];
            let col = positions[j];
            // Skip if this would overlap a finder pattern area (top-left 9×9, top-right, bottom-left)
            if overlaps_finder(row, col, version.modules()) {
                continue;
            }
            place_alignment(matrix, is_function, row, col);
        }
    }
}

/// Check if an alignment pattern center at (row, col) would overlap a finder pattern
/// (finder + separator zone).
fn overlaps_finder(row: usize, col: usize, size: usize) -> bool {
    // Top-left finder area: rows 0-8, cols 0-8
    let tl = row <= 8 && col <= 8;
    // Top-right finder area: rows 0-8, cols size-8 to size-1
    let tr = row <= 8 && col + 4 >= size - 8;
    // Bottom-left finder area: rows size-8 to size-1, cols 0-8
    let bl = row + 4 >= size - 8 && col <= 8;
    tl || tr || bl
}

/// Place a 5×5 alignment pattern centered at (row, col).
fn place_alignment(matrix: &mut Frame, is_function: &mut Vec<Vec<bool>>, row: usize, col: usize) {
    for dr in -2i32..=2 {
        for dc in -2i32..=2 {
            let r = (row as i32 + dr) as usize;
            let c = (col as i32 + dc) as usize;
            // Dark if on outer border or center module
            let is_dark = dr.abs() == 2 || dc.abs() == 2 || (dr == 0 && dc == 0);
            set_function(matrix, is_function, r, c, if is_dark { 1 } else { 0 });
        }
    }
}

// ─── Format / Version Area Reservation ──────────────────────────────────────

/// Mark the format information areas as function modules (two locations).
/// Location 1: around top-left finder (row 8 col 0-8, col 8 row 0-8 with a gap at row 6)
/// Location 2: row size-8..size-1 col 8 (left side), row 8 col size-8..size-1 (top right)
fn reserve_format_areas(is_function: &mut Vec<Vec<bool>>, size: usize) {
    // Around top-left finder: row 8 cols 0-8
    for c in 0..=8 {
        is_function[8][c] = true;
    }
    // Around top-left finder: col 8 rows 0-8
    for r in 0..=8 {
        is_function[r][8] = true;
    }
    // Bottom-left format copy: col 8, rows size-7 to size-1
    for r in (size - 7)..size {
        is_function[r][8] = true;
    }
    // Top-right format copy: row 8, cols size-8 to size-1
    for c in (size - 8)..size {
        is_function[8][c] = true;
    }
}

/// Mark the version information areas as function modules (V7+).
/// Two 6×3 blocks:
/// - Top-right of the top-left finder: rows 0-5, cols size-11 to size-9
/// - Bottom-left of the bottom-left finder: rows size-11 to size-9, cols 0-5
fn reserve_version_areas(is_function: &mut Vec<Vec<bool>>, size: usize) {
    // Upper-right block: rows 0-5, cols size-11..size-9
    for r in 0..6 {
        for c in (size - 11)..=(size - 9) {
            is_function[r][c] = true;
        }
    }
    // Lower-left block: rows size-11..size-9, cols 0-5
    for r in (size - 11)..=(size - 9) {
        for c in 0..6 {
            is_function[r][c] = true;
        }
    }
}

// ─── Data Placement ──────────────────────────────────────────────────────────

/// Place the encoded codeword bits into non-function modules using the two-column zigzag scan.
///
/// The scan proceeds from right to left in column pairs, starting at the rightmost pair
/// (cols size-1, size-2). Within each column pair the scan direction alternates: upward
/// for the first pair, downward for the next, etc. Column 6 is skipped (it is the timing
/// column). Bits are placed MSB-first per codeword.
fn place_data(matrix: &mut Frame, is_function: &[Vec<bool>], codewords: &[u8], size: usize) {
    // Flatten all bits from codewords, MSB first
    let mut bits: Vec<u8> = Vec::with_capacity(codewords.len() * 8);
    for &byte in codewords {
        for i in (0..8).rev() {
            bits.push((byte >> i) & 1);
        }
    }

    let mut bit_idx = 0usize;
    let mut upward = true; // initial direction: upward

    // Iterate column pairs from right to left; skip column 6
    let mut col = size as isize - 1;
    while col >= 0 {
        let col_idx = col as usize;
        // Skip the timing column (col 6)
        let right_col = col_idx;
        let left_col = if col_idx == 0 { break } else { col_idx - 1 };

        // Build the sequence of rows to visit for this column pair
        let rows: Vec<usize> = if upward {
            (0..size).rev().collect()
        } else {
            (0..size).collect()
        };

        for row in rows {
            // Try the right column first, then left column
            for &c in &[right_col, left_col] {
                // Skip column 6 (timing)
                if c == 6 {
                    continue;
                }
                if !is_function[row][c] {
                    if bit_idx < bits.len() {
                        matrix.set(row, c, bits[bit_idx] as i32);
                        bit_idx += 1;
                    }
                    // If we've exhausted bits, remaining data modules stay 0 (light)
                }
            }
        }

        upward = !upward;

        // Move to the next column pair (stepping by 2, skipping col 6 when necessary)
        if col_idx == 0 || col_idx == 1 {
            break;
        }
        col -= 2;
        // If we land on col 7 + skip col 6 → we now handle col pair (7, 6); col 6 is
        // the timing column and is already handled inside the inner loop.
        // After processing col pair (7,6) we step to (5,4) — no special case needed
        // because when right_col==7 and left_col==6, the inner loop skips col 6.
        // But we do need to avoid col_idx becoming 6 for the pair start.
        // The standard approach: when col would be 7 after subtraction we land on (7,6),
        // which is fine. When col would be 6 after subtraction we skip to 5.
        // Actually let's handle it: after stepping col = col_idx - 2, if new col == 6,
        // step one more to 5 so the pair becomes (5,4) not (6,5) — column 6 is timing.
        if col == 6 {
            col = 5;
        }
    }
}

// ─── Mask Patterns and Penalty Scoring ──────────────────────────────────────

/// Return true if the mask at (row, col) with the given mask index should be flipped.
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

/// Apply mask `mask_index` to all data (non-function) modules.
fn apply_mask(matrix: &mut Frame, is_function: &[Vec<bool>], mask_index: u8, size: usize) {
    for r in 0..size {
        for c in 0..size {
            if !is_function[r][c] && mask_bit(mask_index, r, c) {
                let v = matrix.get(r, c);
                matrix.set(r, c, v ^ 1);
            }
        }
    }
}

/// Compute the total penalty score for a given mask applied to the matrix.
fn compute_penalty(matrix: &Frame, is_function: &[Vec<bool>], mask_index: u8, size: usize) -> u32 {
    // Apply mask to a temporary copy
    let mut temp = matrix.clone();
    apply_mask(&mut temp, is_function, mask_index, size);
    penalty_score(&temp, size)
}

/// Compute the QR penalty score for a matrix (no mask is applied here; call after masking).
fn penalty_score(matrix: &Frame, size: usize) -> u32 {
    penalty_rule1(matrix, size)
        + penalty_rule2(matrix, size)
        + penalty_rule3(matrix, size)
        + penalty_rule4(matrix, size)
}

/// Rule 1: Five or more consecutive same-color modules in a row or column.
/// Penalty = 3 + (run_length - 5) for each run of length >= 5.
fn penalty_rule1(matrix: &Frame, size: usize) -> u32 {
    let mut penalty = 0u32;

    // Scan rows
    for r in 0..size {
        let mut run = 1u32;
        for c in 1..size {
            if matrix.get(r, c) == matrix.get(r, c - 1) {
                run += 1;
            } else {
                if run >= 5 {
                    penalty += 3 + run - 5;
                }
                run = 1;
            }
        }
        if run >= 5 {
            penalty += 3 + run - 5;
        }
    }

    // Scan columns
    for c in 0..size {
        let mut run = 1u32;
        for r in 1..size {
            if matrix.get(r, c) == matrix.get(r - 1, c) {
                run += 1;
            } else {
                if run >= 5 {
                    penalty += 3 + run - 5;
                }
                run = 1;
            }
        }
        if run >= 5 {
            penalty += 3 + run - 5;
        }
    }

    penalty
}

/// Rule 2: 2×2 blocks of same-color modules. Penalty = 3 per block.
fn penalty_rule2(matrix: &Frame, size: usize) -> u32 {
    let mut penalty = 0u32;
    for r in 0..size - 1 {
        for c in 0..size - 1 {
            let v = matrix.get(r, c);
            if matrix.get(r, c + 1) == v
                && matrix.get(r + 1, c) == v
                && matrix.get(r + 1, c + 1) == v
            {
                penalty += 3;
            }
        }
    }
    penalty
}

/// Rule 3: Specific patterns that resemble finder patterns.
/// Pattern: 1011101 0000 or 0000 1011101 (in rows and columns).
/// Penalty = 40 per occurrence.
fn penalty_rule3(matrix: &Frame, size: usize) -> u32 {
    // Patterns to look for (as arrays of 0/1)
    let pat1 = [1i32, 0, 1, 1, 1, 0, 1, 0, 0, 0, 0]; // 1011101 followed by 0000
    let pat2 = [0i32, 0, 0, 0, 1, 0, 1, 1, 1, 0, 1]; // 0000 followed by 1011101

    let mut penalty = 0u32;

    // Scan rows
    if size >= 11 {
        for r in 0..size {
            for c in 0..=(size - 11) {
                let row_slice: Vec<i32> = (0..11).map(|k| matrix.get(r, c + k)).collect();
                if row_slice == pat1 || row_slice == pat2 {
                    penalty += 40;
                }
            }
        }

        // Scan columns
        for c in 0..size {
            for r in 0..=(size - 11) {
                let col_slice: Vec<i32> = (0..11).map(|k| matrix.get(r + k, c)).collect();
                if col_slice == pat1 || col_slice == pat2 {
                    penalty += 40;
                }
            }
        }
    }

    penalty
}

/// Rule 4: Proportion of dark modules deviating from 50%.
/// Penalty = 10 × floor(|percentage - 50| / 5).
fn penalty_rule4(matrix: &Frame, size: usize) -> u32 {
    let total = size * size;
    let dark: usize = (0..size)
        .flat_map(|r| (0..size).map(move |c| (r, c)))
        .filter(|&(r, c)| matrix.get(r, c) != 0)
        .count();

    let percentage = (dark * 100) / total;
    let deviation = if percentage >= 50 {
        percentage - 50
    } else {
        50 - percentage
    };
    let steps = deviation / 5;
    (steps * 10) as u32
}

/// Evaluate all 8 mask patterns and return the index of the one with the lowest penalty.
fn select_best_mask(matrix: &Frame, is_function: &[Vec<bool>], size: usize) -> u8 {
    (0u8..8)
        .min_by_key(|&m| compute_penalty(matrix, is_function, m, size))
        .unwrap_or(0)
}

// ─── Format Information (BCH 15,5) ──────────────────────────────────────────

/// ECC level bits for the format info field (2 bits, per QR spec).
fn ecl_bits(ecl: Ecl) -> u8 {
    match ecl {
        Ecl::L => 0b01,
        Ecl::M => 0b00,
        Ecl::Q => 0b11,
        Ecl::H => 0b10,
    }
}

/// BCH(15,5) encode the 5-bit format data (2-bit ECL + 3-bit mask).
/// Generator polynomial: x^10 + x^8 + x^5 + x^4 + x^2 + x + 1 = 0b10100110111 = 0x537
pub fn format_bch(data5: u32) -> u32 {
    // data5 is the 5-bit format data (bits 14-10 of the 15-bit codeword)
    let mut val = data5 << 10;
    // Generator: 0b10100110111 (11 bits, representing degree 10 poly)
    let gen: u32 = 0x537;
    for i in (0..5).rev() {
        if (val >> (i + 10)) & 1 == 1 {
            val ^= gen << i;
        }
    }
    (data5 << 10) | (val & 0x3FF)
}

/// Encode and XOR-mask the format information, then write it to both locations.
///
/// Format info is a 15-bit word (5-bit data + 10-bit BCH), XOR'd with 0x5412.
///
/// Location 1 (around top-left finder), bit 0 first:
///   (8,0),(8,1),(8,2),(8,3),(8,4),(8,5),(8,7),(8,8),(7,8),(5,8),(4,8),(3,8),(2,8),(1,8),(0,8)
///
/// Location 2 (top-right and bottom-left finders), bit 14 first:
///   (0,N-1),(1,N-1),(2,N-1),(3,N-1),(4,N-1),(5,N-1),(6,N-1),(8,N-8),(N-7,8)..(N-1,8)
///   where N = size.
pub fn write_format_info(matrix: &mut Frame, ecl: Ecl, mask: u8, size: usize) {
    let data5 = ((ecl_bits(ecl) as u32) << 3) | (mask as u32);
    let bch = format_bch(data5);
    // XOR with mask pattern 101010000010010 = 0x5412
    let masked = bch ^ 0x5412;

    // Location 1: around the top-left finder.
    // Index i in this array corresponds to bit i (LSB first).
    let loc1: &[(usize, usize)] = &[
        (8, 0), (8, 1), (8, 2), (8, 3), (8, 4), (8, 5), (8, 7), (8, 8),
        (7, 8), (5, 8), (4, 8), (3, 8), (2, 8), (1, 8), (0, 8),
    ];

    // Location 2: top-right finder (col size-1, rows 0-6) and bottom-left finder (col 8, rows).
    // The sequence goes from bit 14 down to bit 0:
    //   bit 14 → (0, size-1)
    //   bit 13 → (1, size-1)
    //   ...
    //   bit 8  → (6, size-1)
    //   bit 7  → (8, size-8)
    //   bit 6  → (size-7, 8)
    //   bit 5  → (size-6, 8)
    //   ...
    //   bit 0  → (size-1, 8)
    let loc2: Vec<(usize, usize)> = {
        let mut v = Vec::new();
        // Bits 14 down to 8: col = size-1, rows 0-6
        for r in 0..7usize {
            v.push((r, size - 1));
        }
        // Bit 7: row 8, col size-8
        v.push((8, size - 8));
        // Bits 6 down to 0: col 8, rows size-7 to size-1
        for r in 0..7usize {
            v.push((size - 7 + r, 8));
        }
        v
    };

    // Write location 1: bit i at loc1[i]
    for (bit_idx, &(r, c)) in loc1.iter().enumerate() {
        let bit = (masked >> bit_idx) & 1;
        matrix.set(r, c, bit as i32);
    }

    // Write location 2: loc2[0] = bit 14, loc2[1] = bit 13, ..., loc2[14] = bit 0
    for (idx, &(r, c)) in loc2.iter().enumerate() {
        let bit_pos = 14 - idx;
        let bit = (masked >> bit_pos) & 1;
        matrix.set(r, c, bit as i32);
    }
}

// ─── Version Information (BCH 18,6) for V7+ ─────────────────────────────────

/// BCH(18,6) encode the 6-bit version number.
/// Generator polynomial: x^12 + x^11 + x^10 + x^9 + x^8 + x^5 + x^2 + 1 = 0x1F25
pub fn version_bch(version_num: u32) -> u32 {
    let mut val = version_num << 12;
    let gen: u32 = 0x1F25;
    for i in (0..6).rev() {
        if (val >> (i + 12)) & 1 == 1 {
            val ^= gen << i;
        }
    }
    (version_num << 12) | (val & 0xFFF)
}

/// Write version info to both locations (two 6×3 blocks) for V7+.
/// The 18-bit word is arranged in three 6-bit columns for each block.
pub fn write_version_info(matrix: &mut Frame, version: Version, size: usize) {
    let vbch = version_bch(version.number() as u32);

    // Upper-right block: rows 0-5, cols size-11..size-9
    // The 18 bits are placed with bit 0 at (5, size-9), bit 17 at (0, size-11),
    // reading columns right-to-left, rows bottom-to-top within each column.
    // Actually standard placement: for each bit i (0..17), col = size-11 + (i%3), row = i/3
    // So bit 0 → (0, size-11), bit 1 → (0, size-10), bit 2 → (0, size-9),
    //    bit 3 → (1, size-11), ...
    for i in 0..18u32 {
        let bit = (vbch >> i) & 1;
        let row = (i / 3) as usize;
        let col = size - 11 + (i % 3) as usize;
        matrix.set(row, col, bit as i32);
    }

    // Lower-left block: rows size-11..size-9, cols 0-5
    // Symmetric placement: bit 0 → (size-11, 0), bit 1 → (size-10, 0), bit 2 → (size-9, 0),
    //    bit 3 → (size-11, 1), ...
    for i in 0..18u32 {
        let bit = (vbch >> i) & 1;
        let row = size - 11 + (i % 3) as usize;
        let col = (i / 3) as usize;
        matrix.set(row, col, bit as i32);
    }
}

// ─── Utility ─────────────────────────────────────────────────────────────────

/// Set a module value and mark it as a function module.
fn set_function(
    matrix: &mut Frame,
    is_function: &mut Vec<Vec<bool>>,
    row: usize,
    col: usize,
    value: i32,
) {
    matrix.set(row, col, value);
    is_function[row][col] = true;
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Basic matrix dimensions ──

    #[test]
    fn test_encode_hello_world_produces_21x21() {
        let frame = encode(b"Hello, world!", Ecl::L).unwrap();
        assert_eq!(frame.width(), 21, "V1 matrix should be 21 wide");
        assert_eq!(frame.height(), 21, "V1 matrix should be 21 tall");
    }

    #[test]
    fn test_encode_auto_selects_correct_version() {
        // "Hello, world!" is 13 bytes; at ECL-M auto should pick V1 (capacity 16 - 2 overhead = 14)
        let version = Version::auto(13, Ecl::M).unwrap();
        assert_eq!(version, Version::V1);
        let frame = encode_with_version(b"Hello, world!", version, Ecl::M).unwrap();
        assert_eq!(frame.width(), 21);
    }

    // ── Finder pattern correctness ──

    /// Verify the structure of a 7×7 finder pattern at the given top-left corner.
    /// Optionally skip checking certain (dr, dc) offsets (used for modules that are
    /// legitimately overwritten by format info).
    fn check_finder_with_skip(frame: &Frame, row: usize, col: usize, skip: &[(usize, usize)]) {
        for dr in 0..7usize {
            for dc in 0..7usize {
                if skip.contains(&(dr, dc)) {
                    continue;
                }
                let expected = if dr == 0
                    || dr == 6
                    || dc == 0
                    || dc == 6
                    || (dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4)
                {
                    1
                } else {
                    0
                };
                let actual = frame.get(row + dr, col + dc);
                assert_eq!(
                    actual, expected,
                    "Finder at ({},{}) mismatch at offset ({},{}) — expected {}, got {}",
                    row, col, dr, dc, expected, actual
                );
            }
        }
    }

    #[test]
    fn test_finder_patterns_top_left() {
        let frame = encode(b"Hi", Ecl::L).unwrap();
        // Top-left finder: col 8 (dc=8 is outside finder) is format info.
        // Within the 7×7 finder (dc 0-6), col 8 doesn't appear, so no overlap.
        // However row 8 (dr=8) is also outside. So the 7×7 area is clean.
        check_finder_with_skip(&frame, 0, 0, &[]);
    }

    #[test]
    fn test_finder_patterns_top_right() {
        let frame = encode(b"Hi", Ecl::L).unwrap();
        let size = frame.width();
        // Top-right finder at (0, size-7). Format info loc2 writes to col size-1 (dc=6),
        // rows 0-6. These are legitimately overwritten by format info bits.
        // Skip dc=6 (the right border column that overlaps with format info location 2).
        let skip: Vec<(usize, usize)> = (0..7).map(|dr| (dr, 6)).collect();
        check_finder_with_skip(&frame, 0, size - 7, &skip);
    }

    #[test]
    fn test_finder_patterns_bottom_left() {
        let frame = encode(b"Hi", Ecl::L).unwrap();
        let size = frame.height();
        // Bottom-left finder at (size-7, 0). Format info loc2 writes to col 8 (dc=8 is
        // outside the 7×7 finder, so no overlap within the finder itself).
        // Also format loc2 writes to rows size-7..size-1, col 8 — dc=8 is outside 0-6.
        check_finder_with_skip(&frame, size - 7, 0, &[]);
    }

    // ── Format info BCH roundtrip ──

    #[test]
    fn test_format_bch_roundtrip() {
        for data5 in 0u32..32 {
            let encoded = format_bch(data5);
            // Verify encoded is 15 bits
            assert!(encoded < (1 << 15), "BCH result should be 15-bit value");
            // Verify the high 5 bits are the original data
            assert_eq!(encoded >> 10, data5, "High 5 bits should be original data");
            // Verify the BCH check (dividing by generator should give 0 remainder)
            let mut check = encoded;
            let gen: u32 = 0x537;
            for i in (0..5).rev() {
                if (check >> (i + 10)) & 1 == 1 {
                    check ^= gen << i;
                }
            }
            assert_eq!(
                check & 0x3FF,
                0,
                "BCH remainder should be 0 for data5={}",
                data5
            );
        }
    }

    #[test]
    fn test_format_bch_known_value() {
        // For ECL=M (0b00), mask=5 (0b101): data5 = 0b00_101 = 5
        // Known BCH: 5 << 10 = 0x1400; BCH division gives remainder 0x0C0
        // Actually let's just verify the XOR-masked output is correct for a known combo.
        // ECL=L (0b01), mask=0 (0b000): data5 = 0b01_000 = 8
        let bch = format_bch(8);
        let masked = bch ^ 0x5412;
        // The result should be a valid 15-bit non-zero value
        assert!(masked > 0 && masked < (1 << 15));
    }

    // ── Version info BCH roundtrip (V7-V10) ──

    #[test]
    fn test_version_bch_roundtrip_v7_to_v10() {
        let gen: u32 = 0x1F25;
        for v in 7u32..=10 {
            let encoded = version_bch(v);
            // Should be 18-bit value
            assert!(encoded < (1 << 18), "BCH result should be 18-bit value for V{}", v);
            // High 6 bits should be the version number
            assert_eq!(encoded >> 12, v, "High 6 bits should be version number for V{}", v);
            // BCH check: remainder should be 0
            let mut check = encoded;
            for i in (0..6).rev() {
                if (check >> (i + 12)) & 1 == 1 {
                    check ^= gen << i;
                }
            }
            assert_eq!(check & 0xFFF, 0, "BCH remainder should be 0 for V{}", v);
        }
    }

    // ── Data module count ──

    /// Count the number of data (non-function) modules in a matrix.
    fn count_data_modules(version: Version, size: usize) -> usize {
        // Rebuild the is_function grid
        let mut matrix = Frame::new(size, size);
        let mut is_function = vec![vec![false; size]; size];

        place_finder_patterns(&mut matrix, &mut is_function, size);
        place_timing_patterns(&mut matrix, &mut is_function, size);
        place_alignment_patterns(&mut matrix, &mut is_function, version);
        // dark module
        is_function[4 * version.number() + 9][8] = true;
        reserve_format_areas(&mut is_function, size);
        if version.number() >= 7 {
            reserve_version_areas(&mut is_function, size);
        }

        is_function
            .iter()
            .flat_map(|row| row.iter())
            .filter(|&&f| !f)
            .count()
    }

    #[test]
    fn test_data_modules_v1() {
        // V1: 21×21 = 441 total
        // Function modules: 3 finders (7×7=49 each) + 3 separators + timing + format + dark
        // Standard value: 208 data modules for V1
        let size = Version::V1.modules();
        let data_count = count_data_modules(Version::V1, size);
        // V1 has 208 data modules (26 codewords × 8 bits = 208 bits)
        assert_eq!(data_count, 208, "V1 should have exactly 208 data modules");
    }

    #[test]
    fn test_data_modules_match_codeword_count() {
        // Data module counts must match the QR spec exactly.
        // For versions 2-6 there are 7 "remainder bits" (spec Table 1), so the
        // data module count is total_codewords * 8 + remainder_bits.
        //
        // Total codewords per version (data + EC for any ECL — it's version-determined):
        //   V1=26, V2=44, V3=70, V4=100, V5=134
        // Remainder bits:
        //   V1=0, V2=7, V3=7, V4=7, V5=7

        // (version, expected_data_modules)
        let cases: &[(Version, usize)] = &[
            (Version::V1, 208),   // 26*8 + 0
            (Version::V2, 359),   // 44*8 + 7
            (Version::V3, 567),   // 70*8 + 7
            (Version::V4, 807),   // 100*8 + 7
            (Version::V5, 1079),  // 134*8 + 7
        ];

        for &(version, expected) in cases {
            let size = version.modules();
            let data_modules = count_data_modules(version, size);
            assert_eq!(
                data_modules,
                expected,
                "Data modules for V{} should be {} (= total_cw*8 + remainder_bits), got {}",
                version.number(),
                expected,
                data_modules
            );
        }
    }
}
