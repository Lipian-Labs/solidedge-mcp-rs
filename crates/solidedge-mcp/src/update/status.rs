// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_update_status`: the running version and the result of an update check, for an MCP
//! client to show the user. The server never updates itself.
//!
//! The check runs on tokio's blocking pool with the feed timeout, so it never holds the
//! runtime thread or another tool. Its answer is kept in memory for [`CACHE_FOR`] (a failure
//! for [`FAILURE_CACHE_FOR`]), so repeated calls make no traffic; a kept answer says how long
//! ago the check was made. A failure is a normal answer ("could not check"), never an error.
//! Callers share one check: an async lock is held over "read the kept answer, else check and
//! keep it", so a call that arrives while a check runs waits for it and reads its answer.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::Deserialize;
use tokio::sync::Mutex;

use super::check::{Checked, check};
use super::http::{Fetch, HttpFetch};
use super::settings::{OFF_MESSAGE, Settings};
use super::version::Standing;
use crate::cli::PROGRAM;
use crate::paths::Env;

/// How long a check's answer is kept (one hour).
pub const CACHE_FOR: Duration = Duration::from_secs(3_600);
/// How long a failed check's answer is kept (five minutes), so a passing network fault does
/// not hide an update for an hour.
pub const FAILURE_CACHE_FOR: Duration = Duration::from_secs(300);
/// Seconds in a minute, for "checked N minutes ago".
const SECONDS_PER_MINUTE: u64 = 60;
/// How long a kept answer lasts, in words: a result ([`CACHE_FOR`]).
const KEPT_RESULT: &str = "a result is kept for an hour";
/// How long a kept answer lasts, in words: a failed check ([`FAILURE_CACHE_FOR`]).
const KEPT_FAILURE: &str = "a failed check is kept for five minutes";

/// Input of `se_update_status`: none.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct UpdateStatusArgs {}

/// A kept answer.
#[derive(Debug, Clone)]
struct Kept {
    at: Instant,
    text: String,
    keep_for: Duration,
    /// [`KEPT_RESULT`] or [`KEPT_FAILURE`].
    note: &'static str,
}

/// The update check of one server process, with its kept answer.
pub struct UpdateStatus {
    fetch: Arc<dyn Fetch + Send + Sync>,
    settings: Settings,
    running: &'static str,
    kept: Mutex<Option<Kept>>,
}

impl fmt::Debug for UpdateStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpdateStatus").field("settings", &self.settings).finish_non_exhaustive()
    }
}

impl UpdateStatus {
    /// The check as the environment sets it (`SE_MCP_UPDATE_CHECK`, `SE_MCP_UPDATE_FEED`).
    /// Makes no request until it is asked.
    #[must_use]
    pub fn from_env(env: &dyn Env) -> Self {
        let settings = Settings::from_env(env);
        let fetch = Arc::new(HttpFetch::new(settings.allow_list()));
        Self::with_fetch(settings, fetch, env!("CARGO_PKG_VERSION"))
    }

    /// The check over `fetch` (tests pass a fake).
    pub(crate) fn with_fetch(
        settings: Settings,
        fetch: Arc<dyn Fetch + Send + Sync>,
        running: &'static str,
    ) -> Self {
        Self { fetch, settings, running, kept: Mutex::new(None) }
    }

    /// The answer of `se_update_status`. The lock is a tokio one, held across the check so
    /// concurrent callers make one request; the check itself runs on the blocking pool.
    pub async fn answer(&self) -> String {
        let head = format!("{PROGRAM} version: {}\n", self.running);
        if self.settings == Settings::Off {
            return format!("{head}Update check: {OFF_MESSAGE}.\n");
        }
        let mut kept = self.kept.lock().await;
        if let Some(text) = fresh(kept.as_ref(), Instant::now()) {
            return format!("{head}{text}");
        }
        let fetch = Arc::clone(&self.fetch);
        let settings = self.settings.clone();
        let running = self.running;
        let checked =
            tokio::task::spawn_blocking(move || check(fetch.as_ref(), &settings, running)).await;
        let (text, keep_for, note) = match checked {
            Ok(Ok(checked)) => (found(&checked), CACHE_FOR, KEPT_RESULT),
            Ok(Err(err)) => (could_not(&err.to_string()), FAILURE_CACHE_FOR, KEPT_FAILURE),
            Err(err) => {
                (could_not(&format!("the check stopped: {err}")), FAILURE_CACHE_FOR, KEPT_FAILURE)
            }
        };
        *kept = Some(Kept { at: Instant::now(), text: text.clone(), keep_for, note });
        format!("{head}{text}")
    }
}

/// A kept answer with how long ago it was made, while it is fresh at `now`.
fn fresh(kept: Option<&Kept>, now: Instant) -> Option<String> {
    let kept = kept?;
    let age = now.saturating_duration_since(kept.at);
    if age >= kept.keep_for {
        return None;
    }
    let minutes = age.as_secs().checked_div(SECONDS_PER_MINUTE).unwrap_or_default();
    Some(format!("{}(Checked {minutes} minute(s) ago; {}.)\n", kept.text, kept.note))
}

/// The answer of a check that worked.
fn found(checked: &Checked) -> String {
    let latest = checked.latest;
    let line = match checked.standing {
        Standing::UpToDate => format!("this is the latest published version ({latest})."),
        Standing::Newer => format!(
            "a newer version, {latest}, is available. To install it, the user runs \
             `{PROGRAM} update install` in a terminal, then restarts the MCP clients. This \
             server never updates itself."
        ),
        Standing::Older => {
            format!("this build is newer than the latest published release ({latest}).")
        }
    };
    format!("Update check: {line}\n")
}

/// The answer of a check that failed.
fn could_not(reason: &str) -> String {
    format!("Update check: could not check: {reason}.\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::http::FetchError;
    use crate::update::settings::Feed;
    use crate::update::testing::{FEED, FakeFetch, release_json};

    const BASE: &str = "https://github.com/o/r/releases/download/";

    /// A feed whose latest release is `tag`.
    fn feed(tag: &str) -> FakeFetch {
        FakeFetch::default().with(FEED, release_json(tag, BASE))
    }

    fn on() -> Settings {
        Settings::On(Feed { url: FEED.to_owned(), mirror: None })
    }

    fn status(settings: Settings, fetch: FakeFetch) -> (UpdateStatus, Arc<FakeFetch>) {
        let fetch = Arc::new(fetch);
        let shared: Arc<dyn Fetch + Send + Sync> = fetch.clone();
        (UpdateStatus::with_fetch(settings, shared, "1.2.3"), fetch)
    }

    #[tokio::test]
    async fn a_newer_release_names_the_command_and_says_the_server_never_updates() {
        let (status, fetch) = status(on(), feed("v1.3.0"));
        let text = status.answer().await;
        assert!(text.starts_with("solidedge-mcp version: 1.2.3\n"), "{text}");
        assert!(text.contains("a newer version, 1.3.0, is available"), "{text}");
        assert!(text.contains("`solidedge-mcp update install`"), "{text}");
        assert!(text.contains("This server never updates itself."), "{text}");
        assert_eq!(fetch.asked(), [FEED]);
    }

    #[tokio::test]
    async fn same_and_older_releases() {
        for (tag, expected) in [
            ("v1.2.3", "this is the latest published version (1.2.3)."),
            ("v1.0.0", "this build is newer than the latest published release (1.0.0)."),
        ] {
            let (status, _) = status(on(), feed(tag));
            let text = status.answer().await;
            assert!(text.ends_with(&format!("Update check: {expected}\n")), "{text}");
        }
    }

    #[tokio::test]
    async fn the_answer_is_kept_and_says_when_it_was_made() {
        let (status, fetch) = status(on(), feed("v1.2.3"));
        let first = status.answer().await;
        let second = status.answer().await;
        assert_eq!(fetch.asked().len(), 1, "the second answer made no request");
        assert!(!first.contains("Checked"), "{first}");
        let note = "(Checked 0 minute(s) ago; a result is kept for an hour.)";
        assert!(second.contains(note), "{second}");
        let later = Instant::now().checked_add(CACHE_FOR).unwrap();
        let kept = status.kept.lock().await;
        assert_eq!(fresh(kept.as_ref(), later), None, "an hour later it is checked again");
    }

    #[tokio::test]
    async fn a_failure_is_a_normal_answer_kept_for_a_short_while() {
        let failing = FakeFetch::default().failing(FEED, FetchError::Network("timed out".into()));
        let (status, _) = status(on(), failing);
        let text = status.answer().await;
        assert!(
            text.ends_with(
                "Update check: could not check: could not reach the release feed: the request \
                 failed: timed out.\n"
            ),
            "{text}"
        );
        let again = status.answer().await;
        let note = "(Checked 0 minute(s) ago; a failed check is kept for five minutes.)";
        assert!(again.contains(note), "{again}");
        let later = Instant::now().checked_add(FAILURE_CACHE_FOR).unwrap();
        let kept = status.kept.lock().await;
        assert_eq!(fresh(kept.as_ref(), later), None);
    }

    #[tokio::test]
    async fn concurrent_calls_share_one_check() {
        let (status, fetch) = status(on(), feed("v1.3.0"));
        let (first, second) = tokio::join!(status.answer(), status.answer());
        assert_eq!(fetch.asked().len(), 1, "one request for two calls");
        assert!(first.contains("a newer version, 1.3.0"), "{first}");
        assert!(second.contains("a newer version, 1.3.0"), "{second}");
        assert!(second.contains("(Checked 0 minute(s) ago"), "the second read the kept answer");
    }

    #[tokio::test]
    async fn a_tag_that_does_not_parse_is_never_newer() {
        let (status, _) = status(on(), feed("nightly"));
        let text = status.answer().await;
        assert!(text.contains("could not check"), "{text}");
        assert!(text.contains("not a version this build understands"), "{text}");
        assert!(!text.contains("newer version"), "{text}");
    }

    #[tokio::test]
    async fn switched_off_makes_no_request() {
        let (status, fetch) = status(Settings::Off, FakeFetch::default());
        let text = status.answer().await;
        assert_eq!(
            text,
            "solidedge-mcp version: 1.2.3\nUpdate check: update checks are switched off on this \
             machine (SE_MCP_UPDATE_CHECK).\n"
        );
        assert!(fetch.asked().is_empty());
    }
}
