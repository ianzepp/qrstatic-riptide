/// GF(2^8) exp and log tables, computed at compile time via const fn.
const PRIMITIVE_POLY: u16 = 0x11D;

/// Precomputed EXP table: EXP[i] = α^i in GF(2^8)
const EXP: [u8; 512] = {
    let mut exp = [0u8; 512];
    let mut val: u16 = 1;
    let mut i = 0;
    while i < 512 {
        exp[i] = val as u8;
        val <<= 1;
        if val >= 256 {
            val ^= PRIMITIVE_POLY;
        }
        // wrap: α^255 = 1, so the table repeats
        if i == 254 {
            val = 1;
        }
        i += 1;
    }
    exp
};

/// Precomputed LOG table: LOG[α^i] = i
const LOG: [u8; 256] = {
    let mut log = [0u8; 256];
    let mut i = 0;
    while i < 255 {
        log[EXP[i] as usize] = i as u8;
        i += 1;
    }
    // LOG[0] is undefined; we store 0 as sentinel
    log
};

pub struct GF;

impl GF {
    /// Multiply two elements in GF(2^8).
    pub fn mul(a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 {
            return 0;
        }
        let log_sum = (LOG[a as usize] as u16 + LOG[b as usize] as u16) % 255;
        EXP[log_sum as usize]
    }

    /// Divide a by b in GF(2^8). Panics if b == 0.
    pub fn div(a: u8, b: u8) -> u8 {
        assert!(b != 0, "division by zero in GF(2^8)");
        if a == 0 {
            return 0;
        }
        let log_diff = (LOG[a as usize] as u16 + 255 - LOG[b as usize] as u16) % 255;
        EXP[log_diff as usize]
    }

    /// Multiplicative inverse of a in GF(2^8). Panics if a == 0.
    pub fn inv(a: u8) -> u8 {
        assert!(a != 0, "inverse of zero in GF(2^8)");
        EXP[(255 - LOG[a as usize] as u16) as usize]
    }

    /// Raise a to the power n in GF(2^8).
    pub fn pow(a: u8, n: u8) -> u8 {
        if a == 0 {
            return 0;
        }
        let log_prod = (LOG[a as usize] as u16 * n as u16) % 255;
        EXP[log_prod as usize]
    }

    /// Addition in GF(2^8) is XOR.
    pub fn add(a: u8, b: u8) -> u8 {
        a ^ b
    }

    /// α^i (generator element raised to power i).
    pub fn exp(i: u8) -> u8 {
        EXP[i as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mul_identity() {
        for i in 0..=255u8 {
            assert_eq!(GF::mul(i, 1), i);
            assert_eq!(GF::mul(1, i), i);
        }
    }

    #[test]
    fn test_mul_zero() {
        for i in 0..=255u8 {
            assert_eq!(GF::mul(i, 0), 0);
            assert_eq!(GF::mul(0, i), 0);
        }
    }

    #[test]
    fn test_mul_inverse() {
        // Verify the inverse relationship: a * inv(a) == 1
        for i in 1..=255u8 {
            let inv = GF::inv(i);
            assert_eq!(GF::mul(i, inv), 1, "failed for {}", i);
        }
    }

    #[test]
    fn test_add_is_xor() {
        assert_eq!(GF::add(0xFF, 0xFF), 0);
        assert_eq!(GF::add(0xAB, 0x00), 0xAB);
    }

    #[test]
    fn test_pow() {
        // α^0 = 1
        assert_eq!(GF::pow(2, 0), 1);
        // α^8 should wrap via primitive polynomial
        assert_eq!(GF::pow(2, 8), (PRIMITIVE_POLY & 0xFF) as u8);
    }

    #[test]
    fn test_div_roundtrip() {
        for a in 1..=255u8 {
            for b in 1..=255u8 {
                let product = GF::mul(a, b);
                assert_eq!(GF::div(product, b), a);
            }
        }
    }
}
