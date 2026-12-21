// SPDX-License-Identifier: Apache-2.0
//! Content check at ingest (Q1): is an upload what its name or MIME type says?
//!
//! Ferrum looks at the first bytes of the plaintext (after opening gzip/BGZF) and,
//! for text formats, at the first complete records. It recognizes the genomic formats
//! it serves (FASTQ, FASTA, SAM, BAM, CRAM, VCF, BCF, BED and the BAI/CSI/TBI/CRAI
//! indexes), a Crypt4GH container, and a few common non-genomic files by their magic
//! bytes, so a refusal can say what the file looks like ("an MP3 file").
//!
//! A file whose declared type is not genomic (a PDF consent form, a JSON report) is not
//! judged: Ferrum stores many kinds of files, and only claims about genomic formats can
//! be checked here. The check reads at most [`HEAD_BYTES`] and decides nothing about the
//! rest of the file; it catches the wrong file, not every damaged one.
//!
//! What happens on a finding is `[ingest] content_check` (see [`ContentCheckMode`]).

use ferrum_core::config::ContentCheckMode;
use serde::Serialize;
use std::io::Read;
use std::path::Path;

/// Bytes of the upload the check reads.
pub const HEAD_BYTES: usize = 256 * 1024;
/// Object metadata key holding the JSON result.
pub const META_KEY: &str = "content_check";

/// A format the check can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Fastq,
    Fasta,
    Sam,
    Bam,
    Cram,
    Vcf,
    Bcf,
    Bed,
    Bai,
    Csi,
    Tbi,
    Crai,
    Crypt4gh,
    // Non-genomic, named so a refusal can say what the file looks like.
    Pdf,
    Png,
    Jpeg,
    Gif,
    Zip,
    Mp3,
    Mp4,
    Ogg,
    Wav,
    Elf,
    Exe,
    Html,
    Json,
    /// Text that is none of the above.
    Text,
    /// Bytes that are none of the above.
    Binary,
}

impl Format {
    pub fn is_genomic(self) -> bool {
        matches!(
            self,
            Format::Fastq
                | Format::Fasta
                | Format::Sam
                | Format::Bam
                | Format::Cram
                | Format::Vcf
                | Format::Bcf
                | Format::Bed
                | Format::Bai
                | Format::Csi
                | Format::Tbi
                | Format::Crai
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Fastq => "FASTQ",
            Format::Fasta => "FASTA",
            Format::Sam => "SAM",
            Format::Bam => "BAM",
            Format::Cram => "CRAM",
            Format::Vcf => "VCF",
            Format::Bcf => "BCF",
            Format::Bed => "BED",
            Format::Bai => "BAI index",
            Format::Csi => "CSI index",
            Format::Tbi => "tabix index",
            Format::Crai => "CRAM index",
            Format::Crypt4gh => "Crypt4GH container",
            Format::Pdf => "PDF document",
            Format::Png => "PNG image",
            Format::Jpeg => "JPEG image",
            Format::Gif => "GIF image",
            Format::Zip => "ZIP archive",
            Format::Mp3 => "MP3 audio file",
            Format::Mp4 => "MP4/MOV media file",
            Format::Ogg => "Ogg media file",
            Format::Wav => "WAV audio file",
            Format::Elf => "Linux executable",
            Format::Exe => "Windows executable",
            Format::Html => "HTML page",
            Format::Json => "JSON document",
            Format::Text => "text of no recognized format",
            Format::Binary => "binary data of no recognized format",
        }
    }
}

/// What the check concluded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "verdict")]
pub enum Verdict {
    /// The file is what it says (or, with no claim, a recognized genomic format).
    Ok,
    /// No genomic claim to check (e.g. a PDF named report.pdf).
    NotChecked,
    /// A genomic claim, and a different genomic format.
    Mismatch,
    /// A genomic claim, and no genomic format at all.
    NotGenomic,
    /// The claimed format, but its first records are broken.
    Malformed { detail: String },
    /// A Crypt4GH container Ferrum was not told about: it cannot read it.
    EncryptedUnreadable,
}

impl Verdict {
    /// A finding the configured mode acts on.
    pub fn is_finding(&self) -> bool {
        !matches!(self, Verdict::Ok | Verdict::NotChecked)
    }
}

/// The result of looking at one upload.
#[derive(Debug, Clone, Serialize)]
pub struct Inspection {
    pub declared: Option<Format>,
    pub detected: Format,
    /// Outer compression, when the format sat inside gzip or BGZF.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression: Option<&'static str>,
    #[serde(flatten)]
    pub verdict: Verdict,
}

impl Inspection {
    /// One sentence for an error message or a log line.
    pub fn message(&self) -> String {
        let claim = self
            .declared
            .map(|d| format!("named as {}", d.label()))
            .unwrap_or_else(|| "with no declared format".into());
        let seen = self.detected.label();
        match &self.verdict {
            Verdict::Ok => format!("{claim}; looks like {seen}"),
            Verdict::NotChecked => format!("{claim}; not checked"),
            Verdict::Mismatch => format!("upload {claim}, but it looks like {seen}"),
            Verdict::NotGenomic => {
                format!("upload {claim}, but it looks like {seen}, not a genomic file")
            }
            Verdict::Malformed { detail } => format!("upload {claim}, but {detail}"),
            Verdict::EncryptedUnreadable => format!(
                "upload {claim} is a Crypt4GH container this node was not told about; \
                 send it with already_encrypted=true if it is encrypted for this node's key"
            ),
        }
    }
}

/// The declared format from a file name (extension, after .gz/.bgz) or a MIME type.
pub fn declared_format(name: Option<&str>, mime: Option<&str>) -> Option<Format> {
    if let Some(name) = name {
        let lower = name.trim().to_ascii_lowercase();
        let stem = lower
            .strip_suffix(".gz")
            .or_else(|| lower.strip_suffix(".bgz"))
            .or_else(|| lower.strip_suffix(".bgzf"))
            .unwrap_or(&lower);
        let ext = stem.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        let by_ext = match ext {
            "fastq" | "fq" => Some(Format::Fastq),
            "fasta" | "fa" | "fna" | "ffn" | "faa" | "fas" => Some(Format::Fasta),
            "sam" => Some(Format::Sam),
            "bam" => Some(Format::Bam),
            "cram" => Some(Format::Cram),
            "vcf" => Some(Format::Vcf),
            "bcf" => Some(Format::Bcf),
            "bed" => Some(Format::Bed),
            "bai" => Some(Format::Bai),
            "csi" => Some(Format::Csi),
            "tbi" => Some(Format::Tbi),
            "crai" => Some(Format::Crai),
            "c4gh" => Some(Format::Crypt4gh),
            _ => None,
        };
        if by_ext.is_some() {
            return by_ext;
        }
    }
    let mime = mime?.trim().to_ascii_lowercase();
    let essence = mime.split(';').next().unwrap_or("").trim();
    match essence {
        "application/vnd.ga4gh.bam" | "application/x-bam" => Some(Format::Bam),
        "application/vnd.ga4gh.cram" | "application/x-cram" => Some(Format::Cram),
        "application/vnd.ga4gh.vcf" | "text/x-vcf" | "text/vcf" => Some(Format::Vcf),
        "application/vnd.ga4gh.bcf" => Some(Format::Bcf),
        "application/x-fastq" | "text/x-fastq" => Some(Format::Fastq),
        "application/x-fasta" | "text/x-fasta" => Some(Format::Fasta),
        "text/x-sam" => Some(Format::Sam),
        "text/x-bed" => Some(Format::Bed),
        _ => None,
    }
}

/// The name that carries the claim: the explicit object name when it has a known
/// extension, else the uploaded file's name when it has one, else whichever is set. An
/// object named by alias (`ref-hg002-vcf`) is then judged by its file name.
pub fn claim_name<'a>(explicit: Option<&'a str>, file: Option<&'a str>) -> Option<&'a str> {
    let known = |n: &&str| declared_format(Some(n), None).is_some();
    explicit
        .filter(known)
        .or_else(|| file.filter(known))
        .or(explicit)
        .or(file)
}

/// Look at the first bytes of an upload (plaintext) and judge it against its claim.
pub fn inspect(head: &[u8], name: Option<&str>, mime: Option<&str>) -> Inspection {
    let declared = declared_format(name, mime);
    let (detected, compression, malformed) = detect(head);
    let verdict = judge(declared, detected, malformed);
    Inspection {
        declared,
        detected,
        compression,
        verdict,
    }
}

fn judge(declared: Option<Format>, detected: Format, malformed: Option<String>) -> Verdict {
    if detected == Format::Crypt4gh {
        return Verdict::EncryptedUnreadable;
    }
    match declared {
        None | Some(Format::Crypt4gh) => {
            if detected.is_genomic() {
                match malformed {
                    Some(detail) => Verdict::Malformed { detail },
                    None => Verdict::Ok,
                }
            } else {
                Verdict::NotChecked
            }
        }
        Some(claim) => {
            if !detected.is_genomic() {
                Verdict::NotGenomic
            } else if same_family(claim, detected) {
                match malformed {
                    Some(detail) => Verdict::Malformed { detail },
                    None => Verdict::Ok,
                }
            } else {
                Verdict::Mismatch
            }
        }
    }
}

/// A CRAM index is gzipped tab-separated integers, which can also read as BED (and a
/// six-column integer BED as a CRAM index); everything else must match exactly.
fn same_family(claim: Format, detected: Format) -> bool {
    claim == detected
        || matches!(
            (claim, detected),
            (Format::Crai, Format::Bed) | (Format::Bed, Format::Crai)
        )
}

/// (format, outer compression, first problem in the first records).
fn detect(head: &[u8]) -> (Format, Option<&'static str>, Option<String>) {
    if head.starts_with(b"crypt4gh") {
        return (Format::Crypt4gh, None, None);
    }
    if head.len() >= 2 && head[0] == 0x1f && head[1] == 0x8b {
        let bgzf = head.len() >= 16 && head[3] & 0x04 != 0 && head[12] == b'B' && head[13] == b'C';
        let inner = gunzip_prefix(head);
        let (format, _, malformed) = detect_plain(&inner);
        // An index compressed with BGZF (CSI, TBI) shows its magic only inside.
        return (format, Some(if bgzf { "bgzf" } else { "gzip" }), malformed);
    }
    let (format, _, malformed) = detect_plain(head);
    (format, None, malformed)
}

/// Decompress as much of a gzip/BGZF prefix as the head holds.
fn gunzip_prefix(head: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut dec = flate2::read::MultiGzDecoder::new(head);
    let mut buf = [0u8; 16 * 1024];
    while out.len() < HEAD_BYTES {
        match dec.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            // The head ends inside a block: keep what decoded.
            Err(_) => break,
        }
    }
    out
}

fn detect_plain(b: &[u8]) -> (Format, Option<&'static str>, Option<String>) {
    // Binary genomic formats and indexes.
    if b.starts_with(b"BAM\x01") {
        return (Format::Bam, None, None);
    }
    if b.starts_with(b"BCF\x02") {
        return (Format::Bcf, None, None);
    }
    if b.starts_with(b"CRAM") {
        return (Format::Cram, None, None);
    }
    if b.starts_with(b"BAI\x01") {
        return (Format::Bai, None, None);
    }
    if b.starts_with(b"CSI\x01") {
        return (Format::Csi, None, None);
    }
    if b.starts_with(b"TBI\x01") {
        return (Format::Tbi, None, None);
    }
    // Other files, by magic bytes.
    let magic: &[(&[u8], Format)] = &[
        (b"%PDF", Format::Pdf),
        (b"\x89PNG", Format::Png),
        (b"\xff\xd8\xff", Format::Jpeg),
        (b"GIF8", Format::Gif),
        (b"PK\x03\x04", Format::Zip),
        (b"ID3", Format::Mp3),
        (b"OggS", Format::Ogg),
        (b"\x7fELF", Format::Elf),
        (b"MZ", Format::Exe),
    ];
    for (m, f) in magic {
        if b.starts_with(m) {
            return (*f, None, None);
        }
    }
    if b.len() >= 2 && b[0] == 0xff && (b[1] & 0xe0) == 0xe0 {
        return (Format::Mp3, None, None);
    }
    if b.len() >= 12 && &b[4..8] == b"ftyp" {
        return (Format::Mp4, None, None);
    }
    if b.starts_with(b"RIFF") && b.len() >= 12 && &b[8..12] == b"WAVE" {
        return (Format::Wav, None, None);
    }
    let Some(text) = text_prefix(b) else {
        return (Format::Binary, None, None);
    };
    detect_text(text)
}

/// The head as text, cut back to its last complete line; `None` when it is not text.
fn text_prefix(b: &[u8]) -> Option<&str> {
    if b.is_empty() {
        return None;
    }
    let sample = &b[..b.len().min(8192)];
    let control = sample
        .iter()
        .filter(|&&c| c < 0x09 || (c > 0x0d && c < 0x20))
        .count();
    if control * 100 > sample.len() {
        return None;
    }
    let cut = match b.iter().rposition(|&c| c == b'\n') {
        Some(i) => &b[..=i],
        None => b,
    };
    std::str::from_utf8(cut)
        .ok()
        .or_else(|| std::str::from_utf8(&cut[..cut.len().min(4096)]).ok())
}

fn detect_text(t: &str) -> (Format, Option<&'static str>, Option<String>) {
    let first = t.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let lead = first.trim_start();
    if lead.starts_with("##fileformat=VCF") {
        return (Format::Vcf, None, check_vcf(t));
    }
    if lead.starts_with('@') && !lead.starts_with("@HD") && !lead.starts_with("@SQ") {
        return (Format::Fastq, None, check_fastq(t));
    }
    if lead.starts_with("@HD") || lead.starts_with("@SQ") || lead.starts_with("@RG") {
        return (Format::Sam, None, None);
    }
    if lead.starts_with('>') {
        return (Format::Fasta, None, check_fasta(t));
    }
    let low = lead.to_ascii_lowercase();
    if low.starts_with("<!doctype html") || low.starts_with("<html") {
        return (Format::Html, None, None);
    }
    if lead.starts_with('{') || lead.starts_with('[') {
        return (Format::Json, None, None);
    }
    if looks_like_crai(t) {
        return (Format::Crai, None, None);
    }
    if looks_like_sam_records(t) {
        return (Format::Sam, None, None);
    }
    if looks_like_bed(t) {
        return (Format::Bed, None, None);
    }
    (Format::Text, None, None)
}

const IUPAC: &str = "ACGTUNRYKMSWBDHVacgtunrykmswbdhv-.*";

/// The first complete FASTQ records: header, bases, '+', qualities of the same length.
fn check_fastq(t: &str) -> Option<String> {
    let lines: Vec<&str> = t.lines().collect();
    let mut checked = 0;
    for rec in lines.chunks(4) {
        if rec.len() < 4 || checked >= 50 {
            break;
        }
        let n = checked + 1;
        if !rec[0].starts_with('@') {
            return Some(format!("FASTQ record {n} does not start with '@'"));
        }
        if let Some(c) = rec[1].chars().find(|c| !IUPAC.contains(*c)) {
            return Some(format!("FASTQ record {n} has '{c}' in its bases"));
        }
        if !rec[2].starts_with('+') {
            return Some(format!("FASTQ record {n} has no '+' line"));
        }
        if rec[3].len() != rec[1].len() {
            return Some(format!(
                "FASTQ record {n} has {} quality values for {} bases",
                rec[3].len(),
                rec[1].len()
            ));
        }
        if rec[3].bytes().any(|q| !(33..=126).contains(&q)) {
            return Some(format!(
                "FASTQ record {n} has quality values outside Phred+33"
            ));
        }
        checked += 1;
    }
    if checked == 0 {
        return Some("no complete FASTQ record in the first bytes".into());
    }
    None
}

fn check_fasta(t: &str) -> Option<String> {
    let mut seq_lines = 0;
    for (i, line) in t.lines().enumerate().take(2000) {
        if line.starts_with('>') || line.starts_with(';') || line.trim().is_empty() {
            continue;
        }
        if let Some(c) = line
            .trim_end()
            .chars()
            .find(|c| !IUPAC.contains(*c) && !c.is_ascii_alphabetic())
        {
            return Some(format!("FASTA line {} has '{c}' in its sequence", i + 1));
        }
        seq_lines += 1;
    }
    if seq_lines == 0 && t.lines().count() > 1 {
        return Some("FASTA header without sequence in the first bytes".into());
    }
    None
}

fn check_vcf(t: &str) -> Option<String> {
    let header = t.lines().find(|l| l.starts_with("#CHROM"));
    match header {
        Some(h) => {
            let want = [
                "#CHROM", "POS", "ID", "REF", "ALT", "QUAL", "FILTER", "INFO",
            ];
            let got: Vec<&str> = h.split('\t').collect();
            if got.len() < want.len() || got.iter().zip(want).any(|(g, w)| *g != w) {
                return Some(
                    "VCF header line is not #CHROM POS ID REF ALT QUAL FILTER INFO".into(),
                );
            }
            None
        }
        // A long meta-information block can fill the head before #CHROM.
        None if t.len() < HEAD_BYTES / 2 => Some("VCF has no #CHROM header line".into()),
        None => None,
    }
}

/// CRAM index rows: exactly six integers (reference id may be -1).
fn looks_like_crai(t: &str) -> bool {
    let rows: Vec<&str> = t
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();
    !rows.is_empty()
        && rows.iter().all(|r| {
            let f: Vec<&str> = r.split('\t').collect();
            f.len() == 6 && f.iter().all(|x| x.parse::<i64>().is_ok())
        })
}

/// SAM without a header: 11+ tab fields, integer FLAG, POS and MAPQ.
fn looks_like_sam_records(t: &str) -> bool {
    let rows: Vec<&str> = t
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(20)
        .collect();
    !rows.is_empty()
        && rows.iter().all(|r| {
            let f: Vec<&str> = r.split('\t').collect();
            f.len() >= 11
                && f[1].parse::<u32>().is_ok()
                && f[3].parse::<u64>().is_ok()
                && f[4].parse::<u8>().is_ok()
        })
}

fn looks_like_bed(t: &str) -> bool {
    let rows: Vec<&str> = t
        .lines()
        .filter(|l| {
            let l = l.trim();
            !l.is_empty()
                && !l.starts_with('#')
                && !l.starts_with("track")
                && !l.starts_with("browser")
        })
        .take(20)
        .collect();
    !rows.is_empty()
        && rows.iter().all(|r| {
            let f: Vec<&str> = r.split('\t').collect();
            f.len() >= 3
                && matches!((f[1].parse::<u64>(), f[2].parse::<u64>()), (Ok(s), Ok(e)) if s <= e)
        })
}

/// The first [`HEAD_BYTES`] of a file.
pub async fn read_head(path: &Path) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let file = tokio::fs::File::open(path).await?;
    let mut out = Vec::with_capacity(HEAD_BYTES.min(64 * 1024));
    file.take(HEAD_BYTES as u64).read_to_end(&mut out).await?;
    Ok(out)
}

/// What ingest does with an inspection under `mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Stored; nothing to report (ok or not checked).
    Accepted,
    /// Stored with the finding recorded (`warn`).
    Warned,
    /// Stored, bytes withheld until an admin releases it (`quarantine`).
    Quarantined,
    /// Was quarantined; an admin released it.
    Released,
    /// Not stored (`reject`).
    Rejected,
}

pub fn outcome(mode: ContentCheckMode, inspection: &Inspection) -> Outcome {
    if !inspection.verdict.is_finding() {
        return Outcome::Accepted;
    }
    match mode {
        ContentCheckMode::Off => Outcome::Accepted,
        ContentCheckMode::Warn => Outcome::Warned,
        ContentCheckMode::Quarantine => Outcome::Quarantined,
        ContentCheckMode::Reject => Outcome::Rejected,
    }
}

/// The JSON kept under [`META_KEY`] and returned by ingest.
pub fn record_json(inspection: &Inspection, outcome: Outcome) -> serde_json::Value {
    let mut v = serde_json::to_value(inspection).unwrap_or_default();
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "outcome".into(),
            serde_json::to_value(outcome).unwrap_or_default(),
        );
        obj.insert("message".into(), inspection.message().into());
    }
    v
}

/// Whether a stored record withholds the bytes (quarantined and not released).
pub fn withholds(record: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(record)
        .ok()
        .and_then(|v| {
            v.get("outcome")
                .and_then(|o| o.as_str())
                .map(|o| o == "quarantined")
        })
        .unwrap_or(false)
}

/// Whether a stored record allows htsget (recognized and not withheld).
pub fn allows_htsget(record: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(record)
        .ok()
        .map(|v| {
            let verdict_ok = v.get("verdict").and_then(|x| x.as_str()) == Some("ok");
            let released = v.get("outcome").and_then(|x| x.as_str()) == Some("released");
            verdict_ok || released
        })
        .unwrap_or(false)
}

/// Run the check under the node's mode, before anything is stored or encrypted.
///
/// `Err(ContentRejected)` when the mode refuses the upload; otherwise the record to keep
/// on the object once it exists (`None` when the check is off).
pub fn gate(
    mode: ContentCheckMode,
    head: &[u8],
    name: Option<&str>,
    mime: Option<&str>,
) -> crate::error::Result<Option<serde_json::Value>> {
    if mode == ContentCheckMode::Off {
        return Ok(None);
    }
    let inspection = inspect(head, name, mime);
    let outcome = outcome(mode, &inspection);
    let record = record_json(&inspection, outcome);
    match outcome {
        Outcome::Rejected => Err(crate::error::DrsError::ContentRejected {
            message: inspection.message(),
            details: record,
        }),
        Outcome::Warned | Outcome::Quarantined => {
            tracing::warn!(
                name = name.unwrap_or(""),
                outcome = ?outcome,
                "ingest content check: {}",
                inspection.message()
            );
            Ok(Some(record))
        }
        Outcome::Accepted | Outcome::Released => Ok(Some(record)),
    }
}

/// Keep the record on a stored object.
pub async fn store_record(
    repo: &crate::repo::DrsRepo,
    object_id: &str,
    record: Option<&serde_json::Value>,
) -> crate::error::Result<()> {
    if let Some(record) = record {
        repo.set_metadata(object_id, META_KEY, &record.to_string())
            .await?;
    }
    Ok(())
}

/// The stored record of an object, if the check ran.
pub async fn load_record(
    repo: &crate::repo::DrsRepo,
    object_id: &str,
) -> crate::error::Result<Option<String>> {
    Ok(repo
        .get_metadata(object_id)
        .await?
        .into_iter()
        .find(|(k, _)| k == META_KEY)
        .map(|(_, v)| v))
}

/// Mark a quarantined record released by an admin; returns the new record.
pub fn released(record: &str, by: Option<&str>, at: &str) -> Option<serde_json::Value> {
    let mut v: serde_json::Value = serde_json::from_str(record).ok()?;
    let obj = v.as_object_mut()?;
    if obj.get("outcome").and_then(|o| o.as_str()) != Some("quarantined") {
        return None;
    }
    obj.insert("outcome".into(), "released".into());
    obj.insert("released".into(), serde_json::json!({ "by": by, "at": at }));
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn gz(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    const FASTQ: &[u8] = b"@r1\nACGTN\n+\nIIIII\n@r2\nGGCC\n+\n5555\n";
    const VCF: &[u8] = b"##fileformat=VCFv4.2\n#CHROM\tPOS\tID\tREF\tALT\tQUAL\tFILTER\tINFO\n1\t10\t.\tA\tT\t.\t.\t.\n";

    #[test]
    fn genomic_files_pass_under_their_names() {
        for (head, name) in [
            (FASTQ.to_vec(), "run.fastq"),
            (gz(FASTQ), "run.fastq.gz"),
            (b">chr1 test\nACGTACGTNN\nACGT\n".to_vec(), "ref.fna"),
            (VCF.to_vec(), "calls.vcf"),
            (gz(VCF), "calls.vcf.gz"),
            (gz(b"BAM\x01rest"), "reads.bam"),
            (b"CRAM\x03\x00rest".to_vec(), "reads.cram"),
            (b"chr1\t100\t200\tx\nchr2\t5\t9\n".to_vec(), "regions.bed"),
            (gz(b"TBI\x01rest"), "calls.vcf.gz.tbi"),
            (gz(b"0\t100\t0\t500\t1200\t3000\n"), "reads.cram.crai"),
            (
                b"r1\t0\tchr1\t100\t60\t4M\t*\t0\t0\tACGT\tIIII\n".to_vec(),
                "reads.sam",
            ),
            (b"@HD\tVN:1.6\n@SQ\tSN:chr1\tLN:10\n".to_vec(), "reads.sam"),
        ] {
            let i = inspect(&head, Some(name), None);
            assert_eq!(i.verdict, Verdict::Ok, "{name}: {}", i.message());
        }
    }

    #[test]
    fn music_named_as_bam_is_not_genomic() {
        let i = inspect(
            b"ID3\x04\x00\x00\x00\x00\x00\x00audio",
            Some("sample.bam"),
            None,
        );
        assert_eq!(i.verdict, Verdict::NotGenomic);
        assert_eq!(i.detected, Format::Mp3);
        assert!(i.message().contains("MP3"), "{}", i.message());
        let frame = inspect(&[0xff, 0xfb, 0x90, 0x00, 1, 2, 3], Some("sample.bam"), None);
        assert_eq!(frame.detected, Format::Mp3);
    }

    #[test]
    fn vcf_named_as_bam_is_a_mismatch() {
        let i = inspect(VCF, Some("reads.bam"), None);
        assert_eq!(i.verdict, Verdict::Mismatch);
        assert_eq!(i.detected, Format::Vcf);
    }

    #[test]
    fn foreign_crypt4gh_is_unreadable() {
        let i = inspect(b"crypt4gh\x01\x00\x00\x00rest", Some("sample.fastq"), None);
        assert_eq!(i.verdict, Verdict::EncryptedUnreadable);
        assert!(i.message().contains("already_encrypted"));
    }

    #[test]
    fn broken_fastq_is_malformed() {
        let i = inspect(b"@r1\nACGT\n+\nIII\n", Some("run.fq"), None);
        assert!(
            matches!(i.verdict, Verdict::Malformed { .. }),
            "{:?}",
            i.verdict
        );
        assert!(
            i.message().contains("3 quality values for 4 bases"),
            "{}",
            i.message()
        );
    }

    #[test]
    fn non_genomic_claims_are_not_judged() {
        let i = inspect(
            b"%PDF-1.7 ...",
            Some("consent.pdf"),
            Some("application/pdf"),
        );
        assert_eq!(i.verdict, Verdict::NotChecked);
        let j = inspect(b"{\"a\":1}", Some("report.json"), None);
        assert_eq!(j.verdict, Verdict::NotChecked);
    }

    #[test]
    fn unnamed_genomic_file_is_recognized() {
        let i = inspect(&gz(FASTQ), None, None);
        assert_eq!(i.verdict, Verdict::Ok);
        assert_eq!(i.detected, Format::Fastq);
        assert_eq!(i.compression, Some("gzip"));
    }

    #[test]
    fn alias_names_fall_back_to_the_file_name() {
        assert_eq!(
            claim_name(Some("ref-hg002"), Some("hg002.vcf.gz")),
            Some("hg002.vcf.gz")
        );
        assert_eq!(claim_name(Some("x.bam"), Some("y.vcf")), Some("x.bam"));
        assert_eq!(claim_name(Some("alias"), Some("notes")), Some("alias"));
        assert_eq!(claim_name(None, Some("y.vcf")), Some("y.vcf"));
    }

    #[test]
    fn mime_type_is_a_claim_too() {
        let i = inspect(
            b"just some notes\n",
            None,
            Some("application/vnd.ga4gh.bam"),
        );
        assert_eq!(i.declared, Some(Format::Bam));
        assert_eq!(i.verdict, Verdict::NotGenomic);
    }

    #[test]
    fn truncated_head_keeps_complete_records() {
        let mut head = Vec::new();
        for i in 0..100 {
            head.extend_from_slice(format!("@r{i}\nACGT\n+\nIIII\n").as_bytes());
        }
        head.extend_from_slice(b"@cut\nACG");
        let i = inspect(&head, Some("run.fastq"), None);
        assert_eq!(i.verdict, Verdict::Ok, "{}", i.message());
    }

    #[test]
    fn modes_map_findings() {
        let bad = inspect(b"ID3\x04", Some("x.bam"), None);
        let good = inspect(FASTQ, Some("x.fastq"), None);
        assert_eq!(outcome(ContentCheckMode::Reject, &bad), Outcome::Rejected);
        assert_eq!(
            outcome(ContentCheckMode::Quarantine, &bad),
            Outcome::Quarantined
        );
        assert_eq!(outcome(ContentCheckMode::Warn, &bad), Outcome::Warned);
        assert_eq!(outcome(ContentCheckMode::Off, &bad), Outcome::Accepted);
        assert_eq!(outcome(ContentCheckMode::Reject, &good), Outcome::Accepted);
        let rec = record_json(&bad, Outcome::Quarantined).to_string();
        assert!(withholds(&rec));
        assert!(!allows_htsget(&rec));
        let rel = released(&rec, Some("admin"), "2026-12-21T00:00:00Z").unwrap();
        assert!(!withholds(&rel.to_string()));
        assert!(allows_htsget(&rel.to_string()));
        assert!(released(&rel.to_string(), None, "x").is_none());
        let ok = record_json(&good, Outcome::Accepted).to_string();
        assert!(!withholds(&ok));
        assert!(allows_htsget(&ok));
    }
}
