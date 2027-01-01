// SPDX-License-Identifier: Apache-2.0
//! Append-only cryptographically chained data residency audit log.
//! Timestamps in the hash are microsecond Zulu so Postgres timestamptz round-trips
//! match (`to_rfc3339()` nanos / `+00:00` vs `Z` used to break `chain_valid`).
//!
//! Appends take the previous hash and insert the new row in one transaction.
//! A failed `append` returns the error (fail closed for callers that propagate
//! it). `append_warn` logs the error and returns; that is not fail-closed.

use ferrum_core::error::{FerrumError, Result};
use ferrum_core::pool::FerrumPool;
use ferrum_core::timefmt::{parse_rfc3339, WireTime};
use ferrum_core::AuditEvent;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::Connection;
use time::OffsetDateTime;

pub const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

// --- D1: pseudonymous requesters --------------------------------------------------------

static PSEUDONYM_KEY: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

/// Turn on pseudonymous requesters for this process (`[audit] pseudonymize_requesters`):
/// from here on a requester is stored as `psn:` + HMAC-SHA-256(key, subject), first 32 hex
/// digits. Same subject, same pseudonym on this node; another node's key gives another.
/// Destroying the key makes the stored pseudonyms unlinkable to people. Returns false if
/// a key was already set (it stays).
pub fn set_pseudonym_key(key: [u8; 32]) -> bool {
    PSEUDONYM_KEY.set(key).is_ok()
}

/// Read the node's pseudonym key, creating 32 random bytes (mode 0600) on first use.
pub fn load_or_create_pseudonym_key(path: &std::path::Path) -> Result<[u8; 32]> {
    if let Ok(bytes) = std::fs::read(path) {
        let key: [u8; 32] = bytes
            .get(..32)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| {
                FerrumError::ValidationError(format!(
                    "{}: pseudonym key must hold at least 32 bytes",
                    path.display()
                ))
            })?;
        return Ok(key);
    }
    let mut key = [0u8; 32];
    let seed = format!(
        "{}:{}:{:?}",
        ulid_like_entropy(),
        std::process::id(),
        OffsetDateTime::now_utc()
    );
    key.copy_from_slice(&Sha256::digest(seed.as_bytes()));
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| FerrumError::StorageError(e.into()))?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    let mut f = opts
        .open(path)
        .map_err(|e| FerrumError::StorageError(e.into()))?;
    f.write_all(&key)
        .map_err(|e| FerrumError::StorageError(e.into()))?;
    Ok(key)
}

/// Random bytes from the OS (via /dev/urandom where present), hex.
fn ulid_like_entropy() -> String {
    let mut buf = [0u8; 32];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut buf);
    }
    hex::encode(buf)
}

fn hmac_sha256(key: &[u8; 32], msg: &[u8]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for (i, k) in key.iter().enumerate() {
        ipad[i] ^= k;
        opad[i] ^= k;
    }
    let inner = Sha256::new()
        .chain_update(ipad)
        .chain_update(msg)
        .finalize();
    Sha256::new()
        .chain_update(opad)
        .chain_update(inner)
        .finalize()
        .into()
}

/// The pseudonym of `subject` under `key`.
pub fn pseudonym_with(key: &[u8; 32], subject: &str) -> String {
    format!(
        "psn:{}",
        &hex::encode(hmac_sha256(key, subject.as_bytes()))[..32]
    )
}

/// What the log stores for a requester: the subject, or its pseudonym when a key is set.
pub fn stored_requester(requester: Option<&str>) -> Option<String> {
    let r = requester?;
    match PSEUDONYM_KEY.get() {
        Some(key) if !r.starts_with("psn:") => Some(pseudonym_with(key, r)),
        _ => Some(r.to_string()),
    }
}

/// A sealed segment of the chain (D1): rows up to `sealed_through_id` were written to
/// `archive_name` (SHA-256 `archive_sha256`) and removed from the table; the next row's
/// `prev_hash` is `last_entry_hash`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResidencyCheckpoint {
    pub sealed_through_id: i64,
    pub last_entry_hash: String,
    pub entry_count: i64,
    pub archive_name: String,
    pub archive_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResidencyAuditEntry {
    pub id: i64,
    #[serde(with = "ferrum_core::timefmt::serde_utc")]
    pub timestamp: OffsetDateTime,
    pub event_type: String,
    pub drs_id: Option<String>,
    pub requester: Option<String>,
    pub destination: Option<String>,
    pub data_left_node: bool,
    pub bytes_transferred: Option<i64>,
    pub prev_hash: String,
    pub entry_hash: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResidencyAuditQueryResult {
    pub entries: Vec<ResidencyAuditEntry>,
    pub chain_valid: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResidencyVerifyResult {
    pub chain_valid: bool,
    pub entry_count: i64,
    #[serde(with = "ferrum_core::timefmt::serde_utc_opt")]
    pub first_timestamp: Option<OffsetDateTime>,
    #[serde(with = "ferrum_core::timefmt::serde_utc_opt")]
    pub last_timestamp: Option<OffsetDateTime>,
    pub last_hash: Option<String>,
}

pub struct ResidencyAuditLog {
    pool: FerrumPool,
    /// One in-process writer at a time. The database transaction in `append`
    /// also serializes writers that do not share this mutex.
    write_lock: tokio::sync::Mutex<()>,
}

/// Postgres advisory lock held for the duration of one audit insert.
const RESIDENCY_APPEND_LOCK: i64 = 4_829_100_174;

impl ResidencyAuditLog {
    pub fn new(pool: FerrumPool) -> Self {
        Self {
            pool,
            write_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Append one residency row and return its id.
    ///
    /// The previous hash is read and the new row is inserted in one
    /// transaction (`BEGIN IMMEDIATE` on SQLite, `pg_advisory_xact_lock` on
    /// Postgres). Concurrent appends therefore extend one chain.
    ///
    /// A failed insert returns `Err`. Callers that move or register bytes and
    /// use this method fail the request (fail closed). There is no setting
    /// that turns a failed `append` into success. [`Self::append_warn`] logs
    /// the error and returns; that path is not fail-closed.
    pub async fn append(
        &self,
        event_type: &str,
        drs_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    ) -> Result<i64> {
        let _guard = self.write_lock.lock().await;
        self.append_locked(&[AuditEvent {
            event_type,
            object_id: drs_id,
            requester,
            destination,
            data_left_node,
            bytes_transferred,
        }])
        .await
    }

    /// Append the events of one request in their order: all of them, or none.
    ///
    /// Every entry carries the hash of the one before it, so writers queue. A batch queues once
    /// and commits once. One entry at a time, that wait for the disk was what limited
    /// `POST /api/v1/ingest/register` to about 250 files per second.
    pub async fn append_all(&self, events: &[AuditEvent<'_>]) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let _guard = self.write_lock.lock().await;
        self.append_locked(events).await.map(|_| ())
    }

    /// Returns the id of the last entry. `events` is not empty, and the caller holds the lock.
    async fn append_locked(&self, events: &[AuditEvent<'_>]) -> Result<i64> {
        let requesters: Vec<Option<String>> = events
            .iter()
            .map(|e| stored_requester(e.requester))
            .collect();
        let events: Vec<AuditEvent<'_>> = events
            .iter()
            .zip(&requesters)
            .map(|(e, r)| AuditEvent {
                requester: r.as_deref(),
                ..*e
            })
            .collect();
        match &self.pool {
            FerrumPool::Sqlite(pool) => append_sqlite(pool, &events).await,
            FerrumPool::Postgres(pool) => append_postgres(pool, &events).await,
        }
    }

    /// Append an audit row and log a warning if the insert fails.
    ///
    /// This is not fail-closed. The caller continues when the insert fails.
    /// `POST /api/v1/ingest/register` does not use this method.
    pub async fn append_warn(
        &self,
        event_type: &str,
        drs_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    ) {
        if let Err(e) = self
            .append(
                event_type,
                drs_id,
                requester,
                destination,
                data_left_node,
                bytes_transferred,
            )
            .await
        {
            tracing::warn!(
                error = %e,
                event_type,
                drs_id,
                "residency audit append failed"
            );
        }
    }

    pub async fn query_range(
        &self,
        from: Option<OffsetDateTime>,
        to: Option<OffsetDateTime>,
    ) -> Result<ResidencyAuditQueryResult> {
        self.query_range_for_requester(from, to, None, true).await
    }

    /// Query audit entries; non-admin callers only see rows matching `requester`.
    pub async fn query_range_for_requester(
        &self,
        from: Option<OffsetDateTime>,
        to: Option<OffsetDateTime>,
        requester: Option<&str>,
        is_admin: bool,
    ) -> Result<ResidencyAuditQueryResult> {
        let stored = stored_requester(requester);
        let entries = self
            .fetch_filtered(from, to, stored.as_deref(), is_admin)
            .await?;
        // One person's entries are not a chain of their own: judged alone they looked broken.
        let chain_valid = if is_admin {
            let start = self.chain_start_for(entries.first()).await?;
            verify_chain_from(&entries, &start)
        } else {
            self.verify().await?.chain_valid
        };
        Ok(ResidencyAuditQueryResult {
            entries,
            chain_valid,
        })
    }

    pub async fn verify(&self) -> Result<ResidencyVerifyResult> {
        let entries = self.fetch_all_ordered().await?;
        let start = self.chain_start_for(entries.first()).await?;
        let chain_valid = verify_chain_from(&entries, &start);
        Ok(ResidencyVerifyResult {
            chain_valid,
            entry_count: entries.len() as i64,
            first_timestamp: entries.first().map(|e| e.timestamp),
            last_timestamp: entries.last().map(|e| e.timestamp),
            last_hash: entries.last().map(|e| e.entry_hash.clone()),
        })
    }

    /// The newest checkpoint (D1), if any segment was archived.
    pub async fn latest_checkpoint(&self) -> Result<Option<ResidencyCheckpoint>> {
        const SQL: &str = "SELECT sealed_through_id, last_entry_hash, entry_count, archive_name, archive_sha256 FROM residency_audit_checkpoints ORDER BY sealed_through_id DESC LIMIT 1";
        type Row = (i64, String, i64, String, String);
        let res: std::result::Result<Option<Row>, sqlx::Error> = match &self.pool {
            FerrumPool::Postgres(p) => sqlx::query_as(SQL).fetch_optional(p).await,
            FerrumPool::Sqlite(p) => sqlx::query_as(SQL).fetch_optional(p).await,
        };
        // A database whose ferrum-audit migrations have not run has no checkpoints table:
        // nothing was archived there.
        let row = match res {
            Ok(r) => r,
            Err(sqlx::Error::Database(e))
                if e.message().contains("no such table")
                    || e.message().contains("does not exist") =>
            {
                None
            }
            Err(e) => return Err(e.into()),
        };
        Ok(row.map(|(id, h, n, name, sha)| ResidencyCheckpoint {
            sealed_through_id: id,
            last_entry_hash: h,
            entry_count: n,
            archive_name: name,
            archive_sha256: sha,
        }))
    }

    /// Where the chain starts for a list that begins with `first`: the genesis hash, or
    /// the last archived hash when the rows before `first` were archived (D1).
    async fn chain_start_for(&self, first: Option<&ResidencyAuditEntry>) -> Result<String> {
        let Some(first) = first else {
            return Ok(GENESIS_HASH.to_string());
        };
        if first.prev_hash == GENESIS_HASH {
            return Ok(GENESIS_HASH.to_string());
        }
        Ok(match self.latest_checkpoint().await? {
            Some(cp) if cp.sealed_through_id < first.id => cp.last_entry_hash,
            _ => GENESIS_HASH.to_string(),
        })
    }

    /// Archive every entry older than `cutoff` (D1, `[audit] retention_days`): verify the
    /// segment, write it to `dir` as JSON Lines (a header line, then one entry per line),
    /// record a checkpoint with the file's SHA-256, remove the rows, and append a
    /// `residency_archived` entry naming the file and its hash. The remaining chain stays
    /// verifiable from the checkpoint, and the archive from its header. A segment whose
    /// chain does not verify is not archived (`Err`).
    pub async fn archive_older_than(
        &self,
        cutoff: OffsetDateTime,
        dir: &std::path::Path,
    ) -> Result<Option<ResidencyCheckpoint>> {
        let guard = self.write_lock.lock().await;
        let all = self.fetch_all_ordered().await?;
        let segment: Vec<ResidencyAuditEntry> = all
            .iter()
            .take_while(|e| e.timestamp < cutoff)
            .cloned()
            .collect();
        // Keep at least the newest entry, so the chain head stays in the table.
        let segment = if segment.len() == all.len() {
            segment[..segment.len().saturating_sub(1)].to_vec()
        } else {
            segment
        };
        let (Some(first), Some(last)) = (segment.first(), segment.last()) else {
            return Ok(None);
        };
        let start = self.chain_start_for(Some(first)).await?;
        if !verify_chain_from(&segment, &start) {
            return Err(FerrumError::ValidationError(
                "residency chain does not verify; refusing to archive it".into(),
            ));
        }
        let archive_name = format!("residency-{:012}-{:012}.jsonl", first.id, last.id);
        let mut body = serde_json::to_string(&serde_json::json!({
            "scheme": "ferrum-residency-archive-v1",
            "prev_hash": start,
            "first_id": first.id,
            "last_id": last.id,
            "entry_count": segment.len(),
            "last_entry_hash": last.entry_hash,
        }))
        .map_err(|e| FerrumError::ValidationError(e.to_string()))?;
        body.push('\n');
        for e in &segment {
            body.push_str(
                &serde_json::to_string(e)
                    .map_err(|e| FerrumError::ValidationError(e.to_string()))?,
            );
            body.push('\n');
        }
        let archive_sha256 = sha256_hex(&body);
        std::fs::create_dir_all(dir).map_err(|e| FerrumError::StorageError(e.into()))?;
        let tmp = dir.join(format!("{archive_name}.tmp"));
        {
            use std::io::Write;
            let mut f =
                std::fs::File::create(&tmp).map_err(|e| FerrumError::StorageError(e.into()))?;
            f.write_all(body.as_bytes())
                .and_then(|_| f.sync_all())
                .map_err(|e| FerrumError::StorageError(e.into()))?;
        }
        std::fs::rename(&tmp, dir.join(&archive_name))
            .map_err(|e| FerrumError::StorageError(e.into()))?;

        let cp = ResidencyCheckpoint {
            sealed_through_id: last.id,
            last_entry_hash: last.entry_hash.clone(),
            entry_count: segment.len() as i64,
            archive_name: archive_name.clone(),
            archive_sha256: archive_sha256.clone(),
        };
        const INS: &str = "INSERT INTO residency_audit_checkpoints (sealed_through_id, last_entry_hash, entry_count, archive_name, archive_sha256) VALUES ($1, $2, $3, $4, $5)";
        const DEL: &str = "DELETE FROM residency_audit WHERE id <= $1";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                let mut tx = p.begin().await?;
                sqlx::query(INS)
                    .bind(cp.sealed_through_id)
                    .bind(&cp.last_entry_hash)
                    .bind(cp.entry_count)
                    .bind(&cp.archive_name)
                    .bind(&cp.archive_sha256)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(DEL)
                    .bind(cp.sealed_through_id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
            FerrumPool::Sqlite(p) => {
                let mut tx = p.begin().await?;
                sqlx::query(INS)
                    .bind(cp.sealed_through_id)
                    .bind(&cp.last_entry_hash)
                    .bind(cp.entry_count)
                    .bind(&cp.archive_name)
                    .bind(&cp.archive_sha256)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query(DEL)
                    .bind(cp.sealed_through_id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
            }
        }
        self.append_locked(&[AuditEvent {
            event_type: "residency_archived",
            object_id: None,
            requester: None,
            destination: Some(&format!("archive:{archive_name} sha256:{archive_sha256}")),
            data_left_node: false,
            bytes_transferred: Some(cp.entry_count),
        }])
        .await?;
        drop(guard);
        Ok(Some(cp))
    }

    /// Every entry about one DRS object, oldest first (R1 residency proof).
    pub async fn entries_for_drs(&self, drs_id: &str) -> Result<Vec<ResidencyAuditEntry>> {
        const SELECT: &str = "SELECT id, timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash FROM residency_audit WHERE drs_id = ";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(SELECT);
                qb.push_bind(drs_id).push(" ORDER BY id ASC");
                Ok(qb
                    .build_query_as::<ResidencyRow>()
                    .fetch_all(p)
                    .await?
                    .into_iter()
                    .map(ResidencyAuditEntry::from)
                    .collect())
            }
            FerrumPool::Sqlite(p) => {
                let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(SELECT);
                qb.push_bind(drs_id).push(" ORDER BY id ASC");
                Ok(qb
                    .build_query_as::<ResidencyRowSqlite>()
                    .fetch_all(p)
                    .await?
                    .into_iter()
                    .map(ResidencyAuditEntry::from)
                    .collect())
            }
        }
    }

    async fn fetch_all_ordered(&self) -> Result<Vec<ResidencyAuditEntry>> {
        self.fetch_filtered(None, None, None, true).await
    }

    async fn fetch_filtered(
        &self,
        from: Option<OffsetDateTime>,
        to: Option<OffsetDateTime>,
        requester: Option<&str>,
        is_admin: bool,
    ) -> Result<Vec<ResidencyAuditEntry>> {
        const SELECT: &str = "SELECT id, timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash FROM residency_audit WHERE 1=1";
        match &self.pool {
            FerrumPool::Postgres(p) => {
                let mut qb = sqlx::QueryBuilder::<sqlx::Postgres>::new(SELECT);
                if let Some(f) = from {
                    qb.push(" AND timestamp >= ").push_bind(f);
                }
                if let Some(t) = to {
                    qb.push(" AND timestamp <= ").push_bind(t);
                }
                if !is_admin {
                    if let Some(r) = requester {
                        qb.push(" AND requester = ").push_bind(r);
                    }
                }
                qb.push(" ORDER BY id ASC");
                Ok(qb
                    .build_query_as::<ResidencyRow>()
                    .fetch_all(p)
                    .await?
                    .into_iter()
                    .map(ResidencyAuditEntry::from)
                    .collect())
            }
            FerrumPool::Sqlite(p) => {
                let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(SELECT);
                // Rows hold `canonical_timestamp` text (whole microseconds, `Z`), and
                // SQLite compares text: bind the bounds in the same shape, rounded
                // inwards to whole microseconds so the comparison stays exact.
                if let Some(f) = from {
                    qb.push(" AND timestamp >= ")
                        .push_bind(sqlite_bound(f, Rounding::Up));
                }
                if let Some(t) = to {
                    qb.push(" AND timestamp <= ")
                        .push_bind(sqlite_bound(t, Rounding::Down));
                }
                if !is_admin {
                    if let Some(r) = requester {
                        qb.push(" AND requester = ").push_bind(r);
                    }
                }
                qb.push(" ORDER BY id ASC");
                Ok(qb
                    .build_query_as::<ResidencyRowSqlite>()
                    .fetch_all(p)
                    .await?
                    .into_iter()
                    .map(ResidencyAuditEntry::from)
                    .collect())
            }
        }
    }
}

const INSERT_SQL: &str = "INSERT INTO residency_audit
    (timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash)
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
    RETURNING id";

struct PreparedAudit {
    timestamp: OffsetDateTime,
    prev_hash: String,
    entry_hash: String,
}

/// The rows for `events`, each with the hash of the one before it.
fn prepare_audit(mut prev_hash: String, events: &[AuditEvent<'_>]) -> Vec<PreparedAudit> {
    events
        .iter()
        .map(|e| {
            let timestamp = timestamp_for_hash(OffsetDateTime::now_utc());
            let entry_hash = sha256_hex(&canonical_json(&CanonicalAuditFields {
                timestamp: &timestamp,
                event_type: e.event_type,
                drs_id: e.object_id,
                requester: e.requester,
                destination: e.destination,
                data_left_node: e.data_left_node,
                bytes_transferred: e.bytes_transferred,
                prev_hash: &prev_hash,
            }));
            PreparedAudit {
                timestamp,
                prev_hash: std::mem::replace(&mut prev_hash, entry_hash.clone()),
                entry_hash,
            }
        })
        .collect()
}

const LAST_HASH_SQL: &str = "SELECT entry_hash FROM residency_audit ORDER BY id DESC LIMIT 1";

async fn append_sqlite(pool: &sqlx::SqlitePool, events: &[AuditEvent<'_>]) -> Result<i64> {
    let mut conn = pool.acquire().await?;
    sqlx::query("PRAGMA busy_timeout = 8000")
        .execute(&mut *conn)
        .await?;
    let mut tx = conn.begin_with("BEGIN IMMEDIATE").await?;
    let prev_hash: String = sqlx::query_scalar(LAST_HASH_SQL)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| GENESIS_HASH.to_string());
    let mut id = 0;
    for (e, row) in events.iter().zip(prepare_audit(prev_hash, events)) {
        id = sqlx::query_scalar(INSERT_SQL)
            .bind(canonical_timestamp(&row.timestamp))
            .bind(e.event_type)
            .bind(e.object_id)
            .bind(e.requester)
            .bind(e.destination)
            .bind(e.data_left_node)
            .bind(e.bytes_transferred)
            .bind(&row.prev_hash)
            .bind(&row.entry_hash)
            .fetch_one(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// One statement for all rows. `ORDER BY` gives the ids in the order of the chain.
const INSERT_MANY_SQL: &str = "WITH added AS (
    INSERT INTO residency_audit
    (timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash)
    SELECT timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash
    FROM UNNEST($1::timestamptz[], $2::text[], $3::text[], $4::text[], $5::text[], $6::bool[], $7::bigint[], $8::text[], $9::text[])
        WITH ORDINALITY AS r (timestamp, event_type, drs_id, requester, destination, data_left_node, bytes_transferred, prev_hash, entry_hash, position)
    ORDER BY position
    RETURNING id)
    SELECT MAX(id) FROM added";

async fn append_postgres(pool: &sqlx::PgPool, events: &[AuditEvent<'_>]) -> Result<i64> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(RESIDENCY_APPEND_LOCK)
        .execute(&mut *tx)
        .await?;
    let prev_hash: String = sqlx::query_scalar(LAST_HASH_SQL)
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or_else(|| GENESIS_HASH.to_string());
    let rows = prepare_audit(prev_hash, events);
    fn column<'a, S, T>(from: &'a [S], get: impl Fn(&'a S) -> T) -> Vec<T> {
        from.iter().map(get).collect()
    }
    let id: i64 = sqlx::query_scalar(INSERT_MANY_SQL)
        .bind(column(&rows, |r| r.timestamp))
        .bind(column(events, |e| e.event_type))
        .bind(column(events, |e| e.object_id))
        .bind(column(events, |e| e.requester))
        .bind(column(events, |e| e.destination))
        .bind(column(events, |e| e.data_left_node))
        .bind(column(events, |e| e.bytes_transferred))
        .bind(column(&rows, |r| r.prev_hash.as_str()))
        .bind(column(&rows, |r| r.entry_hash.as_str()))
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

#[derive(sqlx::FromRow)]
struct ResidencyRow {
    id: i64,
    timestamp: OffsetDateTime,
    event_type: String,
    drs_id: Option<String>,
    requester: Option<String>,
    destination: Option<String>,
    data_left_node: bool,
    bytes_transferred: Option<i64>,
    prev_hash: String,
    entry_hash: String,
}

#[derive(sqlx::FromRow)]
struct ResidencyRowSqlite {
    id: i64,
    timestamp: String,
    event_type: String,
    drs_id: Option<String>,
    requester: Option<String>,
    destination: Option<String>,
    data_left_node: bool,
    bytes_transferred: Option<i64>,
    prev_hash: String,
    entry_hash: String,
}

impl From<ResidencyRow> for ResidencyAuditEntry {
    fn from(r: ResidencyRow) -> Self {
        Self {
            id: r.id,
            timestamp: r.timestamp,
            event_type: r.event_type,
            drs_id: r.drs_id,
            requester: r.requester,
            destination: r.destination,
            data_left_node: r.data_left_node,
            bytes_transferred: r.bytes_transferred,
            prev_hash: r.prev_hash,
            entry_hash: r.entry_hash,
        }
    }
}

impl From<ResidencyRowSqlite> for ResidencyAuditEntry {
    fn from(r: ResidencyRowSqlite) -> Self {
        Self {
            id: r.id,
            timestamp: parse_rfc3339(&r.timestamp).unwrap_or_else(|_| OffsetDateTime::now_utc()),
            event_type: r.event_type,
            drs_id: r.drs_id,
            requester: r.requester,
            destination: r.destination,
            data_left_node: r.data_left_node,
            bytes_transferred: r.bytes_transferred,
            prev_hash: r.prev_hash,
            entry_hash: r.entry_hash,
        }
    }
}

struct CanonicalAuditFields<'a> {
    timestamp: &'a OffsetDateTime,
    event_type: &'a str,
    drs_id: Option<&'a str>,
    requester: Option<&'a str>,
    destination: Option<&'a str>,
    data_left_node: bool,
    bytes_transferred: Option<i64>,
    prev_hash: &'a str,
}

#[derive(Clone, Copy)]
enum Rounding {
    Up,
    Down,
}

/// A range bound in the text shape of stored SQLite rows. Rows have whole
/// microseconds, so `>= from` equals `>= from rounded up` and `<= to` equals
/// `<= to rounded down`.
fn sqlite_bound(ts: OffsetDateTime, rounding: Rounding) -> String {
    let down = timestamp_for_hash(ts);
    let bound = match rounding {
        Rounding::Up if down < ts => down + time::Duration::microseconds(1),
        _ => down,
    };
    canonical_timestamp(&bound)
}

fn canonical_timestamp(ts: &OffsetDateTime) -> String {
    timestamp_for_hash(*ts).wire_micros_z()
}

fn timestamp_for_hash(ts: OffsetDateTime) -> OffsetDateTime {
    // Truncate to whole microseconds (Postgres timestamptz precision), in UTC.
    let nanos = ts.unix_timestamp_nanos();
    OffsetDateTime::from_unix_timestamp_nanos(nanos - nanos.rem_euclid(1_000))
        .unwrap_or(ts)
        .to_offset(time::UtcOffset::UTC)
}

fn canonical_json(fields: &CanonicalAuditFields<'_>) -> String {
    serde_json::json!({
        "timestamp": canonical_timestamp(fields.timestamp),
        "event_type": fields.event_type,
        "drs_id": fields.drs_id,
        "requester": fields.requester,
        "destination": fields.destination,
        "data_left_node": fields.data_left_node,
        "bytes_transferred": fields.bytes_transferred,
        "prev_hash": fields.prev_hash,
    })
    .to_string()
}

fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn verify_chain(entries: &[ResidencyAuditEntry]) -> bool {
    verify_chain_from(entries, GENESIS_HASH)
}

/// Verify a chain segment that starts after `start` (the genesis hash, or the last hash
/// of an archived segment, D1).
pub fn verify_chain_from(entries: &[ResidencyAuditEntry], start: &str) -> bool {
    let mut expected_prev = start.to_string();
    for entry in entries {
        if entry.prev_hash != expected_prev {
            return false;
        }
        let canonical = canonical_json(&CanonicalAuditFields {
            timestamp: &timestamp_for_hash(entry.timestamp),
            event_type: &entry.event_type,
            drs_id: entry.drs_id.as_deref(),
            requester: entry.requester.as_deref(),
            destination: entry.destination.as_deref(),
            data_left_node: entry.data_left_node,
            bytes_transferred: entry.bytes_transferred,
            prev_hash: &entry.prev_hash,
        });
        if sha256_hex(&canonical) != entry.entry_hash {
            return false;
        }
        expected_prev = entry.entry_hash.clone();
    }
    true
}

/// Verify an archive file written by [`ResidencyAuditLog::archive_older_than`]: its
/// entries chain from the header's `prev_hash` to its `last_entry_hash`. Returns the
/// header's `last_entry_hash` when it verifies.
pub fn verify_archive(body: &str) -> Result<String> {
    let mut lines = body.lines();
    let header: serde_json::Value = lines
        .next()
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| FerrumError::ValidationError("archive has no header".into()))?;
    if header["scheme"] != "ferrum-residency-archive-v1" {
        return Err(FerrumError::ValidationError(
            "not a residency archive".into(),
        ));
    }
    let entries: Vec<ResidencyAuditEntry> = lines
        .filter(|l| !l.trim().is_empty())
        .map(serde_json::from_str)
        .collect::<std::result::Result<_, _>>()
        .map_err(|e| FerrumError::ValidationError(format!("archive entry: {e}")))?;
    let start = header["prev_hash"].as_str().unwrap_or("");
    let last = header["last_entry_hash"].as_str().unwrap_or("");
    let ok = verify_chain_from(&entries, start)
        && entries.last().map(|e| e.entry_hash.as_str()) == Some(last)
        && header["entry_count"].as_u64() == Some(entries.len() as u64);
    if !ok {
        return Err(FerrumError::ValidationError(
            "archive chain does not verify".into(),
        ));
    }
    Ok(last.to_string())
}

pub async fn last_transaction_id(pool: &FerrumPool) -> Result<Option<i64>> {
    let sql = "SELECT id FROM residency_audit ORDER BY id DESC LIMIT 1";
    match pool {
        FerrumPool::Postgres(p) => Ok(sqlx::query_scalar(sql).fetch_optional(p).await?),
        FerrumPool::Sqlite(p) => Ok(sqlx::query_scalar(sql).fetch_optional(p).await?),
    }
}

pub fn residency_delete_blocked() -> FerrumError {
    FerrumError::ValidationError("residency_audit is append-only; DELETE not allowed".into())
}

#[async_trait::async_trait]
impl ferrum_core::AuditSink for ResidencyAuditLog {
    async fn append(
        &self,
        event_type: &str,
        object_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    ) -> Result<()> {
        ResidencyAuditLog::append(
            self,
            event_type,
            object_id,
            requester,
            destination,
            data_left_node,
            bytes_transferred,
        )
        .await
        .map(|_| ())
    }

    async fn append_all(&self, events: &[AuditEvent<'_>]) -> Result<()> {
        ResidencyAuditLog::append_all(self, events).await
    }

    async fn append_warn(
        &self,
        event_type: &str,
        object_id: Option<&str>,
        requester: Option<&str>,
        destination: Option<&str>,
        data_left_node: bool,
        bytes_transferred: Option<i64>,
    ) {
        ResidencyAuditLog::append_warn(
            self,
            event_type,
            object_id,
            requester,
            destination,
            data_left_node,
            bytes_transferred,
        )
        .await
    }
}

#[cfg(test)]
mod hash_pin_tests {
    use super::*;

    /// The residency audit chain hashes this exact JSON. Stored chains are checked
    /// against it forever, so a change here (for example from replacing chrono,
    /// issue #142) would make every existing chain fail `verify_chain`.
    #[test]
    fn canonical_json_and_hash_are_pinned() {
        let ts = OffsetDateTime::from_unix_timestamp_nanos(1_765_267_200_123_456_789).unwrap();
        let fields = CanonicalAuditFields {
            timestamp: &ts,
            event_type: "drs_access",
            drs_id: Some("obj-1"),
            requester: Some("alice"),
            destination: None,
            data_left_node: false,
            bytes_transferred: Some(42),
            prev_hash: GENESIS_HASH,
        };
        let json = canonical_json(&fields);
        assert!(
            json.contains("\"timestamp\":\"2025-12-09T08:00:00.123456Z\""),
            "{json}"
        );
        assert_eq!(
            sha256_hex(&json),
            "7802578dca2d5a1f1ff62626513c993d986c54fc13355ab2e34237b6748d1838"
        );
    }
}

/// One event in a public residency proof: who asked is left out, and so is the client
/// address of a download; the destination is kept only for in-node compute reads.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProofEvent {
    pub id: i64,
    #[serde(with = "ferrum_core::timefmt::serde_utc")]
    pub timestamp: OffsetDateTime,
    pub event_type: String,
    pub data_left_node: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    pub entry_hash: String,
}

/// Counts over the events of one object.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProofSummary {
    pub events: usize,
    /// Events whose bytes left the node (downloads). Zero means: this node's log records no
    /// time when the object's bytes left it.
    pub left_node: usize,
    pub compute_reads: usize,
    #[serde(with = "ferrum_core::timefmt::serde_utc_opt")]
    pub first_event: Option<OffsetDateTime>,
    #[serde(with = "ferrum_core::timefmt::serde_utc_opt")]
    pub last_event: Option<OffsetDateTime>,
}

/// Residency proof for one DRS object (R1): what this node's hash-chained log records about it.
#[derive(Debug, Clone, Serialize)]
pub struct ResidencyProof {
    pub node: ferrum_core::residency_node::NodeIdentity,
    pub drs_id: String,
    #[serde(with = "ferrum_core::timefmt::serde_utc")]
    pub generated_at: OffsetDateTime,
    pub summary: ProofSummary,
    pub events: Vec<ProofEvent>,
    pub chain: ResidencyVerifyResult,
    /// What the proof covers and what it does not.
    pub scope: &'static str,
}

pub const PROOF_SCOPE: &str = "Lists every event this node's residency log holds for the object, in order, from a hash chain that is checked here as a whole. left_node counts the events where the object's bytes left this node. The jurisdiction is declared by the operator. The proof covers what this node logged; it does not cover copies made outside Ferrum, for example by someone with access to the server's disks.";

impl ResidencyProof {
    pub fn build(
        node: ferrum_core::residency_node::NodeIdentity,
        drs_id: &str,
        entries: &[ResidencyAuditEntry],
        chain: ResidencyVerifyResult,
        now: OffsetDateTime,
    ) -> Self {
        let events: Vec<ProofEvent> = entries
            .iter()
            .filter(|e| e.drs_id.as_deref() == Some(drs_id))
            .map(|e| ProofEvent {
                id: e.id,
                timestamp: e.timestamp,
                event_type: e.event_type.clone(),
                data_left_node: e.data_left_node,
                bytes: e.bytes_transferred,
                destination: e
                    .destination
                    .as_ref()
                    .filter(|d| d.starts_with("compute:"))
                    .cloned(),
                entry_hash: e.entry_hash.clone(),
            })
            .collect();
        let summary = ProofSummary {
            events: events.len(),
            left_node: events.iter().filter(|e| e.data_left_node).count(),
            compute_reads: events
                .iter()
                .filter(|e| e.event_type == "compute_input_read")
                .count(),
            first_event: events.first().map(|e| e.timestamp),
            last_event: events.last().map(|e| e.timestamp),
        };
        Self {
            node,
            drs_id: drs_id.to_string(),
            generated_at: now,
            summary,
            events,
            chain,
            scope: PROOF_SCOPE,
        }
    }
}

#[cfg(test)]
mod proof_tests {
    use super::*;
    use time::macros::datetime;

    fn entry(id: i64, ev: &str, drs: &str, dest: Option<&str>, left: bool) -> ResidencyAuditEntry {
        ResidencyAuditEntry {
            id,
            timestamp: datetime!(2026-12-21 03:30 UTC) + time::Duration::seconds(id),
            event_type: ev.into(),
            drs_id: Some(drs.into()),
            requester: Some("researcher@example.org".into()),
            destination: dest.map(String::from),
            data_left_node: left,
            bytes_transferred: Some(1_200_000),
            prev_hash: "p".into(),
            entry_hash: format!("h{id}"),
        }
    }

    #[test]
    fn proof_counts_left_node_and_hides_requesters_and_client_addresses() {
        let entries = vec![
            entry(1, "data_uploaded", "obj-a", None, false),
            entry(
                2,
                "compute_input_read",
                "obj-a",
                Some("compute:tes:t1"),
                false,
            ),
            entry(3, "data_downloaded", "obj-b", Some("203.0.113.9"), true),
        ];
        let chain = ResidencyVerifyResult {
            chain_valid: true,
            entry_count: 3,
            first_timestamp: None,
            last_timestamp: None,
            last_hash: Some("h3".into()),
        };
        let node = ferrum_core::residency_node::NodeIdentity {
            name: Some("demo".into()),
            jurisdiction: Some("DE".into()),
        };
        let p = ResidencyProof::build(
            node,
            "obj-a",
            &entries,
            chain,
            datetime!(2026-12-21 04:00 UTC),
        );
        assert_eq!(p.summary.events, 2);
        assert_eq!(p.summary.left_node, 0);
        assert_eq!(p.summary.compute_reads, 1);
        assert_eq!(p.events[1].destination.as_deref(), Some("compute:tes:t1"));
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("researcher@example.org"), "{json}");
        assert!(!json.contains("203.0.113.9"), "{json}");

        let b = ResidencyProof::build(
            ferrum_core::residency_node::NodeIdentity::default(),
            "obj-b",
            &entries,
            ResidencyVerifyResult {
                chain_valid: true,
                entry_count: 3,
                first_timestamp: None,
                last_timestamp: None,
                last_hash: None,
            },
            datetime!(2026-12-21 04:00 UTC),
        );
        assert_eq!(b.summary.left_node, 1);
        assert_eq!(
            b.events[0].destination, None,
            "client address of a download stays out"
        );
    }
}
