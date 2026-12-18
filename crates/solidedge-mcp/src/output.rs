// SPDX-License-Identifier: MIT OR Apache-2.0
//! The only place the program writes to the console.
//!
//! The workspace denies `print!`/`eprint!` because, in `serve`, stdout carries the MCP protocol
//! and a stray line corrupts it. `index build` and `index stats` are not protocol commands: their
//! report goes to stdout so it can be piped, while progress and diagnostics always go to stderr.
//! `serve` writes nothing here except fatal start-up errors, start-up warnings (an unknown
//! `SE_MCP_MODE` value, say) and warnings when `DisplayAlerts` could not be turned back on
//! where no answer can say so (`crate::alerts`), all on stderr.

use std::io::{self, Stderr, Stdout, Write};

/// A pair of writers: `out` for the result of a command, `err` for progress and diagnostics.
///
/// Write failures are ignored: a closed pipe leaves no better place to report them, and a
/// command's exit code already tells whether it worked.
#[derive(Debug)]
pub struct Console<O: Write, E: Write> {
    out: O,
    err: E,
}

impl Console<Stdout, Stderr> {
    /// The process's stdout and stderr.
    #[must_use]
    pub fn std() -> Self {
        Self { out: io::stdout(), err: io::stderr() }
    }
}

impl<O: Write, E: Write> Console<O, E> {
    /// A console over any two writers (tests use in-memory buffers).
    pub fn new(out: O, err: E) -> Self {
        Self { out, err }
    }

    /// Write `text` and a line break to the result stream (stdout).
    pub fn out(&mut self, text: &str) {
        drop(writeln!(self.out, "{text}"));
    }

    /// Write `text` and a line break to the result stream (stdout) and flush it, reporting a
    /// failure: for a report whose loss must change the exit code.
    ///
    /// # Errors
    ///
    /// The error of the write or of the flush.
    pub fn try_out(&mut self, text: &str) -> io::Result<()> {
        writeln!(self.out, "{text}")?;
        self.out.flush()
    }

    /// Write `text` and a line break to the diagnostic stream (stderr).
    pub fn err(&mut self, text: &str) {
        drop(writeln!(self.err, "{text}"));
        drop(self.err.flush());
    }

    /// Flush both streams.
    pub fn flush(&mut self) {
        drop(self.out.flush());
        drop(self.err.flush());
    }

    /// Give back the two writers.
    pub fn into_parts(self) -> (O, E) {
        (self.out, self.err)
    }
}
