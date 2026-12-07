//! Acceptance tests for #811: an ML-DSA (RFC 9964, FIPS 204) `TokenVerifier`
//! and signer behind the `http-auth-ml-dsa` feature.
//!
//! Assumed API, all under `pjson_rs::infrastructure::http::auth`:
//! `MlDsaAlgorithm` (`jose_name`), `MlDsaPublicKey` (`new`, `from_jwk`,
//! `as_bytes`, `algorithm`), `MlDsaSigningKey` (`generate`, `from_seed`,
//! `from_jwk`, `public_key`, `algorithm`, `sign`), `MlDsaVerifier` (`new`,
//! `with_issuer`, `with_audience`, `with_leeway`), `MlDsaKeyError`,
//! `MlDsaSignError`, `JwkProblem`.
//!
//! Tokens that the public signer cannot produce (a header that disagrees with
//! the key, `crit`, padded base64, an oversized payload) are minted with
//! `aws-lc-rs` directly from fixed seeds, so every case is deterministic.
#![cfg(feature = "http-auth-ml-dsa")]
#![expect(
    clippy::expect_used,
    reason = "test helpers outside #[test] functions are not covered by clippy.toml"
)]

use std::convert::Infallible;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aws_lc_rs::signature::{
    KeyPair, ML_DSA_44_SIGNING, ML_DSA_65_SIGNING, ML_DSA_87_SIGNING, PqdsaKeyPair,
    PqdsaSigningAlgorithm,
};
use axum::{
    body::Body,
    http::{Request, Response, StatusCode},
};
use base64::{
    Engine,
    engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD},
};
use pjson_rs::domain::principal::{PrincipalName, TokenSubject};
use pjson_rs::infrastructure::http::auth::{
    JwkProblem, JwtAuthLayer, MlDsaAlgorithm, MlDsaKeyError, MlDsaPublicKey, MlDsaSignError,
    MlDsaSigningKey, MlDsaVerifier, TokenRejected, TokenVerifier,
};
use proptest::prelude::*;
use serde_json::{Value, json};
use tower::{Layer, Service, ServiceExt};

const ALL: [MlDsaAlgorithm; 3] = [
    MlDsaAlgorithm::MlDsa44,
    MlDsaAlgorithm::MlDsa65,
    MlDsaAlgorithm::MlDsa87,
];
const MAX_TOKEN_BYTES: usize = 16 * 1024;

fn seed(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_secs()
}

fn signing_algorithm(algorithm: MlDsaAlgorithm) -> &'static PqdsaSigningAlgorithm {
    match algorithm {
        MlDsaAlgorithm::MlDsa44 => &ML_DSA_44_SIGNING,
        MlDsaAlgorithm::MlDsa65 => &ML_DSA_65_SIGNING,
        MlDsaAlgorithm::MlDsa87 => &ML_DSA_87_SIGNING,
    }
}

fn raw_key_pair(algorithm: MlDsaAlgorithm, seed_byte: u8) -> PqdsaKeyPair {
    PqdsaKeyPair::from_seed(signing_algorithm(algorithm), &seed(seed_byte)).expect("valid seed")
}

fn raw_public_key(algorithm: MlDsaAlgorithm, seed_byte: u8) -> Vec<u8> {
    raw_key_pair(algorithm, seed_byte)
        .public_key()
        .as_ref()
        .to_vec()
}

fn public_key(algorithm: MlDsaAlgorithm, seed_byte: u8) -> MlDsaPublicKey {
    MlDsaPublicKey::new(algorithm, &raw_public_key(algorithm, seed_byte)).expect("valid public key")
}

fn verifier(algorithm: MlDsaAlgorithm, seed_byte: u8) -> MlDsaVerifier {
    MlDsaVerifier::new(public_key(algorithm, seed_byte))
}

fn b64(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn header(algorithm: MlDsaAlgorithm) -> String {
    json!({"alg": algorithm.jose_name(), "typ": "JWT"}).to_string()
}

fn alice() -> Result<TokenSubject, TokenRejected> {
    Ok(PrincipalName::new("alice").expect("name").into())
}

fn claims(expires_in: i64, extra: Value) -> String {
    let exp = now().checked_add_signed(expires_in).expect("in range");
    let mut object = json!({"exp": exp, "sub": "alice"});
    for (key, value) in extra.as_object().expect("object").clone() {
        object[key] = value;
    }
    object.to_string()
}

/// Signs `header_segment.payload_segment` with the raw key of `signer`.
fn mint_segments(
    signer: MlDsaAlgorithm,
    seed_byte: u8,
    header_segment: &str,
    payload_segment: &str,
) -> String {
    let key_pair = raw_key_pair(signer, seed_byte);
    let input = format!("{header_segment}.{payload_segment}");
    let mut signature = vec![0; key_pair.algorithm().signature_len()];
    key_pair
        .sign(input.as_bytes(), &mut signature)
        .expect("signs");
    format!("{input}.{}", b64(signature))
}

fn mint(signer: MlDsaAlgorithm, seed_byte: u8, header_json: &str, payload_json: &str) -> String {
    mint_segments(signer, seed_byte, &b64(header_json), &b64(payload_json))
}

/// A correctly signed token for `algorithm` with the given payload.
fn valid_token(algorithm: MlDsaAlgorithm, payload_json: &str) -> String {
    mint(algorithm, 1, &header(algorithm), payload_json)
}

fn assert_rejected(verifier: &MlDsaVerifier, token: &str) {
    assert_eq!(verifier.verify(token), Err(TokenRejected), "{token:.80}");
}

fn spki(algorithm: MlDsaAlgorithm, public_key: &[u8]) -> Vec<u8> {
    fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        match content.len() {
            len if len < 0x80 => out.push(u8::try_from(len).expect("short form")),
            len => {
                out.push(0x82);
                out.extend(u16::try_from(len).expect("fits two bytes").to_be_bytes());
            }
        }
        out.extend(content);
        out
    }
    let last_oid_byte = match algorithm {
        MlDsaAlgorithm::MlDsa44 => 0x11,
        MlDsaAlgorithm::MlDsa65 => 0x12,
        MlDsaAlgorithm::MlDsa87 => 0x13,
    };
    let oid = der(
        0x06,
        &[
            0x60,
            0x86,
            0x48,
            0x01,
            0x65,
            0x03,
            0x04,
            0x03,
            last_oid_byte,
        ],
    );
    let mut bit_string = vec![0];
    bit_string.extend(public_key);
    let mut body = der(0x30, &oid);
    body.extend(der(0x03, &bit_string));
    der(0x30, &body)
}

async fn status_of(verifier: MlDsaVerifier, authorization: Option<&str>) -> StatusCode {
    let inner = tower::service_fn(|_request: Request<Body>| async {
        Ok::<_, Infallible>(Response::new(Body::empty()))
    });
    let mut service = JwtAuthLayer::new(verifier).layer(inner);
    let mut builder = Request::builder();
    if let Some(value) = authorization {
        builder = builder.header("Authorization", value);
    }
    let request = builder.body(Body::empty()).expect("request builds");
    service
        .ready()
        .await
        .expect("ready")
        .call(request)
        .await
        .expect("infallible")
        .status()
}

// ── algorithm names and keys ────────────────────────────────────────────────

#[test]
fn test_jose_name_matches_rfc_9964() {
    let names: Vec<_> = ALL.iter().map(|algorithm| algorithm.jose_name()).collect();

    assert_eq!(names, ["ML-DSA-44", "ML-DSA-65", "ML-DSA-87"]);
}

#[test]
fn test_public_key_new_accepts_the_raw_fips_204_encoding_of_each_level() {
    for (algorithm, length) in ALL.into_iter().zip([1312, 1952, 2592]) {
        let raw = raw_public_key(algorithm, 1);

        let key = MlDsaPublicKey::new(algorithm, &raw).expect("accepted");

        assert_eq!(raw.len(), length);
        assert_eq!(key.as_bytes(), raw.as_slice());
        assert_eq!(key.algorithm(), algorithm);
    }
}

#[test]
fn test_public_key_new_rejects_bytes_of_the_wrong_length_or_level() {
    let raw_44 = raw_public_key(MlDsaAlgorithm::MlDsa44, 1);
    let cases: [(MlDsaAlgorithm, &[u8]); 3] = [
        (MlDsaAlgorithm::MlDsa44, &[]),
        (MlDsaAlgorithm::MlDsa44, &raw_44[..raw_44.len() - 1]),
        (MlDsaAlgorithm::MlDsa65, &raw_44),
    ];

    for (algorithm, bytes) in cases {
        let result = MlDsaPublicKey::new(algorithm, bytes);

        assert!(
            matches!(result.err(), Some(MlDsaKeyError::InvalidPublicKey { .. })),
            "{algorithm:?} with {} bytes",
            bytes.len()
        );
    }
}

#[test]
fn test_public_key_new_accepts_der_spki_of_the_same_level() {
    for algorithm in ALL {
        let raw = raw_public_key(algorithm, 1);

        let key = MlDsaPublicKey::new(algorithm, &spki(algorithm, &raw)).expect("SPKI accepted");

        assert_eq!(key.as_bytes(), raw.as_slice());
    }
}

#[test]
fn test_public_key_new_rejects_der_spki_of_another_level() {
    let raw_65 = raw_public_key(MlDsaAlgorithm::MlDsa65, 1);

    let result = MlDsaPublicKey::new(
        MlDsaAlgorithm::MlDsa44,
        &spki(MlDsaAlgorithm::MlDsa65, &raw_65),
    );

    assert!(matches!(
        result.err(),
        Some(MlDsaKeyError::InvalidPublicKey { .. })
    ));
}

// ── signer ──────────────────────────────────────────────────────────────────

#[test]
fn test_from_seed_is_deterministic_and_matches_the_fips_204_key() {
    for algorithm in ALL {
        let first = MlDsaSigningKey::from_seed(algorithm, &seed(5)).expect("seed");
        let second = MlDsaSigningKey::from_seed(algorithm, &seed(5)).expect("seed");

        assert_eq!(
            first.public_key().as_bytes(),
            second.public_key().as_bytes()
        );
        assert_eq!(
            first.public_key().as_bytes(),
            raw_public_key(algorithm, 5).as_slice()
        );
        assert_eq!(first.algorithm(), algorithm);
    }
}

#[test]
fn test_generate_makes_independent_keys() {
    let first = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("generates");
    let second = MlDsaSigningKey::generate(MlDsaAlgorithm::MlDsa44).expect("generates");

    assert_ne!(
        first.public_key().as_bytes(),
        second.public_key().as_bytes()
    );
}

#[test]
fn test_sign_writes_a_compact_jws_with_the_jose_header() {
    for algorithm in ALL {
        let key = MlDsaSigningKey::from_seed(algorithm, &seed(2)).expect("seed");

        let token = key
            .sign(&json!({"exp": now() + 600, "sub": "alice"}))
            .expect("signs");

        let segments: Vec<_> = token.split('.').collect();
        assert_eq!(segments.len(), 3);
        assert!(segments.iter().all(|s| !s.contains(['=', '+', '/'])));
        let header: Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(segments[0]).expect("base64url"))
                .expect("json");
        assert_eq!(header, json!({"alg": algorithm.jose_name(), "typ": "JWT"}));
    }
}

#[test]
fn test_sign_is_randomized_but_both_tokens_verify() {
    let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &seed(2)).expect("seed");
    let verifier = MlDsaVerifier::new(key.public_key());
    let claims = json!({"exp": now() + 600, "sub": "alice"});

    let first = key.sign(&claims).expect("signs");
    let second = key.sign(&claims).expect("signs");

    assert_ne!(first, second);
    assert_eq!(verifier.verify(&first), alice());
    assert_eq!(verifier.verify(&second), alice());
}

#[test]
fn test_sign_rejects_claims_that_are_not_a_json_object() {
    let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &seed(2)).expect("seed");

    for claims in [json!([1, 2]), json!("text"), json!(5), Value::Null] {
        assert!(
            matches!(key.sign(&claims), Err(MlDsaSignError::ClaimsNotObject)),
            "{claims}"
        );
    }
}

#[test]
fn test_signing_key_debug_does_not_leak_key_material() {
    let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &seed(0x2a)).expect("seed");

    let debug = format!("{key:?}");

    assert!(debug.contains("redacted"), "{debug}");
    assert!(!debug.contains(&b64(seed(0x2a))));
    assert!(!debug.contains("42, 42"));
}

// ── verification: accepted tokens ───────────────────────────────────────────

#[test]
fn test_verify_accepts_a_token_signed_by_the_matching_key_at_every_level() {
    for algorithm in ALL {
        let key = MlDsaSigningKey::from_seed(algorithm, &seed(3)).expect("seed");
        let token = key
            .sign(&json!({"exp": now() + 600, "sub": "alice"}))
            .expect("signs");

        assert!(
            token.len() < MAX_TOKEN_BYTES,
            "{algorithm:?}: {} bytes",
            token.len()
        );
        assert_eq!(MlDsaVerifier::new(key.public_key()).verify(&token), alice());
    }
}

#[test]
fn test_verify_accepts_a_token_minted_outside_the_signer() {
    for algorithm in ALL {
        let token = valid_token(algorithm, &claims(600, json!({})));

        assert_eq!(verifier(algorithm, 1).verify(&token), alice());
    }
}

// ── verification: rejected tokens ───────────────────────────────────────────

#[test]
fn test_verify_rejects_a_token_signed_by_another_key() {
    for algorithm in ALL {
        let token = valid_token(algorithm, &claims(600, json!({})));

        assert_rejected(&verifier(algorithm, 2), &token);
    }
}

#[test]
fn test_verify_rejects_a_header_whose_alg_differs_from_the_key_level() {
    let payload = claims(600, json!({}));
    let signed_by_65_claiming_44 = mint(
        MlDsaAlgorithm::MlDsa65,
        1,
        &header(MlDsaAlgorithm::MlDsa44),
        &payload,
    );
    let signed_by_44_claiming_65 = mint(
        MlDsaAlgorithm::MlDsa44,
        1,
        &header(MlDsaAlgorithm::MlDsa65),
        &payload,
    );

    assert_rejected(
        &verifier(MlDsaAlgorithm::MlDsa65, 1),
        &signed_by_65_claiming_44,
    );
    assert_rejected(
        &verifier(MlDsaAlgorithm::MlDsa44, 1),
        &signed_by_44_claiming_65,
    );
}

#[test]
fn test_verify_rejects_headers_that_are_not_exactly_the_key_algorithm() {
    let payload = claims(600, json!({}));
    let headers = [
        r#"{"alg":"none"}"#,
        r#"{"alg":"HS256"}"#,
        r#"{"alg":"ml-dsa-65"}"#,
        r#"{"alg":["ML-DSA-65"]}"#,
        r#"{"typ":"JWT"}"#,
        r#"["ML-DSA-65"]"#,
        "not json",
    ];
    let verifier = verifier(MlDsaAlgorithm::MlDsa65, 1);

    for header in headers {
        assert_rejected(
            &verifier,
            &mint(MlDsaAlgorithm::MlDsa65, 1, header, &payload),
        );
    }
}

#[test]
fn test_verify_rejects_an_unsigned_alg_none_token() {
    let token = format!(
        "{}.{}.",
        b64(r#"{"alg":"none"}"#),
        b64(claims(600, json!({})))
    );

    assert_rejected(&verifier(MlDsaAlgorithm::MlDsa65, 1), &token);
}

#[test]
fn test_verify_rejects_a_validly_signed_token_with_a_crit_header() {
    let header = r#"{"alg":"ML-DSA-65","crit":["x"],"x":1}"#;
    let token = mint(MlDsaAlgorithm::MlDsa65, 1, header, &claims(600, json!({})));

    assert_rejected(&verifier(MlDsaAlgorithm::MlDsa65, 1), &token);
}

#[test]
fn test_verify_rejects_padded_base64_even_when_the_signature_covers_it() {
    let header_json = header(MlDsaAlgorithm::MlDsa65);
    let padded_header = URL_SAFE.encode(format!("{header_json} "));
    assert!(padded_header.ends_with('='), "fixture must be padded");
    let token = mint_segments(
        MlDsaAlgorithm::MlDsa65,
        1,
        &padded_header,
        &b64(claims(600, json!({}))),
    );

    assert_rejected(&verifier(MlDsaAlgorithm::MlDsa65, 1), &token);
}

#[test]
fn test_verify_rejects_a_token_that_is_not_three_segments() {
    let token = valid_token(MlDsaAlgorithm::MlDsa65, &claims(600, json!({})));
    let two = token.rsplit_once('.').expect("three segments").0.to_owned();
    let four = format!("{token}.{}", b64("extra"));
    let verifier = verifier(MlDsaAlgorithm::MlDsa65, 1);

    for bad in [
        String::new(),
        "..".to_owned(),
        two,
        four,
        format!(" {token}"),
        format!("{token}\n"),
    ] {
        assert_rejected(&verifier, &bad);
    }
}

#[test]
fn test_verify_rejects_a_payload_swapped_under_a_valid_signature() {
    let token = valid_token(
        MlDsaAlgorithm::MlDsa65,
        &claims(600, json!({"sub": "alice"})),
    );
    let mut parts: Vec<_> = token.split('.').map(str::to_owned).collect();
    parts[1] = b64(claims(600, json!({"sub": "mallory"})));

    assert_rejected(&verifier(MlDsaAlgorithm::MlDsa65, 1), &parts.join("."));
}

#[test]
fn test_verify_rejects_a_payload_that_is_not_a_json_object() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa65, 1);

    for payload in ["[1]", "\"text\"", "42", "not json", ""] {
        assert_rejected(&verifier, &valid_token(MlDsaAlgorithm::MlDsa65, payload));
    }
}

#[test]
fn test_verify_rejects_an_oversized_token_even_when_it_is_validly_signed() {
    let payload = claims(600, json!({"pad": "x".repeat(MAX_TOKEN_BYTES)}));
    let token = valid_token(MlDsaAlgorithm::MlDsa44, &payload);

    assert!(token.len() > MAX_TOKEN_BYTES);
    assert_rejected(&verifier(MlDsaAlgorithm::MlDsa44, 1), &token);
}

// ── verification: claims ────────────────────────────────────────────────────

#[test]
fn test_verify_enforces_exp_with_a_60_second_default_leeway() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1);
    let at = |exp: Value| {
        valid_token(
            MlDsaAlgorithm::MlDsa44,
            &json!({"exp": exp, "sub": "alice"}).to_string(),
        )
    };
    let now = now();

    assert_eq!(verifier.verify(&at(json!(now + 600))), alice());
    assert_eq!(verifier.verify(&at(json!(now - 30))), alice());
    assert_rejected(&verifier, &at(json!(now - 3600)));
    assert_rejected(&verifier, &at(json!("soon")));
    assert_rejected(&verifier, &valid_token(MlDsaAlgorithm::MlDsa44, "{}"));
}

#[test]
fn test_with_leeway_zero_rejects_a_token_that_just_expired() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1).with_leeway(Duration::ZERO);
    let token = valid_token(
        MlDsaAlgorithm::MlDsa44,
        &json!({"exp": now() - 30, "sub": "alice"}).to_string(),
    );

    assert_rejected(&verifier, &token);
}

#[test]
fn test_with_leeway_of_duration_max_does_not_panic() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1).with_leeway(Duration::MAX);
    let token = valid_token(
        MlDsaAlgorithm::MlDsa44,
        &json!({"exp": 1, "sub": "alice"}).to_string(),
    );

    let _ = verifier.verify(&token);
}

#[test]
fn test_verify_rejects_a_token_that_is_not_yet_valid() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1);
    let with_nbf = |nbf: u64| {
        valid_token(
            MlDsaAlgorithm::MlDsa44,
            &json!({"exp": now() + 7200, "nbf": nbf, "sub": "alice"}).to_string(),
        )
    };

    assert_eq!(verifier.verify(&with_nbf(now() + 30)), alice());
    assert_rejected(&verifier, &with_nbf(now() + 3600));
}

#[test]
fn test_with_issuer_requires_an_exact_match() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1).with_issuer("pjs-auth".to_owned());
    let with = |extra: Value| valid_token(MlDsaAlgorithm::MlDsa44, &claims(600, extra));

    let issuer = PrincipalName::new("pjs-auth").expect("name");
    assert_eq!(
        verifier.verify(&with(json!({"iss": "pjs-auth"}))),
        Ok(TokenSubject::new(
            Some(issuer),
            alice().expect("alice").subject().clone()
        ))
    );
    assert_rejected(&verifier, &with(json!({"iss": "pjs-auth2"})));
    assert_rejected(&verifier, &with(json!({"iss": ["pjs-auth"]})));
    assert_rejected(&verifier, &with(json!({})));
}

#[test]
fn test_with_audience_accepts_a_string_or_an_array_containing_it() {
    let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1).with_audience("api".to_owned());
    let with = |extra: Value| valid_token(MlDsaAlgorithm::MlDsa44, &claims(600, extra));

    assert_eq!(verifier.verify(&with(json!({"aud": "api"}))), alice());
    assert_eq!(
        verifier.verify(&with(json!({"aud": ["web", "api"]}))),
        alice()
    );
    assert_rejected(&verifier, &with(json!({"aud": "web"})));
    assert_rejected(&verifier, &with(json!({"aud": ["web"]})));
    assert_rejected(&verifier, &with(json!({})));
}

// ── AKP JWK (RFC 9964) ──────────────────────────────────────────────────────

fn public_jwk(algorithm: MlDsaAlgorithm, seed_byte: u8) -> Value {
    json!({
        "kty": "AKP",
        "alg": algorithm.jose_name(),
        "pub": b64(raw_public_key(algorithm, seed_byte)),
    })
}

fn private_jwk(algorithm: MlDsaAlgorithm, seed_byte: u8) -> Value {
    let mut jwk = public_jwk(algorithm, seed_byte);
    jwk["priv"] = json!(b64(seed(seed_byte)));
    jwk
}

fn problem<T>(result: Result<T, MlDsaKeyError>) -> Option<JwkProblem> {
    match result.err()? {
        MlDsaKeyError::InvalidJwk(problem) => Some(problem),
        _ => None,
    }
}

#[test]
fn test_public_key_from_jwk_imports_each_level() {
    for algorithm in ALL {
        let key = MlDsaPublicKey::from_jwk(&public_jwk(algorithm, 1).to_string()).expect("imports");

        assert_eq!(key.algorithm(), algorithm);
        assert_eq!(key.as_bytes(), raw_public_key(algorithm, 1).as_slice());
    }
}

#[test]
fn test_public_key_from_jwk_ignores_unrelated_members_and_accepts_use_sig() {
    let mut jwk = public_jwk(MlDsaAlgorithm::MlDsa65, 1);
    jwk["use"] = json!("sig");
    jwk["kid"] = json!("key-1");

    assert!(MlDsaPublicKey::from_jwk(&jwk.to_string()).is_ok());
}

#[test]
fn test_public_key_from_jwk_reports_each_problem() {
    let base = public_jwk(MlDsaAlgorithm::MlDsa44, 1);
    let with = |key: &str, value: Value| {
        let mut jwk = base.clone();
        jwk[key] = value;
        jwk.to_string()
    };
    let without = |key: &str| {
        let mut jwk = base.clone();
        jwk.as_object_mut().expect("object").remove(key);
        jwk.to_string()
    };
    let cases = [
        ("{".to_owned(), JwkProblem::NotJson),
        (with("kty", json!("OKP")), JwkProblem::WrongKty),
        (with("alg", json!("ML-DSA-99")), JwkProblem::UnknownAlg),
        (with("alg", json!("ES256")), JwkProblem::UnknownAlg),
        (without("pub"), JwkProblem::MissingPub),
        (
            with("priv", json!(b64(seed(1)))),
            JwkProblem::PrivateInPublicJwk,
        ),
        (with("use", json!("enc")), JwkProblem::WrongUse),
        (
            with(
                "pub",
                json!(URL_SAFE.encode(raw_public_key(MlDsaAlgorithm::MlDsa44, 1))),
            ),
            JwkProblem::BadBase64,
        ),
        (with("pub", json!("not*base64")), JwkProblem::BadBase64),
    ];

    for (jwk, expected) in cases {
        assert_eq!(
            problem(MlDsaPublicKey::from_jwk(&jwk)),
            Some(expected),
            "{jwk:.100}"
        );
    }
}

#[test]
fn test_public_key_from_jwk_rejects_an_escaped_pub_string() {
    let encoded = b64(raw_public_key(MlDsaAlgorithm::MlDsa44, 1));
    let jwk = format!(
        r#"{{"kty":"AKP","alg":"ML-DSA-44","pub":"\u{:04x}{}"}}"#,
        u32::from(encoded.as_bytes()[0]),
        &encoded[1..]
    );

    assert!(matches!(
        MlDsaPublicKey::from_jwk(&jwk).err(),
        Some(MlDsaKeyError::InvalidJwk(_))
    ));
}

#[test]
fn test_public_key_from_jwk_rejects_a_key_of_the_wrong_length() {
    let jwk = json!({"kty": "AKP", "alg": "ML-DSA-65", "pub": b64([0u8; 10])});

    assert!(matches!(
        MlDsaPublicKey::from_jwk(&jwk.to_string()).err(),
        Some(MlDsaKeyError::InvalidPublicKey { .. })
    ));
}

#[test]
fn test_signing_key_from_jwk_round_trips_through_a_public_jwk() {
    for algorithm in ALL {
        let signer =
            MlDsaSigningKey::from_jwk(&private_jwk(algorithm, 4).to_string()).expect("imports");
        let public =
            MlDsaPublicKey::from_jwk(&public_jwk(algorithm, 4).to_string()).expect("imports");
        let token = signer
            .sign(&json!({"exp": now() + 600, "sub": "alice"}))
            .expect("signs");

        assert_eq!(signer.algorithm(), algorithm);
        assert_eq!(MlDsaVerifier::new(public).verify(&token), alice());
    }
}

#[test]
fn test_signing_key_from_jwk_accepts_a_private_jwk_without_pub() {
    let mut jwk = private_jwk(MlDsaAlgorithm::MlDsa44, 4);
    jwk.as_object_mut().expect("object").remove("pub");

    let signer = MlDsaSigningKey::from_jwk(&jwk.to_string()).expect("imports");

    assert_eq!(
        signer.public_key().as_bytes(),
        raw_public_key(MlDsaAlgorithm::MlDsa44, 4).as_slice()
    );
}

#[test]
fn test_signing_key_from_jwk_rejects_a_pub_that_does_not_match_the_seed() {
    let mut jwk = private_jwk(MlDsaAlgorithm::MlDsa44, 4);
    jwk["pub"] = public_jwk(MlDsaAlgorithm::MlDsa44, 5)["pub"].clone();

    assert!(matches!(
        MlDsaSigningKey::from_jwk(&jwk.to_string()).err(),
        Some(MlDsaKeyError::PublicKeyMismatch)
    ));
}

#[test]
fn test_signing_key_from_jwk_requires_priv_and_a_32_byte_seed() {
    let public_only = public_jwk(MlDsaAlgorithm::MlDsa44, 4).to_string();
    let mut short = private_jwk(MlDsaAlgorithm::MlDsa44, 4);
    short["priv"] = json!(b64([4u8; 31]));

    assert_eq!(
        problem(MlDsaSigningKey::from_jwk(&public_only)),
        Some(JwkProblem::MissingPriv)
    );
    assert!(matches!(
        MlDsaSigningKey::from_jwk(&short.to_string()).err(),
        Some(MlDsaKeyError::InvalidSeed { .. })
    ));
}

// ── through the middleware ──────────────────────────────────────────────────

#[tokio::test]
async fn test_jwt_auth_layer_serves_a_valid_ml_dsa_token_and_refuses_the_rest() {
    let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa65, &seed(6)).expect("seed");
    let token = key
        .sign(&json!({"exp": now() + 600, "sub": "alice"}))
        .expect("signs");
    let mut tampered = token.clone().into_bytes();
    let last = tampered.len() - 5;
    tampered[last] ^= 1;
    let tampered = String::from_utf8_lossy(&tampered).into_owned();
    let verifier = || MlDsaVerifier::new(key.public_key());

    assert_eq!(
        status_of(verifier(), Some(&format!("Bearer {token}"))).await,
        StatusCode::OK
    );
    assert_eq!(
        status_of(verifier(), Some(&format!("Bearer {tampered}"))).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(status_of(verifier(), None).await, StatusCode::UNAUTHORIZED);
}

// ── properties ──────────────────────────────────────────────────────────────

static SIGNERS: LazyLock<[MlDsaSigningKey; 3]> = LazyLock::new(|| {
    ALL.map(|algorithm| MlDsaSigningKey::from_seed(algorithm, &seed(9)).expect("seed"))
});

proptest! {
    #[test]
    fn test_sign_then_verify_round_trips_and_one_flipped_byte_is_rejected(
        level in 0usize..3,
        extra in proptest::collection::btree_map("[a-z]{1,8}", any::<i32>(), 0..4),
        position in any::<proptest::sample::Index>(),
        mask in 1u8..=255,
    ) {
        let signer = &SIGNERS[level];
        let mut object = serde_json::Map::new();
        for (key, value) in extra {
            object.insert(format!("k_{key}"), json!(value));
        }
        object.insert("exp".to_owned(), json!(now() + 3600));
        object.insert("sub".to_owned(), json!("alice"));
        let token = signer.sign(&Value::Object(object)).expect("signs");
        let verifier = MlDsaVerifier::new(signer.public_key());
        prop_assert_eq!(verifier.verify(&token), alice());

        let mut bytes = token.into_bytes();
        let at = position.index(bytes.len());
        bytes[at] ^= mask;
        let tampered = String::from_utf8_lossy(&bytes).into_owned();

        prop_assert_eq!(verifier.verify(&tampered), Err(TokenRejected));
    }

    #[test]
    fn test_verify_never_panics_and_rejects_arbitrary_text(text in "\\PC*") {
        let verifier = verifier(MlDsaAlgorithm::MlDsa44, 1);

        prop_assert_eq!(verifier.verify(&text), Err(TokenRejected));
    }

    #[test]
    fn test_verify_rejects_three_well_formed_but_unsigned_segments(
        first in "[A-Za-z0-9_-]{0,60}",
        second in "[A-Za-z0-9_-]{0,60}",
        third in "[A-Za-z0-9_-]{0,60}",
    ) {
        let verifier = verifier(MlDsaAlgorithm::MlDsa65, 1);

        prop_assert_eq!(verifier.verify(&format!("{first}.{second}.{third}")), Err(TokenRejected));
    }
}

#[test]
fn test_verifier_checks_exp_against_the_injected_clock() {
    struct Fixed(i64);
    impl pjson_rs::domain::ports::TimeProvider for Fixed {
        fn now(&self) -> jiff::Timestamp {
            jiff::Timestamp::from_second(self.0).expect("in range")
        }
    }
    let key = MlDsaSigningKey::from_seed(MlDsaAlgorithm::MlDsa44, &seed(8)).expect("seed");
    let token = key
        .sign(&json!({ "exp": 1_000, "sub": "alice" }))
        .expect("signs");
    let verify_at = |now| {
        MlDsaVerifier::new(key.public_key())
            .with_leeway(Duration::from_secs(10))
            .with_time_provider(std::sync::Arc::new(Fixed(now)))
            .verify(&token)
    };

    assert_eq!(verify_at(1_009), alice());
    assert_eq!(verify_at(1_010), Err(TokenRejected));
}
