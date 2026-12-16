// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which requests the server answers.
//!
//! The server has no accounts, so it relies on being reachable only from this machine. Two
//! checks keep web pages from reaching it through the user's browser:
//!
//! - **Host.** Every request must name the server by an address it listens on: the bind
//!   address, or `localhost`, `127.0.0.1` or `[::1]`, with the port. A page on a domain that
//!   its owner points at 127.0.0.1 (DNS rebinding) sends its own domain as the host, so it is
//!   refused. A server bound to every interface also takes any IP address, because rebinding
//!   needs a domain name.
//! - **Origin.** A browser sends `Origin` with a WebSocket request, and a page on another
//!   site can open a WebSocket to localhost. So `/ws` refuses an `Origin` that isn't the
//!   server's own (`http://` and the host). A request with no `Origin` comes from a
//!   program, not a page, and is let in.
//!
//! A reverse proxy in front of the server, such as a local HTTPS proxy, sends its own host
//! name. `leadframe serve --allow-host <name>` lets that name in, on any port, with an
//! `http://` or `https://` origin. The names are the user's choice, so rebinding through
//! them needs a domain the user already trusts.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::AppState;

/// The hosts the server answers to.
#[derive(Debug, Clone)]
pub struct HostGuard {
    port: u16,
    /// Host names and addresses, lowercase, without the port.
    names: Vec<String>,
    /// Bound to every interface: any IP address is a name for it.
    any_ip: bool,
    /// Extra host names, lowercase, allowed on any port: a reverse proxy's names.
    proxied: Vec<String>,
}

impl HostGuard {
    /// The guard for a server listening on `addr`.
    pub fn new(addr: SocketAddr) -> HostGuard {
        let mut names = vec![
            "localhost".to_string(),
            Ipv4Addr::LOCALHOST.to_string(),
            format!("[{}]", Ipv6Addr::LOCALHOST),
        ];
        let own = match addr.ip() {
            IpAddr::V4(ip) => ip.to_string(),
            IpAddr::V6(ip) => format!("[{ip}]"),
        };
        if !names.contains(&own) {
            names.push(own);
        }
        HostGuard {
            port: addr.port(),
            names,
            any_ip: addr.ip().is_unspecified(),
            proxied: Vec::new(),
        }
    }

    /// The guard, also answering to `hosts` on any port.
    pub fn with_proxied_hosts(mut self, hosts: &[String]) -> HostGuard {
        self.proxied = hosts
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty())
            .collect();
        self
    }

    /// The host name in `host`, without a port: `[::1]:80` gives `[::1]`.
    fn name_of(host: &str) -> &str {
        match host.rsplit_once(':') {
            Some((name, port)) if !port.contains(']') => name,
            _ => host,
        }
    }

    /// Whether `host` names one of the proxied hosts.
    fn is_proxied(&self, host: &str) -> bool {
        let name = Self::name_of(host);
        self.proxied.iter().any(|p| p == name)
    }

    /// Whether a `Host` header names this server.
    pub fn allows_host(&self, host: &str) -> bool {
        let host = host.trim().to_ascii_lowercase();
        if self.is_proxied(&host) {
            return true;
        }
        let (name, port) = match host.rsplit_once(':') {
            // `[::1]` alone has colons inside the brackets, so a port follows `]`.
            Some((name, port)) if !port.contains(']') => (name, port.parse::<u16>().ok()),
            _ => (host.as_str(), Some(80)),
        };
        if port != Some(self.port) {
            return false;
        }
        if self.names.iter().any(|n| n == name) {
            return true;
        }
        self.any_ip
            && name
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<IpAddr>()
                .is_ok()
    }

    /// Whether a request's `Origin`, if it has one, is this server's own origin. `host` is
    /// the request's `Host`, already allowed.
    pub fn allows_origin(&self, headers: &HeaderMap, host: &str) -> bool {
        let Some(origin) = headers.get(header::ORIGIN) else {
            return true;
        };
        let Ok(origin) = origin.to_str() else {
            return false;
        };
        let origin = origin.trim().to_ascii_lowercase();
        let host = host.trim().to_ascii_lowercase();
        if self.is_proxied(&host) {
            return origin == format!("http://{host}") || origin == format!("https://{host}");
        }
        origin == format!("http://{host}")
            || (host.ends_with(":80") && origin == format!("http://{}", &host[..host.len() - 3]))
    }
}

/// The request's host: the `Host` header, or the URI's authority.
pub fn request_host(request: &Request<Body>) -> Option<String> {
    match request.headers().get(header::HOST) {
        Some(value) => value.to_str().ok().map(str::to_string),
        None => request.uri().authority().map(|a| a.as_str().to_string()),
    }
}

/// Middleware that refuses, with 403, a request whose host isn't this server.
pub async fn check_host(
    State(state): State<AppState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    match request_host(&request) {
        Some(host) if state.guard.allows_host(&host) => next.run(request).await,
        host => {
            tracing::warn!(
                "refused a request for host {:?}; if a proxy in front of the server sends it, \
                 pass --allow-host with its name",
                host.unwrap_or_default()
            );
            forbidden("this server only answers to its own address")
        }
    }
}

/// A 403 with a short reason.
pub fn forbidden(reason: &'static str) -> Response {
    (StatusCode::FORBIDDEN, reason).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(addr: &str) -> HostGuard {
        HostGuard::new(addr.parse().unwrap())
    }

    #[test]
    fn hosts() {
        let g = guard("127.0.0.1:4310");
        for ok in [
            "127.0.0.1:4310",
            "localhost:4310",
            "LOCALHOST:4310",
            "[::1]:4310",
        ] {
            assert!(g.allows_host(ok), "{ok}");
        }
        for bad in [
            "evil.example:4310",
            "127.0.0.1:4311",
            "127.0.0.1",
            "localhost",
            "192.168.1.2:4310",
            "",
            "[::1]",
        ] {
            assert!(!g.allows_host(bad), "{bad}");
        }
    }

    #[test]
    fn hosts_on_port_80_may_leave_the_port_out() {
        let g = guard("127.0.0.1:80");
        assert!(g.allows_host("localhost"));
        assert!(g.allows_host("[::1]"));
        assert!(g.allows_host("localhost:80"));
        assert!(!g.allows_host("evil.example"));
    }

    #[test]
    fn every_interface_takes_ip_addresses_but_not_names() {
        let g = guard("0.0.0.0:4310");
        assert!(g.allows_host("192.168.1.2:4310"));
        assert!(g.allows_host("[fe80::1]:4310"));
        assert!(!g.allows_host("evil.example:4310"));
        let g = guard("192.168.1.2:4310");
        assert!(g.allows_host("192.168.1.2:4310"));
        assert!(!g.allows_host("192.168.1.3:4310"));
    }

    #[test]
    fn origins() {
        let g = guard("127.0.0.1:4310");
        let with = |origin: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, origin.parse().unwrap());
            h
        };
        assert!(g.allows_origin(&HeaderMap::new(), "localhost:4310"));
        assert!(g.allows_origin(&with("http://localhost:4310"), "localhost:4310"));
        assert!(!g.allows_origin(&with("http://127.0.0.1:4310"), "localhost:4310"));
        assert!(!g.allows_origin(&with("https://localhost:4310"), "localhost:4310"));
        assert!(!g.allows_origin(&with("http://evil.example"), "localhost:4310"));
        assert!(!g.allows_origin(&with("null"), "localhost:4310"));
        let g = guard("127.0.0.1:80");
        assert!(g.allows_origin(&with("http://localhost"), "localhost:80"));
        assert!(g.allows_origin(&with("http://localhost"), "localhost"));
    }

    #[test]
    fn proxied_hosts_are_allowed_on_any_port_with_either_scheme() {
        let g = guard("127.0.0.1:4310").with_proxied_hosts(&["Leadframe.test".to_string()]);
        let with = |origin: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::ORIGIN, origin.parse().unwrap());
            h
        };
        for ok in [
            "leadframe.test",
            "leadframe.test:443",
            "LEADFRAME.TEST:8443",
        ] {
            assert!(g.allows_host(ok), "{ok}");
        }
        assert!(g.allows_host("localhost:4310"));
        assert!(!g.allows_host("evil.test"));
        assert!(!g.allows_host("leadframe.test.evil.example"));
        assert!(g.allows_origin(&with("https://leadframe.test"), "leadframe.test"));
        assert!(g.allows_origin(&with("http://leadframe.test"), "leadframe.test"));
        assert!(g.allows_origin(&with("https://leadframe.test:8443"), "leadframe.test:8443"));
        assert!(!g.allows_origin(&with("https://evil.example"), "leadframe.test"));
        assert!(!g.allows_origin(&with("https://localhost:4310"), "localhost:4310"));
    }

    #[test]
    fn no_proxied_hosts_by_default() {
        let g = guard("127.0.0.1:4310");
        assert!(!g.allows_host("leadframe.test"));
        assert!(!g.allows_host("leadframe.test:4310"));
    }
}
