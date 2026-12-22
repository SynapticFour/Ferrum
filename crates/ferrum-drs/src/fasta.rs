// SPDX-License-Identifier: Apache-2.0
//! FASTA slicing for `GET /api/v1/drs/objects/{id}/sequence` (F4).
//!
//! A pathogen assembly in this catalog is a FASTA file of a few megabytes, and the
//! question a lab asks of it is "give me this gene's region", not "give me the file".
//! htsget answers that for reads and variants (BAM/CRAM/VCF/BCF); FASTA is not an
//! htsget format, so the slice is a Ferrum endpoint under `/api/v1/drs` (ADR-042).
//!
//! Coordinates are 0-based and half-open, as in htsget and refget: `start=0&end=100`
//! is the first hundred bases. `samtools faidx` counts 1-based inclusive, so its
//! `contig:1-100` is this endpoint's `start=0&end=100`.
//!
//! This module holds no I/O: it indexes a FASTA already in memory and cuts slices out
//! of it. The caller decides what it is willing to read (see `SEQUENCE_MAX_BYTES`).

/// One sequence in a FASTA file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contig {
    /// The name on the header line: everything up to the first whitespace, without `>`.
    pub name: String,
    /// The rest of the header line, when there is one.
    pub description: Option<String>,
    /// Bases in this sequence.
    pub length: u64,
    /// Byte offset of the first base in the buffer this index was built from.
    pub data_start: usize,
    /// Byte offset one past the last base.
    pub data_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastaError {
    /// The bytes do not start with a FASTA header line.
    NotFasta,
    /// No sequence of that name.
    UnknownContig(String),
    /// `start` is past `end`, or `end` is past the sequence.
    Range(String),
}

impl std::fmt::Display for FastaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FastaError::NotFasta => write!(f, "not a FASTA file: no '>' header line"),
            FastaError::UnknownContig(name) => {
                write!(f, "no sequence named '{name}' in this object")
            }
            FastaError::Range(msg) => write!(f, "{msg}"),
        }
    }
}

/// Index every sequence in a FASTA buffer.
///
/// Accepts LF and CRLF, blank lines between records, and lines of any length. The
/// sequence length counts bases only, so it matches a `.fai` even though the line
/// breaks are kept in the buffer.
pub fn index_fasta(bytes: &[u8]) -> Result<Vec<Contig>, FastaError> {
    let first = bytes.iter().position(|b| !b.is_ascii_whitespace());
    match first {
        Some(i) if bytes[i] == b'>' => {}
        _ => return Err(FastaError::NotFasta),
    }
    let mut out: Vec<Contig> = Vec::new();
    let mut pos = 0usize;
    let mut current: Option<Contig> = None;
    while pos < bytes.len() {
        let line_end = memchr(bytes, pos, b'\n');
        let mut line = &bytes[pos..line_end];
        if line.last() == Some(&b'\r') {
            line = &line[..line.len() - 1];
        }
        let next = (line_end + 1).min(bytes.len());
        if line.first() == Some(&b'>') {
            if let Some(mut done) = current.take() {
                done.data_end = pos;
                out.push(done);
            }
            let header = String::from_utf8_lossy(&line[1..]).to_string();
            let mut parts = header.splitn(2, char::is_whitespace);
            let name = parts.next().unwrap_or_default().to_string();
            let description = parts
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            current = Some(Contig {
                name,
                description,
                length: 0,
                data_start: next,
                data_end: next,
            });
        } else if let Some(c) = current.as_mut() {
            c.length += line.iter().filter(|b| !b.is_ascii_whitespace()).count() as u64;
        }
        pos = next;
    }
    if let Some(mut done) = current.take() {
        done.data_end = bytes.len();
        out.push(done);
    }
    Ok(out)
}

fn memchr(bytes: &[u8], from: usize, needle: u8) -> usize {
    bytes[from..]
        .iter()
        .position(|b| *b == needle)
        .map(|i| from + i)
        .unwrap_or(bytes.len())
}

/// Find one sequence by name.
pub fn find<'a>(index: &'a [Contig], name: &str) -> Result<&'a Contig, FastaError> {
    index
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| FastaError::UnknownContig(name.to_string()))
}

/// The bases of `contig` from `start` (0-based) to `end` (exclusive), without line breaks.
pub fn bases(bytes: &[u8], contig: &Contig, start: u64, end: u64) -> Result<Vec<u8>, FastaError> {
    if end < start {
        return Err(FastaError::Range(format!(
            "start {start} is past end {end}"
        )));
    }
    if end > contig.length {
        return Err(FastaError::Range(format!(
            "end {end} is past the end of '{}' ({} bases)",
            contig.name, contig.length
        )));
    }
    let mut out = Vec::with_capacity((end - start) as usize);
    let mut seen: u64 = 0;
    for b in &bytes[contig.data_start..contig.data_end] {
        if b.is_ascii_whitespace() {
            continue;
        }
        if seen >= start && seen < end {
            out.push(*b);
        }
        seen += 1;
        if seen >= end {
            break;
        }
    }
    Ok(out)
}

/// A FASTA document for one slice: a header line that states the region, then the bases.
///
/// `line_width` 0 keeps the sequence on one line; otherwise the bases are wrapped, as
/// every FASTA writer does, so the answer can be piped into other tools.
pub fn slice_document(
    contig: &Contig,
    start: u64,
    end: u64,
    bases: &[u8],
    line_width: usize,
) -> String {
    let mut out = String::with_capacity(bases.len() + bases.len() / 60 + 128);
    out.push('>');
    out.push_str(&contig.name);
    // 1-based inclusive in the header, the way samtools faidx names a region, so the
    // header reads the same as the tools people compare it against.
    if end > start {
        out.push_str(&format!(":{}-{}", start + 1, end));
    }
    if let Some(desc) = &contig.description {
        out.push(' ');
        out.push_str(desc);
    }
    out.push('\n');
    if line_width == 0 {
        out.push_str(&String::from_utf8_lossy(bases));
        out.push('\n');
    } else {
        for chunk in bases.chunks(line_width) {
            out.push_str(&String::from_utf8_lossy(chunk));
            out.push('\n');
        }
    }
    out
}

/// Is this object worth trying to read as FASTA? Name and MIME only, no bytes.
pub fn looks_like_fasta(name: Option<&str>, mime: Option<&str>) -> bool {
    let mime_l = mime.unwrap_or_default().to_ascii_lowercase();
    if mime_l.contains("fasta") {
        return true;
    }
    let name_l = name.unwrap_or_default().to_ascii_lowercase();
    let name_l = name_l.strip_suffix(".gz").unwrap_or(&name_l);
    [".fa", ".fna", ".fasta", ".ffn", ".faa", ".fas"]
        .iter()
        .any(|ext| name_l.ends_with(ext))
}

/// Does the content itself begin as FASTA? Leading blank lines and a UTF-8 BOM are
/// allowed, because files come from many tools; the first thing that is not one of those
/// has to be a header line.
pub fn starts_like_fasta(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(4096)];
    let head = head.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(head);
    for line in head.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        return line.first() == Some(&b'>');
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &[u8] =
        b">contig1 Vibrio cholerae chromosome\nACGTACGTAC\nGGTT\n>contig2\nTTTT\n";

    #[test]
    fn indexes_each_sequence_with_its_length() {
        let idx = index_fasta(SAMPLE).expect("fasta");
        assert_eq!(idx.len(), 2);
        assert_eq!(idx[0].name, "contig1");
        assert_eq!(
            idx[0].description.as_deref(),
            Some("Vibrio cholerae chromosome")
        );
        assert_eq!(idx[0].length, 14);
        assert_eq!(idx[1].name, "contig2");
        assert_eq!(idx[1].length, 4);
    }

    #[test]
    fn handles_crlf_and_blank_lines() {
        let crlf = b">c\r\nAC\r\n\r\nGT\r\n";
        let idx = index_fasta(crlf).expect("fasta");
        assert_eq!(idx[0].length, 4);
        let c = find(&idx, "c").unwrap();
        assert_eq!(bases(crlf, c, 0, 4).unwrap(), b"ACGT");
    }

    #[test]
    fn refuses_bytes_that_are_not_fasta() {
        assert_eq!(
            index_fasta(b"BAM\x01rest").unwrap_err(),
            FastaError::NotFasta
        );
        assert_eq!(index_fasta(b"").unwrap_err(), FastaError::NotFasta);
    }

    #[test]
    fn slices_half_open_coordinates() {
        let idx = index_fasta(SAMPLE).unwrap();
        let c = find(&idx, "contig1").unwrap();
        assert_eq!(bases(SAMPLE, c, 0, 4).unwrap(), b"ACGT");
        assert_eq!(bases(SAMPLE, c, 4, 10).unwrap(), b"ACGTAC");
        // Across the line break in the file.
        assert_eq!(bases(SAMPLE, c, 8, 12).unwrap(), b"ACGG");
        assert_eq!(bases(SAMPLE, c, 14, 14).unwrap(), b"");
    }

    #[test]
    fn refuses_a_range_past_the_end_and_a_reversed_range() {
        let idx = index_fasta(SAMPLE).unwrap();
        let c = find(&idx, "contig1").unwrap();
        assert!(matches!(bases(SAMPLE, c, 0, 15), Err(FastaError::Range(_))));
        assert!(matches!(bases(SAMPLE, c, 9, 3), Err(FastaError::Range(_))));
        assert_eq!(
            find(&idx, "nope").unwrap_err(),
            FastaError::UnknownContig("nope".into())
        );
    }

    #[test]
    fn writes_a_header_a_tool_can_read() {
        let idx = index_fasta(SAMPLE).unwrap();
        let c = find(&idx, "contig1").unwrap();
        let doc = slice_document(c, 4, 10, &bases(SAMPLE, c, 4, 10).unwrap(), 4);
        assert_eq!(doc, ">contig1:5-10 Vibrio cholerae chromosome\nACGT\nAC\n");
        let one_line = slice_document(c, 0, 4, b"ACGT", 0);
        assert_eq!(one_line, ">contig1:1-4 Vibrio cholerae chromosome\nACGT\n");
    }

    #[test]
    fn recognises_fasta_by_name_or_mime() {
        assert!(looks_like_fasta(Some("GCA_1.fna.gz"), None));
        assert!(looks_like_fasta(Some("x.fasta"), None));
        assert!(looks_like_fasta(None, Some("application/x-fasta")));
        assert!(!looks_like_fasta(
            Some("reads.bam"),
            Some("application/vnd.ga4gh.bam")
        ));
        assert!(!looks_like_fasta(Some("variants.vcf.gz"), None));
    }

    #[test]
    fn content_decides_when_the_name_says_nothing() {
        assert!(starts_like_fasta(SAMPLE));
        assert!(starts_like_fasta(b"\n\n>contig1\nACGT\n"));
        assert!(starts_like_fasta(b"\xef\xbb\xbf>contig1\nACGT\n"));
        assert!(!starts_like_fasta(b"##fileformat=VCFv4.2\n"));
        assert!(!starts_like_fasta(b"BAM\x01"));
        assert!(!starts_like_fasta(b""));
    }
}
