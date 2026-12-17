// SPDX-License-Identifier: MIT OR Apache-2.0
//! The permission mode (`SE_MCP_MODE`), as `docs/plan.md` ("Permission modes") defines it:
//! `readonly` (the default) reads only; `engineer` may also write, within the limits each tool
//! sets; `full` adds modeling. Any other value fails closed to `readonly`.
//!
//! The value is compared after trimming and ignoring ASCII case, so `Engineer` is `engineer`; an
//! empty value counts as unset. Anything else is `readonly`, and [`Mode::parse`] says so with a
//! warning the caller can show on stderr.

use std::ffi::OsStr;

use crate::paths::Env;

/// The variable that sets the mode.
pub const MODE_ENV: &str = "SE_MCP_MODE";

/// What the server may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Read only (the default, and the answer to any unknown value).
    #[default]
    ReadOnly,
    /// Read, and write within each tool's limits (e.g. set the SDK up).
    Engineer,
    /// Everything `engineer` may, plus modeling.
    Full,
}

impl Mode {
    /// The mode for a value of `SE_MCP_MODE` (`None`: unset), and a warning when the value was
    /// not recognised and `readonly` was used instead.
    #[must_use]
    pub fn parse(value: Option<&OsStr>) -> (Self, Option<String>) {
        let Some(raw) = value else {
            return (Self::ReadOnly, None);
        };
        let text = raw.to_str().map(str::trim);
        if text == Some("") {
            // Set but empty counts as unset, as for every other variable.
            return (Self::ReadOnly, None);
        }
        match text.map(str::to_ascii_lowercase).as_deref() {
            Some("readonly") => (Self::ReadOnly, None),
            Some("engineer") => (Self::Engineer, None),
            Some("full") => (Self::Full, None),
            _ => {
                let shown = raw.to_string_lossy();
                let shown: String = shown.chars().take(40).collect();
                (
                    Self::ReadOnly,
                    Some(format!(
                        "{MODE_ENV}=\"{shown}\" is not readonly, engineer or full; running in \
                         readonly mode"
                    )),
                )
            }
        }
    }

    /// The mode the environment sets, and the warning of [`Mode::parse`].
    #[must_use]
    pub fn from_env(env: &dyn Env) -> (Self, Option<String>) {
        Self::parse(env.var(MODE_ENV).as_deref())
    }

    /// `readonly`, `engineer` or `full`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "readonly",
            Self::Engineer => "engineer",
            Self::Full => "full",
        }
    }

    /// Whether tools that write (outside documents) are available: `engineer` and `full`.
    #[must_use]
    pub fn allows_writes(self) -> bool {
        matches!(self, Self::Engineer | Self::Full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn mode_table() {
        let cases: [(Option<&str>, Mode, bool); 13] = [
            (None, Mode::ReadOnly, false),
            (Some("readonly"), Mode::ReadOnly, false),
            (Some("engineer"), Mode::Engineer, false),
            (Some("full"), Mode::Full, false),
            (Some(" Engineer "), Mode::Engineer, false),
            (Some("FULL"), Mode::Full, false),
            (Some(""), Mode::ReadOnly, false),
            (Some("  "), Mode::ReadOnly, false),
            (Some("admin"), Mode::ReadOnly, true),
            (Some("read-only"), Mode::ReadOnly, true),
            (Some("engineer,full"), Mode::ReadOnly, true),
            (Some("full "), Mode::Full, false),
            (Some("1"), Mode::ReadOnly, true),
        ];
        for (value, mode, warns) in cases {
            let os = value.map(OsString::from);
            let (got, warning) = Mode::parse(os.as_deref());
            assert_eq!(got, mode, "{value:?}");
            assert_eq!(warning.is_some(), warns, "{value:?}: {warning:?}");
        }
        let (_, warning) = Mode::parse(Some(OsStr::new("admin")));
        assert_eq!(
            warning.as_deref(),
            Some(
                "SE_MCP_MODE=\"admin\" is not readonly, engineer or full; running in readonly mode"
            )
        );
        assert!(!Mode::ReadOnly.allows_writes());
        assert!(Mode::Engineer.allows_writes());
        assert!(Mode::Full.allows_writes());
        assert_eq!(Mode::default(), Mode::ReadOnly);
    }

    #[test]
    fn from_the_environment() {
        let env = crate::paths::FixedEnv(&[("SE_MCP_MODE", "engineer")]);
        assert_eq!(Mode::from_env(&env), (Mode::Engineer, None));
        assert_eq!(Mode::from_env(&crate::paths::FixedEnv(&[])), (Mode::ReadOnly, None));
    }
}
