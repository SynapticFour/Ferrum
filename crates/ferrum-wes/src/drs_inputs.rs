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

/// Resolve every `drs://` in `params` and give back the tree an engine can run.
///
/// `resolver` is `None` on a node with no DRS beside it (standalone `ferrum-wes`). Then a
/// `drs://` input is refused, because nothing here can open one.
pub async fn resolve_params(
    resolver: Option<&std::sync::Arc<dyn ferrum_core::WorkflowInputResolver>>,
    params: &Value,
    run_id: &str,
    auth: Option<&ferrum_core::AuthClaims>,
) -> Result<Value, Vec<UnresolvedInput>> {
    let uris = drs_uris(params);
    if uris.is_empty() {
        return Ok(params.clone());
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
    let mut failures = Vec::new();
    for uri in uris {
        if resolved.contains_key(&uri) {
            // The same object twice in one params tree is one decision and one URL.
            continue;
        }
        match resolver.resolve_drs_uri(&uri, run_id, auth).await {
            Ok(input) => {
                resolved.insert(uri, input.url);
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
    Ok(substitute(params, &resolved))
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
        let out = resolve_params(Some(&resolver), &params, "run-1", None)
            .await
            .expect("nothing to resolve");
        assert_eq!(out, params);
    }

    #[tokio::test]
    async fn without_a_resolver_a_drs_input_is_refused_and_not_passed_on() {
        // The behaviour this feature replaces: the URI reached the engine unchanged.
        let params = json!({ "input": "drs://host/obj-a" });
        let err = resolve_params(None, &params, "run-1", None)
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
                        url: "https://x/a".into(),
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
        let err = resolve_params(Some(&resolver), &params, "run-1", None)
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
