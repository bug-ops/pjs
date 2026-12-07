//! Private JOSE helpers for the ML-DSA adapter: compact JWS framing, header and claim
//! checks, and AKP JWK parsing.

use super::{JwkProblem, MlDsaAlgorithm, MlDsaKeyError};
use crate::domain::principal::{PrincipalName, TokenSubject};
use base64::{DecodeSliceError, Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Deserializer, de};
use serde_json::{Map, Value};
use std::{fmt, time::Duration};
use zeroize::Zeroizing;

/// Upper bound on a whole token; an ML-DSA-87 JWS is about 7 KiB.
pub(super) const MAX_TOKEN_BYTES: usize = 16 * 1024;

pub(super) fn encode_segment(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Unpadded base64url only; padding and non-canonical trailing bits are errors.
pub(super) fn decode_segment(segment: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(segment).ok()
}

/// A compact JWS split into the signed prefix and the signature segment.
pub(super) struct CompactJws<'a> {
    pub(super) header: &'a str,
    pub(super) payload: &'a str,
    pub(super) signing_input: &'a str,
    pub(super) signature: &'a str,
}

/// Splits exactly three non-empty segments; nothing is decoded.
pub(super) fn split_compact(token: &str) -> Option<CompactJws<'_>> {
    if token.len() > MAX_TOKEN_BYTES {
        return None;
    }
    let (signing_input, signature) = token.rsplit_once('.')?;
    let (header, payload) = signing_input.split_once('.')?;
    let segments = [header, payload, signature];
    if segments
        .iter()
        .any(|segment| segment.is_empty() || segment.contains('.'))
    {
        return None;
    }
    Some(CompactJws {
        header,
        payload,
        signing_input,
        signature,
    })
}

pub(super) fn header_json(algorithm: MlDsaAlgorithm) -> String {
    format!(r#"{{"alg":"{}","typ":"JWT"}}"#, algorithm.jose_name())
}

/// The header members that select and check the verification key.
pub(super) struct JwsHeader {
    pub(super) alg: String,
    pub(super) kid: Option<String>,
}

/// A header object with a string `alg` and no `crit` member.
pub(super) fn parse_header(header_json: &[u8]) -> Option<JwsHeader> {
    let mut header = serde_json::from_slice::<Map<String, Value>>(header_json).ok()?;
    if header.contains_key("crit") {
        return None;
    }
    let mut take = |member: &str| match header.remove(member) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    };
    Some(JwsHeader {
        alg: take("alg")?,
        kid: take("kid"),
    })
}

/// The `sub` claim and the optional `iss` claim, when both are valid principal
/// names.
pub(super) fn subject(payload_json: &[u8]) -> Option<TokenSubject> {
    #[derive(Deserialize)]
    struct Claims {
        #[serde(default, deserialize_with = "present")]
        iss: Option<PrincipalName>,
        sub: PrincipalName,
    }

    /// Rejects `null`, which `Option` would read as absent.
    fn present<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<PrincipalName>, D::Error> {
        PrincipalName::deserialize(deserializer).map(Some)
    }

    serde_json::from_slice::<Claims>(payload_json)
        .ok()
        .map(|claims| TokenSubject::new(claims.iss, claims.sub))
}

/// Upper bound on a JWK Set; 32 ML-DSA-87 keys are about 120 KiB.
const MAX_JWK_SET_BYTES: usize = 256 * 1024;

/// The `keys` array of a JWK Set object.
pub(super) fn parse_jwk_set(jwks: &str) -> Option<Vec<Value>> {
    if jwks.len() > MAX_JWK_SET_BYTES {
        return None;
    }
    let mut set = serde_json::from_str::<Map<String, Value>>(jwks).ok()?;
    match set.remove("keys")? {
        Value::Array(keys) => Some(keys),
        _ => None,
    }
}

/// A JWT `NumericDate` in whole seconds; fractional values are floored.
#[derive(Debug, Clone, Copy)]
struct NumericDate(i64);

impl<'de> Deserialize<'de> for NumericDate {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl de::Visitor<'_> for Visitor {
            type Value = NumericDate;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a numeric date")
            }

            fn visit_i64<E>(self, value: i64) -> Result<NumericDate, E> {
                Ok(NumericDate(value))
            }

            fn visit_u64<E>(self, value: u64) -> Result<NumericDate, E> {
                Ok(NumericDate(i64::try_from(value).unwrap_or(i64::MAX)))
            }

            fn visit_f64<E>(self, value: f64) -> Result<NumericDate, E> {
                // Float-to-int `as` saturates, which is the intended clamp for huge dates.
                Ok(NumericDate(value.floor() as i64))
            }
        }

        deserializer.deserialize_any(Visitor)
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct Claims {
    exp: Option<NumericDate>,
    nbf: Option<NumericDate>,
    iss: Option<String>,
    aud: Option<Audience>,
}

/// Registered-claim policy of a verifier.
pub(super) struct ClaimPolicy<'a> {
    pub(super) issuer: Option<&'a str>,
    pub(super) audience: Option<&'a str>,
    pub(super) leeway: Duration,
}

/// Checks `exp` (required), `nbf`, and the configured `iss` and `aud` at the Unix
/// second `now`.
///
/// Time arithmetic saturates, so no leeway value can overflow.
pub(super) fn claims_acceptable(payload_json: &[u8], policy: &ClaimPolicy<'_>, now: i64) -> bool {
    let Ok(claims) = serde_json::from_slice::<Claims>(payload_json) else {
        return false;
    };
    let leeway = i64::try_from(policy.leeway.as_secs()).unwrap_or(i64::MAX);
    let Some(exp) = claims.exp else {
        return false;
    };
    if exp.0.saturating_add(leeway) <= now {
        return false;
    }
    if claims
        .nbf
        .is_some_and(|nbf| nbf.0 > now.saturating_add(leeway))
    {
        return false;
    }
    if policy
        .issuer
        .is_some_and(|expected| claims.iss.as_deref() != Some(expected))
    {
        return false;
    }
    policy.audience.is_none_or(|expected| match &claims.aud {
        Some(Audience::One(aud)) => aud == expected,
        Some(Audience::Many(auds)) => auds.iter().any(|aud| aud == expected),
        None => false,
    })
}

/// Members of an AKP JWK (RFC 9964) that the importer reads.
///
/// Borrowed strings keep the base64 of `priv` inside the caller's buffer; an escaped
/// string cannot be borrowed and fails the whole parse.
#[derive(Deserialize)]
struct RawJwk<'a> {
    kty: Option<&'a str>,
    alg: Option<&'a str>,
    #[serde(rename = "use")]
    use_: Option<&'a str>,
    #[serde(rename = "pub")]
    public: Option<&'a str>,
    #[serde(rename = "priv")]
    private: Option<&'a str>,
}

/// A validated public AKP JWK.
pub(super) struct PublicAkp {
    pub(super) algorithm: MlDsaAlgorithm,
    pub(super) public: Vec<u8>,
}

/// A validated private AKP JWK; `public` is the optional `pub` to cross-check.
pub(super) struct PrivateAkp {
    pub(super) algorithm: MlDsaAlgorithm,
    pub(super) seed: Zeroizing<[u8; 32]>,
    pub(super) public: Option<Vec<u8>>,
}

fn decode_member(encoded: &str) -> Result<Vec<u8>, JwkProblem> {
    decode_segment(encoded).ok_or(JwkProblem::BadBase64)
}

fn decode_seed(
    encoded: &str,
    algorithm: MlDsaAlgorithm,
) -> Result<Zeroizing<[u8; 32]>, MlDsaKeyError> {
    let mut seed = Zeroizing::new([0u8; 32]);
    match URL_SAFE_NO_PAD.decode_slice(encoded, seed.as_mut_slice()) {
        Ok(len) if len == seed.len() => Ok(seed),
        Ok(_) | Err(DecodeSliceError::OutputSliceTooSmall) => {
            Err(MlDsaKeyError::InvalidSeed { algorithm })
        }
        Err(DecodeSliceError::DecodeError(_)) => {
            Err(MlDsaKeyError::InvalidJwk(JwkProblem::BadBase64))
        }
    }
}

/// Parses the JSON object and checks the members common to both key kinds.
fn parse_jwk(jwk: &str) -> Result<(MlDsaAlgorithm, RawJwk<'_>), JwkProblem> {
    // The derived `Deserialize` would also read an array positionally (#876).
    if !jwk.trim_ascii_start().starts_with('{') {
        return Err(JwkProblem::NotJson);
    }
    let raw: RawJwk<'_> = serde_json::from_str(jwk).map_err(|_| JwkProblem::NotJson)?;
    if raw.kty != Some("AKP") {
        return Err(JwkProblem::WrongKty);
    }
    let algorithm = raw
        .alg
        .and_then(MlDsaAlgorithm::from_jose_name)
        .ok_or(JwkProblem::UnknownAlg)?;
    if raw.use_.is_some_and(|usage| usage != "sig") {
        return Err(JwkProblem::WrongUse);
    }
    Ok((algorithm, raw))
}

pub(super) fn parse_public_akp(jwk: &str) -> Result<PublicAkp, JwkProblem> {
    let (algorithm, raw) = parse_jwk(jwk)?;
    if raw.private.is_some() {
        return Err(JwkProblem::PrivateInPublicJwk);
    }
    let public = decode_member(raw.public.ok_or(JwkProblem::MissingPub)?)?;
    Ok(PublicAkp { algorithm, public })
}

pub(super) fn parse_private_akp(jwk: &str) -> Result<PrivateAkp, MlDsaKeyError> {
    let (algorithm, raw) = parse_jwk(jwk).map_err(MlDsaKeyError::InvalidJwk)?;
    let seed = raw
        .private
        .ok_or(MlDsaKeyError::InvalidJwk(JwkProblem::MissingPriv))?;
    let public = raw
        .public
        .map(decode_member)
        .transpose()
        .map_err(MlDsaKeyError::InvalidJwk)?;
    Ok(PrivateAkp {
        algorithm,
        seed: decode_seed(seed, algorithm)?,
        public,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(leeway: Duration) -> ClaimPolicy<'static> {
        ClaimPolicy {
            issuer: None,
            audience: None,
            leeway,
        }
    }

    #[test]
    fn split_compact_requires_three_non_empty_segments() {
        assert!(split_compact("a.b.c").is_some());
        for bad in ["", "a.b", "a.b.c.d", "..", "a..c", ".b.c", "a.b."] {
            assert!(split_compact(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn split_compact_exposes_the_signed_prefix() {
        let jws = split_compact("h.p.s").expect("three segments");

        assert_eq!(
            (jws.header, jws.payload, jws.signing_input, jws.signature),
            ("h", "p", "h.p", "s")
        );
    }

    #[test]
    fn split_compact_rejects_a_token_over_the_cap() {
        let token = format!("a.{}.c", "b".repeat(MAX_TOKEN_BYTES));

        assert!(split_compact(&token).is_none());
    }

    #[test]
    fn decode_segment_refuses_padding_and_standard_alphabet() {
        assert_eq!(decode_segment("YQ"), Some(b"a".to_vec()));
        assert_eq!(decode_segment("YQ=="), None);
        assert_eq!(decode_segment("+/+/"), None);
    }

    #[test]
    fn parse_header_requires_a_string_alg_and_no_crit() {
        let header = parse_header(header_json(MlDsaAlgorithm::MlDsa44).as_bytes()).expect("header");

        assert_eq!((header.alg.as_str(), header.kid), ("ML-DSA-44", None));
        assert!(parse_header(br#"{"alg":"ML-DSA-44","crit":null}"#).is_none());
        assert!(parse_header(br#"{"alg":5}"#).is_none());
        assert!(parse_header(b"[]").is_none());
    }

    const NOW: i64 = 1_700_000_000;

    fn accepts(payload: &str, leeway_secs: u64) -> bool {
        let policy = policy(Duration::from_secs(leeway_secs));
        claims_acceptable(payload.as_bytes(), &policy, NOW)
    }

    #[test]
    fn claims_accept_fractional_and_reject_non_numeric_exp() {
        assert!(accepts(&format!(r#"{{"exp":{}.5}}"#, NOW + 100), 0));
        assert!(!accepts(r#"{"exp":"1"}"#, 0));
        assert!(!accepts(r#"{"exp":null}"#, 0));
    }

    #[test]
    fn claims_exp_is_rejected_from_the_end_of_the_leeway() {
        assert!(!accepts(&format!(r#"{{"exp":{}}}"#, NOW - 5), 5));
        assert!(accepts(&format!(r#"{{"exp":{}}}"#, NOW - 4), 5));
    }

    #[test]
    fn claims_nbf_is_accepted_up_to_the_end_of_the_leeway() {
        let token = |nbf: i64| format!(r#"{{"exp":{},"nbf":{nbf}}}"#, NOW + 100);

        assert!(accepts(&token(NOW + 5), 5));
        assert!(!accepts(&token(NOW + 6), 5));
    }

    #[test]
    fn claims_saturate_on_extreme_values() {
        assert!(claims_acceptable(
            br#"{"exp":1}"#,
            &policy(Duration::MAX),
            NOW
        ));
        assert!(claims_acceptable(
            br#"{"exp":18446744073709551615}"#,
            &policy(Duration::ZERO),
            NOW
        ));
        assert!(!claims_acceptable(
            br#"{"exp":-9223372036854775808}"#,
            &policy(Duration::ZERO),
            NOW
        ));
    }

    #[test]
    fn parse_akp_checks_members_in_a_fixed_order() {
        let pub_member = encode_segment(&[1; 4]);
        let public = |extra: &str| {
            format!(r#"{{"kty":"AKP","alg":"ML-DSA-44","pub":"{pub_member}"{extra}}}"#)
        };

        assert!(parse_public_akp(&public("")).is_ok());
        assert_eq!(
            parse_public_akp(&public(r#","priv":"AA""#)).err(),
            Some(JwkProblem::PrivateInPublicJwk)
        );
        assert_eq!(
            parse_private_akp(&public("")).err(),
            Some(MlDsaKeyError::InvalidJwk(JwkProblem::MissingPriv))
        );
        assert_eq!(
            parse_public_akp(r#"{"kty":"AKP","alg":"ML-DSA-44","pub":5}"#).err(),
            Some(JwkProblem::NotJson)
        );
        assert_eq!(parse_public_akp(" [] ").err(), Some(JwkProblem::NotJson));
    }
}
