//! Acceptance tests for #817 (server half): `JsonWebTokenVerifier::new` rejects
//! an HMAC secret shorter than RFC 7518 section 3.2 requires for the
//! algorithms the `Validation` allows (HS256: 32 bytes, HS384: 48, HS512: 64;
//! 32 when no HS algorithm is listed).
//!
//! Assumed API: `JsonWebTokenVerifier::new` returns
//! `Result<Self, JsonWebTokenVerifierError>` where
//! `JsonWebTokenVerifierError::HmacSecretTooShort { required_bytes: usize, actual_bytes: usize }`.
#![cfg(feature = "http-auth-jwt")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use pjson_rs::infrastructure::http::auth::{JsonWebTokenVerifier, JsonWebTokenVerifierError};
use serde::Deserialize;

#[derive(Deserialize)]
struct Claims {
    #[expect(dead_code, reason = "only the claims type parameter is needed")]
    exp: u64,
}

fn construct(
    secret_len: usize,
    algorithms: &[Algorithm],
) -> Result<JsonWebTokenVerifier<Claims>, JsonWebTokenVerifierError> {
    let secret = vec![b'k'; secret_len];
    let mut validation = Validation::new(Algorithm::HS256);
    validation.algorithms = algorithms.to_vec();
    JsonWebTokenVerifier::new(
        DecodingKey::from_secret(&secret).expect("secret accepted"),
        validation,
    )
}

#[test]
fn test_new_accepts_a_secret_at_the_minimum_for_each_hs_algorithm() {
    for (algorithm, minimum) in [
        (Algorithm::HS256, 32),
        (Algorithm::HS384, 48),
        (Algorithm::HS512, 64),
    ] {
        assert!(construct(minimum, &[algorithm]).is_ok(), "{algorithm:?}");
    }
}

#[test]
fn test_new_rejects_a_secret_one_byte_below_the_minimum() {
    for (algorithm, minimum) in [
        (Algorithm::HS256, 32),
        (Algorithm::HS384, 48),
        (Algorithm::HS512, 64),
    ] {
        let result = construct(minimum - 1, &[algorithm]);

        assert!(
            matches!(
                result.err(),
                Some(JsonWebTokenVerifierError::HmacSecretTooShort {
                    required_bytes,
                    actual_bytes,
                }) if required_bytes == minimum && actual_bytes == minimum - 1
            ),
            "{algorithm:?}"
        );
    }
}

#[test]
fn test_new_requires_the_strongest_listed_hs_algorithm() {
    let result = construct(40, &[Algorithm::HS256, Algorithm::HS512]);

    assert!(matches!(
        result.err(),
        Some(JsonWebTokenVerifierError::HmacSecretTooShort {
            required_bytes: 64,
            actual_bytes: 40,
        })
    ));
}

#[test]
fn test_new_requires_32_bytes_when_no_algorithm_is_listed() {
    assert!(matches!(
        construct(31, &[]).err(),
        Some(JsonWebTokenVerifierError::HmacSecretTooShort {
            required_bytes: 32,
            ..
        })
    ));
    assert!(construct(32, &[]).is_ok());
}
