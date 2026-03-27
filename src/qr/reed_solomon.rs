use super::galois::GF;

// ─── RS Decoder ──────────────────────────────────────────────────────────────

/// Decode a received codeword block (data + EC codewords).
/// Returns the corrected data portion, or an error if uncorrectable.
pub fn decode(received: &[u8], ec_codewords: usize) -> Result<Vec<u8>, crate::Error> {
    let data_len = received.len() - ec_codewords;

    // 1. Compute syndromes S_i = received(α^i) for i = 0..ec_codewords-1
    //    The generator polynomial roots are α^0, α^1, ..., α^{ec-1}.
    let syndromes = compute_syndromes(received, ec_codewords);

    // 2. If all syndromes are zero, no errors
    if syndromes.iter().all(|&s| s == 0) {
        return Ok(received[..data_len].to_vec());
    }

    // 3. Berlekamp-Massey to find error locator polynomial Λ(x)
    let error_locator = berlekamp_massey(&syndromes);

    // Number of errors = degree of Λ(x)
    let num_errors = error_locator.len() - 1;
    let t = ec_codewords / 2;
    if num_errors > t {
        return Err(crate::Error::DecodeFailed);
    }

    // 4. Chien search to find error positions (indices into received)
    let error_positions = chien_search(&error_locator, received.len())?;

    if error_positions.len() != num_errors {
        return Err(crate::Error::DecodeFailed);
    }

    // 5. Forney's algorithm to find error magnitudes
    let n = received.len();
    let error_magnitudes = forney_with_n(&syndromes, &error_locator, &error_positions, n);

    // 6. Apply corrections
    let mut corrected = received.to_vec();
    for (&pos, &mag) in error_positions.iter().zip(error_magnitudes.iter()) {
        corrected[pos] ^= mag;
    }

    Ok(corrected[..data_len].to_vec())
}

/// Compute syndromes S_0, S_1, ..., S_{count-1}.
/// S_i = received(α^i) using Horner's method.
/// The generator polynomial roots are α^0 through α^{count-1}.
fn compute_syndromes(received: &[u8], count: usize) -> Vec<u8> {
    let mut syndromes = vec![0u8; count];
    for i in 0..count {
        // Evaluate polynomial at α^i = GF::exp(i)
        let alpha_i = GF::exp(i as u8);
        let mut s = 0u8;
        for &coeff in received {
            s = GF::mul(s, alpha_i) ^ coeff;
        }
        syndromes[i] = s;
    }
    syndromes
}

/// Berlekamp-Massey algorithm to find the error locator polynomial Λ(x).
/// Returns coefficients [Λ_0, Λ_1, ..., Λ_L] where Λ_0 = 1 (ascending powers).
fn berlekamp_massey(syndromes: &[u8]) -> Vec<u8> {
    let n = syndromes.len();
    // C: current error locator polynomial (ascending power order, C[0] = 1)
    let mut c = vec![1u8];
    // B: previous C from last length-increase step (ascending power order)
    let mut b_poly = vec![1u8];
    let mut l = 0usize;   // current LFSR length
    let mut m = 1usize;   // iterations since last length increase
    let mut b_disc = 1u8; // last nonzero discrepancy (b scalar in original algorithm)

    for n_iter in 0..n {
        // Compute discrepancy: d = S[n] + sum_{i=1}^{L} C[i] * S[n-i]
        let mut d = syndromes[n_iter];
        for i in 1..=l {
            if i < c.len() {
                d ^= GF::mul(c[i], syndromes[n_iter - i]);
            }
        }

        if d == 0 {
            m += 1;
        } else {
            let t = c.clone();
            // C(x) = C(x) + (d/b) * x^m * B(x)
            let d_over_b = GF::div(d, b_disc);
            let required = b_poly.len() + m;
            if c.len() < required {
                c.resize(required, 0);
            }
            for (i, &bi) in b_poly.iter().enumerate() {
                c[i + m] ^= GF::mul(d_over_b, bi);
            }
            if 2 * l <= n_iter {
                l = n_iter + 1 - l;
                b_poly = t;
                b_disc = d;
                m = 1;
            } else {
                m += 1;
            }
        }
    }
    c
}

/// Chien search: find all roots of Λ(x) and map them to error positions in the received array.
/// Returns sorted indices into `received` where errors occurred.
///
/// Convention: Λ(α^{-i}) = 0 means an error is at position (n - 1 - i) in received
/// (following the QR encoding convention where x^{n-1} is the first byte).
fn chien_search(locator: &[u8], n: usize) -> Result<Vec<usize>, crate::Error> {
    let mut positions = Vec::new();
    for i in 0..n {
        // Evaluate Λ at α^{-i}
        // α^{-i} = α^{(255 - i % 255) % 255}; for i=0, α^0 = 1.
        let exp_neg_i = if i == 0 { 0 } else { (255usize - (i % 255)) % 255 };
        let x = GF::exp(exp_neg_i as u8);

        // Evaluate Λ(x) = Λ_0 + Λ_1*x + Λ_2*x^2 + ...
        let mut val = 0u8;
        let mut x_pow = 1u8; // x^0 = 1
        for &coeff in locator {
            val ^= GF::mul(coeff, x_pow);
            x_pow = GF::mul(x_pow, x);
        }
        if val == 0 {
            let pos = n - 1 - i;
            positions.push(pos);
        }
    }
    positions.sort_unstable();
    Ok(positions)
}

/// Forney's algorithm: compute error magnitudes.
/// n is the total number of received codewords (data + EC).
///
/// Error magnitude at position pos:
///   e_k = X_k * Ω(X_k^{-1}) / Λ'(X_k^{-1})
/// where X_k = α^{n-1-pos} is the error location number (inverse of the root).
fn forney_with_n(syndromes: &[u8], locator: &[u8], positions: &[usize], n: usize) -> Vec<u8> {
    let two_t = syndromes.len();

    // Compute error evaluator polynomial Ω(x) = S(x) * Λ(x) mod x^{2t}
    // S(x) = S_0 + S_1*x + ... (ascending powers)
    // Λ(x) = Λ_0 + Λ_1*x + ... (ascending powers)
    let mut omega = vec![0u8; two_t];
    for i in 0..two_t {
        for j in 0..locator.len() {
            if i + j < two_t {
                omega[i + j] ^= GF::mul(syndromes[i], locator[j]);
            }
        }
    }

    // Formal derivative of Λ(x) in GF(2^8):
    // d/dx(Λ_k * x^k) = Λ_k * k * x^{k-1}
    // In GF(2), k=0 mod 2 means the term vanishes; k=1 mod 2 means it survives.
    // So Λ'(x) = Λ_1 + Λ_3*x^2 + Λ_5*x^4 + ...  (only odd-indexed terms, shifted down by 1)
    let mut locator_deriv = vec![0u8; locator.len().saturating_sub(1).max(1)];
    for (k, &coeff) in locator.iter().enumerate() {
        if k % 2 == 1 {
            // Term Λ_k * x^k contributes Λ_k * x^{k-1} to the derivative
            locator_deriv[k - 1] ^= coeff;
        }
    }

    let mut magnitudes = Vec::with_capacity(positions.len());
    for &pos in positions {
        // i = n - 1 - pos (from chien_search convention)
        let i = n - 1 - pos;
        // X_k^{-1} = α^{-i}: the root of Λ that corresponds to this position
        let exp_inv = if i == 0 { 0 } else { (255usize - (i % 255)) % 255 };
        let x_inv = GF::exp(exp_inv as u8); // X_k^{-1} = α^{-i}

        // X_k = α^i
        let x_k = GF::exp((i % 255) as u8);

        // Evaluate Ω(X_k^{-1})
        let omega_val = poly_eval_ascending(&omega, x_inv);

        // Evaluate Λ'(X_k^{-1})
        let deriv_val = poly_eval_ascending(&locator_deriv, x_inv);

        if deriv_val == 0 {
            // Degenerate case
            magnitudes.push(0);
            continue;
        }

        // e_k = X_k * Ω(X_k^{-1}) / Λ'(X_k^{-1})
        let magnitude = GF::mul(x_k, GF::div(omega_val, deriv_val));
        magnitudes.push(magnitude);
    }
    magnitudes
}

/// Evaluate a polynomial at point x.
/// Coefficients stored in ascending power order: [c_0, c_1, c_2, ...]
/// → polynomial = c_0 + c_1*x + c_2*x^2 + ...
fn poly_eval_ascending(coeffs: &[u8], x: u8) -> u8 {
    if coeffs.is_empty() {
        return 0;
    }
    // Horner's method in ascending order:
    // result = c_{n-1} + x * (... (c_1 + x * c_0) ...)
    // But we need to iterate from high to low:
    let mut result = 0u8;
    for &c in coeffs.iter().rev() {
        result = GF::mul(result, x) ^ c;
    }
    result
}

// ─── RS Encoder ──────────────────────────────────────────────────────────────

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

    // ─── RS Decoder Tests ─────────────────────────────────────────────────────

    #[test]
    fn test_decode_no_errors() {
        // Encode then decode with no corruption should recover original data
        let data: Vec<u8> = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let ec = encode(&data, 10);
        let mut received = data.clone();
        received.extend_from_slice(&ec);
        let decoded = decode(&received, 10).unwrap();
        assert_eq!(decoded, data, "decoding uncorrupted data should return original");
    }

    #[test]
    fn test_decode_with_one_error() {
        // Flip one byte and verify correction succeeds (t = ec/2 = 5 correctable errors)
        let data: Vec<u8> = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100];
        let ec_count = 10;
        let ec = encode(&data, ec_count);
        let mut received = data.clone();
        received.extend_from_slice(&ec);

        // Inject one error in the data portion
        received[3] ^= 0x55;

        let decoded = decode(&received, ec_count).unwrap();
        assert_eq!(decoded, data, "single error should be corrected");
    }

    #[test]
    fn test_decode_with_max_errors() {
        // t = ec_count / 2 errors should be correctable
        let data: Vec<u8> = vec![0xAA; 12];
        let ec_count = 10;
        let t = ec_count / 2; // 5 correctable errors
        let ec = encode(&data, ec_count);
        let mut received = data.clone();
        received.extend_from_slice(&ec);

        // Inject exactly t errors
        for i in 0..t {
            received[i] ^= (i as u8 + 1) * 17;
        }

        let decoded = decode(&received, ec_count).unwrap();
        assert_eq!(decoded, data, "exactly t={} errors should be corrected", t);
    }

    #[test]
    fn test_decode_beyond_capacity_fails() {
        // t+1 errors should fail (return DecodeFailed)
        let data: Vec<u8> = vec![0x55; 8];
        let ec_count = 10;
        let t = ec_count / 2; // 5
        let ec = encode(&data, ec_count);
        let mut received = data.clone();
        received.extend_from_slice(&ec);

        // Inject t+1 errors
        for i in 0..=(t) {
            received[i] ^= ((i + 1) as u8) * 31;
        }

        let result = decode(&received, ec_count);
        assert!(
            result.is_err(),
            "t+1 errors should fail to decode, but got {:?}",
            result
        );
    }

    #[test]
    fn test_decode_hello_world_v1_m() {
        // Full V1-M encode/decode roundtrip using known codewords
        let data: Vec<u8> = vec![32, 91, 11, 120, 209, 114, 220, 77, 67, 64, 236, 17, 236, 17, 236, 17];
        let ec = encode(&data, 10);
        let mut received = data.clone();
        received.extend_from_slice(&ec);
        let decoded = decode(&received, 10).unwrap();
        assert_eq!(decoded, data);
    }
}
