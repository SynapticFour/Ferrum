// SPDX-License-Identifier: Apache-2.0
//! Generate the node Crypt4GH key pair (`node.sec` 0600, `node.pub` 0644). Used by
//! ferrum-init and by operators who keep the key outside the object store
//! (Kubernetes Secret, separate volume). Never replaces an existing key.
//!
//! `ferrum-node-keygen [DIR]` (default `/data/ferrum/keys`)
//! - `CRYPT4GH_MASTER_KEY_ID`: key id, default `node`.
//! - `CRYPT4GH_KEY_OWNER=UID:GID`: hand the directory and both files to this owner
//!   (Unix, needs root), e.g. `65532:65532` for the distroless `nonroot` gateway image.
use std::path::PathBuf;

fn main() {
    let dir: PathBuf = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/data/ferrum/keys"));
    let key_id = std::env::var("CRYPT4GH_MASTER_KEY_ID").unwrap_or_else(|_| "node".to_string());
    let (sec, pub_key) = ferrum_crypt4gh::node_key_paths(&dir, &key_id);
    if sec.is_file() && pub_key.is_file() {
        eprintln!(
            "ferrum-node-keygen: keys already present at {}",
            dir.display()
        );
        set_owner(&dir, &sec, &pub_key);
        return;
    }
    ferrum_crypt4gh::generate_node_keypair(&dir, &key_id).unwrap_or_else(|e| {
        eprintln!("ferrum-node-keygen: failed: {e}");
        std::process::exit(1);
    });
    set_owner(&dir, &sec, &pub_key);
    eprintln!(
        "ferrum-node-keygen: wrote {} (0600) and {}. Back up the secret key: objects encrypted to it cannot be read without it.",
        sec.display(),
        pub_key.display()
    );
}

#[cfg(unix)]
fn set_owner(dir: &std::path::Path, sec: &std::path::Path, public: &std::path::Path) {
    let Ok(spec) = std::env::var("CRYPT4GH_KEY_OWNER") else {
        return;
    };
    let parse = |s: &str| s.trim().parse::<u32>().ok();
    let (uid, gid) = match spec.split_once(':') {
        Some((u, g)) => (parse(u), parse(g)),
        None => (parse(&spec), None),
    };
    if uid.is_none() {
        eprintln!("ferrum-node-keygen: CRYPT4GH_KEY_OWNER must be UID or UID:GID, got {spec:?}");
        std::process::exit(1);
    }
    for path in [dir, sec, public] {
        if let Err(e) = std::os::unix::fs::chown(path, uid, gid) {
            eprintln!("ferrum-node-keygen: chown {}: {e}", path.display());
            std::process::exit(1);
        }
    }
}

#[cfg(not(unix))]
fn set_owner(_dir: &std::path::Path, _sec: &std::path::Path, _public: &std::path::Path) {}
