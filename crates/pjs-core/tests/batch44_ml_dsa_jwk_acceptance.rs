//! Acceptance test for #876: a JSON array is not a JWK.

#![cfg(feature = "http-auth-ml-dsa")]
use core::assert_matches;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use pjson_rs::infrastructure::http::auth::{
    JwkProblem, MlDsaAlgorithm, MlDsaKeyError, MlDsaPublicKey, MlDsaSigningKey,
};

#[test]
fn test_public_from_jwk_json_array_is_not_json() {
    let key = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("key generates");
    let raw = URL_SAFE_NO_PAD.encode(key.public_key().as_bytes());

    let result = MlDsaPublicKey::from_jwk(&format!(r#"["AKP","ML-DSA-44",null,"{raw}",null]"#));

    assert_matches!(result, Err(MlDsaKeyError::InvalidJwk(JwkProblem::NotJson)));
}

#[test]
fn test_signing_from_jwk_json_array_is_not_json() {
    let seed = URL_SAFE_NO_PAD.encode([7_u8; 32]);
    let key = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("key generates");
    let public = URL_SAFE_NO_PAD.encode(key.public_key().as_bytes());

    let result =
        MlDsaSigningKey::from_jwk(&format!(r#"["AKP","ML-DSA-44",null,"{public}","{seed}"]"#));

    assert_matches!(
        result.map(|_| ()),
        Err(MlDsaKeyError::InvalidJwk(JwkProblem::NotJson))
    );
}
