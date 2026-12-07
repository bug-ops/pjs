//! Acceptance tests for #820 (classical JWT algorithms refused by default),
//! #824 (verifiers yield the `sub` principal) and #834 (kid key sets, rotation).

#![cfg(feature = "http-auth-jwt")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, encode};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::http::auth::{
    AlgorithmPolicy, JsonWebTokenVerifier, JsonWebTokenVerifierError, KeyId, KeyRotation, KeySet,
    TokenVerifier,
};
use serde::Deserialize;
use serde_json::{Value, json};

const OLD: [u8; 32] = [b'o'; 32];
const NEW: [u8; 32] = [b'n'; 32];

fn token(secret: &[u8], kid: Option<&str>, claims: &Value) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = kid.map(str::to_owned);
    encode(
        &header,
        claims,
        &EncodingKey::from_secret(secret).expect("secret"),
    )
    .expect("token")
}

fn claims() -> Value {
    json!({"sub": "alice", "exp": 4_000_000_000_u64})
}

fn key(secret: &[u8]) -> DecodingKey {
    DecodingKey::from_secret(secret).expect("secret")
}

fn entries(ids: &[(&str, &[u8])]) -> Vec<(KeyId, DecodingKey)> {
    ids.iter()
        .map(|(id, secret)| (KeyId::new(id).expect("kid"), key(secret)))
        .collect()
}

fn set(ids: &[(&str, &[u8])]) -> KeySet<DecodingKey> {
    KeySet::with_ids(entries(ids)).expect("key set")
}

#[test]
fn test_new_refuses_classical_algorithms_unless_explicitly_allowed() {
    for algorithm in [
        Algorithm::RS256,
        Algorithm::PS256,
        Algorithm::ES256,
        Algorithm::EdDSA,
    ] {
        let result = JsonWebTokenVerifier::<Value>::new(key(&OLD), Validation::new(algorithm));
        assert!(
            matches!(
                result.err(),
                Some(JsonWebTokenVerifierError::ClassicalAlgorithm(found)) if found == algorithm
            ),
            "{algorithm:?}"
        );
    }
    let rsa = DecodingKey::from_rsa_components("sXch", "AQAB").expect("components");
    let allowed = JsonWebTokenVerifier::<Value>::new_with_policy(
        rsa,
        Validation::new(Algorithm::RS256),
        AlgorithmPolicy::AllowClassical,
    );
    assert!(allowed.is_ok());
}

#[test]
fn test_verify_yields_the_subject_and_still_enforces_custom_claims() {
    #[derive(Deserialize)]
    struct Claims {
        #[expect(dead_code, reason = "presence is what the test checks")]
        tenant: String,
    }
    let verifier =
        JsonWebTokenVerifier::<Claims>::new(key(&OLD), Validation::new(Algorithm::HS256))
            .expect("verifier");
    let full = json!({"sub": "alice", "tenant": "t", "exp": 4_000_000_000_u64});

    assert_eq!(
        verifier.verify(&token(&OLD, None, &full)).ok(),
        Some(PrincipalName::new("alice").expect("name").into())
    );
    assert!(verifier.verify(&token(&OLD, None, &claims())).is_err());
    let no_sub = json!({"tenant": "t", "exp": 4_000_000_000_u64});
    assert!(verifier.verify(&token(&OLD, None, &no_sub)).is_err());
}

#[test]
fn test_rotating_keys_select_by_kid_and_replacement_applies_to_later_tokens() {
    let rotation = KeyRotation::new(set(&[("old", &OLD)]));
    let verifier = JsonWebTokenVerifier::<Value>::with_rotating_keys(
        rotation.clone(),
        Validation::new(Algorithm::HS256),
    )
    .expect("verifier");
    let old = token(&OLD, Some("old"), &claims());
    let new = token(&NEW, Some("new"), &claims());
    assert!(verifier.verify(&old).is_ok());
    assert!(verifier.verify(&new).is_err());
    assert!(verifier.verify(&token(&OLD, None, &claims())).is_err());

    rotation
        .replace(set(&[("old", &OLD), ("new", &NEW)]))
        .expect("same family");
    assert!(verifier.verify(&old).is_ok());
    assert!(verifier.verify(&new).is_ok());

    rotation
        .replace(set(&[("new", &NEW)]))
        .expect("same family");
    assert!(verifier.verify(&old).is_err());
}

#[test]
fn test_key_set_is_non_empty_unique_and_bounded_at_32() {
    let numbered = |count: usize| {
        (0..count)
            .map(|i| (KeyId::new(i.to_string().as_str()).expect("kid"), key(&OLD)))
            .collect::<Vec<_>>()
    };
    assert!(KeySet::with_ids(numbered(0)).is_err());
    assert!(KeySet::with_ids(entries(&[("a", &OLD), ("a", &NEW)])).is_err());
    assert!(KeySet::with_ids(numbered(32)).is_ok());
    assert!(KeySet::with_ids(numbered(33)).is_err());
}

#[cfg(feature = "http-auth-ml-dsa")]
#[test]
fn test_ml_dsa_jwks_requires_kid_and_named_set_rejects_a_token_without_one() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use pjson_rs::infrastructure::http::auth::{
        MlDsaAlgorithm, MlDsaPublicKey, MlDsaSigningKey, MlDsaVerifier,
    };

    let issuer = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("key");
    let public = URL_SAFE_NO_PAD.encode(issuer.public_key().as_bytes());
    let jwk = json!({"kty": "AKP", "alg": "ML-DSA-44", "pub": public});
    let mut named = jwk.clone();
    named["kid"] = json!("k1");

    let unnamed_set = json!({"keys": [jwk]}).to_string();
    assert!(KeySet::<MlDsaPublicKey>::from_jwks(&unnamed_set).is_err());
    let set = KeySet::<MlDsaPublicKey>::from_jwks(&json!({"keys": [named]}).to_string())
        .expect("named set");
    let verifier = MlDsaVerifier::with_rotating_keys(KeyRotation::new(set));
    let token = issuer.sign(&claims()).expect("token");

    assert!(verifier.verify(&token).is_err());
    assert!(
        MlDsaVerifier::new(issuer.public_key())
            .verify(&token)
            .is_ok()
    );
}
