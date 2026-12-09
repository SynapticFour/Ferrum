// SPDX-License-Identifier: Apache-2.0
//! Create the node key pair on first start (ADR-041).
//!
//! The vendored `crypt4gh::keys::generate_keys` writes the secret key with a
//! read-only flag only (world-readable on Unix), without fsync, straight to the
//! final path. This module writes both files under temporary names, restricts the
//! secret key to its owner (0600, directory 0700), syncs, checks that the pair
//! loads and matches, and only then renames them into place. An existing key file
//! is never replaced.

use crate::error::{Crypt4GHError, Result};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Paths of a node key pair: `{dir}/{id}.sec` and `{dir}/{id}.pub`.
pub fn node_key_paths(dir: &Path, key_id: &str) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("{key_id}.sec")),
        dir.join(format!("{key_id}.pub")),
    )
}

/// Create `{id}.sec` (0600) and `{id}.pub` (0644) in `dir` (created with 0700).
///
/// Fails without writing anything if either file already exists. The secret key
/// has no passphrase: the gateway must start unattended. Protect the directory,
/// and keep a backup of the secret key: objects encrypted to it cannot be read
/// without it.
pub fn generate_node_keypair(dir: &Path, key_id: &str) -> Result<(PathBuf, PathBuf)> {
    crate::require_key_id(key_id)?;
    let (sec, public) = node_key_paths(dir, key_id);
    if sec.exists() || public.exists() {
        return Err(Crypt4GHError::KeyError(format!(
            "refusing to replace an existing key file in {} ({}.sec / {}.pub)",
            dir.display(),
            key_id,
            key_id
        )));
    }
    fs::create_dir_all(dir)?;
    set_mode(dir, 0o700)?;

    let tag = format!(".ferrum-partial-{}-{}", std::process::id(), nanos());
    let tmp_sec = dir.join(format!("{key_id}.sec{tag}"));
    let tmp_pub = dir.join(format!("{key_id}.pub{tag}"));
    let result = (|| -> Result<()> {
        crypt4gh::keys::generate_keys(
            tmp_sec.clone(),
            tmp_pub.clone(),
            Ok(String::new()),
            Some(format!("Ferrum node key {key_id}")),
        )?;
        set_mode(&tmp_sec, 0o600)?;
        set_mode(&tmp_pub, 0o644)?;
        sync_file(&tmp_sec)?;
        sync_file(&tmp_pub)?;
        check_pair(&tmp_sec, &tmp_pub)?;
        if sec.exists() || public.exists() {
            return Err(Crypt4GHError::KeyError(format!(
                "a key file appeared in {} while generating; not replacing it",
                dir.display()
            )));
        }
        // Secret first: readiness checks look for the public key.
        fs::rename(&tmp_sec, &sec)?;
        fs::rename(&tmp_pub, &public)?;
        sync_dir(dir)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp_sec);
        let _ = fs::remove_file(&tmp_pub);
    }
    result.map(|()| (sec, public))
}

/// The secret key loads without a passphrase and belongs to the public key.
fn check_pair(sec: &Path, public: &Path) -> Result<()> {
    let sk = crypt4gh::keys::get_private_key(sec.to_path_buf(), Ok(String::new()))?;
    let pk = crypt4gh::keys::get_public_key(public.to_path_buf())?;
    let derived = x25519_public(&sk[..32]);
    if derived.as_slice() != pk.as_slice() {
        return Err(Crypt4GHError::KeyError(
            "generated secret and public key do not match".into(),
        ));
    }
    Ok(())
}

fn x25519_public(sk: &[u8]) -> [u8; 32] {
    let mut secret = [0u8; 32];
    secret.copy_from_slice(sk);
    *crypt4gh::kx::SecretKey::from(secret).public_key().as_ref()
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn sync_file(path: &Path) -> io::Result<()> {
    fs::OpenOptions::new().read(true).open(path)?.sync_all()
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    fs::File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "ferrum-keygen-{name}-{}-{}",
            std::process::id(),
            nanos()
        ))
    }

    #[test]
    fn creates_a_matching_pair_with_owner_only_secret() {
        let dir = tmp("ok").join("keys");
        let (sec, public) = generate_node_keypair(&dir, "node").unwrap();
        check_pair(&sec, &public).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&sec), 0o600);
            assert_eq!(mode(&public), 0o644);
            assert_eq!(mode(&dir), 0o700);
        }
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("ferrum-partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn never_replaces_an_existing_key() {
        let dir = tmp("exists");
        generate_node_keypair(&dir, "node").unwrap();
        let before = fs::read(dir.join("node.sec")).unwrap();
        assert!(generate_node_keypair(&dir, "node").is_err());
        assert_eq!(fs::read(dir.join("node.sec")).unwrap(), before);

        let lone = tmp("lone-pub");
        fs::create_dir_all(&lone).unwrap();
        fs::write(lone.join("node.pub"), b"x").unwrap();
        assert!(generate_node_keypair(&lone, "node").is_err());
        assert!(!lone.join("node.sec").exists());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(lone);
    }

    #[test]
    fn rejects_a_key_id_that_is_a_path() {
        let dir = tmp("badid");
        assert!(generate_node_keypair(&dir, "../node").is_err());
        assert!(!dir.exists());
    }
}
