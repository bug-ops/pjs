//! Private JOSE helpers for the ML-DSA adapter: compact JWS framing, header and claim
//! checks, and AKP JWK parsing.

use super::{JwkProblem, MlDsaAlgorithm};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Deserializer, de};
use serde_json::{Map, Value};
use std::{
    fmt,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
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

/// The header must name exactly `algorithm` and carry no `crit` member.
pub(super) fn header_matches(header_json: &[u8], algorithm: MlDsaAlgorithm) -> bool {
    let Ok(header) = serde_json::from_slice::<Map<String, Value>>(header_json) else {
        return false;
    };
    !header.contains_key("crit")
        && header.get("alg").and_then(Value::as_str) == Some(algorithm.jose_name())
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

fn unix_now() -> Option<i64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    Some(i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX))
}

/// Checks `exp` (required), `nbf`, and the configured `iss` and `aud`.
///
/// Time arithmetic saturates, so no leeway value can overflow.
pub(super) fn claims_acceptable(payload_json: &[u8], policy: &ClaimPolicy<'_>) -> bool {
    let Ok(claims) = serde_json::from_slice::<Claims>(payload_json) else {
        return false;
    };
    let Some(now) = unix_now() else {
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

/// A validated AKP JWK: algorithm plus decoded key material.
pub(super) struct Akp {
    pub(super) algorithm: MlDsaAlgorithm,
    pub(super) public: Option<Vec<u8>>,
    pub(super) seed: Option<Zeroizing<Vec<u8>>>,
}

fn decode_member(encoded: &str) -> Result<Vec<u8>, JwkProblem> {
    decode_segment(encoded).ok_or(JwkProblem::BadBase64)
}

fn decode_secret(encoded: &str) -> Result<Zeroizing<Vec<u8>>, JwkProblem> {
    let mut decoded = Zeroizing::new(Vec::with_capacity(encoded.len().div_ceil(4) * 3));
    URL_SAFE_NO_PAD
        .decode_vec(encoded, &mut decoded)
        .map_err(|_| JwkProblem::BadBase64)?;
    Ok(decoded)
}

/// How a JWK import treats the private member.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JwkKind {
    Public,
    Private,
}

pub(super) fn parse_akp(jwk: &str, kind: JwkKind) -> Result<Akp, JwkProblem> {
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
    match kind {
        JwkKind::Public => {
            if raw.private.is_some() {
                return Err(JwkProblem::PrivateInPublicJwk);
            }
            let public = raw.public.ok_or(JwkProblem::MissingPub)?;
            Ok(Akp {
                algorithm,
                public: Some(decode_member(public)?),
                seed: None,
            })
        }
        JwkKind::Private => {
            let seed = raw.private.ok_or(JwkProblem::MissingPriv)?;
            Ok(Akp {
                algorithm,
                public: raw.public.map(decode_member).transpose()?,
                seed: Some(decode_secret(seed)?),
            })
        }
    }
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

    fn now() -> i64 {
        unix_now().expect("clock after 1970")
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
    fn header_matches_requires_exact_alg_and_no_crit() {
        let alg = MlDsaAlgorithm::MlDsa44;

        assert!(header_matches(header_json(alg).as_bytes(), alg));
        assert!(!header_matches(br#"{"alg":"ML-DSA-44","crit":null}"#, alg));
        assert!(!header_matches(br#"{"alg":"ML-DSA-65"}"#, alg));
        assert!(!header_matches(b"[]", alg));
    }

    #[test]
    fn claims_accept_fractional_and_reject_non_numeric_exp() {
        let exp = now() + 100;

        assert!(claims_acceptable(
            format!(r#"{{"exp":{exp}.5}}"#).as_bytes(),
            &policy(Duration::ZERO)
        ));
        assert!(!claims_acceptable(
            br#"{"exp":"1"}"#,
            &policy(Duration::ZERO)
        ));
        assert!(!claims_acceptable(
            br#"{"exp":null}"#,
            &policy(Duration::ZERO)
        ));
    }

    #[test]
    fn claims_leeway_decides_a_just_expired_token() {
        let payload = format!(r#"{{"exp":{}}}"#, now() - 1);

        assert!(!claims_acceptable(
            payload.as_bytes(),
            &policy(Duration::ZERO)
        ));
        assert!(claims_acceptable(
            payload.as_bytes(),
            &policy(Duration::from_secs(5))
        ));
    }

    #[test]
    fn claims_saturate_on_extreme_values() {
        assert!(claims_acceptable(br#"{"exp":1}"#, &policy(Duration::MAX)));
        assert!(claims_acceptable(
            br#"{"exp":18446744073709551615}"#,
            &policy(Duration::ZERO)
        ));
        assert!(!claims_acceptable(
            br#"{"exp":-9223372036854775808}"#,
            &policy(Duration::ZERO)
        ));
    }

    #[test]
    fn parse_akp_checks_members_in_a_fixed_order() {
        let pub_member = encode_segment(&[1; 4]);
        let public = |extra: &str| {
            format!(r#"{{"kty":"AKP","alg":"ML-DSA-44","pub":"{pub_member}"{extra}}}"#)
        };

        assert!(parse_akp(&public(""), JwkKind::Public).is_ok());
        assert_eq!(
            parse_akp(&public(r#","priv":"AA""#), JwkKind::Public).err(),
            Some(JwkProblem::PrivateInPublicJwk)
        );
        assert_eq!(
            parse_akp(&public(""), JwkKind::Private).err(),
            Some(JwkProblem::MissingPriv)
        );
        assert_eq!(
            parse_akp(
                r#"{"kty":"AKP","alg":"ML-DSA-44","pub":5}"#,
                JwkKind::Public
            )
            .err(),
            Some(JwkProblem::NotJson)
        );
    }
}
