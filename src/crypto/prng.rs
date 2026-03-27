use super::sha256::sha256;

/// Deterministic PRNG using SHA-256 in counter mode.
pub struct Prng {
    seed: [u8; 32],
    counter: u64,
    buffer: [u8; 32],
    offset: usize,
}

impl Prng {
    /// Create a new PRNG from a 32-byte seed.
    pub fn new(seed: [u8; 32]) -> Self {
        Self {
            seed,
            counter: 0,
            buffer: [0u8; 32],
            offset: 32, // force refill on first use
        }
    }

    /// Create a PRNG from arbitrary-length key bytes.
    pub fn from_key(key: &[u8]) -> Self {
        Self::new(sha256(key))
    }

    fn refill(&mut self) {
        let mut input = Vec::with_capacity(40);
        input.extend_from_slice(&self.seed);
        input.extend_from_slice(&self.counter.to_le_bytes());
        self.buffer = sha256(&input);
        self.counter += 1;
        self.offset = 0;
    }

    /// Generate the next random u32.
    pub fn next_u32(&mut self) -> u32 {
        if self.offset + 4 > 32 {
            self.refill();
        }
        let val = u32::from_le_bytes([
            self.buffer[self.offset],
            self.buffer[self.offset + 1],
            self.buffer[self.offset + 2],
            self.buffer[self.offset + 3],
        ]);
        self.offset += 4;
        val
    }

    /// Generate a random value in [min, max] (inclusive).
    pub fn next_range(&mut self, min: i32, max: i32) -> i32 {
        let range = (max as i64 - min as i64 + 1) as u64;
        let val = self.next_u32() as u64;
        min + (val % range) as i32
    }

    /// Generate a random f64 in [0.0, 1.0).
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u32() as f64) / (u32::MAX as f64 + 1.0)
    }
}

/// Derive a per-frame seed from a master key and frame index.
/// Guarantees identical noise for the same (key, frame_index) on encoder and decoder.
pub fn derive_frame_seed(master_key: &[u8], frame_index: u32) -> [u8; 32] {
    let mut input = Vec::with_capacity(master_key.len() + 4);
    input.extend_from_slice(master_key);
    input.extend_from_slice(&frame_index.to_le_bytes());
    sha256(&input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_determinism() {
        let seed = sha256(b"test_seed");
        let mut prng1 = Prng::new(seed);
        let mut prng2 = Prng::new(seed);
        for _ in 0..100 {
            assert_eq!(prng1.next_u32(), prng2.next_u32());
        }
    }

    #[test]
    fn test_different_seeds_diverge() {
        let mut prng1 = Prng::new(sha256(b"seed_a"));
        let mut prng2 = Prng::new(sha256(b"seed_b"));
        let mut same_count = 0;
        for _ in 0..100 {
            if prng1.next_u32() == prng2.next_u32() {
                same_count += 1;
            }
        }
        assert!(same_count < 5, "different seeds should produce different sequences");
    }

    #[test]
    fn test_derive_frame_seed_deterministic() {
        let seed1 = derive_frame_seed(b"key", 0);
        let seed2 = derive_frame_seed(b"key", 0);
        assert_eq!(seed1, seed2);
    }

    #[test]
    fn test_derive_frame_seed_varies_by_index() {
        let seed0 = derive_frame_seed(b"key", 0);
        let seed1 = derive_frame_seed(b"key", 1);
        assert_ne!(seed0, seed1);
    }

    #[test]
    fn test_next_range() {
        let mut prng = Prng::from_key(b"range_test");
        for _ in 0..1000 {
            let val = prng.next_range(-10, 10);
            assert!(val >= -10 && val <= 10);
        }
    }
}
