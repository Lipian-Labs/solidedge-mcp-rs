// SPDX-License-Identifier: MIT OR Apache-2.0
//! One update check: read the feed, compare its version with the running one. Shared by
//! `update check`, `update install` and `se_update_status`.

use std::fmt;

use super::feed::{FeedError, Release, parse_release};
use super::http::{Fetch, FetchError};
use super::settings::{OFF_MESSAGE, Settings};
use super::version::{Standing, Version};

/// HTTP 404: GitHub's answer when the project has no published release.
const NOT_FOUND: u16 = 404;
/// HTTP 403 and 429: GitHub's answers when the unauthenticated rate limit is used up.
const RATE_LIMITED: [u16; 2] = [403, 429];

/// A successful check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    /// The running version.
    pub running: Version,
    /// The latest published version.
    pub latest: Version,
    /// How the two compare.
    pub standing: Standing,
    /// The latest release, with its assets.
    pub release: Release,
}

/// Why a check gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// Checks are switched off ([`OFF_MESSAGE`]); no request was made.
    Off,
    /// The feed override is refused; no request was made.
    BadFeed(String),
    /// The running version is not `X.Y.Z`.
    BadRunning(String),
    /// The request failed.
    Fetch(FetchError),
    /// The feed gave no usable release.
    Feed(FeedError),
    /// The latest release's tag is not `vX.Y.Z`.
    BadTag(String),
}

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Off => f.write_str(OFF_MESSAGE),
            Self::BadFeed(message) => f.write_str(message),
            Self::BadRunning(version) => {
                write!(f, "this build's version \"{version}\" is not a release version")
            }
            Self::Fetch(FetchError::Status(NOT_FOUND)) => {
                f.write_str("the release feed has no published release (HTTP 404)")
            }
            Self::Fetch(FetchError::Status(status)) if RATE_LIMITED.contains(status) => write!(
                f,
                "the release feed refused the request (HTTP {status}); GitHub allows 60 requests \
                 an hour from one address without signing in, so try again later"
            ),
            Self::Fetch(err) => write!(f, "could not reach the release feed: {err}"),
            Self::Feed(err) => write!(f, "{err}"),
            Self::BadTag(tag) => write!(
                f,
                "the latest release is tagged \"{tag}\", which is not a version this build \
                 understands"
            ),
        }
    }
}

impl std::error::Error for CheckError {}

/// Checks the feed `settings` name against the `running` version. Makes no request when
/// checks are off or the override is refused.
///
/// # Errors
///
/// [`CheckError`] for every check that gives no comparison.
pub fn check(fetch: &dyn Fetch, settings: &Settings, running: &str) -> Result<Checked, CheckError> {
    let feed = match settings {
        Settings::Off => return Err(CheckError::Off),
        Settings::BadFeed(message) => return Err(CheckError::BadFeed(message.clone())),
        Settings::On(feed) => feed,
    };
    let running =
        Version::parse(running).ok_or_else(|| CheckError::BadRunning(running.to_owned()))?;
    let json = fetch.get_text(&feed.url).map_err(CheckError::Fetch)?;
    let release = parse_release(&json).map_err(CheckError::Feed)?;
    let latest = Version::from_tag(&release.tag)
        .ok_or_else(|| CheckError::BadTag(release.tag.clone()))?;
    Ok(Checked { running, latest, standing: Standing::of(running, latest), release })
}
