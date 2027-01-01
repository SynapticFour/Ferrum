-- What this node decided at its first start and keeps afterwards, whatever a later
-- release would choose for a new node. First entry: auth.anonymous_read (ADR-049).
CREATE TABLE IF NOT EXISTS drs_node_settings (
    name   TEXT PRIMARY KEY,
    value  TEXT NOT NULL
);
