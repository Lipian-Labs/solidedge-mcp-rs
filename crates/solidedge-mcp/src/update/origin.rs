// SPDX-License-Identifier: MIT OR Apache-2.0
//! Where a URL points (scheme, host, port), and the hosts a download may come from.
//!
//! Only the parts this module needs are read: `scheme://host[:port]` and the rest as the path.
//! A URL with user information (`@`), an IPv6 literal, white space or a control character is
//! refused rather than interpreted.

use std::fmt;

/// The hosts the release assets are served from: the download link on `github.com` and the two
/// hosts it redirects to. Every hop of a download must be `https://` on one of them (or on the
/// origin of the `SE_MCP_UPDATE_FEED` override, see [`AllowList`]).
pub const ASSET_HOSTS: [&str; 3] =
    ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];

/// The hosts a feed override may reach over plain `http://`: a test stand-in on this machine.
pub const LOOPBACK_HOSTS: [&str; 2] = ["127.0.0.1", "localhost"];

/// The default port of `https://`.
const HTTPS_PORT: u16 = 443;
/// The default port of `http://`.
const HTTP_PORT: u16 = 80;

/// The scheme of a URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// `https://`.
    Https,
    /// `http://`.
    Http,
}

/// The scheme, host and port of a URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// The scheme.
    pub scheme: Scheme,
    /// The host, in lower case.
    pub host: String,
    /// The port, the scheme's default when the URL names none.
    pub port: u16,
}

impl Origin {
    /// Reads the origin of `url`; `None` for anything this module does not understand.
    #[must_use]
    pub fn parse(url: &str) -> Option<Self> {
        if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let (scheme, rest) = url.split_once("://")?;
        let scheme = match scheme.to_ascii_lowercase().as_str() {
            "https" => Scheme::Https,
            "http" => Scheme::Http,
            _ => return None,
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.contains(['@', '[', ']']) {
            return None;
        }
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().ok()?),
            None => (authority, default_port(scheme)),
        };
        if host.is_empty() {
            return None;
        }
        Some(Self { scheme, host: host.to_ascii_lowercase(), port })
    }

    /// Whether this is `https://` on its default port.
    fn is_plain_https(&self) -> bool {
        self.scheme == Scheme::Https && self.port == HTTPS_PORT
    }

    /// Whether this is a host on this machine ([`LOOPBACK_HOSTS`]).
    fn is_loopback(&self) -> bool {
        LOOPBACK_HOSTS.contains(&self.host.as_str())
    }

    /// Whether a feed override may point here: `https://` anywhere, or `http://` on this machine.
    #[must_use]
    pub fn allowed_for_feed(&self) -> bool {
        self.scheme == Scheme::Https || self.is_loopback()
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let scheme = match self.scheme {
            Scheme::Https => "https",
            Scheme::Http => "http",
        };
        if self.port == default_port(self.scheme) {
            write!(f, "{scheme}://{}", self.host)
        } else {
            write!(f, "{scheme}://{}:{}", self.host, self.port)
        }
    }
}

fn default_port(scheme: Scheme) -> u16 {
    match scheme {
        Scheme::Https => HTTPS_PORT,
        Scheme::Http => HTTP_PORT,
    }
}

/// Where downloads may come from: `https://` on one of [`ASSET_HOSTS`], plus the origin of the
/// feed override when one is set (a private mirror or the test stand-in serves its own assets).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowList {
    /// The origin of `SE_MCP_UPDATE_FEED`, when set.
    pub mirror: Option<Origin>,
}

impl AllowList {
    /// Whether a download may fetch `url`.
    #[must_use]
    pub fn allows(&self, url: &str) -> bool {
        let Some(origin) = Origin::parse(url) else {
            return false;
        };
        let github = origin.is_plain_https() && ASSET_HOSTS.contains(&origin.host.as_str());
        github || self.mirror.as_ref() == Some(&origin)
    }
}

/// The target of a redirect from `from`: an absolute `Location`, or a path on the same origin.
/// `None` for any other form.
#[must_use]
pub fn redirect_target(from: &str, location: &str) -> Option<String> {
    if location.starts_with('/') && !location.starts_with("//") {
        return Origin::parse(from).map(|origin| format!("{origin}{location}"));
    }
    Origin::parse(location).map(|_| location.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin(url: &str) -> Origin {
        Origin::parse(url).unwrap()
    }

    #[test]
    fn origins_are_read_with_default_ports() {
        let o = origin("https://GitHub.com/a/b?c#d");
        assert_eq!((o.scheme, o.host.as_str(), o.port), (Scheme::Https, "github.com", 443));
        let o = origin("http://127.0.0.1:8123/feed");
        assert_eq!((o.scheme, o.host.as_str(), o.port), (Scheme::Http, "127.0.0.1", 8123));
        assert_eq!(origin("http://localhost").port, 80);
        assert_eq!(origin("https://example.test:8443/x").to_string(), "https://example.test:8443");
        assert_eq!(origin("https://example.test:443/x").to_string(), "https://example.test");
    }

    #[test]
    fn odd_urls_are_refused() {
        for url in [
            "",
            "github.com/x",
            "ftp://github.com/x",
            "file:///C:/x.msi",
            "https://user@github.com/x",
            "https://github.com@evil.test/x",
            "https://[::1]/x",
            "https://:443/x",
            "https://github.com:99999/x",
            "https://github.com:x/y",
            "https://github.com/a b",
            "https://github.com/\n",
        ] {
            assert_eq!(Origin::parse(url), None, "{url:?}");
        }
    }

    #[test]
    fn feed_overrides_are_https_or_this_machine() {
        let table = [
            ("https://mirror.example.test/latest", true),
            ("http://127.0.0.1:9000/latest", true),
            ("http://localhost:9000/latest", true),
            ("http://mirror.example.test/latest", false),
            ("http://127.0.0.2/latest", false),
            ("http://localhost.example.test/latest", false),
        ];
        for (url, allowed) in table {
            assert_eq!(origin(url).allowed_for_feed(), allowed, "{url}");
        }
    }

    #[test]
    fn downloads_stay_on_the_asset_hosts() {
        let list = AllowList::default();
        let table = [
            ("https://github.com/o/r/releases/download/v1.0.0/a.msi", true),
            ("https://objects.githubusercontent.com/x", true),
            ("https://release-assets.githubusercontent.com/x", true),
            ("https://GITHUB.COM/x", true),
            ("http://github.com/x", false),
            ("https://github.com:8443/x", false),
            ("https://api.github.com/x", false),
            ("https://evil-github.com/x", false),
            ("https://github.com.evil.test/x", false),
            ("https://raw.githubusercontent.com/x", false),
            ("http://127.0.0.1:9000/a.msi", false),
            ("not a url", false),
        ];
        for (url, allowed) in table {
            assert_eq!(list.allows(url), allowed, "{url}");
        }
    }

    #[test]
    fn a_mirror_adds_its_own_origin_only() {
        let list = AllowList { mirror: Some(origin("http://127.0.0.1:9000/latest")) };
        assert!(list.allows("http://127.0.0.1:9000/a.msi"));
        assert!(list.allows("https://github.com/x"));
        assert!(!list.allows("http://127.0.0.1:9001/a.msi"));
        assert!(!list.allows("https://127.0.0.1:9000/a.msi"));
    }

    #[test]
    fn redirect_targets_are_absolute_or_on_the_same_origin() {
        let from = "https://github.com/o/r/releases/download/v1/a.msi";
        assert_eq!(
            redirect_target(from, "https://release-assets.githubusercontent.com/x?sig=1"),
            Some("https://release-assets.githubusercontent.com/x?sig=1".to_owned())
        );
        let same = redirect_target(from, "/o/r/other");
        assert_eq!(same.as_deref(), Some("https://github.com/o/r/other"));
        assert_eq!(redirect_target(from, "//evil.test/x"), None);
        assert_eq!(redirect_target(from, "other.msi"), None);
        assert_eq!(redirect_target(from, "javascript:x"), None);
    }
}
