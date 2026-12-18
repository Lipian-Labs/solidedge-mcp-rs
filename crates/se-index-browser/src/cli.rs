// SPDX-License-Identifier: MIT OR Apache-2.0
//! The command line: `se-index-browser [--index <file>]`.

use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;

/// What `--help` prints.
pub const USAGE: &str = "\
se-index-browser: browse the Solid Edge API index (development tool)

Usage: se-index-browser [--index <file>]

  --index <file>   The index file to open. Without it: the file SE_MCP_INDEX names, else
                   the per-user default the server uses.
  -h, --help       Show this text.

Build the index with `solidedge-mcp index build`.";

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Open the window, on this index file when one is named.
    Browse {
        /// The value of `--index`.
        index: Option<PathBuf>,
    },
    /// Print [`USAGE`].
    Help,
}

/// A command line that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// `--index` without a file after it.
    MissingIndexValue,
    /// An argument the program does not know.
    Unknown(String),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingIndexValue => write!(f, "--index needs a file: --index <file>"),
            Self::Unknown(arg) => write!(f, "unknown argument '{arg}'; try --help"),
        }
    }
}

impl std::error::Error for CliError {}

/// Read the arguments after the program name. The last `--index` wins.
///
/// # Errors
///
/// [`CliError`] for `--index` without a value or an unknown argument.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, CliError> {
    let mut index = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy();
        if text == "-h" || text == "--help" {
            return Ok(Command::Help);
        } else if text == "--index" {
            // An option after it (`--index --other`) is not its file.
            let is_file = |v: &OsString| !v.is_empty() && !v.to_string_lossy().starts_with('-');
            let value = args.next().filter(is_file);
            index = Some(PathBuf::from(value.ok_or(CliError::MissingIndexValue)?));
        } else if let Some(value) = text.strip_prefix("--index=") {
            if value.is_empty() {
                return Err(CliError::MissingIndexValue);
            }
            index = Some(PathBuf::from(value));
        } else {
            return Err(CliError::Unknown(text.into_owned()));
        }
    }
    Ok(Command::Browse { index })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Result<Command, CliError> {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn no_arguments_browse_the_default_index() {
        assert_eq!(parsed(&[]), Ok(Command::Browse { index: None }));
    }

    #[test]
    fn index_takes_a_file_in_either_form() {
        let named = Ok(Command::Browse { index: Some(PathBuf::from("a.db")) });
        assert_eq!(parsed(&["--index", "a.db"]), named);
        assert_eq!(parsed(&["--index=a.db"]), named);
        assert_eq!(parsed(&["--index", "first.db", "--index=a.db"]), named);
    }

    #[test]
    fn index_without_a_file_is_refused() {
        let refused = [
            &["--index"][..],
            &["--index="],
            &["--index", ""],
            &["--index", "--bogus"],
            &["--index", "-h"],
        ];
        for args in refused {
            assert_eq!(parsed(args), Err(CliError::MissingIndexValue));
        }
    }

    #[test]
    fn help_wins_and_unknown_arguments_are_named() {
        assert_eq!(parsed(&["--index", "a.db", "--help"]), Ok(Command::Help));
        assert_eq!(parsed(&["-h"]), Ok(Command::Help));
        let err = parsed(&["--indx"]).unwrap_err();
        assert_eq!(err, CliError::Unknown("--indx".to_owned()));
        assert!(err.to_string().contains("--indx"), "{err}");
    }
}
