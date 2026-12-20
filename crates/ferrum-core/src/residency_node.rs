// SPDX-License-Identifier: Apache-2.0
//! Node identity and in-node compute reads for the residency audit (R1).
//!
//! A compute reader on the same node (an execution gate or a TES worker) fetches DRS bytes
//! over `/stream` like any client. Without a marker that read would be logged as
//! `data_downloaded` with `data_left_node = true`, although the bytes never left the node.
//! The reader proves it is the configured in-node consumer with a shared token
//! (`[audit] compute_token_env`) and names its run in `X-Ferrum-Compute-Run`; the read is then
//! logged as `compute_input_read` with `data_left_node = false` and destination `compute:<run>`.

use sha2::{Digest, Sha256};
use std::sync::RwLock;

/// Header naming the compute run that reads the bytes.
pub const COMPUTE_RUN_HEADER: &str = "x-ferrum-compute-run";
/// Header carrying the shared in-node compute token.
pub const COMPUTE_TOKEN_HEADER: &str = "x-ferrum-compute-token";
/// Shortest token accepted (bytes); shorter values leave the feature off.
pub const MIN_TOKEN_LEN: usize = 32;

static COMPUTE_TOKEN: RwLock<Option<[u8; 32]>> = RwLock::new(None);
static NODE: RwLock<Option<NodeIdentity>> = RwLock::new(None);

/// What a node says about itself in a residency proof.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct NodeIdentity {
    pub name: Option<String>,
    pub jurisdiction: Option<String>,
}

fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}

/// Set (or clear with `None`) the in-node compute token. Returns false and clears it when the
/// token is shorter than [`MIN_TOKEN_LEN`].
pub fn set_compute_token(token: Option<&str>) -> bool {
    let value = token
        .map(str::trim)
        .filter(|t| t.len() >= MIN_TOKEN_LEN)
        .map(digest);
    let ok = value.is_some();
    if let Ok(mut g) = COMPUTE_TOKEN.write() {
        *g = value;
    }
    ok
}

/// Read the token from the environment variable named in config and install it.
pub fn install_compute_token_from_env(var: &str) -> bool {
    if var.trim().is_empty() {
        return set_compute_token(None);
    }
    let v = std::env::var(var).ok();
    let ok = set_compute_token(v.as_deref());
    if v.as_deref().is_some_and(|t| !t.trim().is_empty()) && !ok {
        tracing::warn!(
            "{var} is shorter than {MIN_TOKEN_LEN} characters; in-node compute reads are logged as downloads"
        );
    }
    ok
}

/// Whether in-node compute reads are configured.
pub fn compute_token_configured() -> bool {
    COMPUTE_TOKEN.read().map(|g| g.is_some()).unwrap_or(false)
}

fn valid_run_id(run: &str) -> bool {
    !run.is_empty()
        && run.len() <= 128
        && run
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

/// The run id of a read made by the configured in-node compute reader, if `run` and `token`
/// carry one. Any mismatch (no token configured, wrong token, malformed run) returns `None`,
/// and the read is logged as an ordinary download.
pub fn compute_read_run(run: Option<&str>, token: Option<&str>) -> Option<String> {
    let run = run?.trim();
    let token = token?.trim();
    let expected = (*COMPUTE_TOKEN.read().ok()?)?;
    // Compare digests: equal length, and a digest leaks nothing about the token.
    if digest(token) != expected || !valid_run_id(run) {
        return None;
    }
    Some(run.to_string())
}

/// Set the node identity shown in residency proofs.
pub fn set_node_identity(name: Option<&str>, jurisdiction: Option<&str>) {
    let clean = |v: Option<&str>| v.map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    let id = NodeIdentity {
        name: clean(name),
        jurisdiction: clean(jurisdiction).map(|j| j.to_ascii_uppercase()),
    };
    if let Ok(mut g) = NODE.write() {
        *g = Some(id);
    }
}

/// The node identity shown in residency proofs (empty when not configured).
pub fn node_identity() -> NodeIdentity {
    NODE.read().ok().and_then(|g| g.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test touches the process-wide state, so the cases run in order.
    #[test]
    fn compute_reads_need_the_configured_token_and_a_clean_run_id() {
        set_compute_token(None);
        assert!(!compute_token_configured());
        assert_eq!(
            compute_read_run(Some("run-1"), Some("x".repeat(40).as_str())),
            None
        );

        assert!(
            !set_compute_token(Some("short")),
            "short tokens leave it off"
        );
        assert!(!compute_token_configured());

        let token = "t".repeat(40);
        assert!(set_compute_token(Some(&token)));
        assert_eq!(
            compute_read_run(Some("tes:task-1"), Some(&token)),
            Some("tes:task-1".into())
        );
        assert_eq!(
            compute_read_run(Some("tes:task-1"), Some("u".repeat(40).as_str())),
            None
        );
        assert_eq!(compute_read_run(None, Some(&token)), None);
        assert_eq!(compute_read_run(Some("a b"), Some(&token)), None);
        assert_eq!(compute_read_run(Some(&"r".repeat(129)), Some(&token)), None);
        set_compute_token(None);

        set_node_identity(Some(" demo "), Some("de"));
        assert_eq!(
            node_identity(),
            NodeIdentity {
                name: Some("demo".into()),
                jurisdiction: Some("DE".into())
            }
        );
        set_node_identity(None, None);
        assert_eq!(node_identity(), NodeIdentity::default());
    }
}
