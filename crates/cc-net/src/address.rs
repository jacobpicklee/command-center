//! Taking a web address apart, and refusing those we must not or cannot call.

use crate::{Error, Result};
use std::net::IpAddr;

#[derive(Debug, PartialEq, Eq)]
pub struct Address {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    /// With the query, without the fragment. Starts with a slash.
    pub path: String,
}

impl Address {
    /// The errors never repeat the address, as it can hold a token.
    pub fn parse(url: &str) -> Result<Address> {
        let bad = || refused("this is not a web address");
        let (scheme, rest) = url.split_once("://").ok_or_else(bad)?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "https" => true,
            "http" => false,
            _ => return Err(refused("only https addresses are allowed")),
        };
        // Programs disagree on what a backslash or a control character means in an address.
        if rest.chars().any(|c| c.is_control() || c == '\\') {
            return Err(bad());
        }
        let (authority, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        if authority.contains('@') {
            return Err(refused("an address with a name or password in it is not allowed"));
        }
        let (host, port) = split_port(authority).ok_or_else(bad)?;
        let port = match port {
            None if secure => 443,
            None => 80,
            Some(port) => port.parse().ok().filter(|&p| p != 0).ok_or_else(bad)?,
        };
        if !secure && !is_this_pc(host) {
            return Err(refused("only https addresses are allowed"));
        }
        let path = path.split('#').next().unwrap_or_default();
        let slash = if path.starts_with('/') { "" } else { "/" };
        Ok(Address { secure, host: host.into(), port, path: format!("{slash}{path}") })
    }
}

fn refused(why: &str) -> Error {
    Error::Offline(why.into())
}

/// Host and port. An IPv6 host keeps its brackets. `None` if the host has characters that no host has.
fn split_port(authority: &str) -> Option<(&str, Option<&str>)> {
    let (host, rest) = if authority.starts_with('[') {
        let (host, rest) = authority.split_at(authority.find(']')? + 1);
        matches!(ip(host), Some(IpAddr::V6(_))).then_some(())?;
        (host, rest)
    } else {
        let (host, rest) = authority.split_at(authority.find(':').unwrap_or(authority.len()));
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        (!host.is_empty() && host.chars().all(fine)).then_some(())?;
        (host, rest)
    };
    match rest.strip_prefix(':') {
        Some(port) => Some((host, port.bytes().all(|b| b.is_ascii_digit()).then_some(Some(port))?)),
        None => rest.is_empty().then_some((host, None)),
    }
}

fn ip(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

fn is_this_pc(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || ip(host).is_some_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(url: &str) -> (bool, String, u16, String) {
        let a = Address::parse(url).unwrap();
        (a.secure, a.host, a.port, a.path)
    }

    #[test]
    fn taken_apart() {
        assert_eq!(parts("https://example.com"), (true, "example.com".into(), 443, "/".into()));
        assert_eq!(parts("HTTPS://example.com:8443/a/b?c=d#e"), (true, "example.com".into(), 8443, "/a/b?c=d".into()));
        assert_eq!(parts("https://example.com?q=a@b"), (true, "example.com".into(), 443, "/?q=a@b".into()));
        assert_eq!(parts("https://example.com#x/y"), (true, "example.com".into(), 443, "/".into()));
        assert_eq!(parts("https://[2001:db8::1]:4/"), (true, "[2001:db8::1]".into(), 4, "/".into()));
        assert_eq!(parts("http://127.0.0.1:81/x"), (false, "127.0.0.1".into(), 81, "/x".into()));
        assert_eq!(parts("http://[::1]/"), (false, "[::1]".into(), 80, "/".into()));
        assert_eq!(parts("http://LocalHost/"), (false, "LocalHost".into(), 80, "/".into()));
    }

    #[test]
    fn plain_http_stays_on_this_pc() {
        for url in [
            "http://example.com/",
            "http://localhost.example.com/",
            "http://127.0.0.1.example.com/",
            "http://192.168.0.1/",
            "http://0.0.0.0/",
            "http://[2001:db8::1]/",
        ] {
            assert_eq!(Address::parse(url), Err(refused("only https addresses are allowed")), "{url}");
        }
    }

    #[test]
    fn refused_without_repeating_them() {
        for url in [
            "",
            "secret",
            "secret.example.com/",
            "ftp://secret/",
            "file:///C:/secret",
            "https://",
            "https:///secret",
            "https://secret:word@example.com/",
            "https://secret@example.com/",
            "http://127.0.0.1@secret.com/",
            "http://secret.com\\@127.0.0.1/",
            "https://example.com:secret/",
            "https://example.com:0/secret",
            "https://example.com:70000/secret",
            "https://example.com:+443/secret",
            "https://[secret]/",
            "https://[::1]secret/",
            "https://[::1/secret",
            "https://exa mple.com/secret",
            "https://exämple.com/secret",
            "https://example.com/\r\nsecret: 1",
        ] {
            let error = Address::parse(url).unwrap_err();
            assert!(!format!("{error} {error:?}").contains("secret"), "{url}");
        }
    }
}
