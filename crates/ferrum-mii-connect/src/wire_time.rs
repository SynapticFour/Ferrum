// SPDX-License-Identifier: Apache-2.0
//! Serde for `OffsetDateTime` fields, with the same text as `ferrum_core::timefmt::serde_utc`
//! (RFC 3339, `Z`, fraction in groups of three digits: `.120`, never `.12`).
//! This crate does not depend on ferrum-core, so the few lines live here; the
//! golden test below keeps both in step (docs/TIME-MIGRATION.md).

use serde::{Deserialize, Deserializer, Serializer};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

pub(crate) fn format(ts: &OffsetDateTime) -> String {
    let t = ts.to_offset(UtcOffset::UTC);
    let nanos = t.nanosecond();
    let fraction = if nanos == 0 {
        String::new()
    } else if nanos.is_multiple_of(1_000_000) {
        format!(".{:03}", nanos / 1_000_000)
    } else if nanos.is_multiple_of(1_000) {
        format!(".{:06}", nanos / 1_000)
    } else {
        format!(".{nanos:09}")
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

pub fn serialize<S: Serializer>(ts: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format(ts))
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
    let text = String::deserialize(d)?;
    let normalized = text.replace('t', "T").replace('z', "Z");
    OffsetDateTime::parse(&normalized, &Rfc3339)
        .map(|t| t.to_offset(UtcOffset::UTC))
        .map_err(serde::de::Error::custom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_core_serde_text() {
        let base = 1_765_267_200_i128 * 1_000_000_000;
        for (nanos, want) in [
            (0, "2025-12-09T08:00:00Z"),
            (120_000_000, "2025-12-09T08:00:00.120Z"),
            (123_450_000, "2025-12-09T08:00:00.123450Z"),
            (123_456_789, "2025-12-09T08:00:00.123456789Z"),
        ] {
            let ts = OffsetDateTime::from_unix_timestamp_nanos(base + nanos).unwrap();
            assert_eq!(format(&ts), want);
        }
    }
}
