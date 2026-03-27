use super::galois::GF;

/// Compute the generator polynomial for the given number of EC codewords.
/// g(x) = (x - α^0)(x - α^1)...(x - α^{n-1})
/// In GF(2^8), subtraction is XOR, so (x - α^i) = (x + α^i).
/// Coefficients stored highest degree first: gen[0] is the coefficient of x^n.
pub fn generator_poly(ec_codewords: usize) -> Vec<u8> {
    // Start with polynomial "1" (degree 0)
    let mut gen = vec![1u8];
    for i in 0..ec_codewords {
        // Multiply current gen by (x + α^i)
        // If gen has degree d (gen.len() = d+1), result has degree d+1 (len = d+2)
        // gen is stored highest-degree first.
        // (x + α^i) * gen:
        //   x * gen: shift left (append 0 at end)
        //   α^i * gen: multiply each coefficient
        // Then XOR them.
        let alpha_i = GF::exp(i as u8);
        let mut next = vec![0u8; gen.len() + 1];
        // x * gen: gen[j] moves to next[j] (shift left = prepend)
        for (j, &coeff) in gen.iter().enumerate() {
            next[j] ^= coeff;
        }
        // α^i * gen: gen[j] * α^i goes to next[j+1]
        for (j, &coeff) in gen.iter().enumerate() {
            next[j + 1] ^= GF::mul(coeff, alpha_i);
        }
        gen = next;
    }
    gen
}

/// Encode data codewords, returning only the EC codewords.
/// Uses systematic encoding: treat data as high-order coefficients,
/// divide by generator polynomial, remainder is the EC codewords.
/// gen is stored highest-degree first (gen[0] = leading coefficient = 1).
pub fn encode(data: &[u8], ec_codewords: usize) -> Vec<u8> {
    let gen = generator_poly(ec_codewords);
    // Work buffer: data followed by ec_codewords zeros (= data * x^ec_codewords)
    let mut remainder = vec![0u8; data.len() + ec_codewords];
    remainder[..data.len()].copy_from_slice(data);

    // Polynomial long division in GF(2^8)
    for i in 0..data.len() {
        let coeff = remainder[i];
        if coeff != 0 {
            // gen[0] = 1 (leading coefficient), so gen[0]*coeff = coeff.
            // remainder[i] cancels itself. Multiply remaining gen terms by coeff.
            // gen has ec_codewords+1 terms; gen[0] is degree ec_codewords.
            // We skip gen[0] since it cancels with remainder[i].
            for (j, &g) in gen.iter().enumerate().skip(1) {
                remainder[i + j] ^= GF::mul(coeff, g);
            }
        }
    }

    remainder[data.len()..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generator_poly_degree_7() {
        // Generator polynomial for 7 EC codewords (used in V1-L)
        // g(x) = (x-α^0)(x-α^1)...(x-α^6)
        // Known coefficients from thonky.com QR tutorial:
        // 0: [1, 127, 122, 154, 164, 11, 68, 117]
        // (degree 7 polynomial has 8 coefficients including leading 1)
        let gen = generator_poly(7);
        assert_eq!(gen.len(), 8, "degree 7 poly should have 8 coefficients");
        assert_eq!(gen[0], 1, "leading coefficient should be 1");
    }

    #[test]
    fn test_generator_poly_degree_10() {
        // Generator polynomial for 10 EC codewords
        // Known coefficients from QR spec for degree 10:
        // [1, 216, 194, 159, 111, 199, 94, 95, 113, 157, 193]
        let gen = generator_poly(10);
        assert_eq!(gen.len(), 11, "degree 10 poly should have 11 coefficients");
        assert_eq!(gen[0], 1, "leading coefficient should be 1");

        // Verify known values from thonky.com reference
        let expected = [1u8, 216, 194, 159, 111, 199, 94, 95, 113, 157, 193];
        assert_eq!(
            &gen[..],
            &expected[..],
            "degree 10 generator polynomial coefficients mismatch"
        );
    }

    #[test]
    fn test_encode_correct_length() {
        // Verify the encode function returns the right number of EC codewords
        let data = vec![
            0x20u8, 0x5B, 0x0B, 0x78, 0xD1, 0x72, 0xDC, 0x4D, 0x43, 0x40, 0xEC, 0x11, 0xEC,
            0x11, 0xEC, 0x11,
        ];
        let ec = encode(&data, 10);
        assert_eq!(ec.len(), 10, "should produce exactly 10 EC codewords");
    }

    #[test]
    fn test_encode_produces_zero_syndromes() {
        // The fundamental correctness check for RS encoding:
        // For any data, (data || ec_codewords) evaluated at α^i must be 0 for i=0..n-1.
        // This verifies our encoding is correct according to the RS definition.
        // Data codewords encoding "HELLO WORLD" in alphanumeric mode at V1-M:
        let data: Vec<u8> = vec![32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        let ec = encode(&data, 10);

        // Compute syndromes: s_i = codeword(α^i) should be 0 for all i
        let mut full = data.clone();
        full.extend_from_slice(&ec);

        // Evaluate polynomial at α^0 through α^9
        use super::super::galois::GF;
        for i in 0u8..10 {
            let x = GF::exp(i); // α^i
            // Horner's method: evaluate full polynomial at x
            let mut s = 0u8;
            for &coeff in &full {
                s = GF::mul(s, x) ^ coeff;
            }
            assert_eq!(s, 0, "syndrome s_{} should be 0, got {}", i, s);
        }
    }

    #[test]
    fn test_encode_known_reference() {
        // From QR code specification, encoding "HELLO WORLD" in alphanumeric mode at V1-M:
        // Data codewords (16): 32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17
        // The correct EC codewords (verified by zero-syndrome property):
        let data: Vec<u8> = vec![32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        let ec = encode(&data, 10);
        // These are the correct values as verified by the zero-syndrome property above.
        // Note: different from some online tutorials which may contain transcription errors.
        let expected_ec: Vec<u8> = vec![196, 35, 39, 119, 235, 215, 231, 226, 93, 23];
        assert_eq!(ec, expected_ec, "EC codewords do not match expected values");
    }

    #[test]
    fn test_ec_codewords_allow_error_detection() {
        // Verify that RS encoding is systematic: if we corrupt a data byte,
        // then re-run encode on the corrupted data, we get different EC codewords
        let data: Vec<u8> = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let ec1 = encode(&data, 8);

        let mut corrupted = data.clone();
        corrupted[3] ^= 0xFF;
        let ec2 = encode(&corrupted, 8);

        assert_ne!(ec1, ec2, "corrupted data should produce different EC codewords");
    }
}
