// SPDX-License-Identifier: MIT OR Apache-2.0
//! The help extractor: reads the extracted HTML help, its table of contents and the sample
//! sources of a Solid Edge SDK copy into typed data.
//!
//! - [`classify_file_name`] tells from a file name alone whether a page documents a library, a
//!   type, a type's member list or one member, or is a topic (guide, what's new), and names the
//!   library, type and member.
//! - [`parse_page`] / [`read_page`] read one page into a [`HelpPage`]: for API pages the title,
//!   kind line, description, syntax, parameters, return text, remarks, examples, member listings,
//!   enumeration constants, structure fields and see-also links; for topic pages the body as plain
//!   text with code blocks kept and labelled with their language.
//! - [`parse_toc`] / [`read_toc`] read the table of contents into a flat list with depth and parent,
//!   which gives topic pages a title and a place in the hierarchy.
//! - [`read_samples`] reads the sample projects into source files per language and project.
//! - [`read_sample_programs`] reads the separately downloaded sample programs (one folder per
//!   project, C#, Visual Basic and C++ sources among build output) the same way.
//!
//! HTML is tokenized by `html5gum` (a WHATWG-compliant tokenizer); a small tolerant tree builder
//! on top of it drops comments (where the documentation generator leaves its template
//! directives), scripts, styles and page chrome. Text is normalised: whitespace runs in prose
//! collapse to one space, code keeps its lines and indentation, entities are decoded, and any
//! `%%name%%` / `$$name$$` directive that reaches the text is removed.
//!
//! Nothing here panics on bad input. A page that cannot be parsed fully still comes back with
//! what could be read plus [`Diagnostic`]s, or as [`PageOutcome::Skipped`] with a reason. Files are
//! size-capped before they are read: [`MAX_PAGE_BYTES`], [`MAX_TOC_BYTES`], [`MAX_SAMPLE_BYTES`].

mod dom;
mod name;
mod page;
mod programs;
mod samples;
mod text;
mod toc;

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

pub use name::{PageKind, PageName, classify_file_name};
pub use page::{
    ApiDoc, ApiKind, CodeBlock, Diagnostic, EnumConstant, HelpPage, Language, Link, ListEntry,
    PageContent, PageOutcome, Parameter, PropertyAccess, SkipReason, StructField, TopicDoc,
    parse_page, parse_page_str,
};
pub use programs::{ProgramFile, ProgramLanguage, ProgramSet, read_sample_programs};
pub use samples::{
    MAX_SAMPLE_DEPTH, SampleFile, SampleLanguage, SampleSet, SampleSkipReason, SkippedSample,
    read_samples,
};
pub use toc::{Toc, TocEntry, parse_toc, parse_toc_str};

/// Largest help page read, in bytes (8 MiB).
pub const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Largest table of contents read, in bytes (64 MiB).
pub const MAX_TOC_BYTES: u64 = 64 * 1024 * 1024;

/// Largest sample source file read, in bytes (2 MiB).
pub const MAX_SAMPLE_BYTES: u64 = 2 * 1024 * 1024;

/// An error reading help files from disk.
#[derive(Debug)]
pub enum HelpError {
    /// A file or folder could not be read.
    Io {
        /// The path being read.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// A file is larger than its cap; it was not read.
    TooLarge {
        /// The file.
        path: PathBuf,
        /// Its size in bytes (at least `limit + 1` when it grew while being read).
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
}

impl fmt::Display for HelpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            Self::TooLarge { path, size, limit } => {
                write!(f, "{} is {size} bytes, over the {limit}-byte cap", path.display())
            }
        }
    }
}

impl std::error::Error for HelpError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::TooLarge { .. } => None,
        }
    }
}

/// Read a whole file, refusing it before reading when its size is over `limit`, and stopping if
/// it grows past `limit` while being read.
fn read_capped(path: &Path, limit: u64) -> Result<Vec<u8>, HelpError> {
    let io = |source| HelpError::Io { path: path.to_path_buf(), source };
    let file = File::open(path).map_err(io)?;
    let size = file.metadata().map_err(io)?.len();
    if size > limit {
        return Err(HelpError::TooLarge { path: path.to_path_buf(), size, limit });
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes).map_err(io)?;
    let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if read > limit {
        return Err(HelpError::TooLarge { path: path.to_path_buf(), size: read, limit });
    }
    Ok(bytes)
}

/// Read and parse one page from disk; the file name decides the page kind.
///
/// # Errors
///
/// [`HelpError::TooLarge`] when the file is over [`MAX_PAGE_BYTES`] (checked before reading),
/// [`HelpError::Io`] when it cannot be read.
pub fn read_page(path: &Path) -> Result<PageOutcome, HelpError> {
    let bytes = read_capped(path, MAX_PAGE_BYTES)?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(parse_page(&file_name, &bytes))
}

/// Read and parse the table of contents (an `.hhc` file).
///
/// # Errors
///
/// [`HelpError::TooLarge`] when the file is over [`MAX_TOC_BYTES`] (checked before reading),
/// [`HelpError::Io`] when it cannot be read.
pub fn read_toc(path: &Path) -> Result<Toc, HelpError> {
    Ok(parse_toc(&read_capped(path, MAX_TOC_BYTES)?))
}

/// The `.html` / `.htm` files directly in `dir` (not in sub-folders), sorted by name.
///
/// # Errors
///
/// [`HelpError::Io`] when `dir` cannot be listed.
pub fn list_pages(dir: &Path) -> Result<Vec<PathBuf>, HelpError> {
    let io = |source| HelpError::Io { path: dir.to_path_buf(), source };
    let mut pages = Vec::new();
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        if !entry.file_type().map_err(io)?.is_file() {
            continue;
        }
        let name = entry.file_name();
        if classify_file_name(&name.to_string_lossy()).is_some() {
            pages.push(entry.path());
        }
    }
    pages.sort();
    Ok(pages)
}
