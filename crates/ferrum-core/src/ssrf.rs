// SPDX-License-Identifier: Apache-2.0
//! A10: SSRF protection — SafeHttpClient and URL validation.

use crate::error::{FerrumError, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Client;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;
use url::{Host, Url};

/// Blocked hostnames (metadata, internal).
const BLOCKED_HOSTS: &[&str] = &[
    "169.254.169.254",
    "metadata.google.internal",
    "metadata",
    "localhost",
    "127.0.0.1",
    "::1",
];

/// Policy for SSRF checks.
#[derive(Clone)]
pub struct SsrfPolicy {
    pub allow_private_networks: bool,
    pub allowed_schemes: Vec<String>,
    pub blocked_hosts: Vec<String>,
}

impl Default for SsrfPolicy {
    fn default() -> Self {
        Self {
            allow_private_networks: false,
            allowed_schemes: vec!["https".to_string()],
            blocked_hosts: BLOCKED_HOSTS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

fn is_private_v4(v4: &Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_broadcast()
        || v4.is_multicast()
        // "this network", shared address space (provider networks, some clouds' metadata
        // service), protocol assignments, benchmarking, reserved.
        || a == 0
        || (a == 100 && (b & 0xc0) == 64)
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (b & 0xfe) == 18)
        || a >= 240
}

/// True if the address is not on the public internet: private, loopback, link-local,
/// unique local, multicast or reserved, also when written inside an IPv6 address.
pub fn is_private_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_private_v4(v4),
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            let unique_local = (segs[0] & 0xfe00) == 0xfc00;
            let link_local = (segs[0] & 0xffc0) == 0xfe80;
            let multicast = (segs[0] & 0xff00) == 0xff00;
            // NAT64: the last 32 bits are an IPv4 address.
            let nat64 = segs[..6] == [0x64, 0xff9b, 0, 0, 0, 0];
            let [.., a, b, c, d] = v6.octets();
            v6.is_loopback()
                || v6.is_unspecified()
                || unique_local
                || link_local
                || multicast
                || (nat64 && is_private_v4(&Ipv4Addr::new(a, b, c, d)))
                || v6.to_ipv4().is_some_and(|v4| is_private_v4(&v4))
        }
    }
}

/// Validate URL against SSRF policy (no network call). Use before storing or fetching.
pub fn validate_url_ssrf(url: &str, policy: &SsrfPolicy) -> Result<()> {
    let parsed =
        Url::parse(url).map_err(|_| FerrumError::ValidationError("invalid URL".to_string()))?;
    let scheme = parsed.scheme().to_lowercase();
    if !policy
        .allowed_schemes
        .iter()
        .any(|s| s.to_lowercase() == scheme)
    {
        return Err(FerrumError::SsrfBlocked("scheme not allowed".to_string()));
    }
    check_host(&parsed, policy)
}

fn check_host(url: &Url, policy: &SsrfPolicy) -> Result<()> {
    let ip: IpAddr = match url.host() {
        None => return Err(FerrumError::ValidationError("URL has no host".to_string())),
        Some(Host::Domain(name)) => {
            // `localhost.` is `localhost`.
            let name = name.trim_end_matches('.').to_lowercase();
            let blocked = |host: &String| name == *host || name.ends_with(&format!(".{host}"));
            if name.is_empty() || policy.blocked_hosts.iter().any(blocked) {
                return Err(FerrumError::SsrfBlocked("blocked host".to_string()));
            }
            return Ok(());
        }
        Some(Host::Ipv4(ip)) => ip.into(),
        Some(Host::Ipv6(ip)) => ip.into(),
    };
    if policy.blocked_hosts.contains(&ip.to_string()) {
        return Err(FerrumError::SsrfBlocked("blocked host".to_string()));
    }
    if !policy.allow_private_networks && is_private_ip(&ip) {
        return Err(FerrumError::SsrfBlocked(
            "private network not allowed".to_string(),
        ));
    }
    Ok(())
}

/// SSRF check plus DNS resolution so names that map to private IPs are blocked.
pub async fn validate_url_ssrf_resolved(url: &str, policy: &SsrfPolicy) -> Result<()> {
    validate_url_ssrf(url, policy)?;
    let parsed =
        Url::parse(url).map_err(|_| FerrumError::ValidationError("invalid URL".to_string()))?;
    let Some(Host::Domain(host)) = parsed.host() else {
        return Ok(());
    };
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs = tokio::net::lookup_host((host, port))
        .await
        .map_err(|_| FerrumError::SsrfBlocked("DNS resolution failed".to_string()))?;
    for addr in addrs {
        if !policy.allow_private_networks && is_private_ip(&addr.ip()) {
            return Err(FerrumError::SsrfBlocked(
                "hostname resolved to a private network".to_string(),
            ));
        }
    }
    Ok(())
}

/// Like [`validate_url_ssrf_resolved`], for an address that another program will fetch. A name
/// that this node cannot look up passes: behind a proxy only the proxy may know it, and the
/// other program then fails on its own.
pub async fn validate_url_ssrf_for_handover(url: &str, policy: &SsrfPolicy) -> Result<()> {
    validate_url_ssrf(url, policy)?;
    let parsed =
        Url::parse(url).map_err(|_| FerrumError::ValidationError("invalid URL".to_string()))?;
    if let Some(Host::Domain(host)) = parsed.host() {
        let port = parsed.port_or_known_default().unwrap_or(443);
        if let Err(e) = tokio::net::lookup_host((host, port)).await {
            tracing::warn!(host, error = %e, "cannot look up the host of a registered address");
            return Ok(());
        }
    }
    validate_url_ssrf_resolved(url, policy).await
}

/// Looks names up and keeps only addresses the policy allows. The check happens at the
/// lookup the connection uses, so a name cannot answer differently between check and use.
struct PolicyResolver(Arc<SsrfPolicy>);

impl Resolve for PolicyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.0.clone();
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let allowed: Vec<_> = found
                .filter(|addr| policy.allow_private_networks || !is_private_ip(&addr.ip()))
                .collect();
            if allowed.is_empty() {
                return Err("the name leads to no allowed address".into());
            }
            Ok(Box::new(allowed.into_iter()) as Addrs)
        })
    }
}

/// HTTP client for addresses that somebody else wrote down. Checks the address, every
/// redirect, and the addresses behind a name.
pub struct SafeHttpClient {
    inner: Client,
    policy: Arc<SsrfPolicy>,
}

impl SafeHttpClient {
    pub fn new(policy: SsrfPolicy, timeout: Duration) -> Result<Self> {
        let policy = Arc::new(policy);
        let for_redirects = policy.clone();
        let inner = Client::builder()
            .timeout(timeout)
            .dns_resolver(Arc::new(PolicyResolver(policy.clone())))
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() > 5 {
                    return attempt.error("too many redirects");
                }
                match validate_url_ssrf(attempt.url().as_str(), &for_redirects) {
                    Ok(()) => attempt.follow(),
                    Err(e) => attempt.error(e.to_string()),
                }
            }))
            .build()
            .map_err(|e| FerrumError::Internal(e.into()))?;
        Ok(Self { inner, policy })
    }

    pub async fn get(&self, url: &str) -> Result<reqwest::Response> {
        validate_url_ssrf(url, &self.policy)?;
        self.inner
            .get(url)
            .send()
            .await
            .map_err(|e| FerrumError::Internal(e.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    #[tokio::test]
    async fn handover_refuses_a_name_that_leads_inside_and_passes_an_unknown_one() {
        let policy = SsrfPolicy::default();
        // Linux names ::1 so in /etc/hosts; the text of the address does not give it away.
        let inside = "https://ip6-localhost/x";
        if tokio::net::lookup_host(("ip6-localhost", 443))
            .await
            .is_ok()
        {
            assert!(validate_url_ssrf(inside, &policy).is_ok());
            assert!(validate_url_ssrf_for_handover(inside, &policy)
                .await
                .is_err());
        }
        assert!(
            validate_url_ssrf_for_handover("https://nobody.invalid/x", &policy)
                .await
                .is_ok()
        );
        assert!(
            validate_url_ssrf_for_handover("https://127.0.0.1/x", &policy)
                .await
                .is_err()
        );
    }

    fn refused(url: &str) -> bool {
        let policy = SsrfPolicy {
            allowed_schemes: vec!["https".into(), "http".into()],
            ..Default::default()
        };
        validate_url_ssrf(url, &policy).is_err()
    }

    #[test]
    fn every_way_to_write_an_inside_address_is_refused() {
        for url in [
            "http://127.0.0.1/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://0.0.0.0/",
            "http://localhost./",
            "http://LOCALHOST/",
            "http://a.localhost/",
            "http://[::1]/",
            "http://[::ffff:10.0.0.1]/",
            "http://[::ffff:a9fe:a9fe]/",
            "http://[64:ff9b::10.0.0.1]/",
            "http://169.254.169.254/latest/",
            "http://100.100.100.200/",
            "http://metadata.google.internal./",
            "http://user@10.0.0.1/",
            "file:///etc/passwd",
        ] {
            assert!(refused(url), "{url}");
        }
        for url in [
            "https://example.org/w.cwl",
            "http://8.8.8.8/",
            "https://[2001:4860:4860::8888]/",
        ] {
            assert!(!refused(url), "{url}");
        }
    }

    #[tokio::test]
    async fn a_name_that_leads_inside_is_refused_at_the_connection() {
        let policy = SsrfPolicy {
            allowed_schemes: vec!["http".into()],
            blocked_hosts: vec![],
            ..Default::default()
        };
        let client = SafeHttpClient::new(policy, Duration::from_secs(5)).unwrap();
        let error = client.get("http://localhost:1/").await.unwrap_err();
        assert!(
            format!("{error:?}").contains("no allowed address"),
            "{error:?}"
        );
    }

    #[test]
    fn ipv6_ula_and_link_local_are_private() {
        assert!(is_private_ip(&"fc00::1".parse::<IpAddr>().unwrap()));
        assert!(is_private_ip(
            &"fd12:3456:789a::1".parse::<IpAddr>().unwrap()
        ));
        assert!(is_private_ip(&"fe80::1".parse::<IpAddr>().unwrap()));
        assert!(is_private_ip(&"ff02::1".parse::<IpAddr>().unwrap()));
        assert!(!is_private_ip(
            &"2001:4860:4860::8888".parse::<IpAddr>().unwrap()
        ));
    }

    #[test]
    fn ipv4_mapped_loopback_is_private() {
        assert!(is_private_ip(
            &"::ffff:127.0.0.1".parse::<IpAddr>().unwrap()
        ));
        assert!(is_private_ip(&"::ffff:10.0.0.1".parse::<IpAddr>().unwrap()));
    }
}
