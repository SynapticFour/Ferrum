// SPDX-License-Identifier: Apache-2.0
//! Timestamp text formats used on the wire, in the database and in audit hashes.
//!
//! Every place that turns a timestamp into text, or text into a timestamp, goes
//! through this module. Issue #142 replaces `chrono`; that switch must keep these
//! strings byte for byte, and the tests below fail if one character moves.
//! See `docs/TIME-MIGRATION.md`.
//!
//! | Method              | Example                              | Used for |
//! |---------------------|--------------------------------------|----------|
//! | `wire_rfc3339`      | `2025-12-09T08:00:00.120+00:00`      | WES/TES run logs, passports, ops, sync queue, edge accounts |
//! | `wire_millis_z`     | `2025-12-09T08:00:00.120Z`           | DRS `created_time` / `updated_time` |
//! | `wire_micros_z`     | `2025-12-09T08:00:00.120000Z`        | Residency audit hash chain (must never change) |
//! | serde of the type   | `2025-12-09T08:00:00.120Z`           | Structs that hold the timestamp type directly |
//!
//! Fractional seconds in `wire_rfc3339` and in serde output come in groups of
//! three digits (none, 3, 6 or 9) and keep trailing zeros inside the group:
//! `.120`, never `.12`. jiff and time both trim to `.12` by default.

use chrono::{DateTime, SecondsFormat, Utc};

/// Formats a UTC timestamp the way Ferrum writes it on the wire.
pub trait WireTime {
    /// RFC 3339, `+00:00` offset, fraction in groups of three digits.
    fn wire_rfc3339(&self) -> String;
    /// RFC 3339, `Z`, always three fraction digits (DRS object times).
    fn wire_millis_z(&self) -> String;
    /// RFC 3339, `Z`, always six fraction digits (residency audit hash input).
    fn wire_micros_z(&self) -> String;
}

impl WireTime for DateTime<Utc> {
    fn wire_rfc3339(&self) -> String {
        self.to_rfc3339()
    }

    fn wire_millis_z(&self) -> String {
        self.to_rfc3339_opts(SecondsFormat::Millis, true)
    }

    fn wire_micros_z(&self) -> String {
        self.to_rfc3339_opts(SecondsFormat::Micros, true)
    }
}

/// Parses any RFC 3339 timestamp (`Z` or a numeric offset) into UTC.
pub fn parse_rfc3339(s: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(s).map(|dt| dt.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// 2025-12-09T08:00:00Z plus the given nanoseconds.
    fn at(nanos: u32) -> DateTime<Utc> {
        Utc.timestamp_opt(1_765_267_200, nanos).unwrap()
    }

    // (nanos, wire_rfc3339, wire_millis_z, wire_micros_z, serde)
    const GOLDEN: &[(u32, &str, &str, &str, &str)] = &[
        (
            0,
            "2025-12-09T08:00:00+00:00",
            "2025-12-09T08:00:00.000Z",
            "2025-12-09T08:00:00.000000Z",
            "\"2025-12-09T08:00:00Z\"",
        ),
        (
            120_000_000,
            "2025-12-09T08:00:00.120+00:00",
            "2025-12-09T08:00:00.120Z",
            "2025-12-09T08:00:00.120000Z",
            "\"2025-12-09T08:00:00.120Z\"",
        ),
        (
            123_000_000,
            "2025-12-09T08:00:00.123+00:00",
            "2025-12-09T08:00:00.123Z",
            "2025-12-09T08:00:00.123000Z",
            "\"2025-12-09T08:00:00.123Z\"",
        ),
        (
            123_456_000,
            "2025-12-09T08:00:00.123456+00:00",
            "2025-12-09T08:00:00.123Z",
            "2025-12-09T08:00:00.123456Z",
            "\"2025-12-09T08:00:00.123456Z\"",
        ),
        (
            123_456_789,
            "2025-12-09T08:00:00.123456789+00:00",
            "2025-12-09T08:00:00.123Z",
            "2025-12-09T08:00:00.123456Z",
            "\"2025-12-09T08:00:00.123456789Z\"",
        ),
        (
            999_999_999,
            "2025-12-09T08:00:00.999999999+00:00",
            "2025-12-09T08:00:00.999Z",
            "2025-12-09T08:00:00.999999Z",
            "\"2025-12-09T08:00:00.999999999Z\"",
        ),
    ];

    #[test]
    fn wire_rfc3339_is_pinned() {
        for (n, want, _, _, _) in GOLDEN {
            assert_eq!(at(*n).wire_rfc3339(), *want, "nanos={n}");
        }
    }

    #[test]
    fn wire_millis_z_is_pinned_and_truncates() {
        for (n, _, want, _, _) in GOLDEN {
            assert_eq!(at(*n).wire_millis_z(), *want, "nanos={n}");
        }
    }

    #[test]
    fn wire_micros_z_is_pinned_and_truncates() {
        for (n, _, _, want, _) in GOLDEN {
            assert_eq!(at(*n).wire_micros_z(), *want, "nanos={n}");
        }
    }

    #[test]
    fn serde_of_timestamp_type_is_pinned() {
        for (n, _, _, _, want) in GOLDEN {
            assert_eq!(serde_json::to_string(&at(*n)).unwrap(), *want, "nanos={n}");
        }
    }

    #[test]
    fn serde_round_trips() {
        for (n, _, _, _, json) in GOLDEN {
            let back: DateTime<Utc> = serde_json::from_str(json).unwrap();
            assert_eq!(back, at(*n));
        }
    }

    #[test]
    fn parse_accepts_z_and_offsets() {
        let want = at(123_000_000);
        for s in [
            "2025-12-09T08:00:00.123Z",
            "2025-12-09T08:00:00.123+00:00",
            "2025-12-09T09:00:00.123+01:00",
            "2025-12-09T08:00:00.123z",
        ] {
            assert_eq!(parse_rfc3339(s).unwrap(), want, "{s}");
        }
        for bad in ["2025-12-09 08:00:00", "2025-12-09", "", "yesterday"] {
            assert!(parse_rfc3339(bad).is_err(), "{bad} must not parse");
        }
    }

    #[test]
    fn every_wire_format_parses_back() {
        for (n, rfc, millis, micros, _) in GOLDEN {
            assert_eq!(parse_rfc3339(rfc).unwrap(), at(*n));
            assert_eq!(
                parse_rfc3339(millis).unwrap().timestamp_millis(),
                at(*n).timestamp_millis()
            );
            assert_eq!(
                parse_rfc3339(micros).unwrap().timestamp_micros(),
                at(*n).timestamp_micros()
            );
        }
    }
}
