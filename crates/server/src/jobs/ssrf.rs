//! Runtime SSRF guard for webhook delivery.
//!
//! [`kernel::validation::rules::http_url`] only checks the scheme; it cannot know
//! where a hostname resolves. This module does the part that requires a
//! live DNS lookup (or an IP literal to classify directly) and rejects
//! anything that resolves inside the trusted network. Callers must pin the
//! outgoing connection to the returned [`SocketAddr`]s so DNS cannot
//! rebind between this check and connect.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

/// True if `ip` is not publicly routable and must never be dialed by the
/// webhook worker: loopback, private/CGNAT, link-local (including the
/// `169.254.169.254` cloud metadata address), unspecified, broadcast,
/// documentation, or the IPv6 equivalents.
pub(crate) fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4),
        IpAddr::V6(v6) => is_blocked_ipv6(v6),
    }
}

const fn is_blocked_ipv4(v4: Ipv4Addr) -> bool {
    if v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_documentation()
    {
        return true;
    }
    // 100.64.0.0/10, the shared/CGNAT range: not covered by `is_private()`.
    let octets = v4.octets();
    octets[0] == 100 && (octets[1] & 0xC0) == 0x40
}

fn is_blocked_ipv6(v6: Ipv6Addr) -> bool {
    if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
        return true;
    }
    // An IPv4-mapped/compatible address is only as safe as the v4 address it carries.
    if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
        return is_blocked_ipv4(v4);
    }
    let seg0 = v6.segments()[0];
    let unique_local = seg0 & 0xfe00 == 0xfc00; // fc00::/7
    let link_local = seg0 & 0xffc0 == 0xfe80; // fe80::/10
    unique_local || link_local
}

/// Why a webhook URL was refused. Messages stay limited to the host/IP
/// already present in the URL — nothing about the guard's internals leaks.
#[derive(Debug)]
pub(crate) enum SsrfError {
    UnsupportedScheme,
    MissingHost,
    Unresolvable,
    BlockedAddress(IpAddr),
}

impl fmt::Display for SsrfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedScheme => write!(f, "url scheme must be http or https"),
            Self::MissingHost => write!(f, "url has no host"),
            Self::Unresolvable => write!(f, "host could not be resolved"),
            Self::BlockedAddress(ip) => {
                write!(f, "resolved address {ip} is not publicly routable")
            }
        }
    }
}

impl std::error::Error for SsrfError {}

/// Resolve `raw` and reject it unless every resolved address is publicly
/// routable. Returns those vetted [`SocketAddr`]s so the caller can pin
/// the socket (`ClientBuilder::resolve`) instead of asking DNS again.
/// Called immediately before dispatch, not just at config time, since DNS
/// answers can change between when a webhook was saved and now.
pub(crate) async fn assert_public_url(raw: &str) -> Result<Vec<SocketAddr>, SsrfError> {
    assert_url_allowed(raw, allow_internal_targets()).await
}

/// Whether the operator opted into webhook targets inside their own network
/// (`CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS`). Off by default: this guard is
/// what stops a stored URL reaching the cloud metadata endpoint or a service
/// that only trusts traffic originating from this app.
pub(crate) fn allow_internal_targets() -> bool {
    std::env::var("CHARTER_WEBHOOK_ALLOW_INTERNAL_TARGETS").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

/// [`assert_public_url`] with the opt-in passed explicitly, so the strict
/// policy stays under test regardless of the ambient environment.
///
/// Always returns the resolved addresses (literals included) so delivery
/// can pin to them. The opt-in only skips the public-routability check.
async fn assert_url_allowed(raw: &str, allow_internal: bool) -> Result<Vec<SocketAddr>, SsrfError> {
    let url = url::Url::parse(raw).map_err(|_| SsrfError::MissingHost)?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(SsrfError::UnsupportedScheme);
    }

    let port = url
        .port_or_known_default()
        .ok_or(SsrfError::UnsupportedScheme)?;

    // Use the typed host, not `host_str()`: the latter keeps the brackets on
    // an IPv6 literal (`[::1]`), which then fails to parse as an `IpAddr` and
    // would slip past the literal check into a DNS lookup.
    let domain = match url.host() {
        None | Some(url::Host::Domain("")) => return Err(SsrfError::MissingHost),
        Some(url::Host::Ipv4(v4)) => {
            return vetted_literal(IpAddr::V4(v4), port, allow_internal);
        }
        Some(url::Host::Ipv6(v6)) => {
            return vetted_literal(IpAddr::V6(v6), port, allow_internal);
        }
        Some(url::Host::Domain(d)) => d.to_owned(),
    };

    let resolved: Vec<SocketAddr> = tokio::net::lookup_host((domain.as_str(), port))
        .await
        .map_err(|_| SsrfError::Unresolvable)?
        .collect();
    if resolved.is_empty() {
        return Err(SsrfError::Unresolvable);
    }
    for addr in &resolved {
        check_ip(addr.ip(), allow_internal)?;
    }
    Ok(resolved)
}

fn vetted_literal(
    ip: IpAddr,
    port: u16,
    allow_internal: bool,
) -> Result<Vec<SocketAddr>, SsrfError> {
    check_ip(ip, allow_internal)?;
    Ok(vec![SocketAddr::new(ip, port)])
}

/// Addresses the operator opt-in may reach: loopback and the RFC1918/ULA
/// private ranges, and nothing else.
///
/// Link-local is deliberately left out. `169.254.169.254` (and its IPv6 and
/// IPv4-mapped spellings) is the cloud metadata service, which hands out
/// instance credentials to anything that asks — an operator wanting a webhook to
/// reach their own internal service is not asking for that.
fn is_opt_in_permitted(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
        IpAddr::V6(v6) => {
            // Ahead of the v4 conversion, which reads `::1` as the
            // IPv4-compatible `0.0.0.1` rather than as loopback.
            if v6.is_loopback() {
                return true;
            }
            if let Some(v4) = v6.to_ipv4_mapped().or_else(|| v6.to_ipv4()) {
                return v4.is_loopback() || v4.is_private();
            }
            // fc00::/7, the IPv6 private range.
            v6.segments()[0] & 0xfe00 == 0xfc00
        }
    }
}

/// Classify a single resolved/literal address for [`assert_public_url`].
fn check_ip(ip: IpAddr, allow_internal: bool) -> Result<(), SsrfError> {
    if !is_blocked_ip(ip) {
        return Ok(());
    }
    if allow_internal && is_opt_in_permitted(ip) {
        return Ok(());
    }
    Err(SsrfError::BlockedAddress(ip))
}

/// Synchronous, no-DNS check used at create/update time for fast feedback:
/// true only if the host is an IP literal that [`is_blocked_ip`], or is
/// `localhost`/`*.localhost`. Deliberately narrow — a hostname that merely
/// *might* resolve internally is left to [`assert_public_url`] at delivery
/// time, so a legitimate external host that's momentarily unresolvable
/// isn't rejected here.
pub(crate) fn is_obviously_internal_host(raw: &str) -> bool {
    !allow_internal_targets() && is_internal_host(raw)
}

/// The environment-independent half of [`is_obviously_internal_host`].
fn is_internal_host(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    match url.host() {
        Some(url::Host::Ipv4(v4)) => is_blocked_ip(IpAddr::V4(v4)),
        Some(url::Host::Ipv6(v6)) => is_blocked_ip(IpAddr::V6(v6)),
        Some(url::Host::Domain(d)) => {
            let lower = d.to_ascii_lowercase();
            lower == "localhost" || lower.ends_with(".localhost")
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::{SsrfError, assert_url_allowed, is_blocked_ip, is_internal_host};

    /// The strict policy — what runs unless an operator opts in. Passing the
    /// flag explicitly keeps these assertions independent of process env.
    async fn assert_public_url(url: &str) -> Result<Vec<SocketAddr>, SsrfError> {
        assert_url_allowed(url, false).await
    }

    fn is_obviously_internal_host(url: &str) -> bool {
        is_internal_host(url)
    }

    fn ip(s: &str) -> std::net::IpAddr {
        s.parse().expect("valid ip literal")
    }

    #[test]
    fn blocks_loopback_private_link_local_and_special_ranges() {
        for blocked in [
            "127.0.0.1",
            "10.0.0.1",
            "192.168.1.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.100.0.1",
            "0.0.0.0",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                is_blocked_ip(ip(blocked)),
                "expected {blocked} to be blocked"
            );
        }
    }

    #[test]
    fn allows_public_addresses() {
        for public in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(
                !is_blocked_ip(ip(public)),
                "expected {public} to be allowed"
            );
        }
    }

    #[tokio::test]
    async fn assert_public_url_rejects_blocked_ip_literals() {
        for url in [
            "http://127.0.0.1/",
            "http://10.0.0.1/",
            "http://192.168.1.1/",
            "https://172.16.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.100.0.1/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            let err = assert_public_url(url).await.expect_err("must be blocked");
            assert!(matches!(err, SsrfError::BlockedAddress(_)), "{url}: {err}");
        }
    }

    #[tokio::test]
    async fn assert_public_url_allows_public_ip_literals() {
        for url in [
            "http://8.8.8.8/",
            "https://1.1.1.1/",
            "http://[2606:4700:4700::1111]/",
        ] {
            assert_public_url(url).await.expect("must be allowed");
        }
    }

    #[tokio::test]
    async fn assert_url_allowed_returns_socket_addr_for_public_ip_literal() {
        let addrs = assert_url_allowed("http://8.8.8.8/", false)
            .await
            .expect("must be allowed");
        assert_eq!(addrs.len(), 1);
        assert_eq!(addrs[0].ip(), ip("8.8.8.8"));
        assert_eq!(addrs[0].port(), 80);
    }

    #[tokio::test]
    async fn assert_url_allowed_errors_on_blocked_ip_literals() {
        let err = assert_url_allowed("http://127.0.0.1/", false)
            .await
            .expect_err("must be blocked");
        assert!(matches!(err, SsrfError::BlockedAddress(_)), "{err}");
    }

    #[tokio::test]
    async fn assert_public_url_rejects_non_http_schemes() {
        for url in ["ftp://example.com/", "file:///etc/passwd"] {
            let err = assert_public_url(url).await.expect_err("must be rejected");
            assert!(matches!(err, SsrfError::UnsupportedScheme), "{url}: {err}");
        }
    }

    #[tokio::test]
    async fn assert_public_url_rejects_missing_host() {
        let err = assert_public_url("http://")
            .await
            .expect_err("must be rejected");
        assert!(matches!(err, SsrfError::MissingHost), "{err}");
    }

    #[test]
    fn is_obviously_internal_host_catches_localhost_and_ip_literals() {
        assert!(is_obviously_internal_host("http://localhost:8080"));
        assert!(is_obviously_internal_host("http://foo.localhost/"));
        assert!(is_obviously_internal_host("http://127.0.0.1/"));
    }

    #[test]
    fn is_obviously_internal_host_allows_public_hostnames() {
        assert!(!is_obviously_internal_host("https://example.com/"));
    }

    /// The operator opt-in is the only thing that lets a webhook reach the
    /// private network; without it these are the addresses that matter most.
    #[tokio::test]
    async fn the_opt_in_allows_loopback_and_private_targets_the_strict_policy_blocks() {
        for url in [
            "http://127.0.0.1/",
            "http://10.0.0.1/",
            "http://192.168.1.1/",
            "https://172.16.0.1/",
            "http://[::1]/",
            "http://[fc00::1]/",
            "http://[::ffff:10.0.0.1]/",
        ] {
            assert_url_allowed(url, false)
                .await
                .expect_err("strict policy must block");
            assert_url_allowed(url, true)
                .await
                .expect("the opt-in must allow");
        }
    }

    /// Wanting a webhook to reach an internal service is not the same as wanting
    /// it to read the instance's cloud credentials, so link-local stays blocked
    /// with the opt-in on — in every spelling.
    #[tokio::test]
    async fn the_opt_in_never_reaches_link_local_or_metadata_addresses() {
        for url in [
            "http://169.254.169.254/latest/meta-data/",
            "http://169.254.0.1/",
            "http://[fe80::1]/",
            "http://[::ffff:169.254.169.254]/",
        ] {
            for opt_in in [false, true] {
                let err = assert_url_allowed(url, opt_in)
                    .await
                    .expect_err("link-local must be blocked either way");
                assert!(matches!(err, SsrfError::BlockedAddress(_)), "{url}: {err}");
            }
        }
    }

    /// Nor does the opt-in open the other ranges that are not somebody's private
    /// network: CGNAT, the unspecified address, broadcast, documentation.
    #[tokio::test]
    async fn the_opt_in_does_not_open_the_remaining_special_ranges() {
        for url in [
            "http://100.100.0.1/",
            "http://0.0.0.0/",
            "http://255.255.255.255/",
            "http://192.0.2.1/",
        ] {
            let err = assert_url_allowed(url, true)
                .await
                .expect_err("the opt-in is for private networks only");
            assert!(matches!(err, SsrfError::BlockedAddress(_)), "{url}: {err}");
        }
    }

    /// The opt-in relaxes which addresses are reachable, never which schemes.
    #[tokio::test]
    async fn the_opt_in_does_not_permit_non_http_schemes() {
        let err = assert_url_allowed("file:///etc/passwd", true)
            .await
            .expect_err("scheme check is not part of the opt-in");
        assert!(matches!(err, SsrfError::UnsupportedScheme), "{err}");
    }
}
