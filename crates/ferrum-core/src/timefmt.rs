// SPDX-License-Identifier: Apache-2.0
//! Timestamp text formats used on the wire, in the database and in audit hashes.
//!
//! Every place that turns a timestamp into text, or text into a timestamp, goes
//! through this module. Issue #142 replaces `chrono` with `time` (ADR-040); that
//! switch must keep these strings byte for byte, and the tests below check both
//! types against the same golden strings. See `docs/TIME-MIGRATION.md`.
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
//! `.120`, never `.12`. `time` trims to `.12` by default, so this module formats
//! `OffsetDateTime` itself; use [`serde_utc`] / [`serde_utc_opt`] on struct
//! fields of that type.
//!
//! [`chrono_to_time`] and [`time_to_chrono`] exist only while crates move one at
//! a time; they go away with chrono (step 5).

use chrono::{DateTime, SecondsFormat, Utc};
use time::{OffsetDateTime, UtcOffset};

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

/// Fraction digits written after the seconds.
#[derive(Clone, Copy)]
enum Fraction {
    /// None, 3, 6 or 9 digits, whichever is the shortest exact one (chrono `AutoSi`).
    Auto,
    Millis,
    Micros,
}

fn format_utc(ts: &OffsetDateTime, fraction: Fraction, zulu: bool) -> String {
    let t = ts.to_offset(UtcOffset::UTC);
    let mut out = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    );
    let nanos = t.nanosecond();
    match fraction {
        Fraction::Auto if nanos == 0 => {}
        Fraction::Auto if nanos.is_multiple_of(1_000_000) => {
            out.push_str(&format!(".{:03}", nanos / 1_000_000))
        }
        Fraction::Auto if nanos.is_multiple_of(1_000) => {
            out.push_str(&format!(".{:06}", nanos / 1_000))
        }
        Fraction::Auto => out.push_str(&format!(".{nanos:09}")),
        Fraction::Millis => out.push_str(&format!(".{:03}", nanos / 1_000_000)),
        Fraction::Micros => out.push_str(&format!(".{:06}", nanos / 1_000)),
    }
    out.push_str(if zulu { "Z" } else { "+00:00" });
    out
}

impl WireTime for OffsetDateTime {
    fn wire_rfc3339(&self) -> String {
        format_utc(self, Fraction::Auto, false)
    }

    fn wire_millis_z(&self) -> String {
        format_utc(self, Fraction::Millis, true)
    }

    fn wire_micros_z(&self) -> String {
        format_utc(self, Fraction::Micros, true)
    }
}

/// The serde text of a timestamp field: RFC 3339, `Z`, fraction like `wire_rfc3339`.
/// Same output as chrono's `Serialize` for `DateTime<Utc>`.
pub fn wire_serde(ts: &OffsetDateTime) -> String {
    format_utc(ts, Fraction::Auto, true)
}

/// Parses any RFC 3339 timestamp (`Z` or a numeric offset) into UTC.
pub fn parse_rfc3339(s: &str) -> Result<DateTime<Utc>, chrono::ParseError> {
    DateTime::parse_from_rfc3339(s).map(|dt| dt.with_timezone(&Utc))
}

/// Error from [`parse_rfc3339_time`].
#[derive(Debug, thiserror::Error)]
#[error("invalid RFC 3339 timestamp: {0}")]
pub struct TimeParseError(#[from] time::error::Parse);

/// Parses any RFC 3339 timestamp (`Z`, `z` or a numeric offset) into UTC.
/// Accepts the same inputs as [`parse_rfc3339`].
pub fn parse_rfc3339_time(s: &str) -> Result<OffsetDateTime, TimeParseError> {
    // chrono accepts a lower-case `t` / `z`; time's RFC 3339 parser does not.
    let normalized;
    let input = if s.contains(['t', 'z']) {
        normalized = s.replace('t', "T").replace('z', "Z");
        normalized.as_str()
    } else {
        s
    };
    let parsed = OffsetDateTime::parse(input, &time::format_description::well_known::Rfc3339)?;
    Ok(parsed.to_offset(UtcOffset::UTC))
}

/// chrono → time, for crates that already use `time` while a neighbour still uses chrono.
pub fn chrono_to_time(ts: DateTime<Utc>) -> OffsetDateTime {
    let nanos =
        i128::from(ts.timestamp()) * 1_000_000_000 + i128::from(ts.timestamp_subsec_nanos());
    OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .expect("chrono DateTime<Utc> is within time's range")
}

/// time → chrono, the reverse of [`chrono_to_time`].
pub fn time_to_chrono(ts: OffsetDateTime) -> DateTime<Utc> {
    let nanos = ts.unix_timestamp_nanos();
    let secs = nanos.div_euclid(1_000_000_000) as i64;
    let sub = nanos.rem_euclid(1_000_000_000) as u32;
    DateTime::<Utc>::from_timestamp(secs, sub)
        .expect("time OffsetDateTime is within chrono's range")
}

/// `#[serde(with = "ferrum_core::timefmt::serde_utc")]` for `OffsetDateTime` fields.
/// Writes [`wire_serde`]; reads any RFC 3339 timestamp.
pub mod serde_utc {
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;

    pub fn serialize<S: Serializer>(ts: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::wire_serde(ts))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
        let text = String::deserialize(d)?;
        super::parse_rfc3339_time(&text).map_err(serde::de::Error::custom)
    }
}

/// `#[serde(with = "ferrum_core::timefmt::serde_utc_opt")]` for `Option<OffsetDateTime>`.
pub mod serde_utc_opt {
    use serde::{Deserialize, Deserializer, Serializer};
    use time::OffsetDateTime;

    pub fn serialize<S: Serializer>(ts: &Option<OffsetDateTime>, s: S) -> Result<S::Ok, S::Error> {
        match ts {
            Some(ts) => s.serialize_some(&super::wire_serde(ts)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<OffsetDateTime>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|text| super::parse_rfc3339_time(&text).map_err(serde::de::Error::custom))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    /// 2025-12-09T08:00:00Z plus the given nanoseconds, as chrono.
    fn at(nanos: u32) -> DateTime<Utc> {
        Utc.timestamp_opt(1_765_267_200, nanos).unwrap()
    }

    /// The same instant as `time`.
    fn at_t(nanos: u32) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp_nanos(1_765_267_200 * 1_000_000_000 + i128::from(nanos))
            .unwrap()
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

    #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
    struct Holder {
        #[serde(with = "serde_utc")]
        t: OffsetDateTime,
        #[serde(with = "serde_utc_opt", default)]
        o: Option<OffsetDateTime>,
    }

    #[test]
    fn wire_rfc3339_is_pinned() {
        for (n, want, _, _, _) in GOLDEN {
            assert_eq!(at(*n).wire_rfc3339(), *want, "chrono nanos={n}");
            assert_eq!(at_t(*n).wire_rfc3339(), *want, "time nanos={n}");
        }
    }

    #[test]
    fn wire_millis_z_is_pinned_and_truncates() {
        for (n, _, want, _, _) in GOLDEN {
            assert_eq!(at(*n).wire_millis_z(), *want, "chrono nanos={n}");
            assert_eq!(at_t(*n).wire_millis_z(), *want, "time nanos={n}");
        }
    }

    #[test]
    fn wire_micros_z_is_pinned_and_truncates() {
        for (n, _, _, want, _) in GOLDEN {
            assert_eq!(at(*n).wire_micros_z(), *want, "chrono nanos={n}");
            assert_eq!(at_t(*n).wire_micros_z(), *want, "time nanos={n}");
        }
    }

    #[test]
    fn serde_of_timestamp_type_is_pinned() {
        for (n, _, _, _, want) in GOLDEN {
            assert_eq!(
                serde_json::to_string(&at(*n)).unwrap(),
                *want,
                "chrono nanos={n}"
            );
            let holder = Holder {
                t: at_t(*n),
                o: Some(at_t(*n)),
            };
            let json = serde_json::to_string(&holder).unwrap();
            assert_eq!(
                json,
                format!("{{\"t\":{want},\"o\":{want}}}"),
                "time nanos={n}"
            );
        }
        let none = Holder {
            t: at_t(0),
            o: None,
        };
        assert_eq!(
            serde_json::to_string(&none).unwrap(),
            "{\"t\":\"2025-12-09T08:00:00Z\",\"o\":null}"
        );
    }

    #[test]
    fn serde_round_trips() {
        for (n, _, _, _, json) in GOLDEN {
            let back: DateTime<Utc> = serde_json::from_str(json).unwrap();
            assert_eq!(back, at(*n));
            let holder: Holder = serde_json::from_str(&format!("{{\"t\":{json}}}")).unwrap();
            assert_eq!(
                holder,
                Holder {
                    t: at_t(*n),
                    o: None
                }
            );
        }
    }

    #[test]
    fn non_utc_offset_is_written_as_utc() {
        let plus_one = at_t(123_000_000).to_offset(UtcOffset::from_hms(1, 0, 0).unwrap());
        assert_eq!(plus_one.wire_rfc3339(), "2025-12-09T08:00:00.123+00:00");
        assert_eq!(wire_serde(&plus_one), "2025-12-09T08:00:00.123Z");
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
            assert_eq!(parse_rfc3339(s).unwrap(), want, "chrono {s}");
            assert_eq!(
                parse_rfc3339_time(s).unwrap(),
                at_t(123_000_000),
                "time {s}"
            );
        }
        for bad in ["2025-12-09 08:00:00", "2025-12-09", "", "yesterday"] {
            assert!(parse_rfc3339(bad).is_err(), "chrono: {bad} must not parse");
            assert!(
                parse_rfc3339_time(bad).is_err(),
                "time: {bad} must not parse"
            );
        }
    }

    #[test]
    fn every_wire_format_parses_back() {
        for (n, rfc, millis, micros, _) in GOLDEN {
            assert_eq!(parse_rfc3339(rfc).unwrap(), at(*n));
            assert_eq!(parse_rfc3339_time(rfc).unwrap(), at_t(*n));
            assert_eq!(
                parse_rfc3339(millis).unwrap().timestamp_millis(),
                at(*n).timestamp_millis()
            );
            assert_eq!(
                parse_rfc3339_time(micros).unwrap().unix_timestamp_nanos() / 1_000,
                at_t(*n).unix_timestamp_nanos() / 1_000
            );
        }
    }

    #[test]
    fn conversion_is_lossless_both_ways() {
        for (n, _, _, _, _) in GOLDEN {
            assert_eq!(chrono_to_time(at(*n)), at_t(*n));
            assert_eq!(time_to_chrono(at_t(*n)), at(*n));
        }
        let before_epoch = Utc.timestamp_opt(-1, 500_000_000).unwrap();
        assert_eq!(time_to_chrono(chrono_to_time(before_epoch)), before_epoch);
    }
    /// chrono and time write the same text for 20 000 instants between 1970 and
    /// about 2200, with every fraction shape (none, millis, micros, nanos).
    #[test]
    fn chrono_and_time_agree_on_many_instants() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        for i in 0..20_000u32 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let secs = (x % 7_258_118_400) as i64; // up to 2200-01-01
            let raw = ((x >> 33) % 1_000_000_000) as u32;
            let nanos = match i % 4 {
                0 => 0,
                1 => raw / 1_000_000 * 1_000_000,
                2 => raw / 1_000 * 1_000,
                _ => raw,
            };
            let c = Utc.timestamp_opt(secs, nanos).unwrap();
            let t = chrono_to_time(c);
            assert_eq!(c.wire_rfc3339(), t.wire_rfc3339(), "{secs}.{nanos}");
            assert_eq!(c.wire_millis_z(), t.wire_millis_z(), "{secs}.{nanos}");
            assert_eq!(c.wire_micros_z(), t.wire_micros_z(), "{secs}.{nanos}");
            let serde_c = serde_json::to_string(&c).unwrap();
            assert_eq!(serde_c, format!("\"{}\"", wire_serde(&t)), "{secs}.{nanos}");
            assert_eq!(parse_rfc3339_time(&c.wire_rfc3339()).unwrap(), t);
        }
    }
}
