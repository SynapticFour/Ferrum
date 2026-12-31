// SPDX-License-Identifier: Apache-2.0
//! Turns `drs://` URIs in `workflow_params` into URLs an engine can open (ADR-047).
//!
//! The documentation promised this for Nextflow, CWL, Snakemake and WDL. No code did it:
//! the only `drs://` handling in WES was the provenance scan, which reads the ids and
//! leaves the values alone, so every engine received a `drs://` string it could not open.
//! WDL's own page said so plainly while the WES overview said the opposite.
//!
//! Two rules decide the shape of this module.
//!
//! **Substitute after provenance, never before.** `extract_drs_object_ids_from_json`
//! finds the ids this run consumed, and provenance edges are written from them. Resolve
//! first and it finds nothing, so a feature that lets workflows read stored objects
//! would silently stop recording which objects they read.
//!
//! **Refuse rather than pass through.** Without a resolver, or when one input cannot be
//! resolved, the run is refused and the message says why. Passing the `drs://` on is what
//! happened before, and it produced a run that failed inside the engine with an error
//! about a file name -- hours of looking in the wrong place.

use serde_json::Value;

/// What a refusal should become over HTTP. A submitter who cannot tell "bring a
/// Passport" from "this Passport is not enough" cannot act on either.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Refusal {
    /// The request itself cannot be served: not this host, no such object, nothing
    /// shareable. 400.
    BadRequest,
    /// Byte access needs a Passport and none came. 401.
    NeedsPassport,
    /// The submitter may not read these bytes. 403.
    Forbidden,
    /// The check itself failed. 500.
    Internal,
}

/// A `drs://` input that could not be turned into a URL, with the reason a submitter can
/// act on.
#[derive(Debug)]
pub struct UnresolvedInput {
    pub uri: String,
    pub reason: String,
    pub refusal: Refusal,
}

fn is_drs_uri(s: &str) -> bool {
    s.starts_with("drs://")
}

/// Every `drs://` string in a params tree, in the order they are met. Object keys are
/// not examined: a key is a parameter name, never a value an engine opens.
pub fn drs_uris(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    collect(value, &mut out);
    out
}

fn collect(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) if is_drs_uri(s) => out.push(s.clone()),
        Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
        Value::Object(map) => map.values().for_each(|v| collect(v, out)),
        _ => {}
    }
}

/// Replace each `drs://` string with the URL `resolved` gives for it. A URI that is not
/// in the map is left alone, which cannot happen when the caller built the map from
/// `drs_uris` of the same tree.
pub fn substitute(value: &Value, resolved: &std::collections::HashMap<String, String>) -> Value {
    match value {
        Value::String(s) if is_drs_uri(s) => match resolved.get(s) {
            Some(url) => Value::String(url.clone()),
            None => value.clone(),
        },
        Value::Array(items) => {
            Value::Array(items.iter().map(|v| substitute(v, resolved)).collect())
        }
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), substitute(v, resolved)))
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// What one `drs://` became: `value` for a parameter, `in_table` for a cell where a hard-linked
/// file (ADR-048) cannot stand. That one ends in the file's name if there is such a link.
#[derive(Debug, Clone)]
struct Opened {
    size: Option<u64>,
    value: String,
    linked: bool,
    in_table: String,
}

/// Endings of attached files in which `drs://` is replaced: tables and lists of samples. A
/// workflow's own code is never touched.
const TABLES: [&str; 6] = ["csv", "tsv", "txt", "json", "yaml", "yml"];
const MAX_TABLE_BYTES: usize = 16 << 20;

/// The text of an attachment that names stored objects, or None for every other file.
fn table_with_drs(a: &crate::run_manager::Attachment) -> Option<&str> {
    let ending = a.name.rsplit_once('.')?.1.to_ascii_lowercase();
    if !TABLES.contains(&ending.as_str()) || a.data.len() > MAX_TABLE_BYTES {
        return None;
    }
    std::str::from_utf8(&a.data)
        .ok()
        .filter(|text| text.contains("drs://"))
}

/// Where a `drs://` address ends inside a table: at a separator, a quote or white space.
fn ends_uri(c: char) -> bool {
    c.is_whitespace() || c.is_control() || ",;|\"'`<>()[]{}\\".contains(c)
}

/// Every `drs://` in a text with its place.
fn uris_in_text(text: &str) -> Vec<(usize, &str)> {
    text.match_indices("drs://")
        .filter(|(at, _)| {
            // `xdrs://` is another scheme.
            !text[..*at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric())
        })
        .map(|(at, _)| {
            let rest = &text[at..];
            (at, &rest[..rest.find(ends_uri).unwrap_or(rest.len())])
        })
        .collect()
}

/// `drs://` addresses in the attached tables. nf-core pipelines name their data there and not in
/// the parameters.
pub fn drs_uris_in_tables(attachments: &[crate::run_manager::Attachment]) -> Vec<String> {
    attachments
        .iter()
        .filter_map(table_with_drs)
        .flat_map(uris_in_text)
        .map(|(_, uri)| uri.to_string())
        .collect()
}

fn substitute_in_table(text: &str, resolved: &std::collections::HashMap<String, Opened>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (at, uri) in uris_in_text(text) {
        let Some(opened) = resolved.get(uri) else {
            continue;
        };
        out.push_str(&text[done..at]);
        // A path with a comma or a blank in it would break the row. An address never has one.
        out.push_str(if opened.linked && !opened.value.contains(ends_uri) {
            &opened.value
        } else {
            &opened.in_table
        });
        done = at + uri.len();
    }
    out.push_str(&text[done..]);
    out
}

/// Give each CWL file object that names a stored object its size, unless the caller did.
fn add_sizes(value: &mut Value, resolved: &std::collections::HashMap<String, Opened>) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| add_sizes(v, resolved)),
        Value::Object(map) => {
            map.values_mut().for_each(|v| add_sizes(v, resolved));
            if map.get("class").and_then(Value::as_str) != Some("File") {
                return;
            }
            let size = ["location", "path"]
                .iter()
                .find_map(|k| map.get(*k)?.as_str())
                .and_then(|uri| resolved.get(uri)?.size);
            if let Some(size) = size {
                map.entry("size").or_insert_with(|| size.into());
            }
        }
        _ => {}
    }
}

/// Resolve every `drs://` in `params` and in the attached tables, and give back what an engine
/// can run. One input that cannot be resolved refuses the whole run.
///
/// `named`: parameters get the address that ends in the file's name, as tables always do.
/// Nextflow needs it, because nf-core checks parameters by their ending too. The other engines
/// keep the shorter way: straight to the bucket where that is possible.
///
/// `resolver` is `None` on a node with no DRS beside it (standalone `ferrum-wes`). Then a
/// `drs://` input is refused, because nothing here can open one.
pub async fn resolve_inputs(
    resolver: Option<&std::sync::Arc<dyn ferrum_core::WorkflowInputResolver>>,
    params: &Value,
    attachments: Vec<crate::run_manager::Attachment>,
    run_id: &str,
    auth: Option<&ferrum_core::AuthClaims>,
    link_base: Option<&std::path::Path>,
    named: bool,
) -> Result<(Value, Vec<crate::run_manager::Attachment>), Vec<UnresolvedInput>> {
    let mut uris = drs_uris(params);
    uris.extend(drs_uris_in_tables(&attachments));
    if uris.is_empty() {
        return Ok((params.clone(), attachments));
    }
    let Some(resolver) = resolver else {
        return Err(uris
            .into_iter()
            .map(|uri| UnresolvedInput {
                uri,
                reason: "this node resolves no drs:// inputs: it runs without DRS beside it. \
                         Give the engine a path or an https:// URL instead"
                    .into(),
                refusal: Refusal::BadRequest,
            })
            .collect());
    };

    let mut resolved = std::collections::HashMap::new();
    let mut failures: Vec<UnresolvedInput> = Vec::new();
    for uri in uris {
        if resolved.contains_key(&uri) || failures.iter().any(|f| f.uri == uri) {
            // The same object twice in one params tree is one decision and one URL.
            continue;
        }
        match resolver.resolve_drs_uri(&uri, run_id, auth).await {
            Ok(input) => {
                let in_table = input.named_url.clone().unwrap_or(input.url.clone());
                let address = if named { &in_table } else { &input.url };
                // ADR-048: where the engine shares this filesystem and the operator said so,
                // the bytes are read where they already are. A failed link is not a failed
                // run -- the URL is always there and is what every other case uses.
                let value = link_base
                    .zip(input.local_path.as_deref())
                    .and_then(|(base, path)| {
                        link_input(base, run_id, path, &input.url).or_else(|| {
                            tracing::warn!(
                                target: "ferrum_wes::drs_inputs",
                                source = %path.display(),
                                "could not hard-link a workflow input; using its URL instead"
                            );
                            None
                        })
                    })
                    .unwrap_or_else(|| address.clone());
                resolved.insert(
                    uri,
                    Opened {
                        size: input.size,
                        linked: value != *address,
                        value,
                        in_table,
                    },
                );
            }
            Err(e) => {
                use ferrum_core::AccessDenied as D;
                use ferrum_core::ResolveInputError as E;
                let (reason, refusal) = match e {
                    E::NotThisHost(m) | E::NotFound(m) | E::NoShareableUrl(m) => {
                        (m, Refusal::BadRequest)
                    }
                    E::Denied(D::MissingBearer(m)) => (m, Refusal::NeedsPassport),
                    E::Denied(D::Forbidden { message, .. }) => (message, Refusal::Forbidden),
                    E::Denied(D::Internal(err)) => (err.to_string(), Refusal::Internal),
                };
                failures.push(UnresolvedInput {
                    uri,
                    reason,
                    refusal,
                });
            }
        }
    }
    if !failures.is_empty() {
        return Err(failures);
    }
    let attachments = attachments
        .into_iter()
        .map(|a| match table_with_drs(&a) {
            Some(text) => crate::run_manager::Attachment {
                data: substitute_in_table(text, &resolved).into(),
                name: a.name,
            },
            None => a,
        })
        .collect();
    let mut params = params.clone();
    add_sizes(&mut params, &resolved);
    let values = resolved.into_iter().map(|(k, o)| (k, o.value)).collect();
    Ok((substitute(&params, &values), attachments))
}

#[cfg(test)]
async fn resolve_params(
    resolver: Option<&std::sync::Arc<dyn ferrum_core::WorkflowInputResolver>>,
    params: &Value,
    run_id: &str,
    auth: Option<&ferrum_core::AuthClaims>,
    link_base: Option<&std::path::Path>,
) -> Result<Value, Vec<UnresolvedInput>> {
    resolve_inputs(resolver, params, Vec::new(), run_id, auth, link_base, false)
        .await
        .map(|(params, _)| params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_finds_every_uri_however_deep() {
        let params = json!({
            "input_bam": "drs://host/obj-a",
            "plain": "https://example.org/x.bam",
            "nested": { "ref": "drs://host/obj-b", "n": 3 },
            "list": ["drs://host/obj-c", {"class": "File", "location": "drs://host/obj-d"}]
        });
        let mut found = drs_uris(&params);
        found.sort();
        assert_eq!(
            found,
            vec![
                "drs://host/obj-a",
                "drs://host/obj-b",
                "drs://host/obj-c",
                "drs://host/obj-d",
            ]
        );
    }

    #[test]
    fn a_parameter_name_is_never_mistaken_for_a_value() {
        // A key is a name, not something an engine opens.
        let params = json!({ "drs://host/not-a-value": "plain" });
        assert!(drs_uris(&params).is_empty());
        assert_eq!(substitute(&params, &Default::default()), params);
    }

    #[test]
    fn substitution_keeps_the_shape_and_touches_nothing_else() {
        let params = json!({
            "input_bam": "drs://host/obj-a",
            "threads": 8,
            "flag": true,
            "nothing": serde_json::Value::Null,
            "nested": { "ref": "drs://host/obj-a", "keep": "https://example.org/y" }
        });
        let mut map = std::collections::HashMap::new();
        map.insert(
            "drs://host/obj-a".to_string(),
            "https://x/stream?t=1".to_string(),
        );
        let out = substitute(&params, &map);
        assert_eq!(out["input_bam"], json!("https://x/stream?t=1"));
        // The same URI resolves to the same URL wherever it appears.
        assert_eq!(out["nested"]["ref"], json!("https://x/stream?t=1"));
        assert_eq!(out["threads"], json!(8));
        assert_eq!(out["flag"], json!(true));
        assert!(out["nothing"].is_null());
        assert_eq!(out["nested"]["keep"], json!("https://example.org/y"));
    }

    #[tokio::test]
    async fn params_without_a_drs_uri_are_returned_unchanged_and_ask_nothing() {
        // A resolver that panics proves it was never called: a workflow that names no
        // drs:// must not pay for this feature, nor be refused by a node without one.
        struct Never;
        #[async_trait::async_trait]
        impl ferrum_core::WorkflowInputResolver for Never {
            async fn resolve_drs_uri(
                &self,
                _uri: &str,
                _run_id: &str,
                _auth: Option<&ferrum_core::AuthClaims>,
            ) -> std::result::Result<
                ferrum_core::ResolvedWorkflowInput,
                ferrum_core::ResolveInputError,
            > {
                panic!("must not be asked when no drs:// is present");
            }
        }
        let params = json!({ "input": "https://example.org/x.bam", "n": 1 });
        let resolver: std::sync::Arc<dyn ferrum_core::WorkflowInputResolver> =
            std::sync::Arc::new(Never);
        let out = resolve_params(Some(&resolver), &params, "run-1", None, None)
            .await
            .expect("nothing to resolve");
        assert_eq!(out, params);
    }

    #[tokio::test]
    async fn without_a_resolver_a_drs_input_is_refused_and_not_passed_on() {
        // The behaviour this feature replaces: the URI reached the engine unchanged.
        let params = json!({ "input": "drs://host/obj-a" });
        let err = resolve_params(None, &params, "run-1", None, None)
            .await
            .expect_err("must refuse");
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].uri, "drs://host/obj-a");
        assert_eq!(err[0].refusal, Refusal::BadRequest);
    }

    #[tokio::test]
    async fn one_refused_input_refuses_the_run_rather_than_half_resolving_it() {
        // A run whose second input is forbidden must not start with its first resolved.
        struct OnlyA;
        #[async_trait::async_trait]
        impl ferrum_core::WorkflowInputResolver for OnlyA {
            async fn resolve_drs_uri(
                &self,
                uri: &str,
                _run_id: &str,
                _auth: Option<&ferrum_core::AuthClaims>,
            ) -> std::result::Result<
                ferrum_core::ResolvedWorkflowInput,
                ferrum_core::ResolveInputError,
            > {
                if uri.ends_with("obj-a") {
                    Ok(ferrum_core::ResolvedWorkflowInput {
                        local_path: None,
                        url: "https://x/a".into(),
                        size: None,
                        named_url: None,
                        expires_at: None,
                    })
                } else {
                    Err(ferrum_core::ResolveInputError::Denied(
                        ferrum_core::AccessDenied::forbidden("not yours"),
                    ))
                }
            }
        }
        let params = json!({ "a": "drs://host/obj-a", "b": "drs://host/obj-b" });
        let resolver: std::sync::Arc<dyn ferrum_core::WorkflowInputResolver> =
            std::sync::Arc::new(OnlyA);
        let err = resolve_params(Some(&resolver), &params, "run-1", None, None)
            .await
            .expect_err("one denial refuses the run");
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].uri, "drs://host/obj-b");
        assert_eq!(
            err[0].refusal,
            Refusal::Forbidden,
            "a denial must be a denial, not a bad request"
        );
    }

    #[test]
    fn the_provenance_scan_still_finds_the_ids_this_module_would_replace() {
        // Order matters: resolve before the scan and provenance silently records nothing.
        let params = json!({ "input_bam": "drs://host/obj-a" });
        let ids = crate::provenance_helpers::extract_drs_object_ids_from_json(&params);
        assert_eq!(ids, vec!["obj-a"]);
        let mut map = std::collections::HashMap::new();
        map.insert(
            "drs://host/obj-a".to_string(),
            "https://x/stream".to_string(),
        );
        let after = substitute(&params, &map);
        assert!(
            crate::provenance_helpers::extract_drs_object_ids_from_json(&after).is_empty(),
            "once substituted there is nothing left for provenance to find, which is why \
             the scan must run first"
        );
    }
}

/// Hard-link one resolved input into this run's own input directory and return its absolute
/// path, or None if anything at all stands in the way.
///
/// The bare path, not a `file://` URL: miniwdl takes `file:///x` for a relative file name and
/// ends with "File not found", while every engine here reads a path (found 2026-12-29).
///
/// The link, not the storage path: a path into the storage tree would let a workflow read every
/// sibling in it, and a filesystem path carries none of the per-object authorization that got
/// the caller here (ADR-048 point 2). The link's name comes from the URL's last segment, which
/// the resolver sets to the object's name, so a step that keys on `.fastq.gz` sees it.
///
/// Returning None is always safe: the caller falls back to the URL.
fn link_input(
    base: &std::path::Path,
    run_id: &str,
    source: &std::path::Path,
    url: &str,
) -> Option<String> {
    let name = link_name(url, source)?;
    let dir = base.join(run_id).join("inputs");
    std::fs::create_dir_all(&dir).ok()?;
    let mut target = dir.join(&name);
    // Two objects may well have one name: `reads.fastq` of two samples. The second one used to
    // get the link of the first, and the workflow computed on the wrong file without a word
    // (found 2026-12-29). A taken name is reused only if it is the same file, as for a retried
    // submission. Otherwise the link goes into a numbered directory and keeps its name.
    let mut n = 2;
    while target.symlink_metadata().is_ok() {
        if same_file(source, &target) {
            return target.to_str().map(String::from);
        }
        let sub = dir.join(n.to_string());
        std::fs::create_dir_all(&sub).ok()?;
        target = sub.join(&name);
        n += 1;
    }
    // Fails across devices, which is the case this is not for, and on a filesystem without
    // hard links. Both fall back to the URL.
    std::fs::hard_link(source, &target).ok()?;
    target.to_str().map(String::from)
}

#[cfg(unix)]
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

/// Without a file identity to compare, a taken name is never reused.
#[cfg(not(unix))]
fn same_file(_: &std::path::Path, _: &std::path::Path) -> bool {
    false
}

/// A file name that cannot climb out of the run's input directory.
fn link_name(url: &str, source: &std::path::Path) -> Option<String> {
    let from_url = url
        .rsplit('/')
        .next()
        .map(|s| s.split(['?', '#']).next().unwrap_or(s))
        .map(crate::drs_inputs::sanitize_name)
        .filter(|n| !n.is_empty() && n != "stream");
    from_url.or_else(|| {
        source
            .file_name()
            .and_then(|n| n.to_str())
            .map(sanitize_name)
            .filter(|n| !n.is_empty())
    })
}

/// Keep one path component of safe characters. Anything else becomes `_`.
fn sanitize_name(raw: &str) -> String {
    let one = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    if one == "." || one == ".." {
        return String::new();
    }
    one.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect()
}

#[cfg(test)]
mod adr048_link_tests {
    //! The link, its name, and the fallback.

    use super::*;

    #[test]
    fn the_input_is_linked_not_copied_and_keeps_its_bytes() {
        let src_dir = tempfile::tempdir().unwrap();
        let runs = tempfile::tempdir().unwrap();
        let source = src_dir.path().join("stored-key");
        let payload = vec![3u8; 50_000];
        std::fs::write(&source, &payload).unwrap();

        let url = link_input(
            runs.path(),
            "run-7",
            &source,
            "https://host/api/v1/drs/objects/x/stream/sample.fastq.gz",
        )
        .expect("a link on the same filesystem must work");

        let linked = runs
            .path()
            .join("run-7")
            .join("inputs")
            .join("sample.fastq.gz");
        assert_eq!(url, linked.to_str().unwrap(), "a path, not a file:// URL");
        assert_eq!(
            std::fs::read(&linked).unwrap(),
            payload,
            "the linked file has other bytes than the stored one"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let a = std::fs::metadata(&source).unwrap();
            let b = std::fs::metadata(&linked).unwrap();
            assert_eq!(a.ino(), b.ino(), "this is a copy, not a link");
            assert_eq!(b.nlink(), 2, "the file should have exactly two names");
        }
    }

    /// One of Alexander's four findings on 2026-12-28: every input was called `stream`.
    #[test]
    fn the_name_is_the_objects_not_stream() {
        let src = tempfile::tempdir().unwrap();
        let runs = tempfile::tempdir().unwrap();
        let source = src.path().join("opaque-storage-key");
        std::fs::write(&source, b"x").unwrap();

        let url = link_input(runs.path(), "r", &source, "https://h/objects/x/stream").unwrap();
        assert!(
            url.ends_with("opaque-storage-key"),
            "with nothing better in the URL the file keeps the stored name: {url}"
        );
        assert!(
            !url.ends_with("/stream"),
            "the input was named stream: {url}"
        );
    }

    #[test]
    fn a_source_that_is_not_there_falls_back_to_the_url() {
        let runs = tempfile::tempdir().unwrap();
        assert_eq!(
            link_input(
                runs.path(),
                "r",
                std::path::Path::new("/nonexistent/file"),
                "https://h/o/x/stream/a.bam"
            ),
            None,
            "a failed link must fall back, not invent a path"
        );
    }

    #[test]
    fn the_same_object_twice_is_one_link() {
        let src = tempfile::tempdir().unwrap();
        let runs = tempfile::tempdir().unwrap();
        let source = src.path().join("k");
        std::fs::write(&source, b"y").unwrap();
        let once = link_input(runs.path(), "r", &source, "https://h/o/x/stream/a.bam");
        let twice = link_input(runs.path(), "r", &source, "https://h/o/x/stream/a.bam");
        assert_eq!(
            once, twice,
            "a second parameter naming the same object broke"
        );
    }

    #[test]
    fn two_objects_with_one_name_stay_two_files() {
        let src = tempfile::tempdir().unwrap();
        let runs = tempfile::tempdir().unwrap();
        let linked: Vec<String> = ["sample A", "sample B", "sample C"]
            .iter()
            .enumerate()
            .map(|(i, content)| {
                let source = src.path().join(i.to_string());
                std::fs::write(&source, content).unwrap();
                link_input(
                    runs.path(),
                    "r",
                    &source,
                    "https://h/o/x/stream/reads.fastq",
                )
                .unwrap()
            })
            .collect();
        for (path, content) in linked.iter().zip(["sample A", "sample B", "sample C"]) {
            assert!(path.ends_with("/reads.fastq"), "the name got lost: {path}");
            assert_eq!(std::fs::read_to_string(path).unwrap(), content);
        }
    }

    #[test]
    fn a_name_cannot_climb_out_of_the_run_directory() {
        assert_eq!(sanitize_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_name(".."), "");
        // Only the last component survives, so a shell-looking prefix with a slash is gone.
        assert_eq!(sanitize_name("a b;rm -rf /.bam"), ".bam");
        // Without a slash, the unsafe characters themselves are replaced.
        assert_eq!(sanitize_name("a b;rm -rf .bam"), "a_b_rm_-rf_.bam");
        assert_eq!(sanitize_name("plain.fastq.gz"), "plain.fastq.gz");
    }
}

#[cfg(test)]
mod table_tests {
    //! nf-core pipelines get their data through a table of samples, not through parameters.

    use super::*;
    use crate::run_manager::Attachment;
    use serde_json::json;

    /// Knows every object. `local` has a file behind it.
    struct Node(Option<std::path::PathBuf>);

    #[async_trait::async_trait]
    impl ferrum_core::WorkflowInputResolver for Node {
        async fn resolve_drs_uri(
            &self,
            uri: &str,
            _run_id: &str,
            _auth: Option<&ferrum_core::AuthClaims>,
        ) -> std::result::Result<ferrum_core::ResolvedWorkflowInput, ferrum_core::ResolveInputError>
        {
            let id = uri.rsplit('/').next().unwrap_or_default();
            if id == "secret" {
                return Err(ferrum_core::ResolveInputError::Denied(
                    ferrum_core::AccessDenied::forbidden("not yours"),
                ));
            }
            Ok(ferrum_core::ResolvedWorkflowInput {
                url: if id == "bucket" {
                    "https://s3/x/bucket.fastq.gz?X-Amz-Signature=1".into()
                } else {
                    format!("https://n/objects/{id}/stream/TOKEN/{id}.fastq.gz")
                },
                named_url: (id == "bucket")
                    .then(|| "https://n/objects/bucket/stream/TOKEN/bucket.fastq.gz".into()),
                size: Some(42),
                expires_at: None,
                local_path: self.0.clone(),
            })
        }
    }

    fn file(name: &str, text: &str) -> Attachment {
        Attachment {
            name: name.into(),
            data: text.to_string().into(),
        }
    }

    async fn run(
        node: Node,
        files: Vec<Attachment>,
        base: Option<&std::path::Path>,
    ) -> Result<Vec<String>, Vec<UnresolvedInput>> {
        let node: std::sync::Arc<dyn ferrum_core::WorkflowInputResolver> =
            std::sync::Arc::new(node);
        let params = json!({"input": "samples.csv"});
        let (after, files) =
            resolve_inputs(Some(&node), &params, files, "run-1", None, base, false).await?;
        assert_eq!(after, params);
        Ok(files
            .into_iter()
            .map(|f| String::from_utf8_lossy(&f.data).into_owned())
            .collect())
    }

    #[tokio::test]
    async fn every_cell_of_a_sample_table_gets_its_link_and_the_rest_stays() {
        let table =
            "sample,fastq_1,fastq_2\r\nA,drs://n/a1,\"drs://n/a2\"\r\nB,https://x/b.fastq.gz,\r\n";
        let got = run(Node(None), vec![file("samples.csv", table)], None)
            .await
            .expect("resolves");
        assert_eq!(
            got[0],
            "sample,fastq_1,fastq_2\r\nA,https://n/objects/a1/stream/TOKEN/a1.fastq.gz,\"https://n/objects/a2/stream/TOKEN/a2.fastq.gz\"\r\nB,https://x/b.fastq.gz,\r\n"
        );
    }

    #[tokio::test]
    async fn tabs_json_and_yaml_work_too_and_code_is_left_alone() {
        let got = run(
            Node(None),
            vec![
                file("s.TSV", "A\tdrs://n/a\tx"),
                file("s.json", r#"{"r":["drs://n/a"]}"#),
                file("s.yaml", "- drs://n/a\n"),
                file("main.nf", "x = 'drs://n/a'"),
                file("noending", "drs://n/a"),
            ],
            None,
        )
        .await
        .expect("resolves");
        let link = "https://n/objects/a/stream/TOKEN/a.fastq.gz";
        assert_eq!(got[0], format!("A\t{link}\tx"));
        assert_eq!(got[1], format!(r#"{{"r":["{link}"]}}"#));
        assert_eq!(got[2], format!("- {link}\n"));
        assert_eq!(got[3], "x = 'drs://n/a'");
        assert_eq!(got[4], "drs://n/a");
    }

    #[tokio::test]
    async fn one_forbidden_cell_refuses_the_run() {
        let table = "A,drs://n/a\nB,drs://n/secret\nC,drs://n/secret\n";
        let failures = run(Node(None), vec![file("s.csv", table)], None)
            .await
            .expect_err("must refuse");
        assert_eq!(failures.len(), 1, "named once, not once per row");
        assert_eq!(failures[0].refusal, Refusal::Forbidden);
    }

    #[tokio::test]
    async fn a_table_without_drs_asks_nobody() {
        let params = json!({});
        let files = vec![file("s.csv", "A,https://x/a.fastq.gz\n")];
        let (_, files) = resolve_inputs(None, &params, files, "r", None, None, false)
            .await
            .expect("nothing to resolve");
        assert_eq!(&files[0].data[..], b"A,https://x/a.fastq.gz\n");
        let refused = resolve_inputs(
            None,
            &params,
            vec![file("s.csv", "A,drs://n/a\n")],
            "r",
            None,
            None,
            false,
        )
        .await;
        assert!(refused.is_err(), "no DRS here, so the run is refused");
    }

    #[tokio::test]
    async fn a_linked_file_stands_in_the_table_unless_its_path_would_break_the_row() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("stored");
        std::fs::write(&source, b"reads").unwrap();
        for (folder, linked) in [("runs", true), ("my runs, 2026", false)] {
            let base = root.path().join(folder);
            let got = run(
                Node(Some(source.clone())),
                vec![file("s.csv", "A,drs://n/a,end\n")],
                Some(&base),
            )
            .await
            .expect("resolves");
            let cells: Vec<&str> = got[0].trim_end().split(',').collect();
            assert_eq!(cells.len(), 3, "the row broke: {}", got[0]);
            assert_eq!(cells[1].starts_with("https://"), !linked, "{}", got[0]);
            assert!(cells[1].ends_with(".fastq.gz"));
        }
    }

    /// A presigned address ends in its signature, and nf-core refuses that, in a table and in a
    /// parameter. Other engines keep it in parameters: Ferrum stays out of the data path there.
    #[tokio::test]
    async fn a_bucket_object_gets_the_address_with_its_name_where_it_is_needed() {
        let with_name = "https://n/objects/bucket/stream/TOKEN/bucket.fastq.gz";
        let node: std::sync::Arc<dyn ferrum_core::WorkflowInputResolver> =
            std::sync::Arc::new(Node(None));
        for nextflow in [true, false] {
            let (params, files) = resolve_inputs(
                Some(&node),
                &json!({"ref": "drs://n/bucket"}),
                vec![file("s.csv", "A,drs://n/bucket\n")],
                "r",
                None,
                None,
                nextflow,
            )
            .await
            .expect("resolves");
            let given = params["ref"].as_str().unwrap();
            assert_eq!(given == with_name, nextflow, "{given}");
            assert_eq!(given.contains("X-Amz-Signature"), !nextflow, "{given}");
            assert_eq!(&files[0].data[..], format!("A,{with_name}\n").as_bytes());
        }
    }

    #[tokio::test]
    async fn a_cwl_file_gets_the_size_that_the_catalogue_knows() {
        let node: std::sync::Arc<dyn ferrum_core::WorkflowInputResolver> =
            std::sync::Arc::new(Node(None));
        let params = json!({
            "f": {"class": "File", "location": "drs://n/a", "secondaryFiles":
                [{"class": "File", "path": "drs://n/b"}]},
            "own": {"class": "File", "location": "drs://n/c", "size": 7},
            "other": {"class": "File", "location": "https://x/y"},
            "text": "drs://n/a",
        });
        let (got, _) = resolve_inputs(Some(&node), &params, vec![], "r", None, None, false)
            .await
            .expect("resolves");
        assert_eq!(got["f"]["size"], 42);
        assert_eq!(got["f"]["secondaryFiles"][0]["size"], 42);
        assert_eq!(got["own"]["size"], 7, "what the caller says stays");
        assert!(got["other"].get("size").is_none());
        assert!(got["text"].is_string());
    }

    #[test]
    fn addresses_end_where_the_table_says() {
        let found: Vec<&str> =
            uris_in_text("a;drs://h:8080/x-1.2_y|drs://h/z drs://h/é,xdrs://h/n")
                .into_iter()
                .map(|(_, u)| u)
                .collect();
        assert_eq!(found, ["drs://h:8080/x-1.2_y", "drs://h/z", "drs://h/é"]);
    }
}
