// SPDX-License-Identifier: MIT OR Apache-2.0
//! The only code that makes network requests: two GETs behind the [`Fetch`] trait, so the rest
//! of the update code is tested with an in-memory fake.
//!
//! [`HttpFetch`] uses `ureq` with the operating system's TLS (`native-tls`, SChannel). Every
//! request carries exactly two headers of ours, `User-Agent: solidedge-mcp/<version>` and
//! `Accept` (nothing about the user or the machine, no token), and has a connect timeout and a
//! timeout for the whole request. `ureq` follows no redirect by itself (`max_redirects(0)`):
//! each hop is resolved here, at most [`MAX_REDIRECTS`], and checked before it is requested,
//! so a download cannot leave the allowed hosts. Bodies are read with a byte cap.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use super::feed::FEED_ACCEPT;
use super::origin::{AllowList, Origin, redirect_target};

/// How long connecting may take, for every request.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a whole feed request may take.
pub const FEED_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a whole download may take.
pub const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
/// The largest feed document read, in bytes (1 MiB).
pub const MAX_FEED_BYTES: u64 = 1_048_576;
/// How many redirects one request follows.
pub const MAX_REDIRECTS: usize = 3;
/// The `Accept` header of a download.
const DOWNLOAD_ACCEPT: &str = "application/octet-stream";
/// The HTTP status codes of a redirect.
const REDIRECT_STATUSES: [u16; 5] = [301, 302, 303, 307, 308];
/// The range of HTTP status codes of a success.
const SUCCESS_STATUSES: std::ops::Range<u16> = 200..300;

/// Why a request failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// No answer: the connection, TLS, a timeout, or reading the body failed.
    Network(String),
    /// The server answered with this HTTP status.
    Status(u16),
    /// The address, or a redirect's target, is not allowed; or there were too many redirects.
    Refused(String),
    /// The body is longer than allowed (the cap, in bytes).
    TooLarge(u64),
    /// The downloaded file could not be written.
    File(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(reason) => write!(f, "the request failed: {reason}"),
            Self::Status(status) => write!(f, "the server answered HTTP {status}"),
            Self::Refused(reason) => write!(f, "refused: {reason}"),
            Self::TooLarge(cap) => write!(f, "the answer is larger than {cap} bytes"),
            Self::File(reason) => write!(f, "the download could not be saved: {reason}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// The two requests the update code makes.
pub trait Fetch {
    /// GETs the feed document at `url` as text, at most [`MAX_FEED_BYTES`]. Redirects must stay
    /// on the origin of `url`.
    ///
    /// # Errors
    ///
    /// [`FetchError`] when there is no successful answer of an allowed size.
    fn get_text(&self, url: &str) -> Result<String, FetchError>;

    /// GETs `url` into the new file `to`, at most `max_bytes`. The URL and every redirect must
    /// pass the download allow-list. A partial file is removed on failure.
    ///
    /// # Errors
    ///
    /// [`FetchError`] when there is no successful answer of an allowed size, or the file cannot
    /// be written.
    fn get_file(&self, url: &str, to: &Path, max_bytes: u64) -> Result<(), FetchError>;
}

/// The real requests, over `ureq`.
pub struct HttpFetch {
    feed: Agent,
    download: Agent,
    allow: AllowList,
    user_agent: String,
}

impl fmt::Debug for HttpFetch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpFetch").field("allow", &self.allow).finish_non_exhaustive()
    }
}

/// An agent with the operating system's TLS, our timeouts and no redirect following.
fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let config = Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build();
    Agent::new_with_config(config)
}

impl HttpFetch {
    /// Requests with the feed and download timeouts; downloads may reach what `allow` allows.
    #[must_use]
    pub fn new(allow: AllowList) -> Self {
        Self {
            feed: agent(FEED_TIMEOUT),
            download: agent(DOWNLOAD_TIMEOUT),
            allow,
            user_agent: format!("solidedge-mcp/{}", env!("CARGO_PKG_VERSION")),
        }
    }

    /// GETs `url`, following up to [`MAX_REDIRECTS`] redirects each of which `allowed` accepts;
    /// the final successful answer.
    fn get(
        &self,
        request: &Request<'_>,
        allowed: &dyn Fn(&str) -> bool,
    ) -> Result<ureq::http::Response<ureq::Body>, FetchError> {
        let mut url = request.url.to_owned();
        for _ in 0..=MAX_REDIRECTS {
            let response = request
                .agent
                .get(url.as_str())
                .header("User-Agent", self.user_agent.as_str())
                .header("Accept", request.accept)
                .call()
                .map_err(|err| FetchError::Network(err.to_string()))?;
            let status = response.status().as_u16();
            if SUCCESS_STATUSES.contains(&status) {
                return Ok(response);
            }
            if !REDIRECT_STATUSES.contains(&status) {
                return Err(FetchError::Status(status));
            }
            url = next_hop(&url, &response, allowed)?;
        }
        Err(FetchError::Refused(format!("more than {MAX_REDIRECTS} redirects")))
    }
}

/// One GET: which agent, where, and what it accepts.
struct Request<'a> {
    agent: &'a Agent,
    url: &'a str,
    accept: &'a str,
}

/// The target of a redirect answer, checked by `allowed`.
fn next_hop(
    from: &str,
    response: &ureq::http::Response<ureq::Body>,
    allowed: &dyn Fn(&str) -> bool,
) -> Result<String, FetchError> {
    let location = response
        .headers()
        .get("location")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| FetchError::Refused("a redirect names no target".to_owned()))?;
    let target = redirect_target(from, location).ok_or_else(|| {
        FetchError::Refused(format!("a redirect to \"{location}\" is not usable"))
    })?;
    if !allowed(&target) {
        let host = Origin::parse(&target).map_or_else(|| target.clone(), |o| o.to_string());
        let reason = format!("a redirect leads to {host}, which is not allowed");
        return Err(FetchError::Refused(reason));
    }
    Ok(target)
}

/// Reads at most `cap` bytes of `reader`; [`FetchError::TooLarge`] when there are more.
fn read_capped(reader: impl Read, cap: u64, sink: &mut dyn io::Write) -> Result<u64, FetchError> {
    let mut limited = reader.take(cap.saturating_add(1));
    let copied = io::copy(&mut limited, sink).map_err(|err| FetchError::Network(err.to_string()))?;
    if copied > cap {
        return Err(FetchError::TooLarge(cap));
    }
    Ok(copied)
}

impl Fetch for HttpFetch {
    fn get_text(&self, url: &str) -> Result<String, FetchError> {
        let start = Origin::parse(url);
        let same_origin = |target: &str| start.is_some() && Origin::parse(target) == start;
        let request = Request { agent: &self.feed, url, accept: FEED_ACCEPT };
        let mut response = self.get(&request, &same_origin)?;
        let mut bytes = Vec::new();
        read_capped(response.body_mut().as_reader(), MAX_FEED_BYTES, &mut bytes)?;
        String::from_utf8(bytes).map_err(|_| FetchError::Network("the answer is not UTF-8".into()))
    }

    fn get_file(&self, url: &str, to: &Path, max_bytes: u64) -> Result<(), FetchError> {
        let allowed = |target: &str| self.allow.allows(target);
        if !allowed(url) {
            return Err(FetchError::Refused(format!("{url} is not on an allowed host")));
        }
        let request = Request { agent: &self.download, url, accept: DOWNLOAD_ACCEPT };
        let mut response = self.get(&request, &allowed)?;
        let mut file = File::create_new(to).map_err(|err| FetchError::File(err.to_string()))?;
        let copied = read_capped(response.body_mut().as_reader(), max_bytes, &mut file);
        drop(file);
        if let Err(err) = copied {
            // The partial file is useless; a failed removal leaves it in the run's own folder.
            let _ = std::fs::remove_file(to);
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_stops_at_the_cap() {
        let mut out = Vec::new();
        assert_eq!(read_capped(&b"12345"[..], 5, &mut out), Ok(5));
        assert_eq!(out, b"12345");
        let mut out = Vec::new();
        assert_eq!(read_capped(&b"123456"[..], 5, &mut out), Err(FetchError::TooLarge(5)));
        assert!(out.len() <= 6);
    }

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(FetchError::Status(404).to_string(), "the server answered HTTP 404");
        assert_eq!(
            FetchError::TooLarge(1024).to_string(),
            "the answer is larger than 1024 bytes"
        );
    }
}
