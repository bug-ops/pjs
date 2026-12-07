//! Gap tests for #834 (key family and HMAC floor under rotation) and #824
//! (principal names are validated where they enter).

#![cfg(feature = "http-auth-jwt")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, encode};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::auth::{
    AlgorithmPolicy, JsonWebTokenVerifier, JsonWebTokenVerifierError, KeyId, KeyRotation, KeySet,
    KeySetError, TokenVerifier,
};
use serde_json::{Value, json};

const LONG: [u8; 32] = [b'l'; 32];
const SHORT: [u8; 31] = [b's'; 31];

fn hmac(secret: &[u8]) -> DecodingKey {
    DecodingKey::from_secret(secret).expect("secret")
}

fn rsa() -> DecodingKey {
    DecodingKey::from_rsa_components("sXch", "AQAB").expect("components")
}

fn kid(id: &str) -> KeyId {
    KeyId::new(id).expect("kid")
}

fn token(secret: &[u8], id: Option<&str>, sub: &Value) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = id.map(str::to_owned);
    let claims = json!({"sub": sub, "exp": 4_000_000_000_u64});
    let key = EncodingKey::from_secret(secret).expect("secret");
    encode(&header, &claims, &key).expect("token")
}

fn verifier(
    rotation: KeyRotation<DecodingKey>,
) -> Result<JsonWebTokenVerifier<Value>, JsonWebTokenVerifierError> {
    JsonWebTokenVerifier::with_rotating_keys(rotation, Validation::new(Algorithm::HS256))
}

#[test]
fn test_key_families_never_mix() {
    let mixed = KeySet::with_ids([(kid("a"), hmac(&LONG)), (kid("b"), rsa())]);
    assert_eq!(mixed.err(), Some(KeySetError::MixedFamilies));

    let foreign = JsonWebTokenVerifier::<Value>::with_rotating_keys_and_policy(
        KeyRotation::new(KeySet::single(rsa())),
        Validation::new(Algorithm::HS256),
        AlgorithmPolicy::AllowClassical,
    );
    assert!(matches!(
        foreign.err(),
        Some(JsonWebTokenVerifierError::KeyFamilyMismatch)
    ));

    let rotation = KeyRotation::new(KeySet::single(hmac(&LONG)));
    let verifier = verifier(rotation.clone()).expect("verifier");
    assert!(rotation.replace(KeySet::single(rsa())).is_err());
    let old = token(&LONG, None, &json!("alice"));
    assert!(verifier.verify(&old).is_ok(), "the old set stays");
}

#[test]
fn test_hmac_floor_applies_to_initial_and_rotated_keys() {
    let short = KeyRotation::new(KeySet::single(hmac(&SHORT)));
    assert!(matches!(
        verifier(short).err(),
        Some(JsonWebTokenVerifierError::HmacSecretTooShort { .. })
    ));

    let rotation = KeyRotation::new(KeySet::single(hmac(&LONG)));
    let verifier = verifier(rotation.clone()).expect("verifier");
    let rotated = KeySet::with_ids([(kid("long"), hmac(&LONG)), (kid("short"), hmac(&SHORT))])
        .expect("one family");
    rotation.replace(rotated).expect("same family");

    let sub = json!("alice");
    assert!(verifier.verify(&token(&LONG, Some("long"), &sub)).is_ok());
    assert!(
        verifier
            .verify(&token(&SHORT, Some("short"), &sub))
            .is_err()
    );
}

#[test]
fn test_invalid_principal_names_are_rejected_by_constructor_decoder_and_token() {
    let verifier = verifier(KeyRotation::new(KeySet::single(hmac(&LONG)))).expect("verifier");

    for invalid in [
        String::new(),
        "a".repeat(257),
        "a\nb".to_owned(),
        "a\u{7f}".to_owned(),
    ] {
        assert!(PrincipalName::new(&invalid).is_err(), "{invalid:?}");
        let decoded = serde_json::from_value::<PrincipalName>(json!(invalid));
        assert!(decoded.is_err(), "{invalid:?}");
        let token = token(&LONG, None, &json!(invalid));
        assert!(verifier.verify(&token).is_err(), "{invalid:?}");
    }
    assert!(verifier.verify(&token(&LONG, None, &json!(7))).is_err());
    let longest = json!("a".repeat(256));
    assert!(verifier.verify(&token(&LONG, None, &longest)).is_ok());
}
