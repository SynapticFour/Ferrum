// SPDX-License-Identifier: Apache-2.0
//! F2: the pathogen route. Reading a dataset's DUO codes and refusing by them.
//!
//! A human genome is reached through a DAC: a committee decides, and the node checks the
//! grant that committee issued for that one reader. Pathogen data does not work that way.
//! Nobody can consent on an isolate's behalf, and the conditions come from the country
//! that submitted it, published as DUO codes beside the data rather than as a grant.
//!
//! So this is a second route, not a second check on the first: a dataset listed in
//! `[pathogen_access]` is decided here, by its codes, and a dataset that is not listed
//! goes through the dataset-grant route exactly as before.
//!
//! Three rules hold the whole thing together:
//!
//! 1. **A code this node cannot decide is a refusal.** Silence is not consent: if nobody
//!    has written down what a condition requires, the node must not invent that it is met.
//! 2. **An obligation is not a permission test.** DUO:0000019 (publication required) and
//!    DUO:0000029 (return to the resource) say what the reader must do afterwards. The
//!    node cannot check that, so it allows the read and records the obligation, rather
//!    than pretending either to enforce it or that it does not exist.
//! 3. **A claim the reader makes about themselves proves nothing.** A project is proved by
//!    the scope `project:<id>`, which the reader's broker issues, not by a request header.
//!
//! The codes this node decides, and nothing beyond them:
//!
//! | code | what it says | what this node does |
//! | --- | --- | --- |
//! | DUO:0000004 | no restriction | anyone may read, signed in or not |
//! | DUO:0000006 | health/medical/biomedical research | a reader with a valid token |
//! | DUO:0000025 | time limit on use | refuses after `use_until` |
//! | DUO:0000026 | user-specific restriction | `sub` has to be in `users` |
//! | DUO:0000027 | project-specific restriction | scope `project:<id>` from `projects` |
//! | DUO:0000019 | publication required | allowed, recorded as an obligation |
//! | DUO:0000029 | return to database/resource | allowed, recorded as an obligation |
//!
//! Every other code refuses and says so by name, so an operator reads "this node does not
//! decide DUO:0000011" instead of wondering why a reader got in.

use async_trait::async_trait;
use ferrum_core::{
    AccessDenied, AccessPolicy, AuthClaims, CreateRequest, PathogenAccessConfig, PathogenDataset,
    ReadRequest,
};
use ferrum_drs::repo::DrsRepo;
use std::collections::HashMap;
use std::sync::Arc;

/// What one code asked of this read, once the node has looked at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeVerdict {
    /// The condition is met.
    Allow,
    /// The condition is not met. The string is what the audit and the reader are told.
    Refuse(String),
    /// Met, and the reader carries an obligation the node cannot check.
    Obligation(&'static str),
    /// This node does not decide this code. Refuses, by rule 1.
    Undecidable,
}

fn normalized(code: &str) -> String {
    code.trim().to_ascii_uppercase()
}

/// Today, as `YYYY-MM-DD`. Split out so the time-limit rule can be tested on a fixed day.
fn today() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs / 86_400;
    // Civil date from a day number (Howard Hinnant's algorithm), so this needs no clock
    // crate and no leap-year table.
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Decide one code for one reader. `now` is `YYYY-MM-DD`.
pub fn decide_code(
    code: &str,
    dataset: &PathogenDataset,
    auth: Option<&AuthClaims>,
    now: &str,
) -> CodeVerdict {
    match normalized(code).as_str() {
        // No restriction. The pathogen Beacon and the public isolates live here.
        "DUO:0000004" => CodeVerdict::Allow,
        // Health, medical or biomedical research. The node cannot read a purpose, but it
        // can insist that somebody signed in and can be named in the audit.
        "DUO:0000006" => match auth {
            Some(_) => CodeVerdict::Allow,
            None => CodeVerdict::Refuse(
                "DUO:0000006 (health or biomedical research): this dataset is not open to \
                 anonymous readers"
                    .into(),
            ),
        },
        // A time limit on use. No date, or a date this node cannot read, refuses: a
        // condition nobody wrote down correctly must not turn into permission forever.
        "DUO:0000025" => match dataset.use_until.as_deref().map(str::trim) {
            Some(until) if until.len() == 10 && until.as_bytes()[4] == b'-' => {
                if now <= until {
                    CodeVerdict::Allow
                } else {
                    CodeVerdict::Refuse(format!(
                        "DUO:0000025 (time limit on use): this dataset could be read until \
                         {until}"
                    ))
                }
            }
            Some(bad) => CodeVerdict::Refuse(format!(
                "DUO:0000025 (time limit on use): use_until is not a YYYY-MM-DD date ({bad})"
            )),
            None => CodeVerdict::Refuse(
                "DUO:0000025 (time limit on use): no use_until is configured for this dataset"
                    .into(),
            ),
        },
        // A named set of readers.
        "DUO:0000026" => {
            let sub = auth.and_then(|a| a.sub());
            match sub {
                Some(s) if dataset.users.iter().any(|u| u == s) => CodeVerdict::Allow,
                Some(_) => CodeVerdict::Refuse(
                    "DUO:0000026 (user-specific restriction): this reader is not one of the \
                     readers this dataset names"
                        .into(),
                ),
                None => CodeVerdict::Refuse(
                    "DUO:0000026 (user-specific restriction): this dataset names its readers, \
                     so a token is required"
                        .into(),
                ),
            }
        }
        // A named set of projects. Proved by a scope the broker issued, not by a header.
        "DUO:0000027" => {
            let claims =
                match auth {
                    Some(c) => c,
                    None => return CodeVerdict::Refuse(
                        "DUO:0000027 (project-specific restriction): this dataset is bound to a \
                         project, so a token is required"
                            .into(),
                    ),
                };
            if dataset.projects.is_empty() {
                return CodeVerdict::Refuse(
                    "DUO:0000027 (project-specific restriction): no project is configured for \
                     this dataset"
                        .into(),
                );
            }
            let ok = dataset
                .projects
                .iter()
                .any(|p| claims.has_scope(&format!("project:{p}")));
            if ok {
                CodeVerdict::Allow
            } else {
                CodeVerdict::Refuse(format!(
                    "DUO:0000027 (project-specific restriction): this token carries none of the \
                     projects this dataset is bound to ({})",
                    dataset.projects.join(", ")
                ))
            }
        }
        // Obligations: real conditions, and none of them is something a node can check.
        // Allowed and recorded, which is the honest half.
        "DUO:0000019" => CodeVerdict::Obligation("DUO:0000019 (publication required)"),
        "DUO:0000029" => {
            CodeVerdict::Obligation("DUO:0000029 (return results to the database or resource)")
        }
        _ => CodeVerdict::Undecidable,
    }
}

/// What the whole dataset decided, with the codes that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetVerdict {
    pub allowed: bool,
    /// Why it was refused, or the obligations that came with the read.
    pub detail: String,
}

/// Decide a dataset: every code has to allow it, and the first refusal wins. A dataset
/// with no codes refuses -- being on this route and carrying no condition means somebody
/// forgot to write them down, and that must not read as "no conditions".
pub fn decide_dataset(
    dataset: &PathogenDataset,
    auth: Option<&AuthClaims>,
    now: &str,
) -> DatasetVerdict {
    if dataset.duo.is_empty() {
        return DatasetVerdict {
            allowed: false,
            detail: format!(
                "dataset {} is on the pathogen route but names no DUO code; a dataset without \
                 recorded conditions is refused, not opened",
                dataset.dataset_id
            ),
        };
    }
    let mut obligations: Vec<&str> = Vec::new();
    for code in &dataset.duo {
        match decide_code(code, dataset, auth, now) {
            CodeVerdict::Allow => {}
            CodeVerdict::Obligation(text) => obligations.push(text),
            CodeVerdict::Refuse(why) => {
                return DatasetVerdict {
                    allowed: false,
                    detail: why,
                }
            }
            CodeVerdict::Undecidable => {
                return DatasetVerdict {
                    allowed: false,
                    detail: format!(
                        "{} is a condition this node does not decide; it refuses rather than \
                         guess what it requires",
                        normalized(code)
                    ),
                }
            }
        }
    }
    DatasetVerdict {
        allowed: true,
        detail: if obligations.is_empty() {
            format!("pathogen route: {}", dataset.duo.join(", "))
        } else {
            format!(
                "pathogen route: {}; the reader carries {}",
                dataset.duo.join(", "),
                obligations.join(" and ")
            )
        },
    }
}

/// F2: objects of a dataset listed in `[pathogen_access]` are decided by its DUO codes.
pub struct PathogenDuoPolicy {
    repo: Arc<DrsRepo>,
    datasets: HashMap<String, PathogenDataset>,
}

impl PathogenDuoPolicy {
    pub fn new(repo: Arc<DrsRepo>, config: &PathogenAccessConfig) -> Self {
        let mut datasets = HashMap::new();
        for entry in &config.dataset {
            if entry.dataset_id.trim().is_empty() {
                tracing::warn!("pathogen_access: an entry without dataset_id is ignored");
                continue;
            }
            if entry.duo.is_empty() {
                // Kept, not dropped: decide_dataset refuses it by name, which is louder
                // than silently leaving the dataset on the grant route.
                tracing::warn!(
                    dataset_id = %entry.dataset_id,
                    "pathogen_access: no DUO code recorded; reads of this dataset are refused"
                );
            }
            datasets.insert(entry.dataset_id.trim().to_owned(), entry.clone());
        }
        Self { repo, datasets }
    }

    pub fn is_empty(&self) -> bool {
        self.datasets.is_empty()
    }

    /// The datasets this route answers for, so the dataset-grant policy can step aside.
    pub fn dataset_ids(&self) -> impl Iterator<Item = String> + '_ {
        self.datasets.keys().cloned()
    }
}

#[async_trait]
impl AccessPolicy for PathogenDuoPolicy {
    async fn check_read(&self, req: &ReadRequest<'_>) -> Result<(), AccessDenied> {
        if self.datasets.is_empty() {
            return Ok(());
        }
        let dataset_id = self
            .repo
            .get_dataset_id(req.object_id)
            .await
            .map_err(|e| AccessDenied::internal(anyhow::anyhow!("{e}")))?;
        let dataset_id = match dataset_id {
            Some(id) => id,
            // Not bound to a dataset: not on this route. The other policies decide.
            None => return Ok(()),
        };
        let entry = match self.datasets.get(dataset_id.trim()) {
            Some(entry) => entry,
            // A dataset that is not listed goes through the dataset-grant route, as before.
            None => return Ok(()),
        };
        // An admin still passes, as everywhere else: this is an access rule, not a seal.
        if req.auth.is_some_and(|a| a.is_admin()) {
            return Ok(());
        }
        let verdict = decide_dataset(entry, req.auth, &today());
        if verdict.allowed {
            tracing::info!(
                object_id = %req.object_id,
                dataset_id = %dataset_id,
                detail = %verdict.detail,
                "pathogen route: read allowed"
            );
            return Ok(());
        }
        tracing::info!(
            object_id = %req.object_id,
            dataset_id = %dataset_id,
            detail = %verdict.detail,
            "pathogen route: read refused"
        );
        Err(match req.auth {
            Some(claims) => AccessDenied::forbidden_for(claims, verdict.detail),
            None => AccessDenied::MissingBearer(verdict.detail),
        })
    }

    async fn check_create(&self, _req: &CreateRequest<'_>) -> Result<(), AccessDenied> {
        // Who may write is not what DUO describes. Ingest rules decide that.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(sub: &str, scope: Option<&str>) -> AuthClaims {
        AuthClaims::Jwt {
            sub: sub.into(),
            iss: None,
            exp: 0,
            jti: None,
            scope: scope.map(str::to_owned),
            raw_token: None,
        }
    }

    fn dataset(duo: &[&str]) -> PathogenDataset {
        PathogenDataset {
            dataset_id: "typhi-ng-2023".into(),
            duo: duo.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn open_data_is_open_to_anyone() {
        let d = dataset(&["DUO:0000004"]);
        assert!(decide_dataset(&d, None, "2026-12-23").allowed);
    }

    #[test]
    fn lower_case_codes_are_the_same_codes() {
        let d = dataset(&["duo:0000004"]);
        assert!(decide_dataset(&d, None, "2026-12-23").allowed);
    }

    #[test]
    fn biomedical_research_needs_a_reader_who_signed_in() {
        let d = dataset(&["DUO:0000006"]);
        assert!(!decide_dataset(&d, None, "2026-12-23").allowed);
        assert!(decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23").allowed);
    }

    #[test]
    fn a_time_limit_ends() {
        let mut d = dataset(&["DUO:0000025"]);
        d.use_until = Some("2026-12-31".into());
        assert!(decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23").allowed);
        let late = decide_dataset(&d, Some(&jwt("ada", None)), "2027-01-01");
        assert!(!late.allowed);
        assert!(late.detail.contains("2026-12-31"), "{}", late.detail);
    }

    #[test]
    fn a_time_limit_without_a_date_refuses() {
        let d = dataset(&["DUO:0000025"]);
        assert!(!decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23").allowed);
        let mut bad = dataset(&["DUO:0000025"]);
        bad.use_until = Some("soon".into());
        assert!(!decide_dataset(&bad, Some(&jwt("ada", None)), "2026-12-23").allowed);
    }

    #[test]
    fn a_named_reader_gets_in_and_others_do_not() {
        let mut d = dataset(&["DUO:0000026"]);
        d.users = vec!["ada".into()];
        assert!(decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23").allowed);
        assert!(!decide_dataset(&d, Some(&jwt("eve", None)), "2026-12-23").allowed);
        assert!(!decide_dataset(&d, None, "2026-12-23").allowed);
    }

    #[test]
    fn a_project_is_proved_by_a_scope_the_broker_issued() {
        let mut d = dataset(&["DUO:0000027"]);
        d.projects = vec!["agari-amr-2026".into()];
        let inside = jwt("ada", Some("openid project:agari-amr-2026"));
        assert!(decide_dataset(&d, Some(&inside), "2026-12-23").allowed);
        // The same reader without the scope: the project is not theirs to assert.
        let outside = jwt("ada", Some("openid"));
        assert!(!decide_dataset(&d, Some(&outside), "2026-12-23").allowed);
        // A scope that merely contains the name is not the project scope.
        let near = jwt("ada", Some("project:agari-amr-2026-draft"));
        assert!(!decide_dataset(&d, Some(&near), "2026-12-23").allowed);
    }

    #[test]
    fn a_project_restriction_without_a_project_refuses() {
        let d = dataset(&["DUO:0000027"]);
        assert!(!decide_dataset(&d, Some(&jwt("ada", Some("project:x"))), "2026-12-23").allowed);
    }

    #[test]
    fn obligations_allow_the_read_and_are_recorded() {
        let d = dataset(&["DUO:0000004", "DUO:0000029", "DUO:0000019"]);
        let verdict = decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23");
        assert!(verdict.allowed);
        assert!(verdict.detail.contains("DUO:0000029"), "{}", verdict.detail);
        assert!(verdict.detail.contains("DUO:0000019"), "{}", verdict.detail);
    }

    #[test]
    fn a_code_this_node_does_not_decide_is_a_refusal() {
        // DUO:0000011 forbids population-origins research: a condition on what the reader
        // may do with the data, which no node can check. It must not read as permission.
        let d = dataset(&["DUO:0000004", "DUO:0000011"]);
        let verdict = decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23");
        assert!(!verdict.allowed);
        assert!(verdict.detail.contains("DUO:0000011"), "{}", verdict.detail);
    }

    #[test]
    fn a_dataset_without_codes_is_refused_not_opened() {
        let d = dataset(&[]);
        let verdict = decide_dataset(&d, Some(&jwt("ada", None)), "2026-12-23");
        assert!(!verdict.allowed);
        assert!(verdict.detail.contains("no DUO code"), "{}", verdict.detail);
    }

    #[test]
    fn the_strictest_code_decides() {
        // Open plus a named-reader restriction: the restriction wins, both ways round.
        let mut d = dataset(&["DUO:0000004", "DUO:0000026"]);
        d.users = vec!["ada".into()];
        assert!(!decide_dataset(&d, Some(&jwt("eve", None)), "2026-12-23").allowed);
        let mut other = dataset(&["DUO:0000026", "DUO:0000004"]);
        other.users = vec!["ada".into()];
        assert!(!decide_dataset(&other, Some(&jwt("eve", None)), "2026-12-23").allowed);
    }

    #[test]
    fn todays_date_is_a_date() {
        let d = today();
        assert_eq!(d.len(), 10, "{d}");
        assert_eq!(&d[4..5], "-");
        assert!(d.starts_with("20"), "{d}");
    }
}
