// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading the sample projects: one folder per language (`cs`, `vb`), one folder per project
//! below it, source files anywhere inside the project.

use std::fs;
use std::path::{Path, PathBuf};

use super::programs::ProgramLanguage;
use super::text::decode;
use super::{HelpError, MAX_SAMPLE_BYTES, read_capped};

/// The language of a sample source file, from its extension.
///
/// [`read_samples`] only produces [`SampleLanguage::CSharp`] and [`SampleLanguage::VisualBasic`];
/// the other two come from the sample programs ([`crate::help::ProgramLanguage`]), which the index
/// stores in the same table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleLanguage {
    /// A `.cs` file.
    CSharp,
    /// A `.vb` file.
    VisualBasic,
    /// A `.cpp` or `.h` file (sample programs only).
    Cpp,
    /// A `.bas`, `.frm` or `.cls` file, classic Visual Basic (sample programs only).
    VisualBasic6,
}

impl From<ProgramLanguage> for SampleLanguage {
    fn from(language: ProgramLanguage) -> Self {
        match language {
            ProgramLanguage::CSharp => Self::CSharp,
            ProgramLanguage::VisualBasic => Self::VisualBasic,
            ProgramLanguage::Cpp => Self::Cpp,
            ProgramLanguage::VisualBasic6 => Self::VisualBasic6,
        }
    }
}

impl SampleLanguage {
    /// The short tag the index stores: `cs`, `vb`, `cpp` or `vb6`.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::CSharp => "cs",
            Self::VisualBasic => "vb",
            Self::Cpp => "cpp",
            Self::VisualBasic6 => "vb6",
        }
    }

    /// The language for a stored tag (see [`SampleLanguage::tag`]); `None` for an unknown tag.
    #[must_use]
    pub fn from_tag(tag: &str) -> Option<Self> {
        [Self::CSharp, Self::VisualBasic, Self::Cpp, Self::VisualBasic6]
            .into_iter()
            .find(|l| l.tag() == tag)
    }

    /// The language's name for people: `C#`, `Visual Basic`, `C++`, `Visual Basic 6`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::CSharp => "C#",
            Self::VisualBasic => "Visual Basic",
            Self::Cpp => "C++",
            Self::VisualBasic6 => "Visual Basic 6",
        }
    }

    fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("cs") {
            Some(Self::CSharp)
        } else if ext.eq_ignore_ascii_case("vb") {
            Some(Self::VisualBasic)
        } else {
            None
        }
    }
}

/// One sample source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleFile {
    /// The language, from the file extension.
    pub language: SampleLanguage,
    /// The project folder name (the folder directly below the language folder).
    pub project: String,
    /// The path relative to the project folder, with `/` separators.
    pub relative_path: String,
    /// The source text (BOM removed, invalid UTF-8 replaced).
    pub source: String,
}

/// Why a sample file or folder was left out.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SampleSkipReason {
    /// A build-output or IDE folder (`bin`, `obj`, `.vs`).
    BuildOutput,
    /// A generated file: `*.Designer.*` or `AssemblyInfo.*`.
    Generated,
    /// A source file directly in the language folder, outside any project.
    OutsideProject,
    /// A symbolic link or junction, not followed.
    Link,
    /// Folders nested deeper than [`MAX_SAMPLE_DEPTH`].
    TooDeep,
    /// The file is larger than [`MAX_SAMPLE_BYTES`].
    TooLarge {
        /// The file size in bytes.
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
    /// The file or folder could not be read; the I/O error message.
    Unreadable(String),
    /// The file is not text (it holds NUL bytes and no UTF-16 byte-order mark). Only
    /// [`super::read_sample_programs`] reports it.
    NotText,
    /// Not a regular file (a pipe, socket or device named like a source file); never opened.
    NotAFile,
}

impl SampleSkipReason {
    /// A short label naming the reason without its details, for counting skips by reason.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::BuildOutput => "build output",
            Self::Generated => "generated",
            Self::OutsideProject => "outside a project",
            Self::Link => "link",
            Self::TooDeep => "too deep",
            Self::TooLarge { .. } => "too large",
            Self::Unreadable(_) => "unreadable",
            Self::NotText => "not text",
            Self::NotAFile => "not a regular file",
        }
    }
}

/// A file or folder left out, with its path relative to the samples folder (`/` separators).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSample {
    /// The path relative to the samples folder.
    pub path: String,
    /// Why it was left out.
    pub reason: SampleSkipReason,
}

/// Everything read from a samples folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SampleSet {
    /// The source files, sorted by language folder, then path.
    pub files: Vec<SampleFile>,
    /// What was left out. Files that are not `.cs` / `.vb` sources are ignored silently.
    pub skipped: Vec<SkippedSample>,
}

/// How deep below a language folder the walk goes.
pub const MAX_SAMPLE_DEPTH: usize = 16;

/// Read the samples below `dir`, the folder holding the `cs` and `vb` language folders (matched
/// case-insensitively; other entries are ignored).
///
/// Build output (`bin`, `obj`, `.vs`), designer files and `AssemblyInfo` files are skipped and
/// listed in [`SampleSet::skipped`], as are files over [`MAX_SAMPLE_BYTES`] and anything that
/// cannot be read. Links are not followed.
///
/// # Errors
///
/// [`HelpError::Io`] when `dir` itself cannot be listed.
pub fn read_samples(dir: &Path) -> Result<SampleSet, HelpError> {
    let mut set = SampleSet::default();
    for (name, path, file_type) in sorted_entries(dir)? {
        let lower = name.to_ascii_lowercase();
        if file_type.is_dir() && (lower == "cs" || lower == "vb") {
            walk(dir, &path, None, 0, &mut set);
        }
    }
    Ok(set)
}

pub(super) fn sorted_entries(
    dir: &Path,
) -> Result<Vec<(String, PathBuf, fs::FileType)>, HelpError> {
    let io = |source| HelpError::Io { path: dir.to_path_buf(), source };
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(io)? {
        let entry = entry.map_err(io)?;
        let file_type = entry.file_type().map_err(io)?;
        entries.push((entry.file_name().to_string_lossy().into_owned(), entry.path(), file_type));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(entries)
}

pub(super) fn relative(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn is_generated(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains(".designer.") || lower.starts_with("assemblyinfo.")
}

/// Walk `dir` below a language folder. `project` is the project folder once inside one.
fn walk(
    root: &Path,
    dir: &Path,
    project: Option<(&str, &Path)>,
    depth: usize,
    set: &mut SampleSet,
) {
    let skip = |set: &mut SampleSet, path: &Path, reason| {
        set.skipped.push(SkippedSample { path: relative(root, path), reason });
    };
    if depth > MAX_SAMPLE_DEPTH {
        skip(set, dir, SampleSkipReason::TooDeep);
        return;
    }
    let entries = match sorted_entries(dir) {
        Ok(entries) => entries,
        Err(err) => {
            skip(set, dir, SampleSkipReason::Unreadable(err.to_string()));
            return;
        }
    };
    for (name, path, file_type) in entries {
        if file_type.is_symlink() {
            skip(set, &path, SampleSkipReason::Link);
        } else if file_type.is_dir() {
            let lower = name.to_ascii_lowercase();
            if matches!(lower.as_str(), "bin" | "obj" | ".vs") {
                skip(set, &path, SampleSkipReason::BuildOutput);
                continue;
            }
            let inner = project.unwrap_or((name.as_str(), path.as_path()));
            walk(root, &path, Some(inner), depth.saturating_add(1), set);
        } else if !file_type.is_file() {
            if SampleLanguage::from_path(&path).is_some() {
                skip(set, &path, SampleSkipReason::NotAFile);
            }
        } else if let Some(language) = SampleLanguage::from_path(&path) {
            let Some((project, project_dir)) = project else {
                skip(set, &path, SampleSkipReason::OutsideProject);
                continue;
            };
            if is_generated(&name) {
                skip(set, &path, SampleSkipReason::Generated);
                continue;
            }
            match read_capped(&path, MAX_SAMPLE_BYTES) {
                Ok(bytes) => set.files.push(SampleFile {
                    language,
                    project: project.to_owned(),
                    relative_path: relative(project_dir, &path),
                    source: decode(&bytes).0,
                }),
                Err(HelpError::TooLarge { size, limit, .. }) => {
                    skip(set, &path, SampleSkipReason::TooLarge { size, limit });
                }
                Err(err) => skip(set, &path, SampleSkipReason::Unreadable(err.to_string())),
            }
        }
    }
}
