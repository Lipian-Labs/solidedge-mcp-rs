// SPDX-License-Identifier: MIT OR Apache-2.0
//! The two environment variables of the update check: the off switch and the feed override.
//!
//! - `SE_MCP_UPDATE_CHECK=off` (or `0`, `false`, `no`, any case) switches checks off: no
//!   request is made at all. The installer property `UPDATECHECK=off` writes it.
//! - `SE_MCP_UPDATE_FEED` replaces the feed URL, for tests and private mirrors only. It must be
//!   `https://`, or `http://` on `127.0.0.1` / `localhost`; anything else is refused, never
//!   quietly replaced by the default.

use super::feed::FEED_URL;
use super::origin::{AllowList, Origin};
use crate::paths::Env;

/// Switches the update check off on this machine.
pub const CHECK_ENV: &str = "SE_MCP_UPDATE_CHECK";
/// Replaces the release feed URL (tests and private mirrors).
pub const FEED_ENV: &str = "SE_MCP_UPDATE_FEED";
/// The values of [`CHECK_ENV`] that switch checks off, compared ignoring case.
pub const OFF_VALUES: [&str; 4] = ["off", "0", "false", "no"];
/// What every update command and `se_update_status` answer when checks are off.
pub const OFF_MESSAGE: &str =
    "update checks are switched off on this machine (SE_MCP_UPDATE_CHECK)";

/// Where the feed is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    /// The feed URL.
    pub url: String,
    /// The override's origin, which downloads may also come from; `None` for the default feed.
    pub mirror: Option<Origin>,
}

/// The update check as the environment sets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settings {
    /// Checks are switched off: make no request.
    Off,
    /// Checks are on, against this feed.
    On(Feed),
    /// The feed override is refused; the message says why.
    BadFeed(String),
}

impl Settings {
    /// Reads [`CHECK_ENV`] and [`FEED_ENV`]. An empty variable counts as unset.
    #[must_use]
    pub fn from_env(env: &dyn Env) -> Self {
        let off = env
            .var(CHECK_ENV)
            .and_then(|v| v.into_string().ok())
            .is_some_and(|v| OFF_VALUES.iter().any(|off| v.trim().eq_ignore_ascii_case(off)));
        if off {
            return Self::Off;
        }
        let Some(value) = env.var(FEED_ENV).filter(|v| !v.is_empty()) else {
            return Self::On(Feed { url: FEED_URL.to_owned(), mirror: None });
        };
        let url = value.to_string_lossy().trim().to_owned();
        match Origin::parse(&url).filter(Origin::allowed_for_feed) {
            Some(origin) => Self::On(Feed { url, mirror: Some(origin) }),
            None => Self::BadFeed(format!(
                "{FEED_ENV} must be an https:// address, or http://127.0.0.1 or http://localhost \
                 for a test stand-in; \"{url}\" is refused"
            )),
        }
    }

    /// Where downloads may come from under these settings.
    #[must_use]
    pub fn allow_list(&self) -> AllowList {
        match self {
            Self::On(feed) => AllowList { mirror: feed.mirror.clone() },
            Self::Off | Self::BadFeed(_) => AllowList::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::FixedEnv;

    #[test]
    fn checks_are_on_against_github_by_default() {
        let expected = Settings::On(Feed { url: FEED_URL.to_owned(), mirror: None });
        assert_eq!(Settings::from_env(&FixedEnv(&[])), expected);
        let env = FixedEnv(&[(CHECK_ENV, ""), (FEED_ENV, "")]);
        assert_eq!(Settings::from_env(&env), expected);
        assert_eq!(expected.allow_list(), AllowList::default());
    }

    #[test]
    fn the_off_switch_takes_four_words_in_any_case() {
        for value in ["off", "OFF", "0", "false", "False", "no", " No "] {
            let env = FixedEnv(&[(CHECK_ENV, value)]);
            assert_eq!(Settings::from_env(&env), Settings::Off, "{value:?}");
        }
        for value in ["on", "1", "true", "yes", "of", "nope"] {
            let env = FixedEnv(&[(CHECK_ENV, value)]);
            assert!(matches!(Settings::from_env(&env), Settings::On(_)), "{value:?}");
        }
    }

    #[test]
    fn off_wins_over_a_bad_feed() {
        let env = FixedEnv(&[(CHECK_ENV, "off"), (FEED_ENV, "ftp://x")]);
        assert_eq!(Settings::from_env(&env), Settings::Off);
    }

    #[test]
    fn a_feed_override_must_be_https_or_this_machine() {
        let env = FixedEnv(&[(FEED_ENV, "http://127.0.0.1:9000/latest")]);
        let Settings::On(feed) = Settings::from_env(&env) else { panic!("refused") };
        assert_eq!(feed.url, "http://127.0.0.1:9000/latest");
        let settings = Settings::On(feed);
        assert!(settings.allow_list().allows("http://127.0.0.1:9000/a.msi"));
        let env = FixedEnv(&[(FEED_ENV, "https://mirror.example.test/latest")]);
        assert!(matches!(Settings::from_env(&env), Settings::On(_)));
        for value in ["http://mirror.example.test/latest", "file:///C:/feed.json", "latest"] {
            let env = FixedEnv(&[(FEED_ENV, value)]);
            let Settings::BadFeed(message) = Settings::from_env(&env) else { panic!("{value}") };
            let expected = "SE_MCP_UPDATE_FEED must be an https:// address";
            assert!(message.contains(expected), "{message}");
            assert!(message.contains(value), "{message}");
        }
    }
}
