// SPDX-License-Identifier: Apache-2.0
//! What a caller who is not signed in may read of unbound objects (ADR-049).
//!
//! An object without a dataset and a workspace was readable by everyone who reached the
//! node, also with `require_auth` on. A new node closes that. A node that already holds
//! objects keeps what its users rely on, and says so at every start.

use crate::error::Result;
use ferrum_core::{AnonymousRead, FerrumPool};

const NAME: &str = "auth.anonymous_read";

/// The level in force, and whether the operator should be told that it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub level: AnonymousRead,
    pub warn_open: bool,
}

/// The operator's choice wins. Without one, a node with sign-in off stays open, and a node
/// with sign-in on does what it decided at its first start since v0.5.24: `none` when it
/// held no objects then, else `all`.
pub async fn decide(
    pool: &FerrumPool,
    chosen: Option<AnonymousRead>,
    require_auth: bool,
) -> Result<Decision> {
    if let Some(level) = chosen {
        return Ok(Decision {
            level,
            warn_open: false,
        });
    }
    if !require_auth {
        return Ok(Decision {
            level: AnonymousRead::All,
            warn_open: false,
        });
    }
    let level = match stored(pool).await? {
        Some(level) => level,
        None => {
            let first = if holds_objects(pool).await? {
                AnonymousRead::All
            } else {
                AnonymousRead::None
            };
            store(pool, first).await?;
            // Two processes can start at once; the first entry counts for both.
            stored(pool).await?.unwrap_or(first)
        }
    };
    Ok(Decision {
        level,
        warn_open: level != AnonymousRead::None,
    })
}

async fn holds_objects(pool: &FerrumPool) -> Result<bool> {
    const SQL: &str = "SELECT COUNT(*) FROM (SELECT 1 FROM drs_objects LIMIT 1) AS one";
    let n: i64 = match pool {
        FerrumPool::Postgres(p) => sqlx::query_scalar(SQL).fetch_one(p).await?,
        FerrumPool::Sqlite(p) => sqlx::query_scalar(SQL).fetch_one(p).await?,
    };
    Ok(n > 0)
}

async fn stored(pool: &FerrumPool) -> Result<Option<AnonymousRead>> {
    const SQL: &str = "SELECT value FROM drs_node_settings WHERE name = $1";
    let value: Option<String> = match pool {
        FerrumPool::Postgres(p) => sqlx::query_scalar(SQL).bind(NAME).fetch_optional(p).await?,
        FerrumPool::Sqlite(p) => sqlx::query_scalar(SQL).bind(NAME).fetch_optional(p).await?,
    };
    // An entry nobody can read closes the node, it does not open it.
    Ok(value.map(|v| AnonymousRead::parse(&v).unwrap_or(AnonymousRead::None)))
}

async fn store(pool: &FerrumPool, level: AnonymousRead) -> Result<()> {
    const SQL: &str = "INSERT INTO drs_node_settings (name, value) VALUES ($1, $2) \
                       ON CONFLICT (name) DO NOTHING";
    match pool {
        FerrumPool::Postgres(p) => {
            sqlx::query(SQL)
                .bind(NAME)
                .bind(level.as_str())
                .execute(p)
                .await?;
        }
        FerrumPool::Sqlite(p) => {
            sqlx::query(SQL)
                .bind(NAME)
                .bind(level.as_str())
                .execute(p)
                .await?;
        }
    }
    Ok(())
}
