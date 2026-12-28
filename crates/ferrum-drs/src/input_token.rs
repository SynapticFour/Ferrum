// SPDX-License-Identifier: Apache-2.0
//! Short-lived capability for one object, handed to a workflow engine (ADR-047).
//!
//! A workflow engine has no Passport. It is given a URL for each `drs://` input, and
//! that URL has to work on its own: Nextflow, CWL and WDL take a string for a file
//! parameter and cannot attach headers to it. So the capability travels in the URL.
//!
//! What this is **not**: a way past the access check. The check runs when the token is
//! minted, under the submitter's own claims, through the same `check_object_byte_access`
//! that DRS `/stream` and an htsget ticket pass. The token records a decision already
//! taken and says only "this one object, until then". It cannot widen what its holder
//! may read, because it names exactly one object id.
//!
//! Deliberately not a JWT, and deliberately not signed with `auth.jwt_secret`. A token
//! signed with the secret Ferrum validates incoming Passports with would be accepted as
//! a Passport; and a JWT-shaped capability invites exactly the confusion this is meant
//! to avoid. The `fwi1.` prefix makes it unmistakably not a Passport.
//!
//! The cost of putting a credential in a URL is that URLs reach logs -- the engine's, a
//! proxy's, a shell history. That is why it names one object, carries an expiry, and is
//! useless for anything else. It is still a credential: an operator who logs full URLs
//! is logging it.

use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Marks a workflow-input capability. Version 1.
const PREFIX: &str = "fwi1";

/// The query parameter the engine's URL carries.
pub const QUERY_PARAM: &str = "input_token";

/// What a minted token says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputToken {
    /// The one canonical object id this opens. Nothing else.
    pub object_id: String,
    /// The run it was minted for, for audit. Not checked on use: a run id is not a
    /// secret, and a token that only works for a run would have to be re-minted every
    /// time an engine retried a task.
    pub run_id: String,
    /// Unix seconds after which it opens nothing.
    pub expires_at: i64,
}

/// Why a token was refused. The caller maps these to a status; none of them says which
/// part of the token was wrong to its holder.
#[derive(Debug, PartialEq, Eq)]
pub enum TokenError {
    /// Not a token of this kind at all.
    Malformed,
    /// The signature does not match this node's secret.
    BadSignature,
    /// Past its expiry.
    Expired,
    /// Valid, but for a different object than the one being read.
    WrongObject,
}

impl std::fmt::Display for TokenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            // One wording for every refusal a holder can see: which part was wrong is
            // not the holder's business, and saying so helps only someone guessing.
            TokenError::Malformed
            | TokenError::BadSignature
            | TokenError::Expired
            | TokenError::WrongObject => {
                "this workflow input link is not valid for this object, or has expired"
            }
        };
        f.write_str(s)
    }
}

fn payload_bytes(token: &InputToken) -> Vec<u8> {
    // Compact and unambiguous: the fields cannot contain the separator, because an
    // object id and a run id are checked below.
    format!(
        "{}\n{}\n{}",
        token.object_id, token.run_id, token.expires_at
    )
    .into_bytes()
}

fn sign(secret: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(payload);
    mac.finalize().into_bytes().to_vec()
}

/// An id that cannot break the payload encoding above. Object ids here are ULIDs,
/// aliases or names; a newline in one would let two different tokens share a payload.
fn id_is_safe(id: &str) -> bool {
    !id.is_empty() && !id.contains('\n') && id.len() <= 512
}

/// Mint a capability for one object. The caller has already decided the holder may read
/// it; this only records that.
pub fn mint(
    secret: &[u8],
    object_id: &str,
    run_id: &str,
    expires_at: i64,
) -> Result<String, TokenError> {
    if secret.is_empty() || !id_is_safe(object_id) || !id_is_safe(run_id) {
        return Err(TokenError::Malformed);
    }
    let token = InputToken {
        object_id: object_id.to_string(),
        run_id: run_id.to_string(),
        expires_at,
    };
    let payload = payload_bytes(&token);
    let mac = sign(secret, &payload);
    Ok(format!(
        "{PREFIX}.{}.{}",
        B64.encode(&payload),
        B64.encode(mac)
    ))
}

/// Check a token and say what it opens. `now` is Unix seconds.
pub fn verify(secret: &[u8], raw: &str, now: i64) -> Result<InputToken, TokenError> {
    if secret.is_empty() {
        return Err(TokenError::BadSignature);
    }
    let mut parts = raw.split('.');
    let (Some(prefix), Some(payload_b64), Some(mac_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(TokenError::Malformed);
    };
    if prefix != PREFIX {
        return Err(TokenError::Malformed);
    }
    let payload = B64.decode(payload_b64).map_err(|_| TokenError::Malformed)?;
    let mac = B64.decode(mac_b64).map_err(|_| TokenError::Malformed)?;

    // Constant-time, and before the payload is interpreted: nothing inside an unsigned
    // payload is worth parsing.
    let mut check = HmacSha256::new_from_slice(secret).expect("HMAC takes a key of any length");
    check.update(&payload);
    check
        .verify_slice(&mac)
        .map_err(|_| TokenError::BadSignature)?;

    let text = String::from_utf8(payload).map_err(|_| TokenError::Malformed)?;
    let mut fields = text.split('\n');
    let (Some(object_id), Some(run_id), Some(exp), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return Err(TokenError::Malformed);
    };
    let expires_at: i64 = exp.parse().map_err(|_| TokenError::Malformed)?;
    if now >= expires_at {
        return Err(TokenError::Expired);
    }
    Ok(InputToken {
        object_id: object_id.to_string(),
        run_id: run_id.to_string(),
        expires_at,
    })
}

/// Check a token and that it is for this object. The object check is the whole point:
/// a token is a capability for one object and must not open its neighbour.
pub fn verify_for_object(
    secret: &[u8],
    raw: &str,
    canonical_object_id: &str,
    now: i64,
) -> Result<InputToken, TokenError> {
    let token = verify(secret, raw, now)?;
    if token.object_id != canonical_object_id {
        return Err(TokenError::WrongObject);
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"a node secret, 32 bytes or more and not the JWT one";

    #[test]
    fn it_opens_the_object_it_names() {
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        let got = verify_for_object(SECRET, &t, "obj-a", 1_000).unwrap();
        assert_eq!(got.object_id, "obj-a");
        assert_eq!(got.run_id, "run-1");
    }

    #[test]
    fn a_token_for_one_object_does_not_open_another() {
        // The reason this type exists. If this ever passes something else, a workflow
        // input is a way to read any object whose id you can guess.
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        assert_eq!(
            verify_for_object(SECRET, &t, "obj-b", 1_000).unwrap_err(),
            TokenError::WrongObject
        );
    }

    #[test]
    fn it_stops_opening_anything_after_its_expiry() {
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        assert_eq!(
            verify_for_object(SECRET, &t, "obj-a", 2_000).unwrap_err(),
            TokenError::Expired
        );
        assert_eq!(
            verify_for_object(SECRET, &t, "obj-a", 9_999).unwrap_err(),
            TokenError::Expired
        );
    }

    #[test]
    fn another_nodes_secret_does_not_open_it() {
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        assert_eq!(
            verify_for_object(b"some other node", &t, "obj-a", 1_000).unwrap_err(),
            TokenError::BadSignature
        );
    }

    #[test]
    fn the_payload_cannot_be_edited_without_the_secret() {
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        let mut parts = t.split('.');
        let (prefix, _payload, mac) = (
            parts.next().unwrap(),
            parts.next().unwrap(),
            parts.next().unwrap(),
        );
        // Same shape, a later expiry and another object, the original signature.
        let forged_payload = B64.encode(b"obj-b\nrun-1\n9999999999");
        let forged = format!("{prefix}.{forged_payload}.{mac}");
        assert_eq!(
            verify(SECRET, &forged, 1_000).unwrap_err(),
            TokenError::BadSignature
        );
    }

    #[test]
    fn a_passport_shaped_string_is_not_one_of_these() {
        // Nothing that looks like a JWT may be mistaken for a capability, and the
        // reverse: the prefix is what keeps the two apart.
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJhIn0.c2lnbmF0dXJl";
        assert_eq!(
            verify(SECRET, jwt, 1_000).unwrap_err(),
            TokenError::Malformed
        );
    }

    #[test]
    fn an_id_with_a_newline_is_refused_rather_than_signed() {
        // Two different (object, run) pairs must never share a payload.
        assert_eq!(
            mint(SECRET, "obj-a\nrun-9", "run-1", 2_000).unwrap_err(),
            TokenError::Malformed
        );
        assert_eq!(
            mint(SECRET, "obj-a", "run\n1", 2_000).unwrap_err(),
            TokenError::Malformed
        );
    }

    #[test]
    fn without_a_secret_nothing_is_minted_and_nothing_verifies() {
        assert_eq!(
            mint(b"", "obj-a", "run-1", 2_000).unwrap_err(),
            TokenError::Malformed
        );
        let t = mint(SECRET, "obj-a", "run-1", 2_000).unwrap();
        assert_eq!(
            verify(b"", &t, 1_000).unwrap_err(),
            TokenError::BadSignature
        );
    }

    #[test]
    fn every_refusal_tells_the_holder_the_same_thing() {
        // Which part was wrong helps only someone guessing.
        let messages: std::collections::BTreeSet<String> = [
            TokenError::Malformed,
            TokenError::BadSignature,
            TokenError::Expired,
            TokenError::WrongObject,
        ]
        .iter()
        .map(|e| e.to_string())
        .collect();
        assert_eq!(messages.len(), 1, "refusals must not be distinguishable");
    }
}
