use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Version {
    V1,
    V2,
    V3,
    V4,
    V5,
    V6,
    V7,
    V8,
    V9,
    V10,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ecl {
    L,
    M,
    Q,
    H,
}

impl Version {
    /// Number of modules per side for this version.
    pub fn modules(&self) -> usize {
        let n = self.number();
        17 + 4 * n
    }

    /// Version number (1-10).
    pub fn number(&self) -> usize {
        match self {
            Version::V1 => 1,
            Version::V2 => 2,
            Version::V3 => 3,
            Version::V4 => 4,
            Version::V5 => 5,
            Version::V6 => 6,
            Version::V7 => 7,
            Version::V8 => 8,
            Version::V9 => 9,
            Version::V10 => 10,
        }
    }

    /// From version number (1-10).
    pub fn from_number(n: usize) -> Result<Version, Error> {
        match n {
            1 => Ok(Version::V1),
            2 => Ok(Version::V2),
            3 => Ok(Version::V3),
            4 => Ok(Version::V4),
            5 => Ok(Version::V5),
            6 => Ok(Version::V6),
            7 => Ok(Version::V7),
            8 => Ok(Version::V8),
            9 => Ok(Version::V9),
            10 => Ok(Version::V10),
            _ => Err(Error::InvalidVersion(n as u8)),
        }
    }

    /// Select the smallest version that fits the payload at the given ECC level.
    pub fn auto(payload_len: usize, ecl: Ecl) -> Result<Version, Error> {
        for version in [
            Version::V1,
            Version::V2,
            Version::V3,
            Version::V4,
            Version::V5,
            Version::V6,
            Version::V7,
            Version::V8,
            Version::V9,
            Version::V10,
        ] {
            if version.data_codewords(ecl) >= payload_len + 2 {
                // +2 for mode indicator byte + char count byte overhead (conservative)
                return Ok(version);
            }
        }
        Err(Error::PayloadTooLarge {
            max_bytes: Version::V10.data_codewords(ecl),
            got: payload_len,
        })
    }

    /// Number of data codewords available at this version and ECC level.
    /// Source: QR code specification, Table 9.
    pub fn data_codewords(&self, ecl: Ecl) -> usize {
        // (version - 1, ecl_index): [L, M, Q, H]
        // Data codewords = total codewords - ec codewords
        match (self.number(), ecl) {
            // Version 1: 26 total codewords
            (1, Ecl::L) => 19,
            (1, Ecl::M) => 16,
            (1, Ecl::Q) => 13,
            (1, Ecl::H) => 9,
            // Version 2: 44 total codewords
            (2, Ecl::L) => 34,
            (2, Ecl::M) => 28,
            (2, Ecl::Q) => 22,
            (2, Ecl::H) => 16,
            // Version 3: 70 total codewords
            (3, Ecl::L) => 55,
            (3, Ecl::M) => 44,
            (3, Ecl::Q) => 34,
            (3, Ecl::H) => 26,
            // Version 4: 100 total codewords
            (4, Ecl::L) => 80,
            (4, Ecl::M) => 64,
            (4, Ecl::Q) => 48,
            (4, Ecl::H) => 36,
            // Version 5: 134 total codewords
            (5, Ecl::L) => 108,
            (5, Ecl::M) => 86,
            (5, Ecl::Q) => 62,
            (5, Ecl::H) => 46,
            // Version 6: 172 total codewords
            (6, Ecl::L) => 136,
            (6, Ecl::M) => 108,
            (6, Ecl::Q) => 76,
            (6, Ecl::H) => 60,
            // Version 7: 196 total codewords
            (7, Ecl::L) => 156,
            (7, Ecl::M) => 124,
            (7, Ecl::Q) => 88,
            (7, Ecl::H) => 66,
            // Version 8: 242 total codewords
            (8, Ecl::L) => 194,
            (8, Ecl::M) => 154,
            (8, Ecl::Q) => 110,
            (8, Ecl::H) => 86,
            // Version 9: 292 total codewords
            (9, Ecl::L) => 232,
            (9, Ecl::M) => 182,
            (9, Ecl::Q) => 132,
            (9, Ecl::H) => 100,
            // Version 10: 346 total codewords
            (10, Ecl::L) => 274,
            (10, Ecl::M) => 216,
            (10, Ecl::Q) => 154,
            (10, Ecl::H) => 122,
            _ => unreachable!(),
        }
    }

    /// Number of EC codewords per block at this version and ECC level.
    /// Source: QR code specification, Table 9.
    pub fn ec_codewords_per_block(&self, ecl: Ecl) -> usize {
        match (self.number(), ecl) {
            (1, Ecl::L) => 7,
            (1, Ecl::M) => 10,
            (1, Ecl::Q) => 13,
            (1, Ecl::H) => 17,
            (2, Ecl::L) => 10,
            (2, Ecl::M) => 16,
            (2, Ecl::Q) => 22,
            (2, Ecl::H) => 28,
            (3, Ecl::L) => 15,
            (3, Ecl::M) => 26,
            (3, Ecl::Q) => 18,
            (3, Ecl::H) => 22,
            (4, Ecl::L) => 20,
            (4, Ecl::M) => 18,
            (4, Ecl::Q) => 26,
            (4, Ecl::H) => 16,
            (5, Ecl::L) => 26,
            (5, Ecl::M) => 24,
            (5, Ecl::Q) => 18,
            (5, Ecl::H) => 22,
            (6, Ecl::L) => 18,
            (6, Ecl::M) => 16,
            (6, Ecl::Q) => 24,
            (6, Ecl::H) => 28,
            (7, Ecl::L) => 20,
            (7, Ecl::M) => 18,
            (7, Ecl::Q) => 18,
            (7, Ecl::H) => 26,
            (8, Ecl::L) => 24,
            (8, Ecl::M) => 22,
            (8, Ecl::Q) => 22,
            (8, Ecl::H) => 26,
            (9, Ecl::L) => 30,
            (9, Ecl::M) => 22,
            (9, Ecl::Q) => 20,
            (9, Ecl::H) => 24,
            (10, Ecl::L) => 18,
            (10, Ecl::M) => 26,
            (10, Ecl::Q) => 24,
            (10, Ecl::H) => 28,
            _ => unreachable!(),
        }
    }

    /// Block structure: Vec of (block_count, data_codewords_per_block).
    /// May return multiple entries when blocks have different sizes.
    /// Source: QR code specification, Table 9.
    pub fn block_structure(&self, ecl: Ecl) -> Vec<(usize, usize)> {
        match (self.number(), ecl) {
            // Version 1
            (1, Ecl::L) => vec![(1, 19)],
            (1, Ecl::M) => vec![(1, 16)],
            (1, Ecl::Q) => vec![(1, 13)],
            (1, Ecl::H) => vec![(1, 9)],
            // Version 2
            (2, Ecl::L) => vec![(1, 34)],
            (2, Ecl::M) => vec![(1, 28)],
            (2, Ecl::Q) => vec![(1, 22)],
            (2, Ecl::H) => vec![(1, 16)],
            // Version 3
            (3, Ecl::L) => vec![(1, 55)],
            (3, Ecl::M) => vec![(1, 44)],
            (3, Ecl::Q) => vec![(2, 17)],
            (3, Ecl::H) => vec![(2, 13)],
            // Version 4
            (4, Ecl::L) => vec![(1, 80)],
            (4, Ecl::M) => vec![(2, 32)],
            (4, Ecl::Q) => vec![(2, 24)],
            (4, Ecl::H) => vec![(4, 9)],
            // Version 5
            (5, Ecl::L) => vec![(1, 108)],
            (5, Ecl::M) => vec![(2, 43)],
            (5, Ecl::Q) => vec![(2, 15), (2, 16)],
            (5, Ecl::H) => vec![(2, 11), (2, 12)],
            // Version 6
            (6, Ecl::L) => vec![(2, 68)],
            (6, Ecl::M) => vec![(4, 27)],
            (6, Ecl::Q) => vec![(4, 19)],
            (6, Ecl::H) => vec![(4, 15)],
            // Version 7
            (7, Ecl::L) => vec![(2, 78)],
            (7, Ecl::M) => vec![(4, 31)],
            (7, Ecl::Q) => vec![(2, 14), (4, 15)],
            (7, Ecl::H) => vec![(4, 13), (1, 14)],
            // Version 8
            (8, Ecl::L) => vec![(2, 97)],
            (8, Ecl::M) => vec![(2, 38), (2, 39)],
            (8, Ecl::Q) => vec![(4, 18), (2, 19)],
            (8, Ecl::H) => vec![(4, 14), (2, 15)],
            // Version 9
            (9, Ecl::L) => vec![(2, 116)],
            (9, Ecl::M) => vec![(3, 36), (2, 37)],
            (9, Ecl::Q) => vec![(4, 16), (4, 17)],
            (9, Ecl::H) => vec![(4, 12), (4, 13)],
            // Version 10
            (10, Ecl::L) => vec![(2, 68), (2, 69)],
            (10, Ecl::M) => vec![(4, 43), (1, 44)],
            (10, Ecl::Q) => vec![(6, 19), (2, 20)],
            (10, Ecl::H) => vec![(6, 15), (2, 16)],
            _ => unreachable!(),
        }
    }

    /// Alignment pattern center positions (empty for V1).
    /// Source: QR code specification, Table E.1.
    pub fn alignment_positions(&self) -> Vec<usize> {
        match self.number() {
            1 => vec![],
            2 => vec![6, 18],
            3 => vec![6, 22],
            4 => vec![6, 26],
            5 => vec![6, 30],
            6 => vec![6, 34],
            7 => vec![6, 22, 38],
            8 => vec![6, 24, 42],
            9 => vec![6, 26, 46],
            10 => vec![6, 28, 50],
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_modules() {
        assert_eq!(Version::V1.modules(), 21);
        assert_eq!(Version::V10.modules(), 57);
    }

    #[test]
    fn test_auto_selects_v1_for_hello() {
        // "Hello" is 5 bytes; V1-H has 9 data codewords, which with mode+count overhead
        // of ~2 bytes means it can hold 7 bytes — enough for "Hello"
        let version = Version::auto(5, Ecl::H).unwrap();
        assert_eq!(version, Version::V1);
    }

    #[test]
    fn test_auto_selects_higher_version_for_larger_payloads() {
        // A 50-byte payload at H should require more than V1
        let version = Version::auto(50, Ecl::H).unwrap();
        assert!(version.number() > 1);
    }

    #[test]
    fn test_auto_v1_h_capacity() {
        // V1-H has 9 data codewords. With mode indicator (4 bits) + char count (8 bits)
        // = 12 bits overhead, leaving 72 - 12 = 60 bits = 7 bytes for data.
        // auto() uses >= payload_len + 2 for overhead.
        let version = Version::auto(7, Ecl::H).unwrap();
        assert_eq!(version, Version::V1);
    }

    #[test]
    fn test_data_codewords_v1_h() {
        assert_eq!(Version::V1.data_codewords(Ecl::H), 9);
    }

    #[test]
    fn test_data_codewords_v5_h() {
        assert_eq!(Version::V5.data_codewords(Ecl::H), 46);
    }

    #[test]
    fn test_data_codewords_v10_h() {
        assert_eq!(Version::V10.data_codewords(Ecl::H), 122);
    }

    #[test]
    fn test_block_structure_totals_match_data_codewords() {
        // For every version/ecl combo, sum of (block_count * codewords_per_block)
        // should equal data_codewords()
        for n in 1..=10 {
            let version = Version::from_number(n).unwrap();
            for &ecl in &[Ecl::L, Ecl::M, Ecl::Q, Ecl::H] {
                let blocks = version.block_structure(ecl);
                let total: usize = blocks.iter().map(|(cnt, sz)| cnt * sz).sum();
                assert_eq!(
                    total,
                    version.data_codewords(ecl),
                    "V{} {:?}: block total {} != data_codewords {}",
                    n,
                    ecl,
                    total,
                    version.data_codewords(ecl)
                );
            }
        }
    }

    #[test]
    fn test_from_number_roundtrip() {
        for n in 1..=10 {
            let v = Version::from_number(n).unwrap();
            assert_eq!(v.number(), n);
        }
    }

    #[test]
    fn test_from_number_invalid() {
        assert!(Version::from_number(0).is_err());
        assert!(Version::from_number(11).is_err());
    }
}
